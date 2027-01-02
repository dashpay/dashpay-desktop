//! Two-step payments (`send::route`): every crash point between and inside
//! the steps resumes to a state that pays the recipient at most once, never
//! before step 1's funds are spendable, and never after a refusal or a
//! cancel. A crash is a dropped step-1 guard and a reopened session.

use std::collections::HashMap;
use std::time::Instant;

use super::*;
use crate::platform::{MovePurpose, PaymentSync, PlatformError, Waiting};
use crate::send::route::{
    RouteAuto, RoutePlan, RouteRecord, RouteSource, RouteState, RouteStep1, RouteView,
    Step1Evidence, Step1Running, route_finish_cap, route_key,
};

const AMOUNT: u64 = 20_000_000;
const EXPECTED: u64 = AMOUNT + 40_000;

struct AcceptBroadcast;

impl crate::send::TestBroadcaster for AcceptBroadcast {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        _first: bool,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                > + Send,
        >,
    > {
        let txid = tx.txid();
        Box::pin(async move { Ok(txid) })
    }
}

/// A hand-off the library refuses with its reason.
struct Refuse(&'static str);

impl crate::send::TestBroadcaster for Refuse {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        _tx: &Transaction,
        _first: bool,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                > + Send,
        >,
    > {
        let reason = self.0.to_owned();
        Box::pin(async move {
            Err(platform_wallet::PlatformWalletError::TransactionBroadcast(
                reason,
            ))
        })
    }
}

fn plan(own: &str) -> RoutePlan {
    RoutePlan {
        spend_grant: None,
        source: RouteSource::Platform,
        recipient: FOREIGN.into(),
        amount_duffs: AMOUNT,
        own_address: own.into(),
        step1_credits: ((EXPECTED + 50_000) * 1000).to_string(),
        step1_fee_credits: "1000000".into(),
        step1_expected_duffs: EXPECTED,
        auto: true,
        accept_earlier: Vec::new(),
    }
}

fn refusal<T: std::fmt::Debug>(r: Result<T, EngineError>) -> String {
    match send_failure(r) {
        SendFailure::RouteRefused { reason } => reason,
        other => panic!("expected a route refusal, got {other:?}"),
    }
}

impl Fixture {
    /// Credits a coin of `value` at `address`, confirmed or not.
    fn credit_at(&self, address: &str, seed: u8, value: u64, confirmed: bool) -> OutPoint {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        let address: dashcore::Address = (address.parse::<dashcore::Address<_>>().unwrap())
            .require_network(dashcore::Network::Regtest)
            .unwrap();
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    let outpoint = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
                    let mut utxo = Utxo::new(
                        outpoint,
                        TxOut {
                            value,
                            script_pubkey: address.script_pubkey(),
                        },
                        address,
                        if confirmed { 1 } else { 0 },
                        false,
                    );
                    utxo.is_confirmed = confirmed;
                    let mut state = wallet.state_mut().await;
                    (state.core_wallet.accounts.standard_bip44_accounts)
                        .get_mut(&key_wallet::ChildIndex::ZERO)
                        .expect("BIP44 account 0")
                        .utxos
                        .insert(outpoint, utxo);
                    Ok(outpoint)
                })
                .await
                .unwrap()
        })
    }

    /// Takes the coin at `outpoint` out of the wallet, as a spend would.
    fn spend(&self, outpoint: OutPoint) {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    let mut state = wallet.state_mut().await;
                    (state.core_wallet.accounts.standard_bip44_accounts)
                        .get_mut(&key_wallet::ChildIndex::ZERO)
                        .expect("BIP44 account 0")
                        .utxos
                        .remove(&outpoint);
                    Ok::<_, EngineError>(())
                })
                .await
                .unwrap()
        })
    }

    fn begin(&self, own: &str) -> Result<(RouteRecord, Step1Running), EngineError> {
        self.begin_shown(own, true)
    }

    /// Start under a confirm note that said step 2 runs on its own
    /// (`auto`), or that Finish sends it.
    fn begin_shown(
        &self,
        own: &str,
        auto: bool,
    ) -> Result<(RouteRecord, Step1Running), EngineError> {
        let plan = RoutePlan { auto, ..plan(own) };
        self.engine
            .block_on(self.session.route_begin(self.wallet, plan, &HashMap::new()))
    }

    /// Start once the user was warned of the earlier payments `warned`.
    fn begin_past(&self, own: &str, warned: &[Txid]) -> (RouteRecord, Step1Running) {
        let plan = RoutePlan {
            accept_earlier: warned.iter().map(ToString::to_string).collect(),
            ..plan(own)
        };
        let none = HashMap::new();
        let begun = (self.session).route_begin(self.wallet, plan, &none);
        self.engine.block_on(begun).unwrap()
    }

    fn view(&self, id: &str, evidence: Step1Evidence) -> RouteView {
        let evidence = HashMap::from([(id.to_owned(), evidence)]);
        let views = self
            .engine
            .block_on(self.session.route_views(self.wallet, &evidence))
            .unwrap();
        views.into_iter().find(|v| v.record.id == id).unwrap()
    }

    fn state(&self, id: &str, evidence: Step1Evidence) -> RouteState {
        self.view(id, evidence).state
    }

    fn note(&self, id: &str, step1: RouteStep1) {
        self.engine
            .block_on(self.session.route_note_step1(self.wallet, id, step1))
            .unwrap();
    }

    /// An approval of the step 2 every route here has.
    fn step2_grant(&self) -> String {
        self.payment_grant(FOREIGN, AMOUNT, AMOUNT + FEE_ROOM)
    }

    /// Step 2 with a network that accepts it: the transaction sent.
    fn finish(&self, id: &str) -> Result<Transaction, EngineError> {
        let draft = self
            .engine
            .block_on(self.session.route_draft(self.wallet, id))?;
        *draft.broadcaster.lock().unwrap() = Some(Arc::new(AcceptBroadcast));
        // As Finish asks for it.
        let views = (self.engine)
            .block_on(self.session.route_views(self.wallet, &HashMap::new()))
            .unwrap();
        let record = &views.iter().find(|v| v.record.id == id).unwrap().record;
        let grant = self.payment_grant(FOREIGN, AMOUNT, route_finish_cap(record));
        self.engine.block_on(self.session.route_send(
            self.wallet,
            id,
            Arc::clone(&draft),
            grant,
        ))?;
        Ok(self.sent_tx(id))
    }

    /// The transaction step 2 was marked sent with.
    fn sent_tx(&self, id: &str) -> Transaction {
        let txid = self
            .engine
            .block_on(self.session.invoice_payment(route_key(self.wallet, id)))
            .unwrap()
            .expect("step 2 is bound to the route");
        let db = self.session.live().unwrap().appdb;
        let raw = db
            .setting(
                &self.wallet.to_string(),
                &format!("{}{txid}", crate::tx_actions::SENT_TX_PREFIX),
            )
            .unwrap()
            .expect("step 2's sent mark holds its transaction");
        dashcore::consensus::deserialize(&hex::decode(raw).unwrap()).unwrap()
    }
}

/// What `tx` pays to `address`.
fn paid_to(tx: &Transaction, address: &str) -> u64 {
    let script = (address.parse::<dashcore::Address<_>>().unwrap())
        .require_network(dashcore::Network::Regtest)
        .unwrap()
        .script_pubkey();
    (tx.output.iter())
        .filter(|o| o.script_pubkey == script)
        .map(|o| o.value)
        .sum()
}

#[test]
fn a_crash_before_step1_hand_off_moved_nothing_and_never_pays() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    drop(running);
    let f = f.reopen();
    // The source holds no record of a move to the route's address: it was
    // never signed.
    assert_eq!(
        f.state(&record.id, Step1Evidence::NotSeen),
        RouteState::NotMoved
    );
    // Step 2 reads no source: a route not proven to have moved nothing is
    // refused as still moving, never paid.
    assert_eq!(
        refusal(
            f.engine
                .block_on(f.session.route_draft(f.wallet, &record.id))
        ),
        "moving"
    );
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    // A route that moved nothing does not block a new one.
    let evidence = HashMap::from([(record.id.clone(), Step1Evidence::NotSeen)]);
    let (next, _) = f
        .engine
        .block_on(
            f.session
                .route_begin(f.wallet, plan(&f.own_address()), &evidence),
        )
        .unwrap();
    assert_ne!(next.id, record.id);
    // Starting the new route noted the old one for good: funds that reach
    // its address later (the source's record was missed) never ready it, so
    // only the new route can pay the recipient. That it moved nothing rests
    // on a missing record, which a read can miss: not known.
    let old = f.view(&record.id, Step1Evidence::Seen);
    assert_eq!(old.state, RouteState::NotMoved);
    assert!(!old.step1_known);
    f.credit_at(&own, 16, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Seen),
        RouteState::NotMoved
    );
    assert_eq!(refusal(f.finish(&record.id)), "notMoved");
}

#[test]
fn step1_running_with_no_record_at_the_source_yet_is_moving() {
    let f = fixture(false);
    let (record, running) = f.begin(&f.own_address()).unwrap();
    assert_eq!(
        f.state(&record.id, Step1Evidence::NotSeen),
        RouteState::Moving
    );
    // While it runs the route is open: no second route.
    assert_eq!(refusal(f.begin(&f.own_address())), "open");
    drop(running);
    assert_eq!(
        f.state(&record.id, Step1Evidence::NotSeen),
        RouteState::NotMoved
    );
    // A missing record at the source is not noted: a later read that finds
    // it (a read that missed it) moves the route on.
    assert_eq!(f.state(&record.id, Step1Evidence::Seen), RouteState::Moving);
}

#[test]
fn a_crash_after_step1_hand_off_resumes_once_the_funds_arrive() {
    // Restart, then the event: the app stopped after step 1 went out but
    // before its outcome was noted; the funds arrive after the restart.
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    drop(running);
    let f = f.reopen();
    assert_eq!(f.state(&record.id, Step1Evidence::Seen), RouteState::Moving);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Moving
    );
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    // Not spendable yet: still moving, step 2 waits.
    f.credit_at(&own, 7, EXPECTED, false);
    assert_eq!(f.state(&record.id, Step1Evidence::Seen), RouteState::Moving);
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    f.credit_at(&own, 8, EXPECTED, true);
    assert_eq!(f.state(&record.id, Step1Evidence::Seen), RouteState::Ready);
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Seen),
        RouteState::Sent {
            txid: tx.txid().to_string()
        }
    );
}

#[test]
fn funds_that_arrived_before_a_restart_are_ready_after_it() {
    // The event, then the restart: step 1 was noted, its funds arrived, and
    // the app stopped before step 2.
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(
        &record.id,
        RouteStep1::Sent {
            reference: Some("m".into()),
        },
    );
    drop(running);
    f.credit_at(&own, 9, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    let f = f.reopen();
    // The record survives the restart, ready as noted; the wallet loads its
    // coins again (the fixture's are injected, so again by hand).
    f.credit_at(&own, 9, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
}

#[test]
fn a_refused_step1_never_readies_even_when_coins_reach_its_address() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(
        &record.id,
        RouteStep1::Refused {
            code: "platform.feature_off".into(),
        },
    );
    drop(running);
    f.credit_at(&own, 10, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Seen),
        RouteState::NotMoved
    );
    assert_eq!(refusal(f.finish(&record.id)), "notMoved");
    assert_eq!(
        f.engine
            .block_on(f.session.invoice_payment(route_key(f.wallet, &record.id)))
            .unwrap(),
        None
    );
}

