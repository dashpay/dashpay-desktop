//! What a payment approval is for (#644). A `Payment` grant carries
//! [`PaymentTerms::id`], a digest of whom the payment pays and how much, as
//! the user approved it. [`TxDraft::prepare_approved`] and
//! [`NetworkSession::sign_psbt_approved`], the only ones the app's commands
//! reach, sign nothing whose terms differ. A `Spend` grant names no payment:
//! it serves the flows whose destination the engine chooses itself (a
//! proposal's fee, a CoinJoin move, a stuck lock's self-spend), never those
//! and never a contact's payment, however it is prepared.

use std::sync::Arc;

use dashcore::Address;
use dashcore::hashes::{HashEngine, sha256};
use dw_psbt::PartiallySignedTransaction;
use dw_vault::{GrantKind, GrantPurpose};

use super::{
    ChangeTarget, EngineError, MAX_TX_FEE, PreparedTx, Recipient, Resolved, SendFailure, TxDraft,
    ValidRecipient, validate_recipients,
};
use crate::platform::payment_locks::Pair;
use crate::platform::registration_flow::b58;
use crate::{NetworkSession, WalletId};

/// Whom a payment pays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaymentPayee {
    Address(String),
    /// A DashPay contact of `identity`, both Base58: its address is taken
    /// only once the payment is approved.
    Contact {
        identity: String,
        contact: String,
    },
}

/// The terms of one payment of a wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentTerms {
    /// What the approval binds.
    pub id: [u8; 32],
    pub wallet: WalletId,
    pub payees: Vec<PaymentPayee>,
    /// What the payees get in all, as the payment's review says it: without
    /// the fee, one taken out of it as the present coins make it. A PSBT that
    /// pays nobody else: what leaves the wallet.
    pub amount: u64,
    /// The most the payment may take out of the wallet: an approval for more
    /// is not one for these terms. `None` with a change address that is not
    /// the wallet's, whose share only the coins decide.
    pub most: Option<u64>,
}

/// A digest over length-prefixed fields.
struct Digest(sha256::HashEngine);

impl Digest {
    fn new(kind: &str, network: dashcore::Network, wallet: &WalletId) -> Self {
        let mut d = Self(sha256::Hash::engine());
        d.field(b"dw-engine/payment/v1");
        d.field(kind.as_bytes());
        d.field(network.to_string().as_bytes());
        d.field(&wallet.0);
        d
    }

    fn field(&mut self, bytes: &[u8]) {
        self.0.input(&(bytes.len() as u64).to_le_bytes());
        self.0.input(bytes);
    }

    fn finish(self) -> [u8; 32] {
        sha256::Hash::from_engine(self.0).to_byte_array()
    }
}

/// The id of a payment to `recipients` (or, with `contact`, to that contact)
/// with `change` and a swap's `memo`. `received`: what each recipient gets,
/// less than its amount when the fee comes out of it; a plan's other outputs
/// may follow, and none may be missing. The coins, the fee rate and the labels
/// are not in it: what else they change is the fee the wallet pays, which the
/// grant caps.
pub(super) fn payment_id(
    network: dashcore::Network,
    wallet: &WalletId,
    recipients: &[ValidRecipient],
    received: &[u64],
    contact: Option<&Pair>,
    change: &ChangeTarget,
    memo: Option<&[u8]>,
) -> Result<[u8; 32], EngineError> {
    if received.len() < recipients.len() {
        return Err(EngineError::Internal(
            "a payee's amount is missing from the payment".into(),
        ));
    }
    let mut d = Digest::new("payment", network, wallet);
    d.field(&(recipients.len() as u64).to_le_bytes());
    for (r, received) in recipients.iter().zip(received) {
        match contact {
            Some((identity, contact)) => {
                d.field(b"contact");
                d.field(identity.as_slice());
                d.field(contact.as_slice());
            }
            None => {
                d.field(b"script");
                d.field(r.address.script_pubkey().as_bytes());
            }
        }
        d.field(&r.amount.to_le_bytes());
        d.field(&[u8::from(r.subtract_fee)]);
        d.field(&received.to_le_bytes());
    }
    match change {
        ChangeTarget::Auto => d.field(b"auto"),
        ChangeTarget::Address(a) => {
            d.field(b"change");
            d.field(a.script_pubkey().as_bytes());
        }
    }
    match memo {
        Some(memo) => {
            d.field(b"memo");
            d.field(memo);
        }
        None => d.field(b"none"),
    }
    Ok(d.finish())
}

fn psbt_id(
    network: dashcore::Network,
    wallet: &WalletId,
    psbt: &PartiallySignedTransaction,
) -> [u8; 32] {
    let mut d = Digest::new("transaction", network, wallet);
    d.field(dw_psbt::unsigned_txid(psbt).as_byte_array());
    d.finish()
}

