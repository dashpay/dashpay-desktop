//! Every write of an identity signs at the nonce after Platform's newest, so at
//! most one of those in flight executes: withdrawals, transfers other apps ask
//! for in DashPay Sign, enabling DashPay keys and a retired or lost Disconnect, in any
//! order, each executing at any time, and over restarts.

use super::super::super::app_connect::{ConnectRecord, put_record, records};
use super::super::super::app_sign::HeldNonce;
use super::super::super::flows::KEY_UPDATE_CREDITS;
use super::super::super::used_nonce;
use super::*;

/// What a request asks for; the number tells one from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Request {
    Withdrawal(u32),
    Transfer(u32),
}

/// A write on its way to Platform.
enum Flight {
    Withdrawal(Box<StateTransition>, Request),
    Transfer(u64, Request),
    Keys(super::super::super::requests::tests::KeyChange),
    Disconnect(u64),
}

/// A wallet and the Platform all of its writes reach.
pub(super) struct Sim {
    pub(super) w: World,
    flights: Vec<Flight>,
    executed: BTreeMap<Request, u32>,
    withdrawal: u32,
    transfer: u32,
    asked: u8,
}

impl World {
    /// A Disconnect signed at `nonce`, at the time `at`, of which nothing was heard.
    pub(super) fn lost_disconnect(&self, nonce: u64, at: u64) {
        let pending = serde_json::json!({
            "keys": [7], "revision": self.f.net.revision(id(ME)) + 1, "nonce": nonce,
            "transition_hex": "", "signed_at": at,
        });
        self.disconnected(pending, serde_json::Value::Null);
    }

    fn disconnected(&self, pending: serde_json::Value, conflict: serde_json::Value) {
        let me = id(ME).to_string(Encoding::Base58);
        let record: ConnectRecord = serde_json::from_value(serde_json::json!({
            "request": "42", "app_id": me, "label": "App", "identity": me,
            "connection_id": null, "session_keys": [], "encryption_keys": [], "selection": [0],
            "funding_limit": 0, "expires_at_ms": 1, "state": "published", "created_ms": 1,
            "returns_to": null, "session_key_data": {}, "response_delivery": "delivered",
            "pending_disconnect": pending, "last_conflict": conflict,
        }))
        .unwrap();
        let put = put_record(&self.f.s, self.f.wallet, record);
        self.f.engine.block_on(put).unwrap();
    }

    /// Whether one is still stored.
    pub(super) fn has_lost_disconnect(&self) -> bool {
        let records = self.f.engine.block_on(records(&self.f.s, self.f.wallet));
        (records.unwrap().iter()).any(|r| r.pending_disconnect.is_some())
    }
}

impl Sim {
    pub(super) fn new() -> Self {
        let credits = 1_000 * DASH;
        let w = World::of(Fixture::with_keys(keys(false), credits), credits);
        w.net.answer(Answer::Pending);
        w.f.net
            .late
            .store(true, std::sync::atomic::Ordering::SeqCst);
        *w.f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
        Self {
            w,
            flights: Vec::new(),
            executed: BTreeMap::new(),
            withdrawal: 0,
            transfer: 0,
            asked: 0,
        }
    }

    pub(super) fn next(&self) -> u64 {
        (self.w.net.state() & IDENTITY_NONCE_VALUE_FILTER) + 1
    }

    /// The nonces in flight that Platform would still take.
    fn open(&self) -> Vec<u64> {
        let state = self.w.net.state();
        (self.flights.iter().map(Flight::nonce))
            .filter(|n| nonce_after(state, *n).is_some())
            .collect()
    }

