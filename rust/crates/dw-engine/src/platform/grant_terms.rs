//! What a `PlatformOp` grant was issued to pay. A grant caps what may leave the
//! wallet; one issued for a payment to someone else also names that payment, and
//! pays it alone: the call that makes the payment takes no grant but the one
//! issued for its very terms, and no other flow takes that grant. In memory, as
//! the grants are.

use std::sync::{Mutex, PoisonError};

use super::errors::PlatformError;
use super::flows::FlowKind;
use super::payment_locks::Pair;
use super::payments::PaymentSource;
use super::registration_flow::parse_identity;
use crate::{NetworkSession, WalletId};

/// A payment a `PlatformOp` grant is issued for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformPayment(Terms);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Terms {
    /// `contact_pay` of `credits` from `source`, by the pair's first identity
    /// to its second.
    Contact {
        pair: Pair,
        credits: u64,
        source: PaymentSource,
    },
}

impl PlatformPayment {
    /// How many grants can be issued for a payment at once: each more revokes the
    /// oldest.
    pub const MOST: usize = 256;

    /// `contact_pay` of `credits` by `identity` to `contact` from `source`.
    pub fn contact(
        identity: &str,
        contact: &str,
        credits: u64,
        source: PaymentSource,
    ) -> Result<Self, PlatformError> {
        let pair = (parse_identity(identity)?, parse_identity(contact)?);
        if pair.0 == pair.1 {
            return Err(PlatformError::InvalidArgument {
                detail: "a payment to oneself".into(),
            });
        }
        Ok(Self::to_contact(pair, credits, source))
    }

    pub(crate) fn to_contact(pair: Pair, credits: u64, source: PaymentSource) -> Self {
        Self(Terms::Contact {
            pair,
            credits,
            source,
        })
    }

    /// The balance that pays.
    fn source(&self) -> PaymentSource {
        match self.0 {
            Terms::Contact { source, .. } => source,
        }
    }

    /// The flow that makes the payment.
    fn flow(&self) -> FlowKind {
        match self.0 {
            Terms::Contact { .. } => FlowKind::ContactPayFromBalance,
        }
    }
}

struct Bound {
    /// The grant, or the lease it was redeemed into.
    grant: String,
    wallet: WalletId,
    payment: PlatformPayment,
}

/// The newest [`PlatformPayment::MOST`] grants issued for a payment; an older one is revoked.
#[derive(Default)]
pub(crate) struct GrantTerms(Mutex<Vec<Bound>>);

impl GrantTerms {
    fn bound(&self) -> std::sync::MutexGuard<'_, Vec<Bound>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Names `grant`'s payment; the grant no longer kept for it, if any.
    fn bind(&self, grant: &str, wallet: WalletId, payment: PlatformPayment) -> Option<String> {
        let mut all = self.bound();
        all.retain(|b| b.grant != grant);
        all.push(Bound {
            grant: grant.to_owned(),
            wallet,
            payment,
        });
        (all.len() > PlatformPayment::MOST).then(|| all.remove(0).grant)
    }

    /// `platform.grant_invalid` unless `grant` was issued for `payment` of
    /// `wallet`. Nothing is redeemed.
    pub(crate) fn check(
        &self,
        grant: &str,
        wallet: WalletId,
        payment: &PlatformPayment,
    ) -> Result<(), PlatformError> {
        let pays = |b: &Bound| b.grant == grant && b.wallet == wallet && b.payment == *payment;
        if self.bound().iter().any(pays) {
            return Ok(());
        }
        Err(PlatformError::GrantInvalid)
    }

    /// Whether each of `grants` was issued for a payment of `wallet` from `source`.
    pub(crate) fn all_pay_from(
        &self,
        wallet: WalletId,
        source: PaymentSource,
        grants: &[String],
    ) -> bool {
        let bound = self.bound();
        let pays = |b: &Bound| b.wallet == wallet && b.payment.source() == source;
        (grants.iter()).all(|g| bound.iter().any(|b| b.grant == *g && pays(b)))
    }

    /// Whether `flow` may redeem `grants`: none was issued for a payment another
    /// flow makes.
    pub(crate) fn admit(&self, flow: FlowKind, grants: &[String]) -> bool {
        (self.bound().iter())
            .filter(|b| grants.contains(&b.grant))
            .all(|b| b.payment.flow() == flow)
    }

    /// `lease`, redeemed from `grants`, pays what the one of them issued for a
    /// payment names: a lease takes one grant of a kind, and all of these are
    /// `PlatformOp`.
    pub(crate) fn carry(&self, grants: &[String], lease: &str) {
        if let Some(b) = (self.bound().iter_mut()).find(|b| grants.contains(&b.grant)) {
            b.grant = lease.to_owned();
        }
    }
}

impl NetworkSession {
    /// Makes `grant`, a `PlatformOp` grant just issued to `wallet`, the grant of
    /// `payment`: it pays that and nothing else.
    pub fn bind_platform_grant(&self, wallet: WalletId, grant: &str, payment: PlatformPayment) {
        if let Some(old) = (self.platform.grant_terms).bind(grant, wallet, payment) {
            self.vault().revoke_grant(&old);
        }
    }
}
