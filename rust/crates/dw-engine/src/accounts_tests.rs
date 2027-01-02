//! Accounts of a wallet: adding, listing, linking and removing them, offline.

use std::collections::BTreeMap;
use std::sync::Arc;

use dashcore::{BlockHash, Transaction};
use dw_vault::{Credential, GrantPurpose};
use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
use zeroize::Zeroizing;

use crate::accounts::{ACCOUNT_OF, accounts_from, default_name};
use crate::{
    AccountOf, DashNetwork, Engine, EngineError, ImportOptions, NetworkSession, WalletId, kill9,
};

const PASS: &[u8] = b"accounts";
const ABANDON: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const LEGAL: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

struct Fx {
    dir: tempfile::TempDir,
    engine: Engine,
    s: Arc<NetworkSession>,
}

impl Fx {
    fn new() -> Self {
        let dir = dw_testutil::private_tempdir();
        let (engine, s) = kill9::engine_at(dir.path(), PASS, true);
        Self { dir, engine, s }
    }

    /// The same data folder in a new engine.
    fn restarted(self) -> Self {
        let Fx { dir, engine, s } = self;
        drop(s);
        engine.block_on(engine.shutdown()).unwrap();
        drop(engine);
        let (engine, s) = kill9::engine_at(dir.path(), PASS, true);
        Self { dir, engine, s }
    }

