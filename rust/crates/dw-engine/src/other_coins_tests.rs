//! The coins of payments that don't go through: at every step the open wallet counts and offers
//! what it does after a start at that point.

use super::super::own_spend_balance_tests::listed_coins;
use super::super::own_spend_disk_tests::{change_of, rival};
use super::*;

pub(super) const DENOM: u64 = dw_coinjoin::denoms::DENOMINATIONS[1];

/// The payment.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Paid {
    /// Two coins with change.
    Change,
    /// Two whole coins.
    Whole,
    /// Two denominations of the CoinJoin account.
    CoinJoin,
    /// As [`Self::Whole`], abandoned and sent again.
    SentAgain,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Out,
    /// A payment of its change and the third coin is out.
    Third,
    /// The app is opened again.
    Started,
    /// The other payment of its first coin is heard of.
    Heard,
    Locked,
    Mined,
    ChainLocked,
    /// In a block that has its ChainLock already, as after a time offline.
    MinedLocked,
    AnotherBlock,
    Replaced,
    MinedAgain,
}

#[derive(Debug, PartialEq)]
pub(super) struct Figures {
    pub(super) total: u64,
    confirmed: u64,
    unconfirmed: u64,
    pub(super) withheld: u64,
    pub(super) held: (u64, u32),
    pub(super) most: u64,
    pub(super) coins: std::collections::BTreeSet<OutPoint>,
}

impl Wallet {
    /// What the wallet's events started is done, and it waits for no coin, or no longer.
    pub(super) fn settled(&self) {
        let session = self.session();
        let (mut before, mut same) = (None, 0);
        // Half a second without news: it waits for something else.
        for _ in 0..400 {
            if same == 50 {
                break;
            }
            super::super::own_spend_balance_tests::reconciles_done(&self.engine, &session);
            session.hub.settle_rereads();
            let replay = session.live().unwrap().replay;
            self.engine.block_on(replay.settled());
            session.hub.settle_rereads();
            let behind = synced(&self.engine, &session, self.id) < self.tip.get();
            let held = (session.hub.history).read_wallet(&self.id, |h| h.rescan_holds.clone());
            let waits = session.hub.returned_coins(&self.id).map(|r| r.coins);
            if behind {
                self.scan();
            } else if held.is_empty() && waits.is_none() {
                break;
            }
            let now = Some((behind, held, waits));
            same = if now == before { same + 1 } else { 0 };
            before = now;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    pub(super) fn figures(&self) -> Figures {
        let session = self.session();
        self.settled();
        let b = balances(&session, self.id);
        let most = session.max_spendable(self.id, CoinSource::Any, FeeMode::PerKb(1_000));
        Figures {
            total: b.total,
            confirmed: b.confirmed,
            unconfirmed: b.unconfirmed,
            withheld: b.withheld,
            held: (b.held_unfinished, b.held_unvalued),
            most: self.engine.block_on(most).unwrap_or_default(),
            coins: listed_coins(&self.engine, &session, self.id),
        }
    }

    /// The next block has `tx`, and its ChainLock is known before the wallet reads it, as
    /// after a time offline.
    fn mined_under_its_chain_lock(&self, tx: &Transaction) {
        let session = self.session();
        self.in_the_next_block(tx);
        let height = self.tip.get();
        let block = super::super::block_with(self.block(height));
        let chain: Vec<_> = (FUNDED_AT..=height)
            .map(|h| (h, super::super::block_with(self.block(h)).block_hash()))
            .collect();
        header_chain(&session, &chain);
        super::super::deliver(&self.engine, &session, self.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.apply_chain_lock(dashcore::ChainLock {
                    block_height: height,
                    block_hash: block.block_hash(),
                    signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
                });
                let all: Vec<_> = wm.list_wallets().into_iter().copied().collect();
                for id in all {
                    wm.process_block_for_wallets(
                        &block,
                        block.block_hash(),
                        height,
                        &std::collections::BTreeSet::from([id]),
                    )
                    .await;
                    wm.update_wallet_synced_height(&id, height);
                }
            })
        });
        super::super::own_spend_balance_tests::reconciled(&self.engine, &session, self.id);
    }

    /// A Rescan from the wallet's birth hands it every block once more.
    pub(super) fn scan_again(&self) {
        let session = self.session();
        for height in FUNDED_AT..=self.tip.get() {
            mined(&self.engine, &session, self.id, height, self.block(height));
        }
        session.hub.settle_rereads();
    }

    /// The abandoned payment's scan is over, and the client that still sent it has stopped.
    fn holds_nothing(&self) {
        let hub = Arc::clone(&self.session().hub);
        eventually("nothing is held", || {
            hub.rescan_held(&self.id).is_empty() && hub.returned_coins(&self.id).is_none()
        });
    }

    fn out(&self, source: CoinSource, amount: u64, whole: bool) -> Transaction {
        self.out_again(source, amount, whole, false)
    }

    pub(super) fn out_again(
        &self,
        source: CoinSource,
        amount: u64,
        whole: bool,
        again: bool,
    ) -> Transaction {
        let (sent, seen) = self.send(source, amount, whole, Handed::Over, None);
        sent.unwrap();
        let tx = seen[0].0.clone();
        match again {
            // The wallet knows it already, and a peer has it.
            true => relay(&self.engine, &self.session(), self.id, &tx),
            false => mempool(&self.engine, &self.session(), self.id, &tx),
        }
        tx
    }
}

