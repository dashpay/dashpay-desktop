//! The next payment to an address asks about an earlier one that has no answer from
//! the network (`platform/abandoned_payment.rs`).

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;

use super::abandoned_payment_tests::{New, OPEN, new};
use super::*;
use crate::platform::abandoned_payment::answered_key;

const OTHER: &str = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

impl Wallet {
    /// The earlier payments that one from the coin `n` to `to` asks about: what
    /// each paid there, and where.
    fn asks_of(&self, to: &[&str], n: usize) -> Vec<(String, Option<u64>, Option<String>)> {
        self.session().hub.settle_rereads();
        let asks = self.earlier(&new(to, n)).into_iter();
        asks.map(|a| {
            assert!(!a.arrived && !a.unsure, "{a:?}");
            (a.txid, a.duffs, a.to)
        })
        .collect()
    }

    fn asks(&self, n: usize) -> Vec<String> {
        let asks = self.asks_of(&[FOREIGN], n).into_iter();
        asks.map(|a| a.0).collect()
    }

    /// What it asks about now.
    fn assert_lists(&self, n: usize, of: &[&Transaction], when: &str) {
        let mut want: Vec<String> = of.iter().map(|tx| tx.txid().to_string()).collect();
        want.sort();
        let mut asks = self.asks(n);
        asks.sort();
        assert_eq!(asks, want, "{when}");
    }

    fn assert_asks(&self, n: usize, of: &[&Transaction], when: &str) {
        self.assert_lists(n, of, when);
        if of.is_empty() {
            return self.goes(&new(&[FOREIGN], n));
        }
        let draft = self.draft(&new(&[FOREIGN], n));
        match self.engine.block_on(draft.prepare(self.grant())) {
            Err(EngineError::Contact(e)) => assert_eq!(e.code(), OPEN, "{when}"),
            other => panic!("{when}: {other:?}"),
        }
    }

    /// What a payment to [`FOREIGN`] asks about now, whether or not it has coins yet.
    fn assert_asked_now(&self, of: &[&Transaction], when: &str) {
        let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let to = crate::platform::abandoned_payment::To {
            addresses: vec![to],
            ..Default::default()
        };
        let (session, wallet) = (self.session(), self.id);
        let asked = self.engine.block_on(async move {
            let none = Default::default();
            crate::platform::abandoned_payment::standing(&session, wallet, &to, &none).await
        });
        let asked: Vec<String> = asked.unwrap().into_iter().map(|a| a.txid).collect();
        let want: Vec<String> = of.iter().map(|tx| tx.txid().to_string()).collect();
        assert_eq!(asked, want, "{when}");
    }

    /// A peer that `tx` was not sent to announces it.
    fn announced(&self, tx: &Transaction) {
        let answer = dash_spv::SyncEvent::TransactionBroadcastResult {
            txid: tx.txid(),
            result: dash_spv::BroadcastResult::Accepted { relayed_by: 1 },
        };
        dash_spv::EventHandler::on_sync_event(&*self.session().hub, &answer);
    }

    /// The same, and `meanwhile` runs between that and its note.
    fn announced_while(&self, tx: &Transaction, meanwhile: impl FnOnce()) {
        let held = Arc::new(crate::coins::TestPause::default());
        *self.session().hub.pause_answer.lock().unwrap() = Some(Arc::clone(&held));
        self.announced(tx);
        assert!(held.wait_reached(std::time::Duration::from_secs(20)));
        meanwhile();
        held.release.notify_one();
        eventually("it is through", || {
            held.done.load(std::sync::atomic::Ordering::SeqCst)
        });
    }

    fn answers(&self, tx: &Transaction) {
        self.announced(tx);
        eventually("the answer is kept", || {
            let kept = self.setting(&answered_key(tx.txid()));
            kept.is_some_and(|kept| kept.starts_with('1'))
        });
    }

    /// The app has followed the chain: it has `tx` in a block or in none, and keeps an
    /// answer about it or none.
    fn stands(&self, tx: &Transaction, in_a_block: bool, answered: bool, when: &str) {
        let what = format!("{when}: in a block {in_a_block}, answered {answered}");
        eventually(&what, || {
            let entry = self.session().hub.history.get(&self.id, &tx.txid());
            let kept = self.setting(&answered_key(tx.txid()));
            entry.is_some_and(|e| e.context.block_info().is_some()) == in_a_block
                && kept.is_some_and(|kept| kept.starts_with('1')) == answered
        });
    }

    /// The same once the store has let go of what `tx` spent in the block that was replaced.
    fn taken_back(&self, tx: &Transaction, answered: bool, when: &str) {
        eventually("its spends are gone", || {
            !self.spenders().contains(&tx.txid())
        });
        self.stands(tx, false, answered, when);
    }

    /// The app ends and starts, and reads no block.
    fn start(&self) {
        let session = self.session.take().unwrap();
        *self.session.borrow_mut() = Some(reopen(&self.engine, session));
    }

    fn setting(&self, key: &str) -> Option<String> {
        let (scope, key) = (self.id.to_string(), key.to_owned());
        let session = self.session();
        let read = session.appdb_op(move |db| db.setting(&scope, &key));
        self.engine.block_on(read).unwrap()
    }

    /// Sends `new` and gets no answer. The library records it as it hands it over.
    fn sends(&self, new: &New<'_>) -> Transaction {
        let tx = self.pay(new, Handed::Maybe);
        self.records(&tx);
        tx
    }

    fn records(&self, tx: &Transaction) {
        let session = self.session();
        mempool(&self.engine, &session, self.id, tx);
        wait_stored(&session, self.id, &[tx.txid()]);
    }