    fn import(&self, phrase: &str) -> Result<WalletId, EngineError> {
        self.engine.block_on(self.s.import_wallet(
            Zeroizing::new(phrase.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
    }

    fn add(&self, wallet: WalletId) -> Result<WalletId, EngineError> {
        self.engine.block_on(self.s.add_account(wallet, None))
    }

    fn id_at(&self, wallet: WalletId, index: u32) -> WalletId {
        WalletId(self.s.vault().account_ids(&wallet.0).unwrap()[index as usize - 1])
    }

    fn phrase_at(&self, wallet: WalletId, index: u32) -> String {
        let secret = self.s.vault().account_secret(&wallet.0, index).unwrap();
        String::from_utf8(secret.mnemonic.to_vec()).unwrap()
    }

    /// Removes `id` as a screen that shows its accounts does.
    fn remove(&self, id: WalletId) -> Result<(), EngineError> {
        let named = (self.s.wallet_load_states().unwrap().iter())
            .filter(|w| w.account.is_some_and(|of| of.wallet_id == id))
            .map(|w| w.wallet_id)
            .collect();
        self.remove_naming(id, named, PASS)
    }

    fn remove_naming(
        &self,
        id: WalletId,
        named: Vec<WalletId>,
        pass: &[u8],
    ) -> Result<(), EngineError> {
        let wipe = (self.s.vault())
            .authorize(
                GrantPurpose::Wipe,
                Some(&id.0),
                Credential::Passphrase(pass),
            )
            .unwrap();
        (self.engine).block_on(self.s.remove_wallet_and_accounts(id, wipe.id, named))
    }

    /// "Forgot passphrase" with `phrase`, the one of `wallet`: every other
    /// wallet loses its keys. The passphrase is "new" from then on.
    fn recover(&self, wallet: WalletId, phrase: &str) -> Vec<[u8; 32]> {
        let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
        (self.engine)
            .block_on((self.s).recover_vault(wallet.0, words(phrase), words(""), words("new")))
            .unwrap()
    }

    /// The locked vault opens with `pass` and shows each wallet's phrase.
    fn opens_with(&self, pass: &[u8], phrases: &[(WalletId, &str)]) {
        let vault = self.s.vault();
        vault.lock();
        vault.unlock(pass, dw_vault::UnlockScope::Full).unwrap();
        for (id, phrase) in phrases {
            let grant = vault
                .authorize(
                    GrantPurpose::RevealSecret,
                    Some(&id.0),
                    Credential::Passphrase(pass),
                )
                .unwrap();
            let shown = vault.reveal_mnemonic(&id.0, &grant.id).unwrap();
            assert_eq!(shown.phrase[..], *phrase.as_bytes());
        }
    }

    /// Only `ids` count as read through from now on.
    fn read_through(&self, ids: &[WalletId]) {
        *self.s.accounts_read.lock().unwrap() = ids.iter().copied().collect();
    }

    fn link(&self, id: WalletId) -> Option<(WalletId, u32)> {
        (self.s.wallet_info(&id).unwrap().account).map(|of| (of.wallet_id, of.index))
    }

    fn listed(&self) -> Vec<WalletId> {
        (self.s.wallet_infos().unwrap().iter())
            .map(|w| w.wallet_id)
            .collect()
    }

    /// Gives `id` a payment in `context`, to its first address.
    fn transaction(&self, id: WalletId, context: TransactionContext) {
        self.payment_at(id, 0, context);
    }

    /// Gives `id` a payment in `context`, to its receive address `index`.
    fn payment_at(&self, id: WalletId, index: u32, context: TransactionContext) {
        use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
        let s = Arc::clone(&self.s);
        let found = self.s.on_runtime(async move {
            let wallet = s.manager()?.get_wallet(&id.0).await.unwrap();
            // As a file from Dash Core that went so far does.
            let state = crate::compat::ImportedState {
                issued: Some((index + 1, 0)),
                ..Default::default()
            };
            s.cover_imported_range(&*s.manager()?, id, &state).await?;
            let state = crate::wallet_read::info_of(&wallet).await?;
            let account = &state.core_wallet.accounts.standard_bip44_accounts[&0];
            let pools = account.managed_account_type().address_pools();
            Ok(pools[0].address_at_index(index).expect("derived"))
        });
        let address = self.engine.block_on(found).unwrap();
        let tx = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![],
            output: vec![dashcore::TxOut {
                value: 1,
                script_pubkey: address.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let entry = crate::history::TxEntry {
            tx: tx.clone(),
            context,
            instant_locked: false,
            first_seen: None,
            own_inputs: BTreeMap::new(),
            abandoned: false,
        };
        (self.s.hub.history).with_wallet(id, |h| h.txs.insert(tx.txid(), entry));
    }
}

fn chain_locked() -> TransactionContext {
    TransactionContext::InChainLockedBlock(BlockInfo::new(7, BlockHash::all_zeros(), 1))
}

#[test]
fn accounts_are_wallets_of_their_own_numbered_from_the_phrase() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let (first, second) = (fx.add(wallet).unwrap(), fx.add(wallet).unwrap());
    assert_eq!(first, fx.id_at(wallet, 1));
    assert_eq!(second, fx.id_at(wallet, 2));
    assert_eq!(fx.listed(), [wallet, first, second]);
    assert_eq!(fx.link(wallet), None);
    assert_eq!(fx.link(first), Some((wallet, 1)));
    assert_eq!(fx.link(second), Some((wallet, 2)));
    let info = fx.s.wallet_info(&second).unwrap();
    assert_eq!(
        (info.name.as_str(), info.custom_name),
        ("Account 3", None),
        "the wallet is its first account"
    );
    let states = fx.s.wallet_load_states().unwrap();
    assert_eq!(states[1].account, info_of(wallet, 1));

    let named = fx.engine.block_on(fx.s.rename_wallet(first, "Work".into()));
    named.unwrap();
    (fx.engine.block_on(fx.s.rename_wallet(first, " ".into()))).unwrap();
    assert_eq!(fx.s.wallet_info(&first).unwrap().name, default_name(1));
}

fn info_of(wallet_id: WalletId, index: u32) -> Option<AccountOf> {
    Some(AccountOf { wallet_id, index })
}

/// Only "Add account" makes the link: a backup doesn't carry it, and the
/// wallet that comes after it makes none.
#[test]
fn a_backup_never_says_what_it_is_an_account_of() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let file = fx.dir.path().join("a.dwbackup");
    (fx.engine
        .block_on(fx.s.backup_wallet(account, file.clone(), None)))
    .unwrap();

    let other = Fx::new();
    let pass = Some(Zeroizing::new(PASS.to_vec()));
    let restored = (other.engine)
        .block_on(other.s.restore_backup(file, pass))
        .unwrap();
    assert_eq!(restored, [account]);
    assert_eq!(other.link(account), None, "a wallet of its own there");
    assert_eq!(other.import(ABANDON).unwrap(), wallet);
    assert_eq!(other.link(account), None, "also beside its wallet");
}

#[test]
fn a_wallet_without_its_phrase_and_an_account_have_none() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    assert!(matches!(fx.add(account), Err(EngineError::NoAccounts)));

    let raw = (fx.engine)
        .block_on(fx.s.import_key_material(
            crate::KeyMaterial::HdSeed(Zeroizing::new(vec![7; 64])),
            ImportOptions::default(),
        ))
        .unwrap();
    assert!(matches!(
        fx.add(raw.wallet_id),
        Err(EngineError::NoAccounts)
    ));
    let xpub = (fx.engine.block_on(fx.s.account_xpub(wallet, 0)))
        .unwrap()
        .xpub;
    fx.remove(wallet).unwrap();
    let watched = (fx.engine)
        .block_on(fx.s.import_watch_only(xpub, Default::default()))
        .unwrap();
    assert!(matches!(fx.add(watched), Err(EngineError::NoAccounts)));
}

/// Three empty accounts are all a restore looks at, so a fourth needs one of
/// them to be used for good: a payment that can still vanish is not that.
#[test]
fn an_account_past_a_restores_reach_is_refused() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    fx.read_through(&accounts);
    assert!(matches!(fx.add(wallet), Err(EngineError::EmptyAccounts)));
    for context in [
        TransactionContext::Mempool,
        TransactionContext::InBlock(BlockInfo::new(7, BlockHash::all_zeros(), 1)),
    ] {
        fx.transaction(accounts[0], context);
        assert!(matches!(fx.add(wallet), Err(EngineError::EmptyAccounts)));
    }
    fx.transaction(accounts[0], chain_locked());
    let fourth = fx.add(wallet).unwrap();
    assert_eq!(fourth, fx.id_at(wallet, 4));
    fx.read_through(&[accounts[1], accounts[2], fourth]);
    assert!(matches!(fx.add(wallet), Err(EngineError::EmptyAccounts)));
}

/// An account that isn't read through may have been used, so it is never the
/// reason to call the last ones empty; offline none is.
#[test]
fn the_last_accounts_are_not_called_empty_before_each_is_read_through() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    assert!(matches!(
        fx.add(wallet),
        Err(EngineError::AccountsNotSynced)
    ));
    for missing in 0..3 {
        let read: Vec<_> = (0..3)
            .filter(|i| *i != missing)
            .map(|i| accounts[i])
            .collect();
        fx.read_through(&read);
        assert!(matches!(
            fx.add(wallet),
            Err(EngineError::AccountsNotSynced)
        ));
    }
    // One before the last used doesn't matter.
    fx.transaction(accounts[1], chain_locked());
    let (fourth, fifth) = (fx.add(wallet).unwrap(), fx.add(wallet).unwrap());
    fx.read_through(&[accounts[2], fourth, fifth]);
    assert!(matches!(fx.add(wallet), Err(EngineError::EmptyAccounts)));
}

