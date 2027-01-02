//! The persister platform-wallet is given: `SqlitePersister` with two
//! changes. Its `load` leaves out wallets the user closed (dash-qt "Close
//! Wallet", QT-101), so `load_from_persistor` at open, and again when a
//! wallet is opened, registers only the wallets that should be in memory.
//! Its `store` is the changeset tap (DASHPAY §3.5): what the SQLite
//! persister accepted goes on to `platform::journal`. Every other call goes
//! straight to the SQLite persister.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use dashcore::Txid;
use dpp::prelude::Identifier;
use dw_appdb::AppDb;
use key_wallet::managed_account::transaction_record::TransactionRecord;
use platform_wallet::changeset::changeset::DpnsNameStateEntry;
use platform_wallet::changeset::{
    ClientStartState, ListedCoreTxid, PersistenceCapabilities, PersistenceError,
    PersistenceErrorKind, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet_storage::SqlitePersister;

use crate::WalletId;
use crate::platform::journal::{ChangesetTap, classify};

type RawWalletId = [u8; 32];

pub(crate) struct WalletStore {
    inner: Arc<SqlitePersister>,
    appdb: Arc<AppDb>,
    /// Wallets `load` leaves out.
    unloaded: RwLock<HashSet<RawWalletId>>,
    tap: Arc<ChangesetTap>,
    /// The session's lease table, whose journal keeps the shielded spend
    /// markers (DEC-1057): installed once the session is assembled (the
    /// table is made after this store). Weak: the table outlives no store.
    leases: std::sync::OnceLock<std::sync::Weak<crate::platform::lease::LeaseTable>>,
    /// The session's replay records, told of each committed checkpoint.
    replay: std::sync::OnceLock<std::sync::Weak<crate::replay_record::ReplayRecords>>,
    /// Each wallet's filter checkpoint as `load` last read it.
    loaded_at: std::sync::Mutex<HashMap<RawWalletId, u32>>,
    sweep_committed: std::sync::OnceLock<Box<SweepCommitted>>,
    core_committed: std::sync::OnceLock<Box<CoreCommitted>>,
    cut: std::sync::OnceLock<Box<Cut>>,
    /// See [`Self::spend_writes`].
    spend_writes: std::sync::atomic::AtomicU64,
    /// The records a fork replaced the block of (#1219).
    pub(crate) forks: Arc<crate::fork_marks::ForkMarker>,
    /// Tests: a store the predicate matches fails (`LockPoisoned`) and
    /// reaches neither the SQLite persister nor the tap.
    #[cfg(test)]
    pub(crate) fail_store: std::sync::Mutex<Option<StoreFailure>>,
    /// Tests: runs once, after the store of a wallet's registration.
    #[cfg(test)]
    pub(crate) on_register: std::sync::Mutex<Option<RegisterHook>>,
    /// Tests: the next store the predicate matches waits at the first
    /// barrier, then at the second, before it reaches the persister.
    #[cfg(test)]
    pub(crate) hold_store: std::sync::Mutex<Option<StoreHold>>,
    /// Tests: the next store of an asset lock stops there for good, for a
    /// process that is killed (H-03).
    #[cfg(test)]
    pub(crate) hold_lock: std::sync::Mutex<Option<(LockHold, Arc<crate::coins::TestPause>)>>,
}

type SweepCommitted = dyn Fn(WalletId, &[dashcore::OutPoint]) + Send + Sync;

type CoreCommitted = dyn Fn(WalletId) + Send + Sync;

type Cut = dyn Fn(WalletId, u32, u32) + Send + Sync;

#[cfg(test)]
pub(crate) type StoreHold = (StoreFailure, Arc<(std::sync::Barrier, std::sync::Barrier)>);

/// Where [`WalletStore::hold_lock`] holds the store of an asset lock.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockHold {
    /// Before the dispatch journal records it.
    Signed,
    /// Between the journal's record and `wallet.sqlite`'s row.
    Recorded,
    /// Once both have it.
    Stored,
}

