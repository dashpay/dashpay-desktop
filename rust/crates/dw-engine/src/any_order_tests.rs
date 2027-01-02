//! Payments, blocks, locks and scans in an order drawn from a fixed seed. Once all has settled
//! the wallet has the coins and figures of a start from the same store, and on the way it never
//! offers a coin that something uses.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};

use super::other_coins_tests::Figures;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Move {
    Pay,
    PayWhole,
    /// Another payment of a coin of an open one is heard of, locked, in a block.
    Hear,
    Lock,
    /// An open payment of the wallet is locked.
    LockOwn,
    Mine,
    /// A payment of any coin that leaves the wallet nothing is in a block.
    Gone,
    /// Two to four blocks with such payments are read in one go, the last of them final.
    Behind,
    /// An open payment of the wallet is in a block.
    MineOwn,
    Abandon,
    SendAgain,
    ChainLock,
    /// The network replaces the last block, and goes on.
    Replace,
    Rescan,
    Block,
    /// The next block's mining reward is the wallet's.
    Reward,
    Start,
}

const MOVES: [Move; 26] = [
    Move::Pay,
    Move::Pay,
    Move::Pay,
    Move::PayWhole,
    Move::PayWhole,
    Move::PayWhole,
    Move::Hear,
    Move::Lock,
    Move::LockOwn,
    Move::Mine,
    Move::Mine,
    Move::Gone,
    Move::Behind,
    Move::Behind,
    Move::Behind,
    Move::MineOwn,
    Move::Abandon,
    Move::Abandon,
    Move::SendAgain,
    Move::ChainLock,
    Move::ChainLock,
    Move::Replace,
    Move::Rescan,
    Move::Block,
    Move::Reward,
    Move::Start,
];

struct Run {
    wallet: Wallet,
    rng: StdRng,
    txs: BTreeMap<Txid, Transaction>,
    /// The wallet's payments, with what was asked for.
    own: Vec<(Transaction, CoinSource, u64, bool)>,
    abandoned: BTreeSet<Txid>,
    /// The payments whose block was replaced: what they made is not counted in the open app.
    replaced: BTreeSet<Txid>,
    /// The payments sent again and then abandoned: their coins are held until a start, or until
    /// a final block has another payment of one of them.
    twice: BTreeSet<Txid>,
    /// How often a comparison met each exception.
    met: BTreeMap<&'static str, u32>,
    /// Mining rewards. Left out of what is paid with: a start does not know yet that they are.
    rewards: BTreeSet<Txid>,
    /// Those sent again, which key-wallet does not hold.
    again: BTreeSet<Txid>,
    /// Of those, the ones sent again since the last start: an abandon holds their coins.
    again_now: BTreeSet<Txid>,
    /// The other ones that the wallet has heard of, and those it has a lock of.
    heard: BTreeSet<Txid>,
    locked: BTreeSet<Txid>,
    /// The other ones known before the last start, and those for [`Self::replayed`].
    before_a_start: BTreeSet<Txid>,
    asked_again: BTreeSet<Txid>,
    /// Coins of abandoned payments that the comparison leaves out for now.
    early: BTreeSet<OutPoint>,
    /// What the wallet showed after each step.
    shown: Vec<String>,
    final_to: u32,
    /// Several blocks in one go are not always final.
    also_not_final: bool,
    done: Vec<String>,
}

impl Run {
    fn new(seed: u64) -> Self {
        let wallet = Wallet::new();
        let txs = BTreeMap::from([(wallet.funded.txid(), wallet.funded.clone())]);
        Self {
            final_to: 0,
            also_not_final: seed > 24,
            rng: StdRng::seed_from_u64(seed),
            txs,
            own: Vec::new(),
            abandoned: BTreeSet::new(),
            replaced: BTreeSet::new(),
            twice: BTreeSet::new(),
            met: BTreeMap::new(),
            rewards: BTreeSet::new(),
            again: BTreeSet::new(),
            again_now: BTreeSet::new(),
            heard: BTreeSet::new(),
            locked: BTreeSet::new(),
            before_a_start: BTreeSet::new(),
            asked_again: BTreeSet::new(),
            early: BTreeSet::new(),
            shown: Vec::new(),
            done: Vec::new(),
            wallet,
        }
    }