/// On a restored wallet they come back in order: two empty ones don't keep
/// the used one after them, nor those after it, out of reach.
#[test]
fn a_used_account_after_empty_ones_is_reached() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    assert_eq!(accounts[2], fx.id_at(wallet, 3), "the screens' Account 4");
    fx.transaction(accounts[2], chain_locked());
    for index in 4..=6 {
        assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, index));
    }
}

/// The next account takes the lowest number that isn't here, so a number a
/// removal left is filled first, whatever was used after it, and what comes
/// after it stays in reach.
#[test]
fn a_gap_a_removal_left_is_filled_first_and_keeps_no_account_out_of_reach() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let mut accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    fx.transaction(accounts[2], chain_locked());
    accounts.extend((0..3).map(|_| fx.add(wallet).unwrap()));
    fx.transaction(accounts[5], chain_locked());
    for gone in [0, 2, 4] {
        fx.remove(accounts[gone]).unwrap();
    }
    for back in [0, 2] {
        assert_eq!(fx.add(wallet).unwrap(), accounts[back]);
    }
    // What a removal forgot is found again by the account's own sync.
    assert!(matches!(
        fx.add(wallet),
        Err(EngineError::AccountsNotSynced)
    ));
    fx.transaction(accounts[2], chain_locked());
    assert_eq!(fx.add(wallet).unwrap(), accounts[4]);
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 7));
}

#[test]
fn an_account_is_read_through_only_with_every_answer() {
    use crate::accounts::read_to_now;
    use crate::platform::{DashPayStatus, NoIdentityReason};
    let none = |reason| DashPayStatus::NoIdentity { reason };
    let absent = none(None);
    assert!(read_to_now(Some(9), Some(9), Some(&absent)));
    assert!(!read_to_now(None, Some(9), Some(&absent)), "offline");
    assert!(!read_to_now(Some(9), None, Some(&absent)));
    assert!(!read_to_now(Some(9), Some(8), Some(&absent)));
    assert!(!read_to_now(Some(9), Some(9), None));
    let ready = DashPayStatus::Ready { main: "a".into() };
    assert!(read_to_now(Some(9), Some(9), Some(&ready)));
    for reason in [
        NoIdentityReason::WatchOnly,
        NoIdentityReason::WaitingForSync,
    ] {
        assert!(!read_to_now(Some(9), Some(9), Some(&none(Some(reason)))));
    }
}

/// A restore isn't shown to find a Shielded note that was spent before it, so
/// one doesn't let the next account be added.
#[test]
fn a_shielded_note_is_no_evidence_of_use() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    fx.read_through(&accounts);
    let db = Arc::clone(&fx.s.live().unwrap().appdb);
    crate::platform::shielded_pool::write_rest_clock(&db, accounts[0], &[[7; 32]], (1, 1), true)
        .unwrap();
    assert!(crate::platform::shielded_pool::had_notes(&db, accounts[0]).unwrap());
    assert!(matches!(fx.add(wallet), Err(EngineError::EmptyAccounts)));
}

/// What was known of an account when it closed still counts.
#[test]
fn a_closed_account_still_counts_as_used() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    fx.transaction(accounts[2], chain_locked());
    (fx.engine.block_on(fx.s.unload_wallet(accounts[2]))).unwrap();
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 4));
}

#[test]
fn a_removed_account_comes_back_at_its_number() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let (first, second) = (fx.add(wallet).unwrap(), fx.add(wallet).unwrap());
    fx.remove(first).unwrap();
    assert_eq!(fx.listed(), [wallet, second]);
    assert!(!fx.s.vault().has_wallet_secret(&first.0));
    assert_eq!(fx.add(wallet).unwrap(), first);
    assert_eq!(fx.link(first), Some((wallet, 1)));
}

/// One grant, for the wallet, takes its accounts along, and another wallet
/// stays. A closed account refuses it before anything changes.
#[test]
fn a_wallet_goes_with_its_accounts() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let (first, second) = (fx.add(wallet).unwrap(), fx.add(wallet).unwrap());
    (fx.engine.block_on(fx.s.unload_wallet(second))).unwrap();
    assert!(matches!(
        fx.remove(wallet),
        Err(EngineError::AccountClosed(id)) if id == second.to_string()
    ));
    assert_eq!(fx.listed(), [wallet, other, first]);
    (fx.engine.block_on(fx.s.load_wallet(second))).unwrap();
    fx.remove(wallet).unwrap();
    assert_eq!(fx.listed(), [other]);
    assert_eq!(
        fx.s.vault().status().wallets_with_secrets.len(),
        1,
        "only the other wallet's keys are left"
    );
}

