//! Activity's Resend in one run of the app, and what a payment of another
//! wallet's that is sent again meanwhile gets.

use super::*;

const ANOTHER_PHRASE: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

fn times(peers: &[&Peer], txid: Txid) -> usize {
    let got = |peer: &&Peer| {
        peer.got
            .lock()
            .unwrap()
            .iter()
            .filter(|t| **t == txid)
            .count()
    };
    peers.iter().map(got).sum()
}

/// The peer of `two` that `sent` didn't go to tells of it, which is how the
/// network says that it took it. `before`: how often each had it then.
fn answered_by_the_other(two: [&Peer; 2], before: [usize; 2], sent: Txid) {
    let now = two.map(|peer| times(&[peer], sent));
    let silent = (0..2)
        .find(|n| now[*n] == before[*n])
        .expect("one is kept back");
    two[silent].says.send(sent).unwrap();
}

impl Fixture {
    /// An ordinary payment of a coin of its own, which the network took.
    fn sent_and_taken(&self, two: [&Peer; 2], height: u32, seed: u8) -> Txid {
        tip_at(
            self,
            height,
            vec![funding(&self.own_address(), seed, EXPECTED)],
        );
        self.relock_and_unlock();
        let draft = self.draft(vec![pay(FOREIGN, AMOUNT)]);
        let prepared = self
            .engine
            .block_on(draft.prepare(self.spend_grant(AMOUNT + FEE_ROOM)));
        let prepared = prepared.unwrap();
        let txid: Txid = prepared.summary().txid.parse().unwrap();
        let sending =
            (self.session.rt).spawn(async move { draft.broadcast(prepared).await.map(|_| ()) });
        until("a peer has it", || times(&two, txid) > 0);
        answered_by_the_other(two, [0, 0], txid);
        self.engine.block_on(sending).unwrap().unwrap();
        txid
    }

    /// A PSBT of a coin of its own, handed to the network: what sends it, and its
    /// payment.
    fn sends_psbt(
        &self,
        two: [&Peer; 2],
        height: u32,
        seed: u8,
    ) -> (tokio::task::JoinHandle<Result<Txid, EngineError>>, Txid) {
        let prev = funding(&self.own_address(), seed, EXPECTED);
        tip_at(self, height, vec![prev.clone()]);
        self.relock_and_unlock();
        let to: dashcore::Address<_> = FOREIGN.parse().unwrap();
        let unsigned = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(prev.txid(), 0),
                ..Default::default()
            }],
            output: vec![TxOut {
                value: EXPECTED - 1_000,
                script_pubkey: to.assume_checked().script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
        psbt.inputs[0].non_witness_utxo = Some(prev);
        let signed = self.sign_psbt(&psbt, self.spend_grant(EXPECTED)).unwrap();
        let mut whole = signed.clone();
        assert!(dw_psbt::finalize(&mut whole));
        let txid = dw_psbt::extract(&whole).unwrap().txid();
        let session = Arc::clone(&self.session);
        let sending = (self.session.rt).spawn(async move { session.broadcast_psbt(signed).await });
        until("a peer has the PSBT", || times(&two, txid) > 0);
        (sending, txid)
    }

    fn resend(&self, txid: Txid) -> tokio::task::JoinHandle<Result<(), EngineError>> {
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        (self.session.rt).spawn(async move { session.resend_transaction(wallet, txid).await })
    }

    /// Whether the next payment to [`FOREIGN`] asks about `txid`.
    fn is_asked_about(&self, txid: Txid) -> bool {
        let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let to = crate::platform::abandoned_payment::To {
            addresses: vec![to],
            ..Default::default()
        };
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        let asked = (self.engine).block_on(async move {
            let none = Default::default();
            crate::platform::abandoned_payment::standing(&session, wallet, &to, &none).await
        });
        asked.unwrap().iter().any(|a| a.txid == txid.to_string())
    }

    /// The wallet's setting `key` holds the SQL `value` from now on.
    fn stores(&self, key: &str, value: &str) {
        let path = self.session.data_dir().join(dw_appdb::APP_DB_FILE);
        let db = rusqlite::Connection::open(path).unwrap();
        let sql = format!("UPDATE settings_kv SET value = {value} WHERE scope = ?1 AND key = ?2");
        let rows = db.execute(&sql, [&self.wallet.to_string(), key]);
        assert_eq!(rows.unwrap(), 1, "{key}");
    }

    /// As a payment of an earlier version, which noted no answer.
    fn forgets_the_answer(&self, txid: Txid) {
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        let key = crate::platform::abandoned_payment::answered_key(txid);
        (self.engine)
            .block_on(async move { session.write_settings(wallet, vec![(key, None)]).await })
            .unwrap();
    }

    fn add_wallet(&self) -> WalletId {
        let phrase = Zeroizing::new(ANOTHER_PHRASE.as_bytes().to_vec());
        let options = ImportOptions {
            birth_height: Some(0),
            core_compat: false,
            ..Default::default()
        };
        (self.engine)
            .block_on((self.session).import_wallet(phrase, Zeroizing::new(Vec::new()), options))
            .unwrap()
    }

    /// Another two-step payment without an answer, of the wallet `f` is on.
    fn another_unanswered(&self) -> (RouteRecord, Txid) {
        let record = authorized_route(self, false);
        *self.session.route_auto.broadcaster.lock().unwrap() = None;
        tip_at(self, 5, vec![funding(&record.own_address, 81, EXPECTED)]);
        self.auto();
        let txid: Txid = self.bound(&record.id).unwrap().parse().unwrap();
        assert_eq!(self.state_of(&record.id), unknown(txid));
        (record, txid)
    }
}

