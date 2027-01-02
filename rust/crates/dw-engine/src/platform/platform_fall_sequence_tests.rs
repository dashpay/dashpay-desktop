//! Random sequences of what can happen at a wallet's Platform addresses, on a
//! chain kept here and read by [`observe`]: payments, moves that are answered,
//! lost, late or failed, or settled by reads that did not verify, "Add from Dash wallet", another device with the same
//! phrase, nodes behind, restarts, version 1.0.3 before, or between. No more is
//! listed than arrived, the balances end as the chain's, and a payment after
//! everything is settled is listed whole.

use super::*;

const UNIT: u64 = 1_000_000;
/// The least fee, which the plans and a fund's estimate assume, and what a plan
/// keeps for it.
const FEE: u64 = UNIT / 25;
const KEPT: u64 = 3 * FEE;
/// The blocks whose proofs are recent enough to be read.
const RECENT: u64 = 5;

/// The sequences to run: `DW_FALL_SEQUENCES` of them, and then also how many
/// payments were not listed whole, by cause.
fn sequences() -> (u64, bool) {
    let asked = std::env::var("DW_FALL_SEQUENCES").ok();
    let asked = asked.and_then(|n| n.parse().ok());
    (asked.unwrap_or(600), asked.is_some())
}

/// Payments by how they were listed and why.
type Counts = BTreeMap<String, u64>;

/// What is listed of an address, by whether it is gone.
type Listed = BTreeMap<(String, bool), u64>;

/// SplitMix64: the same sequences everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize].clone()
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.next().is_multiple_of(n)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Arrives,
    Read,
    Move,
    Lands,
    Block,
    OtherDevice,
    Fund,
    FundLands,
    FundEnds,
    Reopen,
    OtherVersion,
    Wait,
}

const EVENTS: [Event; 14] = [
    Event::Arrives,
    Event::Arrives,
    Event::Read,
    Event::Read,
    Event::Move,
    Event::Lands,
    Event::Block,
    Event::OtherDevice,
    Event::Fund,
    Event::FundLands,
    Event::FundEnds,
    Event::Reopen,
    Event::OtherVersion,
    Event::Wait,
];

/// A transition sent, and the fee it will take.
#[derive(Debug, Clone)]
struct Sent {
    id: String,
    inputs: Vec<MoveInput>,
    fee: u64,
    fails: bool,
}

/// An "Add from Dash wallet" on the chain and in the session.
#[derive(Debug)]
struct Adding {
    txid: String,
    address: String,
    adds: u64,
    was: u64,
    held: bool,
    /// The height it landed at.
    landed: Option<u64>,
}

struct Wallet {
    random: Random,
    store: Store,
    addresses: Vec<String>,
    chain: BTreeMap<String, (u32, u64)>,
    blocks: Vec<Seen>,
    /// No read is older, by height: the session's SDK refuses it.
    oldest: u64,
    newest_read: u64,
    moves: Vec<MoveRecord>,
    funds: Vec<FundRecord>,
    adding: Vec<Adding>,
    sent: Vec<Sent>,
    /// The moves on the chain, as a payment to a contact's document shows.
    done: BTreeSet<String>,
    /// Payments: height, address, credits.
    arrived: Vec<(u64, String, u64)>,
    elsewhere: BTreeMap<String, u64>,
    /// What 1.0.3 listed beyond what arrived, which stays listed; what it recorded
    /// or read a fund to have added less than it did; and a fund it spent on a read
    /// from before it landed. Also what a fund whose outcome was lost added above
    /// its estimate, all of which was read while it was open; and one no larger
    /// than its fee, over a day old, a payment a node behind it showed was taken
    /// for. Nothing shows these later.
    beyond: BTreeMap<String, u64>,
    /// Falls it spent that its read did not show, which are then listed as gone.
    lost: BTreeMap<String, u64>,
    /// Payments not listed yet that a fund or a fall at the address took.
    taken: BTreeMap<String, u64>,
    /// 1.0.3 runs now, and whether it may run at all and has.
    earlier: bool,
    versions: bool,
    ran_earlier: bool,
    log: Vec<String>,
    /// Payments not compared yet, as `arrived`'s indices, and the count of those
    /// listed whole, and of those short or without a row, by cause.
    open: BTreeSet<usize>,
    counts: Counts,
}

