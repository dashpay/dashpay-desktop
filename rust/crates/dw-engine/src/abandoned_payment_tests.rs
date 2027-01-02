//! An abandoned payment that can still confirm, before a new one to its
//! recipient (`platform/abandoned_payment.rs`).

use dpp::platform_value::string_encoding::Encoding;
use tokio::sync::Notify;

use super::super::own_spend_disk_tests::{add_contact_account, contact_address};
use super::super::psbt_sent_mark_tests::install_broadcaster;
use super::*;
use crate::platform::abandoned_payment::{
    MARK_FAULT, RECIPIENT_FAULT, TELL, ask_key, keep_recipient, recipient_key,
};
use crate::platform::{AbandonedPayment, KnownPayee, PaidFrom, PaymentArrival};
use crate::send::SendFailure;

const OTHER: &str = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
pub(super) const OPEN: &str = "shielded.earlier_open";
pub(super) const ARRIVED: &str = "shielded.earlier_arrived";
const PART: u64 = COIN / 4;

fn person(n: u8) -> KnownPayee {
    KnownPayee {
        identity: dpp::prelude::Identifier::new([n; 32]).to_string(Encoding::Base58),
        shielded: None,
        dash: None,
    }
}

/// A new payment: whom it pays, from which of the wallet's coins, and what the
/// user was warned of.
#[derive(Clone, Default)]
pub(super) struct New<'a> {
    to: &'a [&'a str],
    coin: usize,
    payee: Option<KnownPayee>,
    accepted: Vec<Txid>,
    message: Option<&'a str>,
}

pub(super) fn new<'a>(to: &'a [&'a str], coin: usize) -> New<'a> {
    New {
        to,
        coin,
        ..New::default()
    }
}

impl New<'_> {
    fn payee(self, payee: KnownPayee) -> Self {
        Self {
            payee: Some(payee),
            ..self
        }
    }

    fn past(self, accepted: &[&Transaction]) -> Self {
        let accepted = accepted.iter().map(|tx| tx.txid()).collect();
        Self { accepted, ..self }
    }
}

/// The code of a refusal, which names `tx`.
fn names<T: std::fmt::Debug>(refused: Result<T, EngineError>, tx: &Transaction) -> &'static str {
    match refused {
        Err(EngineError::Contact(e)) => {
            assert!(format!("{e:?}").contains(&tx.txid().to_string()), "{e:?}");
            e.code()
        }
        other => panic!("not refused for an earlier payment: {other:?}"),
    }
}

impl Wallet {
    pub(super) fn draft(&self, new: &New<'_>) -> Arc<TxDraft> {
        let draft = self.session().new_tx_draft(self.id).unwrap();
        let recipients = (new.to.iter()).map(|address| Recipient {
            address: (*address).into(),
            amount: PART,
            subtract_fee_from_amount: false,
            label: None,
            message: new.message.map(Into::into),
        });
        draft.set_recipients(recipients.collect()).unwrap();
        let coin = self.coins[new.coin];
        draft.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
        let accepted = new.accepted.iter().map(ToString::to_string).collect();
        draft.set_payee(new.payee.clone(), accepted).unwrap();
        draft
    }

    pub(super) fn grant(&self) -> String {
        let purpose = GrantPurpose::Spend { max_duffs: COIN };
        let session = self.session();
        let grant = session
            .vault()
            .authorize(purpose, Some(&self.id.0), Credential::None);
        grant.unwrap().id
    }

    pub(super) fn earlier(&self, new: &New<'_>) -> Vec<AbandonedPayment> {
        let draft = self.draft(new);
        self.engine.block_on(draft.estimate()).unwrap().earlier
    }

    /// What `new` is refused with, before its approval is used.
    pub(super) fn refused(&self, new: &New<'_>, because: &Transaction) -> &'static str {
        let (draft, grant) = (self.draft(new), self.grant());
        let code = names(self.engine.block_on(draft.prepare(grant.clone())), because);
        assert!(self.session().vault().grant_was_asked(&grant).is_ok());
        let unsigned = self.engine.block_on(draft.create_unsigned());
        assert_eq!(names(unsigned, because), code);
        code
    }

    /// `new` is prepared, and then left.
    pub(super) fn goes(&self, new: &New<'_>) {
        let draft = self.draft(new);
        let prepared = self.engine.block_on(draft.prepare(self.grant())).unwrap();
        self.engine.block_on(draft.abandon(prepared)).unwrap();
    }

    pub(super) fn net(&self, ends: Handed) -> Arc<Net> {
        Arc::new(Net {
            ends,
            locks: false,
            unread: false,
            session: Arc::downgrade(&self.session()),
            wallet: self.id,
            seen: Mutex::default(),
        })
    }

    /// Sends `new`; the payment as it was handed over.
    pub(super) fn pay(&self, new: &New<'_>, ends: Handed) -> Transaction {
        let (draft, net) = (self.draft(new), self.net(ends));
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let prepared = self.engine.block_on(draft.prepare(self.grant())).unwrap();
        let sent = self.engine.block_on(draft.broadcast(prepared));
        assert_eq!(sent.is_ok(), ends == Handed::Over, "{sent:?}");
        self.session().hub.settle_rereads();
        let seen = net.seen.lock().unwrap();
        seen[0].0.clone()
    }

    /// Sends `new`, which a peer has, and does not abandon it.
    pub(super) fn pending(&self, new: &New<'_>) -> Transaction {
        let tx = self.pay(new, Handed::Over);
        let session = self.session();
        mempool(&self.engine, &session, self.id, &tx);
        wait_stored(&session, self.id, &[tx.txid()]);
        tx
    }

    /// Sends `new`, which a peer has, and abandons it.
    fn left(&self, new: &New<'_>) -> Transaction {
        let tx = self.pending(new);
        self.abandon(&tx);
        tx
    }

    pub(super) fn abandon(&self, tx: &Transaction) {
        abandon(&self.engine, &self.session(), self.id, tx.txid());
        self.scan();
        assert_eq!(self.row(tx), Some(Abandoned));
    }

    fn check(&self, payee: KnownPayee, accepted: &[&Transaction]) -> Option<&'static str> {
        let accepted = accepted.iter().map(|tx| tx.txid().to_string()).collect();
        let dp = self.session().dashpay(self.id);
        let checked = self.engine.block_on(dp.check_payee(payee, accepted));
        checked.err().map(|e| e.code())
    }