#[cfg(test)]
pub(crate) type StoreFailure = Box<dyn Fn(&PlatformWalletChangeSet) -> bool + Send>;

#[cfg(test)]
pub(crate) type RegisterHook = Box<dyn FnOnce(RawWalletId) + Send>;

impl WalletStore {
    pub(crate) fn new(
        inner: Arc<SqlitePersister>,
        appdb: Arc<AppDb>,
        unloaded: HashSet<RawWalletId>,
        tap: Arc<ChangesetTap>,
        forks: crate::fork_marks::ForkMarker,
    ) -> Self {
        Self {
            inner,
            appdb,
            unloaded: RwLock::new(unloaded),
            tap,
            forks: Arc::new(forks),
            leases: std::sync::OnceLock::new(),
            replay: std::sync::OnceLock::new(),
            loaded_at: Default::default(),
            sweep_committed: Default::default(),
            core_committed: Default::default(),
            cut: Default::default(),
            spend_writes: Default::default(),
            #[cfg(test)]
            fail_store: Default::default(),
            #[cfg(test)]
            on_register: Default::default(),
            #[cfg(test)]
            hold_store: Default::default(),
            #[cfg(test)]
            hold_lock: Default::default(),
        }
    }

    /// Installs the session's lease table (once; a second call is a no-op).
    pub(crate) fn install_leases(&self, leases: &Arc<crate::platform::lease::LeaseTable>) {
        let _ = self.leases.set(Arc::downgrade(leases));
    }

    /// Installs the session's replay records (once).
    pub(crate) fn install_replay(&self, replay: &Arc<crate::replay_record::ReplayRecords>) {
        let _ = self.replay.set(Arc::downgrade(replay));
    }

    pub(crate) fn notify_sweep(
        &self,
        committed: impl Fn(WalletId, &[dashcore::OutPoint]) + Send + Sync + 'static,
    ) {
        let _ = self.sweep_committed.set(Box::new(committed));
    }

    /// Sets what is told of each change to a wallet's coins or heights once it is stored
    /// (once).
    pub(crate) fn notify_core(&self, committed: impl Fn(WalletId) + Send + Sync + 'static) {
        let _ = self.core_committed.set(Box::new(committed));
    }

    /// Sets what is told of each height above which a wallet's blocks were replaced, with the
    /// highest one stored before, before that is stored (once).
    pub(crate) fn notify_cut(&self, cut: impl Fn(WalletId, u32, u32) + Send + Sync + 'static) {
        let _ = self.cut.set(Box::new(cut));
    }

    pub(crate) fn is_unloaded(&self, id: &RawWalletId) -> bool {
        self.unloaded
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .contains(id)
    }

    /// Marks a wallet unloaded (`true`) or loadable. Returns whether the
    /// state changed.
    pub(crate) fn set_unloaded(&self, id: RawWalletId, unloaded: bool) -> bool {
        let mut set = self.unloaded.write().unwrap_or_else(|p| p.into_inner());
        if unloaded {
            set.insert(id)
        } else {
            set.remove(&id)
        }
    }

    /// Wallet `id`'s filter checkpoint when it was last loaded.
    pub(crate) fn loaded_checkpoint(&self, id: &RawWalletId) -> Option<u32> {
        (self.loaded_at.lock().unwrap_or_else(|p| p.into_inner()))
            .get(id)
            .copied()
    }