    fn mined(&self) -> BTreeSet<Txid> {
        let mined = self.wallet.mined.borrow();
        mined.iter().map(|(_, tx)| tx.txid()).collect()
    }

    /// The payments that can still go through: no other one of their coins is in a block or
    /// locked, and neither is what made their coins lost.
    fn open(&self) -> Vec<Transaction> {
        let mined = self.mined();
        let taken: BTreeMap<OutPoint, Txid> = (self.txs.values())
            .filter(|tx| mined.contains(&tx.txid()) || self.locked.contains(&tx.txid()))
            .flat_map(|tx| tx.input.iter().map(move |i| (i.previous_output, tx.txid())))
            .collect();
        let goes = |tx: &Transaction| {
            (tx.input.iter())
                .all(|i| (taken.get(&i.previous_output)).is_none_or(|by| *by == tx.txid()))
        };
        let known = |txid: &Txid| {
            self.heard.contains(txid) || self.own.iter().any(|(tx, ..)| tx.txid() == *txid)
        };
        (self.txs.values())
            .filter(|tx| known(&tx.txid()) && !mined.contains(&tx.txid()))
            .filter(|tx| {
                let mut todo = vec![tx.txid()];
                while let Some(txid) = todo.pop() {
                    let Some(tx) = self.txs.get(&txid) else {
                        continue;
                    };
                    if mined.contains(&txid) || txid == self.wallet.funded.txid() {
                        continue;
                    }
                    if self.abandoned.contains(&txid) || !goes(tx) {
                        return false;
                    }
                    todo.extend(tx.input.iter().map(|i| i.previous_output.txid));
                }
                true
            })
            .cloned()
            .collect()
    }

    /// The coins that something uses now. One that lost a coin to another is forgotten, and
    /// stays so when the block of that is replaced.
    fn used(&self) -> BTreeSet<OutPoint> {
        let mined = self.mined();
        let in_blocks = self.txs.values().filter(|tx| mined.contains(&tx.txid()));
        let own = |tx: &Transaction| self.own.iter().any(|(own, ..)| own.txid() == tx.txid());
        let open = (self.open().into_iter()).filter(|tx| !own(tx) || self.wallet.row(tx).is_some());
        (in_blocks.cloned().chain(open))
            .flat_map(|tx| tx.input.into_iter().map(|i| i.previous_output))
            .collect()
    }

    /// The coins held for a payment that was sent again and then abandoned.
    fn held_again(&self) -> BTreeSet<OutPoint> {
        let mined = self.wallet.mined.borrow();
        let final_ones = mined.iter().filter(|(at, _)| *at <= self.final_to);
        let taken: BTreeSet<OutPoint> = final_ones
            .flat_map(|(_, tx)| tx.input.iter().map(|i| i.previous_output))
            .collect();
        (self.twice.iter())
            .map(|txid| &self.txs[txid].input)
            .filter(|input| !input.iter().any(|i| taken.contains(&i.previous_output)))
            .flatten()
            .map(|i| i.previous_output)
            .collect()
    }

    fn free(&self) -> Vec<OutPoint> {
        let session = self.wallet.session();
        let coins = (self.wallet.engine).block_on(free(session, self.wallet.id));
        let coins: BTreeSet<OutPoint> = coins.into_iter().collect();
        (coins.into_iter())
            .filter(|coin| self.value(coin).is_some_and(|value| value > COIN / 8))
            .filter(|coin| !self.rewards.contains(&coin.txid))
            .collect()
    }

    fn value(&self, coin: &OutPoint) -> Option<u64> {
        let tx = self.txs.get(&coin.txid)?;
        Some(tx.output[coin.vout as usize].value)
    }

    fn pays(&mut self, whole: bool) -> bool {
        let mut coins = self.free();
        coins.shuffle(&mut self.rng);
        coins.truncate(self.rng.gen_range(1..=2));
        if coins.is_empty() {
            return false;
        }
        let value: u64 = coins.iter().filter_map(|coin| self.value(coin)).sum();
        let amount = if whole { value } else { value / 2 };
        let source = CoinSource::Outpoints(coins);
        self.sends(source, amount, whole);
        true
    }