    /// Sends one from the coin `coin` to [`FOREIGN`], past the question about `accepted`.
    fn pays_past(&self, coin: OutPoint, accepted: &[&Transaction], ends: Handed) -> Transaction {
        let draft = self.draft(&new(&[FOREIGN], 0));
        draft.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
        let accepted = accepted.iter().map(|tx| tx.txid().to_string()).collect();
        draft.set_payee(None, accepted).unwrap();
        let net = self.net(ends);
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let prepared = self.engine.block_on(draft.prepare(self.grant())).unwrap();
        let sent = self.engine.block_on(draft.broadcast(prepared));
        assert_eq!(sent.is_ok(), ends == Handed::Over, "{sent:?}");
        let tx = net.seen.lock().unwrap()[0].0.clone();
        self.records(&tx);
        tx
    }
}

/// What ends the question about a payment without an answer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Answer,
    Lock,
    Block,
    SpentElsewhere,
}

/// It asks at once, and after each start, until something ends it. Then it doesn't
/// ask again, whatever follows.
#[test]
fn the_next_payment_asks_until_the_first_is_answered() {
    for end in [End::Answer, End::Lock, End::Block, End::SpentElsewhere] {
        for started in [false, true] {
            let when = format!("{end:?}, started {started}");
            let wallet = Wallet::new();
            let first = wallet.sends(&new(&[FOREIGN], 0));
            wallet.assert_asks(1, &[&first], &when);
            let other = wallet.asks_of(&[OTHER], 1);
            assert!(other.is_empty(), "{when}: another address");
            if started {
                wallet.restart();
                wallet.assert_asks(1, &[&first], &format!("{when}: after a start"));
            }
            match end {
                End::Answer => wallet.answers(&first),
                End::Lock => instant_lock(&wallet.engine, &wallet.session(), wallet.id, &first),
                End::Block => {
                    wallet.in_the_next_block(&first);
                    wallet.scan();
                }
                End::SpentElsewhere => {
                    let coin = wallet.coins[0];
                    let mut rival = super::super::spend_of(
                        coin,
                        vec![(super::super::elsewhere(), COIN - 1_000)],
                    );
                    let owner = &wallet.funded.output[0].script_pubkey;
                    let owner = dashcore::Address::from_script(owner, dashcore::Network::Regtest);
                    rival = super::super::signed_by_wallet_each(
                        &wallet.engine,
                        &wallet.session(),
                        wallet.id,
                        &[owner.unwrap()],
                        rival,
                    );
                    wallet.in_the_next_block(&rival);
                    wallet.scan();
                    wallet.chain_locked();
                }
            }
            wallet.assert_asks(1, &[], &format!("{when}: ended"));
            wallet.restart();
            wallet.assert_asks(1, &[], &format!("{when}: ended, after a start"));
        }
    }
}

/// So it does while the wallet's history doesn't have the first one, as right after it
/// was sent, unless that got its answer, or a block spent its coins.
#[test]
fn a_payment_the_history_does_not_have_is_asked_about() {
    let wallet = Wallet::new();
    let forget = |tx: &Transaction| {
        let session = wallet.session();
        (session.hub.history).with_wallet(wallet.id, |h| h.txs.remove(&tx.txid()));
    };
    let first = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
    forget(&first);
    wallet.assert_asks(1, &[&first], "sent");
    assert!(wallet.asks_of(&[OTHER], 1).is_empty(), "another address");
    let note = answered_key(first.txid());
    wallet.set(note.clone(), Some("1"));
    wallet.assert_asks(1, &[], "answered");
    wallet.set(note, None);
    let order = crate::tx_actions::invoice_tx_key(&first.txid().to_string());
    wallet.set(order.clone(), Some(&"07".repeat(32)));
    wallet.assert_asks(1, &[], "an order's");
    wallet.set(order, None);
    wallet.assert_asks(1, &[&first], "no order's");
    wallet.in_the_next_block(&first);
    wallet.scan();
    wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
    forget(&first);
    wallet.assert_asks(1, &[], "in a block");
}

impl Wallet {
    /// A payment that the network took, with change or none, in a block that is read
    /// after a start: without change the store has no record of it there.
    fn mined_after_a_start(&self, change: bool) -> Transaction {
        let source = CoinSource::Outpoints(vec![self.coins[0]]);
        let amount = if change { COIN / 4 } else { COIN };
        let (_, seen) = self.send(source, amount, !change, Handed::Over, None);
        let tx = seen[0].0.clone();
        assert_eq!(tx.output.len(), 1 + usize::from(change));
        self.records(&tx);
        self.assert_asks(1, &[], "answered");
        self.restart();
        self.in_the_next_block(&tx);
        self.scan();
        eventually("its block is stored", || {
            self.spenders().contains(&tx.txid())
        });
        self.assert_asks(1, &[], "in a block");
        tx
    }

    /// What spent the wallet's coins in the blocks its store knows.
    fn spenders(&self) -> Vec<Txid> {
        let db = self
            .session()
            .data_dir()
            .join(crate::session::WALLET_DB_FILE);
        let all = |_, _: &dashcore::BlockHash| true;
        let spent = crate::fork_marks::spenders(&db, &self.id.0, 0, all);
        spent.unwrap().into_keys().collect()
    }

    /// The headers have another block in the place of the last one, and the app compares
    /// them: what it scans is as before. They are saved for the next start. One that this
    /// run scanned stays in its block until the sync follows, so the app starts before.
    fn headers_replace_the_last_block(&self) {
        self.start();
        self.headers_have_another_last_block();
    }