/// The network took a payment, which Activity sends again in the same run of
/// the app: a peer has it once more by the time Resend says so.
#[test]
fn resend_in_the_same_run_hands_the_payment_over_again() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    assert!(!f.is_asked_about(txid), "the network took it");
    f.forgets_the_answer(txid);
    assert!(f.is_asked_about(txid));
    let (run, before) = (f.run(), times(&[&one, &two], txid));
    f.engine.block_on(f.resend(txid)).unwrap().unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], txid) > before
    });
    f.took(txid);
    until("its answer is kept", || !f.is_asked_about(txid));
    assert_eq!(f.run(), run + 1, "one restart");
    let entry = f.session.hub.history.get(&f.wallet, &txid).unwrap();
    assert!(entry.context.block_info().is_none() && !entry.is_abandoned());
}

/// A second step without an answer is asked about whatever its record or the note of
/// its key reads as, and neither stops Send.
#[test]
fn a_second_step_whose_record_does_not_read_is_asked_about() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    assert!(f.is_asked_about(txid));
    let record = format!("{}{}", crate::send::route::ROUTE_PREFIX, record.id);
    let order = crate::tx_actions::invoice_tx_key(&txid.to_string());
    for (key, value) in [
        (&record, "'{'"),
        (&record, "''"),
        (&record, "CAST(X'FF' AS TEXT)"),
        (&order, "CAST(X'FF' AS TEXT)"),
    ] {
        f.stores(key, value);
        assert!(f.is_asked_about(txid), "{key}: {value}");
    }
}

/// The same with one nobody noted: a Trezor's, a PSBT, or one the wallet
/// library sent.
#[test]
fn resend_takes_what_nobody_noted_for_something_the_client_has() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    f.session.hand_over.note(txid, None);
    let (run, before) = (f.run(), times(&[&one, &two], txid));
    f.engine.block_on(f.resend(txid)).unwrap().unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], txid) > before
    });
    assert_eq!(f.run(), run + 1, "one restart");
}

/// The same with a PSBT, as Tools and a Trezor send one.
#[test]
fn resend_of_a_psbt_in_the_same_run_hands_it_over_again() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let (sending, txid) = f.sends_psbt([&one, &two], 6, 79);
    until("no answer yet", || f.is_asked_about(txid));
    answered_by_the_other([&one, &two], [0, 0], txid);
    assert_eq!(f.engine.block_on(sending).unwrap().unwrap(), txid);
    until("its answer is kept", || !f.is_asked_about(txid));
    let (run, before) = (f.run(), times(&[&one, &two], txid));
    f.engine.block_on(f.resend(txid)).unwrap().unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], txid) > before
    });
    assert_eq!(f.run(), run + 1, "one restart");
}

/// Cancel has the client run anew, so it waits for a PSBT that is being sent,
/// which gets its answer.
#[test]
fn cancel_leaves_a_psbt_that_is_being_sent_its_answer() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let (sending, txid) = f.sends_psbt([&one, &two], 6, 79);
    let run = f.run();
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
            .await
    });
    // Longer than a restart takes.
    std::thread::sleep(Duration::from_secs(12));
    assert!(!cancel.is_finished() && f.run() == run, "Cancel waits");
    answered_by_the_other([&one, &two], [0, 0], txid);
    assert_eq!(f.engine.block_on(sending).unwrap().unwrap(), txid);
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