    /// The person withdraws: what they asked for before, until it shows.
    fn withdraw(&mut self) -> Result<(), &'static str> {
        let request = Request::Withdrawal(self.withdrawal);
        if self.executed.contains_key(&request) {
            self.withdrawal += 1;
            return Ok(());
        }
        let part = WithdrawAmount::Credits { credits: DASH };
        let done = self.w.withdraw(part, &self.w.f.grant(2 * DASH));
        let sent = std::mem::take(&mut *self.w.net.pending.lock().unwrap());
        let sent = sent
            .into_iter()
            .map(|t| Flight::Withdrawal(Box::new(t), request));
        self.flights.extend(sent);
        done.map(drop).map_err(|e| e.code())
    }

    /// Another app asks for a transfer, the one it asked for before until that
    /// shows, at the nonce after Platform's newest; the person approves it in
    /// DashPay Sign, and its outcome is not known.
    fn ask(&mut self) {
        if self
            .executed
            .contains_key(&Request::Transfer(self.transfer))
        {
            self.transfer += 1;
        }
        self.asked += 1;
        let held = HeldNonce {
            transition_hash: [self.asked; 32],
            nonce: self.next(),
            revision: None,
        };
        (self.w.f.s.platform.app_sign).keep(self.w.f.wallet, id(ME), held);
        let request = Request::Transfer(self.transfer);
        self.flights.push(Flight::Transfer(held.nonce, request));
    }

    fn enable(&mut self) -> Result<(), &'static str> {
        let f = &self.w.f;
        let read = (self.w.net.state(), 1);
        f.net.nonces.lock().unwrap().insert(id(ME), read);
        let done = f.enable_keys(&f.grant(KEY_UPDATE_CREDITS));
        let sent = std::mem::take(&mut *f.net.in_flight.lock().unwrap());
        // Without the keys, so that they can be enabled again.
        let sent = (sent.into_iter()).map(|(i, n, r, _)| Flight::Keys((i, n, r, Vec::new())));
        self.flights.extend(sent);
        done.map_err(|e| e.code())
    }

    /// A Disconnect signed at the next nonce lost its revision: it can only use
    /// that nonce up, and the wallet keeps a record of it.
    pub(super) fn disconnect(&mut self) {
        let nonce = self.next();
        let conflict = serde_json::json!({
            "transition_hash": "", "nonce": nonce, "observed_tip": nonce - 1,
            "observed_height": 1,
        });
        (self.w).disconnected(serde_json::Value::Null, conflict);
        self.flights.push(Flight::Disconnect(nonce));
    }

    /// One was sent at the next nonce `ago` seconds ago and nothing was heard of it since.
    fn lost_disconnect(&mut self, ago: u64) {
        let nonce = self.next();
        (self.w).lost_disconnect(nonce, crate::events::unix_now() - ago);
        self.flights.push(Flight::Disconnect(nonce));
    }

    /// Another device uses a nonce.
    fn elsewhere(&mut self, past: u64) {
        self.w.net.other_write(self.next() + past);
    }

    /// More time passes than any write waits for another.
    fn wait(&mut self) {
        let f = &self.w.f;
        age(&f.s, f.wallet, 10 * 60);
        f.s.withdrawal_nonces.age_key_changes(10 * 60);
        for mut record in f.engine.block_on(records(&f.s, f.wallet)).unwrap() {
            if let Some(pending) = &mut record.pending_disconnect {
                pending.signed_at = pending.signed_at.saturating_sub(10 * 60);
            }
            (f.engine.block_on(put_record(&f.s, f.wallet, record))).unwrap();
        }
    }

    /// An app asks for a key change of the identity's present revision at `nonce`,
    /// approved and kept in DashPay Sign.
    fn keep_change(&mut self, nonce: u64) -> HeldNonce {
        self.asked += 1;
        let change = HeldNonce {
            transition_hash: [self.asked; 32],
            nonce,
            revision: Some(self.w.f.net.revision(id(ME)) + 1),
        };
        (self.w.f.s.platform.app_sign).keep(self.w.f.wallet, id(ME), change);
        change
    }

    /// The kept `change` is sent; its place in flight.
    fn send_change(&mut self, change: HeldNonce) -> usize {
        (self.w.f.s.platform.app_sign).clear_wallet(self.w.f.wallet);
        let revision = change.revision.unwrap() - 1;
        let sent = (id(ME), change.nonce, revision, Vec::new());
        self.flights.push(Flight::Keys(sent));
        self.flights.len() - 1
    }

    /// The key changes Platform charged for.
    fn charged(&self) -> u32 {
        (self.w.f.net.charged).load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The app starts again: nothing that was only in memory is left.
    fn restart(&mut self) {
        let f = &self.w.f;
        f.s.withdrawal_nonces.forget_all();
        f.s.platform.app_sign.clear_wallet(f.wallet);
    }

    /// Whatever the order, no number is known or kept as used that Platform still takes
    /// or never saw. Mutant: learn the number a write is signed at.
    fn knows_no_more_than_platform(&self) {
        let (w, state) = (&self.w, self.w.net.state());
        let known = w.f.s.withdrawal_nonces.known(id(ME)).map(|k| k.0);
        let kept = used_nonce::kept(&w.f.s, w.f.wallet, id(ME));
        for known in known.into_iter().chain(kept) {
            assert_eq!(used_nonce::merged(known, state), state);
        }
    }

    /// The `n`th write in flight reaches Platform.
    fn execute(&mut self, n: usize) {
        self.knows_no_more_than_platform();
        let flight = self.flights.remove(n);
        let nonce = flight.nonce();
        if nonce_after(self.w.net.state(), nonce).is_none() {
            return;
        }
        let request = match flight {
            Flight::Withdrawal(t, request) => {
                assert!(self.w.net.execute(&t, FEE));
                Some(request)
            }
            Flight::Transfer(_, request) => {
                self.w.net.other_write(nonce);
                Some(request)
            }
            Flight::Keys(change) => {
                let read = (self.w.net.state(), 1);
                (self.w.f.net.nonces.lock().unwrap()).insert(id(ME), read);
                self.w.f.net.land(change);
                self.w.net.other_write(nonce);
                None
            }
            Flight::Disconnect(_) => {
                self.w.net.other_write(nonce);
                None
            }
        };
        if let Some(request) = request {
            let times = self.executed.entry(request).or_default();
            *times += 1;
            assert_eq!(*times, 1, "{request:?} executes once");
        }
    }

    /// Whether the person can withdraw in a few tries, with nothing in flight and no
    /// other write any more.
    fn withdraws_in_the_end(&mut self) -> bool {
        let before = self.executed.len();
        (0..6).any(|_| {
            self.wait();
            let _ = self.withdraw();
            self.execute_all();
            self.executed.len() > before
        })
    }

    fn execute_all(&mut self) {
        while !self.flights.is_empty() {
            self.execute(0);
        }
    }
}