impl Wallet {
    fn new(seed: u64, db: &Arc<dw_appdb::AppDb>) -> Self {
        let mut random = Random(seed);
        let addresses: Vec<String> = match random.one_in(2) {
            true => vec!["a".into()],
            false => vec!["a".into(), "b".into()],
        };
        let store = Store {
            appdb: Arc::clone(db),
            scope: format!("sequence-{seed}"),
            applied: FundsApplied::default(),
        };
        db.set_setting(
            &store.scope,
            crate::platform::bringup::CREATED_HERE_KEY,
            Some("1"),
        )
        .unwrap();
        let versions = random.one_in(3);
        let earlier = versions && !random.one_in(3);
        let mut w = Self {
            random,
            earlier,
            versions,
            ran_earlier: earlier,
            store,
            chain: (addresses.iter().cloned())
                .map(|a| (a, (1, 10 * UNIT)))
                .collect(),
            addresses,
            blocks: Vec::new(),
            oldest: 0,
            newest_read: 0,
            moves: Vec::new(),
            funds: Vec::new(),
            adding: Vec::new(),
            sent: Vec::new(),
            done: BTreeSet::new(),
            arrived: Vec::new(),
            elsewhere: BTreeMap::new(),
            beyond: BTreeMap::new(),
            taken: BTreeMap::new(),
            lost: BTreeMap::new(),
            log: Vec::new(),
            open: BTreeSet::new(),
            counts: Counts::new(),
        };
        w.block();
        for a in w.addresses.clone() {
            w.arrived.push((w.height(), a, 10 * UNIT));
        }
        w.open = (0..w.arrived.len()).collect();
        w
    }

    fn height(&self) -> u64 {
        self.blocks.last().unwrap().height
    }

    fn block(&mut self) {
        let height = self.blocks.len() as u64 + 100;
        let at = (self.chain.iter())
            .map(|(a, s)| (a.clone(), Some(*s)))
            .collect();
        self.blocks.push(Seen {
            height,
            at,
            strict: true,
        });
    }

    fn arrives(&mut self, address: &str, credits: u64) {
        self.chain.get_mut(address).unwrap().1 += credits;
        self.block();
        self.open.insert(self.arrived.len());
        self.arrived
            .push((self.height(), address.to_owned(), credits));
    }

    /// The transition executes, if its nonces are next and its inputs hold it.
    fn executes(&mut self, sent: &Sent) -> bool {
        let takes = |i: &MoveInput| {
            (if sent.fails { 0 } else { i.credits }) + if i.fee_source { sent.fee } else { 0 }
        };
        let can = (sent.inputs.iter()).all(|i| {
            let (nonce, credits) = self.chain[&i.address];
            nonce + 1 == i.nonce && credits >= takes(i).max(i.credits)
        });
        if can {
            for i in &sent.inputs {
                let there = self.chain.get_mut(&i.address).unwrap();
                *there = (i.nonce, there.1 - takes(i));
            }
            self.done.insert(sent.id.clone());
            self.block();
        }
        can
    }

    async fn listed(&self) -> Listed {
        let rows: Vec<(String, PlatformActivity)> = self.store.all(ROW_PREFIX).await.unwrap();
        let mut sums = BTreeMap::new();
        for (_, row) in rows {
            let gone = row.kind == PlatformActivityKind::Outgoing;
            *sums.entry((row.address.unwrap(), gone)).or_default() += row.credits;
        }
        sums
    }

    fn arrived_by(&self, address: &str, height: u64) -> u64 {
        (self.arrived.iter())
            .filter(|(h, a, _)| *h <= height && a == address)
            .map(|(_, _, credits)| credits)
            .sum()
    }

    /// The documents read with `seen`: one not there is known only beside balances
    /// that verified.
    fn documents(&self, seen: &Seen) -> Documents {
        (self.moves.iter())
            .map(|m| (m.id.clone(), self.done.contains(&m.id)))
            .filter(|(_, there)| *there || seen.strict)
            .collect()
    }

    /// Settles the moves as the version that runs does: 1.0.3 marks none.
    fn settle(&mut self, seen: &Seen) {
        let (before, docs) = (self.moves.clone(), self.documents(seen));
        settle_with(&mut self.moves, seen, &Exits::new());
        settle_payouts(&mut self.moves, seen, &docs);
        for (m, was) in self.moves.iter_mut().zip(before).filter(|_| self.earlier) {
            (m.rule, m.answered) = (was.rule, was.answered);
        }
    }

