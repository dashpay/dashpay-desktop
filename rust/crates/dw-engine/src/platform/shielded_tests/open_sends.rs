//! A new payment to somebody whom the Shielded balance pays, or may still pay
//! (`open_sends.rs`), over the real store, hook and journal.

use std::sync::atomic::{AtomicUsize, Ordering};

use dashcore::{Address, Txid};
use dpp::address_funds::OrchardAddress;
use platform_wallet::changeset::{
    PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
};

use super::super::super::abandoned_payment::{self, To};
use super::super::super::earlier_payment as earlier;
use super::super::super::open_sends::{self, Sends};
use super::super::super::shielded::{EarlierState, PaidFrom, ShieldPayee};
use super::super::super::shielded_kept::UNLOCK_FEE;
use super::super::super::{Admitted, KnownPayee, Payee};
use super::super::{LATEST, alice, stranger};
use super::*;

const AMOUNT: u64 = 123_000;

fn bob() -> ShieldPayee {
    ShieldPayee {
        identity: dpp::prelude::Identifier::new([0x42; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: Some("bob".into()),
        dash: None,
    }
}

fn id(n: u8) -> String {
    Txid::from_byte_array([n; 32]).to_string()
}

fn shielded(address: &OrchardAddress) -> String {
    address.to_bech32m_string(dpp::dashcore::Network::Regtest)
}

/// Whom a payment paid, as Send and the library name them.
#[derive(Clone, Default)]
struct Whom {
    raw: Option<Vec<u8>>,
    payee: Option<ShieldPayee>,
}

fn at(address: &OrchardAddress) -> Whom {
    Whom {
        raw: Some(address.to_raw_bytes().to_vec()),
        payee: None,
    }
}

fn to_alice() -> Whom {
    Whom {
        payee: Some(alice()),
        ..at(&stranger())
    }
}

/// `payee`, known by their identity, and by `address` where they publish one.
fn known(payee: ShieldPayee, address: Option<&OrchardAddress>) -> KnownPayee {
    KnownPayee {
        identity: payee.identity,
        shielded: address.map(shielded),
        dash: None,
    }
}

impl Hooked {
    /// The hook lets payment `n` go, taking the note at `position`; nothing
    /// says yet what came of it.
    fn sends(&self, n: u8, kind: ShieldedDispatchKind, whom: Whom) {
        let payload = self.staged_as(n, &[n.into()], kind);
        let row = ShieldedActivityEntry {
            id: [n; 32],
            kind: match kind {
                ShieldedDispatchKind::Withdraw => ShieldedActivityKind::Withdrawal,
                _ => ShieldedActivityKind::Sent,
            },
            direction: ShieldedDirection::Out,
            amount: AMOUNT * dpp::balances::credits::CREDITS_PER_DUFF,
            fee: Some(7),
            counterparty: whom.raw,
            memo: None,
            block_height: None,
            status: ShieldedActivityStatus::Pending,
            created_at_ms: u64::from(n) * 1_000,
            min_note_position: None,
            note_cmxs: Vec::new(),
            spent_nullifiers: nullifiers(&[n.into()]),
        };
        let (coordinator, subwallet) = (Arc::clone(&self.coordinator), self.subwallet());
        self.f.engine.block_on(async move {
            let mut store = coordinator.store().write().await;
            store.save_activity(subwallet, &row).unwrap();
        });
        let (session, wallet) = (&self.f.session, self.f.wallet);
        let _payee = (whom.payee).map(|payee| pool::PayeeSlot::set(session, wallet, payee));
        assert_eq!(self.dispatch(payload), Ok(()));
    }

    /// Platform proved that it runs protocol `version`.
    fn runs(&self, version: u32) {
        self.f.session.platform.protocol.record(version, true);
    }

    /// Platform proved payment `n`: the library marks its note spent, and the
    /// wallet's store takes that.
    fn proves(&self, n: u8) {
        let mut shielded = ShieldedChangeSet::default();
        shielded
            .nullifiers_spent
            .insert(self.subwallet(), nullifiers(&[n.into()]));
        let changeset = PlatformWalletChangeSet {
            shielded: Some(shielded),
            ..Default::default()
        };
        (self.f.session.live().unwrap().store)
            .store(self.f.wallet.0, changeset)
            .unwrap();
    }

    /// What Send lists before a payment to `payee`, at `to` where that is
    /// their Shielded address.
    fn listed(
        &self,
        to: Option<&OrchardAddress>,
        payee: Option<ShieldPayee>,
    ) -> Vec<(String, Option<u64>)> {
        let (session, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        let to = to.map(shielded);
        let all = (self.f.engine)
            .block_on(async move { earlier::listed(&session, wallet, to, payee).await })
            .unwrap();
        (all.into_iter())
            .map(|p| {
                assert_eq!((p.state, p.from), (EarlierState::Warn, PaidFrom::Shielded));
                assert!(p.abandoned);
                (p.txid, p.duffs)
            })
            .collect()
    }

    /// Which of the listed ones the records don't say to have been to `payee`.
    fn unsure(&self, payee: ShieldPayee) -> Vec<String> {
        let (session, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        let all = (self.f.engine)
            .block_on(async move { earlier::listed(&session, wallet, None, Some(payee)).await })
            .unwrap();
        (all.into_iter().filter(|p| p.unsure))
            .map(|p| p.txid)
            .collect()
    }

    /// A payment to `payee` past the warnings of `accepted`, as it is prepared.
    fn admits(&self, payee: &KnownPayee, accepted: &[u8]) -> Result<Admitted, &'static str> {
        let (session, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        let accepted: Vec<_> = accepted.iter().map(|n| id(*n)).collect();
        let payee: Payee = payee.parse(&session, &accepted).unwrap();
        (self.f.engine)
            .block_on(
                async move { super::super::super::admit_payee(&session, wallet, payee).await },
            )
            .map_err(|e| e.code())
    }

    /// The wallet's settings under the keys of what was said of payment `n`.
    fn said(&self, n: u8) -> Option<String> {
        let db = &self.f.session.live().unwrap().appdb;
        let key = abandoned_payment::ask_key(Txid::from_byte_array([n; 32]));
        db.setting(&self.f.wallet.to_string(), &key).unwrap()
    }

    fn passed(&self, admitted: Admitted) {
        let (session, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        let past = admitted.on_record();
        (self.f.engine).block_on(async move {
            super::super::super::payee_paid(&session, wallet, &Default::default(), &[], &past).await
        });
    }

    /// The wallet's notes and the spends they are held for, as the library has
    /// them.
    fn held(&self) -> String {
        let (coordinator, id) = (Arc::clone(&self.coordinator), self.subwallet());
        self.f.engine.block_on(async move {
            let store = coordinator.store().read().await;
            let notes = store.get_all_notes(id).unwrap();
            format!("{notes:?} {:?}", store.stale_pending_spends(id).unwrap())
        })
    }

    fn finishes_a_pass(&self) {
        self.finishes_one_that(true);
    }

    /// A pass finished that proved the anchors gone from Platform, or didn't.
    fn finishes_one_that(&self, forgot: bool) {
        let (session, coordinator) = (Arc::clone(&self.f.session), Arc::clone(&self.coordinator));
        let wallet = self.f.wallet;
        self.f.engine.block_on(async move {
            open_sends::note_stuck(&session, &coordinator, wallet, move |_| forgot).await;
        });
    }

    /// Whether the warning of payment 1 ends with a payment to Alice.
    fn ends(&self) -> bool {
        let admitted = self.admits(&known(alice(), None), &[1]).unwrap();
        self.passed(admitted);
        self.listed(None, Some(alice())).is_empty()
    }
}

/// An open payment is known by the username it paid or the address, whichever
/// of theirs the new one goes to; somebody else is asked nothing.
#[test]
fn an_open_payment_is_warned_of_before_a_new_one_to_the_same_person() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    let one = [(id(1), Some(AMOUNT))];
    assert_eq!(h.listed(None, Some(alice())), one);
    assert_eq!(
        h.listed(Some(&stranger()), None),
        one,
        "at the address alone"
    );
    assert_eq!(h.listed(Some(&stranger()), Some(bob())), one);
    assert_eq!(h.listed(None, Some(bob())), []);
    assert_eq!(
        h.listed(Some(&super::super::address_of(9)), Some(bob())),
        []
    );

    let open = Err("shielded.earlier_open");
    assert_eq!(h.admits(&known(alice(), None), &[]).map(drop), open);
    assert_eq!(h.admits(&known(alice(), None), &[2]).map(drop), open);
    assert!(h.admits(&known(alice(), None), &[1]).is_ok());
    assert!(h.admits(&known(bob(), None), &[]).is_ok());
}

/// The user goes past those they were warned of, and past no other.
#[test]
fn a_payment_that_was_not_listed_still_asks() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.sends(2, ShieldedDispatchKind::Transfer, to_alice());
    let ids: Vec<_> = (h.listed(None, Some(alice())).into_iter())
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids, [id(1), id(2)], "oldest first");
    let to = known(alice(), None);
    assert_eq!(h.admits(&to, &[1]).map(drop), Err("shielded.earlier_open"));
    // Past both, and both are still open: the next one asks again.
    let admitted = h.admits(&to, &[1, 2]).unwrap();
    h.passed(admitted);
    assert_eq!(h.listed(None, Some(alice())).len(), 2);
    assert_eq!((h.said(1), h.said(2)), (None, None));
}

/// Once Platform proved a payment, nothing is asked: before the next pass, and
/// after a restart.
#[test]
fn nothing_is_asked_after_an_ordinary_payment() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.proves(1);
    assert_eq!(
        h.artifact(1).unwrap().status,
        ArtifactStatus::Registered,
        "no pass yet"
    );
    assert_eq!(h.listed(Some(&stranger()), Some(alice())), []);
    assert!(h.admits(&known(alice(), Some(&stranger())), &[]).is_ok());
    let h = Hooked::over(h.f.crashed());
    assert_eq!(h.listed(Some(&stranger()), Some(alice())), []);
}

/// A payment nothing was heard of is open after a restart too, until it is
/// proved or a pass settles it.
#[test]
fn an_unknown_result_stays_open_after_a_restart() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.sends(2, ShieldedDispatchKind::Transfer, to_alice());
    let h = Hooked::over(h.f.crashed());
    assert_eq!(h.listed(None, Some(alice())).len(), 2);
    h.proves(1);
    h.rewrite(2, "status = 'not_executed'");
    assert_eq!(h.listed(None, Some(alice())), []);
}

