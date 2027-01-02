//! Contact payments (DP3-01, DASHPAY §2.3; decisions in
//! `docs/design/DP3-01-notes.md`): a `TxDraft` whose one recipient is a
//! DashPay contact. The estimate plans a same-size placeholder output; the
//! host authorizes after Confirm; `prepare` plans, redeems the grant into a
//! lease and charges it, and only then reserves the contact's next DIP-15
//! address, which it swaps into the planned output before signing. The
//! address stays reserved for the contact's next `prepare` until a
//! broadcast may have handed it to the network; one first broadcast per
//! contact at a time, and an unknown outcome locks the contact
//! (`platform/payment_locks.rs`).

use std::sync::Arc;

use dashcore::address::Payload;
use dashcore::{Address, PubkeyHash};
use dw_vault::{GrantKind, VaultError};
use platform_wallet::wallet::platform_wallet::PlatformWallet;

use super::{
    EngineError, Phase, PreparedTx, Recipient, SendFailure, SpendCharge, TxDraft, lease_failure,
    validate_recipients, vault_failure,
};
use crate::platform::BudgetPurpose;
use crate::platform::abandoned_payment::To;
use crate::platform::contacts_model::Payee;
use crate::platform::lease::Lease;
#[cfg(test)]
use crate::platform::money_gate::Point;
use crate::platform::money_gate::{Refusal, Subject};
use crate::platform::payment_locks::{ClaimRefused, InFlight, Locked, Pair, pair_of};
use crate::platform::signers::LockedContactCrypto;
use crate::platform::trust::Rule5;
use crate::platform::{
    ChannelState, ContactError, Eligibility, FlowKind, PlatformError, Relation, VaultContactCrypto,
};
use crate::{NetworkSession, WalletId};

/// m4 §6's `Recipient::Contact` (D1): pays `amount` duffs from our
/// `identity` to its DashPay `contact`, both Base58. `note` is stored with
/// the transaction as its message (D10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactRecipient {
    pub identity: String,
    pub contact: String,
    pub amount: u64,
    pub subtract_fee: bool,
    pub note: Option<String>,
}

/// The estimate's stand-in for the contact's address: P2PKH, the length of
/// every DIP-15 address, so the fee is the one the payment pays (D3). The
/// wallet owns no such key, so the spend cap counts the payment.
fn placeholder(network: dashcore::Network) -> Address {
    Address::new(
        network,
        Payload::PubkeyHash(PubkeyHash::from_byte_array([0; 20])),
    )
}

/// A refusal of the money-move gate (DP3-04 §6): a Lock during its wait
/// is the vault's, the others the contact's Platform refusal.
fn gate_refusal(refusal: Refusal) -> EngineError {
    match refusal {
        Refusal::Locked => SendFailure::VaultLocked.into(),
        refusal => ContactError::Platform(refusal.platform()).into(),
    }
}

/// Refuses a payment to a payee its relation or channel does not allow
/// (D2, D4). `pending`: a pending incoming request passes ("Accept and
/// pay" before its accept); otherwise it is `PendingIncoming`. One that
/// came privately is never accepted here, so it is `PrivateRequest`
/// (#1298).
pub(crate) fn check_payee(payee: Payee, pending: bool) -> Result<(), ContactError> {
    match payee {
        Some((Relation::Contact, ChannelState::Broken, _)) => Err(ContactError::ChannelBroken),
        Some((Relation::Contact, ..)) => Ok(()),
        Some((Relation::PendingIncoming, _, true)) => Err(ContactError::Ineligible {
            reason: Eligibility::PrivateRequest,
        }),
        Some((Relation::PendingIncoming, ..)) if pending => Ok(()),
        Some((Relation::PendingIncoming, ..)) => Err(ContactError::Ineligible {
            reason: Eligibility::PendingIncoming,
        }),
        _ => Err(PlatformError::InvalidArgument {
            detail: "not a contact of this identity".into(),
        }
        .into()),
    }
}

