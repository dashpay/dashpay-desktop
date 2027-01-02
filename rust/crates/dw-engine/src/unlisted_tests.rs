//! Wallets whose keys are in the vault but that aren't in the list: naming
//! them, opening them again and removing their keys, offline.

use std::sync::Arc;

use dw_appdb::ProposalRow;
use dw_vault::{Credential, GrantPurpose, SeedDerivation, VaultError, WalletSecret, mnemonic};
use zeroize::Zeroizing;

use crate::{
    AccountOf, DashNetwork, Engine, EngineError, ImportOptions, NetworkSession, WalletId, kill9,
};

const PASS: &[u8] = b"unlisted";
const ABANDON: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const LEGAL: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

struct Fx {
    dir: tempfile::TempDir,
    network: DashNetwork,
    engine: Engine,
    s: Arc<NetworkSession>,
}

impl Fx {
    fn new() -> Self {
        Self::at(dw_testutil::private_tempdir(), DashNetwork::Regtest)
    }

    /// The vault of a network whose wallets count is not encrypted: the tests'
    /// passphrase costs too little for it.
    fn at(dir: tempfile::TempDir, network: DashNetwork) -> Self {
        let pass = (network == DashNetwork::Regtest).then_some(PASS);
        let (engine, s) = kill9::engine_on(dir.path(), network.clone(), pass, true);
        Self {
            dir,
            network,
            engine,
            s,
        }
    }

    /// Starts again, after `between` on the network's folder.
    fn restarted(self, between: impl FnOnce(&std::path::Path)) -> Self {
        let folder = self.s.data_dir().to_path_buf();
        drop(self.s);
        kill9::close(self.engine);
        between(&folder);
        Self::at(self.dir, self.network)
    }

    /// Starts again without the wallet store.
    fn without_store(self) -> Self {
        self.restarted(|folder| {
            for end in ["", "-wal", "-shm"] {
                let file = folder.join(format!("{}{end}", crate::session::WALLET_DB_FILE));
                assert!(std::fs::remove_file(file).is_ok() || !end.is_empty());
            }
        })
    }

    fn birth(&self, id: WalletId) -> u32 {
        self.s.wallet_info(&id).unwrap().birth_height.unwrap()
    }

    fn import(&self, phrase: &str) -> WalletId {
        let words = |w: &str| Zeroizing::new(w.as_bytes().to_vec());
        let options = ImportOptions {
            birth_height: Some(0),
            ..Default::default()
        };
        (self.engine)
            .block_on((self.s).import_wallet(words(phrase), words(""), options))
            .unwrap()
    }

    /// Stores a wallet's keys alone, as an import that could not be undone
    /// leaves them.
    fn keys_only(&self, secret: &WalletSecret) -> WalletId {
        let network = self.s.network().core_network();
        let id = mnemonic::wallet_id_for_seed(&secret.seed, network).unwrap();
        self.s.vault().store_wallet_secret(&id, secret).unwrap();
        WalletId(id)
    }

    fn account_keys_only(&self, wallet: WalletId, index: u32) -> WalletId {
        self.keys_only(&self.s.vault().account_secret(&wallet.0, index).unwrap())
    }

    /// Stores what an addition of the account stored before it was stopped.
    fn unfinished(&self, wallet: WalletId, index: u32) -> WalletId {
        let id = self.account_keys_only(wallet, index);
        let of = AccountOf {
            wallet_id: wallet,
            index,
        };
        self.engine
            .block_on(self.s.store_account_of(id, of))
            .unwrap();
        id
    }

    fn link(&self, id: WalletId) -> Option<(WalletId, u32)> {
        let account = self.s.wallet_info(&id).unwrap().account;
        account.map(|of| (of.wallet_id, of.index))
    }

    fn vault_dir(&self) -> std::path::PathBuf {
        self.s.data_dir().join(dw_vault::VAULT_DIR)
    }

    fn fail_vault_writes(&self) {
        for _ in 0..12 {
            dw_vault::fault::arm(&self.vault_dir(), dw_vault::fault::Fault::Move);
        }
    }

    fn vault_writes_again(&self) {
        dw_vault::fault::disarm(&self.vault_dir());
    }

    fn fail_registration(&self) {
        (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap()).push(self.s.data_dir().to_path_buf());
    }

    fn unlisted(&self) -> Vec<(WalletId, Option<(WalletId, u32)>)> {
        let found = self.engine.block_on(self.s.unlisted_wallets()).unwrap();
        (found.into_iter())
            .map(|w| (w.wallet_id, w.account.map(|of| (of.wallet_id, of.index))))
            .collect()
    }