#[test]
fn a_crash_during_step2_prepare_leaves_it_ready_and_pays_once() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    f.credit_at(&own, 11, EXPECTED, true);
    // Prepared and signed, never marked or handed off: the app stops.
    let draft = f
        .engine
        .block_on(f.session.route_draft(f.wallet, &record.id))
        .unwrap();
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(AMOUNT + FEE_ROOM)))
        .unwrap();
    drop(prepared);
    drop(draft);
    let f = f.reopen();
    f.credit_at(&own, 11, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn a_crash_after_step2_is_marked_never_pays_twice() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    f.credit_at(&own, 12, EXPECTED, true);
    // The durable mark and the route's binding are written; the app stops
    // before the network hand-off.
    let draft = f
        .engine
        .block_on(f.session.route_draft(f.wallet, &record.id))
        .unwrap();
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(AMOUNT + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    f.engine
        .block_on(draft.mark_sent(&prepared, true, Some(route_key(f.wallet, &record.id))))
        .unwrap();
    drop(prepared);
    drop(draft);
    let f = f.reopen();
    f.credit_at(&own, 13, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Unknown {
            txid: txid.clone(),
            held: true
        }
    );
    assert_eq!(refusal(f.finish(&record.id)), "unsure");
    assert_eq!(
        refusal(f.engine.block_on(f.session.route_cancel(
            f.wallet,
            &record.id,
            Step1Evidence::Unknown,
            None
        ))),
        "unsure"
    );
    // Even a draft built before the restart cannot bind a second payment.
    let other = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let candidate = f
        .engine
        .block_on(other.prepare(f.spend_grant(AMOUNT + FEE_ROOM)))
        .unwrap();
    assert!(
        f.engine
            .block_on(other.mark_sent(&candidate, true, Some(route_key(f.wallet, &record.id))))
            .is_err()
    );
}

#[test]
fn a_cancel_after_step1_keeps_the_funds_in_the_dash_wallet() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    let coin = f.credit_at(&own, 14, EXPECTED, true);
    let view = f
        .engine
        .block_on(
            f.session
                .route_cancel(f.wallet, &record.id, Step1Evidence::Unknown, None),
        )
        .unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert_eq!(refusal(f.finish(&record.id)), "cancelled");
    let f = f.reopen();
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Cancelled { moved: true }
    );
    f.credit_at(&own, 14, EXPECTED, true);
    let coins = f
        .engine
        .block_on(f.session.utxos(f.wallet, CoinFilter::default()))
        .unwrap();
    assert!(coins.iter().any(|c| c.outpoint == coin && !c.reserved));
    // An ended route can be dismissed; an open one cannot.
    f.engine
        .block_on(
            f.session
                .route_dismiss(f.wallet, &record.id, Step1Evidence::Unknown),
        )
        .unwrap();
    assert!(
        f.engine
            .block_on(f.session.route_records(f.wallet))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_route_pays_only_its_own_fresh_address_and_a_valid_recipient() {
    let f = fixture(false);
    assert_eq!(refusal(f.begin(&other_foreign())), "notOwn");
    let mut bad = plan(&f.own_address());
    bad.recipient = "not an address".into();
    assert!(matches!(
        send_failure(
            f.engine
                .block_on(f.session.route_begin(f.wallet, bad, &HashMap::new()))
        ),
        SendFailure::InvalidAddress { .. }
    ));
    assert!(
        f.engine
            .block_on(f.session.route_records(f.wallet))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_open_route_survives_a_restart_and_holds_a_second_one() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    let f = f.reopen();
    let records = f
        .engine
        .block_on(f.session.route_records(f.wallet))
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].recipient, FOREIGN);
    assert_eq!(records[0].amount_duffs, AMOUNT);
    assert_eq!(records[0].own_address, own);
    assert_eq!(refusal(f.begin(&f.own_address())), "open");
    assert_eq!(
        refusal(
            f.engine.block_on(f.session.route_dismiss(
                f.wallet,
                &record.id,
                Step1Evidence::Unknown
            ))
        ),
        "moving"
    );
}

#[test]
fn funds_once_ready_stay_ready_when_spent_from_the_dash_wallet() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    let coin = f.credit_at(&own, 13, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    // The coin leaves the address (a send from the Dash wallet, or mixing):
    // the route stays ready, across a restart too, and stays the open one.
    f.spend(coin);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    let f = f.reopen();
    assert_eq!(
        f.state(&record.id, Step1Evidence::Failed),
        RouteState::Ready
    );
    assert_eq!(refusal(f.begin(&f.own_address())), "open");
}

#[test]
fn a_noted_step1_that_failed_at_its_source_moved_nothing_for_good() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(
        &record.id,
        RouteStep1::Sent {
            reference: Some("m".into()),
        },
    );
    drop(running);
    assert_eq!(f.state(&record.id, Step1Evidence::Seen), RouteState::Moving);
    // The pending move failed and can no longer land: known from the source.
    let failed = f.view(&record.id, Step1Evidence::Failed);
    assert_eq!(failed.state, RouteState::NotMoved);
    assert!(failed.step1_known);
    let f = f.reopen();
    // Noted for good: coins that reach the address later never ready it,
    // whatever the source says, so a new route for the same payment is the
    // only one that can pay.
    f.credit_at(&own, 14, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Seen),
        RouteState::NotMoved
    );
    assert_eq!(refusal(f.finish(&record.id)), "notMoved");
    f.begin(&f.own_address()).unwrap();
}

#[test]
fn unconfirmed_funds_without_an_instantsend_lock_are_not_ready() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    f.credit_at(&own, 15, EXPECTED, false);
    let views = f
        .engine
        .block_on(f.session.route_views(f.wallet, &HashMap::new()))
        .unwrap();
    let view = views
        .into_iter()
        .find(|v| v.record.id == record.id)
        .unwrap();
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.arrived_duffs, 0);
    assert!(!view.record.arrived);
    assert_eq!(refusal(f.finish(&record.id)), "moving");
}

#[test]
fn an_unconfirmed_coin_at_the_address_proves_step1_went_out() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    drop(running);
    f.credit_at(&own, 17, EXPECTED, false);
    // The source's record was missed, but the coin says step 1 went out: the
    // route is moving, not ready, and it still holds a second route.
    assert_eq!(
        f.state(&record.id, Step1Evidence::NotSeen),
        RouteState::Moving
    );
    let evidence = HashMap::from([(record.id.clone(), Step1Evidence::NotSeen)]);
    let again = f.engine.block_on(f.session.route_begin(
        f.wallet,
        plan(&f.own_address()),
        &evidence,
    ));
    assert_eq!(refusal(again), "open");
}

#[test]
fn a_cancel_while_the_source_cannot_be_read_does_not_claim_funds_moved() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    drop(running);
    let view = f
        .engine
        .block_on(
            f.session
                .route_cancel(f.wallet, &record.id, Step1Evidence::Unknown, None),
        )
        .unwrap();
    // Step 1 may have gone out, so the cancel keeps what it moved in the
    // Dash wallet; but whether it moved anything is not known yet.
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert!(!view.step1_known);
    // A read that reaches the source settles it.
    let seen = f.view(&record.id, Step1Evidence::Seen);
    assert_eq!(seen.state, RouteState::Cancelled { moved: true });
    assert!(seen.step1_known);
    let none = f.view(&record.id, Step1Evidence::Failed);
    assert_eq!(none.state, RouteState::Cancelled { moved: false });
    assert!(none.step1_known);
    // Funds at the address are known to have moved.
    f.credit_at(&own, 18, EXPECTED, true);
    let arrived = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(arrived.state, RouteState::Cancelled { moved: true });
    assert!(arrived.step1_known);
}

/// A network hand-off that stops where the app would crash: after step 2 is
/// signed and before its sent mark (`after_record`), or after the mark and
/// before the network (`before_entry`). It says when it got there.
struct Crash {
    after_record: bool,
    reached: std::sync::mpsc::Sender<()>,
    /// Dropped by [`Fixture::crash`]: the held hand-off task dies there.
    kill: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl Crash {
    /// Holds the task at the crash point until the test crashes it: the
    /// task then unwinds, so nothing after this point runs.
    fn stop_here(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        let kill = self.kill.lock().unwrap().take();
        let _ = self.reached.send(());
        Box::pin(async move {
            if let Some(kill) = kill {
                let _ = kill.await;
            }
            panic!("the app stopped here");
        })
    }
}

impl crate::send::TestBroadcaster for Crash {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        if self.after_record {
            return Box::pin(async {});
        }
        self.stop_here()
    }

    fn after_record(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        if !self.after_record {
            return Box::pin(async {});
        }
        self.stop_here()
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        _first: bool,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                > + Send,
        >,
    > {
        let txid = tx.txid();
        Box::pin(async move { Ok(txid) })
    }
}

type AutoOutcome = Vec<(WalletId, String, Result<RouteView, EngineError>)>;

impl Fixture {
    /// The automatic step 2 hands off to a network that accepts it.
    fn accept_auto(&self) {
        *self.session.route_auto.broadcaster.lock().unwrap() = Some(Arc::new(AcceptBroadcast));
    }

    /// "Ask for my passphrase for every payment", set with the passphrase.
    fn asks_every_payment(&self, on: bool) {
        let grant = self.engine.block_on(self.session.vault_op(|v| {
            v.authorize(
                GrantPurpose::ChangeCredential,
                None,
                Credential::Passphrase(b"pass phrase"),
            )
        }));
        self.engine
            .block_on(
                self.session
                    .set_payment_authentication(on, grant.unwrap().id),
            )
            .unwrap();
    }

    /// The automatic step 2's hand-off fails with `reason`.
    fn broadcast_refusing(&self, reason: &'static str) {
        *self.session.route_auto.broadcaster.lock().unwrap() = Some(Arc::new(Refuse(reason)));
    }

    /// One automatic pass.
    fn auto(&self) -> AutoOutcome {
        self.engine.block_on(self.session.route_auto_finish())
    }

    /// A route whose step 1 went out and whose funds are spendable at its
    /// address: ready.
    fn ready_route(&self) -> (RouteRecord, OutPoint) {
        let own = self.own_address();
        let (record, running) = self.begin(&own).unwrap();
        self.note(&record.id, RouteStep1::Sent { reference: None });
        drop(running);
        let coin = self.credit_at(&own, 40, EXPECTED, true);
        (record, coin)
    }

    fn bound(&self, id: &str) -> Option<String> {
        self.engine
            .block_on(self.session.invoice_payment(route_key(self.wallet, id)))
            .unwrap()
    }

    fn unlock(&self, scope: dw_vault::UnlockScope) {
        self.engine
            .block_on(
                self.session
                    .vault_op(move |v| v.unlock(b"pass phrase", scope).map(|_| ())),
            )
            .unwrap();
    }

    fn peers(&self, addresses: &[&str]) {
        let event = dash_spv::network::NetworkEvent::PeersUpdated {
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
            best_height: 10,
        };
        dash_spv::EventHandler::on_network_event(&*self.session.hub, &event);
    }

    /// Also the one that was there, gone and back before anyone looked.
    fn a_peer_comes(&self) {
        self.peers(&[]);
        self.peers(&["127.0.0.1:19899"]);
    }

    /// The vault locked, then fully unlocked (the signing window opens).
    fn relock_and_unlock(&self) {
        self.session.lock_vault_sync().unwrap();
        self.unlock(dw_vault::UnlockScope::Full);
    }

    /// An automatic pass on the engine's runtime that stops at `crash`'s
    /// point; returns once it got there, the task still held there.
    fn auto_until_crash(&self, after_record: bool) -> Crashing {
        let (reached, at) = std::sync::mpsc::channel();
        let (kill, killed) = tokio::sync::oneshot::channel();
        *self.session.route_auto.broadcaster.lock().unwrap() = Some(Arc::new(Crash {
            after_record,
            reached,
            kill: std::sync::Mutex::new(Some(killed)),
        }));
        let session = Arc::clone(&self.session);
        let task = self
            .session
            .rt
            .spawn(async move { session.route_auto_finish().await });
        at.recv_timeout(Duration::from_secs(60))
            .expect("the automatic step 2 reached the crash point");
        Crashing { pass: task, kill }
    }