    /// The user saw that `tx` arrived.
    pub(super) fn saw(&self, tx: &Transaction) {
        let dp = self.session().dashpay(self.id);
        let saw = dp.answer_earlier_payment(tx.txid().to_string(), true);
        assert_eq!(self.engine.block_on(saw).unwrap(), PaymentArrival::Shown);
    }

    /// The wallet's settings under `key` read `to` from now on.
    pub(super) fn set(&self, key: String, to: Option<&str>) {
        let session = self.session();
        let set = session.write_settings(self.id, vec![(key, to.map(Into::into))]);
        self.engine.block_on(set).unwrap();
    }
}

fn open(tx: &Transaction, to: Option<&str>) -> AbandonedPayment {
    AbandonedPayment {
        txid: tx.txid().to_string(),
        duffs: Some(PART),
        to: to.map(Into::into),
        arrived: false,
        from: PaidFrom::Dash,
        unsure: false,
        unread: false,
    }
}

/// The same wallet, once as it is and once after a restart.
fn also_restarted(wallet: &Wallet, check: impl Fn(&str)) {
    check("at once");
    wallet.restart();
    check("after a restart");
}

#[test]
fn a_new_payment_to_an_address_asks_unless_it_spends_the_same_coin() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    also_restarted(&wallet, |when| {
        let asks = new(&[FOREIGN], 1);
        assert_eq!(
            wallet.earlier(&asks),
            [open(&first, Some(FOREIGN))],
            "{when}"
        );
        assert_eq!(wallet.refused(&asks, &first), OPEN, "{when}");
        wallet.goes(&asks.clone().past(&[&first]));

        let several = new(&[OTHER, FOREIGN], 1);
        assert_eq!(
            wallet.earlier(&several),
            [open(&first, Some(FOREIGN))],
            "{when}"
        );
        assert_eq!(wallet.refused(&several, &first), OPEN, "{when}");

        for goes in [new(&[FOREIGN], 0), new(&[OTHER], 1)] {
            assert_eq!(wallet.earlier(&goes), [], "{when}");
            wallet.goes(&goes);
        }
        let listed = |to: &str| {
            let dp = wallet.session().dashpay(wallet.id);
            let listed = dp.abandoned_payments(vec![to.into()], None);
            wallet.engine.block_on(listed).unwrap()
        };
        assert_eq!(listed(FOREIGN), [open(&first, Some(FOREIGN))], "{when}");
        assert_eq!(listed(OTHER), [], "{when}");
    });
}

/// So is one whose block the network replaced, and whose note of that does not read.
#[test]
fn one_out_of_its_block_is_asked_about_as_any_other() {
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    wallet.in_the_next_block(&first);
    wallet.scan();
    wallet.replaces_the_last_block();
    let note = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, first.txid());
    wallet.set(note, Some("?"));
    wallet.restart();
    wallet.abandon(&first);
    also_restarted(&wallet, |when| {
        let asks = new(&[FOREIGN], 1);
        assert_eq!(wallet.refused(&asks, &first), OPEN, "{when}");
        wallet.goes(&asks.past(&[&first]));
        wallet.goes(&new(&[FOREIGN], 0));
    });
}

/// An order's own address.
#[test]
fn a_draft_to_an_orders_own_address_goes() {
    let wallet = Wallet::new();
    wallet.left(&new(&[FOREIGN], 0));
    let source = CoinSource::Outpoints(vec![wallet.coins[1]]);
    let net = wallet.net(Handed::Over);
    let (draft, prepared) = wallet.prepared(&net, source, PART, false, None);
    wallet.engine.block_on(draft.broadcast(prepared)).unwrap();
    assert_eq!(net.seen.lock().unwrap().len(), 1);
}

/// An order asks nothing, as it can be paid by one transaction only.
#[test]
fn an_order_takes_no_second_payment_after_an_abandon() {
    let wallet = Wallet::new();
    let order = |coin: usize| {
        let source = CoinSource::Outpoints(vec![wallet.coins[coin]]);
        let net = wallet.net(Handed::Over);
        let (draft, prepared) = wallet.prepared(&net, source, PART, false, None);
        let paid = draft.broadcast_invoice(prepared, [9; 32]);
        let paid = wallet.engine.block_on(paid);
        let seen = net.seen.lock().unwrap().pop();
        (paid, seen.map(|seen| seen.0))
    };
    let (paid, first) = order(0);
    paid.unwrap();
    let first = first.unwrap();
    mempool(&wallet.engine, &wallet.session(), wallet.id, &first);
    wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
    wallet.abandon(&first);
    also_restarted(&wallet, |when| {
        let (paid, sent) = order(1);
        assert!(paid.is_err() && sent.is_none(), "{when}: {paid:?}");
    });
}

#[test]
fn going_past_the_question_is_kept_once_the_new_payment_is_out() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    let asks = new(&[FOREIGN], 1);
    let past = asks.clone().past(&[&first]);
    // The user goes back, it is refused, or nothing says whether it went.
    wallet.goes(&past);
    assert_eq!(wallet.refused(&asks, &first), OPEN, "left");
    wallet.pay(&past, Handed::Not);
    assert_eq!(wallet.refused(&asks, &first), OPEN, "not sent");
    let maybe = Wallet::new();
    let left = maybe.left(&new(&[FOREIGN], 0));
    maybe.pay(&asks.clone().past(&[&left]), Handed::Maybe);
    assert_eq!(maybe.refused(&new(&[FOREIGN], 2), &left), OPEN, "unknown");

    wallet.pay(&past, Handed::Over);
    also_restarted(&wallet, |when| {
        let next = new(&[FOREIGN], 2);
        assert_eq!(wallet.earlier(&next), [], "{when}");
        wallet.goes(&next);
    });
}