/// Nobody's keys go unnamed: a list that isn't exactly the accounts there are,
/// an old screen's empty one too, refuses the removal before anything changes.
#[test]
fn a_wallet_with_accounts_goes_only_when_each_was_named() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let (first, second) = (fx.add(wallet).unwrap(), fx.add(wallet).unwrap());
    for named in [
        vec![],
        vec![first],
        vec![first, second, other],
        vec![first, other],
    ] {
        assert!(matches!(
            fx.remove_naming(wallet, named, PASS),
            Err(EngineError::AccountsChanged)
        ));
        assert_eq!(fx.listed(), [wallet, other, first, second]);
        assert_eq!(fx.s.vault().status().wallets_with_secrets.len(), 4);
    }
    fx.remove_naming(wallet, vec![second, first], PASS).unwrap();
    assert_eq!(fx.listed(), [other]);
}

/// Without its wallet's phrase here an account is a wallet of its own: the
/// wallet goes, and the account stays with its keys.
#[test]
fn a_wallet_without_its_phrase_goes_without_its_accounts() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let account = fx.add(wallet).unwrap();
    let file = fx.dir.path().join("a.dwbackup");
    (fx.engine
        .block_on(fx.s.backup_wallet(account, file.clone(), None)))
    .unwrap();
    assert_eq!(fx.recover(other, LEGAL).len(), 2);
    let pass = Some(Zeroizing::new(PASS.to_vec()));
    (fx.engine.block_on(fx.s.restore_backup(file, pass))).unwrap();
    assert!(fx.s.vault().has_wallet_secret(&account.0));
    assert_eq!(fx.link(account), None, "a wallet of its own");

    fx.remove_naming(wallet, vec![], b"new").unwrap();
    assert!(!fx.listed().contains(&wallet));
    assert!(fx.listed().contains(&account));
    assert!(fx.s.vault().has_wallet_secret(&account.0));
}

/// An account whose rows couldn't be deleted keeps its wallet, and the next
/// try ends it: after a restart nothing of either is left.
#[test]
fn a_failed_account_removal_keeps_the_wallet() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let dir = fx.s.data_dir().to_path_buf();
    crate::wallets::FAIL_DELETE_IN.lock().unwrap().push(dir);
    assert!(fx.remove(wallet).is_err());
    assert!(fx.s.vault().has_wallet_secret(&wallet.0));
    assert!(!fx.s.vault().has_wallet_secret(&account.0));
    assert_eq!(fx.listed(), [wallet]);

    fx.remove(wallet).unwrap();
    assert_eq!(fx.s.account_rows(wallet).unwrap(), []);
    assert_eq!(fx.restarted().listed(), []);
}

/// So does the next try after a restart, which lists the account again.
#[test]
fn a_failed_account_removal_is_ended_after_a_restart() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let data = fx.s.data_dir().to_path_buf();
    crate::wallets::FAIL_DELETE_IN.lock().unwrap().push(data);
    assert!(fx.remove(wallet).is_err());

    let fx = fx.restarted();
    assert_eq!(fx.listed(), [wallet, account]);
    assert!(!fx.s.vault().has_wallet_secret(&account.0));
    assert!(matches!(
        fx.remove_naming(wallet, vec![], PASS),
        Err(EngineError::AccountsChanged)
    ));
    fx.remove(wallet).unwrap();
    assert_eq!(fx.s.account_rows(wallet).unwrap(), []);
    assert_eq!(fx.restarted().listed(), []);
}

/// What ends a removal deletes only what an earlier one left: not an account
/// that came back meanwhile, nor one of another wallet.
#[test]
fn what_an_earlier_removal_left_is_all_that_is_deleted() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let (account, others) = (fx.add(wallet).unwrap(), fx.add(other).unwrap());
    for id in [wallet, other] {
        let data = fx.s.data_dir().to_path_buf();
        crate::wallets::FAIL_DELETE_IN.lock().unwrap().push(data);
        assert!(fx.remove(id).is_err());
    }
    assert_eq!(fx.add(other).unwrap(), others);
    assert_eq!(fx.link(others), Some((other, 1)));
    fx.remove(wallet).unwrap();
    assert!(!fx.s.added_accounts().unwrap().contains(&account));
    let fx = fx.restarted();
    assert_eq!(fx.listed(), [other, others]);
    assert!(fx.s.vault().has_wallet_secret(&others.0));
}

/// A new passphrase set with another wallet's phrase leaves a wallet and its
/// accounts without keys; the wallet's phrase brings all of them back.
#[test]
fn accounts_get_their_keys_back_with_their_wallets_phrase() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let account = fx.add(wallet).unwrap();
    let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
    let lost = (fx.engine)
        .block_on(fx.s.recover_vault(other.0, words(LEGAL), words(""), words("new")))
        .unwrap();
    assert_eq!(lost.len(), 2);
    assert_eq!(fx.import(ABANDON).unwrap(), wallet);
    assert!(fx.s.vault().has_wallet_secret(&account.0));
    assert_eq!(fx.link(account), Some((wallet, 1)));
}