    /// The app stops at the crash point: the pass, and the hand-off task it
    /// holds on the session's runtime, end there without running further
    /// (a reopen then waits for that task to let go of the session).
    fn crash(&self, crashing: Crashing) {
        crashing.pass.abort();
        let _ = self.engine.block_on(crashing.pass);
        drop(crashing.kill);
    }
}

/// An automatic pass held at a crash point.
struct Crashing {
    pass: tokio::task::JoinHandle<AutoOutcome>,
    kill: tokio::sync::oneshot::Sender<()>,
}

fn sent(outcome: &AutoOutcome, id: &str) -> bool {
    outcome.iter().any(|(_, i, r)| {
        i == id && matches!(r, Ok(v) if matches!(v.state, RouteState::Sent { .. }))
    })
}

fn authorized_route(fixture: &Fixture, every_payment: bool) -> RouteRecord {
    authorized_route_past(fixture, every_payment, &[])
}

fn authorized_route_past(fixture: &Fixture, every_payment: bool, warned: &[Txid]) -> RouteRecord {
    fixture.relock_and_unlock();
    fixture.accept_auto();
    fixture.asks_every_payment(every_payment);
    route_past(fixture, Credential::Passphrase(b"pass phrase"), warned)
}

fn route_with_approval(fixture: &Fixture, credential: Credential<'_>) -> RouteRecord {
    route_past(fixture, credential, &[])
}

/// The user was warned of the earlier payments `warned`.
fn route_past(fixture: &Fixture, credential: Credential<'_>, warned: &[Txid]) -> RouteRecord {
    let own = fixture.own_address();
    let terms = (fixture.session)
        .route_terms(fixture.wallet, FOREIGN, AMOUNT)
        .unwrap();
    let grant = fixture
        .session
        .vault()
        .authorize(
            GrantPurpose::Payment {
                max_duffs: EXPECTED,
                payment: terms.id,
            },
            Some(&fixture.wallet.0),
            credential,
        )
        .unwrap();
    let plan = RoutePlan {
        spend_grant: Some(grant.id),
        accept_earlier: warned.iter().map(ToString::to_string).collect(),
        ..plan(&own)
    };
    let (record, running) = fixture
        .engine
        .block_on(
            fixture
                .session
                .route_begin(fixture.wallet, plan, &HashMap::new()),
        )
        .unwrap();
    fixture.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    assert!(!record.auto);
    assert_eq!(
        fixture.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Armed
    );
    assert!(fixture.auto().is_empty());
    record
}

/// A route to somebody else, or for another amount, than its approval names
/// is refused and leaves the approval unused: the approved one starts with it.
#[test]
fn a_route_its_approval_does_not_name_leaves_the_approval_unused() {
    let fixture = fixture(true);
    fixture.relock_and_unlock();
    let own = fixture.own_address();
    let terms = (fixture.session)
        .route_terms(fixture.wallet, FOREIGN, AMOUNT)
        .unwrap();
    let grant = (fixture.session.vault())
        .authorize(
            GrantPurpose::Payment {
                max_duffs: EXPECTED,
                payment: terms.id,
            },
            Some(&fixture.wallet.0),
            Credential::Passphrase(b"pass phrase"),
        )
        .unwrap();
    let approved = || RoutePlan {
        spend_grant: Some(grant.id.clone()),
        ..plan(&own)
    };
    let begin = |plan| {
        (fixture.engine).block_on((fixture.session).route_begin(
            fixture.wallet,
            plan,
            &HashMap::new(),
        ))
    };
    let elsewhere = RoutePlan {
        recipient: own.clone(),
        ..approved()
    };
    let more = RoutePlan {
        amount_duffs: AMOUNT + 1,
        ..approved()
    };
    for other in [elsewhere, more] {
        assert!(matches!(
            send_failure(begin(other)),
            SendFailure::GrantInvalid
        ));
    }
    begin(approved()).unwrap();
}

/// A refused first step ends the route's payment too: its approval, and what
/// that was charged to the signing window, once. A step 1 that went out keeps both.
#[test]
fn a_refused_first_step_gives_the_payments_charge_back() {
    let fixture = fixture(true);
    fixture.relock_and_unlock();
    fixture.asks_every_payment(false);
    let vault = fixture.session.vault();
    let full = vault.signing_window_remaining().unwrap();
    let left = || vault.signing_window_remaining().unwrap();
    let begin = || {
        let own = fixture.own_address();
        let terms = (fixture.session)
            .route_terms(fixture.wallet, FOREIGN, AMOUNT)
            .unwrap();
        let purpose = GrantPurpose::Payment {
            max_duffs: EXPECTED,
            payment: terms.id,
        };
        let grant = vault.authorize(purpose, Some(&fixture.wallet.0), Credential::None);
        let plan = RoutePlan {
            spend_grant: Some(grant.unwrap().id),
            ..plan(&own)
        };
        let none = HashMap::new();
        let begun = (fixture.session).route_begin(fixture.wallet, plan, &none);
        fixture.engine.block_on(begun).unwrap()
    };
    let (record, running) = begin();
    assert!(left() < full, "charged");
    let code = "platform.sync_not_ready".to_owned();
    fixture.note(&record.id, RouteStep1::Refused { code: code.clone() });
    drop(running);
    assert_eq!(left(), full);
    fixture.note(&record.id, RouteStep1::Refused { code });
    assert_eq!(left(), full);
    assert!(fixture.auto().is_empty());

    let (record, running) = begin();
    let charged = left();
    fixture.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    assert_eq!(left(), charged);
    let view = fixture.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.auto, RouteAuto::Armed);
}

#[test]
fn locking_revokes_the_approval_for_a_pending_payment() {
    let fixture = fixture(true);
    let record = authorized_route(&fixture, false);
    fixture.relock_and_unlock();
    fixture.asks_every_payment(false);
    fixture.credit_at(&record.own_address, 42, EXPECTED, true);
    assert!(fixture.auto().is_empty());
    assert_eq!(
        fixture.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    assert!(fixture.bound(&record.id).is_none());
}

#[test]
fn one_authorization_pays_the_confirmed_route_with_every_payment_authentication() {
    let fixture = fixture(true);
    let record = authorized_route(&fixture, true);
    fixture.credit_at(&record.own_address, 42, EXPECTED, true);
    let outcome = fixture.auto();
    assert!(sent(&outcome, &record.id), "{outcome:?}");
    assert!(fixture.auto().is_empty());
}

#[test]
fn step2_runs_on_its_own_once_the_funds_are_ready() {
    let f = fixture(false);
    f.accept_auto();
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    // Start armed it; the funds are not there yet: nothing runs, it stays armed.
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.auto, RouteAuto::Armed);
    assert!(f.auto().is_empty());
    // Not trusted yet: still waiting.
    f.credit_at(&own, 41, EXPECTED, false);
    assert!(f.auto().is_empty());
    f.credit_at(&own, 42, EXPECTED, true);
    let outcome = f.auto();
    assert!(sent(&outcome, &record.id), "{outcome:?}");
    let txid = f.bound(&record.id).expect("step 2 is bound to the route");
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Sent { txid });
    assert_eq!(view.auto, RouteAuto::Off);
    // Once: no second pass, no Finish, pays again.
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn device_approval_pays_only_the_confirmed_route_without_opening_a_window() {
    let fixture = fixture(true);
    fixture.relock_and_unlock();
    fixture.accept_auto();
    fixture.asks_every_payment(true);
    let vault = fixture.session.vault();
    device_auth::enroll(vault, b"pass phrase").unwrap();
    fixture.session.lock_vault_sync().unwrap();
    fixture
        .engine
        .block_on(fixture.session.vault_op(dw_vault::Vault::unlock_device))
        .unwrap();
    let record = route_with_approval(&fixture, Credential::Device);
    fixture.credit_at(&record.own_address, 42, EXPECTED, true);
    assert!(sent(&fixture.auto(), &record.id));
    assert!(fixture.auto().is_empty());
    assert!(!vault.signing_window_open());
}

#[test]
fn device_unlock_leaves_step_two_for_resume_or_a_passphrase_unlock() {
    let fixture = fixture(true);
    fixture.relock_and_unlock();
    fixture.accept_auto();
    fixture
        .engine
        .block_on(
            fixture
                .session
                .vault_op(|vault| device_auth::enroll(vault, b"pass phrase")),
        )
        .unwrap();
    let (record, _) = fixture.ready_route();
    fixture.session.lock_vault_sync().unwrap();
    fixture
        .engine
        .block_on(fixture.session.vault_op(dw_vault::Vault::unlock_device))
        .unwrap();
    assert!(fixture.auto().is_empty());
    assert_eq!(fixture.bound(&record.id), None);
    assert_eq!(
        fixture.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::AwaitingPassphrase
    );
    fixture.unlock(dw_vault::UnlockScope::Full);
    assert!(sent(&fixture.auto(), &record.id));
    assert!(fixture.auto().is_empty());
}

#[test]
fn device_unlock_after_restart_shows_consent_without_arming_a_payment() {
    let fixture = fixture(true);
    fixture.relock_and_unlock();
    fixture
        .engine
        .block_on(
            fixture
                .session
                .vault_op(|vault| device_auth::enroll(vault, b"pass phrase")),
        )
        .unwrap();
    let (record, _) = fixture.ready_route();
    let fixture = fixture.reopen();
    fixture.accept_auto();
    fixture.credit_at(&record.own_address, 40, EXPECTED, true);
    fixture
        .engine
        .block_on(fixture.session.vault_op(dw_vault::Vault::unlock_device))
        .unwrap();
    assert_eq!(
        fixture.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::AwaitingPassphrase
    );
    assert!(fixture.auto().is_empty());
    assert_eq!(fixture.bound(&record.id), None);
    fixture.unlock(dw_vault::UnlockScope::Full);
    assert!(sent(&fixture.auto(), &record.id));
    assert!(fixture.auto().is_empty());
}

#[test]
fn no_automatic_step2_while_locked_or_unlocked_for_mixing_only() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let (record, _) = f.ready_route();
    f.session.lock_vault_sync().unwrap();
    // Locked: nothing is signed, nothing is tried, the route stays ready and armed.
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    assert_eq!(view.auto, RouteAuto::Armed);
    // Unlocked for mixing only: still nothing.
    f.unlock(dw_vault::UnlockScope::MixingOnly);
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Armed
    );
    // Fully unlocked: it pays, once.
    f.unlock(dw_vault::UnlockScope::Full);
    assert!(sent(&f.auto(), &record.id));
    assert!(f.bound(&record.id).is_some());
}

#[test]
fn step2_waits_for_the_next_unlock_once_the_signing_window_closed() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let (record, _) = f.ready_route();
    // The funds arrive after the window after the unlock ended (time, sleep):
    // nothing is asked of the vault, the route stays armed.
    f.session.vault().end_signing_window();
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Armed
    );
    // The next full unlock opens a fresh window: it pays, once.
    f.relock_and_unlock();
    assert!(sent(&f.auto(), &record.id));
    assert!(f.auto().is_empty());
}

#[test]
fn no_automatic_step2_while_the_wallet_asks_for_the_passphrase_every_payment() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let (record, _) = f.ready_route();
    let grant = f.engine.block_on(f.session.vault_op(|v| {
        v.authorize(
            GrantPurpose::ChangeCredential,
            None,
            Credential::Passphrase(b"pass phrase"),
        )
    }));
    f.engine
        .block_on(
            f.session
                .set_payment_authentication(true, grant.unwrap().id),
        )
        .unwrap();
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    // The card offers Finish: step 2 does not run on its own.
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
}

#[test]
fn a_route_started_while_every_payment_asked_waits_for_finish_after_the_setting_changes() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    f.asks_every_payment(true);
    // Its confirm note said Finish sends step 2: Start records no consent.
    let (record, _) = f.ready_route();
    f.asks_every_payment(false);
    f.relock_and_unlock();
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
}

#[test]
fn a_restart_sends_nothing_before_the_user_unlocks() {
    // Restart, then the event: step 1 went out, the app stopped, and the
    // funds arrive after the restart.
    let f = fixture(true);
    f.relock_and_unlock();
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    let f = f.reopen();
    f.accept_auto();
    f.credit_at(&own, 43, EXPECTED, true);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    assert!(f.auto().is_empty());
    // The vault opens unlocked for the test's own reads? Either way, nothing
    // is armed until the user unlocks.
    if f.session.vault().status().state == dw_vault::LockState::Unlocked {
        assert!(f.auto().is_empty());
        assert_eq!(f.bound(&record.id), None);
        f.session.lock_vault_sync().unwrap();
    }
    assert_eq!(f.bound(&record.id), None);
    // The user unlocks: the open route is armed again (the card reads so
    // before the pass runs) and pays, once.
    f.unlock(dw_vault::UnlockScope::Full);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Armed
    );
    assert!(sent(&f.auto(), &record.id));
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn funds_that_arrived_before_a_restart_wait_for_the_unlock() {
    // The event, then the restart: the funds arrived while the vault was
    // locked, and the app stopped before anything ran.
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let (record, _) = f.ready_route();
    f.session.lock_vault_sync().unwrap();
    assert!(f.auto().is_empty());
    let f = f.reopen();
    f.accept_auto();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    f.unlock(dw_vault::UnlockScope::Full);
    assert!(sent(&f.auto(), &record.id));
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn an_unencrypted_wallet_after_a_restart_waits_for_finish() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    let f = f.reopen();
    f.accept_auto();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    // No unlock ever comes: Finish sends it.
    assert!(f.auto().is_empty());
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
}