    fn open(&self, id: WalletId) -> Result<(), EngineError> {
        (self.engine).block_on(self.s.open_unlisted_wallet(id))
    }

    fn wipe_grant(&self, id: WalletId) -> String {
        (self.s.vault())
            .authorize(
                GrantPurpose::Wipe,
                Some(&id.0),
                Credential::Passphrase(PASS),
            )
            .unwrap()
            .id
    }

    fn remove(&self, id: WalletId, grant: String) -> Result<(), EngineError> {
        (self.engine).block_on(self.s.remove_unlisted_wallet(id, grant))
    }

    fn listed(&self) -> Vec<WalletId> {
        let states = self.s.wallet_load_states().unwrap();
        states.iter().map(|w| w.wallet_id).collect()
    }
}

fn secret(phrase: &str) -> WalletSecret {
    mnemonic::derive_secret(phrase.as_bytes(), b"", false).unwrap()
}

/// A wallet whose keys alone are there is named, also after a restart, and
/// opened again with them. Then it is no longer named.
#[test]
fn a_wallet_with_keys_alone_is_opened_again() {
    let fx = Fx::new();
    let listed = fx.import(ABANDON);
    assert!(fx.unlisted().is_empty());
    let lost = fx.keys_only(&secret(LEGAL));
    assert_eq!(fx.unlisted(), [(lost, None)]);
    let fx = fx.restarted(|_| ());
    assert_eq!(fx.unlisted(), [(lost, None)]);

    fx.open(lost).unwrap();
    assert!(fx.unlisted().is_empty());
    let info = fx.s.wallet_info(&lost).unwrap();
    assert!(info.has_mnemonic && !info.watch_only);
    assert!(matches!(
        fx.open(lost),
        Err(EngineError::WalletAlreadyExists(_))
    ));
    assert_eq!(fx.link(listed), None);

    let fx = fx.restarted(|_| ());
    assert!(fx.listed().contains(&lost));
    assert!(fx.unlisted().is_empty());
}

/// Scanned from the start; an account from where its wallet's accounts are.
#[test]
fn the_scan_starts_early_enough() {
    let fx = Fx::at(dw_testutil::private_tempdir(), DashNetwork::Testnet);
    let accounts = crate::accounts::accounts_from(&DashNetwork::Testnet);
    let wallet = fx.keys_only(&secret(ABANDON));
    let account = fx.unfinished(wallet, 1);
    let alone = fx.account_keys_only(wallet, 2);
    for (id, want) in [(account, accounts), (wallet, 0), (alone, 0)] {
        if id != wallet {
            fx.open(id).unwrap();
        }
        let birth = fx.birth(id);
        assert!(birth.abs_diff(want) <= 1, "{birth}, not {want}");
    }
}

/// With the wallet store lost, every wallet with keys is named as it was and
/// comes back under that name. Nothing says any more that this device made it,
/// nor that it has no username.
#[test]
fn a_lost_wallet_store_loses_no_name_and_proves_nothing() {
    let fx = Fx::new();
    let made = fx.engine.block_on(fx.s.create_wallet(12)).unwrap();
    let made = made.wallet_id;
    let named = fx.import(LEGAL);
    (fx.engine)
        .block_on(fx.s.rename_wallet(named, "Savings".into()))
        .unwrap();
    let scope = dw_appdb::local_scope(&made.to_string());
    let absent = "dashpay.no_identity";
    let appdb = Arc::clone(&fx.s.live().unwrap().appdb);
    appdb.set_setting(&scope, absent, Some("1")).unwrap();
    assert!(fx.engine.block_on(fx.s.made_here(made)).unwrap());
    let before = fx.s.wallet_info(&made).unwrap();
    drop(appdb);

    let fx = fx.without_store();
    assert!(fx.listed().is_empty());
    let names = fx.engine.block_on(fx.s.unlisted_wallets()).unwrap();
    let name = |id| {
        let found = names.iter().find(|w| w.wallet_id == id).unwrap();
        found.name.clone().unwrap()
    };
    assert_eq!(
        (name(made), name(named)),
        (before.name.clone(), "Savings".into())
    );
    fx.open(named).unwrap();
    fx.open(made).unwrap();
    let after = fx.s.wallet_info(&made).unwrap();
    assert_eq!((after.name, after.custom_name), (before.name, None));
    let custom = fx.s.wallet_info(&named).unwrap().custom_name;
    assert_eq!(custom.as_deref(), Some("Savings"));
    assert!(!fx.engine.block_on(fx.s.made_here(made)).unwrap());
    let appdb = Arc::clone(&fx.s.live().unwrap().appdb);
    assert_eq!(appdb.setting(&scope, absent).unwrap(), None);
}