#[test]
fn a_choice_that_was_not_kept_asks_again() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    let path = wallet.session().data_dir().join(dw_appdb::APP_DB_FILE);
    dw_appdb::fault::arm(&path, MARK_FAULT, dw_appdb::fault::Stage::Before);
    wallet.pay(&new(&[FOREIGN], 1).past(&[&first]), Handed::Over);
    dw_appdb::fault::disarm(&path);
    wallet.restart();
    assert_eq!(wallet.refused(&new(&[FOREIGN], 2), &first), OPEN);
}

#[test]
fn each_abandoned_payment_is_asked_about() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    let mut second = new(&[FOREIGN, OTHER], 1).past(&[&first]);
    second.message = Some("another");
    let second = wallet.pending(&second);
    // As before that one went past it.
    wallet.set(ask_key(first.txid()), Some(TELL));
    wallet.abandon(&second);
    also_restarted(&wallet, |when| {
        let asks = new(&[FOREIGN], 2);
        let mut listed = wallet.earlier(&asks);
        listed.sort_by_key(|p| p.txid != first.txid().to_string());
        let both = [&first, &second].map(|tx| open(tx, Some(FOREIGN)));
        assert_eq!(listed, both, "{when}");
        for (known, named) in [(&first, &second), (&second, &first)] {
            let past = asks.clone().past(&[known]);
            assert_eq!(wallet.refused(&past, named), OPEN, "{when}");
        }
        wallet.goes(&asks.clone().past(&[&first, &second]));
    });
}

/// The choice counts for the recipient it was made for, not for another one of
/// the same abandoned payment.
#[test]
fn each_recipient_of_an_abandoned_payment_is_asked_about() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN, OTHER], 0));
    wallet.pay(&new(&[FOREIGN], 1).past(&[&first]), Handed::Over);
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.earlier(&new(&[FOREIGN], 2)), [], "{when}");
        let other = new(&[OTHER], 2);
        assert_eq!(
            wallet.earlier(&other),
            [open(&first, Some(OTHER))],
            "{when}"
        );
        assert_eq!(wallet.refused(&other, &first), OPEN, "{when}");
        let both = new(&[FOREIGN, OTHER], 2);
        assert_eq!(wallet.refused(&both, &first), OPEN, "{when}");
    });
    wallet.pay(&new(&[OTHER], 2).past(&[&first]), Handed::Over);
    assert_eq!(wallet.earlier(&new(&[OTHER, FOREIGN], 2)), []);
}

/// Its own unconfirmed coin counts too: one abandoned payment built on another
/// is over with that one, and shares its coin.
#[test]
fn the_coins_of_a_payment_it_builds_on_count() {
    let wallet = Wallet::new();
    let parent = wallet.pending(&new(&[OTHER], 0));
    let own = own_scripts(&wallet.engine, &wallet.session(), wallet.id);
    let change = (parent.output.iter()).position(|o| own.contains(&o.script_pubkey));
    let change = OutPoint::new(parent.txid(), change.unwrap() as u32);
    let net = wallet.net(Handed::Over);
    let source = CoinSource::Outpoints(vec![change]);
    let (draft, prepared) = wallet.prepared(&net, source, PART, false, None);
    wallet.engine.block_on(draft.broadcast(prepared)).unwrap();
    let child = net.seen.lock().unwrap()[0].0.clone();
    let session = wallet.session();
    mempool(&wallet.engine, &session, wallet.id, &child);
    wait_stored(&session, wallet.id, &[child.txid()]);
    drop(session);
    wallet.abandon(&parent);
    assert_eq!(wallet.row(&child), Some(Abandoned));

    let asks = new(&[FOREIGN], 1);
    assert_eq!(wallet.refused(&asks, &child), OPEN);
    wallet.goes(&new(&[FOREIGN], 0));
    let rival = wallet.pending(&new(&[OTHER], 0).past(&[&parent]));
    wallet.in_the_next_block(&rival);
    wallet.scan();
    wallet.chain_locked();
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.earlier(&asks), [], "{when}");
    });
}

/// A payment signed elsewhere is asked about again when it is sent.
#[test]
fn a_payment_signed_elsewhere_is_asked_about_when_it_is_sent() {
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0).payee(person(1)));
    let session = wallet.session();
    let sent = install_broadcaster(&session, wallet.id, Ok(()));
    let sign = |new: &New<'_>| {
        let draft = wallet.draft(new);
        let unsigned = wallet.engine.block_on(draft.create_unsigned()).unwrap();
        let signed = session.sign_psbt(wallet.id, unsigned, wallet.grant());
        (draft, wallet.engine.block_on(signed).unwrap())
    };
    let asks = new(&[OTHER], 1).payee(person(1));
    let (draft, signed) = sign(&asks);
    wallet.abandon(&first);
    let stopped = wallet.engine.block_on(draft.broadcast_psbt(signed));
    assert_eq!(names(stopped, &first), OPEN);
    assert!(!sent.load(std::sync::atomic::Ordering::SeqCst));
    let (draft, signed) = sign(&asks.past(&[&first]));
    let txid = wallet
        .engine
        .block_on(draft.broadcast_psbt(signed))
        .unwrap();
    assert_eq!(wallet.check(person(1), &[]), None, "it went past");

    // Whom that one is to is kept too.
    let scope = wallet.id.to_string();
    let key = format!("paid-to:{txid}");
    let note = session.appdb_op(move |db| db.setting(&scope, &key));
    assert!(wallet.engine.block_on(note).unwrap().is_some());
}