    /// 1.0.3's `observe`, with no payment from Shielded.
    async fn earlier_read(&mut self, seen: &Seen, held_funds: BTreeSet<String>) {
        self.settle(seen);
        let baseline = self.store.baseline().await.unwrap();
        if baseline.as_ref().is_some_and(|b| seen.height < b.height) {
            return;
        }
        let pending = |m: &&MoveRecord| {
            m.state == PlatformActivityState::Pending || (m.holds() && m.reached(seen))
        };
        let held = (self.moves.iter().filter(pending))
            .flat_map(|m| m.inputs.iter().map(|i| i.address.clone()))
            .chain(held_funds)
            .collect();
        let mut unseen: BTreeMap<String, u64> = BTreeMap::new();
        for input in self.moves.iter().flat_map(|m| &m.inputs) {
            *unseen.entry(input.address.clone()).or_default() += input.unseen;
        }
        let mut arriving: BTreeMap<String, u64> = BTreeMap::new();
        let mut expecting: BTreeMap<String, u64> = BTreeMap::new();
        for fund in &self.funds {
            *arriving.entry(fund.address.clone()).or_default() += fund.unseen;
            *expecting.entry(fund.address.clone()).or_default() += fund.expects();
        }
        let expected = expecting.clone();
        let (found, next) = changes(
            baseline.as_ref().map(|b| &b.balances),
            &seen.balances(),
            &held,
            &mut unseen,
            &mut arriving,
            &mut expecting,
            (unix_now(), seen.height),
        );
        let mut took: BTreeMap<String, u64> = (expected.into_iter())
            .map(|(a, e)| (a.clone(), e - expecting[&a]))
            .collect();
        for fund in self.funds.iter_mut().filter(|f| f.expects() > 0) {
            let left = took.get_mut(&fund.address).unwrap();
            let n = fund.expects().min(*left);
            fund.absorbed += n;
            *left -= n;
        }
        for m in &mut self.moves {
            let shown = m.reached(seen);
            for input in &mut m.inputs {
                if unseen.get(&input.address) == Some(&0) {
                    if !shown {
                        *self.lost.entry(input.address.clone()).or_default() += input.unseen;
                    }
                    input.unseen = 0;
                }
            }
        }
        for fund in &mut self.funds {
            if arriving.get(&fund.address) == Some(&0) && fund.unseen > 0 {
                fund.unseen = 0;
                let of = |f: &&Adding| f.txid == fund.txid;
                let add = self.adding.iter().find(of).unwrap();
                *self.beyond.entry(fund.address.clone()).or_default() += match add.landed {
                    Some(at) if at <= seen.height && !fund.estimated => 0,
                    Some(at) if at <= seen.height => add.adds.saturating_sub(fund.credits),
                    _ => add.adds,
                };
            }
        }
        let mut writes = Vec::new();
        for row in found {
            let address = row.address.as_deref().unwrap();
            let key = format!("{ROW_PREFIX}{:020}/{:020}/{address}", row.at, seen.height);
            writes.push((key, Some(json(&row).unwrap())));
        }
        if baseline.is_none_or(|b| b.height != seen.height || b.balances != next) {
            let next = Baseline {
                height: seen.height,
                balances: next,
                falls_read: false,
            };
            writes.push((BASELINE_KEY.to_owned(), Some(json(&next).unwrap())));
        }
        self.store.commit(writes).await.unwrap();
    }