/// A closed account can't get its keys back. That keeps no other from theirs,
/// and "Add account" says which one is closed until it is open.
#[test]
fn a_closed_account_without_keys_keeps_no_other_from_theirs() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let (first, second) = (fx.add(wallet).unwrap(), fx.add(wallet).unwrap());
    (fx.engine.block_on(fx.s.unload_wallet(first))).unwrap();
    assert_eq!(fx.recover(other, LEGAL).len(), 3);
    assert_eq!(fx.import(ABANDON).unwrap(), wallet);
    assert!(!fx.s.vault().has_wallet_secret(&first.0));
    assert!(fx.s.vault().has_wallet_secret(&second.0));
    assert!(matches!(
        fx.add(wallet),
        Err(EngineError::AccountClosed(id)) if id == first.to_string()
    ));
    (fx.engine.block_on(fx.s.load_wallet(first))).unwrap();
    assert_eq!(fx.add(wallet).unwrap(), first);
    assert!(fx.s.vault().has_wallet_secret(&first.0));
}

/// A new passphrase set with the wallet's own phrase keeps its accounts.
#[test]
fn a_recovery_with_the_wallets_phrase_keeps_its_accounts() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
    let lost = (fx.engine)
        .block_on(fx.s.recover_vault(wallet.0, words(ABANDON), words(""), words("new")))
        .unwrap();
    assert!(lost.is_empty());
    assert!(!fx.s.wallet_info(&account).unwrap().watch_only);
}

/// Only an account's own number is its default name: a wallet the user called
/// "Account 2" before names were marked as chosen keeps it as theirs.
#[test]
fn an_accounts_number_is_a_default_name_only_for_that_account() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let db = Arc::clone(&fx.s.live().unwrap().appdb);
    let chosen = |id, name| crate::wallets::infer_custom_name(&db, &id, name);
    assert_eq!(chosen(account, "Account 2"), None);
    assert_eq!(chosen(account, "Account 3").as_deref(), Some("Account 3"));
    assert_eq!(chosen(wallet, "Account 2").as_deref(), Some("Account 2"));
}

/// Released rows are read by every later version.
#[test]
fn the_stored_link_is_pinned() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let scope = dw_appdb::local_scope(&account.to_string());
    let db = Arc::clone(&fx.s.live().unwrap().appdb);
    let row = || db.setting(&scope, ACCOUNT_OF).unwrap();
    assert_eq!(row().unwrap(), format!("1:{wallet}:1"));
    for odd in [
        "2:x:1",
        "1:x:1",
        &format!("1:{wallet}:0"),
        &format!("1:{wallet}:21"),
    ] {
        db.set_setting(&scope, ACCOUNT_OF, Some(odd)).unwrap();
        assert_eq!(fx.link(account), None, "{odd}");
    }
}

/// An account is scanned from when accounts began, or from the wallet's
/// making on this device; never from a birth the user gave.
#[test]
fn an_account_is_scanned_from_when_accounts_began() {
    assert_eq!(accounts_from(&DashNetwork::Mainnet), 2_598_000);
    assert_eq!(accounts_from(&DashNetwork::Testnet), 1_621_000);
    let fx = Fx::new();
    let restored = (fx.engine)
        .block_on(fx.s.import_wallet(
            Zeroizing::new(ABANDON.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(500),
                ..Default::default()
            },
        ))
        .unwrap();
    let account = fx.add(restored).unwrap();
    let birth = |id| fx.s.wallet_info(&id).unwrap().birth_height;
    assert_eq!(birth(restored), Some(500));
    assert_eq!(birth(account), Some(0));
    let undated = (fx.engine)
        .block_on(fx.s.import_wallet(
            Zeroizing::new(LEGAL.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    assert_eq!(birth(fx.add(undated).unwrap()), Some(0), "never from now");
}

/// Added by its own words, a wallet stays one of its own, whatever wallet they
/// derive from and whichever came first; its number is taken. Removed, the
/// wallet's "Add account" brings it as an account.
#[test]
fn a_wallet_added_by_its_own_words_stays_one() {
    let source = Fx::new();
    let parent = source.import(ABANDON).unwrap();
    let (first, second) = (source.phrase_at(parent, 1), source.phrase_at(parent, 2));

    let fx = Fx::new();
    let before = fx.import(&first).unwrap();
    let wallet = fx.import(ABANDON).unwrap();
    let after = fx.import(&second).unwrap();
    assert_eq!((fx.link(before), fx.link(after)), (None, None));
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 3));
    fx.remove(before).unwrap();
    assert_eq!(fx.add(wallet).unwrap(), before);
    assert_eq!(fx.link(before), Some((wallet, 1)));

    // Nor does what an addition that failed left link it.
    let of = AccountOf {
        wallet_id: wallet,
        index: 4,
    };
    let fourth = fx.id_at(wallet, 4);
    fx.engine
        .block_on(fx.s.store_account_of(fourth, of))
        .unwrap();
    assert_eq!(fx.import(&fx.phrase_at(wallet, 4)).unwrap(), fourth);
    assert_eq!(fx.link(fourth), None);
}

/// An unfinished account, its seed in the vault, entered by its own words:
/// while that fails, its wallet still isn't removed without it. Once it is
/// there it is a wallet of its own.
#[test]
fn an_unfinished_account_is_named_until_its_own_words_add_it() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let (account, words) = (fx.id_at(wallet, 1), fx.phrase_at(wallet, 1));
    let of = AccountOf {
        wallet_id: wallet,
        index: 1,
    };
    (fx.engine.block_on(fx.s.store_account_of(account, of))).unwrap();
    let secret = fx.s.vault().account_secret(&wallet.0, 1).unwrap();
    (fx.s.vault().store_wallet_secret(&account.0, &secret)).unwrap();

    let dir = fx.s.data_dir().to_path_buf();
    (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap()).push(dir);
    assert!(fx.import(&words).is_err());
    assert!(matches!(
        fx.remove(wallet),
        Err(EngineError::AccountUnfinished(1))
    ));

    assert_eq!(fx.import(&words).unwrap(), account);
    assert_eq!(fx.link(account), None);
    fx.remove(wallet).unwrap();
    assert_eq!(fx.listed(), [account]);
    assert!(fx.s.vault().has_wallet_secret(&account.0));
}