impl Flight {
    fn nonce(&self) -> u64 {
        match self {
            Self::Withdrawal(t, _) => nonce_of(t),
            Self::Keys((_, nonce, ..)) | Self::Transfer(nonce, _) | Self::Disconnect(nonce) => {
                *nonce
            }
        }
    }
}

/// A transfer another app asked for, its outcome not known, and keys enabled
/// before and after a restart: enabling waits, then takes the transfer's nonce,
/// and so does the transfer asked for again. Mutant: sign past the request.
#[test]
fn enabling_keys_leaves_no_transfer_behind() {
    let mut sim = Sim::new();
    let first = sim.next();
    sim.ask();
    assert_eq!(sim.enable(), Err("credits.move_pending"));
    sim.restart();
    assert_eq!(sim.enable(), Err("platform.timeout"));
    sim.ask();
    assert_eq!(sim.open(), [first; 3]);
    sim.execute(1);
    sim.ask();
    sim.execute_all();
    assert_eq!(sim.executed.len(), 1);
}

/// A withdrawal beside a transfer another app asked for and keys enabled, each of
/// unknown outcome, and the same one asked again after a restart: all at one
/// nonce, once enabling has waited for it, and it for the keys. Mutant: sign past the
/// request.
#[test]
fn enabling_keys_leaves_no_withdrawal_behind() {
    let mut sim = Sim::new();
    let first = sim.next();
    sim.ask();
    assert_eq!(sim.enable(), Err("credits.move_pending"));
    assert_eq!(sim.withdraw(), Err("platform.broadcast_unknown"));
    sim.restart();
    assert_eq!(sim.enable(), Err("credits.move_pending"));
    sim.wait();
    assert_eq!(sim.enable(), Err("platform.timeout"));
    assert_eq!(sim.withdraw(), Err("credits.move_pending"));
    sim.wait();
    assert_eq!(sim.withdraw(), Err("platform.broadcast_unknown"));
    assert_eq!(sim.open(), [first; 4]);
    sim.execute(2);
    assert_eq!(
        sim.withdraw(),
        Err("credits.earlier_withdrawal_unknown"),
        "said once: the keys took the nonce, which nothing proves"
    );
    assert_eq!(sim.withdraw(), Err("platform.broadcast_unknown"));
    sim.execute_all();
    assert_eq!(sim.executed.len(), 1);
}

/// Keys enabled beside a retired Disconnect take its nonce: a transfer of
/// unknown outcome there is not left behind. Mutant: sign past it.
#[test]
fn enabling_keys_beside_a_retired_disconnect_leaves_no_transfer_behind() {
    let mut sim = Sim::new();
    let first = sim.next();
    sim.ask();
    sim.restart();
    sim.disconnect();
    assert_eq!(sim.enable(), Err("platform.timeout"));
    sim.ask();
    assert_eq!(sim.open(), [first; 4]);
    sim.execute(2);
    sim.ask();
    sim.execute_all();
    assert_eq!(sim.executed.len(), 1);
}