    async fn read(&mut self, seen: Seen) -> Result<(), String> {
        self.oldest = self.oldest.max(seen.height);
        self.newest_read = self.newest_read.max(seen.height);
        let before = (self.moves.clone(), self.funds.clone(), self.listed().await);
        let held = (self.adding.iter().filter(|f| f.held))
            .map(|f| f.address.clone())
            .collect();
        if self.earlier {
            self.earlier_read(&seen, held).await;
        } else {
            let docs = self.documents(&seen);
            observe(
                &self.store,
                (&mut self.moves, &mut self.funds, &mut []),
                held,
                (&seen, &Exits::new(), &docs),
                false,
            )
            .await
            .unwrap();
        }
        // After a day, a node behind an add no larger than its fee can still have
        // another payment taken for it.
        for (f, was) in self.adding.iter().zip(&before.1) {
            let fund = self.funds.iter().find(|r| r.txid == f.txid).unwrap();
            let aged = unix_now().saturating_sub(fund.at) >= FUND_WAIT_SECS;
            let off = (fund.duffs * CREDITS_PER_DUFF).saturating_sub(fund.credits);
            let early = f.landed.is_none_or(|at| at > seen.height);
            if aged && off >= fund.credits && early && was.unseen > 0 && fund.unseen == 0 {
                *self.beyond.entry(f.address.clone()).or_default() += f.adds;
            }
        }
        let listed = self.listed().await;
        let by = if self.earlier { "1.0.3 read" } else { "read" };
        self.log.push(format!("{by} {seen:?}: {listed:?}"));
        let sum = |a: &String, gone| listed.get(&(a.clone(), gone)).copied().unwrap_or(0);
        for a in &self.addresses {
            let (received, arrived) = (sum(a, false), self.arrived_by(a, self.newest_read));
            let beyond = received.saturating_sub(arrived);
            let allowed = self.beyond.entry(a.clone()).or_default();
            if self.earlier {
                *allowed = beyond.max(*allowed);
            }
            if beyond > *allowed {
                return Err(format!("{a}: {received} listed, {arrived} arrived"));
            }
            // A payment no larger than a move's fee can be taken for a part of it.
            let from = |s: &&Sent| s.inputs.iter().any(|i| i.address == *a);
            let fees: u64 = (self.sent.iter().filter(from))
                .map(|s| s.fee.max(KEPT))
                .sum();
            let of = |map: &BTreeMap<String, u64>| map.get(a).copied().unwrap_or(0);
            let gone = of(&self.elsewhere) + of(&self.lost) + fees;
            if sum(a, true) > gone {
                return Err(format!("{a}: {} listed as gone", sum(a, true)));
            }
        }
        self.count(&seen, &before, &listed).await
    }

    /// Counts the payments to each address this read compared.
    async fn count(
        &mut self,
        seen: &Seen,
        (moves, funds, was): &(Vec<MoveRecord>, Vec<FundRecord>, Listed),
        listed: &Listed,
    ) -> Result<(), String> {
        let baseline = self.store.baseline().await.unwrap().unwrap();
        for a in &self.addresses {
            if !seen.at.contains_key(a)
                || baseline.height != seen.height
                || baseline.balances.get(a).copied() != seen.credits(a).filter(|c| *c > 0)
            {
                continue;
            }
            let here: Vec<usize> = (self.open.iter().copied())
                .filter(|&i| self.arrived[i].1 == *a && self.arrived[i].0 <= seen.height)
                .collect();
            let arrived: u64 = here.iter().map(|&i| self.arrived[i].2).sum();
            let key = (a.clone(), false);
            let rows = (listed.get(&key).copied().unwrap_or(0))
                .saturating_sub(was.get(&key).copied().unwrap_or(0));
            let unread = |m: &MoveRecord| {
                m.state == PlatformActivityState::Pending
                    || m.holds()
                    || m.inputs.iter().any(|i| i.address == *a && i.unseen > 0)
            };
            // What a fund took for its own is listed once its outcome is known and
            // its landing shown, and what a move not read yet took once it is read.
            let taken = self.taken.entry(a.clone()).or_default();
            let beyond = self.beyond.get(a).copied().unwrap_or(0);
            if rows > arrived + *taken + beyond && !self.earlier {
                return Err(format!("{a}: {rows} listed now, {arrived} arrived"));
            }
            let undecided = |f: &Adding| {
                let pending = |r: &FundRecord| r.state == PlatformActivityState::Pending;
                f.landed.is_none_or(|at| at > seen.height)
                    || (self.funds.iter()).any(|r| r.txid == f.txid && pending(r))
            };
            let later = (self.moves.iter())
                .any(|m| unread(m) && m.inputs.iter().any(|i| i.address == *a))
                || (self.adding.iter()).any(|f| f.address == *a && undecided(f));
            *taken = match later {
                true => (*taken + arrived).saturating_sub(rows),
                false => 0,
            };
            let used = self.elsewhere.contains_key(a)
                || funds.iter().any(|f| f.address == *a)
                || (moves.iter().flat_map(|m| &m.inputs)).any(|i| i.address == *a);
            if rows < arrived && !used {
                return Err(format!("{a}: {rows} listed now of {arrived} arrived"));
            }
            let read: Vec<&MoveRecord> = (self.moves.iter())
                .filter(|m| m.inputs.iter().any(|i| i.address == *a) && !unread(m))
                .filter(|m| moves.iter().find(|w| w.id == m.id).is_some_and(unread))
                .collect();
            let cause = if rows >= arrived {
                "listed whole"
            } else if read.iter().any(|m| m.fee_taken.is_none() && !m.answered) {
                "nothing proves what a move took"
            } else if self.elsewhere.contains_key(a) {
                "another device spent from it"
            } else if read.iter().any(|m| m.fee_taken.is_none()) {
                "a move's fee is not proved"
            } else if funds.iter().any(|f| f.address == *a) {
                "an Add's rise or estimate"
            } else if !read.is_empty() {
                "a move's fee took it"
            } else {
                "a move not read yet took it"
            };
            let how = match rows {
                _ if rows >= arrived => "",
                0 => ", no row",
                _ => ", smaller",
            };
            *self.counts.entry(format!("{cause}{how}")).or_default() += here.len() as u64;
            here.iter().for_each(|i| {
                self.open.remove(i);
            });
        }
        Ok(())
    }