/// A seed without a phrase is opened again as what it is.
#[test]
fn a_raw_seed_is_opened_again() {
    let fx = Fx::new();
    let raw = WalletSecret {
        mnemonic: Zeroizing::default(),
        mnemonic_passphrase: Zeroizing::default(),
        seed: secret(LEGAL).seed,
        derivation: SeedDerivation::RawSeed,
    };
    let lost = fx.keys_only(&raw);
    fx.open(lost).unwrap();
    let info = fx.s.wallet_info(&lost).unwrap();
    assert!(!info.has_mnemonic && !info.watch_only);
    assert_eq!(
        fx.s.vault().seed_derivation(&lost.0).unwrap(),
        SeedDerivation::RawSeed
    );
}

/// An account of a wallet in the list is named as that, whatever its number,
/// and comes back under it. Keys that were never added as an account are a
/// wallet of their own, also if they derive from one in the list.
#[test]
fn an_account_of_a_listed_wallet_comes_back_under_it() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON);
    let mut named = [
        (fx.unfinished(wallet, 2), Some((wallet, 2))),
        (fx.unfinished(wallet, 20), Some((wallet, 20))),
        (fx.account_keys_only(wallet, 3), None),
    ];
    named.sort();
    assert_eq!(fx.unlisted(), named);
    // A closed wallet is in the list too.
    fx.engine.block_on(fx.s.unload_wallet(wallet)).unwrap();
    assert_eq!(fx.unlisted(), named);
    fx.engine.block_on(fx.s.load_wallet(wallet)).unwrap();

    for (id, of) in named {
        fx.open(id).unwrap();
        assert_eq!(fx.link(id), of);
    }
    assert!(fx.unlisted().is_empty());
}

/// With the wallet store lost, an account comes back under its wallet, whichever
/// of the two is opened first: the account brings its wallet along.
#[test]
fn an_account_brings_its_wallet_along() {
    for wallet_first in [true, false] {
        let fx = Fx::new();
        let wallet = fx.import(ABANDON);
        let account = fx.engine.block_on(fx.s.add_account(wallet, None)).unwrap();
        let fx = fx.without_store();
        let mut named = [(wallet, None), (account, Some((wallet, 1)))];
        named.sort();
        assert_eq!(fx.unlisted(), named);
        if wallet_first {
            fx.open(wallet).unwrap();
            assert_eq!(fx.unlisted(), [(account, Some((wallet, 1)))]);
        }
        fx.open(account).unwrap();
        assert!(fx.unlisted().is_empty());
        assert_eq!(fx.link(wallet), None);
        assert_eq!(fx.link(account), Some((wallet, 1)));
        assert_eq!(fx.listed().len(), 2);
    }
}

/// Where its wallet can't be opened, an account isn't either. Where the account
/// itself can't be, its wallet is back and the account still named under it.
#[test]
fn an_account_is_never_opened_without_its_wallet() {
    let fx = Fx::new();
    let wallet = fx.keys_only(&secret(ABANDON));
    let account = fx.unfinished(wallet, 1);
    let mut named = [(wallet, None), (account, Some((wallet, 1)))];
    named.sort();
    fx.fail_registration();
    assert!(fx.open(account).is_err());
    assert!(fx.listed().is_empty());
    assert_eq!(fx.unlisted(), named);

    fx.open(wallet).unwrap();
    fx.fail_registration();
    assert!(fx.open(account).is_err());
    assert_eq!(fx.listed(), [wallet]);
    assert_eq!(fx.unlisted(), [(account, Some((wallet, 1)))]);
    fx.open(account).unwrap();
    assert_eq!(fx.link(account), Some((wallet, 1)));
}