impl Resolved {
    /// A plan for the address path: a draft given a contact meanwhile holds
    /// only a stand-in address.
    pub(super) fn check_address(&self) -> Result<(), EngineError> {
        if self.contact.is_some() {
            return Err(EngineError::InvalidArgument(
                "the draft's recipient changed during prepare".into(),
            ));
        }
        Ok(())
    }

    /// The id of the payment this plan makes.
    pub(super) fn payment_id(
        &self,
        network: dashcore::Network,
        wallet: &WalletId,
    ) -> Result<[u8; 32], EngineError> {
        payment_id(
            network,
            wallet,
            &self.recipients,
            &self.plan.amounts,
            self.contact.as_ref(),
            &self.change,
            self.swap_memo.as_deref(),
        )
    }
}

impl TxDraft {
    /// Refuses the plan `r` under a grant or lease that names another
    /// payment.
    pub(super) fn check_named(
        &self,
        named: Option<[u8; 32]>,
        r: &Resolved,
    ) -> Result<(), EngineError> {
        match named {
            Some(named) if named != r.payment_id(self.network(), &self.wallet_id)? => {
                Err(SendFailure::GrantInvalid.into())
            }
            _ => Ok(()),
        }
    }

    /// The terms of the payment the draft makes as it stands, for its
    /// approval. Reads which change address is the wallet's; nothing is
    /// signed or reserved. The fee taken out of the amount takes a plan, and
    /// without one there are no terms, for the reason `estimate` gives.
    pub async fn terms(self: &Arc<Self>) -> Result<PaymentTerms, EngineError> {
        let state = self.state().clone();
        if state.recipients.is_empty() {
            return Err(SendFailure::NoRecipients.into());
        }
        let foreign = match &state.change {
            ChangeTarget::Auto => None,
            ChangeTarget::Address(a) => {
                // Let go before the estimate below, which enters by itself.
                let _op = self.session.enter().await?;
                let wallet = self.session.wallet(&self.wallet_id).await?;
                let info = crate::wallet_read::info_of(&wallet).await?;
                (!crate::coins::wallet_funds_address(&info.core_wallet, a)).then(|| a.clone())
            }
        };
        let asked: u64 = state.recipients.iter().map(|r| r.amount).sum();
        // Of the state the id is of, whatever the draft says meanwhile. What
        // the payee would get is not known without a plan: no terms then.
        let received: Vec<u64> = match state.recipients.iter().any(|r| r.subtract_fee) {
            true => self.planned(Some(state.clone())).await?.plan.amounts,
            false => state.recipients.iter().map(|r| r.amount).collect(),
        };
        let address = |a: &Address| PaymentPayee::Address(a.to_string());
        let mut payees = match &state.contact {
            Some((identity, contact)) => vec![PaymentPayee::Contact {
                identity: b58(identity),
                contact: b58(contact),
            }],
            None => (state.recipients.iter())
                .map(|r| address(&r.address))
                .collect(),
        };
        payees.extend(foreign.as_ref().map(address));
        Ok(PaymentTerms {
            id: payment_id(
                self.network(),
                &self.wallet_id,
                &state.recipients,
                &received,
                state.contact.as_ref(),
                &state.change,
                state.swap_memo.as_deref(),
            )?,
            wallet: self.wallet_id,
            payees,
            amount: received.iter().sum(),
            most: foreign.is_none().then(|| asked.saturating_add(MAX_TX_FEE)),
        })
    }

    /// [`Self::prepare_checked`] only under a grant, or a lease made from
    /// one, for exactly the payment signed ([`Self::terms`]): the app's
    /// commands prepare through it, so an approval of one payment signs no
    /// other, whatever the draft says by then.
    pub async fn prepare_approved(
        self: &Arc<Self>,
        grant: String,
        invoice: Option<(String, u64, tokio::time::Instant)>,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        self.session.require_named(&self.wallet_id, &grant)?;
        self.prepare_checked(grant, invoice).await
    }
}

impl NetworkSession {
    /// The terms of a payment of `amount` to one address with automatic
    /// change, before its draft is made: a console send, or the second step
    /// of a two-step payment. `received`: with the fee taken out of `amount`,
    /// what its review said the payee gets.
    pub fn address_terms(
        &self,
        wallet: WalletId,
        address: &str,
        amount: u64,
        received: Option<u64>,
    ) -> Result<PaymentTerms, EngineError> {
        if received.is_some_and(|received| received == 0 || received > amount) {
            return Err(EngineError::InvalidArgument(
                "what the payee gets is not within the payment's amount".into(),
            ));
        }
        let network = self.network.core_network();
        let recipients = validate_recipients(
            vec![Recipient {
                address: address.to_owned(),
                amount,
                subtract_fee_from_amount: received.is_some(),
                label: None,
                message: None,
            }],
            network,
        )?;
        let received = received.unwrap_or(amount);
        let id = payment_id(
            network,
            &wallet,
            &recipients,
            &[received],
            None,
            &ChangeTarget::Auto,
            None,
        )?;
        Ok(PaymentTerms {
            id,
            wallet,
            payees: (recipients.iter())
                .map(|r| PaymentPayee::Address(r.address.to_string()))
                .collect(),
            amount: received,
            most: Some(amount.saturating_add(MAX_TX_FEE)),
        })
    }

