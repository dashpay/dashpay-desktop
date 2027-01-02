//! PSBT flows (QT-076…079; docs/contracts/m2-engine.md §2.8): dash-qt's
//! "Create Unsigned" from a draft, the PSBT Operations dialog's analysis,
//! signing with the vault and broadcasting. The PSBT codec, analysis rules,
//! signing and finalizing live in dw-psbt; this module adds what the wallet
//! knows (which scripts are its own, their derivation paths, the previous
//! transactions) and the grant and broadcast rules of the send flow.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use rand::seq::SliceRandom;

use dashcore::{Address, OutPoint, ScriptBuf, Transaction, TxIn, TxOut, Txid};
use dw_psbt::{InputData, KeyPaths, PartiallySignedTransaction, Status};
use dw_vault::VaultError;
use key_wallet::bip32::{DerivationPath, Fingerprint};
use key_wallet::managed_account::address_pool::PublicKeyType;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use platform_wallet::broadcaster::{BroadcastError, SpvBroadcaster, TransactionBroadcaster};

use super::{ChangeTarget, TxDraft, check_against_plan, reason_means_no_peers, vault_failure};
use crate::tx_actions::SentAgain;
use crate::{EngineError, NetworkSession, WalletId};

mod hardware;

/// dw-appdb setting (wallet scope) holding the hex BIP32 fingerprint of the
/// wallet's master key, written when the seed is imported.
pub(crate) const FINGERPRINT_SETTING: &str = "bip32.master_fingerprint";
/// How long `broadcast_psbt` waits for dash-spv to have broadcast peers.
const BROADCAST_READY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Replaces [`SpvBroadcaster`] in [`NetworkSession::broadcast_psbt`] (tests).
#[cfg(test)]
pub(crate) trait PsbtBroadcaster: Send + Sync {
    fn broadcast(
        &self,
        tx: &Transaction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Txid, BroadcastError>> + Send>>;
}

/// A wallet of a PSBT that is sent, once its durable sent mark is written.
struct Marked {
    wallet: WalletId,
    /// Its marks stay whatever comes: it had one, or a load claimed its coins from one.
    keep: bool,
    /// The same payment, abandoned before.
    again: Option<SentAgain>,
}

impl Marked {
    /// Drops the sent mark of `txid` when the broadcast never reached peers, or puts back what
    /// was there before. Returns whether the marks are as they should be.
    async fn undo(&self, session: &NetworkSession, txid: Txid) -> bool {
        if self.keep && self.again.is_none() {
            return true;
        }
        let writes = match &self.again {
            Some(again) => again.before.clone(),
            None => crate::tx_actions::unsent_writes(&txid.to_string()),
        };
        let undone = session.write_settings(self.wallet, writes).await;
        if let Err(e) = &undone {
            tracing::warn!(
                wallet = %self.wallet,
                %txid,
                error = %e,
                "could not drop a PSBT broadcast's sent mark: from the next start it holds the inputs and lists the transaction pending"
            );
        }
        undone.is_ok()
    }
}

/// Refuses `tx` when it spends a `held` input: one of an asset lock the
/// library tracks, or one a Mode B funding call signed whose step is
/// neither `Sent` nor `NotSent` (review Opus O-2, P2b r6). Every build but
/// Repair's self-spend refuses them (`coins.rs`), and a PSBT is none of
/// Repair's: its "Resolve stuck funding" builds and sends its own draft,
/// the one build exempt ([`crate::coins::WalletCoin::self_spend_selectable`]).
/// A transaction spending one would leave the self-spend no input of the
/// lock to take, and the step `MaybeSent` for good.
fn held_lock_input(coins: &[OutPoint], held: &HashSet<OutPoint>) -> Result<(), PsbtFailure> {
    match coins.iter().find(|coin| held.contains(coin)) {
        Some(coin) => Err(PsbtFailure::CoinHeld(format!(
            "input {coin} is held: an asset lock spends it, unresolved (Resolve stuck funding)"
        ))),
        None => Ok(()),
    }
}

/// Why `outpoint` is held by the wallet and what frees it, or `None` when
/// PSBT signing and broadcast may spend it. User-locked coins without a
/// wallet hold stay allowed so a user can lock an input while collecting
/// co-signatures (`pin_377_a_signed_psbts_coin_locked_by_hand_is_not_spent_and_the_psbt_still_broadcasts`);
/// a coin the wallet holds for a masternode does not
/// ([`crate::coins::CoinSnapshot::masternode_held`]).
fn held_input_reason(
    outpoint: OutPoint,
    snapshot: &crate::coins::CoinSnapshot,
    recovery_excluded: &crate::withhold::Exclusions,
    unresolved_locks: &HashSet<OutPoint>,
) -> Option<String> {
    let mut lock_held = unresolved_locks.contains(&outpoint);
    let mut handoff = false;
    let mut mixing_held = false;
    let mut awaiting_history = false;
    let mut reserved = false;
    let mut excluded = snapshot
        .excluded
        .get(&outpoint)
        .copied()
        .max(recovery_excluded.get(&outpoint).copied());

    for coin in snapshot
        .coins
        .iter()
        .filter(|c| c.utxo.outpoint == outpoint)
    {
        lock_held |= coin.lock_input || coin.unresolved_lock;
        handoff |= coin.coinjoin_handoff.is_some();
        mixing_held |= coin.mixing_held;
        awaiting_history |= coin.awaiting_history;
        reserved |= coin.reserved;
        if let Some(reason) = coin.excluded {
            excluded = Some(excluded.map_or(reason, |cur| cur.max(reason)));
        }
    }

    if lock_held {
        return Some(format!(
            "input {outpoint} is held: an asset lock spends it, unresolved (Resolve stuck funding)"
        ));
    }
    if let Some(reason) = excluded {
        let why = match reason {
            crate::ExclusionReason::ForkKeptLock => {
                "a chain fork returned a coin that an InstantSend payment may still spend (wait for sync to settle or rescan the wallet)"
            }
            crate::ExclusionReason::RescanHold => {
                "waiting for a wallet rescan or pending retry to confirm it is unspent (let the rescan finish or wait for the pending transaction to settle)"
            }
            crate::ExclusionReason::PendingUnproven => {
                "it comes from an unconfirmed payment that may not confirm (wait for it to confirm or receive an InstantSend lock)"
            }
            crate::ExclusionReason::Defeated => {
                "it comes from a payment a ChainLocked block beat, or from one built on it, so it can never confirm (abandon the beaten payment)"
            }
        };
        return Some(format!("input {outpoint} is held: {why}"));
    }
    if handoff {
        return Some(format!(
            "input {outpoint} is held: it was handed to CoinJoin mixing and may still be spent by a round (wait for the round to confirm or use CoinJoin -> Return to Core)"
        ));
    }
    if mixing_held {
        return Some(format!(
            "input {outpoint} is held: it is locked in an active CoinJoin mixing session (stop mixing and wait for the session to end)"
        ));
    }
    if awaiting_history {
        return Some(format!(
            "input {outpoint} is held: its transaction history has not finished loading (wait for wallet sync to finish)"
        ));
    }
    if snapshot.masternode_held.contains(&outpoint) {
        return Some(format!(
            "input {outpoint} is held: it is a masternode collateral or reserved by a masternode transaction (release the collateral, or wait for the masternode transaction to confirm or abandon it)"
        ));
    }
    if reserved {
        return Some(format!(
            "input {outpoint} is held: another pending payment, sweep, or restore hold reserves it (wait for it to confirm or abandon it in Activity)"
        ));
    }
    None
}

/// The coins `tx` spends.
fn coins_of(tx: &Transaction) -> Vec<OutPoint> {
    tx.input.iter().map(|i| i.previous_output).collect()
}

/// Refuses when any of `coins` is held by the wallet (unresolved asset
/// lock, fork/rescan/unproven exclusion, CoinJoin hand-off, active mixing
/// session, awaiting history, a masternode's hold, or another reservation).
fn check_held_inputs(
    coins: &[OutPoint],
    snapshot: &crate::coins::CoinSnapshot,
    recovery_excluded: &crate::withhold::Exclusions,
    unresolved_locks: &HashSet<OutPoint>,
) -> Result<(), PsbtFailure> {
    for coin in coins {
        if let Some(reason) =
            held_input_reason(*coin, snapshot, recovery_excluded, unresolved_locks)
        {
            return Err(PsbtFailure::CoinHeld(reason));
        }
    }
    Ok(())
}

/// Coins that unconfirmed payments of a wallet spend, none abandoned, each with its payment.
#[derive(Default)]
struct InUse {
    /// By one that the history lists.
    listed: Vec<(OutPoint, Txid)>,
    /// By one that the app sent and the history does not list, as right after it was sent.
    sent: Vec<(OutPoint, Txid)>,
}

impl NetworkSession {
    /// Of `coins`, which the transaction `txid` spends, those that unconfirmed payments of
    /// wallet `id` spend. An error when another transaction spent one for good: in a block of
    /// the current headers, or with a certain InstantSend lock, unless Activity offers to
    /// abandon it all the same.
    async fn coins_in_use(
        &self,
        manager: &crate::session::Manager,
        id: WalletId,
        txid: Txid,
        coins: BTreeSet<OutPoint>,
    ) -> Result<InUse, EngineError> {
        let (marks, read) = (self.appdb_op(move |db| {
            let (mut marks, read) = crate::tx_actions::read_sent(db, id);
            // One of a payment that is over can be left.
            let abandoned = crate::tx_actions::abandoned_txids(db, id)?;
            let (dropped, _) = crate::tx_actions::load_dropped(db, id);
            marks.retain(|t, _| !abandoned.contains(t) && !dropped.contains_key(t));
            Ok((marks, read))
        }))
        .await?;
        // One that does not read back is passed over; a failed query can miss any.
        if read != crate::tx_actions::SentRead::Complete {
            return Err(EngineError::Storage("the sent payments do not read".into()));
        }
        let mut mined = Vec::new();
        let mut in_use = InUse::default();
        let (mut locked, mut spent) = (Vec::new(), None);
        let known: HashSet<Txid> = self.hub.history.read_wallet(&id, |h| {
            let others = h.txs.iter().filter(|(t, _)| **t != txid);
            for (t, e) in others {
                let spent = e.tx.input.iter().map(|i| i.previous_output);
                for coin in spent.filter(|coin| coins.contains(coin)) {
                    if let Some(block) = e.context.block_info() {
                        mined.push((coin, block.height(), block.block_hash(), Some(*t)));
                    } else if !e.is_abandoned() {
                        match h.lock_refuses_abandon(t, e) {
                            true => locked.push((coin, *t)),
                            false => in_use.listed.push((coin, *t)),
                        }
                    }
                }
            }
            let unlisted = |t: &Txid| *t != txid && !h.txs.contains_key(t) && !h.swept.contains(t);
            for (t, mark) in marks.iter().filter(|(t, mark)| mark.kept && unlisted(t)) {
                for coin in mark.coins.intersection(&coins) {
                    match h.session_locks.contains(t) {
                        true => spent = Some(*coin),
                        false => in_use.sent.push((*coin, *t)),
                    }
                }
            }
            h.txs.keys().copied().collect()
        });
        // One that pays nothing to the wallet can be missing from the history. Of the
        // others the history knows better whether they are in a block.
        let persister = Arc::clone(&self.live()?.persister);
        let stored = tokio::task::spawn_blocking(move || {
            (persister.block_spent_outpoints(&id.0)).map_err(|e| e.to_string())
        });
        match stored.await? {
            Ok(stored) => mined.extend(
                (stored.into_iter())
                    .filter(|(coin, s)| {
                        coins.contains(coin)
                            && s.spender_txid != txid
                            && !known.contains(&s.spender_txid)
                    })
                    .map(|(coin, s)| (coin, s.height, s.block_hash, None)),
            ),
            Err(error) => {
                tracing::warn!(wallet = %id, error, "could not read which coins blocks spent");
            }
        }
        for (coin, height, hash, by) in mined {
            if (self.hub.header_hash(height).await).is_none_or(|current| current == hash) {
                return Err(PsbtFailure::CoinSpent(coin).into());
            }
            in_use.listed.extend(by.map(|by| (coin, by)));
        }
        for (coin, by) in locked {
            match self.abandon_offered(manager, id, by).await? {
                true => in_use.listed.push((coin, by)),
                false => spent = Some(coin),
            }
        }
        match spent {
            Some(coin) => Err(PsbtFailure::CoinSpent(coin).into()),
            None => Ok(in_use),
        }
    }
}

/// Why a PSBT call failed (`psbt.*` codes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PsbtFailure {
    Invalid(String),
    /// The wallet holds a coin of it; why, and what frees it.
    CoinHeld(String),
    /// Another transaction spends this coin of it in a block, or has an InstantSend lock.
    CoinSpent(OutPoint),
    /// The unconfirmed payment `by` spends its coin `coin`. Abandoning that one frees it,
    /// where Activity offers to (`can_abandon`).
    CoinInUse {
        coin: OutPoint,
        by: Txid,
        can_abandon: bool,
    },
    TooLarge(u64),
    NotComplete,
    FeeRateTooHigh {
        duffs_per_kb: u64,
    },
    /// Signing refused: the fee is above [`MAX_TX_FEE`](super::MAX_TX_FEE)
    /// (`send.absurd_fee`'s bound).
    AbsurdFee {
        fee: u64,
    },
    /// Signing refused: an input's previous transaction is missing or is not
    /// the one the input names, so the fee and the wallet's outflow are
    /// unknown.
    FeeUnknown,
    WatchOnly,
    GrantExceeded {
        max_duffs: u64,
    },
    NoPeers,
    BroadcastRejected {
        reason: String,
    },
    BroadcastUnknown {
        reason: String,
    },
}