/// A Disconnect nothing was heard of holds the next write for ten minutes, and no longer:
/// then the write takes its nonce, and whichever of the two arrives first, the other one
/// does not run. Where the Disconnect did, the next withdrawal goes on past it, after a
/// restart too. Mutants: wait for good; don't wait; sign past it.
#[test]
fn a_lost_disconnect_holds_no_withdrawal_for_good() {
    const WAIT: u64 = 10 * 60;
    for disconnect_first in [false, true] {
        let mut sim = Sim::new();
        let first = sim.next();
        sim.lost_disconnect(WAIT - 60);
        assert_eq!(sim.withdraw(), Err("credits.move_pending"));
        assert_eq!(sim.enable(), Err("credits.move_pending"));
        sim.flights.clear();
        sim.lost_disconnect(WAIT);
        assert_eq!(sim.withdraw(), Err("platform.broadcast_unknown"));
        assert_eq!(sim.open(), [first; 2]);
        sim.execute(usize::from(!disconnect_first));
        sim.execute_all();
        assert_eq!(sim.executed.len(), usize::from(!disconnect_first));
        sim.restart();
        assert!(sim.withdraws_in_the_end());
    }
}

/// Keys are enabled at its nonce as well. Mutant: sign past it.
#[test]
fn a_lost_disconnect_holds_no_key_change_for_good() {
    let mut sim = Sim::new();
    let first = sim.next();
    sim.lost_disconnect(10 * 60);
    assert_eq!(sim.enable(), Err("platform.timeout"));
    assert_eq!(sim.open(), [first; 2]);
}

/// A withdrawal that ran at a retired Disconnect's nonce, and a node that answers
/// from before it: the next one is a second withdrawal at a nonce of its own, not
/// the first one's document, after a restart too. Mutants: take the Disconnect's nonce
/// whenever a read shows it open; only after a restart.
#[test]
fn a_node_behind_does_not_bring_a_retired_disconnects_nonce_back() {
    for restarts in [false, true] {
        let mut sim = Sim::new();
        sim.disconnect();
        let w = &sim.w;
        w.net.answer(Answer::Applied { fee: FEE });
        let ask = WithdrawAmount::Credits { credits: DASH };
        let before = w.net.snapshot();
        let first = w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
        w.net.lag(before);
        if restarts {
            restart(w);
        }
        let second = w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
        assert_ne!(second.withdrawal, first.withdrawal);
        assert_eq!(w.net.landed(), 2);
    }
}

/// The same where a later nonce was used first, so that the answer from before the
/// withdrawal has the newest nonce. Mutant: keep the newest nonce alone.
#[test]
fn a_retired_disconnects_nonce_below_a_later_one_is_not_taken_twice() {
    let mut sim = Sim::new();
    let held = sim.next();
    sim.disconnect();
    let w = &sim.w;
    w.net.other_write(held + 1);
    w.net.answer(Answer::Applied { fee: FEE });
    let ask = WithdrawAmount::Credits { credits: DASH };
    let between = w.net.snapshot();
    let first = w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[0]), held);
    restart(w);
    w.net.lag_for(between, READ_BACK_TRIES as u32);
    let second = w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
    assert_ne!(second.withdrawal, first.withdrawal);
    assert_eq!(nonce_of(&w.net.sent()[1]), held + 2);
    assert_eq!(w.net.landed(), 2);
}

/// Random orders of all of them, each write executing late, at any time or
/// never, and another device that can take the newest nonce to the end of the
/// window: a request executes once, and in the end nothing holds back the next. Mutants: those above.
#[test]
fn a_request_executes_once_in_any_order_of_writes() {
    for seed in 1..=8u64 {
        let mut sim = Sim::new();
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut draw = |n: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % n as u64) as usize
        };
        // The other app would have to ask for its transfer at the same nonce again.
        let elsewhere = seed % 2 == 0;
        for _ in 0..60 {
            match draw(10) {
                0 if elsewhere => sim.elsewhere([0, 1, 2, 23][draw(4)]),
                0 | 1 if !elsewhere => sim.ask(),
                1 | 2 => {
                    let _ = sim.withdraw();
                }
                3 => match draw(3) {
                    0 => sim.lost_disconnect(0),
                    1 => sim.lost_disconnect(10 * 60),
                    _ => sim.disconnect(),
                },
                4 | 5 => {
                    let _ = sim.enable();
                }
                6 => sim.wait(),
                7 => sim.restart(),
                _ if sim.flights.is_empty() => {}
                _ => {
                    let n = draw(sim.flights.len());
                    sim.execute(n);
                }
            }
        }
        sim.execute_all();
        assert!(sim.withdraws_in_the_end(), "seed {seed} holds it back");
    }
}