/// None of it waits for the store of notes, which a scan keeps to itself.
#[test]
fn a_scan_does_not_hold_the_look() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    let (session, coordinator, wallet) = (
        Arc::clone(&h.f.session),
        Arc::clone(&h.coordinator),
        h.f.wallet,
    );
    let payee = known(alice(), None).parse(&session, &[]).unwrap();
    h.f.engine.block_on(async move {
        let _scan = coordinator.store().write().await;
        let look = async {
            let listed = earlier::listed(&session, wallet, None, Some(alice()))
                .await
                .unwrap();
            assert_eq!(listed.len(), 1);
            let admitted = super::super::super::admit_payee(&session, wallet, payee).await;
            assert_eq!(
                admitted.map(drop).map_err(|e| e.code()),
                Err("shielded.earlier_open")
            );
        };
        (tokio::time::timeout(Duration::from_secs(5), look).await).expect("it waited for the scan");
    });
}

/// Nor does it need the Shielded balance: after a restart the records are read
/// before the account is bound, and where its store never opens.
#[test]
fn the_look_needs_no_shielded_balance() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    let f = h.f.crashed();
    let manager = f.session.manager().unwrap();
    let opened = || f.engine.block_on(manager.shielded_coordinator()).is_some();
    assert!(!opened());
    let (session, wallet) = (Arc::clone(&f.session), f.wallet);
    let (listed, admitted) = f.engine.block_on(async move {
        let payee = known(alice(), None).parse(&session, &[]).unwrap();
        (
            earlier::listed(&session, wallet, None, Some(alice())).await,
            super::super::super::admit_payee(&session, wallet, payee).await,
        )
    });
    let listed: Vec<_> = (listed.unwrap().into_iter())
        .map(|p| (p.txid, p.duffs, p.state))
        .collect();
    assert_eq!(listed, [(id(1), Some(AMOUNT), EarlierState::Warn)]);
    assert_eq!(
        admitted.map(drop).map_err(|e| e.code()),
        Err("shielded.earlier_open")
    );
    assert!(!opened(), "the look opened the store");
}