/// Goes `steps`, and reads the figures there and after a start.
fn at(kind: Paid, steps: &[Step]) -> (Figures, Figures, u64, Vec<String>) {
    let wallet = match kind {
        Paid::CoinJoin => {
            let wallet = found_now(DENOM, coinjoin_address);
            wallet.restart();
            wallet
        }
        _ => Wallet::new(),
    };
    let value = wallet.funded.output[0].value;
    let two = match kind {
        Paid::CoinJoin => CoinSource::Any,
        _ => CoinSource::Outpoints(wallet.coins[..2].to_vec()),
    };
    let (amount, whole) = match kind {
        Paid::Change => (COIN + COIN / 2, false),
        Paid::CoinJoin => (2 * DENOM, true),
        _ => (2 * COIN, true),
    };
    if kind == Paid::SentAgain {
        wallet.abandoned(two.clone(), amount, whole, None);
        wallet.restart();
    }
    let paid = wallet.out_again(two, amount, whole, kind == Paid::SentAgain);
    let taken = paid.input[0].previous_output.vout;
    let other = rival(
        &wallet.engine,
        &wallet.session(),
        wallet.id,
        &wallet.funded,
        taken,
    );
    let mut txs = vec![
        ("the payment", paid.clone()),
        ("the other one", other.clone()),
    ];
    for step in steps {
        let session = wallet.session();
        match step {
            Step::Out => {}
            Step::Started => {
                drop(session);
                wallet.restart();
            }
            Step::Third => {
                let change = change_of(&paid, &own_scripts(&wallet.engine, &session, wallet.id));
                let source = CoinSource::Outpoints(vec![change, wallet.coins[2]]);
                txs.push(("the third", wallet.out(source, COIN + COIN / 4, false)));
            }
            Step::Heard => mempool(&wallet.engine, &session, wallet.id, &other),
            Step::Locked => wallet.hear_a_lock(&other),
            Step::Mined | Step::MinedAgain => {
                wallet.in_the_next_block(&other);
                wallet.scan();
            }
            Step::ChainLocked => {
                super::super::own_spend_balance_tests::reconciled(
                    &wallet.engine,
                    &session,
                    wallet.id,
                );
                wallet.chain_locked();
            }
            Step::MinedLocked => wallet.mined_under_its_chain_lock(&other),
            Step::AnotherBlock => {
                wallet.tip.set(wallet.tip.get() + 1);
                wallet.scan();
            }
            Step::Replaced => {
                wallet.replaces_the_last_block();
                wallet.tip.set(wallet.tip.get() + 2);
                wallet.scan();
            }
        }
    }
    if steps.contains(&Step::Replaced) {
        wallet.until_stored();
    }
    let live = wallet.figures();
    let listed = |when: &str| {
        (txs.iter())
            .map(|(name, tx)| format!("{when}: {name} {:?}", wallet.row(tx)))
            .collect::<Vec<_>>()
    };
    let mut rows = listed("open");
    wallet.restart();
    let started = wallet.figures();
    rows.extend(listed("a start"));
    (live, started, 2 * value, rows)
}