/// An addition that failed and could not be undone leaves the account's keys
/// with what says whose they are.
#[test]
fn a_failed_addition_that_stays_is_still_an_account() {
    for stage in ["stored", "registered", "vault"] {
        let fx = Fx::new();
        let wallet = fx.import(ABANDON);
        let folder = fx.s.data_dir().to_path_buf();
        match stage {
            "stored" => dw_appdb::fault::arm(
                &folder.join(dw_appdb::APP_DB_FILE),
                crate::keys::IMPORT_SECRET,
                dw_appdb::fault::Stage::After,
            ),
            "registered" => fx.fail_registration(),
            _ => fx.fail_vault_writes(),
        }
        (crate::keys::FAIL_FORGET_SECRET_IN.lock().unwrap()).push(folder);
        let added = fx.engine.block_on(fx.s.add_account(wallet, None));
        assert!(added.is_err(), "{stage}");
        fx.vault_writes_again();
        let named = fx.unlisted();
        assert!(
            named.iter().all(|(_, of)| *of == Some((wallet, 1))),
            "{stage}"
        );
        assert_eq!(named.len(), usize::from(stage != "vault"), "{stage}");
    }
}

/// Keys that can't be deleted leave the wallet named as before, an account as
/// one of its wallet, and a second try removes it.
#[test]
fn a_removal_whose_keys_stay_can_be_tried_again() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON);
    let account = fx.unfinished(wallet, 1);
    let lost = fx.keys_only(&secret(LEGAL));
    for (id, of) in [(lost, None), (account, Some((wallet, 1)))] {
        let named = fx.unlisted();
        assert!(named.contains(&(id, of)));
        let grant = fx.wipe_grant(id);
        fx.fail_vault_writes();
        assert!(fx.remove(id, grant).is_err());
        fx.vault_writes_again();
        assert_eq!(fx.unlisted(), named);
        fx.remove(id, fx.wipe_grant(id)).unwrap();
        assert!(!fx.s.vault().has_wallet_secret(&id.0));
    }
    assert!(fx.s.account_rows(wallet).unwrap().is_empty());
}

/// How far a wallet was scanned, and for whom, went with its store. The
/// addresses it had are watched from the start on.
#[test]
fn a_lost_store_leaves_no_scan_and_keeps_the_addresses() {
    let fx = Fx::new();
    let lost = fx.import(LEGAL);
    let (wallet, local) = (lost.to_string(), dw_appdb::local_scope(&lost.to_string()));
    let stale = [
        (&local, crate::contact_coverage::KEY),
        (&local, crate::scanned_block::KEY),
        (&local, crate::scanned_before::KEY),
        (&local, crate::keys::UPGRADE_REPLAY_SETTING),
        (&wallet, crate::replay_record::KEY),
        (&wallet, "rescan_hold:x"),
    ];
    let fx = fx.without_store();
    let appdb = Arc::clone(&fx.s.live().unwrap().appdb);
    for (scope, key) in stale {
        appdb.set_setting(scope, key, Some("old")).unwrap();
    }
    let issued = crate::compat::ISSUED_SETTING;
    appdb.set_setting(&wallet, issued, Some("1200,40")).unwrap();
    let lock = dw_appdb::DpPaymentLockRow {
        identity: "me".into(),
        contact: "bob".into(),
        txid: "t".into(),
        since: 1_700_000_000,
        inputs: String::new(),
    };
    appdb.set_dp_payment_lock(&wallet, &lock).unwrap();
    let answered = format!(
        "{}{}",
        crate::platform::abandoned_payment::ANSWERED_PREFIX,
        "11".repeat(32)
    );
    appdb.set_setting(&wallet, &answered, Some("sent")).unwrap();
    fx.open(lost).unwrap();
    assert_eq!(appdb.dp_payment_locks(&wallet).unwrap()[0].since, 0);
    assert_eq!(
        appdb.setting(&wallet, &answered).unwrap(),
        Some(crate::platform::abandoned_payment::answer_over(None))
    );
    for (scope, key) in stale {
        let value = appdb.setting(scope, key).unwrap();
        assert_ne!(value.as_deref(), Some("old"), "{key}");
    }
    let kept = appdb.setting(&wallet, issued).unwrap();
    assert_eq!(kept.as_deref(), Some("1200,40"));
    let s = Arc::clone(&fx.s);
    let watched = fx.s.on_runtime(async move {
        use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
        let wallet = s.manager()?.get_wallet(&lost.0).await.unwrap();
        let state = crate::wallet_read::info_of(&wallet).await?;
        let account = &state.core_wallet.accounts.standard_bip44_accounts[&0];
        let pools = account.managed_account_type().address_pools();
        Ok(pools[0].address_at_index(1_199 + 1_000).is_some())
    });
    assert!(fx.engine.block_on(watched).unwrap());
}