    fn sends(&mut self, source: CoinSource, amount: u64, whole: bool) {
        let (sent, seen) = (self.wallet).send(source.clone(), amount, whole, Handed::Over, None);
        sent.unwrap();
        let tx = seen[0].0.clone();
        let (engine, session) = (&self.wallet.engine, self.wallet.session());
        match self.abandoned.remove(&tx.txid()) {
            true => {
                relay(engine, &session, self.wallet.id, &tx);
                self.again.insert(tx.txid());
                self.again_now.insert(tx.txid());
            }
            false => mempool(engine, &session, self.wallet.id, &tx),
        }
        self.txs.insert(tx.txid(), tx.clone());
        self.own.retain(|(own, ..)| own.txid() != tx.txid());
        self.own.push((tx, source, amount, whole));
    }

    /// Another payment of a coin of an open one of the wallet.
    fn another(&mut self) -> Option<Transaction> {
        let open: BTreeSet<Txid> = self.open().iter().map(|tx| tx.txid()).collect();
        let heard: Vec<Transaction> = (self.heard.iter())
            .filter(|txid| open.contains(*txid))
            .map(|txid| self.txs[txid].clone())
            .collect();
        if let Some(tx) = heard.choose(&mut self.rng)
            && self.rng.gen_bool(0.7)
        {
            return Some(tx.clone());
        }
        let mined = self.mined();
        let coins: Vec<OutPoint> = (self.own.iter())
            .filter(|(tx, ..)| open.contains(&tx.txid()) && !self.locked.contains(&tx.txid()))
            .flat_map(|(tx, ..)| tx.input.iter().map(|i| i.previous_output))
            .filter(|coin| coin.txid == self.wallet.funded.txid() || mined.contains(&coin.txid))
            .collect();
        let coin = *coins.choose(&mut self.rng)?;
        let (engine, session, id) = (&self.wallet.engine, self.wallet.session(), self.wallet.id);
        let out = self.txs[&coin.txid].output[coin.vout as usize].clone();
        let owner =
            dashcore::Address::from_script(&out.script_pubkey, dashcore::Network::Regtest).unwrap();
        let change = fresh_address(engine, &session, id).script_pubkey();
        let half = out.value / 2;
        let tx = super::super::spend_of(
            coin,
            vec![(super::super::elsewhere(), half), (change, half - 1_000)],
        );
        let tx = super::super::signed_by_wallet(engine, &session, id, &owner, tx);
        self.txs.insert(tx.txid(), tx.clone());
        Some(tx)
    }

    /// A payment that leaves the wallet nothing, of a coin that is in a block and that no block
    /// spends.
    fn gone(&mut self) -> Option<Transaction> {
        let locked: BTreeSet<OutPoint> = (self.txs.values())
            .filter(|tx| self.locked.contains(&tx.txid()))
            .flat_map(|tx| tx.input.iter().map(|i| i.previous_output))
            .collect();
        let coins: Vec<OutPoint> = (self.in_blocks().into_iter())
            .filter(|coin| !locked.contains(coin) && !self.rewards.contains(&coin.txid))
            .collect();
        let coin = *coins.choose(&mut self.rng)?;
        let out = self.txs[&coin.txid].output[coin.vout as usize].clone();
        let owner =
            dashcore::Address::from_script(&out.script_pubkey, dashcore::Network::Regtest).unwrap();
        let outputs = vec![(super::super::elsewhere(), out.value - 1_000)];
        let tx = super::super::spend_of(coin, outputs);
        let (engine, session) = (&self.wallet.engine, self.wallet.session());
        let tx = super::super::signed_by_wallet(engine, &session, self.wallet.id, &owner, tx);
        self.txs.insert(tx.txid(), tx.clone());
        Some(tx)
    }

    /// The wallet's coins by the blocks alone.
    fn in_blocks(&self) -> BTreeSet<OutPoint> {
        let scripts = own_scripts(&self.wallet.engine, &self.wallet.session(), self.wallet.id);
        let mined = self.mined();
        let in_blocks = || {
            (self.txs.iter())
                .filter(|(txid, _)| **txid == self.wallet.funded.txid() || mined.contains(*txid))
        };
        let spent: BTreeSet<OutPoint> = in_blocks()
            .flat_map(|(_, tx)| tx.input.iter().map(|i| i.previous_output))
            .collect();
        (in_blocks())
            .flat_map(|(txid, tx)| {
                (tx.output.iter().enumerate())
                    .filter(|(_, out)| scripts.contains(&out.script_pubkey))
                    .map(|(n, _)| OutPoint::new(*txid, n as u32))
            })
            .filter(|coin| !spent.contains(coin))
            .collect()
    }