/// Up to 1.0.2 the username was kept in the wallet's own settings, and up to
/// 1.0.0 none was: then the address says whom it paid.
#[test]
fn records_of_earlier_versions_say_whom_they_paid() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    let db = &h.f.session.live().unwrap().appdb;
    let wallet = h.f.wallet.to_string();
    let key = format!(
        "{}{}",
        dw_appdb::SHIELDED_PAYEE_PREFIX,
        hex::encode([1; 32])
    );
    let now = dw_appdb::dispatch_scope(&wallet);
    let kept = db
        .setting(&now, &key)
        .unwrap()
        .expect("kept with the payment");
    db.set_setting_durable(&dw_appdb::local_scope(&wallet), &key, Some(&kept))
        .unwrap();
    db.set_setting_durable(&now, &key, None).unwrap();
    assert_eq!(h.listed(None, Some(alice())), [(id(1), Some(AMOUNT))]);

    db.set_setting_durable(&dw_appdb::local_scope(&wallet), &key, None)
        .unwrap();
    assert_eq!(h.listed(None, Some(alice())), []);
    assert_eq!(
        h.listed(Some(&stranger()), Some(alice())),
        [(id(1), Some(AMOUNT))]
    );
}

/// Where nothing says whom a payment was to, whoever is paid next is told of it,
/// with its amount where that is recorded, beside those that were to them.
#[test]
fn a_payment_to_nobody_known_is_warned_of_whoever_is_paid() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.sends(2, ShieldedDispatchKind::Transfer, to_alice());
    h.sends(3, ShieldedDispatchKind::Transfer, Whom::default());
    let db = &h.f.session.live().unwrap().appdb;
    let wallet = h.f.wallet.to_string();
    let row = format!("shielded.history_row.{}", hex::encode([1; 32]));
    let payee = format!(
        "{}{}",
        dw_appdb::SHIELDED_PAYEE_PREFIX,
        hex::encode([1; 32])
    );
    let (local, dispatch) = (
        dw_appdb::local_scope(&wallet),
        dw_appdb::dispatch_scope(&wallet),
    );
    db.set_setting_durable(&local, &row, Some("{")).unwrap();
    db.set_setting_durable(&dispatch, &payee, Some("?"))
        .unwrap();

    let some = Some(AMOUNT);
    let warned = [(id(1), None), (id(2), some), (id(3), some)];
    assert_eq!(h.listed(None, Some(alice())), warned);
    assert_eq!(h.unsure(alice()), [id(1), id(3)]);
    let others = [(id(1), None), (id(3), some)];
    assert_eq!(h.listed(None, Some(bob())), others, "it may have been them");
    assert_eq!(h.listed(Some(&super::super::address_of(9)), None), others);
    assert!(
        h.admits(&known(bob(), None), &[1, 3]).is_ok(),
        "never blocked"
    );

    // The address says whom the second one paid, but not which username's.
    let key = format!(
        "{}{}",
        dw_appdb::SHIELDED_PAYEE_PREFIX,
        hex::encode([2; 32])
    );
    db.set_setting_durable(&dispatch, &key, Some("?")).unwrap();
    assert_eq!(h.listed(None, Some(bob())), warned);
    assert_eq!(h.unsure(bob()), [id(1), id(2), id(3)]);
    assert_eq!(h.listed(Some(&stranger()), None), warned);
}