    /// The headers of the chain as it is are saved for the next start.
    fn saves_headers(&self) {
        let chain: Vec<_> = (FUNDED_AT..=self.tip.get())
            .map(|height| {
                let block = super::super::block_with(self.block(height));
                (height, block.block_hash(), block.header.time)
            })
            .collect();
        crate::chain_gaps::tests::write_headers_of(self.session().data_dir(), &chain);
    }

    fn headers_have_another_last_block(&self) {
        let (session, there) = (
            self.session(),
            dashcore::BlockHash::from_byte_array([0xff; 32]),
        );
        let chain = [(self.tip.get(), there)];
        super::super::own_spend_disk_tests::header_chain(&session, &chain);
        self.engine.block_on(session.note_replaced_blocks());
        self.engine.block_on(session.settle_fork_marks(self.id));
        session.hub.settle_rereads();
        crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    }
}

/// A replaced block ends the answer of a payment with change and of one without, which has
/// no record there. The wallet follows it, and the next starts change nothing.
#[test]
fn a_replaced_block_ends_an_answer_with_change_and_without() {
    for change in [true, false] {
        let when = format!("change {change}");
        let wallet = Wallet::new();
        let first = wallet.mined_after_a_start(change);
        wallet.replaces_the_last_block();
        wallet.taken_back(&first, false, &when);
        wallet.assert_asks(1, &[&first], &format!("{when}: replaced"));
        wallet.start();
        wallet.stands(&first, false, false, &when);
        wallet.assert_asks(1, &[&first], &format!("{when}: after a start"));
        wallet.answers(&first);
        wallet.assert_asks(1, &[], &format!("{when}: answered again"));
        wallet.start();
        wallet.stands(&first, false, true, &when);
        wallet.assert_asks(1, &[], &format!("{when}: answered, after a start"));
    }
}

/// So it does where the sent mark of the payment does not read.
#[test]
fn a_replaced_block_ends_an_answer_whose_sent_mark_does_not_read() {
    for change in [true, false] {
        let when = format!("change {change}");
        let wallet = Wallet::new();
        let first = wallet.mined_after_a_start(change);
        let txid = first.txid();
        super::super::sent_marks_do_not_read(&wallet.session(), wallet.id, txid);
        wallet.replaces_the_last_block();
        wallet.taken_back(&first, false, &when);
        let note = wallet.setting(&answered_key(txid));
        assert!(note.is_some_and(|note| note.starts_with("0:")), "{when}");
        wallet.start();
        wallet.stands(&first, false, false, &format!("{when}: after a start"));
    }
}

/// How the app comes to follow what only the headers show.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Follows {
    /// It runs, and the wallet is open.
    AtOnce,
    /// The same, and then it starts.
    Started,
    /// The wallet is closed, and is opened after that.
    Opened,
}

/// The headers alone show a replaced block. An answer from before that is over, and one
/// since then counts, also when a later start looks at that block again.
#[test]
fn an_answer_counts_once_it_follows_the_replaced_block() {
    for change in [true, false] {
        for (before, how) in [
            (false, Follows::AtOnce),
            (true, Follows::AtOnce),
            (false, Follows::Started),
            (false, Follows::Opened),
        ] {
            let when = format!("change {change}, before {before}, {how:?}");
            let wallet = Wallet::new();
            let first = wallet.mined_after_a_start(change);
            if before {
                wallet.answers(&first);
            }
            let note = || wallet.setting(&answered_key(first.txid()));
            if how == Follows::Opened {
                wallet.start();
                let session = wallet.session();
                wallet
                    .engine
                    .block_on(session.unload_wallet(wallet.id))
                    .unwrap();
                wallet.headers_have_another_last_block();
                assert_eq!(note().as_deref(), Some("1"), "{when}: closed");
                wallet
                    .engine
                    .block_on(session.load_wallet(wallet.id))
                    .unwrap();
            } else {
                wallet.headers_replace_the_last_block();
            }
            if how == Follows::Started {
                wallet.start();
            }
            wallet.stands(&first, false, false, &when);
            wallet.assert_asked_now(&[&first], &format!("{when}: replaced"));
            let mark = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, first.txid());
            assert_eq!(
                wallet.setting(&mark).is_some(),
                change,
                "{when}: only a record has a mark"
            );
            wallet.answers(&first);
            wallet.assert_asked_now(&[], &format!("{when}: answered since"));
            for _ in 0..2 {
                wallet.start();
                wallet.taken_back(&first, true, &when);
                wallet.assert_asked_now(&[], &format!("{when}: after a start"));
            }
        }
    }
}

/// The headers show it, a peer takes the payment, and only then the sync follows: the
/// answer still counts, also after a start.
#[test]
fn an_answer_before_the_sync_follows_still_counts() {
    for change in [true, false] {
        let when = format!("change {change}");
        let wallet = Wallet::new();
        let first = wallet.mined_after_a_start(change);
        wallet.headers_replace_the_last_block();
        wallet.stands(&first, false, false, &when);
        wallet.assert_asked_now(&[&first], &format!("{when}: the headers show it"));
        wallet.answers(&first);
        wallet.assert_asked_now(&[], &format!("{when}: answered"));
        wallet.replaces_the_last_block();
        wallet.stands(&first, false, true, &when);
        wallet.assert_asked_now(&[], &format!("{when}: the sync follows"));
        wallet.start();
        wallet.stands(&first, false, true, &when);
        wallet.assert_asked_now(&[], &format!("{when}: after a start"));
    }
}

