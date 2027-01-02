//! Every write of an identity signs at the nonce after Platform's newest, so at
//! most one of those in flight executes: withdrawals, transfers other apps ask
//! for in DashPay Sign, enabling DashPay keys and a retired Disconnect, in any
//! order, each executing at any time, and over restarts.

use super::super::super::app_connect::{ConnectRecord, put_record};
use super::super::super::app_sign::HeldNonce;
use super::super::super::flows::KEY_UPDATE_CREDITS;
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
struct Sim {
    w: World,
    flights: Vec<Flight>,
    executed: BTreeMap<Request, u32>,
    withdrawal: u32,
    transfer: u32,
    asked: u8,
}

impl Sim {
    fn new() -> Self {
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

    fn next(&self) -> u64 {
        (self.w.net.state() & IDENTITY_NONCE_VALUE_FILTER) + 1
    }

    /// The nonces in flight that Platform would still take.
    fn open(&self) -> Vec<u64> {
        let state = self.w.net.state();
        (self.flights.iter().map(Flight::nonce))
            .filter(|n| takes(state, *n, id(ME)))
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
    fn disconnect(&mut self) {
        let nonce = self.next();
        let me = id(ME).to_string(Encoding::Base58);
        let record: ConnectRecord = serde_json::from_value(serde_json::json!({
            "request": "42", "app_id": me, "label": "App", "identity": me,
            "connection_id": null, "session_keys": [], "encryption_keys": [], "selection": [0],
            "funding_limit": 0, "expires_at_ms": 1, "state": "published", "created_ms": 1,
            "returns_to": null, "session_key_data": {}, "response_delivery": "delivered",
            "pending_disconnect": null,
            "last_conflict": {
                "transition_hash": "", "nonce": nonce, "observed_tip": nonce - 1,
                "observed_height": 1,
            },
        }))
        .unwrap();
        let f = &self.w.f;
        (f.engine.block_on(put_record(&f.s, f.wallet, record))).unwrap();
        self.flights.push(Flight::Disconnect(nonce));
    }

    /// The app starts again: nothing that was only in memory is left.
    fn restart(&mut self) {
        let f = &self.w.f;
        f.s.withdrawal_nonces.nonces.lock().unwrap().clear();
        f.s.withdrawal_nonces.key_changes.lock().unwrap().clear();
        f.s.platform.app_sign.clear_wallet(f.wallet);
    }

    /// The `n`th write in flight reaches Platform.
    fn execute(&mut self, n: usize) {
        let flight = self.flights.remove(n);
        let nonce = flight.nonce();
        if !takes(self.w.net.state(), nonce, id(ME)) {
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
/// nonce. Mutant: sign past the request.
#[test]
fn enabling_keys_leaves_no_withdrawal_behind() {
    let mut sim = Sim::new();
    let first = sim.next();
    sim.ask();
    assert_eq!(sim.enable(), Err("credits.move_pending"));
    assert_eq!(sim.withdraw(), Err("platform.broadcast_unknown"));
    sim.restart();
    assert_eq!(sim.enable(), Err("platform.timeout"));
    assert_eq!(sim.withdraw(), Err("platform.broadcast_unknown"));
    assert_eq!(sim.open(), [first; 4]);
    sim.execute(2);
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

/// Random orders of all of them, each write executing late, at any time or
/// never: a request executes once. Mutants: those above.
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
        // Withdrawals and a retired Disconnect are not mixed here yet.
        let withdraws = seed % 2 == 0;
        for _ in 0..60 {
            match draw(8) {
                0 | 1 => sim.ask(),
                2 if withdraws => {
                    let _ = sim.withdraw();
                }
                2 => sim.disconnect(),
                3 | 4 => {
                    let _ = sim.enable();
                }
                5 => sim.restart(),
                _ if sim.flights.is_empty() => {}
                _ => {
                    let n = draw(sim.flights.len());
                    sim.execute(n);
                }
            }
        }
        sim.execute_all();
        assert!(!sim.executed.is_empty(), "seed {seed} executed a request");
    }
}

/// Random orders of enabling keys, a key change an app asks for in DashPay Sign at
/// the next nonce or a later one, kept there and sent at any time, a retired
/// Disconnect and restarts, each write executing late, at any time or never.
/// Enabling adds no nonce beside a change of the same revision the session knows to
/// be open, and no more changes of a revision are charged than nonces were approved
/// for it. Mutant: sign before a later one.
#[test]
fn enabling_keys_adds_no_charge_in_any_order_of_writes() {
    type Nonces = BTreeMap<u64, BTreeSet<u64>>;
    for seed in 1..=8u64 {
        let mut sim = Sim::new();
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut draw = |n: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % n as u64) as usize
        };
        let mut kept: Option<HeldNonce> = None;
        // By revision: the nonces approved, those this session knows, the charges.
        let (mut approved, mut known) = (Nonces::new(), Nonces::new());
        let mut charged = BTreeMap::<u64, usize>::new();
        let mut execute = |sim: &mut Sim, n: usize, approved: &Nonces| {
            let revision = match &sim.flights[n] {
                Flight::Keys((_, _, revision, _)) => Some(*revision),
                _ => None,
            };
            let count = |sim: &Sim| (sim.w.f.net.charged).load(std::sync::atomic::Ordering::SeqCst);
            let before = count(sim);
            sim.execute(n);
            if let Some(revision) = revision
                && count(sim) > before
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
                        let state = sim.w.net.state();
                        let open = known.entry(*revision).or_default();
                        open.retain(|k| takes(state, *k, id(ME)));
                        let adds = !open.is_empty() && !open.contains(nonce);
                        assert!(!adds, "seed {seed}: {nonce} beside {open:?}");
                        open.insert(*nonce);
                        approved.entry(*revision).or_default().insert(*nonce);
                    }
                }
                2 | 3 if kept.is_none() => {
                    sim.asked += 1;
                    let revision = sim.w.f.net.revision(id(ME));
                    let change = HeldNonce {
                        transition_hash: [sim.asked; 32],
                        nonce: sim.next() + draw(3) as u64,
                        revision: Some(revision + 1),
                    };
                    let sign = &sim.w.f.s.platform.app_sign;
                    sign.keep(sim.w.f.wallet, id(ME), change);
                    approved.entry(revision).or_default().insert(change.nonce);
                    known.entry(revision).or_default().insert(change.nonce);
                    kept = Some(change);
                }
                4 => {
                    let Some(change) = kept.take() else { continue };
                    (sim.w.f.s.platform.app_sign).clear_wallet(sim.w.f.wallet);
                    let revision = change.revision.unwrap() - 1;
                    let sent = (id(ME), change.nonce, revision, Vec::new());
                    sim.flights.push(Flight::Keys(sent));
                    let last = sim.flights.len() - 1;
                    execute(&mut sim, last, &approved);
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