#[test]
fn a_cancel_before_step2_starts_wins_over_the_automatic_step2() {
    let f = fixture(false);
    f.accept_auto();
    let (record, _) = f.ready_route();
    // The pass read the route ready and holds its grant; the user cancels
    // before Finish's call runs.
    let (reached, at) = std::sync::mpsc::channel();
    let (release, hold) = tokio::sync::oneshot::channel();
    *f.session.route_auto.before_finish.lock().unwrap() = Some((reached, hold));
    let session = Arc::clone(&f.session);
    let pass = f
        .session
        .rt
        .spawn(async move { session.route_auto_finish().await });
    at.recv_timeout(Duration::from_secs(60)).unwrap();
    let cancelled = f
        .engine
        .block_on(
            f.session
                .route_cancel(f.wallet, &record.id, Step1Evidence::Unknown, None),
        )
        .unwrap();
    assert_eq!(cancelled.state, RouteState::Cancelled { moved: true });
    release.send(()).unwrap();
    let outcome = f.engine.block_on(pass).unwrap();
    // Exactly one outcome: cancelled, never paid.
    assert_eq!(outcome.len(), 1);
    assert_eq!(refusal(outcome.into_iter().next().unwrap().2), "cancelled");
    assert_eq!(f.bound(&record.id), None);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert_eq!(view.auto, RouteAuto::Off);
}

#[test]
fn a_cancel_between_step2s_draft_and_its_send_wins_over_the_automatic_step2() {
    let f = fixture(false);
    f.accept_auto();
    let (record, _) = f.ready_route();
    // Step 2's draft read the route ready; the user cancels before its send
    // takes the route lock. The send's own read under the lock refuses it.
    let (reached, at) = std::sync::mpsc::channel();
    let (release, hold) = tokio::sync::oneshot::channel();
    *f.session.route_auto.before_send.lock().unwrap() = Some((reached, hold));
    let session = Arc::clone(&f.session);
    let pass = f
        .session
        .rt
        .spawn(async move { session.route_auto_finish().await });
    at.recv_timeout(Duration::from_secs(60)).unwrap();
    let cancelled = f
        .engine
        .block_on(
            f.session
                .route_cancel(f.wallet, &record.id, Step1Evidence::Unknown, None),
        )
        .unwrap();
    assert_eq!(cancelled.state, RouteState::Cancelled { moved: true });
    release.send(()).unwrap();
    let outcome = f.engine.block_on(pass).unwrap();
    assert_eq!(outcome.len(), 1);
    assert_eq!(refusal(outcome.into_iter().next().unwrap().2), "cancelled");
    assert_eq!(f.bound(&record.id), None);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).state,
        RouteState::Cancelled { moved: true }
    );
}

#[test]
fn a_start_under_the_finish_note_is_never_armed() {
    // The wallet's settings allow step 2 on its own, but the confirm note
    // the user started from said Finish sends it (still loading, a failed
    // read): that answer stands.
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let own = f.own_address();
    let (record, running) = f.begin_shown(&own, false).unwrap();
    assert!(!record.auto);
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    f.credit_at(&own, 44, EXPECTED, true);
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    // A later full unlock arms only routes whose Start consented.
    f.relock_and_unlock();
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
}

#[test]
fn a_cancel_racing_a_running_step2_is_refused_once_it_was_marked() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    // Step 2 is marked and bound, its hand-off still running: a cancel
    // waits for it and is refused, so the payment is the one outcome.
    let pass = f.auto_until_crash(false);
    let session = Arc::clone(&f.session);
    let id = record.id.clone();
    let wallet = f.wallet;
    let (waits, waiting) = std::sync::mpsc::channel();
    *f.session.route_auto.cancel_waits.lock().unwrap() = Some(waits);
    let cancel = f.session.rt.spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, None)
            .await
    });
    waiting
        .recv_timeout(Duration::from_secs(60))
        .expect("the cancel waits for step 2's route lock");
    assert!(!cancel.is_finished(), "the cancel waits for step 2");
    f.crash(pass);
    assert_eq!(refusal(f.engine.block_on(cancel).unwrap()), "unsure");
    assert!(matches!(
        f.view(&record.id, Step1Evidence::Unknown).state,
        RouteState::Unknown { .. }
    ));
}

#[test]
fn a_crash_after_the_automatic_step2_signed_before_its_mark_pays_once() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    let pass = f.auto_until_crash(true);
    f.crash(pass);
    assert_eq!(f.bound(&record.id), None);
    let f = f.reopen();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    // After the restart nothing runs on its own; Finish pays, exactly once.
    f.accept_auto();
    assert!(f.auto().is_empty());
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn a_crash_after_the_automatic_step2_was_marked_never_pays_twice() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    let pass = f.auto_until_crash(false);
    let txid = f
        .bound(&record.id)
        .expect("marked and bound before the hand-off");
    f.crash(pass);
    let f = f.reopen();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Unknown { txid, held: true }
    );
    f.accept_auto();
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.finish(&record.id)), "unsure");
}

#[test]
fn a_crash_before_the_mark_then_a_restart_and_unlock_pays_once() {
    let f = fixture(true);
    f.relock_and_unlock();
    let (record, _) = f.ready_route();
    let pass = f.auto_until_crash(true);
    f.crash(pass);
    assert_eq!(f.bound(&record.id), None);
    let f = f.reopen();
    f.accept_auto();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    assert!(f.auto().is_empty());
    // The unlock arms it again: the signed step 2 was never handed off, so
    // this one pays, once.
    f.relock_and_unlock();
    assert!(sent(&f.auto(), &record.id));
    assert!(f.bound(&record.id).is_some());
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn a_crash_after_the_mark_then_a_restart_and_unlock_never_pays_twice() {
    let f = fixture(true);
    f.relock_and_unlock();
    let (record, _) = f.ready_route();
    let pass = f.auto_until_crash(false);
    let txid = f.bound(&record.id).expect("marked and bound");
    f.crash(pass);
    let f = f.reopen();
    f.accept_auto();
    f.relock_and_unlock();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    // Armed again by the unlock, the route reads sent: nothing is tried.
    assert!(f.auto().is_empty());
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Unknown {
            txid: txid.clone(),
            held: true
        }
    );
    assert_eq!(f.bound(&record.id), Some(txid));
}

#[test]
fn a_ready_route_short_of_its_amount_waits_for_finish() {
    let f = fixture(false);
    f.accept_auto();
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    // The funds arrived (a read notes it), then were spent from the Dash
    // wallet before any pass ran: paying now would draw on other coins.
    let coin = f.credit_at(&own, 44, EXPECTED, true);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    f.spend(coin);
    assert!(f.auto().is_empty());
    assert_eq!(f.bound(&record.id), None);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    // Finish pays it from other coins.
    f.credit(45, COIN);
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
}

#[test]
fn a_refused_automatic_step2_falls_back_to_finish_with_its_reason() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    f.broadcast_refusing("rejected: bad-txns-something");
    let outcome = f.auto();
    assert_eq!(outcome.len(), 1);
    assert!(outcome[0].2.is_err());
    assert_eq!(f.bound(&record.id), None);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    let RouteAuto::Refused(reason) = view.auto else {
        panic!("the refusal is kept for the card: {:?}", view.auto)
    };
    assert!(
        matches!(
            reason.error(),
            EngineError::Send(SendFailure::BroadcastRejected { .. })
        ),
        "{reason:?}"
    );
    // One attempt per arming: no retry on the next event.
    assert!(f.auto().is_empty());
    // Finish pays it, once.
    f.accept_auto();
    let tx = f.finish(&record.id).unwrap();
    assert_eq!(paid_to(&tx, FOREIGN), AMOUNT);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Off
    );
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn an_automatic_step2_with_no_peers_stays_armed_and_pays_once_they_connect() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    f.broadcast_refusing("no peers connected");
    let outcome = f.auto();
    assert_eq!(outcome.len(), 1);
    assert!(matches!(
        outcome[0].2,
        Err(EngineError::Send(SendFailure::NoPeers))
    ));
    assert_eq!(f.bound(&record.id), None);
    assert_eq!(
        f.view(&record.id, Step1Evidence::Unknown).auto,
        RouteAuto::Armed
    );
    f.accept_auto();
    f.a_peer_comes();
    assert!(sent(&f.auto(), &record.id));
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

/// The public key of the Platform quorum that signs the tests' payouts.
const QUORUM: [u8; 48] = [0x9a; 48];

/// The tests' stand-in for the quorum's signature over `digest`: the wallet
/// holds no BLS secret to sign with, and `send::payout`'s own tests check
/// the real signature of a payout Core mined.
fn stand_in_signature(digest: [u8; 32], key: [u8; 48]) -> [u8; 96] {
    use dashcore::hashes::sha256;
    let mut signature = [0; 96];
    for (n, part) in signature.chunks_mut(32).enumerate() {
        let preimage = [&[n as u8][..], &key[..], &digest[..]].concat();
        part.copy_from_slice(sha256::Hash::hash(&preimage).as_byte_array());
    }
    signature
}

fn stand_in_check(payout: &crate::send::payout::PayoutSignature, key: [u8; 48]) -> bool {
    let (digest, signature) = payout.parts();
    signature == stand_in_signature(digest, key)
}
/// The Core height Platform signs them at.
const REQUESTED: u32 = 5;

/// That quorum's hash as the payload carries it.
fn quorum_hash() -> [u8; 32] {
    std::array::from_fn(|i| i as u8 + 1)
}

/// Step 1's payout of `value` to `address` as Platform signs it: an asset
/// unlock (no inputs) with the quorum's signature.
fn payout(address: &str, index: u64, value: u64, version: u8) -> (Transaction, [u8; 48]) {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::asset_unlock::qualified_asset_unlock::AssetUnlockPayload;
    use dashcore::blockdata::transaction::special_transaction::asset_unlock::request_info::AssetUnlockRequestInfo;
    use dashcore::blockdata::transaction::special_transaction::asset_unlock::unqualified_asset_unlock::AssetUnlockBasePayload;
    use dashcore::sml::llmq_type::network::NetworkLLMQExt;
    let address = (address.parse::<dashcore::Address<_>>().unwrap())
        .require_network(dashcore::Network::Regtest)
        .unwrap();
    let mut tx = Transaction {
        version: 3,
        lock_time: 0,
        input: Vec::new(),
        output: vec![TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        }],
        special_transaction_payload: Some(TransactionPayload::AssetUnlockPayloadType(
            AssetUnlockPayload {
                base: AssetUnlockBasePayload {
                    version,
                    index,
                    fee: 190,
                },
                request_info: AssetUnlockRequestInfo {
                    request_height: REQUESTED,
                    quorum_hash: dashcore::QuorumHash::from_byte_array(quorum_hash()),
                },
                quorum_sig: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            },
        )),
    };
    let quorum_type = dashcore::Network::Regtest.platform_type();
    let (digest, _) = (crate::send::payout::PayoutSignature::of(&tx, quorum_type).unwrap()).parts();
    if let Some(TransactionPayload::AssetUnlockPayloadType(p)) = &mut tx.special_transaction_payload
    {
        p.quorum_sig = stand_in_signature(digest, QUORUM).into();
    }
    (tx, QUORUM)
}

impl Fixture {
    /// SPV verified the quorum that signs the tests' payouts and reported
    /// the peers' height, and this session checks their stand-in signature.
    fn quorum_verified(&self, key: [u8; 48]) {
        self.quorum_known(key);
        self.network_at(1);
    }

    /// The peers' best header is at `height`, and the wallet's own best
    /// header was mined just now.
    fn network_at(&self, height: u32) {
        self.network_seen(height, 0);
    }

    /// As [`Self::network_at`], with the wallet's best header mined `age`
    /// seconds ago.
    fn network_seen(&self, height: u32, age: u64) {
        let mut headers = dash_spv::BlockHeadersProgress::default();
        headers.update_target_height(height);
        headers.update_tip_height(1);
        headers.set_state(dash_spv::SyncState::Syncing);
        let mut progress = dash_spv::SyncProgress::default();
        progress.update_headers(headers);
        self.session.hub.pin_progress(&progress);
        let mined = crate::events::unix_now() - age;
        self.session.hub.tracker().set_tip_time(1, Some(mined));
    }

    /// A ChainLock covers the chain up to `height`.
    fn chainlocked(&self, height: u32) {
        self.session.hub.tracker().set_chainlock_height(height);
    }

    /// The routes the wallet shows.
    fn shown(&self) -> Vec<RouteView> {
        self.engine
            .block_on(self.session.route_views(self.wallet, &HashMap::new()))
            .unwrap()
    }

    fn route_records(&self) -> Vec<RouteRecord> {
        self.engine
            .block_on(self.session.route_records(self.wallet))
            .unwrap()
    }

    fn dismiss(&self, id: &str) -> Result<(), EngineError> {
        self.engine.block_on(
            self.session
                .route_dismiss(self.wallet, id, Step1Evidence::Unknown),
        )
    }