impl TxDraft {
    /// Makes `r` the draft's only recipient, validated offline from memory
    /// (D2): the amount as `set_recipients` checks it, the contact an
    /// established one or (for "Accept and pay") one whose request waits,
    /// its channel not broken and no payment to it locked.
    pub fn set_contact_recipient(&self, r: ContactRecipient) -> Result<(), EngineError> {
        let pair = pair_of(&r.identity, &r.contact)?;
        let network = self.network();
        let valid = validate_recipients(
            vec![Recipient {
                address: placeholder(network).to_string(),
                amount: r.amount,
                subtract_fee_from_amount: r.subtract_fee,
                label: None,
                message: r.note,
            }],
            network,
        )?;
        let _op = self.session.try_enter()?;
        check_payee(self.session.payee_state(self.wallet_id, &pair)?, true)?;
        (self.session).check_payment_lock(self.wallet_id, &pair, None)?;
        let mut state = self.state();
        state.recipients = valid;
        state.contact = Some(pair);
        state.payee = Some(crate::platform::KnownPayee::of(r.contact.trim()));
        state.asks = Some(super::Asks {
            to: To {
                identity: Some(r.contact.trim().to_owned()),
                ..To::default()
            },
            accepted: Vec::new(),
        });
        Ok(())
    }

    /// `prepare` of a contact payment (D4–D7). Every refusal before the
    /// reservation leaves the contact's addresses alone. The relation is
    /// read live; the lock is checked before the trust gate's wait and
    /// again by `resolve` (DP3-04 §4).
    pub(super) async fn prepare_contact(
        self: &Arc<Self>,
        grant_id: String,
        pair: Pair,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        let session = &self.session;
        let wallet_id = self.wallet_id;
        if !session.vault.has_wallet_secret(&wallet_id.0) {
            return Err(SendFailure::WatchOnly.into());
        }
        check_payee(session.payee_state_live(wallet_id, &pair).await?, false)?;
        session.check_payment_lock(wallet_id, &pair, None)?;
        // Rule 5 (DP3-04): before anything is taken, so a refusal keeps the
        // grant and the coin fence is not held across the wait.
        let payee = Subject::Payee(wallet_id, pair);
        session.money_gate(payee).await.map_err(gate_refusal)?;
        #[cfg(test)]
        session.platform.money_gate.reached(Point::Gated).await;
        let fence = session.coin_fence(wallet_id).await?;
        let guarded = session.replay_guard(wallet_id, 0).await?;
        let given = (session.lease_for(&wallet_id, &grant_id))
            .transpose()
            .map_err(|e| lease_failure(e, 0))?;
        session.require_named(&wallet_id, &grant_id)?;
        let named = session.named_payment(&wallet_id, &grant_id);
        match &given {
            Some(lease) => {
                let flow = matches!(
                    lease.flow(),
                    FlowKind::AcceptAndPay | FlowKind::ContactPayment
                );
                if !flow || !lease.has_spend() {
                    return Err(SendFailure::GrantInvalid.into());
                }
                (lease.check_tx_signer(BudgetPurpose::Spend)).map_err(|e| lease_failure(e, 0))?;
            }
            None => {
                if let Err(
                    e @ (VaultError::NoVault | VaultError::Locked | VaultError::MixingOnly),
                ) =
                    (session.vault).check_grant(&grant_id, GrantKind::Payment, Some(&wallet_id.0))
                {
                    return Err(vault_failure(e));
                }
            }
        }
        let wallet = session.wallet(&wallet_id).await?;
        let crypto = self.payment_crypto(given.as_ref()).await;
        let queued = wallet
            .identity()
            .dashpay()
            .drainable_contact_crypto_count()
            .await;
        if crypto.is_none() && queued > 0 {
            // The reservation's drain would refuse: unlock first (D6).
            return Err(SendFailure::VaultLocked.into());
        }
        let mut r = self.resolve(&fence).await?;
        if r.contact != Some(pair) {
            return Err(EngineError::InvalidArgument(
                "the draft's recipient changed during prepare".into(),
            ));
        }
        self.check_named(named, &r)?;
        self.past_abandoned(&r).await?;
        let (recipient_mine, change_mine, external_sent) = self.outflow_of(&r, &wallet).await?;
        // See `prepare_inner`: no approval is used for what can't be signed.
        session.replay_guard(wallet_id, guarded).await?;
        let lease = match given {
            Some(lease) => lease,
            None => (session.begin_lease(wallet_id, FlowKind::ContactPayment, &[grant_id]))
                .await
                .map_err(|e| lease_failure(e, 0))?,
        };
        let of_lease = lease.payment().ok_or(SendFailure::GrantInvalid)?;
        self.check_named(Some(of_lease), &r)?;
        let outflow = external_sent.saturating_add(r.plan.fee);
        let purpose = BudgetPurpose::Spend;
        let (charge, signer) =
            (lease.charge_tx_signer(purpose, outflow)).map_err(|e| lease_failure(e, outflow))?;
        let charge = SpendCharge {
            purpose,
            lease,
            charge: Some(charge),
        };
        // Nothing refused so far took an address; from here one is taken.
        let address = self.payout_address(&wallet, pair, crypto).await?;
        r.recipients[0].address = address;
        self.sign_and_reserve(
            r,
            wallet,
            recipient_mine,
            change_mine,
            external_sent,
            signer,
            Some(charge),
            fence,
            guarded,
            None,
        )
        .await
    }