/// An address range that doesn't read keeps no wallet away.
#[test]
fn a_range_that_does_not_read_is_none() {
    let fx = Fx::new();
    let lost = fx.keys_only(&secret(LEGAL));
    let appdb = Arc::clone(&fx.s.live().unwrap().appdb);
    let issued = crate::compat::ISSUED_SETTING;
    (appdb.set_setting(&lost.to_string(), issued, Some("many"))).unwrap();
    fx.open(lost).unwrap();
    assert_eq!(fx.listed(), [lost]);
}

/// An account that went with its wallet leaves no name to the next one.
#[test]
fn an_account_that_went_with_its_wallet_leaves_no_name() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON);
    let account = fx.engine.block_on(fx.s.add_account(wallet, None)).unwrap();
    (fx.engine)
        .block_on(fx.s.rename_wallet(account, "Rent".into()))
        .unwrap();
    let fx = fx.without_store();
    fx.open(wallet).unwrap();
    let wipe = fx.wipe_grant(wallet);
    (fx.engine)
        .block_on(fx.s.remove_wallet_and_accounts(wallet, wipe, vec![account]))
        .unwrap();
    assert_eq!(fx.import(ABANDON), wallet);
    assert_eq!(
        fx.engine.block_on(fx.s.add_account(wallet, None)).unwrap(),
        account
    );
    assert_eq!(fx.s.wallet_info(&account).unwrap().name, "Account 2");
}

/// Without its wallet's phrase an account is a wallet of its own, with its own
/// twelve words, and stays one when that phrase comes back.
#[test]
fn an_account_whose_wallets_phrase_is_gone_is_a_wallet() {
    let fx = Fx::new();
    let wallet = fx.keys_only(&secret(ABANDON));
    let account = fx.unfinished(wallet, 1);
    fx.remove(wallet, fx.wipe_grant(wallet)).unwrap();
    assert_eq!(fx.unlisted(), [(account, None)]);
    fx.open(account).unwrap();
    assert_eq!(fx.listed(), [account]);
    assert!(fx.s.wallet_info(&account).unwrap().has_mnemonic);
    let of = fx.s.account_wallets().unwrap();
    assert!(of.is_empty(), "its backup is its own: {of:?}");
    assert_eq!(fx.import(ABANDON), wallet);
    assert_eq!(fx.link(account), None);
}

/// A wallet the store still has a row of is in the list, even if this session
/// didn't load it: it is neither named nor can its keys be removed here.
#[test]
fn a_wallet_with_a_row_in_the_store_is_not_named() {
    let fx = Fx::new();
    let listed = fx.import(ABANDON);
    let stored = fx.keys_only(&secret(LEGAL));
    let store = fx.s.data_dir().join(crate::session::WALLET_DB_FILE);
    let db = rusqlite::Connection::open(store).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    let columns: Vec<String> = (db.prepare("SELECT name FROM pragma_table_info('wallets')"))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let values: Vec<&str> = (columns.iter())
        .map(|c| if c == "wallet_id" { "?1" } else { c })
        .collect();
    db.execute(
        &format!(
            "INSERT INTO wallets ({}) SELECT {} FROM wallets WHERE wallet_id = ?2",
            columns.join(", "),
            values.join(", ")
        ),
        rusqlite::params![&stored.0[..], &listed.0[..]],
    )
    .unwrap();

    assert!(fx.unlisted().is_empty());
    assert!(matches!(
        fx.remove(stored, fx.wipe_grant(stored)),
        Err(EngineError::WalletAlreadyExists(_))
    ));
    assert!(fx.s.vault().has_wallet_secret(&stored.0));
}

/// A locked vault still names them, and opens none.
#[test]
fn a_locked_vault_names_them_and_opens_none() {
    let fx = Fx::new();
    let wallet = fx.import(ABANDON);
    let account = fx.unfinished(wallet, 1);
    let named = [(account, Some((wallet, 1)))];
    fx.s.vault().lock();
    assert_eq!(fx.unlisted(), named);
    assert!(matches!(
        fx.open(account),
        Err(EngineError::Vault(VaultError::Locked))
    ));
    assert_eq!(fx.unlisted(), named);
}

/// Where opening one fails, also more than once, its keys stay and it is still
/// named. Then it is there once.
#[test]
fn keys_stay_where_opening_their_wallet_fails() {
    let fx = Fx::new();
    let lost = fx.keys_only(&secret(LEGAL));
    for _ in 0..2 {
        fx.fail_registration();
        assert!(fx.open(lost).is_err());
        assert_eq!(fx.unlisted(), [(lost, None)]);
        assert!(fx.s.vault().has_wallet_secret(&lost.0));
    }
    fx.open(lost).unwrap();
    assert!(fx.unlisted().is_empty());
    assert!(matches!(
        fx.open(lost),
        Err(EngineError::WalletAlreadyExists(_))
    ));
    assert_eq!(fx.listed(), [lost]);
}