/// An answer that came before the block was replaced is no answer since, however late the
/// app gets to it. It asks until the next one, or until the payment is in a block.
#[test]
fn an_answer_noted_after_a_replaced_block_counts_from_when_it_came() {
    for change in [true, false] {
        for answered in [true, false] {
            let when = format!("change {change}, answered {answered}");
            let wallet = Wallet::new();
            let first = wallet.mined_after_a_start(change);
            wallet.announced_while(&first, || {
                wallet.replaces_the_last_block();
                wallet.taken_back(&first, false, &when);
            });
            wallet.assert_asked_now(&[&first], &format!("{when}: it came before"));
            wallet.start();
            wallet.stands(&first, false, false, &when);
            wallet.assert_asked_now(&[&first], &format!("{when}: after a start"));
            if answered {
                wallet.announced_while(&first, || ());
            } else {
                wallet.in_the_next_block(&first);
                wallet.scan();
            }
            wallet.stands(&first, !answered, answered, &when);
            wallet.assert_asked_now(&[], &format!("{when}: over"));
            wallet.saves_headers();
            wallet.start();
            wallet.stands(&first, !answered, answered, &when);
            wallet.assert_asked_now(&[], &format!("{when}: over, after a start"));
        }
    }
}

/// An answer ends before its note, which then is none, or after it: never in between.
#[test]
fn no_answer_ends_while_it_is_noted() {
    use crate::platform::abandoned_payment::Answers;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let (answers, over) = (
        Arc::new(Answers::default()),
        Arc::new(AtomicBool::new(false)),
    );
    let (txid, other) = (
        Txid::from_byte_array([1; 32]),
        Txid::from_byte_array([2; 32]),
    );
    let came = answers.now();
    let ending = answers.unless_ended(txid, came, || {
        let (ends, done) = (Arc::clone(&answers), Arc::clone(&over));
        let ending = std::thread::spawn(move || {
            ends.end([txid].into_iter());
            done.store(true, SeqCst);
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!over.load(SeqCst), "it waits");
        ending
    });
    ending.expect("nothing ended before").join().unwrap();
    assert!(over.load(SeqCst));
    assert!(answers.unless_ended(txid, came, || ()).is_none());
    assert!(
        answers.unless_ended(other, came, || ()).is_some(),
        "only its own"
    );
    assert!(
        answers.unless_ended(txid, answers.now(), || ()).is_some(),
        "since"
    );
}

/// Where it can't be stored that an answer is over, the payment stays in its block until it
/// can.
#[test]
fn a_replaced_block_is_looked_at_again_where_the_end_of_an_answer_is_not_stored() {
    let wallet = Wallet::new();
    let first = wallet.mined_after_a_start(false);
    wallet.saves_headers();
    wallet.start();
    wallet.scan();
    wallet.stands(&first, true, true, "started");
    let session = wallet.session();
    let db = || rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    let refused = "CREATE TRIGGER refused BEFORE INSERT ON settings_kv
         WHEN substr(NEW.key, 1, 9) = 'answered:'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;";
    db().execute_batch(refused).unwrap();
    let chain = [(
        wallet.tip.get(),
        dashcore::BlockHash::from_byte_array([0xff; 32]),
    )];
    super::super::own_spend_disk_tests::header_chain(&session, &chain);
    let settle = || wallet.engine.block_on(session.settle_fork_marks(wallet.id));
    settle();
    wallet.stands(&first, true, true, "not stored");
    db().execute_batch("DROP TRIGGER refused").unwrap();
    settle();
    wallet.stands(&first, false, false, "stored");
    wallet.assert_asked_now(&[&first], "stored");
}

/// The headers show it, and then the sync follows and finds the payment in another block:
/// nothing is asked any more, with no answer and nothing done, also after a start.
#[test]
fn a_payment_found_in_another_block_ends_the_question_by_itself() {
    for change in [true, false] {
        for headers in [true, false] {
            let when = format!("change {change}, the headers first {headers}");
            let wallet = Wallet::new();
            let first = wallet.mined_after_a_start(change);
            if headers {
                wallet.headers_replace_the_last_block();
                wallet.stands(&first, false, false, &when);
                wallet.assert_asked_now(&[&first], &format!("{when}: the headers show it"));
            }
            wallet.replaces_the_last_block();
            wallet.stands(&first, false, false, &when);
            wallet.assert_asked_now(&[&first], &format!("{when}: in no block"));
            wallet.in_the_next_block(&first);
            wallet.scan();
            wallet.stands(&first, true, false, &when);
            wallet.assert_asked_now(&[], &format!("{when}: in another block"));
            wallet.saves_headers();
            wallet.start();
            wallet.stands(&first, true, false, &when);
            wallet.assert_asked_now(&[], &format!("{when}: after a start"));
        }
    }
}

/// A version that knows no note marked the payment as it followed the replaced block: the
/// answer from before doesn't count, and one since names that block and does.
#[test]
fn a_block_that_an_older_version_saw_replaced_ends_the_answer() {
    for change in [true, false] {
        let when = format!("change {change}");
        let wallet = Wallet::new();
        let source = CoinSource::Outpoints(vec![wallet.coins[0]]);
        let amount = if change { COIN / 4 } else { COIN };
        let (_, seen) = wallet.send(source, amount, !change, Handed::Over, None);
        let first = seen[0].0.clone();
        wallet.records(&first);
        wallet.in_the_next_block(&first);
        wallet.scan();
        wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
        wallet.replaces_the_last_block();
        wallet.stands(&first, false, false, &when);
        wallet.assert_asks(1, &[&first], &format!("{when}: replaced"));
        let mark = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, first.txid());
        let block = wallet.setting(&mark).expect("it has a mark");
        let note = answered_key(first.txid());
        wallet.set(note.clone(), Some("1"));
        for started in [false, true] {
            if started {
                wallet.start();
            }
            wallet.stands(&first, false, true, &when);
            wallet.assert_asks(1, &[&first], &format!("{when}: started {started}"));
        }
        wallet.answers(&first);
        eventually("the answer names the block", || {
            wallet.setting(&note) == Some(format!("1:{block}"))
        });
        for started in [false, true] {
            if started {
                wallet.start();
            }
            wallet.stands(&first, false, true, &when);
            wallet.assert_asks(1, &[], &format!("{when}: answered, started {started}"));
        }
    }
}