/// A payment to a Dash address is known by the address, typed or published; a
/// move to the wallet itself is none.
#[test]
fn an_open_payment_to_a_dash_address_is_known_by_the_address() {
    let h = Hooked::new();
    let paid = |address: &Address| Whom {
        raw: Some(address.script_pubkey().to_bytes()),
        payee: None,
    };
    let theirs = core_address(7);
    let own = (h.f.engine)
        .block_on(h.f.session.next_receive_address(h.f.wallet, None))
        .unwrap()
        .address;
    let own = crate::send::l1_address(&own, dashcore::Network::Regtest).unwrap();
    h.sends(1, ShieldedDispatchKind::Withdraw, paid(&theirs));
    h.sends(2, ShieldedDispatchKind::Withdraw, paid(&own));
    h.runs(LATEST);
    let ask = |address: &Address| {
        let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
        let to = To {
            addresses: vec![address.clone()],
            ..To::default()
        };
        let all = (h.f.engine).block_on(async move {
            abandoned_payment::standing(&session, wallet, &to, &Default::default()).await
        });
        (all.unwrap().into_iter())
            .map(|p| (p.txid, p.duffs, p.to))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ask(&theirs),
        [(id(1), Some(AMOUNT - UNLOCK_FEE), Some(theirs.to_string()))]
    );
    assert_eq!(ask(&own), []);
    let mut published = known(alice(), None);
    assert!(h.admits(&published, &[]).is_ok());
    published.dash = Some(theirs.to_string());
    assert_eq!(
        h.admits(&published, &[]).map(drop),
        Err("shielded.earlier_open")
    );
}

/// A payment to a Dash address is listed with what its recipient gets: less
/// Core's fee once Platform takes it from there, and with no amount while its
/// rules aren't known. One to a Shielded address brings all of it.
#[test]
fn an_open_payment_is_listed_with_what_its_recipient_gets() {
    for (runs, gets) in [
        (None, None),
        (Some(13), Some(AMOUNT)),
        (Some(LATEST), Some(AMOUNT - UNLOCK_FEE)),
    ] {
        let h = Hooked::new();
        let paid = Whom {
            raw: Some(core_address(7).script_pubkey().to_bytes()),
            payee: None,
        };
        h.sends(1, ShieldedDispatchKind::Withdraw, paid);
        h.sends(2, ShieldedDispatchKind::Transfer, to_alice());
        if let Some(version) = runs {
            h.runs(version);
        }
        let mut to = alice();
        to.dash = Some(core_address(7).to_string());
        let all = h.listed(None, Some(to));
        assert_eq!(all, [(id(1), gets), (id(2), Some(AMOUNT))], "{runs:?}");
    }
}

/// Without the records, a payment to a person can't go. One to a Dash address
/// alone can, past a warning that stands for whatever they say.
#[test]
fn without_the_records_an_address_is_warned_of_once_and_a_person_waits() {
    let h = Hooked::new();
    let unread = [0; 32];
    let to = To {
        addresses: vec![core_address(7)],
        ..To::default()
    };
    let admits = |accepted: Vec<Txid>| {
        let (session, wallet, to) = (Arc::clone(&h.f.session), h.f.wallet, to.clone());
        let admitted = h.f.engine.block_on(async move {
            abandoned_payment::admit(&session, wallet, &to, &accepted, &Default::default()).await
        });
        admitted.map(drop).map_err(|e| e.code())
    };
    let listed = || {
        let (session, wallet, to) = (Arc::clone(&h.f.session), h.f.wallet, to.clone());
        let all = h.f.engine.block_on(async move {
            abandoned_payment::standing(&session, wallet, &to, &Default::default()).await
        });
        (all.unwrap().into_iter())
            .map(|p| (p.txid, p.unsure, p.unread))
            .collect::<Vec<_>>()
    };
    let asks = |why: &str| {
        let all = [(Txid::from_byte_array(unread).to_string(), true, true)];
        assert_eq!(listed(), all, "{why}");
        assert_eq!(
            admits(Vec::new()),
            Err("shielded.earlier_unchecked"),
            "{why}"
        );
        assert_eq!(admits(vec![Txid::from_byte_array(unread)]), Ok(()), "{why}");
        let refused = h.admits(&known(alice(), None), &[]).map(drop);
        assert_eq!(refused, Err("shielded.earlier_unchecked"), "{why}");
        let refused = h.admits(&known(alice(), None), &[0]).map(drop);
        assert_eq!(refused, Err("shielded.earlier_unchecked"), "{why}");
    };
    assert_eq!((listed(), admits(Vec::new())), (Vec::new(), Ok(())));
    let journal = h.f.session.leases.journal.get();
    h.f.session.leases.journal.set(None);
    asks("it is closed");
    h.f.session.leases.journal.set(journal);
    assert_eq!((listed(), admits(Vec::new())), (Vec::new(), Ok(())));
    h.forgets_the_records();
    asks("it fails to read");
    let vault = h.f.session.vault();
    assert!(vault.delete_wallet_secret(&h.f.wallet.0).unwrap());
    assert_eq!((listed(), admits(Vec::new())), (Vec::new(), Ok(())));
}