    /// The contact crypto the reservation drains through (D6): the lease's,
    /// else the wallet's background one; `None` without either.
    async fn payment_crypto(&self, lease: Option<&Lease>) -> Option<VaultContactCrypto> {
        if let Some(crypto) = lease.and_then(|l| l.contact_crypto().ok()) {
            return Some(crypto);
        }
        self.session.background_crypto(self.wallet_id).await
    }

    /// `pair`'s reserved address, as [`NetworkSession::contact_address`]
    /// keeps it. The caller holds the wallet's coin fence.
    async fn payout_address(
        &self,
        wallet: &PlatformWallet,
        pair: Pair,
        crypto: Option<VaultContactCrypto>,
    ) -> Result<Address, EngineError> {
        (self.session)
            .contact_address(self.wallet_id, wallet, pair, crypto)
            .await
    }

    /// Before the first broadcast of a contact payment: refuses it while
    /// another payment to the contact is locked or under way, and takes
    /// its address off the contact, so no other payment pays it (D7, D8,
    /// D20). An address already taken is `send.prepared_tx_spent`. The
    /// guard marks the broadcast under way until it drops.
    pub(super) fn claim_contact(
        &self,
        prepared: &PreparedTx,
    ) -> Result<Option<InFlight>, EngineError> {
        let Some((pair, address)) = &prepared.contact else {
            return Ok(None);
        };
        match (self.session).claim_payment(self.wallet_id, *pair, &prepared.summary.txid, address) {
            Ok(in_flight) => Ok(Some(in_flight)),
            Err(ClaimRefused::Locked(e)) => Err(e.into()),
            Err(ClaimRefused::Spent) => Err(SendFailure::PreparedTxSpent.into()),
        }
    }

    /// Before a contact payment's first hand-off: its lock row (D23). If it
    /// cannot be written, or another payment's holds the contact, nothing
    /// is handed off: the payment is `Pending` again, its own row (should
    /// the write have landed after all) dropped, and its address back with
    /// the contact.
    pub(super) async fn record_contact(&self, prepared: &PreparedTx) -> Result<(), EngineError> {
        let Some((pair, address)) = &prepared.contact else {
            return Ok(());
        };
        let kept = locked(prepared, address);
        let recorded = (self.session)
            .record_payment(self.wallet_id, *pair, &prepared.summary.txid, &kept)
            .await;
        if recorded.is_err() {
            // A write that committed yet reported an error must not leave
            // a row behind for a payment never handed off.
            (self.session)
                .clear_payment_lock(self.wallet_id, *pair, &prepared.summary.txid)
                .await;
            (self.session.platform.payments).give_back(self.wallet_id, *pair, address.clone());
            *prepared.phase() = Phase::Pending;
        }
        recorded
    }

    /// After a broadcast of a contact payment left it in `next`: a first
    /// one never sent returns its address to the contact and drops its row;
    /// unknown, the contact is locked behind it; accepted, its lock and row
    /// go (D7, D8, D23). Runs before the payment leaves `Broadcasting`,
    /// under its attempt guard, so a repeat settles after it (D24). A
    /// wallet removed or unloaded meanwhile is left alone: its row stays
    /// and its next load settles it on the evidence.
    pub(super) async fn settle_contact(&self, prepared: &PreparedTx, first: bool, next: Phase) {
        let Some((pair, address)) = &prepared.contact else {
            return;
        };
        if self.session.wallet(&self.wallet_id).await.is_err() {
            return;
        }
        #[cfg(test)]
        {
            if let Some(pause) = self.session.platform.payments.settle_pause() {
                pause
                    .reached
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                pause.release.notified().await;
            }
        }
        let txid = &prepared.summary.txid;
        match next {
            Phase::Pending | Phase::Released if first => {
                (self.session.platform.payments).give_back(self.wallet_id, *pair, address.clone());
                (self.session)
                    .clear_payment_lock(self.wallet_id, *pair, txid)
                    .await;
            }
            Phase::Unknown => {
                if let Ok(parsed) = txid.parse() {
                    let kept = locked(prepared, address);
                    (self.session)
                        .lock_payment(self.wallet_id, *pair, parsed, kept)
                        .await;
                }
            }
            Phase::Sent => {
                (self.session)
                    .clear_payment_lock(self.wallet_id, *pair, txid)
                    .await;
            }
            Phase::Pending | Phase::Released | Phase::Broadcasting => {}
        }
    }
}