/// An earlier try made for the revision before, still open, and a later change kept
/// for the present one: enabling takes the earlier one's nonce. Whichever of the
/// three lands first, no more is charged than could be without it: the earlier
/// try, the change that went through meanwhile and the kept one.
#[test]
fn enabling_keys_takes_an_older_tries_nonce_beside_a_later_change() {
    // By place: the older try, the newer one and the kept change.
    for order in [&[0][..], &[1], &[2], &[2, 1]] {
        let mut sim = Sim::new();
        let ours = sim.next();
        assert_eq!(sim.enable(), Err("platform.timeout"));
        let meanwhile = sim.keep_change(ours + 1);
        let at = sim.send_change(meanwhile);
        sim.execute(at);
        let kept = sim.keep_change(ours + 3);
        assert_eq!(sim.enable(), Err("platform.timeout"));
        assert_eq!(sim.open(), [ours, ours]);
        sim.send_change(kept);
        order.iter().for_each(|n| sim.execute(*n));
        sim.execute_all();
        assert_eq!(sim.charged(), 3, "{order:?} first");
    }
}

/// Random orders of enabling keys, a key change an app asks for in DashPay Sign at
/// the next nonce or a later one, also past the window, kept there and sent at any time, a retired
/// Disconnect and restarts, each write executing late, at any time or never.
/// Beside an open change of the same revision enabling takes no nonce but one of a
/// change the session knows to be open, of whatever revision, and no more changes of
/// a revision are charged than nonces were approved for it. Mutant: sign before a
/// later one.
#[test]
fn enabling_keys_adds_no_charge_in_any_order_of_writes() {
    // 1016: enabling beside a later change takes the nonce of an older try.
    for seed in (1..=8u64).chain([1016]) {
        let mut sim = Sim::new();
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut draw = |n: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % n as u64) as usize
        };
        let mut kept: Option<HeldNonce> = None;
        // The nonces approved by revision, and those this session knows with it.
        let mut approved = BTreeMap::<u64, BTreeSet<u64>>::new();
        let mut known = BTreeSet::<(u64, u64)>::new();
        let mut charged = BTreeMap::<u64, usize>::new();
        let mut execute = |sim: &mut Sim, n: usize, approved: &BTreeMap<u64, BTreeSet<u64>>| {
            let revision = match &sim.flights[n] {
                Flight::Keys((_, _, revision, _)) => Some(*revision),
                _ => None,
            };
            let before = sim.charged();
            sim.execute(n);
            if let Some(revision) = revision
                && sim.charged() > before
            {
                let times = charged.entry(revision).or_default();
                *times += 1;
                let most = approved[&revision].len();
                assert!(*times <= most, "seed {seed}: {times} of {most} charged");
            }
        };
        for _ in 0..60 {
            match draw(9) {
                0 | 1 => {
                    let flights = sim.flights.len();
                    let _ = sim.enable();
                    if let Some(Flight::Keys((_, nonce, revision, _))) = sim.flights.get(flights) {
                        let (state, tip) = (sim.w.net.state(), sim.next() - 1);
                        let held: BTreeSet<u64> = (sim.flights[..flights].iter())
                            .filter(|f| matches!(f, Flight::Keys(_)))
                            .map(Flight::nonce)
                            .chain(kept.as_ref().map(|k| k.nonce))
                            .collect();
                        known.retain(|(_, k)| held.contains(k));
                        known.retain(|(_, k)| *k > tip || nonce_after(state, *k).is_some());
                        let beside = known.iter().any(|(r, _)| r == revision);
                        let adds = known.iter().all(|(_, k)| k != nonce);
                        assert!(!(beside && adds), "seed {seed}: {nonce} beside {known:?}");
                        known.insert((*revision, *nonce));
                        approved.entry(*revision).or_default().insert(*nonce);
                    }
                }
                2 | 3 if kept.is_none() => {
                    let revision = sim.w.f.net.revision(id(ME));
                    let change = sim.keep_change(sim.next() + [0, 1, 2, 24][draw(4)]);
                    approved.entry(revision).or_default().insert(change.nonce);
                    known.insert((revision, change.nonce));
                    kept = Some(change);
                }
                4 => {
                    let Some(change) = kept.take() else { continue };
                    let n = sim.send_change(change);
                    execute(&mut sim, n, &approved);
                }
                5 => sim.disconnect(),
                6 => {
                    sim.restart();
                    known.clear();
                    kept = None;
                }
                _ if sim.flights.is_empty() => {}
                _ => {
                    let n = draw(sim.flights.len());
                    execute(&mut sim, n, &approved);
                }
            }
        }
        while !sim.flights.is_empty() {
            execute(&mut sim, 0, &approved);
        }
        assert!(!charged.is_empty(), "seed {seed} changed no key");
    }
}