/// A payment signed elsewhere waits, before it is sent, for one from the
/// Shielded balance to the same address that is being sent.
#[test]
fn a_payment_signed_elsewhere_waits_for_one_that_is_being_sent() {
    let wallet = Wallet::new();
    let session = wallet.session();
    let sent = install_broadcaster(&session, wallet.id, Ok(()));
    let draft = wallet.draft(&new(&[OTHER], 1));
    let unsigned = wallet.engine.block_on(draft.create_unsigned()).unwrap();
    let signed = session.sign_psbt(wallet.id, unsigned, wallet.grant());
    let signed = wallet.engine.block_on(signed).unwrap();
    let to = crate::platform::abandoned_payment::To {
        addresses: vec![
            OTHER
                .parse::<dashcore::Address<_>>()
                .unwrap()
                .assume_checked(),
        ],
        ..Default::default()
    };
    let sending = crate::platform::Sends::to(&session, wallet.id, to);
    let new = (session.rt).spawn(async move { draft.broadcast_psbt(signed).await });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!new.is_finished(), "it did not wait");
    assert!(!sent.load(std::sync::atomic::Ordering::SeqCst));
    drop(sending);
    wallet.engine.block_on(new).unwrap().unwrap();
}

/// A payment that starts while the wallet abandons another one waits for that,
/// and is asked about it.
#[test]
fn a_payment_during_an_abandon_waits_for_it() {
    for all in [false, true] {
        let wallet = Wallet::new();
        let first = wallet.pending(&new(&[FOREIGN], 0));
        let session = wallet.session();
        start_offline_spv(&wallet.engine, &session);
        let (draft, net) = (wallet.draft(&new(&[FOREIGN], 1)), wallet.net(Handed::Over));
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let prepared = (wallet.engine)
            .block_on(draft.prepare(wallet.grant()))
            .unwrap();
        let pause = Arc::new(crate::coins::TestPause::default());
        *session.hub.pause_abandon.lock().unwrap() = Some(Arc::clone(&pause));
        let (id, txid) = (wallet.id, first.txid());
        let sent = wallet.engine.block_on(async {
            let other = Arc::clone(&session);
            let abandon = tokio::spawn(async move {
                match all {
                    true => other.drop_unconfirmed(Some(id)).await.map(drop),
                    false => other.abandon_transaction(id, txid).await,
                }
            });
            while !pause.reached.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let send = tokio::spawn(async move { draft.broadcast(prepared).await });
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!send.is_finished(), "it waits");
            pause.release.notify_one();
            abandon.await.unwrap().unwrap();
            send.await.unwrap()
        });
        assert_eq!(names(sent, &first), OPEN);
        assert!(net.seen.lock().unwrap().is_empty());
    }
}

/// While something else holds the wallets' lifecycle, an Abandon that waits
/// for it stops no payment.
#[test]
fn an_abandon_that_waits_stops_no_payment() {
    let wallet = Wallet::new();
    let session = wallet.session();
    let id = wallet.id;
    wallet.engine.block_on(async {
        let lifecycle = session.wallet_lifecycle.hold().await;
        let other = Arc::clone(&session);
        let abandon = tokio::spawn(async move { drop(other.abandoning(vec![id]).await) });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let limit = std::time::Duration::from_secs(5);
        drop(
            tokio::time::timeout(limit, session.paying(id))
                .await
                .unwrap(),
        );
        assert!(!abandon.is_finished());
        drop(lifecycle);
        tokio::time::timeout(limit, abandon).await.unwrap().unwrap();
    });
}

#[test]
fn an_abandon_after_the_question_stops_the_payment_with_it() {
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    let (draft, net) = (wallet.draft(&new(&[FOREIGN], 1)), wallet.net(Handed::Over));
    *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
    let prepared = (wallet.engine)
        .block_on(draft.prepare(wallet.grant()))
        .unwrap();
    wallet.abandon(&first);
    let sent = (wallet.engine).block_on(draft.broadcast(Arc::clone(&prepared)));
    assert_eq!(names(sent, &first), OPEN);
    assert!(net.seen.lock().unwrap().is_empty(), "nothing was sent");
    let again = (wallet.engine).block_on(draft.broadcast(prepared));
    assert!(
        matches!(again, Err(EngineError::Send(SendFailure::PreparedTxSpent))),
        "{again:?}"
    );
    wallet.pay(&new(&[FOREIGN], 1).past(&[&first]), Handed::Over);
}

/// Holds a payment between its last look and its sent mark.
struct Slow {
    net: Arc<Net>,
    reached: Notify,
    goes: Arc<Notify>,
}

impl TestBroadcaster for Slow {
    fn before_entry(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.net.before_entry()
    }

    fn after_record(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.reached.notify_one();
        let goes = Arc::clone(&self.goes);
        Box::pin(async move { goes.notified().await })
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        first: bool,
    ) -> Pin<Box<dyn Future<Output = Result<Txid, PlatformWalletError>> + Send>> {
        self.net.broadcast(tx, first)
    }
}

#[test]
fn an_abandon_during_the_payment_waits_until_it_is_on_record() {
    let wallet = Wallet::new();
    let first = wallet.pending(&new(&[FOREIGN], 0));
    let session = wallet.session();
    start_offline_spv(&wallet.engine, &session);
    let slow = Arc::new(Slow {
        net: wallet.net(Handed::Over),
        reached: Notify::new(),
        goes: Arc::default(),
    });
    let draft = wallet.draft(&new(&[FOREIGN], 1));
    *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&slow) as _);
    let prepared = (wallet.engine)
        .block_on(draft.prepare(wallet.grant()))
        .unwrap();
    let (id, txid) = (wallet.id, first.txid());
    let marked = |session: &NetworkSession| marks(session, id, txid).1;
    let (sent, abandoned) = wallet.engine.block_on(async {
        let abandons = async {
            slow.reached.notified().await;
            let other = Arc::clone(&session);
            let abandon = tokio::spawn(async move { other.abandon_transaction(id, txid).await });
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!abandon.is_finished() && !marked(&session), "it waits");
            slow.goes.notify_one();
            abandon.await.unwrap()
        };
        tokio::join!(draft.broadcast(prepared), abandons)
    });
    sent.unwrap();
    abandoned.unwrap();
    assert!(marked(&session));
    assert_eq!(slow.net.seen.lock().unwrap().len(), 1);
}