/// At every step of `steps`.
fn as_after_a_start(kind: Paid, steps: &[Step]) {
    let mut wrong = Vec::new();
    for n in 1..=steps.len() {
        let (live, started, others, rows) = at(kind, &steps[..n]);
        // The change of an open payment is free in the open app and withheld after a start. So
        // is that of one out of its block, which the open app doesn't count.
        let same = match steps[n - 1] {
            Step::Out | Step::Started | Step::Third | Step::Heard => {
                live.total + live.withheld == started.total + started.withheld
                    && live.coins == started.coins
            }
            Step::Replaced => live.total == others && started.total == others,
            _ => live == started && live.total == others + COIN / 2 - 1_000,
        };
        if !same {
            wrong.push(format!(
                "{:?}:\n  open {live:?}\n  a start {started:?}\n  {rows:?}",
                steps[n - 1]
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{kind:?}: not as after a start:\n{}",
        wrong.join("\n")
    );
}

macro_rules! cases {
    ($($name:ident: $kind:ident, [$($step:ident),*];)*) => {
        $(#[test]
        fn $name() {
            as_after_a_start(Paid::$kind, &[$(Step::$step),*]);
        })*
    };
}

cases! {
    the_other_coins_of_a_payment_with_change: Change, [Out, Heard, Mined, ChainLocked, AnotherBlock];
    the_other_coins_of_a_payment: Whole, [Out, Mined, ChainLocked, AnotherBlock];
    the_other_coins_of_a_payment_of_mixed_coins: CoinJoin, [Out, Mined, ChainLocked, AnotherBlock];
    the_other_coins_of_a_payment_with_change_after_a_start: Change, [Out, Started, Mined, ChainLocked, AnotherBlock];
    the_other_coins_of_two_payments_after_a_start: Change, [Out, Third, Started, Mined, ChainLocked];
    the_other_coins_of_a_payment_with_change_in_a_final_block: Change, [Out, MinedLocked, AnotherBlock];
    the_other_coins_of_two_payments: Change, [Out, Third, Heard, Mined, ChainLocked, AnotherBlock];
    the_other_coins_of_a_payment_once_another_is_locked: Change, [Out, Heard, Locked, Mined, ChainLocked];
    the_other_coins_of_a_payment_when_a_block_is_replaced: Change, [Out, Mined, Replaced, MinedAgain, ChainLocked];
    the_other_coins_of_two_payments_when_a_block_is_replaced: Change, [Out, Third, Mined, Replaced, MinedAgain];
}

/// The CoinJoin account's receive address `n`.
pub(super) fn coinjoin_address(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    n: u32,
) -> dashcore::Address {
    use key_wallet::account::AccountType;
    use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
    let manager = session.manager().unwrap();
    let wm = manager.wallet_manager_arc();
    let wm = engine.block_on(wm.read());
    let core = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
    let account = (core
        .accounts
        .funds_account(&AccountType::CoinJoin { index: 0 }))
    .unwrap();
    let pools = account.managed_account_type().address_pools();
    pools[0].address_at_index(n).unwrap()
}

/// A wallet that found its coins of `value` in this session.
pub(super) fn found_now(
    value: u64,
    address: impl Fn(&Engine, &Arc<NetworkSession>, WalletId, u32) -> dashcore::Address,
) -> Wallet {
    let (dir, engine, session, id) = engine_wallet();
    let to = [0, 1, 2].map(|n| address(&engine, &session, id, n));
    let funded = funding(7, &to, value);
    let wallet = Wallet {
        _dir: dir,
        engine,
        session: RefCell::new(Some(session)),
        id,
        coins: [0, 1, 2].map(|n| OutPoint::new(funded.txid(), n)),
        funded,
        tip: Cell::new(TIP),
        mined: RefCell::default(),
    };
    wallet.scan();
    wallet
}

/// When the wallet found the coins.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Found {
    Now,
    /// Before its start.
    Before,
    /// As [`Self::Before`], and again by a Rescan since.
    ByARescan,
}

/// The coins' block is `locked`.
fn abandoned_as_after_a_start(found: Found, locked: bool, change: bool) {
    let wallet = match found {
        Found::Before | Found::ByARescan => Wallet::new(),
        Found::Now => found_now(COIN, |engine, session, id, _| {
            fresh_address(engine, session, id)
        }),
    };
    if locked {
        wallet.chain_locked();
    }
    if found == Found::ByARescan {
        wallet.scan_again();
    }
    let two = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    let paid = match change {
        true => wallet.out(two, COIN + COIN / 2, false),
        false => wallet.out(two, 2 * COIN, true),
    };
    wait_stored(&wallet.session(), wallet.id, &[paid.txid()]);
    abandon(&wallet.engine, &wallet.session(), wallet.id, paid.txid());
    wallet.scan();
    wallet.holds_nothing();
    let mut live = vec![wallet.figures()];
    wallet.tip.set(wallet.tip.get() + 1);
    wallet.scan();
    wallet.chain_locked();
    live.push(wallet.figures());
    wallet.scan_again();
    live.push(wallet.figures());
    wallet.restart();
    let started = wallet.figures();
    assert_eq!(started.total, 3 * COIN);
    for (when, live) in ["scanned", "a block later", "scanned again"]
        .iter()
        .zip(live)
    {
        assert_eq!(live, started, "{when}");
    }
}

macro_rules! abandons {
    ($($name:ident: $found:ident, $locked:expr, $change:expr;)*) => {
        $(#[test]
        fn $name() {
            abandoned_as_after_a_start(Found::$found, $locked, $change);
        })*
    };
}

abandons! {
    an_abandoned_payment_of_coins_found_now_gives_them_back: Now, true, false;
    an_abandoned_payment_with_change_of_coins_found_now_gives_them_back: Now, true, true;
    an_abandoned_payment_of_coins_found_now_without_a_chain_lock_gives_them_back: Now, false, false;
    an_abandoned_payment_of_older_coins_gives_them_back: Before, true, false;
    an_abandoned_payment_of_coins_a_rescan_found_gives_them_back: ByARescan, true, false;
}

/// The payment is abandoned once the other one is in a block.
fn abandoned_then(kind: Paid, final_now: bool, locked: bool, started: bool) {
    let wallet = Wallet::new();
    let two = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    if kind == Paid::SentAgain {
        wallet.abandoned(two.clone(), 2 * COIN, true, None);
        wallet.restart();
    }
    let paid = match kind {
        Paid::Change => wallet.out(two, COIN + COIN / 2, false),
        _ => wallet.out_again(two, 2 * COIN, true, kind == Paid::SentAgain),
    };
    if kind != Paid::SentAgain {
        wait_stored(&wallet.session(), wallet.id, &[paid.txid()]);
        wallet.restart();
    }
    if final_now {
        wallet.chain_locked();
        wallet.scan_again();
    }
    let other = rival(
        &wallet.engine,
        &wallet.session(),
        wallet.id,
        &wallet.funded,
        0,
    );
    if kind == Paid::Change {
        wallet.mined_under_its_chain_lock(&other);
    } else {
        wallet.in_the_next_block(&other);
        wallet.scan();
        if locked {
            wallet.chain_locked();
        }
    }
    let case = format!(
        "{kind:?}, final now {final_now}, the other locked {locked}, started since {started}"
    );
    if started {
        wallet.restart();
    }
    let session = wallet.session();
    let (s, id, txid) = (Arc::clone(&session), wallet.id, paid.txid());
    let pressed = wallet.engine.block_on(session.on_runtime(async move {
        let manager = s.manager()?;
        s.abandon_inner(&manager, id, txid).await
    }));
    drop(session);
    wallet.scan();
    wallet.tip.set(wallet.tip.get() + 1);
    wallet.scan();
    wallet.chain_locked();
    wallet.holds_nothing();
    let live = wallet.figures();
    wallet.restart();
    let opened = wallet.figures();
    let right = 2 * COIN + COIN / 2 - 1_000;
    assert!(pressed.is_ok(), "{case}: {pressed:?}");
    assert_eq!(live, opened, "{case}");
    assert_eq!(live.total, right, "{case}");
}

macro_rules! presses {
    ($($name:ident: $kind:ident, $now:expr, $locked:expr, $started:expr;)*) => {
        $(#[test]
        fn $name() {
            abandoned_then(Paid::$kind, $now, $locked, $started);
        })*
    };
}

presses! {
    an_abandon_gives_the_other_coins_back: Whole, false, true, false;
    an_abandon_before_the_chain_lock_gives_the_other_coins_back: Whole, false, false, false;
    an_abandon_after_a_start_gives_the_other_coins_back: Whole, false, true, true;
    an_abandon_gives_the_other_coins_back_that_are_final: Whole, true, true, false;
    an_abandon_gives_the_other_coins_back_with_change: Change, false, true, false;
    an_abandon_after_a_start_gives_the_other_coins_back_with_change: Change, false, true, true;
    an_abandon_gives_the_other_coins_back_that_are_final_with_change: Change, true, true, false;
    an_abandon_after_it_was_sent_again_gives_the_other_coins_back: SentAgain, false, true, false;
    an_abandon_before_the_chain_lock_after_it_was_sent_again_gives_the_other_coins_back: SentAgain, false, false, false;
    an_abandon_after_a_start_after_it_was_sent_again_gives_the_other_coins_back: SentAgain, false, true, true;
    an_abandon_after_it_was_sent_again_gives_the_other_coins_back_that_are_final: SentAgain, true, true, false;
}