    /// Writes `claim_swept:` for every swept transaction that spends an
    /// output of its sweep's winner, before that sweep is stored (#797).
    /// A record that cannot be read refuses the store: the sweep is not
    /// saved without the note. A missing record is a sweep of something
    /// already gone, and writes nothing.
    fn note_claim_sweeps(
        &self,
        wallet_id: RawWalletId,
        changeset: &PlatformWalletChangeSet,
    ) -> Result<(), PersistenceError> {
        let Some(core) = changeset.core.as_ref() else {
            return Ok(());
        };
        let mut claims = Vec::new();
        for batch in &core.sweeps {
            for txid in &batch.txids {
                match self.inner.get_core_tx_record(wallet_id, txid) {
                    Ok(Some(record)) => {
                        if (record.transaction.input.iter())
                            .any(|i| i.previous_output.txid == batch.superseded_by)
                        {
                            claims.push(*txid);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if claims.is_empty() {
            return Ok(());
        }
        crate::tx_actions::note_claims_swept(&self.appdb, WalletId(wallet_id), &claims).map_err(
            |e| {
                PersistenceError::backend_with_kind(
                    PersistenceErrorKind::Transient,
                    format!("claim sweep note: {e}"),
                )
            },
        )
    }

    /// How often a batch with spends by blocks, of any wallet, was stored.
    pub(crate) fn spend_writes(&self) -> u64 {
        self.spend_writes.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn unloaded(&self) -> Vec<RawWalletId> {
        let mut v: Vec<RawWalletId> = self
            .unloaded
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .copied()
            .collect();
        v.sort_unstable();
        v
    }
}

/// platform-wallet hands the store every `Received` / `Change` output of a
/// record as a new coin and names in `utxo_credit_verdicts` the ones
/// key-wallet did not credit; the SQLite persister writes them unspent all
/// the same, so the next load gives back a coin the wallet does not hold
/// (#88: one a payment this app sent claims, scanned in a later process).
/// They are left out of the batch's new coins. A verdict that a block beat
/// the coin (`ObservedSpent`: a block spent it; `Doomed`: a block spent an
/// input of its transaction) is evidence, so the coin is stored spent in
/// the same write: a row already stored unspent, by an earlier credit or
/// by an older build, no longer loads as spendable at every start (#1218).
/// `Uncredited` names no evidence and writes no row. A later credit of the
/// coin stores it unspent again, as any other.
fn apply_credit_verdicts(changeset: &mut PlatformWalletChangeSet) {
    use platform_wallet::changeset::changeset::UtxoCreditVerdict;
    let Some(core) = changeset.core.as_mut() else {
        return;
    };
    if core.utxo_credit_verdicts.is_empty() {
        return;
    }
    let verdicts = &core.utxo_credit_verdicts;
    let beaten = |u: &key_wallet::Utxo| {
        matches!(
            verdicts.get(&u.outpoint),
            Some(UtxoCreditVerdict::ObservedSpent { .. } | UtxoCreditVerdict::Doomed)
        )
    };
    let mut spent: Vec<key_wallet::Utxo> = Vec::new();
    for utxos in [&mut core.new_utxos, &mut core.rescan_utxos] {
        spent.extend(utxos.iter().filter(|u| beaten(u)).cloned());
        utxos.retain(|u| !verdicts.contains_key(&u.outpoint));
    }
    for utxo in spent {
        if !(core.spent_utxos.iter()).any(|u| u.outpoint == utxo.outpoint) {
            core.spent_utxos.push(utxo);
        }
    }
}

impl PlatformWalletPersistence for WalletStore {
    fn store_commits_inline(&self) -> bool {
        self.inner.store_commits_inline()
    }

    fn persistence_capabilities(&self) -> PersistenceCapabilities {
        self.inner.persistence_capabilities()
    }

    fn store_transient_is_reissuable(&self) -> bool {
        self.inner.store_transient_is_reissuable()
    }

    fn persists_durably(&self) -> bool {
        self.inner.persists_durably()
    }

    fn stores_dashpay_backfill(&self) -> bool {
        self.replay.get().is_some()
    }

    fn store(
        &self,
        wallet_id: RawWalletId,
        changeset: PlatformWalletChangeSet,
    ) -> Result<(), PersistenceError> {
        let replay = || self.replay.get().and_then(std::sync::Weak::upgrade);
        #[cfg(test)]
        {
            let mut held = self.hold_store.lock().unwrap();
            if (held.as_ref()).is_some_and(|(matches, _)| matches(&changeset)) {
                let (_, barriers) = held.take().unwrap();
                drop(held);
                barriers.0.wait();
                barriers.1.wait();
            }
        }
        #[cfg(test)]
        if (self.fail_store.lock().unwrap().as_ref()).is_some_and(|fails| fails(&changeset)) {
            if changeset.core.is_some()
                && let Some(replay) = replay()
            {
                replay.note_store_failed(WalletId(wallet_id));
                self.forks.followed.forget(WalletId(wallet_id));
            }
            return Err(PersistenceError::LockPoisoned);
        }
        #[cfg(test)]
        let hold_lock = {
            let locks = (changeset.asset_locks.as_ref()).is_some_and(|c| !c.asset_locks.is_empty());
            move |at: LockHold| {
                let mut held = self.hold_lock.lock().unwrap();
                if locks && held.as_ref().is_some_and(|(hold, _)| *hold == at) {
                    let (_, pause) = held.take().unwrap();
                    drop(held);
                    pause.mark_reached();
                    loop {
                        std::thread::park();
                    }
                }
            }
        };
        #[cfg(test)]
        hold_lock(LockHold::Signed);
        // The wallet as the call began: a removal (and a reimport) that
        // overtakes the record below leaves it unjournaled.
        let epoch = self.tap.epoch(WalletId(wallet_id));
        // Classified before the persister takes it, recorded once it has;
        // a funding call's own locks are recorded before (§2a.6).
        let classified = classify(&changeset);
        if let Some(classified) = &classified {
            self.tap.note_signed(WalletId(wallet_id), classified);
        }
        #[cfg(test)]
        hold_lock(LockHold::Recorded);
        #[cfg(test)]
        let registered = changeset.wallet_metadata.is_some();
        let core = changeset.core.is_some();
        let swept = self.inner.store_commits_inline()
            && changeset
                .core
                .as_ref()
                .is_some_and(|c| c.sweeps.iter().any(|s| !s.txids.is_empty()));
        let released: Vec<_> = changeset
            .core
            .iter()
            .flat_map(|c| &c.sweeps)
            .flat_map(|s| s.released_outpoints.iter().copied())
            .collect();
        // Committed when the call returns `Ok` (SQLite's `Immediate` mode).
        let committed = (changeset.core.as_ref())
            .filter(|c| !c.synced_height_is_rewind)
            .and_then(|c| c.synced_height)
            .filter(|_| self.inner.store_commits_inline());
        // The nullifiers a proved scan, or a spend's proved result, found
        // spent (the library's only two sources: sync.rs:761-777,
        // operations.rs:2847-2854): they clear the shielded spend markers
        // once all of a marker's are (DEC-1057), after the persister took
        // them.
        let spent: Vec<[u8; 32]> = (changeset.shielded.as_ref())
            .map(|cs| {
                (cs.nullifiers_spent.iter())
                    .filter(|(id, _)| id.wallet_id == wallet_id)
                    .flat_map(|(_, nullifiers)| nullifiers.iter().copied())
                    .collect()
            })
            .unwrap_or_default();
        let mut changeset = changeset;
        apply_credit_verdicts(&mut changeset);
        if let Err(e) = self.forks.before_store(wallet_id, &changeset) {
            tracing::error!(wallet = %WalletId(wallet_id), error = %e, "a batch with a fork is not stored: the records the fork replaced could not be marked");
            if let Some(replay) = replay() {
                replay.note_store_failed(WalletId(wallet_id));
                self.forks.followed.forget(WalletId(wallet_id));
            }
            return Err(PersistenceError::backend(e));
        }
        if let Some(replay) = replay()
            && let Some(core) = &changeset.core
            && let Err(e) = replay.before_store(WalletId(wallet_id), core)
        {
            tracing::error!(wallet = %WalletId(wallet_id), error = %e, "a batch is not stored: the replay's start could not be lowered to it");
            replay.note_store_failed(WalletId(wallet_id));
            self.forks.followed.forget(WalletId(wallet_id));
            return Err(PersistenceError::backend(e));
        }
        // Stored with the rewind it vouches for, before that is told as done.
        if let Some(covered) = &changeset.dashpay_backfill {
            let id = WalletId(wallet_id);
            let rewind = (changeset.core.as_ref())
                .filter(|c| c.synced_height_is_rewind)
                .and_then(|c| c.synced_height);
            let stored = match replay() {
                Some(replay) => {
                    replay.cover_contacts(id, covered, rewind, self.loaded_checkpoint(&wallet_id))
                }
                None => Err(crate::EngineError::Storage("the session is closed".into())),
            };
            if let Err(e) = stored {
                tracing::warn!(wallet = %id, error = %e, "the contacts scanned for are not stored: they are scanned for again at the next start");
                return Err(PersistenceError::backend(e));
            }
        }
        let mined = crate::fork_marks::mined_again(&changeset);
        let marks = self.forks.seen(wallet_id);
        let fork = (changeset.core.as_ref()).and_then(|c| c.block_spends_truncated_above);
        let height = (changeset.core.as_ref()).and_then(|c| c.synced_height);
        let spends = (changeset.core.as_ref()).is_some_and(|c| {
            !c.block_spends.is_empty() || c.block_spends_truncated_above.is_some()
        });
        let block_spends = (changeset.core.as_ref()).map_or(Vec::new(), |c| c.block_spends.clone());
        // A claim sweep's note lands before the sweep itself (#797): a stop
        // after the sweep is saved still has the note, and a note written
        // for a sweep that then fails names a parent the store still holds.
        self.note_claim_sweeps(wallet_id, &changeset)?;
        if let (Some(fork), Some(cut)) = (fork, self.cut.get()) {
            let read = replay().and_then(|r| r.highest_commit(WalletId(wallet_id)));
            cut(WalletId(wallet_id), fork, read.max(height).unwrap_or(fork));
        }
        if let Err(e) = self.inner.store(wallet_id, changeset) {
            if core && let Some(replay) = replay() {
                replay.note_store_failed(WalletId(wallet_id));
                self.forks.followed.forget(WalletId(wallet_id));
            }
            return Err(e);
        }
        if spends {
            self.spend_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        #[cfg(test)]
        hold_lock(LockHold::Stored);
        self.forks.after_store(wallet_id, mined, &marks);
        self.forks.note_block_spends(wallet_id, fork, &block_spends);
        let highest = replay().and_then(|r| r.highest_commit(WalletId(wallet_id)));
        self.forks
            .follow(wallet_id, fork, committed, highest.max(height));
        if swept && let Some(notify) = self.sweep_committed.get() {
            notify(WalletId(wallet_id), &released);
        }
        if let Some(height) = committed
            && let Some(replay) = replay()
        {
            replay.note(crate::replay_record::ReplayNote::Committed {
                wallet: WalletId(wallet_id),
                height,
            });
        }
        if !spent.is_empty()
            && let Some(leases) = self.leases.get().and_then(std::sync::Weak::upgrade)
        {
            leases.note_spent_nullifiers(WalletId(wallet_id), &spent);
        }
        if core {
            self.tap.core_changed(WalletId(wallet_id));
            if let Some(notify) = self.core_committed.get() {
                notify(WalletId(wallet_id));
            }
        }
        if let Some(classified) = classified {
            #[cfg(test)]
            self.tap.hold_record();
            (self.tap).record(WalletId(wallet_id), epoch, classified, self.inner.as_ref());
        }
        #[cfg(test)]
        if registered && let Some(hook) = self.on_register.lock().unwrap().take() {
            hook(wallet_id);
        }
        Ok(())
    }

    fn flush(&self, wallet_id: RawWalletId) -> Result<(), PersistenceError> {
        self.inner.flush(wallet_id)
    }

    fn persist_tracked_masternodes(
        &self,
        network: dashcore::Network,
        records: &[platform_wallet::masternode::TrackedMasternode],
    ) -> Result<(), PersistenceError> {
        self.inner.persist_tracked_masternodes(network, records)
    }

    fn load_tracked_masternodes(
        &self,
        network: dashcore::Network,
    ) -> Result<Vec<platform_wallet::masternode::TrackedMasternode>, PersistenceError> {
        self.inner.load_tracked_masternodes(network)
    }

    /// The SQLite start state without the unloaded wallets.
    fn load(&self) -> Result<ClientStartState, PersistenceError> {
        let mut state = self.inner.load()?;
        let unloaded = self.unloaded.read().unwrap_or_else(|p| p.into_inner());
        state.wallets.retain(|id, _| !unloaded.contains(id));
        state
            .platform_addresses
            .retain(|id, _| !unloaded.contains(id));
        let mut loaded_at = self.loaded_at.lock().unwrap_or_else(|p| p.into_inner());
        loaded_at.retain(|id, _| state.wallets.contains_key(id));
        for (id, wallet) in &mut state.wallets {
            loaded_at.insert(*id, wallet.wallet_info.metadata.synced_height);
            wallet.dashpay_backfill = crate::contact_coverage::load(&self.appdb, WalletId(*id));
        }
        Ok(state)
    }

    fn get_core_tx_record(
        &self,
        wallet_id: RawWalletId,
        txid: &Txid,
    ) -> Result<Option<TransactionRecord>, PersistenceError> {
        self.inner.get_core_tx_record(wallet_id, txid)
    }

    fn list_wallet_core_txids(
        &self,
        wallet_id: RawWalletId,
    ) -> Result<Option<Vec<ListedCoreTxid>>, PersistenceError> {
        self.inner.list_wallet_core_txids(wallet_id)
    }

    fn get_dpns_name_state(
        &self,
        wallet_id: RawWalletId,
        wallet_identity_id: &Identifier,
        normalized_label: &str,
    ) -> Result<Option<DpnsNameStateEntry>, PersistenceError> {
        self.inner
            .get_dpns_name_state(wallet_id, wallet_identity_id, normalized_label)
    }
}

/// Wallet `id`'s filter checkpoint and birth height as `wallet.sqlite`
/// holds them (read-only); `None` for one it has none of.
pub(crate) fn stored_heights(
    db_path: &std::path::Path,
    id: &RawWalletId,
) -> Result<(Option<u32>, Option<u32>), rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let (synced, birth): (Option<i64>, Option<i64>) = conn.query_row(
        "SELECT (SELECT synced_height FROM core_sync_state WHERE wallet_id = ?1), \
                (SELECT birth_height FROM wallets WHERE wallet_id = ?1)",
        [&id[..]],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let height = |h: Option<i64>| h.and_then(|h| u32::try_from(h).ok());
    Ok((height(synced), height(birth)))
}

/// Ids of every wallet registered in `wallet.sqlite` (read-only).
pub(crate) fn registered_wallet_ids(
    db_path: &std::path::Path,
) -> Result<Vec<RawWalletId>, rusqlite::Error> {
    if !db_path.exists() {
        return Ok(Vec::new());
    }
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut stmt = conn.prepare("SELECT wallet_id FROM wallets")?;
    let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
    let mut out = Vec::new();
    for row in rows {
        if let Ok(id) = RawWalletId::try_from(row?) {
            out.push(id);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use dashcore::{OutPoint, TxOut, Txid};
    use platform_wallet::changeset::changeset::UtxoCreditVerdict;
    use platform_wallet::changeset::{CoreChangeSet, PlatformWalletChangeSet};

    use super::apply_credit_verdicts;

    fn coin(vout: u32) -> key_wallet::Utxo {
        let script =
            dashcore::ScriptBuf::new_p2pkh(&dashcore::PubkeyHash::from_byte_array([7; 20]));
        key_wallet::Utxo::new(
            OutPoint::new(Txid::from_byte_array([1; 32]), vout),
            TxOut {
                value: 1_000 + u64::from(vout),
                script_pubkey: script.clone(),
            },
            dashcore::Address::from_script(&script, dashcore::Network::Regtest).unwrap(),
            10,
            false,
        )
    }

    fn outpoints(utxos: &[key_wallet::Utxo]) -> Vec<OutPoint> {
        utxos.iter().map(|u| u.outpoint).collect()
    }

    /// Every output with a verdict leaves the new coins, whatever the
    /// verdict; the others stay. The ones a block beat join the spent
    /// coins, after the batch's own; `Uncredited` ones do not.
    #[test]
    fn outputs_the_wallet_did_not_credit_are_not_stored_unspent() {
        let mut changeset = PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                new_utxos: (0..4).map(coin).collect(),
                spent_utxos: vec![coin(9)],
                utxo_credit_verdicts: [
                    (coin(1).outpoint, UtxoCreditVerdict::Uncredited),
                    (
                        coin(2).outpoint,
                        UtxoCreditVerdict::ObservedSpent { height: 9 },
                    ),
                    (coin(3).outpoint, UtxoCreditVerdict::Doomed),
                    (coin(5).outpoint, UtxoCreditVerdict::Uncredited),
                ]
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        apply_credit_verdicts(&mut changeset);
        let core = changeset.core.unwrap();
        assert_eq!(outpoints(&core.new_utxos), [coin(0).outpoint]);
        assert_eq!(
            outpoints(&core.spent_utxos),
            [9, 2, 3].map(|v| coin(v).outpoint)
        );
    }

    /// A re-scan's coins are judged the same way: one with a verdict is
    /// left out, one a block beat is stored spent, and the others stay.
    #[test]
    fn rescan_coins_the_wallet_did_not_credit_are_not_stored() {
        let mut changeset = PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                new_utxos: vec![coin(4)],
                rescan_utxos: (0..4).map(coin).collect(),
                utxo_credit_verdicts: [
                    (coin(1).outpoint, UtxoCreditVerdict::Uncredited),
                    (
                        coin(2).outpoint,
                        UtxoCreditVerdict::ObservedSpent { height: 9 },
                    ),
                    (coin(3).outpoint, UtxoCreditVerdict::Doomed),
                ]
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        apply_credit_verdicts(&mut changeset);
        let core = changeset.core.unwrap();
        assert_eq!(outpoints(&core.rescan_utxos), [coin(0).outpoint]);
        assert_eq!(outpoints(&core.new_utxos), [coin(4).outpoint]);
        assert_eq!(
            outpoints(&core.spent_utxos),
            [2, 3].map(|v| coin(v).outpoint)
        );
    }

    /// A coin the batch already spends is not added twice.
    #[test]
    fn a_beaten_coin_the_batch_spends_is_spent_once() {
        let mut changeset = PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                new_utxos: vec![coin(1)],
                spent_utxos: vec![coin(1)],
                utxo_credit_verdicts: [(coin(1).outpoint, UtxoCreditVerdict::Doomed)].into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        apply_credit_verdicts(&mut changeset);
        let core = changeset.core.unwrap();
        assert!(core.new_utxos.is_empty());
        assert_eq!(outpoints(&core.spent_utxos), [coin(1).outpoint]);
    }

    /// Without verdicts, or without a core part, nothing changes.
    #[test]
    fn a_batch_without_verdicts_is_stored_as_given() {
        let mut changeset = PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                new_utxos: (0..2).map(coin).collect(),
                rescan_utxos: vec![coin(3)],
                ..Default::default()
            }),
            ..Default::default()
        };
        apply_credit_verdicts(&mut changeset);
        let core = changeset.core.unwrap();
        assert_eq!(outpoints(&core.new_utxos), [0, 1].map(|v| coin(v).outpoint));
        assert_eq!(outpoints(&core.rescan_utxos), [coin(3).outpoint]);
        assert!(core.spent_utxos.is_empty());

        let mut empty = PlatformWalletChangeSet::default();
        apply_credit_verdicts(&mut empty);
        assert!(empty.core.is_none());
    }
}