/// It is over once a ChainLock covers the block with another payment of its
/// coin, also after a restart.
#[test]
fn one_that_can_no_longer_confirm_asks_nothing() {
    for closed in [false, true] {
        let wallet = Wallet::new();
        let first = wallet.left(&new(&[FOREIGN], 0));
        let asks = new(&[FOREIGN], 1);
        let rival = wallet.pending(&new(&[OTHER], 0));
        assert_eq!(wallet.refused(&asks, &first), OPEN, "pending");
        wallet.in_the_next_block(&rival);
        wallet.scan();
        assert_eq!(wallet.refused(&asks, &first), OPEN, "in a block");
        if closed {
            wallet.restart();
            assert_eq!(wallet.refused(&asks, &first), OPEN, "a start later");
        }
        wallet.chain_locked();
        also_restarted(&wallet, |when| {
            assert_eq!(wallet.earlier(&asks), [], "{when}, closed: {closed}");
            wallet.goes(&asks);
        });
    }
}

#[test]
fn one_that_arrived_is_told_until_it_was_seen() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    let asks = new(&[FOREIGN], 1);
    wallet.in_the_next_block(&first);
    wallet.scan();
    also_restarted(&wallet, |when| {
        let told = AbandonedPayment {
            arrived: true,
            ..open(&first, Some(FOREIGN))
        };
        assert_eq!(wallet.earlier(&asks), [told], "{when}");
        for new in [asks.clone(), asks.clone().past(&[&first])] {
            assert_eq!(wallet.refused(&new, &first), ARRIVED, "{when}");
        }
    });
    wallet.saw(&first);
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.earlier(&asks), [], "{when}");
        wallet.goes(&asks.clone().past(&[&first]));
    });
}

/// Until the abandoned payments are read, a new payment is refused, whoever it is
/// to, and the next one reads them again.
#[test]
fn a_payment_waits_until_the_abandoned_ones_are_read() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0).payee(person(1)));
    let session = wallet.session();
    let fails = &session.hub.fail_abandoned_read;
    fails.store(true, std::sync::atomic::Ordering::SeqCst);
    let (loads, id) = (Arc::clone(&session), wallet.id);
    let loaded = session.on_runtime(async move { loads.load_history_for(vec![id]).await });
    wallet.engine.block_on(loaded).unwrap();
    // The load itself read it once.
    fails.store(true, std::sync::atomic::Ordering::SeqCst);
    let dp = session.dashpay(wallet.id);
    for (to, who) in [(FOREIGN, None), (OTHER, Some(person(1))), (OTHER, None)] {
        let mut asks = new(std::slice::from_ref(&to), 1);
        asks.payee = who.clone();
        let draft = wallet.draft(&asks);
        let refused = wallet.engine.block_on(draft.prepare(wallet.grant()));
        assert!(refused.is_err(), "{to} {who:?}");
        assert!(wallet.engine.block_on(draft.estimate()).is_err());
        let listed = dp.abandoned_payments(vec![to.into()], who);
        assert!(wallet.engine.block_on(listed).is_err());
    }
    assert!(wallet.check(person(1), &[]).is_some());
    fails.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(wallet.refused(&new(&[FOREIGN], 1), &first), OPEN);
}

/// The wallet knows an abandoned payment by its own record of it, and else by the
/// note of whom it was to.
#[test]
fn one_is_known_by_its_record_or_its_note() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0).payee(person(1)));
    wallet.set(format!("abandoned:{}", first.txid()), Some("{"));
    let loads = |recorded: bool| {
        (wallet.session().hub.history).with_wallet(wallet.id, |h| {
            let entry = h.txs.remove(&first.txid());
            h.abandoned_uncopied.insert(first.txid());
            if let Some(entry) = entry.filter(|_| recorded) {
                let abandoned = false;
                h.txs
                    .insert(first.txid(), crate::history::TxEntry { abandoned, ..entry });
            }
        });
    };
    loads(true);
    assert_eq!(wallet.refused(&new(&[FOREIGN], 1), &first), OPEN);
    wallet.goes(&new(&[OTHER], 1));
    let entry = (wallet.session().hub.history)
        .read_wallet(&wallet.id, |h| h.txs.get(&first.txid()).cloned())
        .unwrap();
    let locks = |on: bool| {
        (wallet.session().hub.history).with_wallet(wallet.id, |h| {
            let instant_locked = on;
            let entry = crate::history::TxEntry {
                instant_locked,
                ..entry.clone()
            };
            h.txs.insert(first.txid(), entry);
        });
    };
    locks(true);
    let asks = new(&[FOREIGN], 1);
    assert_eq!(wallet.refused(&asks, &first), ARRIVED);
    wallet.saw(&first);
    wallet.goes(&asks);
    locks(false);
    loads(false);
    let to = |n| new(&[OTHER], 1).payee(person(n));
    assert_eq!(wallet.refused(&to(1), &first), OPEN);
    let theirs = AbandonedPayment {
        duffs: None,
        ..open(&first, None)
    };
    assert_eq!(wallet.earlier(&to(1)), [theirs]);
    wallet.goes(&to(1).past(&[&first]));
    wallet.goes(&to(2));
    wallet.goes(&new(&[OTHER], 1));
    let address = new(&[FOREIGN], 1);
    let asks = AbandonedPayment {
        duffs: None,
        ..open(&first, Some(FOREIGN))
    };
    assert_eq!(wallet.earlier(&address), [asks]);
    for asks in [address.clone(), address.payee(person(2))] {
        assert_eq!(wallet.refused(&asks, &first), OPEN);
        wallet.goes(&asks.past(&[&first]));
    }
}