impl std::fmt::Display for PsbtFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(d) => write!(f, "invalid psbt: {d}"),
            Self::CoinHeld(why) => f.write_str(why),
            Self::CoinSpent(coin) => write!(f, "input {coin} is spent by another transaction"),
            Self::CoinInUse { coin, by, .. } => {
                write!(f, "input {coin} is spent by the unconfirmed payment {by}")
            }
            Self::TooLarge(n) => write!(f, "psbt too large: {n} bytes"),
            Self::NotComplete => f.write_str("psbt not complete"),
            Self::FeeRateTooHigh { duffs_per_kb } => {
                write!(f, "fee rate {duffs_per_kb} duff/kB too high")
            }
            Self::AbsurdFee { fee } => write!(f, "fee {fee} duffs is absurdly high"),
            Self::FeeUnknown => {
                f.write_str("the fee is unknown: an input lacks its verified previous transaction")
            }
            Self::WatchOnly => f.write_str("watch-only wallet"),
            Self::GrantExceeded { max_duffs } => write!(f, "grant cap {max_duffs} exceeded"),
            Self::NoPeers => f.write_str("no peers"),
            Self::BroadcastRejected { reason } => write!(f, "rejected: {reason}"),
            Self::BroadcastUnknown { reason } => write!(f, "outcome unknown: {reason}"),
        }
    }
}