    fn mine(&mut self, tx: &Transaction) {
        self.wallet.in_the_next_block(tx);
        self.wallet.scan();
    }

    /// Whether `step` can be made now.
    fn makes(&mut self, step: Move) -> bool {
        let (session, id) = (self.wallet.session(), self.wallet.id);
        match step {
            Move::Pay | Move::PayWhole => return self.pays(step == Move::PayWhole),
            Move::Hear | Move::Lock | Move::Mine => {
                let Some(tx) = self.another() else {
                    return false;
                };
                match step {
                    Move::Mine => self.mine(&tx),
                    // One that left its block may not be the wallet's any more.
                    _ => relay(&self.wallet.engine, &session, id, &tx),
                }
                if step == Move::Lock && self.wallet.row(&tx).is_some() {
                    self.wallet.hear_a_lock(&tx);
                    self.locked.insert(tx.txid());
                }
                self.heard.insert(tx.txid());
            }
            Move::Gone => {
                let Some(tx) = self.gone() else { return false };
                self.mine(&tx);
                self.heard.insert(tx.txid());
            }
            Move::Behind => {
                for _ in 0..self.rng.gen_range(2..=4) {
                    let tx = match self.rng.gen_bool(0.5) {
                        true => self.another(),
                        false => self.gone(),
                    };
                    let Some(tx) = tx else { continue };
                    self.wallet.in_the_next_block(&tx);
                    self.heard.insert(tx.txid());
                }
                let is_final = !self.also_not_final || self.rng.gen_bool(0.5);
                self.wallet.reads_in_one_go(is_final);
                if is_final {
                    self.final_to = self.wallet.tip.get();
                }
            }
            Move::LockOwn | Move::MineOwn => {
                let mined = self.mined();
                let ready = |tx: &Transaction| {
                    (tx.input.iter()).all(|i| {
                        let made = i.previous_output.txid;
                        made == self.wallet.funded.txid() || mined.contains(&made)
                    })
                };
                let own: Vec<Transaction> = (self.open().into_iter())
                    .filter(|tx| !self.heard.contains(&tx.txid()) && ready(tx))
                    .collect();
                let Some(tx) = own.choose(&mut self.rng).cloned() else {
                    return false;
                };
                if step == Move::LockOwn {
                    self.wallet.hear_a_lock(&tx);
                    self.locked.insert(tx.txid());
                } else {
                    self.mine(&tx);
                }
            }
            Move::Abandon => {
                let mined = self.mined();
                let own: Vec<Transaction> = (self.own.iter())
                    .map(|(tx, ..)| tx.clone())
                    .filter(|tx| !mined.contains(&tx.txid()))
                    .filter(|tx| !self.abandoned.contains(&tx.txid()))
                    .filter(|tx| self.wallet.row(tx) == Some(Unconfirmed))
                    .filter(|tx| self.wallet.can_abandon(tx))
                    .collect();
                let Some(tx) = own.choose(&mut self.rng).cloned() else {
                    return false;
                };
                if !self.again.contains(&tx.txid()) {
                    wait_stored(&session, id, &[tx.txid()]);
                }
                abandon(&self.wallet.engine, &session, id, tx.txid());
                self.asked_again.append(&mut self.before_a_start.clone());
                let mut gone = vec![tx.txid()];
                while let Some(txid) = gone.pop() {
                    let stands = |made: &Txid| {
                        *made == self.wallet.funded.txid()
                            || mined.contains(made)
                            || self.locked.contains(made)
                    };
                    let early = (self.txs[&txid].input.iter())
                        .map(|i| i.previous_output)
                        .filter(|coin| !stands(&coin.txid));
                    self.early.extend(early);
                    if self.again_now.contains(&txid) {
                        self.twice.insert(txid);
                    }
                    let built_on = self.own.iter().filter(|(tx, ..)| {
                        (tx.input.iter()).any(|i| i.previous_output.txid == txid)
                    });
                    gone.extend(built_on.map(|(tx, ..)| tx.txid()));
                    self.abandoned.insert(txid);
                }
            }
            Move::SendAgain => {
                let free: BTreeSet<OutPoint> = self.free().into_iter().collect();
                let again: Vec<_> = (self.own.iter())
                    .filter(|(tx, _, _, whole)| *whole && self.abandoned.contains(&tx.txid()))
                    .filter(|(tx, ..)| tx.input.iter().all(|i| free.contains(&i.previous_output)))
                    .cloned()
                    .collect();
                let Some((_, source, amount, whole)) = again.choose(&mut self.rng).cloned() else {
                    return false;
                };
                self.sends(source, amount, whole);
            }
            Move::ChainLock => {
                self.wallet.chain_locked();
                self.final_to = self.wallet.tip.get();
            }
            Move::Replace => {
                let tip = self.wallet.tip.get();
                let last = self.wallet.mined.borrow().last().map(|(at, _)| *at);
                if last != Some(tip) || self.final_to == tip {
                    return false;
                }
                let last = self.wallet.mined.borrow().last().map(|(_, tx)| tx.txid());
                self.replaced.extend(last);
                self.wallet.replaces_the_last_block();
                self.wallet.tip.set(tip + 1);
                self.wallet.scan();
                // It takes a few until the store counts as up to date again.
                for _ in 0..4 {
                    self.wallet.settled();
                    self.wallet.tip.set(self.wallet.tip.get() + 1);
                    self.wallet.scan();
                }
            }
            Move::Rescan => {
                let s = Arc::clone(&session);
                let rescan = session.on_runtime(async move {
                    s.start_rescan(vec![id], FUNDED_AT, |_| FUNDED_AT).await
                });
                self.wallet.engine.block_on(rescan).unwrap();
                self.asked_again.append(&mut self.before_a_start.clone());
                self.wallet.scan();
            }
            Move::Block => {
                self.wallet.tip.set(self.wallet.tip.get() + 1);
                self.wallet.scan();
            }
            Move::Reward => {
                let to = fresh_address(&self.wallet.engine, &session, id);
                let mut tx = funding(9, std::slice::from_ref(&to), COIN);
                tx.input[0].previous_output = OutPoint::null();
                tx.lock_time = self.wallet.tip.get();
                self.txs.insert(tx.txid(), tx.clone());
                self.rewards.insert(tx.txid());
                self.mine(&tx);
            }
            Move::Start => {
                self.twice.clear();
                let mined = self.mined();
                let stands = |t: &Txid| mined.contains(t) || self.locked.contains(t);
                self.again_now.retain(stands);
                self.replaced.clear();
                self.before_a_start.extend(&self.heard);
                drop(session);
                self.wallet.restart();
            }
        }
        true
    }