    /// A route paid from a signed payout in no block: the payout, and step
    /// 2 as the wallet holds it once sent.
    fn paid_before_a_block(
        &self,
        index: u64,
        version: u8,
    ) -> (RouteRecord, Transaction, Transaction) {
        let record = self.moving_route();
        let (payout, key) = payout(&record.own_address, index, EXPECTED, version);
        self.quorum_verified(key);
        self.relayed(&payout);
        let paid = self.finish(&record.id).unwrap();
        self.relayed(&paid);
        (record, payout, paid)
    }

    /// As [`Self::quorum_verified`], with nothing heard of the peers' height.
    fn quorum_known(&self, key: [u8; 48]) {
        *self.session.route_auto.payout_check.lock().unwrap() = Some(stand_in_check);
        use dashcore::sml::llmq_type::network::NetworkLLMQExt;
        let quorum_type = dashcore::Network::Regtest.platform_type();
        // SPV's lookup takes the hash in display order.
        let mut display = quorum_hash();
        display.reverse();
        (self.session.trust).hold_verified(u32::from(quorum_type.index()), display, key);
    }

    /// A peer relays `tx`: the wallet holds it in no block.
    fn relayed(&self, tx: &Transaction) -> OutPoint {
        crate::mempool_sync_tests::mempool(&self.engine, &self.session, self.wallet, tx);
        OutPoint::new(tx.txid(), 0)
    }

    /// A route whose step 1 went out, with nothing at its address yet.
    fn moving_route(&self) -> RouteRecord {
        let own = self.own_address();
        let (record, running) = self.begin(&own).unwrap();
        self.note(&record.id, RouteStep1::Sent { reference: None });
        drop(running);
        record
    }
}

/// A block of someone else's payment at `height`: the wallet's tip moves.
fn tip_at(f: &Fixture, height: u32, mut txs: Vec<Transaction>) {
    txs.push(Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([height as u8; 32]), 7),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 1_000,
            script_pubkey: dashcore::ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    });
    crate::mempool_sync_tests::mined(&f.engine, &f.session, f.wallet, height, txs);
}

fn spent(tx: &Transaction) -> Vec<OutPoint> {
    tx.input.iter().map(|i| i.previous_output).collect()
}

#[test]
fn a_signed_payout_readies_the_route_before_a_block_and_step2_spends_it_whole() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 1, EXPECTED, 1);
    f.quorum_verified(key);
    let coin = f.relayed(&tx);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    assert_eq!(view.arrived_duffs, EXPECTED);
    let paid = f.finish(&record.id).unwrap();
    // The payout's coin alone, the exact amount to the recipient, and no
    // change: what step 1 moved for the fee is the fee.
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 1, "{paid:?}");
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
}

#[test]
fn a_payout_in_no_block_is_never_noted_as_arrived() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 8, EXPECTED, 1);
    f.quorum_verified(key);
    let coin = f.relayed(&tx);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    assert!(
        !view.record.arrived,
        "ready on a signature a restart forgets"
    );
    // A restart: SPV has verified no quorum yet, so the payout is a coin in
    // no block like any other. The route waits, it does not read ready with
    // nothing it could spend.
    let f = f.reopen();
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.arrived_duffs, 0);
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    f.quorum_verified(key);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    let paid = f.finish(&record.id).unwrap();
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 1, "{paid:?}");
}

#[test]
fn a_wallet_behind_the_chain_does_not_take_an_old_payout_for_a_fresh_one() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 9, EXPECTED, 1);
    f.quorum_verified(key);
    f.relayed(&tx);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    // The peers' best header is past half the payout's window, though the
    // wallet has processed no block that far.
    f.network_at(REQUESTED + 24);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Moving
    );
}

#[test]
fn a_payout_waits_until_the_peers_height_is_known_unless_its_txid_is_stable() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 10, EXPECTED, 1);
    f.quorum_known(key);
    f.relayed(&tx);
    // Nothing heard from the peers yet: the wallet's own height may be old,
    // and so may this payout.
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.arrived_duffs, 0);
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    f.network_at(1);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );

    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 11, EXPECTED, 2);
    f.quorum_known(key);
    f.relayed(&tx);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
}

#[test]
fn a_payout_whose_quorum_is_not_verified_yet_is_read_from_a_runtime_without_timers() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, _) = payout(&record.own_address, 13, EXPECTED, 2);
    f.network_at(1);
    f.relayed(&tx);
    // Not the engine's runtime, and no timer: the quorum lookup, which
    // waits under one, runs on the engine's.
    let bare = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let views = bare
        .block_on(f.session.route_views(f.wallet, &HashMap::new()))
        .unwrap();
    assert_eq!(views[0].state, RouteState::Moving);
}

#[test]
fn a_wallet_whose_best_header_is_old_does_not_take_a_payout_for_fresh() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 12, EXPECTED, 1);
    f.quorum_known(key);
    f.relayed(&tx);
    // Back from a pause: the heights are the last connection's, and the
    // chain may be well past the payout's window by now.
    f.network_seen(1, 31 * 60);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Moving
    );
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    f.network_seen(1, 29 * 60);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
}

#[test]
fn a_payment_whose_payout_expires_in_no_block_reads_as_not_paid_and_never_pays_again() {
    let f = fixture(false);
    let (record, _, paid) = f.paid_before_a_block(20, 1);
    let sent = RouteState::Sent {
        txid: paid.txid().to_string(),
    };
    assert_eq!(f.state(&record.id, Step1Evidence::Unknown), sent);
    // The last block that could mine the payout has not passed yet.
    tip_at(&f, REQUESTED + 47, vec![]);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, sent);
    assert!(
        !view.record.arrived && !view.record.unpaid,
        "{:?}",
        view.record
    );
    // It passed with the payout in no block. No ChainLock covers it yet:
    // another block at that height could still mine the payout.
    tip_at(&f, REQUESTED + 48, vec![]);
    f.chainlocked(REQUESTED + 47);
    assert_eq!(f.state(&record.id, Step1Evidence::Unknown), sent);
    // Final: Platform signs the withdrawal again under another txid, and
    // step 2 spends a coin that never exists.
    f.chainlocked(REQUESTED + 48);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert!(view.record.unpaid && view.step1_known);
    // The route's one payment is spent: the funds of the new payout stay in
    // the Dash wallet, and nothing is sent for it again.
    assert_eq!(refusal(f.finish(&record.id)), "cancelled");
    assert_eq!(f.bound(&record.id), Some(paid.txid().to_string()));
    let f = f.reopen();
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Cancelled { moved: true }
    );
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
}

#[test]
fn headers_past_the_window_say_nothing_of_a_payout_until_their_blocks_are_processed() {
    let f = fixture(false);
    let (record, payout, paid) = f.paid_before_a_block(25, 1);
    tip_at(&f, REQUESTED + 10, vec![]);
    // Catching up after a pause: the headers are in, far past the payout's
    // window, and the blocks that may hold the payout are not processed yet.
    let mut headers = dash_spv::BlockHeadersProgress::default();
    headers.update_target_height(REQUESTED + 60);
    headers.update_tip_height(REQUESTED + 60);
    headers.set_state(dash_spv::SyncState::Synced);
    let mut progress = dash_spv::SyncProgress::default();
    progress.update_headers(headers);
    f.session.hub.pin_progress(&progress);
    // And after a store that failed, then a restart, key-wallet's processed
    // height stands past blocks whose transactions it no longer holds.
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    f.engine.block_on(async {
        let mut state = wallet.state_mut().await;
        state.core_wallet.metadata.last_processed_height = REQUESTED + 100;
    });
    let sent = RouteState::Sent {
        txid: paid.txid().to_string(),
    };
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, sent);
    assert!(!view.record.unpaid);
    // The block that mined both is processed: paid, and final.
    tip_at(&f, REQUESTED + 20, vec![payout, paid]);
    tip_at(&f, REQUESTED + 60, vec![]);
    assert_eq!(f.state(&record.id, Step1Evidence::Unknown), sent);
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
}

/// A hand-off that lets a route read start once the payment is marked sent,
/// then is refused for want of a peer: the mark and its binding go again.
struct PolledThenRefused {
    session: std::sync::Weak<NetworkSession>,
    wallet: WalletId,
    poll: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl crate::send::TestBroadcaster for PolledThenRefused {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        _tx: &Transaction,
        _first: bool,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                > + Send,
        >,
    > {
        let (session, wallet) = (self.session.upgrade().unwrap(), self.wallet);
        *self.poll.lock().unwrap() = Some(tokio::spawn(async move {
            let _ = session.route_views(wallet, &HashMap::new()).await;
        }));
        Box::pin(async move {
            // The read gets as far as the route lock this hand-off holds.
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            Err(platform_wallet::PlatformWalletError::TransactionBroadcast(
                "no peers connected".into(),
            ))
        })
    }
}

#[test]
fn a_read_during_a_hand_off_that_is_refused_notes_nothing_of_the_payout() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 26, EXPECTED, 1);
    f.quorum_verified(key);
    f.relayed(&tx);
    let draft = f
        .engine
        .block_on(f.session.route_draft(f.wallet, &record.id))
        .unwrap();
    let polled = Arc::new(PolledThenRefused {
        session: Arc::downgrade(&f.session),
        wallet: f.wallet,
        poll: std::sync::Mutex::new(None),
    });
    *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&polled) as _);
    let grant = f.step2_grant();
    let refused =
        f.engine.block_on(
            f.session
                .route_send(f.wallet, &record.id, Arc::clone(&draft), grant),
        );
    assert!(
        matches!(refused, Err(EngineError::Send(SendFailure::NoPeers))),
        "{refused:?}"
    );
    let poll = polled.poll.lock().unwrap().take().unwrap();
    f.engine.block_on(poll).unwrap();
    drop((draft, polled));
    // The binding went with the refusal, and the read that saw it left no
    // fact behind: the payout is still a coin in no block.
    assert_eq!(f.bound(&record.id), None);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    assert!(!view.record.arrived, "{:?}", view.record);
    // So after a restart, with no quorum verified yet, the route waits.
    let f = f.reopen();
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Moving
    );
}

#[test]
fn a_payment_a_chainlock_finalized_is_paid_before_the_history_hears_of_its_block() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let f = fixture(false);
    let (record, payout, paid) = f.paid_before_a_block(27, 1);
    // Key-wallet processes the block that mined both, a ChainLock finalizes
    // it (key-wallet keeps the txids alone) and the scan moves past the
    // payout's window, all before the history hears of any of it.
    let block = crate::mempool_sync_tests::block_with(vec![payout.clone(), paid.clone()]);
    let (manager, hash, id) = (f.session.manager().unwrap(), block.block_hash(), f.wallet);
    let (parent, child) = (payout.txid(), paid.txid());
    let finalized_only = f.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        (wm.process_block_for_wallets(
            &block,
            hash,
            REQUESTED + 2,
            &std::collections::BTreeSet::from([id.0]),
        ))
        .await;
        wm.apply_chain_lock(dashcore::ChainLock {
            block_height: REQUESTED + 2,
            block_hash: hash,
            signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
        });
        wm.update_wallet_synced_height(&id.0, REQUESTED + 60);
        let accounts = (wm.get_wallet_info(&id.0).unwrap().core_wallet.accounts).all_accounts();
        [parent, child].iter().all(|t| {
            accounts.iter().any(|a| a.transaction_is_finalized(t))
                && accounts.iter().all(|a| !a.transactions().contains_key(t))
        })
    });
    assert!(finalized_only, "key-wallet keeps the txids alone");
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(
        view.state,
        RouteState::Sent {
            txid: paid.txid().to_string()
        }
    );
    assert!(!view.record.unpaid);
    // Final: its dismiss forgets it.
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
}

#[test]
fn a_dismiss_that_is_the_first_to_see_the_payment_can_never_confirm_keeps_the_route() {
    let f = fixture(false);
    let (record, _, _) = f.paid_before_a_block(28, 1);
    // The route still said sent when the user pressed Done.
    tip_at(&f, REQUESTED + 48, vec![]);
    f.chainlocked(REQUESTED + 48);
    f.dismiss(&record.id).unwrap();
    let shown = f.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].state, RouteState::Cancelled { moved: true });
    assert!(shown[0].record.unpaid && !shown[0].record.left);
    // Told now, the user dismisses it for good.
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
}