impl From<PsbtFailure> for EngineError {
    fn from(f: PsbtFailure) -> Self {
        EngineError::Psbt(f)
    }
}

impl From<dw_psbt::PsbtError> for PsbtFailure {
    fn from(e: dw_psbt::PsbtError) -> Self {
        match e {
            dw_psbt::PsbtError::TooLarge(n) => PsbtFailure::TooLarge(n as u64),
            dw_psbt::PsbtError::NotComplete => PsbtFailure::NotComplete,
            other => PsbtFailure::Invalid(other.to_string()),
        }
    }
}

/// One output line (" * Sends %1 to %2", " (own address)").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsbtOutputInfo {
    pub address: Option<String>,
    pub amount: u64,
    pub is_mine: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PsbtSignability {
    NoWallet,
    WatchOnly,
    Trezor,
    NoMatchingKeys,
    CanSign,
}

fn check_fee_rate(rate: u64) -> Result<(), EngineError> {
    if rate > dw_psbt::MAX_BROADCAST_FEE_PER_KB {
        return Err(PsbtFailure::FeeRateTooHigh { duffs_per_kb: rate }.into());
    }
    Ok(())
}

fn check_final_fee(psbt: &PartiallySignedTransaction, tx: &Transaction) -> Result<(), EngineError> {
    let rate = dw_psbt::fee_rate_per_kb(psbt, tx).ok_or_else(|| {
        PsbtFailure::Invalid(
            "an input's previous transaction is missing or does not match it".into(),
        )
    })?;
    check_fee_rate(rate)
}

/// The PSBT Operations dialog content (QT-079).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsbtAnalysis {
    pub outputs: Vec<PsbtOutputInfo>,
    pub fee: Option<u64>,
    /// What leaves the wallet: its inputs minus the outputs paying it (the
    /// outputs not paying it plus the fee when every input is the wallet's;
    /// every output plus the fee without a wallet); `None` like `fee`. A
    /// signing `Payment` (or `Spend`) grant must cover it.
    pub total: Option<u64>,
    pub unsigned_inputs: u32,
    pub status: Status,
    pub signability: PsbtSignability,
    /// Value paid to scripts the wallet does not own; `None` without a
    /// wallet.
    pub external_sent: Option<u64>,
    /// The txid of the unsigned transaction: the same inputs and outputs
    /// whatever the signatures or other PSBT fields, so it names the payment
    /// across differently encoded copies of one PSBT.
    pub unsigned_txid: Txid,
    pub finalized_txid: Option<Txid>,
}

/// What the wallet knows about a PSBT: the derivation paths of the inputs
/// it can sign, and which outputs pay it.
pub(super) struct Ownership {
    paths: KeyPaths,
    pub(super) outputs_mine: Vec<bool>,
}

impl Ownership {
    /// The wallet's net outflow: the value of its inputs (from verified
    /// previous transactions only, see [`dw_psbt::spent_output`]) minus the
    /// outputs paying it. With every input the wallet's this is the value
    /// sent to others plus the fee. `None` on overflow.
    pub(super) fn outflow(&self, psbt: &PartiallySignedTransaction) -> Option<u64> {
        let spent = self.paths.keys().try_fold(0u64, |sum, &i| {
            sum.checked_add(dw_psbt::spent_output(psbt, i)?.value)
        })?;
        let back = psbt
            .unsigned_tx
            .output
            .iter()
            .zip(&self.outputs_mine)
            .filter(|(_, mine)| **mine)
            .try_fold(0u64, |sum, (o, _)| sum.checked_add(o.value))?;
        Some(spent.saturating_sub(back))
    }
}