/// A payment to a contact or username is sent only with what it says of whom it
/// is to: them, or at least that it is to one of those.
#[test]
fn a_payment_goes_out_with_whom_it_is_to() {
    let wallet = Wallet::new();
    let path = wallet.session().data_dir().join(dw_appdb::APP_DB_FILE);
    let fails = |times: usize| {
        for _ in 0..times {
            dw_appdb::fault::arm(&path, RECIPIENT_FAULT, dw_appdb::fault::Stage::Before);
        }
    };
    let to = |coin| new(&[FOREIGN], coin).payee(person(1));
    fails(1);
    let first = wallet.left(&to(0));
    also_restarted(&wallet, |when| {
        for n in [1, 2] {
            let moved = new(&[OTHER], 1).payee(person(n));
            assert_eq!(wallet.refused(&moved, &first), OPEN, "{when}: {n}");
        }
        wallet.goes(&new(&[OTHER], 1));
    });

    // Its note stays where it can't be written once more.
    let second = wallet.left(&to(2).past(&[&first]));
    fails(1);
    let session = wallet.session();
    let (id, txid) = (wallet.id, second.txid());
    let them = person(1).identity;
    let again = keep_recipient(&session, id, txid, &them, FOREIGN);
    wallet.engine.block_on(again).unwrap();
    let theirs = |n| wallet.earlier(&new(&[OTHER], 1).payee(person(n)));
    let txid = txid.to_string();
    assert!(theirs(1).iter().any(|p| p.txid == txid && !p.unsure));
    assert!(theirs(2).iter().all(|p| p.txid != txid));

    fails(2);
    let (draft, net) = (
        wallet.draft(&to(1).past(&[&first, &second])),
        wallet.net(Handed::Over),
    );
    *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
    let prepared = wallet
        .engine
        .block_on(draft.prepare(wallet.grant()))
        .unwrap();
    let refused = wallet
        .engine
        .block_on(draft.broadcast(Arc::clone(&prepared)));
    assert!(
        matches!(refused, Err(EngineError::Storage(_))),
        "{refused:?}"
    );
    assert!(net.seen.lock().unwrap().is_empty());
    wallet.engine.block_on(draft.broadcast(prepared)).unwrap();
    assert_eq!(net.seen.lock().unwrap().len(), 1);
}

/// "Send anyway" to somebody else ends no question for whom it was to.
#[test]
fn going_past_one_that_may_be_theirs_ends_nothing() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0).payee(person(1)));
    wallet.set(recipient_key(&first.txid().to_string()), Some("v1:{}"));
    let bob = new(&[OTHER], 1).payee(person(2));
    assert_eq!(wallet.refused(&bob, &first), OPEN);
    wallet.pay(&bob.past(&[&first]), Handed::Over);
    assert_eq!(wallet.refused(&new(&[FOREIGN], 2), &first), OPEN);
}

/// One whose note names them, but no address that reads, is theirs. "Send anyway"
/// says nothing then of whom else it paid.
#[test]
fn one_that_names_them_without_an_address_is_theirs() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN, OTHER], 0).payee(person(1)));
    let session = wallet.session();
    let (id, txid, them) = (wallet.id, first.txid(), person(1).identity);
    let kept = keep_recipient(&session, id, txid, &them, "?");
    wallet.engine.block_on(kept).unwrap();
    let third = contact_address(9).to_string();
    let third = [third.as_str()];
    let moved = new(&third, 1).payee(person(1));
    let theirs = AbandonedPayment {
        duffs: None,
        ..open(&first, None)
    };
    assert_eq!(wallet.earlier(&moved), [theirs]);
    wallet.pay(&moved.past(&[&first]), Handed::Over);
    for to in [FOREIGN, OTHER] {
        assert_eq!(wallet.refused(&new(&[to], 2), &first), OPEN, "{to}");
    }
}

/// "Send anyway" counts once the payment is out, also where the first try had no
/// answer.
#[test]
fn a_payment_sent_at_the_second_try_went_past_the_question() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN, OTHER], 0));
    let draft = wallet.draft(&new(&[FOREIGN], 1).past(&[&first]));
    let prepared = wallet
        .engine
        .block_on(draft.prepare(wallet.grant()))
        .unwrap();
    for ends in [Handed::Maybe, Handed::Over] {
        *draft.broadcaster.lock().unwrap() = Some(wallet.net(ends) as _);
        let sent = draft.broadcast(Arc::clone(&prepared));
        assert_eq!(wallet.engine.block_on(sent).is_ok(), ends == Handed::Over);
    }
    assert_eq!(wallet.earlier(&new(&[FOREIGN], 2)), []);
    let other = wallet.earlier(&new(&[OTHER], 2));
    assert_eq!(other, [open(&first, Some(OTHER))]);
}

/// A payment that the wallet received and the user abandoned was none of
/// theirs to whom else it pays.
#[test]
fn a_received_payment_asks_nothing_of_whom_else_it_pays() {
    let wallet = Wallet::new();
    let session = wallet.session();
    let mine = fresh_address(&wallet.engine, &session, wallet.id);
    let other: dashcore::Address<_> = OTHER.parse().unwrap();
    let received = funding(9, &[mine, other.assume_checked()], PART);
    mempool(&wallet.engine, &session, wallet.id, &received);
    wait_stored(&session, wallet.id, &[received.txid()]);
    wallet.abandon(&received);
    let sent = wallet.left(&new(&[FOREIGN], 0));
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.earlier(&new(&[OTHER], 1)), [], "{when}");
        wallet.goes(&new(&[OTHER], 1));
        assert_eq!(wallet.refused(&new(&[FOREIGN], 1), &sent), OPEN, "{when}");
    });
}