/// "Forgot passphrase" with the wallet's phrase keeps the accounts added here;
/// one that came by its own words is another wallet, and loses its keys.
#[test]
fn a_recovery_keeps_only_the_accounts_added_here() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let words = fx.phrase_at(wallet, 2);
    let separate = fx.import(&words).unwrap();
    let account = fx.add(wallet).unwrap();
    assert_eq!(fx.recover(wallet, ABANDON), [separate.0]);
    assert!(fx.s.vault().has_wallet_secret(&account.0));
    assert!(!fx.s.vault().has_wallet_secret(&separate.0));
}

/// A wallet that came by its own words gets its own accounts' keys back with
/// them, also beside the wallet it derives from.
#[test]
fn a_separate_wallets_own_accounts_get_their_keys_back() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let words = fx.phrase_at(wallet, 1);
    let separate = fx.import(&words).unwrap();
    let below = fx.add(separate).unwrap();
    let other = fx.import(LEGAL).unwrap();
    assert_eq!(fx.recover(other, LEGAL).len(), 3);
    assert_eq!(fx.import(ABANDON).unwrap(), wallet);
    assert!(!fx.s.vault().has_wallet_secret(&below.0));
    assert_eq!(fx.import(&words).unwrap(), separate);
    assert!(fx.s.vault().has_wallet_secret(&below.0));
    assert_eq!(fx.link(below), Some((separate, 1)));
}

/// What is used past a gap that stops a restore is no evidence: everything
/// "Add account" offered on the first device is reached on the second.
#[test]
fn use_past_a_restores_reach_lets_nothing_more_be_added() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let words = fx.phrase_at(wallet, 5);
    let far = fx.import(&words).unwrap();
    fx.transaction(far, chain_locked());
    let first = fx.add(wallet).unwrap();
    fx.transaction(first, chain_locked());
    let mut offered = vec![first];
    offered.extend((0..3).map(|_| fx.add(wallet).unwrap()));
    assert!(matches!(
        fx.add(wallet),
        Err(EngineError::AccountsNotSynced)
    ));

    let second = Fx::new();
    assert_eq!(second.import(ABANDON).unwrap(), wallet);
    for account in offered {
        assert_eq!(second.add(wallet).unwrap(), account);
        if account == first {
            second.transaction(account, chain_locked());
        }
    }
}

/// Only a payment to an address that a restore watches from the start counts:
/// one that a raised lookahead reached isn't found again.
#[test]
fn a_payment_past_a_restores_addresses_is_no_evidence() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let accounts: Vec<_> = (0..3).map(|_| fx.add(wallet).unwrap()).collect();
    let gap = crate::keys::CORE_COMPAT_LOOKAHEAD;
    fx.payment_at(accounts[0], gap, chain_locked());
    assert!(matches!(
        fx.add(wallet),
        Err(EngineError::AccountsNotSynced)
    ));
    fx.payment_at(accounts[0], gap - 1, chain_locked());
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 4));
}

/// A recovery doesn't wait for the lock that adding a wallet holds, which
/// would stall a network switch. An account whose wallet's phrase went with
/// it isn't stored.
#[test]
fn a_recovery_waits_for_no_wallet_being_added() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let adding = fx.engine.block_on(fx.s.wallet_lifecycle.hold());
    assert_eq!(fx.recover(other, LEGAL), [wallet.0]);
    drop(adding);
    assert!(matches!(fx.add(wallet), Err(EngineError::NoAccounts)));
}

/// Makes the text of `account`'s row `value`, which may be no text.
fn set_account_row(fx: &Fx, account: WalletId, value: &[u8]) {
    let scope = dw_appdb::local_scope(&account.to_string());
    let stored = rusqlite::Connection::open(fx.s.data_dir().join(dw_appdb::APP_DB_FILE))
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO settings_kv (scope, key, value) VALUES (?1, ?2, CAST(?3 AS TEXT))",
            rusqlite::params![scope, ACCOUNT_OF, value],
        )
        .unwrap();
    assert_eq!(stored, 1);
}