    /// What a node may answer now.
    fn answer(&mut self) -> Seen {
        let behind = self.random.pick(&[0, 0, 0, 0, 1, 2, 3, 4]);
        let seen = &self.blocks[(self.blocks.len() - 1).saturating_sub(behind)];
        let mut seen = match seen.height >= self.oldest {
            true => seen.clone(),
            false => self.blocks.last().unwrap().clone(),
        };
        seen.strict = self.versions || !self.random.one_in(3);
        // The read may lack an address, but none a move drew from.
        if !self.earlier && self.addresses.len() > 1 && self.random.one_in(10) {
            let lacks = self.random.pick(&self.addresses);
            if !(self.moves.iter().flat_map(|m| &m.inputs)).any(|i| i.address == lacks) {
                seen.at.remove(&lacks);
            }
        }
        seen
    }

    async fn moves(&mut self) -> Result<(), String> {
        let seen = self.blocks.last().unwrap().clone();
        self.read(seen.clone()).await?;
        if (self.moves.iter()).any(|m| m.state == PlatformActivityState::Pending) {
            return Ok(());
        }
        let mut m = match self.moves.iter().find(|m| m.holds()) {
            // Only its identical retry is signed beside it.
            Some(held) if !matches!(held.kind, MoveKind::Register | MoveKind::ToContact) => {
                MoveRecord {
                    inputs: (held.inputs.iter().cloned())
                        .map(|i| MoveInput {
                            before: seen.credits(&i.address).unwrap(),
                            ..i
                        })
                        .collect(),
                    seen_at: None,
                    ..held.clone()
                }
            }
            Some(_) => return Ok(()),
            None => {
                let mut from: Vec<&String> = (self.addresses.iter())
                    .filter(|a| seen.credits(a).unwrap() > UNIT + KEPT)
                    .collect();
                if from.len() > 1 && self.random.one_in(2) {
                    from = vec![self.random.pick(&from)];
                }
                if from.is_empty() {
                    return Ok(());
                }
                let mut kinds = vec![
                    MoveKind::ToCore,
                    MoveKind::ToCore,
                    MoveKind::Transfer,
                    MoveKind::Register,
                ];
                if !self.versions {
                    kinds.extend([MoveKind::ToContact; 2]);
                }
                let kind = self.random.pick(&kinds);
                let fee_from_output = kind == MoveKind::Transfer && self.random.one_in(2);
                let pays = self.random.pick(&from);
                let inputs: Vec<MoveInput> = (from.iter())
                    .map(|a| {
                        let (nonce, before) = seen.at[*a].unwrap();
                        let most = if fee_from_output {
                            before
                        } else {
                            before - KEPT
                        };
                        MoveInput {
                            address: (*a).clone(),
                            nonce: nonce + 1,
                            credits: self.random.pick(&[UNIT, before / 2, most]).min(most),
                            before,
                            fee_source: *a == pays && !fee_from_output,
                            unseen: 0,
                        }
                    })
                    .collect();
                let gives: u64 = inputs.iter().map(|i| i.credits).sum();
                MoveRecord {
                    kind,
                    inputs,
                    credits: gives + if fee_from_output { 0 } else { KEPT },
                    fee_credits: FEE,
                    fee_from_output,
                    ..record("", 0, &[])
                }
            }
        };
        m.id = format!("m{}", self.sent.len());
        m.at = unix_now();
        m.state = PlatformActivityState::Pending;
        m.answered = false;
        let sent = Sent {
            id: m.id.clone(),
            inputs: m.inputs.clone(),
            fee: self.random.pick(&[FEE / 2, FEE, FEE / 2, FEE, 4 * FEE]),
            fails: m.kind == MoveKind::Register && self.random.one_in(3),
        };
        self.sent.push(sent.clone());
        self.log.push(format!("move {m:?} as {sent:?}"));
        let first = m.inputs[0].address.clone();
        self.moves.push(m);
        // Answered; answered, a payment first; not answered; lost; the app closed
        // before its outcome is read.
        let how = self.random.pick(&[0, 0, 1, 2, 3, 4]);
        if how == 1 {
            let credits = self
                .random
                .pick(&[3 * UNIT, FEE / 2, 10 * UNIT, 2 * (UNIT - FEE)]);
            self.arrives(&first, credits);
        }
        let executed = how != 3 && self.executes(&sent);
        self.log.push(format!("outcome {how}, executed {executed}"));
        if how != 4 {
            let at = self.moves.len() - 1;
            self.moves[at].answered = how < 2 && executed && !sent.fails;
            let mut seen = self.blocks.last().unwrap().clone();
            seen.strict = self.versions || !self.random.one_in(3);
            self.oldest = self.oldest.max(seen.height);
            self.settle(&seen);
        }
        Ok(())
    }