/// A payment of this wallet made on another device, seen by its change before
/// the wallet knows the coins it spent, is asked about as its own are.
#[test]
fn a_payment_from_another_device_is_asked_about() {
    let wallet = Wallet::new();
    let session = wallet.session();
    let change = wallet.engine.block_on(async {
        let of = session.wallet(&wallet.id).await.unwrap();
        of.core().next_change_address_for_account(0).await.unwrap()
    });
    let other: dashcore::Address<_> = OTHER.parse().unwrap();
    let sent = funding(9, &[other.assume_checked(), change], PART);
    mempool(&wallet.engine, &session, wallet.id, &sent);
    wait_stored(&session, wallet.id, &[sent.txid()]);
    let extras = session.tx_detail_extras(wallet.id, sent.txid());
    let extras = wallet.engine.block_on(extras).unwrap();
    assert_eq!((extras.total_debit, extras.can_abandon), (None, true));
    wallet.abandon(&sent);
    drop(session);
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.refused(&new(&[OTHER], 1), &sent), OPEN, "{when}");
        wallet.goes(&new(&[FOREIGN], 1));
        wallet.goes(&new(&[OTHER], 1).past(&[&sent]));
    });
}

/// An arrival is told whatever was noted of it.
#[test]
fn an_arrival_is_told_whatever_was_noted() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    wallet.set(ask_key(first.txid()), Some("{"));
    wallet.in_the_next_block(&first);
    wallet.scan();
    let asks = new(&[FOREIGN], 1);
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.refused(&asks, &first), ARRIVED, "{when}");
    });
    wallet.saw(&first);
    wallet.goes(&asks);
}

/// Where the new payment took the same coin nothing was asked, so an arrival
/// is still told.
#[test]
fn one_that_wins_over_the_payment_with_its_coin_is_told() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    let again = wallet.pay(&new(&[OTHER, FOREIGN], 0), Handed::Over);
    assert_ne!(again.txid(), first.txid());
    wallet.in_the_next_block(&first);
    wallet.scan();
    also_restarted(&wallet, |when| {
        let refused = wallet.refused(&new(&[FOREIGN], 1), &first);
        assert_eq!(refused, ARRIVED, "{when}");
    });
}

#[test]
fn what_is_said_of_an_arrival_follows_what_was_kept() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    wallet.pay(&new(&[FOREIGN], 1).past(&[&first]), Handed::Over);
    let older = Wallet::new();
    let left = older.left(&new(&[FOREIGN], 0));
    older.set(ask_key(left.txid()), None);
    also_restarted(&older, |when| {
        assert_eq!(older.refused(&new(&[FOREIGN], 2), &left), OPEN, "{when}");
    });
    for (wallet, first) in [(&wallet, &first), (&older, &left)] {
        wallet.in_the_next_block(first);
        wallet.scan();
        also_restarted(wallet, |_| wallet.goes(&new(&[FOREIGN], 2)));
    }
    // It arrived while the question was open.
    let past = new(&[FOREIGN], 2).past(&[&left]);
    assert_eq!(older.refused(&past, &left), ARRIVED);
    older.saw(&left);
    older.goes(&past);
}

#[test]
fn one_sent_again_asks_nothing_until_it_is_abandoned_once_more() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let asks = new(&[FOREIGN], 2);
    // Another payment went past the question before.
    wallet.set(ask_key(first.txid()), Some("tell 0"));
    wallet.goes(&asks);
    let (sent, _) = wallet.send(source, amount, whole, Handed::Over, None);
    assert_eq!(sent.unwrap(), first.txid().to_string());
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.earlier(&asks), [], "{when}");
        wallet.goes(&asks);
    });
    wallet.abandon(&first);
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.refused(&asks, &first), OPEN, "{when}");
    });
}

/// A username at the Dash address they publish, then at any other of theirs.
#[test]
fn a_username_is_known_whichever_address_is_paid() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0).payee(person(1)));
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.check(person(1), &[]), Some(OPEN), "{when}");
        assert_eq!(wallet.check(person(1), &[&first]), None, "{when}");
        assert_eq!(wallet.check(person(2), &[]), None, "{when}");
        let moved = new(&[OTHER], 1).payee(person(1));
        assert_eq!(wallet.earlier(&moved), [open(&first, None)], "{when}");
        assert_eq!(wallet.refused(&moved, &first), OPEN, "{when}");
        wallet.goes(&new(&[OTHER], 1).payee(person(2)));
        wallet.goes(&new(&[OTHER], 0).payee(person(1)));
    });
}

/// Known by the address they publish.
#[test]
fn a_username_is_known_by_the_address_they_publish() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    also_restarted(&wallet, |when| {
        assert_eq!(wallet.check(person(1), &[]), None, "{when}");
        let published = KnownPayee {
            dash: Some(FOREIGN.into()),
            ..person(1)
        };
        assert_eq!(wallet.check(published.clone(), &[]), Some(OPEN), "{when}");
        let again = new(&[FOREIGN], 1).payee(published.clone());
        assert_eq!(wallet.earlier(&again), [open(&first, Some(FOREIGN))]);
        assert_eq!(wallet.check(published, &[&first]), None, "{when}");
    });
}

/// A contact is known by the addresses they gave the wallet, with any app.
#[test]
fn a_contact_paid_with_an_older_app_is_known_by_their_address() {
    let wallet = Wallet::new();
    add_contact_account(&wallet.engine, &wallet.session(), wallet.id);
    let (first, next) = (
        contact_address(0).to_string(),
        contact_address(1).to_string(),
    );
    let left = wallet.left(&new(&[&first], 0));
    assert_eq!(wallet.check(person(2), &[]), Some(OPEN));
    assert_eq!(wallet.check(person(2), &[&left]), None);
    assert_eq!(wallet.check(person(3), &[]), None);
    let to = [&*next];
    let again = new(&to, 1).payee(person(2));
    assert_eq!(wallet.earlier(&again), [open(&left, None)]);
}

/// A lock is an arrival as well, and the wallet's own address asks nothing.
#[test]
fn a_locked_one_arrived_and_the_wallets_own_address_asks_nothing() {
    let wallet = Wallet::new();
    let own = fresh_address(&wallet.engine, &wallet.session(), wallet.id).to_string();
    let first = wallet.left(&new(&[FOREIGN, &own], 0));
    assert_eq!(wallet.earlier(&new(&[&own], 1)), []);
    wallet.hear_a_lock(&first);
    assert_eq!(wallet.refused(&new(&[FOREIGN], 1), &first), ARRIVED);
    wallet.goes(&new(&[&own], 1));
}