    /// The terms of signing `psbt` with `wallet`'s keys: exactly that
    /// transaction. `FeeUnknown` when what it takes cannot be told, as
    /// signing it would refuse.
    pub async fn psbt_terms(
        self: &Arc<Self>,
        wallet: WalletId,
        psbt: PartiallySignedTransaction,
    ) -> Result<PaymentTerms, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let network = this.network.core_network();
            let info = this.wallet(&wallet).await?;
            let info = crate::wallet_read::info_of(&info).await?;
            let owned = super::psbt::ownership(&info.core_wallet, &psbt, network);
            let outflow = owned
                .outflow(&psbt)
                .ok_or(super::psbt::PsbtFailure::FeeUnknown)?;
            let paid: Vec<&dashcore::TxOut> = (psbt.unsigned_tx.output.iter())
                .zip(&owned.outputs_mine)
                .filter(|(_, mine)| !**mine)
                .map(|(o, _)| o)
                .collect();
            // Others' inputs may pay part of it.
            let amount = match paid.iter().fold(0u64, |sum, o| sum.saturating_add(o.value)) {
                0 => outflow,
                paid => paid.min(outflow),
            };
            // A data output that takes Dash is one more to share the amount
            // with, after those it pays; on its own it is nobody to name.
            let mut named = paid;
            named.retain(|o| o.value > 0 || !o.script_pubkey.is_op_return());
            named.sort_by_key(|o| o.script_pubkey.is_op_return());
            if named.iter().all(|o| o.script_pubkey.is_op_return()) {
                named.clear();
            }
            Ok(PaymentTerms {
                id: psbt_id(network, &wallet, &psbt),
                wallet,
                payees: (named.iter())
                    .map(|o| {
                        PaymentPayee::Address(
                            Address::from_script(&o.script_pubkey, network)
                                .map(|a| a.to_string())
                                .unwrap_or_else(|_| hex::encode(o.script_pubkey.as_bytes())),
                        )
                    })
                    .collect(),
                amount,
                most: Some(outflow),
            })
        })
        .await
    }

    /// The payment the live grant or lease `grant` names, if any.
    pub(super) fn named_payment(&self, wallet: &WalletId, grant: &str) -> Option<[u8; 32]> {
        if let Some(lease) = self.lease_for(wallet, grant) {
            return lease.ok()?.payment();
        }
        match (self.vault).grant_purpose(grant, GrantKind::Payment, Some(&wallet.0)) {
            Ok(GrantPurpose::Payment { payment, .. }) => Some(payment),
            _ => None,
        }
    }

    /// Refuses a live grant or lease that names no payment, and so would
    /// sign whichever it is handed; it is left unused. One that is gone is
    /// left for the call to refuse, after its other checks.
    pub(super) fn require_named(&self, wallet: &WalletId, grant: &str) -> Result<(), SendFailure> {
        let unnamed = match self.lease_for(wallet, grant) {
            Some(lease) => lease.is_ok_and(|lease| lease.payment().is_none()),
            None => (self.vault)
                .check_grant(grant, GrantKind::Spend, Some(&wallet.0))
                .is_ok(),
        };
        if unnamed {
            return Err(SendFailure::GrantInvalid);
        }
        Ok(())
    }

    /// The kind `grant` signs `psbt` as; refused when it names another
    /// payment.
    pub(super) fn psbt_grant_kind(
        &self,
        wallet: &WalletId,
        grant: &str,
        psbt: &PartiallySignedTransaction,
    ) -> Result<GrantKind, SendFailure> {
        match self.named_payment(wallet, grant) {
            None => Ok(GrantKind::Spend),
            Some(named) if named == psbt_id(self.network.core_network(), wallet, psbt) => {
                Ok(GrantKind::Payment)
            }
            Some(_) => Err(SendFailure::GrantInvalid),
        }
    }

    /// [`Self::sign_psbt`] only under a grant for exactly this transaction
    /// ([`Self::psbt_terms`]).
    pub async fn sign_psbt_approved(
        self: &Arc<Self>,
        wallet: WalletId,
        psbt: PartiallySignedTransaction,
        grant: String,
    ) -> Result<PartiallySignedTransaction, EngineError> {
        self.require_named(&wallet, &grant)?;
        self.sign_psbt(wallet, psbt, grant).await
    }

    /// [`Self::trezor_sign_psbt`] only under a grant for exactly this
    /// transaction ([`Self::psbt_terms`]).
    pub async fn trezor_sign_psbt_approved(
        self: &Arc<Self>,
        wallet: WalletId,
        psbt: PartiallySignedTransaction,
        grant: String,
        operation_id: String,
    ) -> Result<PartiallySignedTransaction, EngineError> {
        self.require_named(&wallet, &grant)?;
        self.trezor_sign_psbt(wallet, psbt, grant, operation_id)
            .await
    }
}