#[test]
fn a_not_paid_note_goes_on_the_payouts_block_and_not_when_the_scan_steps_back() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let f = fixture(false);
    let (record, payout, paid) = f.paid_before_a_block(29, 1);
    tip_at(&f, REQUESTED + 48, vec![]);
    f.chainlocked(REQUESTED + 48);
    let unpaid = RouteState::Cancelled { moved: true };
    assert_eq!(f.state(&record.id, Step1Evidence::Unknown), unpaid);
    // The scan steps back below the window's end, as after a restart: that
    // shows nothing of the payout, and the route does not go back to sent.
    crate::mempool_sync_tests::deliver(&f.engine, &f.session, f.wallet, |wm| {
        Box::pin(async move {
            wm.truncate_above(REQUESTED + 40).unwrap();
        })
    });
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, unpaid);
    assert!(view.record.unpaid);
    // A block that mines the payout does: the payment can confirm.
    tip_at(&f, REQUESTED + 41, vec![payout]);
    let sent = RouteState::Sent {
        txid: paid.txid().to_string(),
    };
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, sent);
    assert!(!view.record.unpaid);
    tip_at(&f, REQUESTED + 42, vec![paid]);
    assert_eq!(f.state(&record.id, Step1Evidence::Unknown), sent);
}

#[test]
fn a_payment_whose_payout_a_chainlock_finalized_can_confirm_before_the_history_hears_of_it() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let f = fixture(false);
    let (record, payout, paid) = f.paid_before_a_block(30, 1);
    // The payout's block is processed and ChainLocked (key-wallet keeps its
    // txid alone) and the scan and the ChainLocks move past its window. The
    // history has heard of none of it, and step 2 waits in the mempool.
    let block = crate::mempool_sync_tests::block_with(vec![payout.clone()]);
    let (manager, hash, id, parent) = (
        f.session.manager().unwrap(),
        block.block_hash(),
        f.wallet,
        payout.txid(),
    );
    let finalized_only = f.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let wallets = std::collections::BTreeSet::from([id.0]);
        (wm.process_block_for_wallets(&block, hash, REQUESTED + 2, &wallets)).await;
        wm.apply_chain_lock(dashcore::ChainLock {
            block_height: REQUESTED + 2,
            block_hash: hash,
            signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
        });
        wm.update_wallet_synced_height(&id.0, REQUESTED + 60);
        let accounts = (wm.get_wallet_info(&id.0).unwrap().core_wallet.accounts).all_accounts();
        accounts.iter().any(|a| a.transaction_is_finalized(&parent))
            && accounts
                .iter()
                .all(|a| !a.transactions().contains_key(&parent))
    });
    assert!(finalized_only, "key-wallet keeps the payout's txid alone");
    f.chainlocked(REQUESTED + 60);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(
        view.state,
        RouteState::Sent {
            txid: paid.txid().to_string()
        }
    );
    assert!(!view.record.unpaid);
}

#[test]
fn a_payment_whose_payout_is_mined_stays_sent_and_is_forgotten_at_its_dismiss() {
    let f = fixture(false);
    let (record, payout, paid) = f.paid_before_a_block(21, 1);
    tip_at(&f, REQUESTED + 2, vec![payout, paid.clone()]);
    // Blocks past the payout's window change nothing once it was mined.
    tip_at(&f, REQUESTED + 48, vec![]);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Sent {
            txid: paid.txid().to_string()
        }
    );
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
}

#[test]
fn a_paid_route_dismissed_before_its_block_is_kept_out_of_sight_until_the_payment_is_final() {
    let f = fixture(false);
    let (record, payout, paid) = f.paid_before_a_block(22, 1);
    f.dismiss(&record.id).unwrap();
    assert!(f.shown().is_empty());
    let kept = f.route_records();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].left && !kept[0].unpaid, "{:?}", kept[0]);
    // Dismissed again, it stays as it is; and a new payment may start.
    f.dismiss(&record.id).unwrap();
    assert_eq!(f.route_records(), kept);
    // The payment's block: nothing is left to watch.
    tip_at(&f, REQUESTED + 2, vec![payout, paid]);
    assert!(f.shown().is_empty());
    assert!(f.route_records().is_empty());
}

#[test]
fn a_dismissed_route_shows_again_when_its_payment_can_never_confirm() {
    let f = fixture(false);
    let (record, _, _) = f.paid_before_a_block(23, 1);
    f.dismiss(&record.id).unwrap();
    tip_at(&f, REQUESTED + 47, vec![]);
    f.chainlocked(REQUESTED + 47);
    assert!(f.shown().is_empty());
    tip_at(&f, REQUESTED + 48, vec![]);
    f.chainlocked(REQUESTED + 48);
    let shown = f.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].state, RouteState::Cancelled { moved: true });
    assert!(shown[0].record.unpaid && !shown[0].record.left);
    // It stays until the user dismisses what it says.
    assert_eq!(f.shown().len(), 1);
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
}

#[test]
fn a_payment_from_a_payout_with_a_stable_txid_stays_sent_past_the_window() {
    let f = fixture(false);
    let (record, _, paid) = f.paid_before_a_block(24, 2);
    // Platform signs it again under the same txid: step 2 still spends it.
    tip_at(&f, REQUESTED + 60, vec![]);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(
        view.state,
        RouteState::Sent {
            txid: paid.txid().to_string()
        }
    );
    assert!(!view.record.unpaid);
}

#[test]
fn a_payout_waits_until_spv_verified_the_quorum_that_signed_it() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 2, EXPECTED, 1);
    f.relayed(&tx);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.arrived_duffs, 0);
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    f.quorum_verified(key);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
}

#[test]
fn a_payout_no_verified_quorum_signed_waits_for_its_block() {
    let f = fixture(false);
    let record = f.moving_route();
    // A peer's own transaction under the verified quorum's name: the
    // signature is not that quorum's.
    let (mut forged, key) = payout(&record.own_address, 3, EXPECTED, 1);
    f.quorum_verified(key);
    forged.output[0].value += 1;
    f.relayed(&forged);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.arrived_duffs, 0);
    assert!(!view.record.arrived);
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    // A plain payment to the address in no block is not a payout either.
    f.credit_at(&record.own_address, 60, EXPECTED, false);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Moving
    );
}

#[test]
fn a_signed_payout_late_in_its_window_waits_for_its_block() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 4, EXPECTED, 1);
    f.quorum_verified(key);
    let coin = f.relayed(&tx);
    // Half the window has passed: Platform may sign the withdrawal again
    // under another txid before a block mines this one.
    tip_at(&f, REQUESTED + 24, vec![]);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Moving
    );
    assert_eq!(refusal(f.finish(&record.id)), "moving");
    // Its block came after all: the funds are ready as any confirmed coin.
    tip_at(&f, REQUESTED + 25, vec![tx]);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
    let paid = f.finish(&record.id).unwrap();
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 1, "{paid:?}");
}

#[test]
fn a_signed_payout_with_a_stable_txid_is_ready_whatever_its_window() {
    let f = fixture(false);
    let record = f.moving_route();
    let (tx, key) = payout(&record.own_address, 5, EXPECTED, 2);
    f.quorum_verified(key);
    f.relayed(&tx);
    tip_at(&f, REQUESTED + 48, vec![]);
    assert_eq!(
        f.state(&record.id, Step1Evidence::Unknown),
        RouteState::Ready
    );
}

#[test]
fn a_signed_payout_short_of_the_payment_and_its_fee_waits_for_its_block() {
    let f = fixture(false);
    let record = f.moving_route();
    // The amount without a fee for the payment: step 2 could not spend it
    // on its own, and no coin selection adds a coin in no block to others.
    let (tx, key) = payout(&record.own_address, 6, AMOUNT + 100, 1);
    f.quorum_verified(key);
    f.relayed(&tx);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Moving);
    assert_eq!(view.arrived_duffs, 0);
}

#[test]
fn one_authorization_pays_from_the_signed_payout_before_a_block() {
    let fixture = fixture(true);
    let record = authorized_route(&fixture, true);
    let (tx, key) = payout(&record.own_address, 7, EXPECTED, 1);
    fixture.quorum_verified(key);
    let coin = fixture.relayed(&tx);
    let outcome = fixture.auto();
    assert!(sent(&outcome, &record.id), "{outcome:?}");
    let paid = fixture.sent_tx(&record.id);
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 1, "{paid:?}");
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
    assert!(fixture.auto().is_empty());
}

#[test]
fn step2_leaves_no_change_of_the_fee_step1_moved_for_it() {
    // Confirmed funds, with and without the Start's own authorization.
    let f = fixture(false);
    let (record, coin) = f.ready_route();
    let paid = f.finish(&record.id).unwrap();
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 1, "{paid:?}");
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);

    let fixture = fixture(true);
    let record = authorized_route(&fixture, false);
    let coin = fixture.credit_at(&record.own_address, 42, EXPECTED, true);
    assert!(sent(&fixture.auto(), &record.id));
    let paid = fixture.sent_tx(&record.id);
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 1, "{paid:?}");
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
}

/// A route an earlier build started, whose step 1 moved the fee of the
/// lowest rate: step 2 pays at that rate, from step 1's coin, which today's
/// rate would leave short.
#[test]
fn a_route_started_at_the_earlier_rate_finishes_at_it() {
    let f = fixture(false);
    let own = f.own_address();
    let (before, running) = f.begin(&own).unwrap();
    let record = RouteRecord {
        fee_per_kb: 1_000,
        step2_fee_duffs: 1_000,
        step1_expected_duffs: AMOUNT + 1_000,
        ..before.clone()
    };
    f.engine
        .block_on(f.session.route_replace(f.wallet, &before, Some(&record)))
        .unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    let coin = f.credit_at(&own, 43, AMOUNT + 1_000, true);

    let paid = f.finish(&record.id).unwrap();

    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
}

#[test]
fn funds_beyond_the_fee_step1_moved_come_back_as_change() {
    let f = fixture(false);
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    // More arrived than the quote said: the fee stays the payment's own,
    // never the surplus.
    let coin = f.credit_at(&own, 43, EXPECTED + 50_000, true);
    let paid = f.finish(&record.id).unwrap();
    assert_eq!(spent(&paid), vec![coin]);
    assert_eq!(paid.output.len(), 2, "{paid:?}");
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
    let out: u64 = paid.output.iter().map(|o| o.value).sum();
    assert_eq!(EXPECTED + 50_000 - out, 22_600, "the payment's own fee");
}

impl Fixture {
    /// The sync runs and the wallet is not scanned again: a payment may wait.
    fn syncs(&self) {
        *self.session.platform.spv_state_in_tests.lock().unwrap() = Some(crate::SpvState::Running);
        self.scanned();
    }

    /// Crediting coins moves the wallet's own scan height.
    fn scanned(&self) {
        (self.session).rescan_in_tests(self.wallet, PaymentSync::Ready);
    }

    /// What a host's stop for the connection's cost does: whether it stopped.
    fn hold(&self) -> bool {
        let held = self.session.hold_sync(|| false);
        self.engine.block_on(held).unwrap()
    }

    fn payment_sync(&self, wallet: WalletId) -> PaymentSync {
        let sync = self.session.payment_sync(wallet);
        self.engine.block_on(sync).unwrap()
    }
}

fn on_hold<T: std::fmt::Debug>(r: Result<T, PlatformError>) {
    let state = PaymentSync::OnHold;
    assert!(
        matches!(&r, Err(PlatformError::SyncNotReady { state: s }) if *s == state),
        "{r:?}"
    );
}

/// A payment that waits for its Dash keeps a sync that is to stop for the
/// connection's cost running until its broadcast has answered, whatever that is;
/// so does one that can't be signed, is given up, or whose draft is closed.
#[test]
fn a_hold_waits_for_a_payment_until_it_is_sent_or_given_up() {
    let waiting = |broadcaster: Option<Arc<dyn crate::send::TestBroadcaster>>| {
        let f = fixture(false);
        f.credit(1, COIN);
        f.syncs();
        let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
        *draft.broadcaster.lock().unwrap() = broadcaster;
        f.engine.block_on(draft.waits()).unwrap();
        assert!(!f.hold(), "a payment is between its two steps");
        (f, draft)
    };
    let prepare = |f: &Fixture, draft: &Arc<TxDraft>| {
        let grant = f.spend_grant(10_000_000 + FEE_ROOM);
        f.engine.block_on(draft.prepare(grant)).unwrap()
    };

    let (f, draft) = waiting(Some(Arc::new(AcceptBroadcast)));
    let signed = prepare(&f, &draft);
    assert!(!f.hold(), "signed, not sent");
    f.engine.block_on(draft.broadcast(signed)).unwrap();
    assert!(f.hold(), "sent");

    let (f, draft) = waiting(Some(Arc::new(Refuse("no"))));
    let signed = prepare(&f, &draft);
    assert!(f.engine.block_on(draft.broadcast(signed)).is_err());
    assert!(f.hold(), "not sent");

    let (f, draft) = waiting(None);
    assert!(f.engine.block_on(draft.prepare("none".into())).is_err());
    assert!(f.hold(), "it can't be signed");

    let (f, draft) = waiting(None);
    let signed = prepare(&f, &draft);
    f.engine.block_on(draft.abandon(signed)).unwrap();
    assert!(f.hold(), "given up");

    let (f, draft) = waiting(None);
    draft.waits_no_more();
    assert!(f.hold(), "the page says so");

    let (f, draft) = waiting(None);
    drop(draft);
    assert!(f.hold(), "its draft is closed");

    let (f, _draft) = waiting(None);
    f.session.no_draft_waits();
    assert!(f.hold(), "the page is gone");
}