/// While Cancel waits for its turn the payment gets its answer after all: it is
/// sent, and nothing is abandoned.
#[test]
fn cancel_of_a_payment_that_is_answered_meanwhile_abandons_nothing() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, first, resumed) = unanswered_by(&[&one, &two], &Arc::default());
    let wallet = f.wallet;
    f.wallet = f.add_wallet();
    let (second, answered) = f.another_unanswered();
    let other = std::mem::replace(&mut f.wallet, wallet);
    let before = [times(&[&one], resumed), times(&[&two], resumed)];
    f.resume(&first.id).unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], resumed) > before[0] + before[1]
    });
    let run = f.run();
    let (session, id) = (Arc::clone(&f.session), second.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(other, &id, Step1Evidence::Unknown, Some(answered))
            .await
    });
    std::thread::sleep(Duration::from_secs(1));
    assert!(!cancel.is_finished(), "it waits");
    f.took(answered);
    f.wallet = other;
    f.eventually("it has its answer", &second.id, &sent_as(answered));
    f.wallet = wallet;
    answered_by_the_other([&one, &two], before, resumed);
    assert_eq!(refusal(f.engine.block_on(cancel).unwrap()), "sent");
    f.eventually("it has its answer", &first.id, &sent_as(resumed));
    f.wallet = other;
    assert_eq!(f.state_of(&second.id), sent_as(answered));
    let entry = f.session.hub.history.get(&other, &answered).unwrap();
    assert!(!entry.is_abandoned());
    assert_eq!(f.run(), run, "the client runs on");
}

/// Pressed twice at once: the client runs anew once.
#[test]
fn two_presses_of_resend_share_one_restart() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let (run, before) = (f.run(), times(&[&one, &two], txid));
    let both = [f.resend(txid), f.resend(txid)];
    for pressed in both {
        f.engine.block_on(pressed).unwrap().unwrap();
    }
    until("a peer has it again", || {
        times(&[&one, &two], txid) > before
    });
    assert_eq!(f.run(), run + 1, "one restart");
}

/// The connection does not come back: Resend says so.
#[test]
fn resend_that_finds_no_peer_says_so() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let sending = f.session.hand_over.again();
    let pressed = f.resend(txid);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!pressed.is_finished(), "it waits");
    drop((one, two));
    until("the peers are gone", || {
        f.session.sync_snapshot().unwrap().connected_peers == 0
    });
    drop(sending);
    let said = f.engine.block_on(pressed).unwrap();
    assert!(matches!(said, Err(EngineError::NoPeers)), "{said:?}");
    let entry = f.session.hub.history.get(&f.wallet, &txid).unwrap();
    assert!(entry.context.block_info().is_none() && !entry.is_abandoned());
}

/// A payment that is in a block by the time the client runs again is not sent
/// again.
#[test]
fn resend_of_a_payment_that_is_mined_meanwhile_says_so() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let paid = f.session.hub.history.get(&f.wallet, &txid).unwrap().tx;
    let run = f.run();
    let held = f.session.hand_over.again();
    let pressed = f.resend(txid);
    std::thread::sleep(Duration::from_secs(1));
    assert!(!pressed.is_finished() && f.run() == run, "it waits");
    f.mined_in_chain(7, paid);
    until("its block is noted", || {
        matches!(f.entry_of(txid), Some((Some(7), _)))
    });
    drop(held);
    let said = f.engine.block_on(pressed).unwrap();
    let confirmed = crate::tx_actions::TxActionRefusal::Confirmed;
    assert!(
        matches!(&said, Err(EngineError::TxActionRefused(why)) if *why == confirmed),
        "{said:?}"
    );
}

/// The same with one that is abandoned while Resend waits.
#[test]
fn resend_of_a_payment_that_is_abandoned_meanwhile_sends_nothing() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let before = times(&[&one, &two], txid);
    let held = f.session.hand_over.again();
    let pressed = f.resend(txid);
    std::thread::sleep(Duration::from_secs(1));
    assert!(!pressed.is_finished(), "it waits");
    let abandoned = f.session.abandon_transaction(f.wallet, txid);
    f.engine.block_on(abandoned).unwrap();
    drop(held);
    let said = f.engine.block_on(pressed).unwrap();
    let already = crate::tx_actions::TxActionRefusal::AlreadyAbandoned;
    assert!(
        matches!(&said, Err(EngineError::TxActionRefused(why)) if *why == already),
        "{said:?}"
    );
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(times(&[&one, &two], txid), before, "nothing goes out");
}