/// A payment that is being sent is in no record yet: a new one to the same
/// person waits for it, one to somebody else doesn't.
#[test]
fn a_new_payment_waits_for_the_one_that_is_being_sent() {
    let h = Hooked::new();
    let to = To {
        identity: Some(alice().identity),
        shielded: Some(stranger()),
        ..To::default()
    };
    let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    *session.look_limit.lock().unwrap() = Some(Duration::from_secs(180));
    let sending = Sends::to(&session, wallet, to);
    assert!(h.admits(&known(bob(), None), &[]).is_ok());
    let payee = known(alice(), None).parse(&session, &[]).unwrap();
    let other = Arc::clone(&h.f.session);
    let waits = h.f.session.rt.spawn(async move {
        (super::super::super::admit_payee(&other, wallet, payee).await)
            .map(drop)
            .map_err(|e| e.code())
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!waits.is_finished(), "it did not wait");
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    drop(sending);
    let refused = h.f.engine.block_on(async move { waits.await.unwrap() });
    assert_eq!(refused, Err("shielded.earlier_open"));
}

/// Of a payment no pass can ever settle the warning ends once a new payment
/// went out past it: for whom its record names, or for everybody where it names
/// nobody. The payment itself stays as open as it was.
#[test]
fn a_warning_no_pass_can_end_ends_with_the_payment_past_it() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.sends(2, ShieldedDispatchKind::Transfer, Whom::default());
    h.sends(3, ShieldedDispatchKind::Transfer, to_alice());
    for n in [1, 2] {
        h.rewrite(n, "status = 'unresolved', status_reason = 'unrecorded'");
    }
    let (alices, bobs) = (known(alice(), None), known(bob(), None));
    // Before a pass finished, a later one may still settle them.
    let admitted = h.admits(&alices, &[1, 2, 3]).unwrap();
    h.passed(admitted);
    assert_eq!(h.listed(None, Some(alice())).len(), 3);

    h.finishes_a_pass();
    let before: Vec<_> = [1, 2, 3].map(|n| h.artifact(n)).into();
    let held = h.held();
    let admitted = h.admits(&alices, &[1, 2, 3]).unwrap();
    assert_eq!(h.listed(None, Some(alice())).len(), 3, "it is not out yet");
    drop(admitted);
    assert_eq!(h.listed(None, Some(alice())).len(), 3, "it never went out");

    let admitted = h.admits(&bobs, &[2]).unwrap();
    h.passed(admitted);
    assert_eq!(h.listed(None, Some(bob())), []);
    let left = [(id(1), Some(AMOUNT)), (id(3), Some(AMOUNT))];
    assert_eq!(
        h.listed(None, Some(alice())),
        left,
        "hers says that it was to her"
    );
    let admitted = h.admits(&alices, &[1, 3]).unwrap();
    h.passed(admitted);
    assert_eq!(
        h.listed(None, Some(alice())),
        [left[1].clone()],
        "a pass will settle that one"
    );

    let after: Vec<_> = [1, 2, 3].map(|n| h.artifact(n)).into();
    assert_eq!((after, h.held()), (before, held));
    let h = Hooked::over(h.f.crashed());
    assert_eq!(
        h.listed(None, Some(alice())),
        [left[1].clone()],
        "after a restart"
    );
}

/// Payment 1 to Alice, whose bytes the library lost; `dated`: its anchor's height
/// is kept.
fn loses(dated: bool) -> Hooked {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    let (coordinator, subwallet) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        store.clear_redrive(subwallet, &[1; 32]).unwrap();
        store
            .clear_pending(subwallet, &nullifiers(&[1])[0])
            .unwrap();
    });
    if !dated {
        let db = &h.f.session.live().unwrap().appdb;
        let key = format!("shielded_anchor_recorded/{}", hex::encode(h.st_hash(1)));
        let scope = dw_appdb::local_scope(&h.f.wallet.to_string());
        assert!(db.setting(&scope, &key).unwrap().is_some());
        db.set_setting_durable(&scope, &key, None).unwrap();
    }
    h
}