/// What the lock of `prepared`, which pays `address`, keeps of it.
fn locked(prepared: &PreparedTx, address: &Address) -> Locked {
    Locked {
        inputs: prepared.summary.inputs.iter().map(|i| i.outpoint).collect(),
        to: Some(address.clone()),
        older: false,
    }
}

impl NetworkSession {
    /// `pair`'s reserved address, reserved now if it has none (D7, D21),
    /// kept once rule 5's re-check passes (DP3-04 §4). The caller holds
    /// the wallet's coin fence, so no other payment reserves meanwhile.
    pub(crate) async fn contact_address(
        &self,
        wallet_id: WalletId,
        wallet: &PlatformWallet,
        pair: Pair,
        crypto: Option<VaultContactCrypto>,
    ) -> Result<Address, EngineError> {
        let (session, payments) = (self, &self.platform.payments);
        #[cfg(test)]
        session.platform.money_gate.reached(Point::Planned).await;
        let rule = session.trust.strict_rule_5();
        let (address, fresh) = match payments.reserved_checked(wallet_id, pair) {
            // Kept while rule 5 did not apply: not paid once it does.
            Some((address, false)) if rule == Rule5::Enforce => {
                payments.drop_reserved(wallet_id, pair, &address);
                (
                    self.new_contact_address(wallet_id, wallet, pair, crypto)
                        .await?,
                    true,
                )
            }
            Some((address, _)) => (address, false),
            None => (
                self.new_contact_address(wallet_id, wallet, pair, crypto)
                    .await?,
                true,
            ),
        };
        #[cfg(test)]
        session.platform.money_gate.reached(Point::Reserved).await;
        // The payee may have changed since the gate (§4 step 5): an address
        // taken from content that does not verify now is neither kept nor
        // paid.
        let recheck = session.money_recheck(wallet_id, pair, &address, rule);
        let checked = match recheck.await {
            Ok(checked) => checked,
            Err(refusal) => {
                payments.drop_reserved(wallet_id, pair, &address);
                return Err(gate_refusal(refusal));
            }
        };
        if fresh {
            payments.keep(wallet_id, pair, address.clone(), checked);
        }
        // Meanwhile another payment's broadcast claimed a reused address, or
        // gave its own back before a fresh one was kept: the claim would
        // refuse this payment, so `prepare` does.
        if payments
            .reserved_checked(wallet_id, pair)
            .is_none_or(|(a, _)| a != address)
        {
            return Err(SendFailure::PreparedTxSpent.into());
        }
        payments.give(wallet_id, pair, &address);
        Ok(address)
    }

    /// A new address of `pair`'s contact (D7).
    async fn new_contact_address(
        &self,
        id: WalletId,
        wallet: &PlatformWallet,
        pair: Pair,
        crypto: Option<VaultContactCrypto>,
    ) -> Result<Address, EngineError> {
        let next = self.next_contact_address(id, wallet, pair, crypto.as_ref());
        next.await.map_err(|e| match e {
            // Crypto queued since the check, with no key to drain it (D6).
            PlatformError::SignerUnavailable => SendFailure::VaultLocked.into(),
            e => ContactError::Platform(e).into(),
        })
    }
}

/// The library's next address of `pair`'s contact, whatever was paid before
/// ([`NetworkSession::next_contact_address`]).
pub(crate) async fn reserve_contact_address(
    wallet: &PlatformWallet,
    pair: Pair,
    crypto: Option<&VaultContactCrypto>,
) -> Result<Address, PlatformError> {
    let dashpay = wallet.identity().dashpay();
    let reserved = match crypto {
        Some(c) => dashpay.reserve_payment_address(&pair.0, &pair.1, c).await,
        None => (dashpay.reserve_payment_address(&pair.0, &pair.1, &LockedContactCrypto)).await,
    }?;
    // Every DIP-15 address is P2PKH: the planned output's length.
    if !matches!(reserved.payload(), Payload::PubkeyHash(_)) {
        return Err(PlatformError::Internal {
            detail: format!("the contact's payment address {reserved} is not P2PKH"),
        });
    }
    Ok(reserved)
}