/// Two wallets: while a payment of one is resumed and waits for its answer,
/// Cancel in the other waits too.
#[test]
fn cancel_waits_for_the_answer_of_another_wallets_resume() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, first, resumed) = unanswered_by(&[&one, &two], &Arc::default());
    let wallet = f.wallet;
    f.wallet = f.add_wallet();
    let (second, cancelled) = f.another_unanswered();
    let other = std::mem::replace(&mut f.wallet, wallet);
    let before = [times(&[&one], resumed), times(&[&two], resumed)];
    f.resume(&first.id).unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], resumed) > before[0] + before[1]
    });
    let run = f.run();
    let (session, id) = (Arc::clone(&f.session), second.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(other, &id, Step1Evidence::Unknown, Some(cancelled))
            .await
    });
    // Longer than a restart takes.
    std::thread::sleep(Duration::from_secs(12));
    assert!(!cancel.is_finished() && f.run() == run, "Cancel waits");
    answered_by_the_other([&one, &two], before, resumed);
    f.eventually("it has its answer", &first.id, &sent_as(resumed));
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

/// Cancel waits for its turn while a Resume has it. The second step of another
/// payment goes out meanwhile.
#[test]
fn another_payment_goes_on_while_cancel_waits_for_its_turn() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, first, resumed) = unanswered_by(&[&one, &two], &Arc::default());
    let wallet = f.wallet;
    f.wallet = f.add_wallet();
    let (second, cancelled) = f.another_unanswered();
    let other = std::mem::replace(&mut f.wallet, wallet);
    let third = authorized_route_past(&f, false, &[resumed]);
    *f.session.route_auto.broadcaster.lock().unwrap() = None;
    let before = times(&[&one, &two], resumed);
    f.resume(&first.id).unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], resumed) > before
    });
    let (session, id) = (Arc::clone(&f.session), second.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(other, &id, Step1Evidence::Unknown, Some(cancelled))
            .await
    });
    std::thread::sleep(Duration::from_secs(1));
    tip_at(&f, 7, vec![funding(&third.own_address, 83, EXPECTED)]);
    f.auto();
    let paid: Txid = f.bound(&third.id).unwrap().parse().unwrap();
    assert!(times(&[&one, &two], paid) > 0, "a peer has the third");
    assert!(!cancel.is_finished(), "Cancel still waits");
    let state = f.state_of(&first.id);
    assert!(matches!(state, RouteState::Sending { .. }), "{state:?}");
}

/// The same while Cancel waits for a PSBT that is being sent, which holds the
/// coins of its own wallet.
#[test]
fn another_payment_goes_on_while_cancel_waits_for_what_is_being_sent() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, first, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let (wallet, other) = (f.wallet, f.add_wallet());
    let (sending, _) = f.sends_psbt([&one, &two], 6, 79);
    f.wallet = other;
    let third = authorized_route(&f, false);
    *f.session.route_auto.broadcaster.lock().unwrap() = None;
    let (session, id) = (Arc::clone(&f.session), first.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
            .await
    });
    std::thread::sleep(Duration::from_secs(1));
    tip_at(&f, 7, vec![funding(&third.own_address, 83, EXPECTED)]);
    let session = Arc::clone(&f.session);
    let _pass = (f.session.rt).spawn(async move { session.route_auto_finish().await });
    until("a peer has the third", || {
        let paid = f.bound(&third.id);
        paid.is_some_and(|paid| times(&[&one, &two], paid.parse().unwrap()) > 0)
    });
    assert!(!sending.is_finished(), "the PSBT has no answer yet");
    assert!(!cancel.is_finished(), "Cancel waits");
}