/// The warning ends with a payment past it only where no pass can judge the
/// first one.
#[test]
fn a_warning_ends_only_where_no_pass_can_judge_the_payment() {
    let h = loses(true);
    h.finishes_one_that(true);
    h.rewrite(1, "at = 1");
    h.finishes_one_that(true);
    assert!(!h.ends(), "its height is known");
    let h = loses(false);
    h.finishes_one_that(true);
    assert!(!h.ends(), "a node may not know of a new one yet");
    h.rewrite(1, "at = 1");
    h.finishes_one_that(false);
    assert!(!h.ends(), "Platform still has the anchor");
    h.finishes_one_that(true);
    assert!(h.ends());

    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.rewrite(1, "at = 1");
    h.finishes_one_that(true);
    assert!(!h.ends(), "the library still has it");
}

impl Hooked {
    /// Payment 1 as the upgrade from 0.1 imported it: `set` further.
    fn as_imported(&self, set: &str) -> rusqlite::Connection {
        self.sends(1, ShieldedDispatchKind::Transfer, to_alice());
        self.rewrite(1, &format!("origin = 'imported_redrive', kind = NULL{set}"));
        let path = (self.f.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
        rusqlite::Connection::open(path).unwrap()
    }
}

/// One of 0.1 is open while a note is held for it.
#[test]
fn a_payment_of_the_first_release_is_open_while_a_note_is_held_for_it() {
    let none = "DELETE FROM shielded_artifact_note";
    let h = Hooked::new();
    h.as_imported("").execute(none, []).unwrap();
    assert_eq!(h.listed(None, Some(alice())), []);
    assert!(h.admits(&known(bob(), None), &[]).is_ok());

    let h = Hooked::new();
    let journal = h.as_imported(", anchor = NULL");
    journal.execute(none, []).unwrap();
    let hold = "INSERT INTO shielded_drained_hold (wallet, account, st_hash, nullifier, origin, kind) \
                VALUES (?1, 0, ?2, ?3, 'unreadable', 'transfer')";
    let (hash, note) = (h.st_hash(1), nullifiers(&[1])[0]);
    journal
        .execute(
            hold,
            rusqlite::params![&h.f.wallet.0[..], &hash[..], &note[..]],
        )
        .unwrap();
    let done = "INSERT OR REPLACE INTO shielded_drain (store, progress) VALUES (?1, 'done')";
    journal.execute(done, [pool::SHIELDED_DB_FILE]).unwrap();
    assert_eq!(h.listed(None, Some(alice())).len(), 1);
    let spent = |now: u8| {
        let set = "UPDATE shielded_drained_hold SET spent = ?1";
        assert_eq!(journal.execute(set, [now]).unwrap(), 1);
    };
    spent(1);
    assert_eq!(h.listed(None, Some(alice())), [], "its note is spent");
    spent(0);
    assert!(!h.ends(), "no pass finished");
    h.finishes_a_pass();
    assert!(h.ends());

    let h = Hooked::new();
    h.as_imported("");
    h.finishes_a_pass();
    assert!(!h.ends(), "a pass can settle it");
    h.rewrite(
        1,
        "disposition_kind = 'unresolved', disposition_reason = 'unattributable'",
    );
    h.finishes_a_pass();
    assert!(h.ends());
}

/// Who confirmed that a payment of a lost record may still go through isn't
/// asked about it again, unless it was surely to the person paid now.
#[test]
fn a_confirmed_payment_is_not_asked_about_twice() {
    let h = Hooked::new();
    h.sends(1, ShieldedDispatchKind::Transfer, to_alice());
    h.sends(2, ShieldedDispatchKind::Transfer, Whom::default());
    h.sends(3, ShieldedDispatchKind::Transfer, Whom::default());
    let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    h.f.engine.block_on(async move {
        for n in [1, 2] {
            let notes = nullifiers(&[n.into()]);
            (session.leases)
                .record_unrecorded_spend(wallet, [n; 32], [0xa0; 32], notes)
                .await
                .unwrap();
        }
    });
    let confirmed = |confirmed: bool| {
        let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
        let to = To {
            identity: Some(alice().identity),
            ..To::default()
        };
        (h.f.engine)
            .block_on(async move { open_sends::confirmed(&session, wallet, &to, confirmed).await })
            .unwrap()
    };
    assert_eq!(confirmed(false), []);
    assert_eq!(confirmed(true), [Txid::from_byte_array([2; 32])]);
}

/// A pass that can't read the records changes nothing of what was found before.
#[test]
fn a_pass_that_cannot_read_the_records_keeps_what_was_found() {
    let h = loses(false);
    h.rewrite(1, "at = 1");
    h.finishes_one_that(true);
    let journal = h.f.session.leases.journal.get();
    h.f.session.leases.journal.set(None);
    h.finishes_one_that(true);
    h.f.session.leases.journal.set(journal);
    assert!(h.ends());
}

/// Counts what the network is handed, and takes it.
#[derive(Default)]
struct Net(AtomicUsize);

impl Net {
    fn handed(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl crate::send::TestBroadcaster for Net {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        tx: &dashcore::Transaction,
        _: bool,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<Txid, platform_wallet::PlatformWalletError>> + Send>,
    > {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Ok(tx.txid())))
    }
}

impl crate::send::psbt::PsbtBroadcaster for Net {
    fn broadcast(
        &self,
        tx: &dashcore::Transaction,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<Txid, platform_wallet::broadcaster::BroadcastError>> + Send>,
    > {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Ok(tx.txid())))
    }
}