fn rename_table(fx: &Fx, from: &str, to: &str) {
    rusqlite::Connection::open(fx.s.data_dir().join(dw_appdb::APP_DB_FILE))
        .unwrap()
        .execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
        .unwrap();
}

/// A recovery that can't read which accounts the wallet has changes nothing:
/// the vault it would replace still opens, and the next try keeps them all.
#[test]
fn a_recovery_that_cannot_read_the_accounts_replaces_nothing() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.add(wallet).unwrap();
    let words_of = fx.phrase_at(wallet, 1);
    let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
    rename_table(&fx, "settings_kv", "kept_aside");
    let recovery = (fx.s).recover_vault(wallet.0, words(ABANDON), words(""), words("new"));
    let refused = fx.engine.block_on(recovery);
    rename_table(&fx, "kept_aside", "settings_kv");
    assert!(
        matches!(refused, Err(EngineError::AccountsUnread(_))),
        "{refused:?}"
    );
    fx.opens_with(PASS, &[(wallet, ABANDON), (account, &words_of)]);
    assert!(fx.recover(wallet, ABANDON).is_empty());
    fx.opens_with(b"new", &[(wallet, ABANDON), (account, &words_of)]);
    assert_eq!(fx.link(account), Some((wallet, 1)));
}

/// Without an account the recovery doesn't ask: it works as it did while the
/// app's database can't be read.
#[test]
fn a_recovery_without_accounts_needs_no_account_rows() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    rename_table(&fx, "settings_kv", "kept_aside");
    let lost = fx.recover(wallet, ABANDON);
    rename_table(&fx, "kept_aside", "settings_kv");
    assert_eq!(lost, [other.0]);
    assert!(fx.s.vault().has_wallet_secret(&wallet.0));
}

/// An account whose row this version can't read keeps its keys: one in
/// another format, and one that isn't even text.
#[test]
fn a_recovery_keeps_an_account_whose_row_does_not_parse() {
    for value in [&b"2:later"[..], b"\xff\xfe"] {
        let fx = Fx::new();
        let wallet = fx.import(ABANDON).unwrap();
        let account = fx.add(wallet).unwrap();
        set_account_row(&fx, account, value);
        assert!(fx.recover(wallet, ABANDON).is_empty(), "{value:?}");
        assert!(fx.s.vault().has_wallet_secret(&account.0), "{value:?}");
    }
}

/// An addition that a recovery overtakes between the account's row and its
/// seed: with its wallet's phrase the account is there with both, under the
/// new passphrase; with another wallet's phrase neither is.
#[test]
fn a_recovery_between_an_accounts_row_and_its_seed_keeps_both_or_neither() {
    use crate::keys::{AT_IMPORT_POINT, IMPORT_ROWS};
    for kept in [true, false] {
        let fx = Fx::new();
        let wallet = fx.import(ABANDON).unwrap();
        let other = fx.import(LEGAL).unwrap();
        let (account, words_of) = (fx.id_at(wallet, 1), fx.phrase_at(wallet, 1));
        let (at_rows, reached) = std::sync::mpsc::channel();
        let (go_on, recovered) = std::sync::mpsc::channel::<()>();
        let (recovered, s) = (std::sync::Mutex::new(recovered), Arc::clone(&fx.s));
        *AT_IMPORT_POINT.lock().unwrap() = Some(Box::new(move |at| {
            let ours = || (s.added_accounts()).is_ok_and(|ids| ids.contains(&account));
            if at == IMPORT_ROWS && ours() && at_rows.send(()).is_ok() {
                recovered.lock().unwrap().recv().unwrap();
            }
        }));
        let s = Arc::clone(&fx.s);
        let adding =
            fx.s.rt
                .spawn(async move { s.add_account(wallet, None).await });
        reached.recv().unwrap();
        drop(reached);
        let lost = match kept {
            true => fx.recover(wallet, ABANDON),
            false => fx.recover(other, LEGAL),
        };
        assert_eq!(lost, [if kept { other.0 } else { wallet.0 }]);
        go_on.send(()).unwrap();
        let added = fx.engine.block_on(adding).unwrap();
        *AT_IMPORT_POINT.lock().unwrap() = None;
        if kept {
            assert_eq!(added.unwrap(), account);
            assert_eq!(fx.link(account), Some((wallet, 1)));
            fx.opens_with(b"new", &[(wallet, ABANDON), (account, &words_of)]);
        } else {
            assert!(
                matches!(
                    added,
                    Err(EngineError::Vault(dw_vault::VaultError::NoSecret))
                ),
                "{added:?}"
            );
            assert!(!fx.s.vault().holds_wallet_secret(&account.0).unwrap());
            assert!(!fx.s.added_accounts().unwrap().contains(&account));
            fx.opens_with(b"new", &[(other, LEGAL)]);
        }
    }
}