/// What begins being sent while Cancel waits doesn't make it wait any longer.
#[test]
fn cancel_waits_only_so_long_for_all_that_is_being_sent() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let wait = Duration::from_secs(40);
    *f.session.hand_over.waits.lock().unwrap() = Some(wait);
    let (run, first) = (f.run(), f.session.payment_broadcasts());
    let (looked, has_looked) = std::sync::mpsc::channel();
    let (release, held) = tokio::sync::oneshot::channel();
    *f.session.route_auto.cancel_looked.lock().unwrap() = Some((looked, held));
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
            .await
    });
    has_looked.recv_timeout(Duration::from_secs(60)).unwrap();
    let began = Instant::now();
    release.send(()).unwrap();
    std::thread::sleep(Duration::from_secs(20));
    let routes = f.engine.block_on(crate::send::route::hold_routes());
    let (waits, at_the_lock) = std::sync::mpsc::channel();
    *f.session.route_auto.cancel_waits.lock().unwrap() = Some(waits);
    drop(first);
    at_the_lock.recv_timeout(Duration::from_secs(10)).unwrap();
    let second = f.session.payment_broadcasts();
    drop(routes);
    let said = f.engine.block_on(cancel).unwrap();
    let took = began.elapsed();
    println!("Cancel gave up after {took:?}");
    assert_eq!(refusal(said), "busy");
    assert!(took >= wait && took < Duration::from_secs(55), "{took:?}");
    assert_eq!(
        (f.run(), f.state_of(&record.id)),
        (run, unknown(unanswered))
    );
    drop(second);
    let view = f.cancel_asked(&record.id, Some(unanswered)).unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

impl Fixture {
    /// Cancel once it waits for its turn, which `meanwhile` runs before.
    fn cancel_after(&self, id: &str, unanswered: Txid, meanwhile: impl FnOnce()) -> String {
        let one = &self.session.hand_over.one;
        let turn = self.engine.block_on(Arc::clone(one).lock_owned());
        let asking = Arc::strong_count(one);
        let (session, wallet, id) = (Arc::clone(&self.session), self.wallet, id.to_owned());
        let cancel = (self.session.rt).spawn(async move {
            session
                .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
                .await
        });
        until("Cancel waits for its turn", || {
            Arc::strong_count(one) > asking
        });
        meanwhile();
        drop(turn);
        let said = refusal(self.engine.block_on(cancel).unwrap());
        let entry = self.session.hub.history.get(&self.wallet, &unanswered);
        assert!(!entry.unwrap().is_abandoned());
        said
    }
}

/// Resume is pressed while Cancel waits: the payment goes out again, and Cancel
/// leaves it alone.
#[test]
fn cancel_that_waits_leaves_a_payment_that_is_resumed_alone() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let before = times(&[&one, &two], unanswered);
    let said = f.cancel_after(&record.id, unanswered, || {
        f.resume(&record.id).unwrap();
    });
    assert_eq!(said, "sent");
    until("a peer has it again", || {
        times(&[&one, &two], unanswered) > before
    });
}

/// Resume sends it once more and gets no answer again, all between Cancel's two
/// looks: it reads as before, and Cancel leaves it alone. The user was asked
/// about the time before.
#[test]
fn cancel_leaves_a_payment_alone_that_was_sent_once_more_since_it_looked() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let (looked, has_looked) = std::sync::mpsc::channel();
    let (release, held) = tokio::sync::oneshot::channel();
    *f.session.route_auto.cancel_looked.lock().unwrap() = Some((looked, held));
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
            .await
    });
    has_looked.recv_timeout(Duration::from_secs(60)).unwrap();
    let (run, before) = (f.run(), times(&[&one, &two], unanswered));
    f.resume(&record.id).unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], unanswered) > before
    });
    until("no answer once more", || {
        f.state_of(&record.id) == unknown(unanswered)
    });
    assert_eq!(f.run(), run + 1);
    release.send(()).unwrap();
    assert_eq!(refusal(f.engine.block_on(cancel).unwrap()), "unsure");
    let entry = f.session.hub.history.get(&wallet, &unanswered).unwrap();
    assert!(!entry.is_abandoned());
    assert_eq!(f.state_of(&record.id), unknown(unanswered));
    assert_eq!(f.run(), run + 1, "the client runs on");
    let view = f.cancel_asked(&record.id, Some(unanswered)).unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

/// The same with a Resume in the other wallet, which has the client run anew.
#[test]
fn resume_waits_for_the_answer_of_another_wallets_resume() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, first, resumed) = unanswered_by(&[&one, &two], &Arc::default());
    let wallet = f.wallet;
    f.wallet = f.add_wallet();
    let (second, next) = f.another_unanswered();
    let other = std::mem::replace(&mut f.wallet, wallet);
    let before = [times(&[&one], resumed), times(&[&two], resumed)];
    f.resume(&first.id).unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], resumed) > before[0] + before[1]
    });
    let run = f.run();
    f.wallet = other;
    f.resume(&second.id).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(f.run(), run, "the restart waits");
    answered_by_the_other([&one, &two], before, resumed);
    let sent = times(&[&one, &two], next);
    until("the other one goes again", || {
        times(&[&one, &two], next) > sent
    });
    f.wallet = wallet;
    f.eventually("it has its answer", &first.id, &sent_as(resumed));
}