    /// Makes `step` while another thread reads what the wallet offers.
    fn goes(&mut self, step: Move) -> bool {
        if step == Move::Start {
            return self.makes(step);
        }
        let (session, id) = (self.wallet.session(), self.wallet.id);
        let out = |run: &Self| {
            let mut out = run.used();
            out.append(&mut run.held_again());
            out
        };
        let runtime = session.rt.clone();
        let done = Arc::new(AtomicBool::new(false));
        let reads = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let mut offered = BTreeSet::new();
                while !done.load(Ordering::SeqCst) {
                    offered.extend(runtime.block_on(free(Arc::clone(&session), id)));
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                offered
            })
        };
        let before = out(self);
        let made = self.makes(step);
        self.wallet.settled();
        done.store(true, Ordering::SeqCst);
        let offered = reads.join().unwrap();
        let forgotten = self.replayed(false);
        let used: Vec<OutPoint> = (before.intersection(&out(self)))
            .filter(|coin| offered.contains(*coin) && !forgotten.contains(*coin))
            .copied()
            .collect();
        assert!(
            used.is_empty(),
            "{:?}, then {step:?}: {used:?} were offered though used\n{}",
            self.done,
            self.told()
        );
        made
    }

    /// Each payment, and what the wallet showed after each step, for a failure's message.
    fn told(&self) -> String {
        let (mined, open) = (self.mined(), self.open());
        let mut told = String::new();
        for (txid, tx) in &self.txs {
            let own = self.own.iter().any(|(own, ..)| own.txid() == *txid);
            let coins: Vec<String> = (tx.input.iter())
                .map(|i| i.previous_output.to_string())
                .collect();
            told += &format!(
                "{txid} own {own} mined {} open {} abandoned {} heard {} locked {} spends {coins:?}\n",
                mined.contains(txid),
                open.iter().any(|tx| tx.txid() == *txid),
                self.abandoned.contains(txid),
                self.heard.contains(txid),
                self.locked.contains(txid),
            );
        }
        for line in &self.shown {
            told += &format!("{line}\n");
        }
        told
    }

    /// The wallet as a start from its store has it now.
    fn started(&self) -> (Figures, u64) {
        let dir = tempfile::tempdir().unwrap();
        copied(
            &self.wallet._dir.path().join("data"),
            &dir.path().join("data"),
        );
        let (engine, session) = super::super::scanned_block_tests::opened_again(dir.path());
        let started = Wallet {
            _dir: dir,
            engine,
            session: RefCell::new(Some(session)),
            id: self.wallet.id,
            coins: self.wallet.coins,
            funded: self.wallet.funded.clone(),
            tip: self.wallet.tip.clone(),
            mined: self.wallet.mined.clone(),
        };
        started.scan();
        (started.figures(), self.ripe_rewards(&started))
    }

    /// The mining rewards in blocks of the chain that `wallet` takes for ordinary coins.
    fn ripe_rewards(&self, wallet: &Wallet) -> u64 {
        (self.rewards.intersection(&self.mined()))
            .map(|txid| OutPoint::new(*txid, 0))
            .filter_map(|coin| wallet.held(coin))
            .filter(|utxo| !utxo.is_coinbase)
            .map(|utxo| utxo.value())
            .sum()
    }

    /// The coins of payments that can't go through and that the wallet still lists: they keep
    /// them until they are abandoned.
    fn kept(&self) -> BTreeSet<OutPoint> {
        let open: BTreeSet<Txid> = self.open().iter().map(|tx| tx.txid()).collect();
        let mined = self.mined();
        (self.own.iter())
            .filter(|(tx, ..)| !open.contains(&tx.txid()) && !mined.contains(&tx.txid()))
            .filter(|(tx, ..)| self.wallet.row(tx) == Some(Unconfirmed))
            .flat_map(|(tx, ..)| tx.input.iter().map(|i| i.previous_output))
            .collect()
    }

    /// Coins of other payments on their way that the comparison leaves out for now.
    fn replayed(&self, listed: bool) -> BTreeSet<OutPoint> {
        (self.open().iter())
            .filter(|tx| self.asked_again.contains(&tx.txid()))
            .filter(|tx| self.wallet.row(tx).is_some() == listed)
            .flat_map(|tx| tx.input.iter().map(|i| i.previous_output))
            .collect()
    }

    /// Whether the block of `txid`, or of what it is built on, was replaced.
    fn was_replaced(&self, txid: Txid) -> bool {
        let mut todo = vec![txid];
        while let Some(txid) = todo.pop() {
            if self.replaced.contains(&txid) {
                return true;
            }
            let inputs = (self.txs.get(&txid).into_iter()).flat_map(|tx| &tx.input);
            todo.extend(inputs.map(|i| i.previous_output.txid));
        }
        false
    }

    /// The open wallet has the coins and amounts of a start, which shows the change of an open
    /// payment as withheld. The exceptions, each counted:
    /// - What a payment made whose block was replaced, and what is built on it, which a start
    ///   alone has, as withheld.
    /// - [`Self::held_again`], which a start alone has.
    /// - [`Self::kept`], which neither has.
    /// - Mining rewards: compared with what a start should show.
    /// - [`Self::replayed`] and [`Self::early`], which are left out for now.
    /// - A coin waits for the next blocks while the store doesn't count as up to date.
    fn compare(&mut self) {
        let waits = |wallet: &Wallet| {
            wallet.settled();
            (wallet.session().hub.returned_coins(&wallet.id)).is_some_and(|w| !w.coins.is_empty())
                && !wallet.is_stored()
        };
        let blocks = (0..4).find(|_| {
            let waits = waits(&self.wallet);
            if waits {
                self.wallet.tip.set(self.wallet.tip.get() + 1);
                self.wallet.scan();
            }
            !waits
        });
        match blocks {
            Some(0) => {}
            Some(_) => *self.met.entry("waited for the next blocks").or_default() += 1,
            None => panic!(
                "{:?}: the store is not up to date\n{}",
                self.done,
                self.told()
            ),
        }
        let (mut live, (mut started, unknown)) = (self.wallet.figures(), self.started());
        self.shown.push(format!(
            "{}: open {} withheld {} most {}, a start {} withheld {} most {}",
            self.done.last().unwrap(),
            live.total,
            live.withheld,
            live.most,
            started.total,
            started.withheld,
            started.most
        ));
        let mined = self.mined();
        let mut met = Vec::new();
        let mut listed_met = false;
        let mut left_out = BTreeSet::new();
        let unmined =
            |coin: &OutPoint| coin.txid != self.wallet.funded.txid() && !mined.contains(&coin.txid);
        let mut leave_out = |figures: &mut Figures, why, out: &dyn Fn(&OutPoint) -> bool| {
            let coins: Vec<OutPoint> = figures.coins.iter().copied().filter(out).collect();
            for coin in coins {
                figures.coins.remove(&coin);
                left_out.insert(coin);
                let value = self.value(&coin).unwrap();
                match unmined(&coin) && !self.locked.contains(&coin.txid) {
                    true => figures.withheld -= value,
                    false => {
                        figures.total -= value;
                        figures.most -= value;
                    }
                }
                met.push(why);
            }
        };
        let (listed, forgotten) = (self.replayed(true), self.replayed(false));
        for figures in [&mut live, &mut started] {
            let counted: Vec<OutPoint> = figures.coins.intersection(&listed).copied().collect();
            for coin in counted {
                figures.coins.remove(&coin);
                figures.total -= self.value(&coin).unwrap();
                listed_met = true;
            }
            leave_out(figures, "another payment on its way, not listed", &|coin| {
                forgotten.contains(coin)
            });
        }
        let lacks = started.coins.clone();
        leave_out(&mut live, "an abandoned payment's coin", &|coin| {
            self.early.contains(coin) && mined.contains(&coin.txid) && !lacks.contains(coin)
        });
        let has = live.coins.clone();
        leave_out(&mut started, "its block replaced", &|coin| {
            !has.contains(coin) && !mined.contains(&coin.txid) && self.was_replaced(coin.txid)
        });
        let (has, held) = (live.coins.clone(), self.held_again());
        leave_out(&mut started, "held again", &|coin| {
            held.contains(coin) && !has.contains(coin)
        });
        // What the blocks leave the wallet and no open payment uses, it has, and nothing more.
        let used = self.used();
        let kept = self.kept();
        if self.in_blocks().iter().any(|coin| kept.contains(coin)) {
            met.push("still listed");
        }
        let blocks: BTreeSet<OutPoint> = self.in_blocks().difference(&used).copied().collect();
        for (figures, held) in [(&live, &held), (&started, &BTreeSet::new())] {
            let has: BTreeSet<OutPoint> = (figures.coins.iter().copied())
                .filter(|coin| coin.txid == self.wallet.funded.txid() || mined.contains(&coin.txid))
                .collect();
            let lacks: Vec<&OutPoint> = (blocks.difference(&has))
                .filter(|coin| !held.contains(*coin) && !left_out.contains(*coin))
                .filter(|coin| !kept.contains(*coin))
                .collect();
            let value: u64 = has.iter().filter_map(|coin| self.value(coin)).sum();
            assert!(
                has.is_subset(&blocks) && lacks.is_empty() && figures.total >= value,
                "{:?}: blocks {blocks:?}\n{live:?}\n{started:?}\n{}",
                self.done,
                self.told()
            );
        }
        // The change of an open payment is free in the open app and withheld after a start:
        // nothing else is, neither in the total nor in what can be sent.
        let change: u64 = (live.coins.iter())
            .filter(|coin| !mined.contains(&coin.txid))
            .filter_map(|coin| self.value(coin))
            .sum();
        // None of the rewards can be sent yet. A start should know that.
        let most = live.most - self.ripe_rewards(&self.wallet);
        let most_at_a_start = started.most - unknown;
        for (open, start) in [(live.total, started.total), (most, most_at_a_start)] {
            assert!(
                (start..=start + change).contains(&open),
                "{:?}:\n{live:?}\n{started:?}\n{}",
                self.done,
                self.told()
            );
        }
        let sums = |f: &Figures| (f.coins.clone(), f.total + f.withheld, f.held);
        assert_eq!(
            sums(&live),
            sums(&started),
            "{:?}:\n{live:?}\n{started:?}\n{}",
            self.done,
            self.told()
        );
        if listed_met {
            met.push("another payment on its way");
        }
        met.sort_unstable();
        met.dedup();
        for why in met {
            *self.met.entry(why).or_default() += 1;
        }
    }
}