/// An earlier replaced block that is looked at once more asks at most once more.
#[test]
fn another_look_at_an_earlier_replaced_block_asks_at_most_once_more() {
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    let (earlier, later) = (
        dashcore::BlockHash::from_byte_array([0xa; 32]),
        dashcore::BlockHash::from_byte_array([0xb; 32]),
    );
    let looks_at = |block| {
        let (session, id, txid) = (wallet.session(), wallet.id, first.txid());
        let answers = Arc::clone(&session.hub.answers);
        let over = session.appdb_op(move |db| {
            use crate::platform::abandoned_payment::answers_over;
            answers_over(db, &answers, id, [(txid, block)], false)
        });
        for (key, value) in wallet.engine.block_on(over).unwrap() {
            wallet.set(key, value.as_deref());
        }
    };
    for block in [earlier, later] {
        looks_at(block);
        wallet.assert_asks(1, &[&first], "replaced");
    }
    wallet.answers(&first);
    looks_at(later);
    wallet.assert_asks(1, &[], "answered since");
    looks_at(earlier);
    wallet.assert_asks(1, &[&first], "once more, never none");
    wallet.answers(&first);
    looks_at(earlier);
    wallet.assert_asks(1, &[], "answered again");
}

/// A replaced block with another payment's spend of the same coin ends no answer: only what
/// was in it is named.
#[test]
fn a_replaced_block_ends_only_the_answers_of_what_was_in_it() {
    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    wallet.answers(&first);
    wallet.start();
    let note = || wallet.setting(&answered_key(first.txid()));
    let to = vec![(super::super::elsewhere(), COIN - 1_000)];
    let rival = super::super::spend_of(first.input[0].previous_output, to);
    wallet.in_the_next_block(&rival);
    wallet.scan();
    eventually("its block is stored", || {
        wallet.spenders().contains(&rival.txid())
    });
    assert!(!wallet.spenders().contains(&first.txid()));
    wallet.replaces_the_last_block();
    eventually("the block is gone", || wallet.spenders().is_empty());
    assert!(!note().is_some_and(|kept| kept.starts_with('0')));
}

/// Another payment with the coin of one that the history doesn't have ends the question
/// about it once its block is final: until then that block may be replaced.
#[test]
fn a_coin_spent_elsewhere_ends_the_question_once_that_is_final() {
    for reads in [true, false] {
        let wallet = Wallet::new();
        let first = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        if !reads {
            let copy = format!("{}{}", crate::tx_actions::SENT_TX_PREFIX, first.txid());
            wallet.set(copy, Some("zz"));
        }
        let forget = || {
            let session = wallet.session();
            (session.hub.history).with_wallet(wallet.id, |h| h.txs.remove(&first.txid()));
        };
        let asks = || {
            wallet.session().hub.settle_rereads();
            let asked = wallet.earlier(&new(&[FOREIGN], 1)).into_iter();
            asked.map(|a| a.txid).collect::<Vec<_>>()
        };
        forget();
        let asked = [first.txid().to_string()];
        assert_eq!(asks(), asked, "reads {reads}");
        let coin = first.input[0].previous_output;
        let to = vec![(super::super::elsewhere(), COIN - 1_000)];
        let rival = super::super::spend_of(coin, to);
        wallet.in_the_next_block(&rival);
        wallet.scan();
        forget();
        assert_eq!(asks(), asked, "reads {reads}: not final yet");
        wallet.chain_locked();
        forget();
        assert!(asks().is_empty(), "reads {reads}: final");
    }
}

/// Where the payments that were sent can't be read, Send says so, and asks nothing
/// it does not know.
#[test]
fn a_payment_waits_until_those_sent_can_be_read() {
    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    let path = (wallet.session().data_dir()).join(dw_appdb::APP_DB_FILE);
    for query in ["settings.read_sent:", "settings.read_senttx:"] {
        dw_appdb::fault::arm(&path, query, dw_appdb::fault::Stage::Before);
        let draft = wallet.draft(&new(&[FOREIGN], 1));
        let prepared = wallet.engine.block_on(draft.prepare(wallet.grant()));
        let error = prepared.unwrap_err();
        assert_ne!(error.code(), OPEN, "{query}: {error:?}");
        assert_eq!(wallet.asks(1), [first.txid().to_string()], "{query}: later");
    }
}