/// A removal that can't delete what the app has of the wallet deletes no keys
/// either, and can be tried again.
#[test]
fn the_keys_go_last() {
    let fx = Fx::new();
    // An account too, once its wallet's phrase is gone.
    let wallet = fx.keys_only(&secret(ABANDON));
    let lost = fx.unfinished(wallet, 1);
    fx.remove(wallet, fx.wipe_grant(wallet)).unwrap();
    let file = fx.s.data_dir().join(dw_appdb::APP_DB_FILE);
    let db = rusqlite::Connection::open(file).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_removal BEFORE INSERT ON removed_wallets
         BEGIN SELECT RAISE(ABORT, 'test'); END;",
    )
    .unwrap();
    assert!(fx.remove(lost, fx.wipe_grant(lost)).is_err());
    assert_eq!(fx.unlisted(), [(lost, None)]);
    db.execute_batch("DROP TRIGGER no_removal").unwrap();
    fx.remove(lost, fx.wipe_grant(lost)).unwrap();
    assert!(fx.unlisted().is_empty());
}

/// Removing the keys needs a grant for that wallet, works on a locked vault
/// as any removal does, and takes nothing else along. The vault can be deleted
/// once the last ones are gone.
#[test]
fn removing_the_keys_takes_nothing_else_along() {
    let fx = Fx::new();
    let listed = fx.import(ABANDON);
    let account = fx.unfinished(listed, 1);
    let named = [(account, Some((listed, 1)))];
    let lost = fx.keys_only(&secret(LEGAL));
    assert!(matches!(
        fx.remove(listed, fx.wipe_grant(listed)),
        Err(EngineError::WalletAlreadyExists(_))
    ));
    assert!(fx.remove(lost, fx.wipe_grant(account)).is_err());
    assert_eq!(fx.unlisted().len(), 2);

    fx.s.vault().lock();
    fx.remove(lost, fx.wipe_grant(lost)).unwrap();
    assert!(!fx.s.vault().has_wallet_secret(&lost.0));
    assert!(fx.s.vault().has_wallet_secret(&listed.0));
    assert_eq!(fx.unlisted(), named);
    assert!(matches!(
        fx.s.vault().destroy(Credential::Passphrase(PASS)),
        Err(VaultError::NotEmpty)
    ));

    // A wallet's removal takes an account along only when it was named.
    let remove = |accounts| {
        let wipe = fx.wipe_grant(listed);
        (fx.engine).block_on(fx.s.remove_wallet_and_accounts(listed, wipe, accounts))
    };
    assert!(matches!(
        remove(Vec::new()),
        Err(EngineError::AccountUnfinished(1))
    ));
    remove(vec![account]).unwrap();
    assert!(fx.unlisted().is_empty() && fx.listed().is_empty());
    fx.s.vault().destroy(Credential::Passphrase(PASS)).unwrap();
}

/// The paid proposals the app has of a wallet outlast the removal of its keys,
/// and so do those an earlier removal kept.
#[test]
fn removing_the_keys_keeps_paid_proposals() {
    for kept_before in [false, true] {
        let fx = Fx::new();
        let lost = fx.keys_only(&secret(LEGAL));
        let appdb = Arc::clone(&fx.s.live().unwrap().appdb);
        let name = lost.to_string();
        let row = ProposalRow {
            wallet_id: name.clone(),
            hash: [7; 32],
            revision: 1,
            time: 1_700_000_000,
            data: b"{}".to_vec(),
            fee_txid: [8; 32],
            fee_tx: vec![1, 2, 3],
            created_at: 10,
            fee_sent_at: Some(11),
            submitted_at: None,
            last_error: None,
        };
        appdb.insert_proposal(&row).unwrap();
        if kept_before {
            appdb.keep_proposals(&name, &[row.hash]).unwrap();
            appdb.delete_wallet(&name).unwrap();
            assert!(appdb.proposals(Some(&name)).unwrap().is_empty());
        }
        fx.remove(lost, fx.wipe_grant(lost)).unwrap();
        assert!(appdb.proposals(Some(&name)).unwrap().is_empty());
        assert_eq!(fx.import(LEGAL), lost);
        assert_eq!(
            appdb.proposals(Some(&name)).unwrap(),
            [row],
            "kept before: {kept_before}"
        );
    }
}