/// The store can know the block of an abandoned payment before the history
/// does: that is no other payment of its coin.
#[test]
fn its_own_block_does_not_end_the_question() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0));
    wallet.in_the_next_block(&first);
    wallet.scan();
    wallet.chain_locked();
    wallet.session().hub.history.with_wallet(wallet.id, |h| {
        let entry = h.txs.get_mut(&first.txid()).unwrap();
        entry.context = key_wallet::transaction_checking::TransactionContext::Mempool;
    });
    assert_eq!(wallet.refused(&new(&[FOREIGN], 1), &first), OPEN);
}

/// Of several recipients the username is the first.
#[test]
fn a_username_paid_with_others_is_known_too() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN, OTHER], 0).payee(person(1)));
    assert_eq!(wallet.check(person(1), &[]), Some(OPEN));
    let published = KnownPayee {
        dash: Some(FOREIGN.into()),
        ..person(1)
    };
    let again = new(&[FOREIGN], 1).payee(published);
    assert_eq!(wallet.earlier(&again), [open(&first, Some(FOREIGN))]);
}

/// Whom a payment is to is private: sealed, and gone with the wallet.
#[test]
fn whom_a_payment_is_to_is_sealed_and_goes_with_the_wallet() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0).payee(person(1)));
    let session = wallet.session();
    let kept = || {
        let scope = wallet.id.to_string();
        let rows = session.appdb_op(move |db| {
            let mut rows = db.settings_with_prefix(&scope, "paid-to:")?;
            rows.extend(db.settings_with_prefix(&scope, "abandoned-ask:")?);
            Ok(rows)
        });
        wallet.engine.block_on(rows).unwrap()
    };
    let rows = kept();
    let keys: Vec<_> = rows.iter().map(|(key, _)| key.clone()).collect();
    let note = format!("paid-to:{}", first.txid());
    assert_eq!(keys, [note.clone(), ask_key(first.txid())]);
    let sealed = &rows[0].1;
    assert!(sealed.starts_with("v1:"));
    assert!(!sealed.contains(&person(1).identity) && !sealed.contains(FOREIGN));
    // One that never opens again may have been to them.
    wallet.set(note, Some("v1:{}"));
    let asks = AbandonedPayment {
        duffs: None,
        unsure: true,
        ..open(&first, None)
    };
    let moved = new(&[OTHER], 1).payee(person(1));
    assert_eq!(wallet.earlier(&moved), [asks]);

    let wipe = (session.vault())
        .authorize(GrantPurpose::Wipe, Some(&wallet.id.0), Credential::None)
        .unwrap();
    let removed = session.remove_wallet(wallet.id, wipe.id);
    wallet.engine.block_on(removed).unwrap();
    assert_eq!(kept(), []);
}

/// The keys and beginnings of keys that version 1.0.2 (9110b065d4) reads of a
/// wallet's settings: a fixed copy.
const READ_BY_1_0_2: [&str; 58] = [
    "abandon_defeat:",
    "abandon_defeat_swept:",
    "abandon_release:",
    "abandoned:",
    "activity:",
    "beaten_lock:",
    "claim_swept:",
    "coinjoin.send.",
    "coinjoin.sweep_beaten.",
    "coinjoin.sweep_out.",
    "compat.export_staging.",
    "dex.",
    "dp_contact_name/",
    "dp_contact_names/",
    "dp_registration_elsewhere_missing/",
    "dp_registration_fallback/",
    "dp_registration_published/",
    "drop_holds:",
    "drop_locked:",
    "drop_seen:",
    "drop_spent:",
    "drop_winner:",
    "dropped:",
    "fork_replaced:",
    "giftcards.",
    "governance.vote.",
    "invoice-tx:",
    "masternodes.",
    "masternodes.collateral_released:",
    "own:",
    "payee:",
    "pendinglock:",
    "platform_address/move/",
    "recovery.identity.used.",
    "remainder:",
    "rescan_hold:",
    "restore_hold:",
    "send-route:",
    "sent:",
    "sentin:",
    "senttx:",
    "shielded-move-forged:",
    "shielded-move-left:",
    "shielded-move-purchase:",
    "shielded-move:",
    "shielded-purchase:",
    "shielded.history_row.",
    "shielded.rest.",
    "shielded.shield_unknown.",
    "shielded_dispatch_activity/",
    "shielded_dispatch_started/",
    "shielded_payee/",
    "store_dropped:",
    "store_restored:",
    "swept_by:",
    "tip.core/",
    "tip.platform/",
    "tokens.added.",
];

/// An older version isn't disturbed by the new rows.
#[test]
fn version_1_0_2_reads_none_of_the_new_rows() {
    let wallet = Wallet::new();
    let first = wallet.left(&new(&[FOREIGN], 0).payee(person(1)));
    wallet.pay(&new(&[FOREIGN], 1).past(&[&first]), Handed::Over);
    let session = wallet.session();
    let scope = wallet.id.to_string();
    let rows = session.appdb_op(move |db| db.settings_with_prefix(&scope, ""));
    let rows = wallet.engine.block_on(rows).unwrap();
    let ours = |key: &str| key.starts_with("abandoned-ask:") || key.starts_with("paid-to:");
    let (new, old): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(key, _)| ours(key));
    assert_eq!(new.len(), 2, "{new:?}");
    for (key, _) in &new {
        let read = READ_BY_1_0_2
            .iter()
            .find(|begins| key.starts_with(**begins));
        assert_eq!(read, None, "1.0.2 would read {key}");
        // Its whole keys hold no transaction.
        assert!(key.ends_with(&first.txid().to_string()));
    }
    let kept = old
        .iter()
        .find(|(key, _)| *key == format!("abandoned:{}", first.txid()));
    let copy = dashcore::consensus::encode::serialize_hex(&first);
    assert_eq!(kept.map(|(_, copy)| copy), Some(&copy));
}