/// Resend in one wallet while Cancel in the other has the client run anew: the
/// payment is at a peer before the client it was given to stops.
#[test]
fn a_resend_reaches_a_peer_before_another_wallets_cancel_restarts_the_client() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let wallet = f.wallet;
    let sent = f.sent_and_taken([&one, &two], 6, 79);
    f.wallet = f.add_wallet();
    let (second, cancelled) = f.another_unanswered();
    let other = std::mem::replace(&mut f.wallet, wallet);
    let before = times(&[&one, &two], sent);
    let run = f.run();
    let pressed = f.resend(sent);
    until("the client runs anew", || f.run() > run);
    let (session, id) = (Arc::clone(&f.session), second.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(other, &id, Step1Evidence::Unknown, Some(cancelled))
            .await
    });
    while !(pressed.is_finished() && cancel.is_finished()) {
        // Before the client runs anew a second time, for Cancel.
        let again = times(&[&one, &two], sent) > before;
        assert!(again || f.run() == run + 1, "no peer has it yet");
        std::thread::sleep(Duration::from_millis(5));
    }
    f.engine.block_on(pressed).unwrap().unwrap();
    assert!(times(&[&one, &two], sent) > before);
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

/// Whatever ends a Resend, it holds up nothing after it: Cancel of another
/// payment goes through at once.
fn cancel_goes_at_once_after(how: &str, end: impl FnOnce(&Fixture, Txid, &mut Vec<Peer>)) {
    let mut peers = vec![Peer::new(), Peer::new()];
    let (f, record, unanswered) = unanswered_by(&[&peers[0], &peers[1]], &Arc::default());
    let txid = f.sent_and_taken([&peers[0], &peers[1]], 6, 79);
    end(&f, txid, &mut peers);
    assert!(!f.session.hand_over.runs_again(), "{how}: still counted");
    let began = Instant::now();
    assert!(
        f.engine
            .block_on(f.session.others_are_sent(f.session.send_limit()))
    );
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "{how}: it waited"
    );
    if f.session.spv_state().unwrap() != crate::SpvState::Running {
        f.engine
            .block_on(f.session.start_spv_unreachable())
            .unwrap();
        // It returns once the start is scheduled.
        until("the client runs", || {
            f.session.spv_state().unwrap() == crate::SpvState::Running
        });
    }
    let view = f.cancel_asked(&record.id, Some(unanswered)).unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true }, "{how}");
}

/// The app closes while Resend waits for what else is being sent, one of two
/// for the other, or Cancel does: it doesn't wait for that.
fn closes_soon(
    waits: impl FnOnce(
        &Fixture,
        Txid,
        &str,
        Txid,
    ) -> Vec<tokio::task::JoinHandle<Result<(), EngineError>>>,
) {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let _sending = f.session.hand_over.again();
    let waits = waits(&f, txid, &record.id, unanswered);
    std::thread::sleep(Duration::from_secs(1));
    assert!(waits.iter().all(|pressed| !pressed.is_finished()));
    let routes = f.engine.block_on(crate::send::route::hold_routes());
    let began = Instant::now();
    let session = Arc::clone(&f.session);
    f.engine.block_on(async move { session.close().await });
    let took = began.elapsed();
    println!("closed after {took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    for pressed in waits {
        let said = f.engine.block_on(pressed).unwrap();
        assert!(said.is_err(), "{said:?}");
    }
    drop(routes);
}

#[test]
fn a_resend_that_waits_does_not_hold_up_the_close() {
    closes_soon(|f, txid, _, _| vec![f.resend(txid), f.resend(txid)]);
}

#[test]
fn a_cancel_that_waits_does_not_hold_up_the_close() {
    closes_soon(|f, _, id, unanswered| {
        let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, id.to_owned());
        vec![(f.session.rt).spawn(async move {
            session
                .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
                .await
                .map(|_| ())
        })]
    });
}

fn counted(f: &Fixture, pressed: &tokio::task::JoinHandle<Result<(), EngineError>>) {
    until("it is handed over", || {
        f.session.hand_over.runs_again() || pressed.is_finished()
    });
    assert!(!pressed.is_finished());
}

#[test]
fn a_resend_without_a_peer_holds_up_nothing_after_it() {
    cancel_goes_at_once_after("no peer", |f, txid, peers| {
        let before = times(&[&peers[0], &peers[1]], txid);
        let pressed = f.resend(txid);
        until("a peer has it again", || {
            times(&[&peers[0], &peers[1]], txid) > before
        });
        peers.clear();
        nobody_can_tell(&f.engine.block_on(pressed).unwrap());
    });
}