/// [`dw_testutil::copy_dir`], once no file is being written: one that is has a name of its own
/// until it is whole.
fn copied(from: &std::path::Path, to: &std::path::Path) {
    fn written(dir: &std::path::Path) -> bool {
        (std::fs::read_dir(dir).unwrap().flatten()).any(|entry| {
            entry.file_name().to_string_lossy().contains(".tmp-")
                || entry.path().is_dir() && written(&entry.path())
        })
    }
    eventually("no file is being written", || !written(from));
    dw_testutil::copy_dir(from, to);
}

async fn free(session: Arc<NetworkSession>, id: WalletId) -> std::collections::HashSet<OutPoint> {
    let Ok(fence) = session.coin_fence(id).await else {
        return Default::default();
    };
    // As every payment reads them: none is offered during a replay.
    let coins = (session.replay_guarded(id, session.fenced_coins(&fence))).await;
    coins.map_or_else(|_| Default::default(), |coins| coins.free_outpoints())
}

fn in_any_order(seed: u64) {
    let mut run = Run::new(seed);
    for _ in 0..20 {
        let step = loop {
            let step = *MOVES.choose(&mut run.rng).unwrap();
            if run.goes(step) {
                break step;
            }
        };
        run.done.push(format!("{step:?}"));
        run.compare();
    }
    println!("{:?}, exceptions met {:?}", run.done, run.met);
}

