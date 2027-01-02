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

    /// Gives `id` a transaction in `context`.
    fn transaction(&self, id: WalletId, context: TransactionContext) {
        let tx = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![],
            output: vec![],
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

/// The link is written from a derivation only: a backup doesn't carry it.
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
    assert_eq!(
        other.link(account),
        Some((wallet, 1)),
        "until its wallet is"
    );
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

/// An account whose removal fails keeps its wallet, and the next try ends it.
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
    assert!(fx.listed().contains(&wallet));
}

/// Added by its own words, a wallet is linked when its wallet is there.
#[test]
fn a_wallet_added_by_its_own_words_is_linked_to_its_wallet() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let words = fx.phrase_at(wallet, 2);
    let account = fx.import(&words).unwrap();
    assert_eq!(fx.link(account), Some((wallet, 2)));
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 1));
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 3));
}

/// The wallet's phrase would not bring back the accounts of its account, so
/// that one stays a wallet of its own.
#[test]
fn a_wallet_with_accounts_of_its_own_is_never_made_an_account() {
    let source = Fx::new();
    let wallet = source.import(ABANDON).unwrap();
    let words = source.phrase_at(wallet, 1);

    let fx = Fx::new();
    let account = fx.import(&words).unwrap();
    let below = fx.add(account).unwrap();
    assert_eq!(fx.import(ABANDON).unwrap(), wallet);
    assert_eq!(fx.link(account), None);
    assert_eq!(fx.link(below), Some((account, 1)));
    assert_eq!(fx.add(wallet).unwrap(), fx.id_at(wallet, 2), "1 is taken");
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

/// "Add account" gives one that is here its keys back, and doesn't make it an
/// account when the wallet's phrase would not bring back all of it.
#[test]
fn an_account_with_accounts_of_its_own_gets_its_keys_back_unlinked() {
    let source = Fx::new();
    let parent = source.import(ABANDON).unwrap();
    let words = source.phrase_at(parent, 1);

    let fx = Fx::new();
    let account = fx.import(&words).unwrap();
    fx.add(account).unwrap();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    assert_eq!(fx.link(account), None);
    (fx.engine.block_on(fx.s.unload_wallet(account))).unwrap();
    assert_eq!(fx.recover(other, LEGAL).len(), 3);
    assert_eq!(fx.import(ABANDON).unwrap(), wallet);
    (fx.engine.block_on(fx.s.load_wallet(account))).unwrap();
    assert!(!fx.s.vault().has_wallet_secret(&account.0));

    assert_eq!(fx.add(wallet).unwrap(), account);
    assert!(fx.s.vault().has_wallet_secret(&account.0));
    assert_eq!(fx.link(account), None);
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

/// A recovery waits for an account being added, and an account added after it
/// needs the wallet's phrase in the new vault: none is ever stored beside
/// another wallet's keys with its own wallet's gone.
#[test]
fn a_recovery_and_an_added_account_take_turns() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON).unwrap();
    let other = fx.import(LEGAL).unwrap();
    let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
    let held = fx.engine.block_on(fx.s.wallet_lifecycle.hold());
    let s = Arc::clone(&fx.s);
    let recovery = fx.s.rt.spawn(async move {
        s.recover_vault(other.0, words(LEGAL), words(""), words("new"))
            .await
    });
    kill9::eventually("the recovery waits", || fx.s.wallet_lifecycle.waiting() > 0);
    assert!(fx.s.vault().has_wallet_mnemonic(&wallet.0));
    drop(held);
    let lost = fx.engine.block_on(recovery).unwrap().unwrap();
    assert_eq!(lost, [wallet.0]);
    assert!(matches!(fx.add(wallet), Err(EngineError::NoAccounts)));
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

/// Only what this version restored here may have had accounts elsewhere: not
/// a wallet made here, and not one without a mark, which 1.0.3 may have made.
#[test]
fn only_a_wallet_restored_here_may_have_had_more_accounts() {
    let fx = Fx::new();
    let restored = |id: WalletId| fx.s.wallet_info(&id).unwrap().restored;
    let wallet = fx.import(ABANDON).unwrap();
    assert!(restored(wallet));
    assert!(!restored(fx.add(wallet).unwrap()), "an account has none");

    let made = (fx.engine)
        .block_on(fx.s.import_generated_wallet(
            Zeroizing::new(LEGAL.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    assert!(!restored(made));

    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = crate::platform::RESTORED_HERE_KEY;
    (fx.engine)
        .block_on(fx.s.appdb_op(move |db| db.set_setting(&scope, key, None)))
        .unwrap();
    assert!(!restored(wallet));
}