pub(super) fn ownership(
    info: &ManagedWalletInfo,
    psbt: &PartiallySignedTransaction,
    network: dashcore::Network,
) -> Ownership {
    // A ProTx owner key signs owner payloads only (MG-04 D50): an input
    // paying one is left unsigned, as another wallet's would be; so is
    // one paying a voting key, which signs votes only.
    let path_of = |script: &dashcore::ScriptBuf| -> Option<DerivationPath> {
        let address = Address::from_script(script, network).ok()?;
        crate::coins::own_address_info(info, &address)
            .map(|i| i.path)
            .filter(|p| {
                !dw_vault::paths::is_owner_key(p, network)
                    && !dw_vault::paths::is_voting_key(p, network)
            })
    };
    let mut paths = BTreeMap::new();
    for i in 0..psbt.inputs.len() {
        if let Some(out) = dw_psbt::spent_output(psbt, i)
            && let Some(path) = path_of(&out.script_pubkey)
        {
            paths.insert(i, path);
        }
    }
    let outputs_mine = psbt
        .unsigned_tx
        .output
        .iter()
        .map(|o| {
            Address::from_script(&o.script_pubkey, network)
                .is_ok_and(|a| crate::coins::wallet_funds_address(info, &a))
        })
        .collect();
    Ownership {
        paths,
        outputs_mine,
    }
}

/// The key data of `address` for a PSBT derivation record.
pub(super) fn derivation_of(
    info: &ManagedWalletInfo,
    address: &Address,
    fingerprint: Option<Fingerprint>,
) -> Option<(dashcore::ecdsa::EcdsaPublicKey, Fingerprint, DerivationPath)> {
    let fp = fingerprint?;
    // Only a funds address's: a payment to a keys-only one leaves the
    // wallet (MG-04 D55), so no signer should take it for change.
    let a = crate::coins::own_funds_address_info(info, address)?;
    let pk = match a.public_key? {
        PublicKeyType::ECDSA(bytes) => dashcore::ecdsa::EcdsaPublicKey::from_bytes(&bytes).ok()?,
        _ => return None,
    };
    Some((pk, fp, a.path))
}

/// Kept with the draft so private notes never enter a PSBT or a device request.
pub(super) struct DraftPayment {
    unsigned_txid: Txid,
    records: Vec<super::RecipientRecord>,
    policy: super::MetadataPolicy,
    pub(super) asks: Option<super::Asks>,
}

impl TxDraft {
    /// dash-qt "Create Unsigned" (QT-076/077): plans the draft as `estimate`
    /// does and returns it as a PSBT with each input's previous transaction
    /// and the BIP32 derivations of the wallet's keys (when the wallet's
    /// master fingerprint is known). Signs and reserves nothing and needs no
    /// grant, so watch-only wallets can use it. With automatic change the
    /// next change address is used, as `prepare` does.
    /// Fully mixed payments take recipients only. The shared plan rejects
    /// proposal data outputs and swap memos for this source.
    pub async fn create_unsigned(
        self: &Arc<Self>,
    ) -> Result<PartiallySignedTransaction, EngineError> {
        let this = Arc::clone(self);
        self.session
            .on_runtime(async move {
                let _op = this.session.enter().await?;
                // A contact's address is reserved only when the payment is
                // signed: the plan pays a stand-in.
                if this.state().contact.is_some() {
                    return Err(EngineError::InvalidArgument(
                        "a payment to a contact has no unsigned transaction".into(),
                    ));
                }
                let session = &this.session;
                let _admitted = this.admit_payee().await?;
                // Held to the end: building reserves nothing, but the plan
                // reads the coins (and dust locks them) under it.
                let fence = session.coin_fence(this.wallet_id).await?;
                let r = (session.replay_guarded(this.wallet_id, this.resolve(&fence))).await?;
                this.past_abandoned(&r).await?;
                let wallet = session.wallet(&this.wallet_id).await?;
                let change = match (&r.change, r.plan.change) {
                    (ChangeTarget::Address(a), _) => a.clone(),
                    (ChangeTarget::Auto, Some(_)) => {
                        wallet.core().next_change_address_for_account(0).await?
                    }
                    (ChangeTarget::Auto, None) => r.plan.inputs[0].address.clone(),
                };
                // A CoinJoin payment, or one of coins spent whole, has no
                // change: its remainder is fee, so it is built from the plan
                // as `prepare` builds it, not by key-wallet's builder, which
                // would make that remainder change.
                let tx = if r.no_change {
                    Transaction {
                        version: 2,
                        lock_time: 0,
                        // Shuffled as `prepare` shuffles them: the PSBT keeps
                        // its order to the broadcast, and the selector's order
                        // would show.
                        input: {
                            let mut inputs = r.plan.inputs.clone();
                            inputs.shuffle(&mut rand::thread_rng());
                            inputs
                        }
                        .iter()
                        .map(|u| TxIn {
                            previous_output: u.outpoint,
                            script_sig: ScriptBuf::new(),
                            sequence: u32::MAX,
                            witness: Default::default(),
                        })
                        .collect(),
                        output: (r.recipients.iter())
                            .zip(&r.plan.amounts)
                            .map(|(rc, amount)| TxOut {
                                value: *amount,
                                script_pubkey: rc.address.script_pubkey(),
                            })
                            .collect(),
                        special_transaction_payload: None,
                    }
                } else {
                    let (tx, _, _) = r.builder(&change).build_unsigned_reserved().map_err(|e| {
                        EngineError::Internal(format!("key-wallet cannot build the plan: {e}"))
                    })?;
                    tx
                };
                check_against_plan(&tx, &r.plan, &change).map_err(|m| m.into_error())?;
                let fingerprint = session.master_fingerprint(&this.wallet_id).await;
                let history = session.hub.history.snapshot(&this.wallet_id);
                let state = crate::wallet_read::info_of(&wallet).await?;
                let info = &state.core_wallet;
                let recovery_excluded = session.hub.recovery_exclusions(this.wallet_id, info);
                if let Some(input) = tx
                    .input
                    .iter()
                    .find(|i| recovery_excluded.contains_key(&i.previous_output))
                {
                    return Err(
                        super::SendFailure::OutpointUnavailable(input.previous_output).into(),
                    );
                }
                let network = this.network();
                let inputs = tx
                    .input
                    .iter()
                    .map(|txin| {
                        let prev = history
                            .get(&txin.previous_output.txid)
                            .map(|e| e.tx.clone())
                            .ok_or_else(|| {
                                EngineError::Internal(format!(
                                    "previous transaction {} is not in the wallet's history",
                                    txin.previous_output.txid
                                ))
                            })?;
                        let derivation = prev
                            .output
                            .get(txin.previous_output.vout as usize)
                            .and_then(|o| Address::from_script(&o.script_pubkey, network).ok())
                            .and_then(|a| derivation_of(info, &a, fingerprint));
                        Ok(InputData {
                            prev_tx: prev,
                            derivation,
                        })
                    })
                    .collect::<Result<Vec<_>, EngineError>>()?;
                let outputs = tx
                    .output
                    .iter()
                    .map(|o| {
                        Address::from_script(&o.script_pubkey, network)
                            .ok()
                            .and_then(|a| derivation_of(info, &a, fingerprint))
                    })
                    .collect();
                drop(state);
                let psbt = dw_psbt::create_unsigned(tx, inputs, outputs)
                    .map_err(|e| EngineError::Internal(format!("PSBT: {e}")))?;
                *this.psbt_payment.lock().unwrap_or_else(|p| p.into_inner()) = Some(DraftPayment {
                    unsigned_txid: dw_psbt::unsigned_txid(&psbt),
                    records: r.recipient_records(),
                    policy: super::MetadataPolicy {
                        address_book: r.address_book && r.contact.is_none(),
                        coinjoin_send: r.fully_mixed_only && r.data.is_none(),
                    },
                    asks: r.asks,
                });
                Ok(psbt)
            })
            .await
    }