/// One of whose coins nothing is known is asked about at its address while the history
/// has it, and else at each.
#[test]
fn a_payment_without_known_coins_is_asked_about() {
    use crate::tx_actions::{SENT_IN_PREFIX, SENT_PREFIX, SENT_TX_PREFIX};
    for copy in [None, Some("zz")] {
        let wallet = Wallet::new();
        let first = wallet.sends(&new(&[FOREIGN], 0));
        for (prefix, value) in [
            (SENT_PREFIX, Some("zz")),
            (SENT_IN_PREFIX, None),
            (SENT_TX_PREFIX, copy),
        ] {
            wallet.set(format!("{prefix}{}", first.txid()), value);
        }
        wallet.assert_asks(1, &[&first], &format!("{copy:?}: the history has it"));
        assert!(wallet.asks_of(&[OTHER], 1).is_empty(), "{copy:?}");
        (wallet.session().hub.history).with_wallet(wallet.id, |h| h.txs.remove(&first.txid()));
        for to in [FOREIGN, OTHER] {
            let asked = wallet.earlier(&new(&[to], 1));
            assert_eq!(asked.len(), 1, "{copy:?}: {to}");
            assert!(asked[0].unsure && asked[0].txid == first.txid().to_string());
        }
    }
}

/// One whose copy doesn't read, and which the history doesn't have, can have been to
/// anybody: each payment asks about it, and can go past it, until a block spends its
/// coins.
#[test]
fn a_payment_that_does_not_read_is_asked_about_at_every_address() {
    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    let copy = format!("{}{}", crate::tx_actions::SENT_TX_PREFIX, first.txid());
    wallet.set(copy, Some("zz"));
    assert!(wallet.asks_of(&[OTHER], 1).is_empty(), "the history has it");
    let forget = || {
        let session = wallet.session();
        (session.hub.history).with_wallet(wallet.id, |h| h.txs.remove(&first.txid()));
    };
    forget();
    for to in [FOREIGN, OTHER] {
        let asked = wallet.earlier(&new(&[to], 1));
        assert_eq!(asked.len(), 1, "{to}");
        assert_eq!(asked[0].txid, first.txid().to_string());
        assert!(asked[0].unsure && asked[0].duffs.is_none() && !asked[0].arrived);
    }
    let draft = wallet.draft(&new(&[OTHER], 1));
    draft
        .set_payee(None, vec![first.txid().to_string()])
        .unwrap();
    let net = wallet.net(Handed::Over);
    *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
    let prepared = wallet
        .engine
        .block_on(draft.prepare(wallet.grant()))
        .unwrap();
    wallet.engine.block_on(draft.broadcast(prepared)).unwrap();
    for to in [OTHER, FOREIGN] {
        let asked = wallet.earlier(&new(&[to], 2));
        assert_eq!(asked.len(), 1, "{to}: past it once only");
        assert_eq!(asked[0].txid, first.txid().to_string());
    }
    let (session, txid) = (wallet.session(), first.txid());
    let stores_the_block = Arc::new((std::sync::Barrier::new(2), std::sync::Barrier::new(2)));
    let comes = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (coin, came) = (first.input[0].previous_output, Arc::clone(&comes));
    let of_the_block = move |changes: &platform_wallet::changeset::PlatformWalletChangeSet| {
        let Some(core) = &changes.core else {
            return false;
        };
        let record =
            (core.records.iter()).any(|r| r.txid == txid && r.context.block_info().is_some());
        let spend = (core.block_spends.iter())
            .any(|spend| (spend.outpoint, spend.spender_txid) == (coin, txid));
        assert_eq!(record, spend, "both in one write");
        came.fetch_or(record, std::sync::atomic::Ordering::SeqCst);
        record
    };
    *session.live().unwrap().store.hold_store.lock().unwrap() =
        Some((Box::new(of_the_block), Arc::clone(&stores_the_block)));
    wallet.in_the_next_block(&first);
    wallet.scan();
    eventually("the write with its block comes", || {
        comes.load(std::sync::atomic::Ordering::SeqCst)
    });
    stores_the_block.0.wait();
    forget();
    let asked = wallet.earlier(&new(&[OTHER], 2));
    assert_eq!(asked.len(), 1, "its block isn't stored");
    assert_eq!(asked[0].txid, txid.to_string());
    stores_the_block.1.wait();
    eventually("its block is stored", || wallet.spenders().contains(&txid));
    forget();
    assert!(wallet.asks_of(&[OTHER], 1).is_empty(), "in a block");
}

/// So it does after any start, at each block that is read, also with a wallet whose
/// blocks are all read anew.
#[test]
fn the_next_payment_asks_after_any_start() {
    for with_phrase in [false, true] {
        let wallet = Wallet::new();
        let first = wallet.sends(&new(&[FOREIGN], 0));
        reads_anew(&wallet, with_phrase);
        wallet.records(&first);
        wallet.start();
        wallet.start();
        for height in FUNDED_AT..=wallet.tip.get() {
            let block = wallet.block(height);
            mined(&wallet.engine, &wallet.session(), wallet.id, height, block);
            wallet.assert_asks(1, &[&first], &format!("phrase {with_phrase}: {height}"));
            wallet.start();
            wallet.assert_asks(
                1,
                &[&first],
                &format!("phrase {with_phrase}: {height}, started"),
            );
        }
    }
}

/// The wallet is there again with no block read.
fn reads_anew(wallet: &Wallet, with_phrase: bool) {
    let (engine, id) = (&wallet.engine, wallet.id);
    if with_phrase {
        let session = wallet.session.take().unwrap();
        let persister = Arc::clone(&session.live().unwrap().persister);
        persister.delete_wallet(id.0).unwrap();
        drop(persister);
        let session = reopen(engine, session);
        let options = crate::ImportOptions {
            birth_height: Some(super::super::BIRTH),
            ..Default::default()
        };
        let phrase = zeroize::Zeroizing::new(super::super::PHRASE.to_vec());
        let imported = session.import_wallet(phrase, Default::default(), options);
        engine.block_on(imported).unwrap();
        *wallet.session.borrow_mut() = Some(session);
        return;
    }
    let file = saves(wallet);
    removes_and_restores(wallet, file);
}