/// An account added after a recovery began and before it replaced the vault
/// keeps its keys.
#[test]
fn an_account_added_while_a_recovery_waits_keeps_its_keys() {
    use std::future::Future;
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
    let waits = fx.engine.block_on(fx.s.payment_auth.lock());
    let mut recovery =
        Box::pin(fx.s.recover_vault(wallet.0, words(ABANDON), words(""), words("new")));
    let first = fx.engine.block_on(std::future::poll_fn(|cx| {
        std::task::Poll::Ready(recovery.as_mut().poll(cx).is_pending())
    }));
    assert!(first, "it waits for the payment setting");
    let account = fx.add(wallet).unwrap();
    let words_of = fx.phrase_at(wallet, 1);
    drop(waits);
    assert_eq!(fx.engine.block_on(recovery).unwrap(), [[0u8; 32]; 0]);
    assert_eq!(fx.link(account), Some((wallet, 1)));
    fx.opens_with(b"new", &[(wallet, ABANDON), (account, &words_of)]);
}

/// An addition that failed and whose keys couldn't be taken out again leaves
/// an unfinished account, as a stop there does: its wallet isn't removed
/// without it, and "Add account" finishes it.
#[test]
fn a_failed_addition_whose_keys_stay_is_an_unfinished_account() {
    use dw_vault::fault::Fault;
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.id_at(wallet, 1);
    let vault = fx.s.data_dir().join(dw_vault::VAULT_DIR);
    dw_vault::fault::arm(&vault, Fault::DirSync);
    (0..30).for_each(|_| dw_vault::fault::arm(&vault, Fault::Move));
    let failed = fx.add(wallet);
    dw_vault::fault::disarm(&vault);
    assert!(failed.is_err(), "{failed:?}");
    assert!(fx.s.vault().holds_wallet_secret(&account.0).unwrap());
    assert!(!fx.listed().contains(&account));

    assert!(matches!(
        fx.remove(wallet),
        Err(EngineError::AccountUnfinished(1))
    ));
    assert_eq!(fx.add(wallet).unwrap(), account);
    assert_eq!(fx.link(account), Some((wallet, 1)));
    fx.remove(wallet).unwrap();
    assert!(!fx.s.vault().has_wallet_secret(&account.0));
}

/// The same where the vault's file couldn't be read after the failed write,
/// so that only the file knows of the account's keys: the removal reads it
/// first, and while it can't, refuses.
#[test]
fn a_removal_finds_an_account_that_only_the_vaults_file_has() {
    use dw_vault::fault::{Fault, arm, disarm};
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let account = fx.id_at(wallet, 1);
    let wipe = || {
        let pass = Credential::Passphrase(PASS);
        let grant = (fx.s.vault()).authorize(GrantPurpose::Wipe, Some(&wallet.0), pass);
        grant.unwrap().id
    };
    let (first, second) = (wipe(), wipe());
    let remove = |grant| {
        let removal = fx.s.remove_wallet_and_accounts(wallet, grant, Vec::new());
        fx.engine.block_on(removal)
    };
    let vault = fx.s.data_dir().join(dw_vault::VAULT_DIR);
    arm(&vault, Fault::DirSync);
    (0..5).for_each(|_| arm(&vault, Fault::Move));
    (0..30).for_each(|_| arm(&vault, Fault::Look));
    let failed = fx.add(wallet);
    assert!(failed.is_err(), "{failed:?}");
    assert!(!fx.s.vault().has_wallet_secret(&account.0), "not in memory");

    let unread = remove(first);
    assert!(matches!(unread, Err(EngineError::Vault(_))), "{unread:?}");
    disarm(&vault);
    let refused = remove(second);
    assert!(
        matches!(refused, Err(EngineError::AccountUnfinished(1))),
        "{refused:?}"
    );
    assert!(fx.s.vault().has_wallet_secret(&account.0), "it was there");
    assert!(fx.listed().contains(&wallet));
}

/// The wallet's birth height is changed while an account is being added: the
/// account isn't scanned from the later height the user gave.
#[test]
fn an_account_added_during_an_edit_of_the_birth_height_is_scanned_from_before() {
    let fx = Fx::new();
    let words = Zeroizing::new(ABANDON.as_bytes().to_vec());
    let options = ImportOptions::default();
    let made = (fx.s).import_generated_wallet(words, Zeroizing::new(Vec::new()), options);
    let wallet = fx.engine.block_on(made).unwrap();
    assert!(fx.engine.block_on(fx.s.made_here(wallet)).unwrap());
    let (at_birth, reached) = std::sync::mpsc::channel();
    let (go_on, edited) = std::sync::mpsc::channel::<()>();
    *fx.s.at_account_birth.lock().unwrap() = Some(Box::new(move || {
        at_birth.send(()).unwrap();
        edited.recv().unwrap();
    }));
    let s = Arc::clone(&fx.s);
    let adding =
        fx.s.rt
            .spawn(async move { s.add_account(wallet, None).await });
    reached.recv().unwrap();
    // As `set_birth_height` stores it, without its check against the tip.
    (fx.engine.block_on(fx.s.note_birth_edited(wallet))).unwrap();
    (fx.engine.block_on(fx.s.store_birth_height(wallet, 900))).unwrap();
    go_on.send(()).unwrap();
    let account = fx.engine.block_on(adding).unwrap().unwrap();
    let birth = |id| fx.s.wallet_info(&id).unwrap().birth_height;
    assert_eq!(birth(account), Some(0));
    let manager = fx.s.manager().unwrap();
    let edited = crate::keys::birth_checkpoint(&manager, wallet);
    assert_eq!(fx.engine.block_on(edited), 899, "the edit was stored");
}