    fn fund(&mut self) {
        if self.adding.len() >= 2 {
            return;
        }
        let address = self.random.pick(&self.addresses);
        let lock = self.random.pick(&[UNIT, 2 * UNIT, 5 * UNIT, 2 * FEE]);
        let n = self.adding.len() as u8 + 1;
        let mut fund = FundRecord::pending(numbered_lock(n, lock), address.clone(), lock - FEE);
        fund.armed = true;
        if lock > 2 * FEE && self.random.one_in(3) {
            fund.at -= FUND_WAIT_SECS;
        }
        self.adding.push(Adding {
            txid: fund.txid.clone(),
            was: self.chain[&address].1,
            address,
            adds: lock - self.random.pick(&[FEE / 2, FEE, FEE, FEE + FEE / 2]),
            held: true,
            landed: None,
        });
        self.log.push(format!("fund {:?}", self.adding.last()));
        self.funds.push(fund);
    }

    fn fund_lands(&mut self) {
        let mut waiting: Vec<&mut Adding> = self
            .adding
            .iter_mut()
            .filter(|f| f.landed.is_none())
            .collect();
        if !waiting.is_empty() {
            let f = waiting.swap_remove(self.random.next() as usize % waiting.len());
            f.landed = Some(self.blocks.last().unwrap().height + 1);
            self.chain.get_mut(&f.address).unwrap().1 += f.adds;
            self.log.push(format!("fund {} landed", f.txid));
            self.block();
        }
    }

    /// An apply ends: proved, its outcome lost, or not landed; or a fund whose
    /// outcome was lost is found landed, and counts as its estimate.
    fn fund_ends(&mut self) {
        let open = |f: &&mut Adding| {
            let of = |r: &&FundRecord| r.txid == f.txid;
            self.funds.iter().find(of).unwrap().state == PlatformActivityState::Pending
        };
        let mut open: Vec<&mut Adding> = self.adding.iter_mut().filter(open).collect();
        if open.is_empty() {
            return;
        }
        let f = open.swap_remove(self.random.next() as usize % open.len());
        let fund = self.funds.iter_mut().find(|r| r.txid == f.txid).unwrap();
        if f.landed.is_some() && f.held && !self.random.one_in(4) {
            let gained = self.chain[&f.address].1.saturating_sub(f.was);
            let lock = fund.duffs * CREDITS_PER_DUFF;
            let measured = self.random.pick(&[f.adds, gained.min(lock)]);
            if self.earlier {
                fund.complete(measured, false);
            } else {
                let (credits, estimated) = fund.credited(&self.moves, (measured, false));
                fund.complete(credits, estimated);
                let mut here = self.store.applied.lock().unwrap();
                here.entry(f.txid.clone()).or_default().proved = true;
            }
            self.oldest = self.oldest.max(self.blocks.last().unwrap().height);
        } else if f.landed.is_some() && !f.held {
            fund.complete(fund.credits, true);
        }
        let unrecorded = f.adds.saturating_sub(fund.credits);
        // One that took payments up to its estimate while open can't show more.
        if fund.estimated && fund.unseen == 0 {
            *self.beyond.entry(f.address.clone()).or_default() += unrecorded;
        }
        // Nor does a measure tell a fund's own from one a move and a payment of
        // about its cost left between the estimate and the lock.
        let measured = fund.state == PlatformActivityState::Done && !fund.estimated;
        let about = fund.credits >= (fund.duffs * CREDITS_PER_DUFF).saturating_sub(FEE);
        if measured && (self.earlier || about) {
            *self.beyond.entry(f.address.clone()).or_default() += unrecorded;
        }
        f.held = false;
        self.log.push(format!("fund ends {fund:?}"));
    }