fn saves(wallet: &Wallet) -> std::path::PathBuf {
    let (session, file) = (wallet.session(), wallet._dir.path().join("w.dwbackup"));
    let passphrase = Some(zeroize::Zeroizing::new(b"bk".to_vec()));
    let saved = session.backup_wallet(wallet.id, file.clone(), passphrase);
    wallet.engine.block_on(saved).unwrap();
    file
}

fn removes_and_restores(wallet: &Wallet, file: std::path::PathBuf) {
    let (engine, id, session) = (&wallet.engine, wallet.id, wallet.session());
    // The copy that a removal keeps is named by the second: a second removal finds none.
    let kept = session.data_dir().join("backups/auto");
    if kept.exists() {
        std::fs::remove_dir_all(kept).unwrap();
    }
    let wipe = (session.vault())
        .authorize(GrantPurpose::Wipe, Some(&id.0), Credential::None)
        .unwrap();
    engine.block_on(session.remove_wallet(id, wipe.id)).unwrap();
    let passphrase = Some(zeroize::Zeroizing::new(b"bk".to_vec()));
    let restored = session.restore_backup(file, passphrase);
    engine.block_on(restored).unwrap();
}

impl Wallet {
    /// Scans from the first block to the last. Until that the wallet asks about `first`.
    fn scans_anew(&self, first: &Transaction, when: &str) {
        for height in FUNDED_AT..=self.tip.get() {
            let block = self.block(height);
            mined(&self.engine, &self.session(), self.id, height, block);
            if height < self.tip.get() {
                self.assert_asks(1, &[first], &format!("{when}: scanned to {height}"));
            }
        }
    }
}

/// An answer from a backup is asked about again until the payment is found in a block, and
/// where it is in none, until the network answers or another payment goes past it.
#[test]
fn an_answer_from_a_backup_is_asked_about_until_the_payment_is_found() {
    for (found, goes_past) in [(true, false), (false, false), (false, true)] {
        let when = format!("found {found}, goes past {goes_past}");
        let wallet = Wallet::new();
        let first = wallet.pending(&new(&[FOREIGN], 0));
        wallet.in_the_next_block(&first);
        wallet.scan();
        wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
        wallet.assert_asks(1, &[], &format!("{when}: in a block"));
        let file = saves(&wallet);
        if !found {
            wallet.replaces_the_last_block();
        }
        let asks: &[&Transaction] = if found { &[] } else { &[&first] };
        for time in 1..=2 {
            let when = format!("{when}: time {time}");
            removes_and_restores(&wallet, file.clone());
            wallet.scans_anew(&first, &when);
            wallet.stands(&first, found, false, &when);
            wallet.assert_asks(1, asks, &format!("{when}: scanned"));
            wallet.start();
            wallet.stands(&first, found, false, &when);
            wallet.assert_asks(1, asks, &format!("{when}: after a start"));
        }
        if goes_past {
            wallet.pays_past(wallet.coins[1], &[&first], Handed::Over);
        } else {
            wallet.answers(&first);
        }
        wallet.assert_asks(2, &[], &format!("{when}: over"));
        wallet.start();
        wallet.assert_asks(2, &[], &format!("{when}: over, after a start"));
    }
}

/// One that the network took while Send waited for it is not asked about, however
/// many go to the same address, and neither is one that never left.
#[test]
fn answered_payments_in_a_row_ask_nothing() {
    let wallet = Wallet::new();
    let to = [(); 10].map(|()| fresh_address(&wallet.engine, &wallet.session(), wallet.id));
    let more = funding(9, &to, COIN);
    wallet.in_the_next_block(&more);
    wallet.scan();
    let coins = (0..10).map(|n| OutPoint::new(more.txid(), n));
    for (n, coin) in coins.enumerate() {
        wallet.assert_asks(0, &[], &format!("before payment {n}"));
        wallet.pays_past(coin, &[], Handed::Over);
    }
    wallet.assert_asks(0, &[], "after ten");
    wallet.restart();
    wallet.assert_asks(0, &[], "after a start");
    wallet.pay(&new(&[FOREIGN], 0), Handed::Not);
    wallet.assert_asks(1, &[], "one that never left");
}

/// The user goes past the question about those that were shown. Another one without
/// an answer asks, and one that is abandoned then asks once more.
#[test]
fn a_payment_goes_past_those_that_were_shown() {
    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    wallet.pays_past(wallet.coins[1], &[&first], Handed::Over);
    wallet.assert_asks(2, &[], "gone past");
    wallet.restart();
    wallet.assert_asks(2, &[], "gone past, after a start");

    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    let second = wallet.pays_past(wallet.coins[1], &[&first], Handed::Maybe);
    wallet.assert_asks(2, &[&first, &second], "neither has an answer");
    wallet.answers(&first);
    wallet.assert_asks(2, &[&second], "one has");

    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    wallet.set(answered_key(first.txid()), None);
    wallet.pays_past(wallet.coins[1], &[&first], Handed::Over);
    wallet.assert_asks(2, &[], "gone past");
    wallet.abandon(&first);
    wallet.assert_asks(2, &[&first], "abandoned since");
}

