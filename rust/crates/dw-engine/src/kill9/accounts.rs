//! The removal of a wallet with two accounts, and the adding of an account,
//! killed with SIGKILL after each step. Whatever the step, the wallet and
//! its phrase are there as long as any account is, and doing it again ends
//! it.

use std::path::Path;
use std::sync::Arc;

use dw_vault::{Credential, GrantPurpose};
use zeroize::Zeroizing;

use crate::accounts::AT_REMOVAL_STEP;
use crate::keys::{AT_IMPORT_POINT, IMPORT_REGISTER, IMPORT_ROWS, IMPORT_SECRET};
use crate::kill9;
use crate::{AccountOf, Engine, EngineError, ImportOptions, NetworkSession, WalletId};

const REMOVE_ROW: &str = "account_removal";
const REMOVE_CHILD: &str = "kill9::accounts::removal_child";
const ADD_ROW: &str = "account_add";
const ADD_CHILD: &str = "kill9::accounts::add_child";
const WORDS_ROW: &str = "account_words";
const WORDS_CHILD: &str = "kill9::accounts::words_child";
const PASS: &[u8] = b"kill9 accounts";
const PHRASE: &[u8] =
    b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

fn wallet(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    engine
        .block_on(session.import_wallet(
            Zeroizing::new(PHRASE.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap()
}

fn remove(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) -> Result<(), EngineError> {
    let named = (session.wallet_infos().unwrap().iter())
        .filter(|w| w.account.is_some_and(|of| of.wallet_id == id))
        .map(|w| w.wallet_id)
        .collect();
    remove_naming(engine, session, id, named)
}

/// [`remove`], naming `accounts`.
fn remove_naming(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    accounts: Vec<WalletId>,
) -> Result<(), EngineError> {
    let wipe = (session.vault())
        .authorize(
            GrantPurpose::Wipe,
            Some(&id.0),
            Credential::Passphrase(PASS),
        )
        .unwrap();
    engine.block_on(session.remove_wallet_and_accounts(id, wipe.id, accounts))
}

/// The wallets listed, by account number (the wallet itself is 0).
fn listed(session: &NetworkSession) -> Vec<(u32, WalletId)> {
    let mut all: Vec<_> = (session.wallet_infos().unwrap().into_iter())
        .map(|w| (w.account.map_or(0, |of| of.index), w.wallet_id))
        .collect();
    all.sort();
    all
}

fn reopen(root: &Path) -> (Engine, Arc<NetworkSession>) {
    kill9::engine_at(root, PASS, true)
}

/// Run by the removal rows in a child process, held at `<step>/<number>`.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn removal_child() {
    let Some(child) = kill9::child(REMOVE_ROW) else {
        return;
    };
    let (engine, session) = reopen(&child.root);
    let id = wallet(&engine, &session);
    for _ in 0..2 {
        engine.block_on(session.add_account(id, None)).unwrap();
    }
    let numbers = listed(&session);
    let point = child.point.clone();
    *AT_REMOVAL_STEP.lock().unwrap() = Some(Box::new(move |step, id| {
        let number = numbers.iter().find(|(_, w)| *w == id).unwrap().0;
        if format!("{step}/{number}") == point {
            kill9::reached(&child, &point);
        }
    }));
    panic!("not held: {:?}", remove(&engine, &session, id));
}

fn removal_killed_at(point: &str) {
    let (dir, report) = kill9::killed_at(REMOVE_CHILD, REMOVE_ROW, point);
    assert_eq!(report, point);
    let (engine, session) = reopen(dir.path());
    let left = listed(&session);
    let (step, number) = point.split_once('/').unwrap();
    let gone = (step == "deleted").then(|| number.parse::<u32>().unwrap());
    if gone == Some(0) {
        assert_eq!(left, [], "{point}");
        return;
    }
    let (_, id) = left[0];
    assert_eq!(
        left[0].0, 0,
        "{point}: the wallet stays while an account does"
    );
    assert!(
        session.vault().has_wallet_secret(&id.0) || left.len() == 1,
        "{point}: its phrase is there for every account left"
    );
    for (_, account) in left.iter().skip(1) {
        let info = session.wallet_info(account).unwrap();
        assert_eq!(info.account.map(|of| of.wallet_id), Some(id), "{point}");
    }
    remove(&engine, &session, id).unwrap();
    assert_eq!(listed(&session), [], "{point}: removing it again ends it");
    assert!(session.vault().status().wallets_with_secrets.is_empty());
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_removal_killed_after_the_first_accounts_keys_went() {
    removal_killed_at("wiped/1");
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_removal_killed_after_the_first_account_went() {
    removal_killed_at("deleted/1");
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_removal_killed_after_the_last_accounts_keys_went() {
    removal_killed_at("wiped/2");
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_removal_killed_after_the_last_account_went() {
    removal_killed_at("deleted/2");
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_removal_killed_after_the_wallets_keys_went() {
    removal_killed_at("wiped/0");
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_removal_killed_at_its_end() {
    removal_killed_at("deleted/0");
}

/// Run by the adding rows in a child process.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn add_child() {
    let Some(child) = kill9::child(ADD_ROW) else {
        return;
    };
    let (engine, session) = reopen(&child.root);
    let id = wallet(&engine, &session);
    let point = child.point.clone();
    *AT_IMPORT_POINT.lock().unwrap() = Some(Box::new(move |at| {
        if at == point {
            kill9::reached(&child, at);
        }
    }));
    let added = engine.block_on(session.add_account(id, None));
    panic!("not held: {added:?}");
}

/// After a kill anywhere in it the account is either not there, and adding
/// one gives that account, or there as the wallet's account 1.
fn add_killed_at(point: &str) {
    let (dir, _) = kill9::killed_at(ADD_CHILD, ADD_ROW, point);
    let (engine, session) = reopen(dir.path());
    let id = (session.wallet_infos().unwrap().into_iter())
        .find(|w| w.account.is_none())
        .unwrap()
        .wallet_id;
    let expected = WalletId(session.vault().account_ids(&id.0).unwrap()[0]);
    if point != IMPORT_REGISTER {
        assert_eq!(listed(&session), [(0, id)], "{point}");
        let added = engine.block_on(session.add_account(id, None)).unwrap();
        assert_eq!(added, expected, "{point}");
    }
    assert_eq!(listed(&session), [(0, id), (1, expected)], "{point}");
    assert_eq!(
        session.wallet_info(&expected).unwrap().account,
        Some(AccountOf {
            wallet_id: id,
            index: 1
        })
    );
    assert!(session.vault().has_wallet_secret(&expected.0));
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_add_killed_after_its_rows() {
    add_killed_at(IMPORT_ROWS);
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_add_killed_after_its_seed() {
    add_killed_at(IMPORT_SECRET);
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_add_killed_after_registering() {
    add_killed_at(IMPORT_REGISTER);
}

/// Killed between the two, its keys are in the vault and it isn't in the list:
/// its wallet goes only when it is named, and then nothing of either is left.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_add_killed_after_its_seed_then_its_wallet_removed() {
    let (dir, _) = kill9::killed_at(ADD_CHILD, ADD_ROW, IMPORT_SECRET);
    let (engine, session) = reopen(dir.path());
    let id = session.wallet_infos().unwrap()[0].wallet_id;
    let account = WalletId(session.vault().account_ids(&id.0).unwrap()[0]);
    assert!(matches!(
        remove(&engine, &session, id),
        Err(EngineError::AccountUnfinished(1))
    ));
    assert_eq!(listed(&session), [(0, id)]);
    assert!(session.vault().has_wallet_secret(&account.0));
    remove_naming(&engine, &session, id, vec![account]).unwrap();
    assert_eq!(listed(&session), []);
    assert!(session.vault().status().wallets_with_secrets.is_empty());
    assert_eq!(session.account_rows(id).unwrap(), []);
}

/// Run by the row below in a child process: an unfinished account, its seed
/// in the vault, is entered by its own words.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn words_child() {
    let Some(child) = kill9::child(WORDS_ROW) else {
        return;
    };
    let (engine, session) = reopen(&child.root);
    let id = wallet(&engine, &session);
    let secret = session.vault().account_secret(&id.0, 1).unwrap();
    let account = WalletId(session.vault().account_ids(&id.0).unwrap()[0]);
    let of = AccountOf {
        wallet_id: id,
        index: 1,
    };
    (engine.block_on(session.store_account_of(account, of))).unwrap();
    (session.vault().store_wallet_secret(&account.0, &secret)).unwrap();
    let point = child.point.clone();
    *AT_IMPORT_POINT.lock().unwrap() = Some(Box::new(move |at| {
        if at == point {
            kill9::reached(&child, at);
        }
    }));
    let words = secret.mnemonic.clone();
    let options = ImportOptions::default();
    let added = engine.block_on(session.import_wallet(words, Zeroizing::new(Vec::new()), options));
    panic!("not held: {added:?}");
}

/// Killed before it is registered, it is still the wallet's unfinished
/// account, which the wallet isn't removed without.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly)"]
fn kill9_account_entered_by_its_words_killed_before_it_is_registered() {
    let (dir, _) = kill9::killed_at(WORDS_CHILD, WORDS_ROW, IMPORT_SECRET);
    let (engine, session) = reopen(dir.path());
    let id = session.wallet_infos().unwrap()[0].wallet_id;
    assert_eq!(listed(&session), [(0, id)]);
    assert!(matches!(
        remove(&engine, &session, id),
        Err(EngineError::AccountUnfinished(1))
    ));
}