    fn reopen(&mut self) {
        self.store.applied.lock().unwrap().clear();
        self.adding.iter_mut().for_each(|f| f.held = false);
        self.oldest = self.oldest_proof();
    }

    /// A proof older than half an hour is refused, also by a new session.
    fn oldest_proof(&self) -> u64 {
        (self.blocks.len() as u64).saturating_sub(RECENT) + 100
    }

    fn waits(&mut self) {
        for fund in self.store.applied.lock().unwrap().values_mut() {
            if let Some(first) = &mut fund.first {
                first.1 -= PROOF_WAIT_SECS;
            }
        }
        // Each second time a day goes by.
        if self.height().is_multiple_of(2) {
            (self.moves.iter_mut()).for_each(|m| m.at -= FUND_WAIT_SECS);
            (self.funds.iter_mut()).for_each(|f| f.at -= FUND_WAIT_SECS);
        }
        // None of the blocks so far is recent enough then.
        (0..RECENT).for_each(|_| self.block());
        self.oldest = self.oldest_proof();
    }

    async fn step(&mut self, event: Event) -> Result<(), String> {
        self.log.push(format!("{event:?}"));
        match event {
            Event::Arrives => {
                let address = self.random.pick(&self.addresses);
                let of = [3 * UNIT, UNIT, 5 * UNIT, FEE, FEE / 2, UNIT / 100];
                let credits = self.random.pick(&of);
                self.arrives(&address, credits);
            }
            Event::Read => {
                let seen = self.answer();
                self.read(seen).await?;
            }
            Event::Move => self.moves().await?,
            Event::Lands => {
                if !self.sent.is_empty() {
                    let sent = self.random.pick(&self.sent);
                    self.executes(&sent);
                }
            }
            Event::Block => self.block(),
            Event::OtherDevice => {
                let address = self.random.pick(&self.addresses);
                let spends = self.random.pick(&[UNIT / 2, 2 * UNIT]) + FEE;
                let there = self.chain.get_mut(&address).unwrap();
                if self.random.one_in(2) && there.1 > spends {
                    *there = (there.0 + 1, there.1 - spends);
                    *self.elsewhere.entry(address).or_default() += spends;
                    self.block();
                }
            }
            Event::Fund => self.fund(),
            Event::FundLands => {
                self.fund_lands();
                if self.random.one_in(2) {
                    self.fund_ends();
                }
            }
            Event::FundEnds => self.fund_ends(),
            Event::Reopen => {
                self.reopen();
                if self.random.one_in(2) {
                    let behind = self.blocks.iter().find(|s| s.height >= self.oldest);
                    self.read(behind.unwrap().clone()).await?;
                }
            }
            Event::OtherVersion => {
                if self.versions {
                    self.earlier = !self.earlier;
                    self.ran_earlier |= self.earlier;
                    self.reopen();
                }
            }
            Event::Wait => self.waits(),
        }
        Ok(())
    }

    /// What is still open ends: a move lands, or another device takes its nonce.
    fn settles(&mut self) {
        for sent in self.sent.clone() {
            self.executes(&sent);
        }
        for i in (self.moves.iter().filter(|m| m.holds())).flat_map(|m| &m.inputs) {
            let there = self.chain.get_mut(&i.address).unwrap();
            there.0 = there.0.max(i.nonce);
        }
        self.block();
        for _ in 0..self.adding.len() {
            self.fund_lands();
        }
        for f in &self.adding {
            let fund = self.funds.iter_mut().find(|r| r.txid == f.txid).unwrap();
            if fund.state == PlatformActivityState::Pending {
                fund.complete(f.adds, false);
            }
        }
    }