    /// Direct Send hands back the signed version of this draft's payment.
    pub async fn broadcast_psbt(
        &self,
        psbt: PartiallySignedTransaction,
    ) -> Result<Txid, EngineError> {
        let unsigned = dw_psbt::unsigned_txid(&psbt);
        let payment = self
            .psbt_payment
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_if(|p| p.unsigned_txid == unsigned)
            .ok_or(super::SendFailure::Cancelled)?;
        self.session
            .broadcast_psbt_inner(psbt, Some((self.wallet_id, payment)))
            .await
    }
}

impl NetworkSession {
    /// The stored master key fingerprint of a wallet, if any.
    async fn master_fingerprint(&self, id: &WalletId) -> Option<Fingerprint> {
        let appdb = self.live().ok()?.appdb;
        let key = id.to_string();
        let hex = tokio::task::spawn_blocking(move || appdb.setting(&key, FINGERPRINT_SETTING))
            .await
            .ok()?
            .ok()??;
        let bytes: [u8; 4] = hex::decode(hex).ok()?.try_into().ok()?;
        Some(Fingerprint::from(bytes))
    }

    /// The PSBT Operations dialog content of `psbt` seen from `wallet`
    /// (`None`: "no wallet is loaded").
    pub async fn analyze_psbt(
        self: &Arc<Self>,
        wallet: Option<WalletId>,
        psbt: PartiallySignedTransaction,
    ) -> Result<PsbtAnalysis, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let network = this.network.core_network();
            let base = dw_psbt::analyze(&psbt, network);
            let unsigned_txid = dw_psbt::unsigned_txid(&psbt);
            let Some(id) = wallet else {
                return Ok(PsbtAnalysis {
                    outputs: base
                        .outputs
                        .into_iter()
                        .map(|o| PsbtOutputInfo {
                            address: o.address,
                            amount: o.amount,
                            is_mine: false,
                        })
                        .collect(),
                    fee: base.fee,
                    total: base.total.zip(base.fee).map(|(outs, fee)| outs + fee),
                    unsigned_inputs: base.unsigned_inputs,
                    status: base.status,
                    signability: PsbtSignability::NoWallet,
                    external_sent: None,
                    unsigned_txid,
                    finalized_txid: (base.unsigned_inputs == 0).then(|| psbt.extract_tx().txid()),
                });
            };
            let w = this.wallet(&id).await?;
            let owned = {
                let state = crate::wallet_read::info_of(&w).await?;
                ownership(&state.core_wallet, &psbt, network)
            };
            let external_sent = base
                .outputs
                .iter()
                .zip(&owned.outputs_mine)
                .filter(|(_, mine)| !**mine)
                .map(|(o, _)| o.amount)
                .sum::<u64>();
            let signable = owned
                .paths
                .keys()
                .filter(|i| !dw_psbt::input_signed(&psbt, **i))
                .count();
            let total = base.fee.and(owned.outflow(&psbt));
            let signability = if dw_psbt::is_special(&psbt) {
                PsbtSignability::WatchOnly
            } else if !this.vault.has_wallet_secret(&id.0) {
                if let Ok(account) = this.hardware_account(id).await
                    && hardware::check_fee(&psbt, &base).is_ok()
                    && dw_hw::validate_payment(
                        &account,
                        &psbt,
                        &hardware::device_paths(&account, owned.paths.clone()),
                        None,
                    )
                    .is_ok()
                    && this.hardware_coins(id, &psbt).await.is_ok()
                {
                    PsbtSignability::Trezor
                } else {
                    PsbtSignability::WatchOnly
                }
            } else if signable == 0 {
                PsbtSignability::NoMatchingKeys
            } else {
                PsbtSignability::CanSign
            };
            Ok(PsbtAnalysis {
                outputs: base
                    .outputs
                    .into_iter()
                    .zip(owned.outputs_mine)
                    .map(|(o, is_mine)| PsbtOutputInfo {
                        address: o.address,
                        amount: o.amount,
                        is_mine,
                    })
                    .collect(),
                total,
                fee: base.fee,
                unsigned_inputs: base.unsigned_inputs,
                status: base.status,
                signability,
                external_sent: Some(external_sent),
                unsigned_txid,
                finalized_txid: (base.unsigned_inputs == 0).then(|| psbt.extract_tx().txid()),
            })
        })
        .await
    }

    /// "Sign Tx": signs every input the wallet owns with the vault and
    /// returns the new PSBT. Needs a `Spend` grant for the wallet, or a
    /// `Payment` one for this transaction ([`Self::psbt_terms`]), whose cap
    /// covers the wallet's net outflow (its inputs minus the outputs paying
    /// it: what it sends plus the fee), redeemed after the checks. Every
    /// amount comes from txid-verified previous transactions
    /// (`witness_utxo` is ignored); with any input's unknown the fee is
    /// unknown and nothing is signed (`FeeUnknown`). A fee above
    /// [`MAX_TX_FEE`](super::MAX_TX_FEE) is refused (`AbsurdFee`), as the
    /// send flow does: a signed PSBT can be broadcast anywhere, past
    /// `broadcast_psbt`'s rate check. Any input held by the wallet (unresolved
    /// asset lock, fork/rescan/unproven exclusion, CoinJoin hand-off, active
    /// mixing session, awaiting history, a masternode's hold, or another
    /// reservation) is refused (`CoinHeld`, [`check_held_inputs`]), and so is
    /// a special transaction ([`dw_psbt::is_special`]).
    pub async fn sign_psbt(
        self: &Arc<Self>,
        wallet_id: WalletId,
        mut psbt: PartiallySignedTransaction,
        grant_id: String,
    ) -> Result<PartiallySignedTransaction, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let w = this.wallet(&wallet_id).await?;
            if !this.vault.has_wallet_secret(&wallet_id.0) {
                return Err(PsbtFailure::WatchOnly.into());
            }
            if dw_psbt::is_special(&psbt) {
                return Err(PsbtFailure::from(dw_psbt::PsbtError::SpecialTransaction).into());
            }
            let kind = this.psbt_grant_kind(&wallet_id, &grant_id, &psbt)?;
            if let Err(e @ (VaultError::NoVault | VaultError::Locked | VaultError::MixingOnly)) =
                this.vault.check_grant(&grant_id, kind, Some(&wallet_id.0))
            {
                return Err(vault_failure(e));
            }
            let network = this.network.core_network();
            let owned = {
                let state = crate::wallet_read::info_of(&w).await?;
                ownership(&state.core_wallet, &psbt, network)
            };
            let fee = dw_psbt::analyze(&psbt, network)
                .fee
                .ok_or(PsbtFailure::FeeUnknown)?;
            if fee > super::MAX_TX_FEE {
                return Err(PsbtFailure::AbsurdFee { fee }.into());
            }
            let outflow = owned.outflow(&psbt).ok_or(PsbtFailure::FeeUnknown)?;
            // Read under the coin fence, held through the signing, as an
            // engine build reads and spends them (`coins.rs`).
            let _fence = this.coin_fence(wallet_id).await?;
            // Not while a replay may still credit or spend a coin it signs
            // for, as a send or contact payment.
            let guarded = this.replay_guard(wallet_id, 0).await?;
            let snapshot = this.coin_snapshot(&_fence, &w).await?;
            let recovery_excluded = {
                let state = crate::wallet_read::info_of(&w).await?;
                this.hub.recovery_exclusions(wallet_id, &state.core_wallet)
            };
            let unresolved = this.leases.unresolved_lock_inputs(wallet_id);
            check_held_inputs(
                &coins_of(&psbt.unsigned_tx),
                &snapshot,
                &recovery_excluded,
                &unresolved,
            )?;
            let vault = this.vault.clone();
            let signer = tokio::task::spawn_blocking(move || {
                let token = vault.redeem_grant(&grant_id, kind, Some(&wallet_id.0))?;
                let max_duffs = token.max_duffs().unwrap_or(0);
                if outflow > max_duffs {
                    return Ok(Err(PsbtFailure::GrantExceeded { max_duffs }));
                }
                vault.signer(&wallet_id.0, &token).map(Ok)
            })
            .await?
            .map_err(vault_failure)??;
            dw_psbt::sign(&mut psbt, &owned.paths, &signer)
                .await
                .map_err(PsbtFailure::from)?;
            this.coin_fences.prepare_pause_point().await;
            this.replay_guard(wallet_id, guarded).await?;
            Ok(psbt)
        })
        .await
    }

    /// "Broadcast Tx": finalizes a complete PSBT, refuses fee rates above
    /// 0.1 DASH/kB (from txid-verified input values only; an input without
    /// one is `Invalid`) and broadcasts with the send flow's verdict rules
    /// (accepted; never sent: `NoPeers` / `BroadcastRejected`; no verdict:
    /// `BroadcastUnknown`). Returns the txid. Under each owning wallet's coin
    /// fence, held through the send (up to dash-spv's acceptance wait),
    /// refuses any input held by an owning wallet (unresolved asset lock,
    /// fork/rescan/unproven exclusion, CoinJoin hand-off, active mixing
    /// session, awaiting history, a masternode's hold, or another
    /// reservation) or by any wallet's unresolved asset lock (`CoinHeld`,
    /// [`check_held_inputs`] / [`held_lock_input`]) and a special
    /// transaction spending an owning wallet's coin, then writes each owning
    /// wallet's durable sent mark (`sent:`, `senttx:`, `sentin:`) before
    /// handing the transaction to peers, drops freshly written marks on
    /// `NoPeers` / `BroadcastRejected`, and keeps them on acceptance or
    /// `BroadcastUnknown`. A rejection whose fresh mark cannot be dropped is
    /// `SendFailure::HeldUntilRestart`: not sent, and the kept mark holds its
    /// inputs from the next start, where it is listed pending, to be
    /// abandoned.
    pub async fn broadcast_psbt(
        self: &Arc<Self>,
        psbt: PartiallySignedTransaction,
    ) -> Result<Txid, EngineError> {
        self.broadcast_psbt_inner(psbt, None).await
    }

    /// A `payment` from Send that failed with `e` and was not sent. Its draft
    /// hands it over once, so nothing else can send the signed copy: the coins
    /// that the hardware wallet's signature holds for it go back before the user
    /// reviews it again, as those of a software wallet's payment do; not where
    /// `txid` may have been sent before.
    async fn stopped(
        &self,
        payment: Option<&(WalletId, DraftPayment)>,
        psbt: &PartiallySignedTransaction,
        txid: Txid,
        e: EngineError,
    ) -> EngineError {
        let Some(&(wallet, _)) = payment else {
            return e;
        };
        let sent = self.appdb_op(move |db| crate::tx_actions::has_sent_mark(db, wallet, txid));
        match sent.await {
            Ok(false) => {
                self.spends.release(&wallet, hardware::device_claim(psbt));
                self.hub.pump.mark_balances(wallet);
            }
            Ok(true) => {}
            Err(error) => {
                tracing::warn!(%wallet, %txid, %error, "whether a payment was sent can't be read: its coins stay held");
            }
        }
        e
    }

    async fn broadcast_psbt_inner(
        self: &Arc<Self>,
        mut psbt: PartiallySignedTransaction,
        payment: Option<(WalletId, DraftPayment)>,
    ) -> Result<Txid, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.refuse_while_restored()?;
            if !dw_psbt::finalize(&mut psbt) {
                return Err(PsbtFailure::NotComplete.into());
            }
            let tx: Transaction = dw_psbt::extract(&psbt).map_err(PsbtFailure::from)?;
            check_final_fee(&psbt, &tx)?;
            #[cfg(test)]
            let seam = this.psbt_broadcaster.lock().unwrap().clone();
            #[cfg(not(test))]
            let seam = None::<()>;
            let manager = this.manager()?;
            let started = manager.spv().is_started();
            let broadcaster = SpvBroadcaster::new(manager.spv_arc());
            if seam.is_none() && started {
                // A loaded PSBT may be sent right after SPV starts: give
                // dash-spv a bounded time to connect. Without peers the
                // broadcast below reports `NoPeers` (nothing sent).
                broadcaster.wait_until_ready(BROADCAST_READY_WAIT).await;
            }
            this.coin_fences.broadcast_pause_point().await;
            // Before anything is held that a payment being sent may need.
            if let Some((id, p)) = &payment
                && let Some(asks) = &p.asks
                && let Err(e) = crate::platform::after_sends(&this, *id, &asks.to).await
            {
                let e = crate::platform::ContactError::from(e);
                // Another draft may be handing over the same payment.
                let _lifecycle = this.wallet_lifecycle.hold().await;
                return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), e.into()).await);
            }
            // A draft must keep its paying wallet loaded from ownership through
            // settlement. Tools can relay a transaction without a local wallet.
            let _lifecycle = match &payment {
                Some(_) => Some(this.wallet_lifecycle.hold().await),
                None => None,
            };
            // As a draft's first broadcast does it (`TxDraft::broadcast`).
            let asks = (payment.as_ref()).and_then(|(id, p)| Some((*id, p.asks.clone()?, p)));
            let paying = match &asks {
                Some((id, asks, p)) => {
                    let paying = this.paying(*id).await;
                    let coins = tx.input.iter().map(|i| i.previous_output).collect();
                    let past = match this.past_abandoned(*id, asks, coins).await {
                        Ok(past) => past,
                        Err(e) => return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), e).await),
                    };
                    let kept = this.keep_recipient(*id, tx.txid(), asks, &p.records);
                    if let Err(e) = kept.await {
                        return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), e).await);
                    }
                    Some((paying, past))
                }
                None => None,
            };
            let (paying, past) = paying.unzip();
            let went = asks.map(|(id, asks, _)| (id, asks));
            // Held inputs are read under the coin fence of each wallet that
            // owns an input, kept through the send (review P2b r7): a
            // funding call keeps its wallet's fence until its lock is
            // recorded, so one that took an input of this transaction during
            // the wait is seen here. Taken in wallet order (`coins.rs`).
            let network = this.network.core_network();
            let mut wallets = manager.list_wallet_ids_blocking();
            wallets.sort_unstable();
            let mut owning = Vec::new();
            for id in wallets.into_iter().map(WalletId) {
                let Ok(w) = this.wallet(&id).await else {
                    continue;
                };
                #[cfg(test)]
                crate::coins::pause_at(&this.coin_fences.pause_ownership).await;
                let own = {
                    let state = crate::wallet_read::info_of(&w).await?;
                    ownership(&state.core_wallet, &psbt, network)
                };
                if !own.paths.is_empty() {
                    let mut own_inputs = Vec::new();
                    for &i in own.paths.keys() {
                        let Some(txin) = tx.input.get(i) else {
                            continue;
                        };
                        let Some(out) = dw_psbt::spent_output(&psbt, i) else {
                            continue;
                        };
                        let Ok(addr) = Address::from_script(&out.script_pubkey, network) else {
                            continue;
                        };
                        own_inputs.push((txin.previous_output, out.value, addr.to_string()));
                    }
                    let fence = this.coin_fences.acquire(id).await;
                    owning.push((id, w, own_inputs, fence));
                }
            }
            if let Some((payer, _)) = &payment
                && !owning.iter().any(|(id, _, inputs, _)| id == payer && inputs.len() == tx.input.len())
            {
                return Err(super::SendFailure::Cancelled.into());
            }
            if !owning.is_empty() && dw_psbt::is_special(&psbt) {
                return Err(PsbtFailure::Invalid(
                    "a special transaction spending the wallet's coins is not broadcast: its payload is not shown for review".into(),
                )
                .into());
            }
            // A hardware wallet's claim on this payment's coins does not
            // hold back the payment itself.
            let claim = hardware::device_claim(&psbt);
            // The coins first: a payment that is handed over meanwhile holds its coin there, or
            // has its sent mark by the next read.
            let mut read = Vec::with_capacity(owning.len());
            for (id, w, _, fence) in &owning {
                let snapshot = this.coin_snapshot_exempt(fence, w, Some(claim), Some(&tx));
                let snapshot = match snapshot.await {
                    Ok(snapshot) => snapshot,
                    Err(e) => return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), e).await),
                };
                let state = crate::wallet_read::info_of(w).await?;
                let core = &state.core_wallet;
                let again = crate::withhold::SentAgain { tx: &tx, origins: false };
                let excluded = this.hub.recovery_exclusions_again(*id, core, again);
                read.push((snapshot, excluded, this.hub.inputs_gone(*id, core, &tx)));
            }
            #[cfg(test)]
            crate::coins::pause_at(&this.coin_fences.pause_psbt_check).await;
            // For every wallet what no wait changes, before anything else is said.
            let mut in_use = Vec::with_capacity(owning.len());
            for (id, ..) in &owning {
                // What becomes of a coin is for each wallet to say that owns it.
                let coins = {
                    let owns = |wallet: &WalletId, coin: &OutPoint| {
                        (owning.iter().filter(|(owner, ..)| owner == wallet))
                            .any(|(_, _, inputs, _)| inputs.iter().any(|(own, ..)| own == coin))
                    };
                    let by_another = |coin: &OutPoint| {
                        (owning.iter()).any(|(other, ..)| other != id && owns(other, coin))
                    };
                    (coins_of(&tx).into_iter())
                        .filter(|coin| owns(id, coin) || !by_another(coin))
                        .collect()
                };
                match this.coins_in_use(&manager, *id, tx.txid(), coins).await {
                    Ok(coins) => in_use.push(coins),
                    Err(e) => return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), e).await),
                }
            }
            // To abandon another payment helps only where nothing else holds a coin back.
            let mut others = coins_of(&tx);
            let (mut held, mut used) = (None, None);
            let wallets = owning.iter().map(|(id, ..)| id);
            for (id, ((snapshot, excluded, gone), in_use)) in wallets.zip(read.iter().zip(in_use)) {
                let free = |coin: &OutPoint| {
                    (snapshot.coins.iter()).any(|c| c.utxo.outpoint == *coin && !c.reserved)
                };
                let listed = in_use.listed.into_iter().filter(|(coin, _)| !free(coin));
                for (coin, by) in listed.chain(in_use.sent) {
                    others.retain(|other| *other != coin);
                    if !matches!(used, Some(PsbtFailure::CoinInUse { can_abandon: false, .. })) {
                        let can_abandon = match this.abandon_offered(&manager, *id, by).await {
                            Ok(offered) => offered,
                            Err(e) => return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), e).await),
                        };
                        used = Some(PsbtFailure::CoinInUse { coin, by, can_abandon });
                    }
                }
                if let Some(coin) = gone.iter().find(|coin| others.contains(coin)) {
                    held = Some(PsbtFailure::CoinHeld(format!(
                        "input {coin} is held: a payment it comes from is out of its block"
                    )));
                }
                let unresolved = this.leases.unresolved_lock_inputs(*id);
                let checked = check_held_inputs(&others, snapshot, excluded, &unresolved);
                held = held.or(checked.err());
            }
            if matches!(used, Some(PsbtFailure::CoinInUse { can_abandon: true, .. })) {
                others = coins_of(&tx);
            }
            let checked = held_lock_input(&others, &this.leases.unresolved_lock_inputs_of_any());
            let refused = held.or(checked.err()).or(used);
            let refused = refused.or((seam.is_none() && !started).then_some(PsbtFailure::NoPeers));
            if let Some(refused) = refused {
                return Err(this.stopped(payment.as_ref(), &psbt, tx.txid(), refused.into()).await);
            }
            // Write each owning wallet's durable sent mark under its coin
            // fence before the transaction can reach peers, matching
            // `TxDraft::mark_sent`.
            let txid = tx.txid();
            let mut marked: Vec<Marked> = Vec::with_capacity(owning.len());
            for (id, _, own_inputs, _) in &owning {
                let own = (own_inputs.iter().cloned())
                    .map(|(coin, value, address)| (coin, Some((value, address))))
                    .collect();
                let failed = match this.store_sent(*id, tx.clone(), own, false).await {
                    Ok((before, again, written)) => {
                        let claimed = (this.hub.history)
                            .read_wallet(id, |h| h.claimed_at_load.contains(&txid));
                        // An abandoned one can be stored as sent although that failed.
                        if written.is_ok() || again.is_some() {
                            let keep = before || claimed;
                            marked.push(Marked { wallet: *id, keep, again });
                        }
                        written.err()
                    }
                    Err(e) => Some(e),
                };
                if let Some(e) = failed {
                    let mut undone = true;
                    for m in marked {
                        if !m.undo(&this, txid).await {
                            undone = false;
                            if let Some(again) = m.again {
                                this.hold_until_a_start(m.wallet, again, false).await;
                            }
                        }
                    }
                    let payment = payment.as_ref().filter(|_| undone);
                    return Err(this.stopped(payment, &psbt, txid, e).await);
                }
            }
            drop(paying);
            let _sending = this.hand_over.again();
            let came = this.hub.answers.now();
            let broadcast_result = {
                #[cfg(test)]
                if let Some(seam) = seam {
                    seam.broadcast(&tx).await
                } else {
                    broadcaster.broadcast(&tx).await
                }
                #[cfg(not(test))]
                {
                    broadcaster.broadcast(&tx).await
                }
            };
            let outcome = match broadcast_result {
                Ok(sent) => Ok(sent),
                Err(BroadcastError::MaybeSent { reason }) => {
                    Err(PsbtFailure::BroadcastUnknown { reason }.into())
                }
                // It may have left before the wallet saw the lock that beat it.
                Err(e @ BroadcastError::Superseded { .. }) => Err(PsbtFailure::BroadcastUnknown {
                    reason: e.to_string(),
                }
                .into()),
                Err(BroadcastError::Rejected { reason }) => {
                    let mut drop_failed = false;
                    for m in marked {
                        if !m.undo(&this, txid).await {
                            drop_failed = true;
                            if let Some(again) = m.again {
                                this.hold_until_a_start(m.wallet, again, true).await;
                            }
                        }
                    }
                    if drop_failed {
                        return Err(super::SendFailure::HeldUntilRestart.into());
                    }
                    let refused = if reason_means_no_peers(&reason) {
                        PsbtFailure::NoPeers
                    } else {
                        PsbtFailure::BroadcastRejected { reason }
                    };
                    return Err(this.stopped(payment.as_ref(), &psbt, txid, refused.into()).await);
                }
            };
            this.hub.note_announced(txid);
            if outcome.is_ok() {
                let payers = marked.iter().map(|m| m.wallet).collect();
                this.note_answered(txid, payers, came).await;
            }
            if outcome.is_ok()
                && let Some((wallet, asks)) = went
            {
                let past = past.unwrap_or_default();
                crate::platform::payee_paid(&this, wallet, &asks.to, &asks.accepted, &past).await;
            }
            for m in marked {
                if let Some(again) = m.again {
                    this.waits_again(m.wallet, again).await;
                }
            }
            if let Some((wallet, payment)) = payment
                && let Err(e) = this.save_send_metadata(wallet, txid.to_string(), &payment.records, payment.policy).await
            {
                tracing::warn!(error = %e, %txid, "storing the payment's message and address-book entries failed");
            }
            for (id, _, _, _) in &owning {
                this.refresh_wallet_state(&manager, *id).await;
                this.hub.pump.mark_balances(*id);
                this.hub.pump.mark_history(*id, None);
            }
            outcome
        })
        .await
    }
}