/// Eleven minutes at most, by the clock that goes on while a phone sleeps, and by the
/// one nobody sets back.
#[test]
fn a_payment_keeps_a_sync_on_for_eleven_minutes_at_most() {
    let f = fixture(false);
    f.syncs();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    for slept in [true, false] {
        f.session.set_sync_on_hold(false);
        f.engine.block_on(draft.waits()).unwrap();
        f.session
            .payments_waited_in_tests(Duration::from_secs(650), slept);
        assert!(!f.hold(), "{slept}");
        // From the moment its Dash was moved.
        let asked = Instant::now();
        (f.session).payment_moved(f.wallet, MovePurpose::Own, asked);
        f.session
            .payments_waited_in_tests(Duration::from_secs(660), slept);
        assert!(!f.session.payment_is_waiting(), "{slept}");
        // Its move took that long: the time begins as it returns.
        f.session
            .payment_moved(f.wallet, MovePurpose::Payment, asked);
        assert!(!f.hold(), "{slept}");
        f.session
            .payments_waited_in_tests(Duration::from_secs(660), slept);
        assert!(f.hold(), "{slept}");
    }
}

/// A move that returns late renews its own payment's time, not that of one that
/// began since; and nothing where its own has ended.
#[test]
fn a_late_move_renews_no_later_payments_time() {
    let f = fixture(false);
    f.syncs();
    let (first, second) = (
        f.draft(vec![pay(FOREIGN, 10_000_000)]),
        f.draft(vec![pay(FOREIGN, 20_000_000)]),
    );
    f.engine.block_on(first.waits()).unwrap();
    let asked = Instant::now();
    f.engine.block_on(second.waits()).unwrap();
    let later = || {
        f.session
            .payments_waited_in_tests(Duration::from_secs(660), false);
    };
    later();
    f.session
        .payment_moved(f.wallet, MovePurpose::Payment, asked);
    assert!(f.session.payment_is_waiting(), "the first one's time");
    first.waits_no_more();
    assert!(!f.session.payment_is_waiting(), "not the second one's");
    f.session
        .payment_moved(f.wallet, MovePurpose::Payment, asked);
    assert!(!f.session.payment_is_waiting());
}

/// A payment the user finishes that can't be prepared, or pays another amount, is
/// not under way: the sync may stop.
#[test]
fn a_finish_that_is_refused_ends_the_payments_wait() {
    let f = fixture(false);
    let (record, _coin) = f.ready_route();
    let route = Waiting::route(f.wallet, &record.id);
    f.syncs();
    let waits = |on: bool| {
        if on {
            let waits = f.session.payment_waits(f.wallet, route);
            f.engine.block_on(waits).unwrap();
        }
        f.session.payment_is_waiting()
    };
    assert!(waits(true));
    let draft = (f.engine)
        .block_on(f.session.route_draft(f.wallet, &record.id))
        .unwrap();
    let send = |draft, grant| {
        (f.engine).block_on(f.session.route_send(f.wallet, &record.id, draft, grant))
    };
    send(Arc::clone(&draft), "no grant".into()).unwrap_err();
    assert!(!waits(false), "no grant for it");
    assert!(waits(true));
    let other = f.draft(vec![pay(FOREIGN, AMOUNT / 2)]);
    let grant = f.payment_grant(FOREIGN, AMOUNT / 2, 1_000_000);
    send(other, grant).unwrap_err();
    assert!(!waits(false), "another amount");
}

/// A lock ends the wait for good, also one that is unlocked at once: the page
/// closes its draft, and nothing signs the payment without the user.
#[test]
fn a_lock_ends_every_payments_wait() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.syncs();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    f.engine.block_on(draft.waits()).unwrap();
    let route = Waiting::route(f.wallet, "r");
    let waits = f.session.payment_waits(f.wallet, route);
    f.engine.block_on(waits).unwrap();
    assert!(!f.hold());
    f.relock_and_unlock();
    assert!(!f.session.payment_is_waiting());
    assert!(f.hold());
}

/// While a stop waits for one payment, no other begins, so none keeps a phone on
/// mobile data after the other: a second one of the same wallet, or another
/// wallet's. The one it waits for goes on, and so does the user's own move.
#[test]
fn one_payment_holds_a_stop_back_never_a_chain_of_them() {
    let f = fixture(false);
    f.syncs();
    let first = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let second = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let other = WalletId([9; 32]);
    f.engine.block_on(first.waits()).unwrap();
    assert!(!f.hold());
    on_hold(f.engine.block_on(second.waits()));
    f.engine.block_on(first.waits()).unwrap();
    let theirs = f.session.payment_waits(other, Waiting::route(other, "r"));
    on_hold(f.engine.block_on(theirs));
    assert_eq!(f.payment_sync(other), PaymentSync::OnHold);
    assert_eq!(f.payment_sync(f.wallet), PaymentSync::Ready);
    let moves = |wallet, purpose| {
        let admitted = f.session.admit_move(wallet, purpose);
        f.engine.block_on(admitted).map(|a| a.is_some())
    };
    assert!(moves(f.wallet, MovePurpose::Payment).unwrap());
    on_hold(moves(other, MovePurpose::Payment));
    assert!(!moves(other, MovePurpose::Own).unwrap());
    first.waits_no_more();
    on_hold(moves(f.wallet, MovePurpose::Payment));
    assert!(f.hold());
    *f.session.platform.spv_state_in_tests.lock().unwrap() = Some(crate::SpvState::Stopped);
    assert_eq!(f.payment_sync(f.wallet), PaymentSync::OnHold);
    f.session.set_sync_on_hold(false);
    assert_eq!(f.payment_sync(f.wallet), PaymentSync::Stopped);
    f.syncs();
    f.engine.block_on(second.waits()).unwrap();
}

/// A payment let in while the stop is under way: it is refused, or the stop sees
/// it. Never both let through.
#[test]
fn a_payment_and_a_stop_at_the_same_moment_never_both_go() {
    let f = fixture(false);
    f.syncs();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let (mut paid, mut stopped) = (0, 0);
    for turn in 0..200 {
        f.session.set_sync_on_hold(false);
        draft.waits_no_more();
        let (session, asks) = (Arc::clone(&f.session), Arc::clone(&draft));
        let stop = f.session.rt.spawn(async move {
            if turn % 2 == 0 {
                tokio::task::yield_now().await;
            }
            session.hold_sync(|| false).await.unwrap()
        });
        let pay = f
            .session
            .rt
            .spawn(async move { asks.waits().await.is_ok() });
        let (stop, pay) = f.engine.block_on(async { (stop.await, pay.await) });
        let (stop, pay) = (stop.unwrap(), pay.unwrap());
        assert!(stop != pay, "turn {turn}: stopped {stop}, let in {pay}");
        paid += u32::from(pay);
        stopped += u32::from(stop);
    }
    assert!(paid > 0 && stopped > 0, "{paid} let in, {stopped} stopped");

    // Let in, its grant not redeemed yet: the stop answers at once, and leaves the
    // guard alone.
    f.session.set_sync_on_hold(false);
    draft.waits_no_more();
    f.engine.block_on(draft.waits()).unwrap();
    let admitted = f.session.admit_move(f.wallet, MovePurpose::Payment);
    let guard = f.engine.block_on(admitted).unwrap();
    assert!(!f.hold());

    // Something begins while the stop waits for that guard: it is seen under it.
    draft.waits_no_more();
    let began = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (session, begins) = (Arc::clone(&f.session), Arc::clone(&began));
    let stop = f.session.rt.spawn(async move {
        let busy = move || begins.load(Ordering::SeqCst);
        session.hold_sync(busy).await.unwrap()
    });
    std::thread::sleep(Duration::from_millis(50));
    assert!(!stop.is_finished());
    began.store(true, Ordering::SeqCst);
    drop(guard);
    assert!(!f.engine.block_on(stop).unwrap());
}

/// A hold asks its host too, under the same guard.
#[test]
fn a_hold_leaves_the_sync_on_while_its_host_says_something_is_on_its_way() {
    let f = fixture(false);
    f.syncs();
    let busy = f.session.hold_sync(|| true);
    assert!(!f.engine.block_on(busy).unwrap());
    assert!(f.hold());
}

/// Send's payment in two steps waits until its second one is sent, or until only
/// the user can send it: a closed signing window, or less Dash than it needs. The
/// end of an earlier one is not its end.
#[test]
fn a_two_step_payment_waits_until_its_second_step_is_sent_or_needs_the_user() {
    let waiting = |f: &Fixture, id: &str| {
        f.syncs();
        let waits = f
            .session
            .payment_waits(f.wallet, Waiting::route(f.wallet, id));
        f.engine.block_on(waits).unwrap();
        assert!(!f.hold());
    };
    let f = fixture(false);
    f.accept_auto();
    let record = f.moving_route();
    waiting(&f, &record.id);
    assert!(f.auto().is_empty());
    assert!(!f.hold(), "its Dash is still on its way");
    f.credit_at(&record.own_address, 42, EXPECTED, true);
    assert!(sent(&f.auto(), &record.id));
    assert!(f.hold(), "sent");

    let f = fixture(false);
    f.accept_auto();
    let record = f.moving_route();
    waiting(&f, &record.id);
    let cancelled = (f.session).route_cancel(f.wallet, &record.id, Step1Evidence::Seen, None);
    f.engine.block_on(cancelled).unwrap();
    assert!(f.hold(), "cancelled");

    let next = f.moving_route();
    f.session.set_sync_on_hold(false);
    waiting(&f, &next.id);
    f.view(&record.id, Step1Evidence::Seen);
    f.auto();
    assert!(!f.hold(), "another one ended");
    f.view(&next.id, Step1Evidence::Failed);
    assert!(f.hold(), "its first step moved nothing");

    let f = fixture(false);
    f.accept_auto();
    let record = f.moving_route();
    let coin = f.credit_at(&record.own_address, 44, EXPECTED, true);
    let ready = f.state(&record.id, Step1Evidence::Unknown);
    assert_eq!(ready, RouteState::Ready);
    waiting(&f, &record.id);
    f.spend(coin);
    assert!(f.auto().is_empty());
    assert!(f.hold(), "less Dash than it pays: Finish asks first");

    // The last peer went as it was sent: a pass tries again once one comes.
    let f = fixture(false);
    f.broadcast_refusing("no peers connected");
    let record = f.moving_route();
    f.credit_at(&record.own_address, 42, EXPECTED, true);
    waiting(&f, &record.id);
    assert!(!sent(&f.auto(), &record.id));
    assert!(!f.hold(), "it goes on by itself");
    f.accept_auto();
    f.a_peer_comes();
    assert!(sent(&f.auto(), &record.id));
    assert!(f.hold(), "sent");

    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let record = f.moving_route();
    waiting(&f, &record.id);
    f.session.vault().end_signing_window();
    assert!(f.auto().is_empty());
    assert!(f.hold(), "the user has to approve it again");
}