const COIN: u64 = 100_000_000;

impl Hooked {
    /// The wallet's one confirmed coin, and the payment that made it.
    fn coin(&self) -> dashcore::OutPoint {
        let (s, id) = (Arc::clone(&self.f.session), self.f.wallet);
        let prev = self
            .f
            .engine
            .block_on(self.f.session.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                let address = wallet.core().next_receive_address_for_account(0).await?;
                let prev = dashcore::Transaction {
                    version: 2,
                    lock_time: 0,
                    input: vec![dashcore::TxIn {
                        previous_output: dashcore::OutPoint::new(Txid::from_byte_array([9; 32]), 0),
                        ..Default::default()
                    }],
                    output: vec![dashcore::TxOut {
                        value: COIN,
                        script_pubkey: address.script_pubkey(),
                    }],
                    special_transaction_payload: None,
                };
                let coin = dashcore::OutPoint::new(prev.txid(), 0);
                let mut utxo =
                    key_wallet::Utxo::new(coin, prev.output[0].clone(), address, 1, false);
                utxo.is_confirmed = true;
                let mut state = wallet.state_mut().await;
                let accounts = &mut state.core_wallet.accounts.standard_bip44_accounts;
                (accounts.get_mut(&0).unwrap().utxos).insert(coin, utxo);
                crate::events::set_checkpoint(&mut state.core_wallet, 1000);
                Ok(prev)
            }));
        let prev = prev.unwrap();
        let coin = dashcore::OutPoint::new(prev.txid(), 0);
        (self.f.session.hub.history).with_wallet(self.f.wallet, |h| {
            let entry = crate::history::TxEntry {
                tx: prev.clone(),
                context: key_wallet::transaction_checking::TransactionContext::Mempool,
                instant_locked: false,
                first_seen: None,
                own_inputs: Default::default(),
                abandoned: false,
            };
            h.txs.insert(prev.txid(), entry)
        });
        coin
    }

    /// A payment from the Dash wallet to `address`, of `payee` where given, past
    /// the warnings of `accepted`.
    fn draft(
        &self,
        address: &Address,
        payee: Option<KnownPayee>,
        accepted: &[u8],
    ) -> Arc<crate::send::TxDraft> {
        let draft = self.f.session.new_tx_draft(self.f.wallet).unwrap();
        let recipient = crate::send::Recipient {
            address: address.to_string(),
            amount: COIN / 2,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        };
        draft.set_recipients(vec![recipient]).unwrap();
        let accepted = accepted.iter().map(|n| id(*n)).collect();
        draft.set_payee(payee, accepted).unwrap();
        draft
    }

    fn spend_grant(&self) -> String {
        let purpose = dw_vault::GrantPurpose::Spend { max_duffs: COIN };
        let credential = dw_vault::Credential::Passphrase(PASS);
        let vault = self.f.session.vault();
        let granted = vault.authorize(purpose, Some(&self.f.wallet.0), credential);
        granted.unwrap().id
    }

    /// The journal is open, but its records fail to read.
    fn forgets_the_records(&self) {
        let path = (self.f.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
        let journal = rusqlite::Connection::open(path).unwrap();
        let gone = "ALTER TABLE shielded_artifact RENAME TO gone";
        journal.execute(gone, []).unwrap();
    }

    fn reserved(&self) -> usize {
        self.f.session.spends.snapshot(&self.f.wallet).len()
    }
}

/// Whom the new payment pays, and the payment from the Shielded balance that
/// opens before it is handed over: to a person, and to a Dash address alone.
fn both_ways() -> [(Option<KnownPayee>, ShieldedDispatchKind, Whom); 2] {
    let address = core_address(7);
    [
        (
            Some(known(alice(), None)),
            ShieldedDispatchKind::Transfer,
            to_alice(),
        ),
        (
            None,
            ShieldedDispatchKind::Withdraw,
            Whom {
                raw: Some(address.script_pubkey().to_bytes()),
                payee: None,
            },
        ),
    ]
}

fn is_open<T: std::fmt::Debug>(refused: Result<T, EngineError>, case: &str) {
    assert!(
        matches!(&refused, Err(EngineError::Contact(e)) if e.code() == "shielded.earlier_open"),
        "{case}: {refused:?}"
    );
}