/// With several recipients each address asks, about what went there.
#[test]
fn each_address_of_a_payment_asks_about_its_part() {
    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN, OTHER], 0));
    let part = COIN / 4;
    for to in [FOREIGN, OTHER] {
        let asks = wallet.asks_of(&[to], 1);
        let want = (first.txid().to_string(), Some(part), Some(to.to_owned()));
        assert_eq!(asks, [want], "{to}");
    }
    assert_eq!(wallet.asks_of(&[OTHER, FOREIGN], 1).len(), 2);
}

/// Not about one to the wallet itself, of an order, or a move to Platform. One that
/// a contact waits for is asked about where its address is paid as such.
#[test]
fn only_payments_to_somebody_else_are_asked_about() {
    let wallet = Wallet::new();
    let own = fresh_address(&wallet.engine, &wallet.session(), wallet.id).to_string();
    wallet.sends(&new(&[&own], 0));
    assert!(wallet.asks_of(&[&own], 1).is_empty(), "its own address");

    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    let order = crate::tx_actions::invoice_tx_key(&first.txid().to_string());
    wallet.set(order.clone(), Some(&"07".repeat(32)));
    wallet.assert_asks(1, &[], "an order's");
    wallet.set(order, None);
    wallet.assert_asks(1, &[&first], "no order's");
    wallet.lock_contact(&first);
    wallet.assert_asks(1, &[&first], "a contact waits for it");

    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    wallet.session().hub.history.with_wallet(wallet.id, |h| {
        let tx = &mut h.txs.get_mut(&first.txid()).unwrap().tx;
        tx.special_transaction_payload =
            Some(TransactionPayload::AssetLockPayloadType(AssetLockPayload {
                version: 1,
                credit_outputs: Vec::new(),
            }));
    });
    wallet.assert_asks(1, &[], "a move to Platform");
}

/// Each wallet that sent it notes the answer by itself: where one can't, the others do.
#[test]
fn an_answer_is_noted_for_each_wallet_by_itself() {
    use crate::tx_actions::SENT_PREFIX;
    let wallet = Wallet::new();
    let first = wallet.sends(&new(&[FOREIGN], 0));
    let txid = first.txid();
    let (session, others) = (wallet.session(), [WalletId([1; 32]), WalletId([2; 32])]);
    for other in others {
        let sent = vec![(format!("{SENT_PREFIX}{txid}"), Some(String::new()))];
        let writes = session.write_settings(other, sent);
        wallet.engine.block_on(writes).unwrap();
    }
    let db = || rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    let trigger = format!(
        "CREATE TRIGGER refused BEFORE INSERT ON settings_kv
         WHEN NEW.scope = '{}' AND substr(NEW.key, 1, 9) = 'answered:'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        others[0],
    );
    db().execute_batch(&trigger).unwrap();
    let of = vec![others[0], wallet.id, others[1]];
    let noted = session.note_answered(txid, of, session.hub.answers.now());
    wallet.engine.block_on(noted);
    let noted = |id: WalletId| {
        let live = session.live().unwrap();
        let kept = live.appdb.setting(&id.to_string(), &answered_key(txid));
        kept.unwrap().is_some()
    };
    assert_eq!(
        [others[0], wallet.id, others[1]].map(noted),
        [false, true, true]
    );
    wallet.assert_asks(1, &[], "answered");
}

/// A note that doesn't read says nothing: it is asked about.
#[test]
fn only_a_note_that_reads_is_an_answer() {
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    wallet.assert_asks(1, &[], "answered");
    let (block, short) = (format!("2:{}", "0a".repeat(32)), "1:0a");
    for note in [
        Some("x"),
        Some(""),
        Some(&*block),
        Some(short),
        Some("0"),
        None,
    ] {
        wallet.set(answered_key(first.txid()), note);
        wallet.assert_asks(1, &[&first], &format!("{note:?}"));
    }
    wallet.answers(&first);
    wallet.assert_asks(1, &[], "answered again");
}

/// Out of its block again it is asked about, also one the network took before: that
/// block had replaced the answer. Its notes go once its block is final.
#[test]
fn a_payment_out_of_its_block_is_asked_about() {
    for answered in [false, true] {
        let when = format!("answered {answered}");
        let wallet = Wallet::new();
        let first = wallet.pending(&new(&[FOREIGN], 0));
        let note = answered_key(first.txid());
        if !answered {
            wallet.set(note.clone(), None);
        }
        let asks: &[&Transaction] = if answered { &[] } else { &[&first] };
        wallet.assert_asks(1, asks, &when);
        wallet.in_the_next_block(&first);
        wallet.scan();
        wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
        wallet.assert_asks(1, &[], &format!("{when}: in a block"));
        wallet.replaces_the_last_block();
        eventually("the answer goes with the block", || {
            wallet
                .setting(&note)
                .is_some_and(|kept| kept.starts_with("0:"))
        });
        wallet.stands(&first, false, false, &when);
        wallet.assert_asks(1, &[&first], &format!("{when}: out of it"));
        wallet.start();
        wallet.stands(&first, false, false, &when);
        wallet.assert_asks(1, &[&first], &format!("{when}: out of it, after a start"));
        wallet.answers(&first);
        wallet.assert_asks(1, &[], &format!("{when}: answered again"));
    }
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    let (note, ask) = (
        answered_key(first.txid()),
        crate::platform::abandoned_payment::ask_key(first.txid()),
    );
    wallet.set(ask.clone(), Some("0"));
    assert!(wallet.setting(&note).is_some());
    wallet.in_the_next_block(&first);
    wallet.scan();
    wallet.chain_locked();
    eventually("its notes go", || {
        wallet.setting(&note).is_none() && wallet.setting(&ask).is_none()
    });
}