/// The second step is on its way to the network as the phone locks, or as the eleven
/// minutes are over: the sync runs on until that has answered.
#[test]
fn a_payment_being_sent_keeps_the_sync_on_through_a_lock_and_past_its_time() {
    struct Slow(Arc<tokio::sync::Notify>, std::sync::mpsc::Sender<()>);
    impl crate::send::TestBroadcaster for Slow {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
            let _ = self.1.send(());
            let go = Arc::clone(&self.0);
            Box::pin(async move { go.notified().await })
        }
        fn broadcast(
            &self,
            tx: &Transaction,
            _first: bool,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                    > + Send,
            >,
        > {
            let txid = tx.txid();
            Box::pin(async move { Ok(txid) })
        }
    }
    for locks in [true, false] {
        let f = fixture(true);
        f.relock_and_unlock();
        let record = f.moving_route();
        f.syncs();
        let waits = (f.session).payment_waits(f.wallet, Waiting::route(f.wallet, &record.id));
        f.engine.block_on(waits).unwrap();
        f.credit_at(&record.own_address, 42, EXPECTED, true);
        let go = Arc::new(tokio::sync::Notify::new());
        let (reached, at) = std::sync::mpsc::channel();
        *f.session.route_auto.broadcaster.lock().unwrap() =
            Some(Arc::new(Slow(Arc::clone(&go), reached)));
        let session = Arc::clone(&f.session);
        let pass = f
            .session
            .rt
            .spawn(async move { session.route_auto_finish().await });
        at.recv_timeout(Duration::from_secs(60))
            .expect("handed over");
        if locks {
            f.session.lock_vault_sync().unwrap();
        } else {
            f.session
                .payments_waited_in_tests(Duration::from_secs(700), true);
        }
        assert!(!f.hold(), "being sent, locks {locks}");
        go.notify_one();
        let outcome = f.engine.block_on(pass).unwrap();
        assert!(sent(&outcome, &record.id), "{outcome:?}");
        assert!(f.hold(), "sent, locks {locks}");
    }
}

/// An abandoned payment to the recipient asks once, before anything moves.
#[test]
fn a_route_starts_past_the_question_about_an_abandoned_payment() {
    let f = fixture(false);
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
    let left = (f.engine).block_on(async move {
        crate::platform::abandoned_payment::left(&s, w, "", &to, AMOUNT).await
    });
    let begin = |accepted: Vec<String>| {
        let plan = RoutePlan {
            accept_earlier: accepted,
            ..plan(&f.own_address())
        };
        f.engine
            .block_on(f.session.route_begin(f.wallet, plan, &HashMap::new()))
    };
    let refused = begin(Vec::new());
    assert!(
        matches!(&refused, Err(EngineError::Contact(e)) if e.code() == "shielded.earlier_open"),
        "{refused:?}"
    );
    let records = || {
        f.engine
            .block_on(f.session.route_records(f.wallet))
            .unwrap()
    };
    assert!(records().is_empty());
    let (record, running) = begin(vec![left.to_string()]).unwrap();
    assert_eq!(records().len(), 1);
    let dp = f.session.dashpay(f.wallet);
    let asks = || {
        let listed = dp.abandoned_payments(vec![FOREIGN.into()], None);
        f.engine.block_on(listed).unwrap().len()
    };
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    assert_eq!(asks(), 1, "the recipient is not paid yet");
    f.finish(&record.id).unwrap();
    assert_eq!(asks(), 0);
}

/// The automatic step 2 stops for a payment abandoned since Start, says why, and
/// leaves the payment to Finish.
#[test]
fn an_automatic_step2_stops_for_a_payment_abandoned_since_start() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    f.broadcast_refusing("never handed over");
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
    (f.engine).block_on(async move {
        crate::platform::abandoned_payment::left(&s, w, "", &to, AMOUNT).await
    });
    let outcome = f.auto();
    assert_eq!(outcome.len(), 1);
    assert!(outcome[0].2.is_err());
    assert_eq!(f.bound(&record.id), None);
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    let RouteAuto::Refused(reason) = view.auto else {
        panic!("{:?}", view.auto)
    };
    assert!(
        matches!(reason.error(), EngineError::Contact(e) if e.code() == "shielded.earlier_open"),
        "{reason:?}"
    );
    assert!(f.auto().is_empty(), "it waits for Finish");
}

/// One abandoned after Start is asked about before step 2 pays, and the route
/// waits for the answer.
#[test]
fn step2_asks_about_a_payment_abandoned_since_start() {
    let f = fixture(false);
    let (record, running) = f.begin(&f.own_address()).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
    let left = (f.engine).block_on(async move {
        crate::platform::abandoned_payment::left(&s, w, "", &to, AMOUNT).await
    });
    *f.session.route_auto.broadcaster.lock().unwrap() = Some(Arc::new(AcceptBroadcast));
    let finish = |accepted: Vec<String>| {
        let grant = f.payment_grant(FOREIGN, AMOUNT, route_finish_cap(&record));
        let finish = f
            .session
            .route_finish(f.wallet, &record.id, grant.clone(), accepted);
        (f.engine.block_on(finish), grant)
    };
    let (refused, grant) = finish(Vec::new());
    assert!(
        matches!(&refused, Err(EngineError::Contact(e)) if e.code() == "shielded.earlier_open"),
        "{refused:?}"
    );
    assert!(f.session.vault().grant_was_asked(&grant).is_ok());
    let paid = finish(vec![left.to_string()]).0.unwrap();
    assert!(
        matches!(paid.state, RouteState::Sent { .. }),
        "{:?}",
        paid.state
    );
    f.sent_tx(&record.id);
}

/// What the wallet kept of a withdrawal from the Shielded balance: whom it
/// paid, or nothing.
type Kept<'a> = Option<&'a str>;

/// Neither the wallet's nor [`FOREIGN`].
const OTHER: &str = "yLxbzpcXn5vgD1rupyVWM2bn5SW39PF4ns";

impl Fixture {
    /// A payment whose first step moves from the Shielded balance, started past
    /// the earlier payments `accepted`; and the address that step pays.
    fn starts(&self, accepted: &[[u8; 32]]) -> Result<(RouteRecord, String), EngineError> {
        let own = self.own_address();
        let accepted = accepted
            .iter()
            .map(|id| dashcore::Txid::from_byte_array(*id));
        let plan = RoutePlan {
            source: RouteSource::Shielded,
            accept_earlier: accepted.map(|id| id.to_string()).collect(),
            ..plan(&own)
        };
        let begun =
            (self.engine).block_on(self.session.route_begin(self.wallet, plan, &HashMap::new()));
        let (record, _running) = begun?;
        self.note(&record.id, RouteStep1::Sent { reference: None });
        Ok((record, own))
    }

    /// What the first step moved came, and the automatic step 2 pays, or stops
    /// and leaves the payment to Finish; `why` it stopped.
    fn pays_itself(&self, (record, own): &(RouteRecord, String)) -> Result<(), &'static str> {
        self.accept_auto();
        self.credit_at(own, 40, EXPECTED, true);
        let id = record.id.as_str();
        let outcome = self.auto();
        assert_eq!(outcome.len(), 1);
        if sent(&outcome, id) {
            return Ok(());
        }
        assert_eq!(self.bound(id), None);
        assert!(self.auto().is_empty(), "it waits for Finish");
        let view = self.view(id, Step1Evidence::Unknown);
        assert_eq!(view.state, RouteState::Ready);
        let RouteAuto::Refused(reason) = view.auto else {
            panic!("{:?}", view.auto)
        };
        match reason.error() {
            EngineError::Contact(e) => Err(e.code()),
            e => panic!("{e:?}"),
        }
    }

    /// Withdrawal `n` is open in the dispatch journal.
    fn withdraws(&self, n: u8, kept: Kept<'_>) -> [u8; 32] {
        use dw_appdb::dispatch::{ArtifactKind, ArtifactOrigin, NewShieldedArtifact};
        use platform_wallet::wallet::shielded as lib;

        let activity = [n; 32];
        if let Some(to) = kept {
            let to = crate::send::l1_address(to, dashcore::Network::Regtest).unwrap();
            let row = lib::ShieldedActivityEntry {
                id: activity,
                kind: lib::ShieldedActivityKind::Withdrawal,
                direction: lib::ShieldedDirection::Out,
                amount: EXPECTED * 1_000,
                fee: Some(7),
                counterparty: Some(to.script_pubkey().to_bytes()),
                memo: None,
                block_height: None,
                status: lib::ShieldedActivityStatus::Pending,
                created_at_ms: 1,
                min_note_position: None,
                note_cmxs: Vec::new(),
                spent_nullifiers: Vec::new(),
            };
            let (vault, wallet) = (self.session.vault().clone(), self.wallet);
            let kept = self
                .session
                .appdb_op(move |db| crate::platform::shielded_kept::stage(db, &vault, wallet, row));
            self.engine.block_on(kept).unwrap();
        }
        let artifact = NewShieldedArtifact {
            source_account: 0,
            activity,
            origin: ArtifactOrigin::Dispatched,
            st_hash: Some([n ^ 0x80; 32]),
            kind: Some(ArtifactKind::Withdraw),
            anchor: Some([0xa0; 32]),
            identity_id: None,
            selected: vec![[n; 32]],
            published: vec![[n; 32]],
        };
        let leases = &self.session.leases;
        let recorded = leases.record_shielded_artifact(self.wallet, artifact);
        assert_eq!(self.engine.block_on(recorded), Ok(true));
        activity
    }

    /// Finish asks about `open` alone, and pays once the user went past it.
    fn finishes_past(&self, (record, _): &(RouteRecord, String), open: [u8; 32]) {
        let open = dashcore::Txid::from_byte_array(open).to_string();
        let dashpay = self.session.dashpay(self.wallet);
        let asked = dashpay.abandoned_payments(vec![FOREIGN.into()], None);
        let asked = self.engine.block_on(asked).unwrap();
        let asked: Vec<_> = asked.into_iter().map(|p| p.txid).collect();
        assert_eq!(asked, std::slice::from_ref(&open));
        let grant = self.payment_grant(FOREIGN, AMOUNT, route_finish_cap(record));
        let finish = (self.session).route_finish(self.wallet, &record.id, grant, vec![open]);
        let paid = self.engine.block_on(finish).unwrap();
        assert!(matches!(paid.state, RouteState::Sent { .. }), "{paid:?}");
        self.sent_tx(&record.id);
    }

    /// Withdrawal `n` went through.
    fn settles(&self, n: u8) {
        use dw_appdb::dispatch::ArtifactStatus::Executed;
        let hash = [n ^ 0x80; 32];
        let leases = &self.session.leases;
        let settled = leases.settle_shielded_artifact(self.wallet, hash, Executed, None, false);
        self.engine.block_on(settled).unwrap();
    }
}

const ASKS: Result<(), &str> = Err("shielded.earlier_open");

/// Step 2 pays on its own while the withdrawal that was step 1 is still open
/// in the records.
#[test]
fn an_automatic_step2_goes_past_its_own_first_step() {
    let f = fixture(false);
    let payment = f.starts(&[]).unwrap();
    f.withdraws(1, Some(&payment.1));
    assert_eq!(f.pays_itself(&payment), Ok(()));
}

/// Where they don't say whom step 1 paid, step 2 stops once: Finish asks, and
/// pays past that.
#[test]
fn a_first_step_without_its_address_is_asked_about_once() {
    let f = fixture(false);
    let payment = f.starts(&[]).unwrap();
    let step1 = f.withdraws(1, None);
    assert_eq!(f.pays_itself(&payment), ASKS);
    f.finishes_past(&payment, step1);
}

/// Any other withdrawal that may have been to the recipient still stops it.
#[test]
fn an_automatic_step2_stops_for_another_withdrawal() {
    for (other, stops) in [(Some(FOREIGN), true), (None, true), (Some(OTHER), false)] {
        for settled in [false, true] {
            let f = fixture(false);
            let payment = f.starts(&[]).unwrap();
            f.withdraws(1, Some(&payment.1));
            if settled {
                f.settles(1);
            }
            f.withdraws(2, other);
            let expected = if stops { ASKS } else { Ok(()) };
            let case = format!("{other:?}, settled: {settled}");
            assert_eq!(f.pays_itself(&payment), expected, "{case}");
        }
    }
}

/// One that the user went past at Start isn't asked about again; one that came
/// since is.
#[test]
fn an_automatic_step2_goes_past_what_start_did() {
    for since in [false, true] {
        let f = fixture(false);
        let before = f.withdraws(1, None);
        assert!(f.starts(&[]).is_err());
        let payment = f.starts(&[before]).unwrap();
        f.withdraws(2, Some(&payment.1));
        if since {
            f.withdraws(3, None);
        }
        let expected = if since { ASKS } else { Ok(()) };
        assert_eq!(f.pays_itself(&payment), expected, "since: {since}");
    }
}

/// Where the records can't be read, the automatic step 2 stops and says so.
/// Finish pays, once the user went past that.
#[test]
fn an_automatic_step2_waits_for_finish_without_the_records() {
    let f = fixture(false);
    let payment = f.starts(&[]).unwrap();
    let path = (f.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    (rusqlite::Connection::open(path).unwrap())
        .execute("ALTER TABLE shielded_artifact RENAME TO gone", [])
        .unwrap();
    let paid = f.pays_itself(&payment);
    assert_eq!(paid, Err("shielded.earlier_unchecked"));
    f.finishes_past(&payment, [0; 32]);
}

#[path = "route_answer_tests.rs"]
pub(crate) mod answer;