macro_rules! seeds {
    ($($name:ident: $seed:expr;)*) => {
        $(#[test]
        fn $name() {
            in_any_order($seed);
        })*
    };
}

seeds! {
    the_coins_are_right_in_any_order_1: 1;
    the_coins_are_right_in_any_order_2: 2;
    the_coins_are_right_in_any_order_3: 3;
    the_coins_are_right_in_any_order_4: 4;
    the_coins_are_right_in_any_order_5: 5;
    the_coins_are_right_in_any_order_6: 6;
    the_coins_are_right_in_any_order_7: 7;
    the_coins_are_right_in_any_order_8: 8;
    the_coins_are_right_in_any_order_9: 9;
    the_coins_are_right_in_any_order_10: 10;
    the_coins_are_right_in_any_order_11: 11;
    the_coins_are_right_in_any_order_12: 12;
    the_coins_are_right_in_any_order_13: 13;
    the_coins_are_right_in_any_order_14: 14;
    the_coins_are_right_in_any_order_15: 15;
    the_coins_are_right_in_any_order_16: 16;
    the_coins_are_right_in_any_order_17: 17;
    the_coins_are_right_in_any_order_18: 18;
    the_coins_are_right_in_any_order_19: 19;
    the_coins_are_right_in_any_order_20: 20;
    the_coins_are_right_in_any_order_21: 21;
    the_coins_are_right_in_any_order_22: 22;
    the_coins_are_right_in_any_order_23: 23;
    the_coins_are_right_in_any_order_24: 24;
    the_coins_are_right_in_any_order_25: 25;
    the_coins_are_right_in_any_order_26: 26;
    the_coins_are_right_in_any_order_27: 27;
    the_coins_are_right_in_any_order_28: 28;
    the_coins_are_right_in_any_order_29: 29;
    the_coins_are_right_in_any_order_30: 30;
    the_coins_are_right_in_any_order_31: 31;
    the_coins_are_right_in_any_order_32: 32;
}
