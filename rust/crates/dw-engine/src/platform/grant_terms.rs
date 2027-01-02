//! What a `PlatformOp` grant was issued to pay. A grant caps what may leave the
//! wallet; one issued for a payment to someone else also names that payment, and
//! pays it alone: the call that makes the payment takes no grant but the one
//! issued for its very terms, and nothing else takes that grant. In memory, as
//! the grants are.

use std::sync::{Mutex, PoisonError};

use dpp::prelude::Identifier;

use super::credits::WithdrawAmount;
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
    /// `shielded_send` of `credits` to the Shielded address `to`.
    Shielded { to: String, credits: u64 },
    /// `unshield_to_core` of `credits` to the Dash address `to`.
    Core { to: String, credits: u64 },
    /// `withdraw` of `amount` of `identity`'s credits to the Dash address `to`.
    Withdrawal {
        identity: Identifier,
        to: String,
        amount: WithdrawAmount,
    },
}

impl PlatformPayment {
    /// How many grants can be issued for a payment at once: each more revokes the
    /// oldest.
    pub const MOST: usize = 256;

    /// `shielded_send` of `credits` to `to`.
    pub fn shielded(to: &str, credits: u64) -> Self {
        let to = to.trim().to_owned();
        Self(Terms::Shielded { to, credits })
    }

    /// `unshield_to_core` of `credits` to `to`.
    pub fn core(to: &str, credits: u64) -> Self {
        let to = to.trim().to_owned();
        Self(Terms::Core { to, credits })
    }

    /// `withdraw` of `amount` of `identity`'s credits to `to`.
    pub fn withdrawal(
        identity: &str,
        to: &str,
        amount: WithdrawAmount,
    ) -> Result<Self, PlatformError> {
        Ok(Self(Terms::Withdrawal {
            identity: parse_identity(identity)?,
            to: to.trim().to_owned(),
            amount,
        }))
    }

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

    /// The balance that pays a contact.
    fn source(&self) -> Option<PaymentSource> {
        match self.0 {
            Terms::Contact { source, .. } => Some(source),
            _ => None,
        }
    }

    /// The flow that makes the payment.
    fn flow(&self) -> FlowKind {
        match self.0 {
            Terms::Contact { .. } => FlowKind::ContactPayFromBalance,
            Terms::Shielded { .. } | Terms::Core { .. } => FlowKind::ShieldedSpend,
            Terms::Withdrawal { .. } => FlowKind::Withdraw,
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

    /// What `grant` was issued for, and for which wallet, if for a payment.
    fn payment(&self, grant: &str) -> Option<(WalletId, PlatformPayment)> {
        (self.bound().iter())
            .find(|b| b.grant == grant)
            .map(|b| (b.wallet, b.payment.clone()))
    }

    /// Whether one of `grants` was issued for a payment.
    pub(crate) fn any_named(&self, grants: &[String]) -> bool {
        self.bound().iter().any(|b| grants.contains(&b.grant))
    }

    /// Whether each of `grants` was issued for a payment of `wallet` from `source`.
    pub(crate) fn all_pay_from(
        &self,
        wallet: WalletId,
        source: PaymentSource,
        grants: &[String],
    ) -> bool {
        let bound = self.bound();
        let pays = |b: &Bound| b.wallet == wallet && b.payment.source() == Some(source);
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

    /// `platform.grant_invalid` unless `grant`, or the grant a lease was redeemed
    /// from, was issued to `wallet` for just `payment`; with `None`, a move inside
    /// the wallet or one no grant names, unless it was issued for no payment.
    /// Nothing is redeemed.
    pub(crate) fn grant_pays(
        &self,
        wallet: WalletId,
        grant: &str,
        payment: Option<&PlatformPayment>,
    ) -> Result<(), PlatformError> {
        let issued = self.platform.grant_terms.payment(grant);
        if issued.as_ref().map(|(w, p)| (*w, p)) == payment.map(|p| (wallet, p)) {
            return Ok(());
        }
        Err(PlatformError::GrantInvalid)
    }
}