/// A payment from the Dash wallet that is prepared, and then not alone: one from
/// the Shielded balance to the same person or address is open by now. It isn't
/// handed over, and its coin is free for the next one, which goes past that.
#[test]
fn one_that_opens_after_prepare_stops_the_payment_at_its_hand_over() {
    for (payee, kind, whom) in both_ways() {
        let case = format!("{kind:?}");
        let h = Hooked::new();
        h.coin();
        let net = Arc::new(Net::default());
        let goes = |accepted: &[u8], opens: bool| {
            let draft = h.draft(&core_address(7), payee.clone(), accepted);
            *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
            let prepared = draft.prepare(h.spend_grant());
            let prepared = h.f.engine.block_on(prepared).unwrap();
            assert_eq!(h.reserved(), 1, "{case}");
            if opens {
                h.sends(1, kind, whom.clone());
            }
            h.f.engine.block_on(draft.broadcast(prepared))
        };
        is_open(goes(&[], true), &case);
        assert_eq!((net.handed(), h.reserved()), (0, 0), "{case}");
        goes(&[1], false).unwrap();
        assert_eq!(net.handed(), 1, "{case}");
    }
}

/// The same of a payment signed elsewhere, on a device or in another app.
#[test]
fn one_that_opens_after_a_psbt_was_signed_stops_it_at_its_hand_over() {
    for (payee, kind, whom) in both_ways() {
        let case = format!("{kind:?}");
        let h = Hooked::new();
        let coin = h.coin();
        let net = Arc::new(Net::default());
        *h.f.session.psbt_broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let goes = |accepted: &[u8], opens: bool| {
            let draft = h.draft(&core_address(7), payee.clone(), accepted);
            let unsigned = h.f.engine.block_on(draft.create_unsigned()).unwrap();
            // As a device's signature holds it.
            let device = crate::send::SpendOwner::Device(dw_psbt::unsigned_txid(&unsigned));
            let signed = h.f.session.sign_psbt(h.f.wallet, unsigned, h.spend_grant());
            let signed = h.f.engine.block_on(signed).unwrap();
            (h.f.session.spends).reserve(h.f.wallet, device, [coin]);
            if opens {
                h.sends(1, kind, whom.clone());
            }
            h.f.engine.block_on(draft.broadcast_psbt(signed))
        };
        is_open(goes(&[], true), &case);
        assert_eq!((net.handed(), h.reserved()), (0, 0), "{case}");
        goes(&[1], false).unwrap();
        assert_eq!(net.handed(), 1, "{case}");
    }
}

/// One that is being sent is on no record yet. A payment that is handed over
/// waits for it first, and holds nothing that it needs.
#[test]
fn a_payment_waits_at_its_hand_over_for_one_that_is_being_sent() {
    for psbt in [false, true] {
        let h = Hooked::new();
        h.coin();
        let net = Arc::new(Net::default());
        let draft = h.draft(&core_address(7), None, &[]);
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        *h.f.session.psbt_broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let to = To {
            addresses: vec![core_address(7)],
            ..To::default()
        };
        let sending = || Sends::to(&h.f.session, h.f.wallet, to.clone());
        let (held, sent) = if psbt {
            let unsigned = h.f.engine.block_on(draft.create_unsigned()).unwrap();
            let signed = h.f.session.sign_psbt(h.f.wallet, unsigned, h.spend_grant());
            let signed = h.f.engine.block_on(signed).unwrap();
            let held = sending();
            let sent = async move { draft.broadcast_psbt(signed).await.map(drop) };
            (held, h.f.session.rt.spawn(sent))
        } else {
            let prepared = h.f.engine.block_on(draft.prepare(h.spend_grant())).unwrap();
            let held = sending();
            let sent = async move { draft.broadcast(prepared).await.map(drop) };
            (held, h.f.session.rt.spawn(sent))
        };
        std::thread::sleep(Duration::from_millis(300));
        assert!(!sent.is_finished() && net.handed() == 0, "psbt {psbt}");
        let session = Arc::clone(&h.f.session);
        let wallet = h.f.wallet;
        let free = async move {
            drop(session.abandoning(vec![wallet]).await);
        };
        let free = (h.f.engine)
            .block_on(async { tokio::time::timeout(Duration::from_millis(300), free).await });
        assert!(free.is_ok(), "psbt {psbt}: it holds something meanwhile");
        drop(held);
        h.f.engine.block_on(sent).unwrap().unwrap();
        assert_eq!(net.handed(), 1, "psbt {psbt}");
    }
}

/// "Send anyway" sends while the records still can't be read: the hand-over asks
/// nothing twice. Where they fail to read only then, it asks.
#[test]
fn a_payment_past_records_that_cannot_be_read_goes_out() {
    let h = Hooked::new();
    h.coin();
    let net = Arc::new(Net::default());
    let goes = |accepted: &[u8], fails: bool| {
        let draft = h.draft(&core_address(7), None, accepted);
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let prepared = h.f.engine.block_on(draft.prepare(h.spend_grant())).unwrap();
        if fails {
            h.forgets_the_records();
        }
        h.f.engine.block_on(draft.broadcast(prepared))
    };
    let refused = goes(&[], true);
    assert!(
        matches!(&refused, Err(EngineError::Contact(e)) if e.code() == "shielded.earlier_unchecked"),
        "{refused:?}"
    );
    assert_eq!((net.handed(), h.reserved()), (0, 0));
    goes(&[0], false).unwrap();
    assert_eq!(net.handed(), 1);
}