#[test]
fn a_resend_that_waited_too_long_holds_up_nothing_after_it() {
    cancel_goes_at_once_after("time limit", |f, txid, _| {
        *f.session.hand_over.waits.lock().unwrap() = Some(Duration::from_secs(1));
        let (run, sending) = (f.run(), f.session.payment_broadcasts());
        let said = f.engine.block_on(f.resend(txid)).unwrap();
        assert_eq!(refusal(said), "busy");
        assert_eq!(f.run(), run);
        drop(sending);
        *f.session.hand_over.waits.lock().unwrap() = None;
    });
}

#[test]
fn a_resend_whose_client_stops_holds_up_nothing_after_it() {
    cancel_goes_at_once_after("the client stops", |f, txid, peers| {
        let before = times(&[&peers[0], &peers[1]], txid);
        let pressed = f.resend(txid);
        until("a peer has it again", || {
            times(&[&peers[0], &peers[1]], txid) > before
        });
        f.engine.block_on(f.session.stop_spv()).unwrap();
        nobody_can_tell(&f.engine.block_on(pressed).unwrap());
    });
}

fn nobody_can_tell(said: &Result<(), EngineError>) {
    let unknown = matches!(
        said,
        Err(EngineError::Send(SendFailure::BroadcastUnknown { .. }))
    );
    assert!(unknown, "{said:?}");
}

/// Another client replaces the one that has the payment before it is known to
/// have gone out.
#[test]
fn a_resend_whose_client_is_replaced_says_that_nobody_can_tell() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let pressed = f.resend(txid);
    counted(&f, &pressed);
    f.session.request_rebroadcast_rebuild();
    nobody_can_tell(&f.engine.block_on(pressed).unwrap());
}

/// Resend gives up before its own hand-off, and the app has sent the payment
/// again by itself meanwhile, as it does once the client ran anew.
#[test]
fn a_resend_that_gives_up_after_the_app_sent_the_payment_says_that_nobody_can_tell() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    *f.session.hand_over.waits.lock().unwrap() = Some(Duration::from_secs(2));
    let sending = f.session.hand_over.again();
    let said = f.engine.block_on(f.resend(txid)).unwrap();
    assert_eq!(refusal(said), "busy");
    *f.session.hand_over.waits.lock().unwrap() = Some(Duration::from_secs(10));
    let pressed = f.resend(txid);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!pressed.is_finished(), "it waits");
    f.session.hand_over.note(txid, Some(f.run() + 1));
    nobody_can_tell(&f.engine.block_on(pressed).unwrap());
    drop(sending);
}

/// What the library can come back with at once while the client runs and has
/// peers. Only a refused hand-off is one that did not happen, and only an
/// accepted one is sent again; the payment stays as it was in each case.
#[test]
fn an_answer_at_once_is_sent_not_sent_or_not_known() {
    use platform_wallet::PlatformWalletError as Pw;
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    let txid = f.sent_and_taken([&one, &two], 6, 79);
    let (run, before) = (f.run(), times(&[&one, &two], txid));
    let earlier = Some(run - 1);
    let state = || {
        let coins = (f.engine)
            .block_on((f.session).utxos(f.wallet, crate::coins::CoinFilter::default()))
            .unwrap();
        let entry = f.session.hub.history.get(&f.wallet, &txid).unwrap();
        let marked = (f.engine).block_on(f.session.read_abandon_mark(f.wallet, txid));
        let coins: Vec<_> = (coins.iter())
            .map(|c| (c.outpoint, c.amount, c.reserved, c.user_locked))
            .collect();
        (
            coins,
            f.session.hub.announced_at(&txid),
            f.session.spends.snapshot(&f.wallet),
            entry.is_abandoned(),
            marked.unwrap(),
        )
    };
    let was = state();
    let says = |says: Pw| {
        // Sent by an earlier run: this one has not got it.
        f.session.hand_over.note(txid, earlier);
        *f.session.hand_over.library_says.lock().unwrap() = Some(Err(says));
        let said = f.engine.block_on(f.resend(txid)).unwrap();
        assert_eq!(state(), was, "{said:?}");
        assert_eq!(f.run(), run);
        assert_eq!(f.session.sync_snapshot().unwrap().connected_peers, 2);
        (said, f.session.hand_over.run_of(&txid))
    };
    let (said, noted) = says(Pw::TransactionBroadcast("no connected peers".into()));
    assert!(matches!(said, Err(EngineError::NoPeers)), "{said:?}");
    assert_eq!(noted, earlier, "this run did not get it");
    for unclear in [
        Pw::TransactionBroadcastUnconfirmed("the client stops".into()),
        Pw::SpvError("an error nobody listed".into()),
    ] {
        let (said, noted) = says(unclear);
        nobody_can_tell(&said);
        assert_eq!(noted, Some(run), "this run can have it");
    }
    assert_eq!(times(&[&one, &two], txid), before);
    // The next press has the client run anew, and a peer gets it.
    f.engine.block_on(f.resend(txid)).unwrap().unwrap();
    until("a peer has it again", || {
        times(&[&one, &two], txid) > before
    });
    assert_eq!(f.run(), run + 1);
}