    /// Everything is settled and read: the balances are the chain's, and a
    /// payment now is listed whole. Not where a move stays undecided.
    async fn ends(&mut self) -> Result<bool, String> {
        self.earlier = false;
        self.reopen();
        self.settles();
        for _ in 0..3 {
            self.waits();
            self.read(self.blocks.last().unwrap().clone()).await?;
        }
        if self.moves.iter().any(MoveRecord::holds) {
            return Ok(false);
        }
        let baseline = self.store.baseline().await.unwrap().unwrap().balances;
        let chain = self.blocks.last().unwrap().balances();
        if baseline != chain {
            return Err(format!("balances {baseline:?}, on the chain {chain:?}"));
        }
        let before = self.listed().await;
        for a in &self.addresses {
            let listed = before.get(&(a.clone(), false)).copied().unwrap_or(0);
            let sum = match listed < self.arrived_by(a, self.height()) {
                true => "addresses with less listed than arrived at the end",
                false => "addresses with all listed at the end",
            };
            *self.counts.entry(sum.into()).or_default() += 1;
        }
        for a in self.addresses.clone() {
            self.arrives(&a, 3 * UNIT);
        }
        self.read(self.blocks.last().unwrap().clone()).await?;
        let after = self.listed().await;
        for a in &self.addresses {
            let key = (a.clone(), false);
            let later = after.get(&key).unwrap_or(&0) - before.get(&key).unwrap_or(&0);
            // An Add 1.0.3 read beside a fall may be left for this to fill.
            let whole = !self.ran_earlier || self.funds.is_empty();
            if later > 3 * UNIT || (whole && later < 3 * UNIT) {
                return Err(format!("{a}: {later} of a later payment listed"));
            }
        }
        Ok(true)
    }
}

/// Runs the sequence of `seed`: whether all was settled at its end, and its
/// counts, or what was wrong.
async fn run(seed: u64, db: &Arc<dw_appdb::AppDb>) -> Result<(bool, Counts), String> {
    let mut w = Wallet::new(seed, db);
    let mut result = Ok(());
    for _ in 0..16 {
        let event = w.random.pick(&EVENTS);
        result = w.step(event).await;
        if result.is_err() {
            break;
        }
    }
    let result = match result {
        Ok(()) => w.ends().await,
        Err(e) => Err(e),
    };
    let settled = result.map_err(|e| format!("sequence {seed}: {e}\n{}", w.log.join("\n")))?;
    let unread = w.open.len() as u64;
    *w.counts.entry("not read at the end".into()).or_default() += unread;
    Ok((settled, w.counts))
}

#[test]
fn no_sequence_lists_more_than_arrived() {
    const THREADS: u64 = 4;
    let (sequences, counted) = sequences();
    let mine = move |thread: u64| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let seeds: Vec<u64> = (1..=sequences).filter(|s| s % THREADS == thread).collect();
            let mut results = Vec::new();
            for chunk in seeds.chunks(200) {
                let db = Arc::new(dw_appdb::AppDb::open_in_memory().unwrap());
                for &seed in chunk {
                    results.push(run(seed, &db).await);
                }
            }
            results
        })
    };
    let threads: Vec<_> = (0..THREADS)
        .map(|thread| std::thread::spawn(move || mine(thread)))
        .collect();
    let results = threads.into_iter().flat_map(|t| t.join().unwrap());
    let (mut settled, mut counts, mut wrong) = (0, Counts::new(), Vec::new());
    for result in results {
        match result {
            Ok((all, found)) => {
                settled += u64::from(all);
                for (cause, n) in found {
                    *counts.entry(cause).or_default() += n;
                }
            }
            Err(e) => wrong.push(e),
        }
    }
    wrong.sort_by_key(String::len);
    let all: Vec<&str> = wrong.iter().filter_map(|e| e.lines().next()).collect();
    let shortest = wrong
        .iter()
        .take(if counted { usize::MAX } else { 4 })
        .cloned()
        .collect::<Vec<_>>()
        .join("\n\n");
    assert!(wrong.is_empty(), "{all:#?}\n{shortest}");
    assert!(
        settled * 3 > sequences * 2,
        "{settled} of {sequences} settled"
    );
    if counted {
        println!("{sequences} sequences, {settled} settled at the end: {counts:#?}");
    }
}