/// The app sends a payment by itself while Resend hands it over: a refused
/// hand-off takes back its own note alone.
#[test]
fn a_refused_hand_off_leaves_the_note_of_another() {
    let txid: Txid = "11".repeat(32).parse().unwrap();
    let noted = |second_refused: bool, first_refused: bool| {
        let hand_over = crate::hand_over::HandOver::default();
        hand_over.begins(txid, 1);
        let (first, second) = (hand_over.begins(txid, 2), hand_over.begins(txid, 2));
        if first_refused {
            hand_over.refused(txid, first);
        }
        if second_refused {
            hand_over.refused(txid, second);
        }
        hand_over.run_of(&txid)
    };
    assert_eq!(noted(false, false), Some(2));
    assert_eq!(noted(false, true), Some(2), "the second got through");
    assert_eq!(noted(true, false), Some(2), "the first got through");
    let hand_over = crate::hand_over::HandOver::default();
    let only = hand_over.begins(txid, 2);
    hand_over.refused(txid, only);
    assert_eq!(hand_over.run_of(&txid), None);
}

/// An ordinary payment: the client that runs counts as having it unless the
/// hand-off was refused.
#[test]
fn send_notes_a_hand_off_unless_it_was_refused() {
    use platform_wallet::PlatformWalletError as Pw;
    let (one, two) = (Peer::new(), Peer::new());
    let (f, _, _) = unanswered_by(&[&one, &two], &Arc::default());
    for (n, (says, noted)) in [
        (Err(Pw::TransactionBroadcast("no peer".into())), false),
        (
            Err(Pw::TransactionBroadcastUnconfirmed("no answer".into())),
            true,
        ),
        (Ok(()), true),
    ]
    .into_iter()
    .enumerate()
    {
        let what = format!("{says:?}");
        let n = u8::try_from(n).unwrap();
        tip_at(
            &f,
            6 + u32::from(n),
            vec![funding(&f.own_address(), 90 + n, EXPECTED)],
        );
        f.relock_and_unlock();
        let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
        let prepared = (f.engine)
            .block_on(draft.prepare(f.spend_grant(AMOUNT + FEE_ROOM)))
            .unwrap();
        let txid: Txid = prepared.summary().txid.parse().unwrap();
        *f.session.hand_over.library_says.lock().unwrap() = Some(says);
        let _ = f.engine.block_on(draft.broadcast(prepared));
        assert!(f.session.hand_over.library_says.lock().unwrap().is_none());
        assert_eq!(f.session.hand_over.run_of(&txid).is_some(), noted, "{what}");
    }
}

#[test]
fn a_resend_while_the_app_locks_holds_up_nothing_after_it() {
    cancel_goes_at_once_after("the app locks", |f, txid, peers| {
        let before = times(&[&peers[0], &peers[1]], txid);
        let pressed = f.resend(txid);
        counted(f, &pressed);
        f.session.lock_vault_sync().unwrap();
        f.engine.block_on(pressed).unwrap().unwrap();
        assert!(times(&[&peers[0], &peers[1]], txid) > before);
    });
}

#[test]
fn a_resend_whose_wallet_closes_holds_up_nothing_after_it() {
    let (one, two) = (Peer::new(), Peer::new());
    let (mut f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let wallet = f.wallet;
    f.wallet = f.add_wallet();
    let sent = f.sent_and_taken([&one, &two], 6, 79);
    let pressed = f.resend(sent);
    counted(&f, &pressed);
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let _ = f.engine.block_on(pressed).unwrap();
    assert!(!f.session.hand_over.runs_again(), "still counted");
    f.wallet = wallet;
    let view = f.cancel_asked(&record.id, Some(unanswered)).unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}
