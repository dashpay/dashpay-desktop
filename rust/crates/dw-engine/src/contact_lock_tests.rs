//! A contact who waits for a payment without a known outcome is free again once
//! another payment of its coin is final (`platform/payment_locks.rs`).

use dpp::platform_value::string_encoding::Encoding;
use key_wallet::bip32;

use super::super::held_sends_tests::Unlisted;
use super::super::own_spend_disk_tests::{
    add_contact_account, add_contact_account_of, contact_address,
};
use super::abandoned_payment_tests::{ARRIVED, OPEN, new};
use super::*;
use crate::platform::LockResolution;
use crate::platform::payment_locks::{Locked, Pair, may_confirm, pair_of};

fn identity(n: u8) -> String {
    dpp::prelude::Identifier::new([n; 32]).to_string(Encoding::Base58)
}

impl Wallet {
    /// The wallet has the contact's account, as it does once they accepted.
    fn has_the_contact(&self) {
        let (session, id) = (self.session(), self.id);
        let known = self.engine.block_on(async {
            let handle = session.wallet(&id).await.unwrap();
            let info = crate::wallet_read::info_of(&handle).await.unwrap();
            !(info.core_wallet.accounts.dashpay_external_accounts).is_empty()
        });
        if !known {
            add_contact_account(&self.engine, &session, id);
        }
    }

    /// The contact waits for `tx`, whose outcome is not known.
    fn contact_waits_for(&self, tx: &Transaction) {
        self.lock_contact(tx);
        assert!(self.waits(), "the contact waits");
    }

    /// The app locks the contact for `tx`, a payment to [`FOREIGN`].
    pub(super) fn lock_contact(&self, tx: &Transaction) {
        let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        self.lock_contact_at(tx, Some(to));
    }

    /// The same for a payment to `to`; `None`: a lock of an older app.
    fn lock_contact_at(&self, tx: &Transaction, to: Option<dashcore::Address>) {
        let session = self.session();
        let pair = pair_of(&identity(1), &identity(2)).unwrap();
        let inputs = tx.input.iter().map(|i| i.previous_output).collect();
        let older = to.is_none();
        let kept = Locked { inputs, to, older };
        let locked = session.lock_payment(self.id, pair, tx.txid(), kept);
        self.engine.block_on(locked);
    }

    /// The lock of `tx` as its row says `kept`, read as at a start.
    fn lock_row_of(&self, tx: &Transaction, kept: &str) {
        self.lock_row_since(tx, kept, crate::events::unix_now());
    }

    fn lock_row_since(&self, tx: &Transaction, kept: &str, since: u64) {
        let (session, scope) = (self.session(), self.id.to_string());
        let row = dw_appdb::DpPaymentLockRow {
            identity: identity(1),
            contact: identity(2),
            txid: tx.txid().to_string(),
            since,
            inputs: kept.to_owned(),
        };
        let stored = session.appdb_op(move |db| db.set_dp_payment_lock(&scope, &row));
        self.engine.block_on(stored).unwrap();
        self.engine.block_on(session.load_payment_locks(self.id));
    }

    /// The contact's lock on disk.
    pub(super) fn lock_row(&self) -> dw_appdb::DpPaymentLockRow {
        let scope = self.id.to_string();
        let session = self.session();
        let rows = session.appdb_op(move |db| db.dp_payment_locks(&scope));
        self.engine.block_on(rows).unwrap().remove(0)
    }

    fn kept(&self) -> String {
        self.lock_row().inputs
    }

    fn holds(&self) -> bool {
        let pair = pair_of(&identity(1), &identity(2)).unwrap();
        (self.session().platform.payments)
            .get(&self.id, &pair)
            .is_some()
    }

    /// Whether the contact still waits, once the user checked again: then it
    /// does in memory and on disk, else in neither.
    pub(super) fn waits(&self) -> bool {
        let session = self.session();
        let held = || self.holds();
        if held() {
            self.has_the_contact();
            let checked = session.resolve_payment_lock_of(self.id, identity(1), identity(2));
            self.engine.block_on(checked).unwrap();
        }
        let scope = self.id.to_string();
        let rows = session.appdb_op(move |db| db.dp_payment_locks(&scope));
        let rows = self.engine.block_on(rows).unwrap();
        assert_eq!(rows.len(), usize::from(held()), "{rows:?}");
        held()
    }

    /// What a check says of `tx`.
    fn evidence(&self, tx: &Transaction) -> LockResolution {
        self.has_the_contact();
        self.evidence_now(tx)
    }

    /// The same with the wallet as it is.
    fn evidence_now(&self, tx: &Transaction) -> LockResolution {
        let session = self.session();
        let pair = pair_of(&identity(1), &identity(2)).unwrap();
        (self.engine).block_on(session.lock_evidence(self.id, &pair, &tx.txid()))
    }

    /// A payment of `amount` to `to` from `coin`, which a peer has.
    fn pays(&self, coin: OutPoint, amount: u64, to: &str) -> Transaction {
        let net = Arc::new(Net {
            ends: Handed::Over,
            locks: false,
            unread: false,
            session: Arc::downgrade(&self.session()),
            wallet: self.id,
            seen: Mutex::default(),
        });
        let session = self.session();
        let draft = session.new_tx_draft(self.id).unwrap();
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let recipient = Recipient {
            address: to.into(),
            amount,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        };
        draft.set_recipients(vec![recipient]).unwrap();
        draft.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
        // Another fee than the abandoned payment's, and so another txid.
        draft.set_fee(FeeMode::PerKb(2_000)).unwrap();
        let grant = (session.vault())
            .authorize(
                GrantPurpose::Spend { max_duffs: COIN },
                Some(&self.id.0),
                Credential::None,
            )
            .unwrap();
        let prepared = self.engine.block_on(draft.prepare(grant.id)).unwrap();
        self.engine.block_on(draft.broadcast(prepared)).unwrap();
        let tx = net.seen.lock().unwrap().remove(0).0;
        mempool(&self.engine, &self.session(), self.id, &tx);
        tx
    }

    /// The same, in the next block.
    fn takes(&self, coin: OutPoint, amount: u64, to: &str) -> Transaction {
        let tx = self.pays(coin, amount, to);
        self.in_the_next_block(&tx);
        self.scan();
        tx
    }
}

const OTHER: &str = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

/// When the app is closed, between the block with the other payment and what
/// the contact is checked with.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Closed {
    Never,
    BeforeTheChainLock,
    AfterTheChainLock,
}

/// Another payment took the first coin of the one the contact waits for.
fn overtaken(coins: usize) -> (Wallet, Transaction, Transaction) {
    let wallet = Wallet::new();
    let amount = coins as u64 * COIN - COIN / 2;
    let coins = CoinSource::Outpoints(wallet.coins[..coins].to_vec());
    let first = wallet.abandoned(coins, amount, false, None);
    wallet.contact_waits_for(&first);
    let other = wallet.takes(wallet.coins[0], COIN / 4, OTHER);
    assert_ne!(other.txid(), first.txid());
    (wallet, first, other)
}

fn a_contact_is_free_again(coins: usize, closed: Closed) {
    let (wallet, first, _) = overtaken(coins);
    assert!(wallet.waits(), "a block alone can be replaced");
    if closed == Closed::BeforeTheChainLock {
        wallet.restart();
        assert!(wallet.waits(), "a start later");
    }
    wallet.chain_locked();
    if closed == Closed::AfterTheChainLock {
        wallet.restart();
    }
    let evidence = wallet.evidence(&first);
    assert_eq!(evidence, LockResolution::NotSent, "{closed:?}");
    assert!(!wallet.waits(), "{closed:?}");
}

#[test]
fn a_contact_is_free_again_once_another_payment_of_the_coin_is_final() {
    a_contact_is_free_again(1, Closed::Never);
}

#[test]
fn a_contact_is_free_again_after_a_restart() {
    a_contact_is_free_again(1, Closed::BeforeTheChainLock);
}

#[test]
fn a_contact_is_free_again_after_a_later_restart() {
    a_contact_is_free_again(1, Closed::AfterTheChainLock);
}

/// Without one of its coins the payment can't confirm.
#[test]
fn a_contact_is_free_again_once_one_of_several_coins_is_finally_spent() {
    a_contact_is_free_again(2, Closed::BeforeTheChainLock);
    a_contact_is_free_again(2, Closed::AfterTheChainLock);
}

/// What happens to the wallet around the other payment's ChainLock.
#[derive(Debug, Clone, Copy)]
enum Then {
    Nothing,
    StartBefore,
    StartAfter,
    Rescan,
    RemoveUnconfirmed,
}

impl Wallet {
    /// Another device spends `coin` for `to`, in the next block; nothing of it
    /// comes back to the wallet.
    fn spent_elsewhere(&self, coin: usize, to: &str) -> Transaction {
        self.spent_with(coin, &[to], None)
    }

    /// The same for each of `to`, with its change, `back`, to an address of the
    /// wallet's.
    fn spent_with(&self, coin: usize, to: &[&str], back: Option<u64>) -> Transaction {
        let paid = &self.funded.output[self.coins[coin].vout as usize];
        let network = dashcore::Network::Regtest;
        let owner = dashcore::Address::from_script(&paid.script_pubkey, network).unwrap();
        let (engine, session) = (&self.engine, self.session());
        let own = fresh_address(engine, &session, self.id).script_pubkey();
        let to = (to.iter()).map(|to| {
            let to = crate::send::l1_address(to, network).unwrap();
            (to.script_pubkey(), COIN / 4)
        });
        let pays = to.chain(back.map(|back| (own, back))).collect();
        let tx = super::super::spend_of(self.coins[coin], pays);
        let tx = super::super::signed_by_wallet(engine, &session, self.id, &owner, tx);
        self.in_the_next_block(&tx);
        self.scan();
        tx
    }

    fn rescans(&self) {
        let (session, id) = (self.session(), self.id);
        let s = Arc::clone(&session);
        let from = FUNDED_AT - 1;
        let rescan =
            session.on_runtime(async move { s.start_rescan(vec![id], from, |_| from).await });
        self.engine.block_on(rescan).unwrap();
        for height in FUNDED_AT..=self.tip.get() {
            mined(&self.engine, &session, id, height, self.block(height));
        }
        session.hub.settle_rereads();
    }
}

/// The lock keeps the address its payment paid.
#[test]
fn a_payment_is_known_by_its_lock_once_another_one_took_its_coin() {
    use Then::*;
    for then in [Nothing, StartBefore, StartAfter, Rescan, RemoveUnconfirmed] {
        // One of one coin is taken, or one of two.
        for (coins, to, evidence) in [
            (1, FOREIGN, LockResolution::Sent),
            (1, OTHER, LockResolution::NotSent),
            (2, FOREIGN, LockResolution::Sent),
            (2, OTHER, LockResolution::NotSent),
        ] {
            let case = format!("{then:?}, {coins} coins, {to}");
            let wallet = Wallet::new();
            let amount = coins as u64 * COIN - COIN / 2;
            let coins = CoinSource::Outpoints(wallet.coins[..coins].to_vec());
            let (sent, seen) = wallet.send(coins, amount, false, Handed::Maybe, None);
            assert!(sent.is_err(), "{case}: its outcome is not known");
            let first = seen[0].0.clone();
            wallet.contact_waits_for(&first);
            wallet.spent_elsewhere(0, to);
            if matches!(then, StartBefore) {
                wallet.restart();
            }
            wallet.chain_locked();
            match then {
                StartAfter => wallet.restart(),
                Rescan => {
                    wallet.rescans();
                    wallet.chain_locked();
                    wallet.restart();
                }
                RemoveUnconfirmed => {
                    let session = wallet.session();
                    start_offline_spv(&wallet.engine, &session);
                    let all = session.drop_unconfirmed(Some(wallet.id));
                    wallet.engine.block_on(all).unwrap();
                    drop(session);
                    wallet.scan();
                    wallet.chain_locked();
                    wallet.restart();
                }
                Nothing | StartBefore => {}
            }
            if matches!(then, Nothing) {
                let record = wallet.session().hub.history.get(&wallet.id, &first.txid());
                assert!(record.is_none(), "{case}");
            }
            // The wallet's reload there has ended the lock by itself.
            match then {
                RemoveUnconfirmed => assert!(!wallet.holds(), "{case}"),
                _ => assert_eq!(wallet.evidence(&first), evidence, "{case}"),
            }
            assert!(!wallet.waits(), "{case}");
        }
    }
}

/// The payment is in a block itself: it was sent.
#[test]
fn a_payment_in_a_block_was_sent() {
    let wallet = Wallet::new();
    let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let first = wallet.abandoned(coin, COIN / 2, false, None);
    wallet.contact_waits_for(&first);
    wallet.in_the_next_block(&first);
    wallet.scan();
    assert_eq!(wallet.evidence(&first), LockResolution::Sent, "in a block");
    wallet.chain_locked();
    wallet.restart();
    assert_eq!(
        wallet.evidence(&first),
        LockResolution::Sent,
        "after a start"
    );
    wallet.session().hub.history.with_wallet(wallet.id, |h| {
        let entry = h.txs.get_mut(&first.txid()).unwrap();
        entry.context = key_wallet::transaction_checking::TransactionContext::Mempool;
    });
    assert_eq!(wallet.evidence(&first), LockResolution::Sent, "not heard");
    assert!(!wallet.waits());
}

/// The other payment pays the contact's address: they got it, whether it is the
/// same payment under another txid or one made again, whatever its fee left.
#[test]
fn another_payment_to_the_contacts_address_was_sent() {
    for (amount, to, evidence) in [
        (COIN / 4, FOREIGN, LockResolution::Sent),
        (COIN / 4 - 1_000, FOREIGN, LockResolution::Sent),
        (COIN / 4, OTHER, LockResolution::NotSent),
    ] {
        let wallet = Wallet::new();
        let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
        let first = wallet.abandoned(coin, COIN / 4, false, None);
        wallet.contact_waits_for(&first);
        let again = wallet.takes(wallet.coins[0], amount, to);
        assert_ne!(again.txid(), first.txid());
        assert!(wallet.waits(), "a block alone can be replaced");
        wallet.chain_locked();
        wallet.restart();
        assert_eq!(wallet.evidence(&first), evidence, "{amount} to {to}");
        assert!(!wallet.waits(), "it doesn't stay locked for good");
    }
}

/// The other payment moved the coin within the wallet, so it paid nobody.
#[test]
fn a_contact_is_free_again_where_the_coin_stayed_in_the_wallet() {
    let wallet = Wallet::new();
    let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let first = wallet.abandoned(coin, COIN / 2, false, None);
    wallet.contact_waits_for(&first);
    let own = fresh_address(&wallet.engine, &wallet.session(), wallet.id);
    wallet.takes(wallet.coins[0], COIN / 2, &own.to_string());
    wallet.chain_locked();
    assert_eq!(wallet.evidence(&first), LockResolution::NotSent);
    assert!(!wallet.waits());
}

/// The rule of 1.0.2 (9110b065d4), its `lock_evidence`: a fixed copy.
fn rule_of_1_0_2(wallet: &Wallet, txid: &Txid, inputs: &[OutPoint]) -> LockResolution {
    let history = wallet.session().hub.history.snapshot(&wallet.id);
    assert!(!history.contains_key(txid));
    let conflicted = (history.iter())
        .filter(|(other, e)| {
            use key_wallet::transaction_checking::TransactionContext;
            *other != txid && matches!(e.context, TransactionContext::InChainLockedBlock(_))
        })
        .any(|(_, e)| {
            e.tx.input
                .iter()
                .any(|i| inputs.contains(&i.previous_output))
        });
    if conflicted {
        LockResolution::NotSent
    } else {
        LockResolution::Unknown
    }
}

/// A lock of an older version ends by the same proof as one of this version, so
/// also at a start. The contact was paid where the final payment has an address
/// of theirs, whoever else it pays. Before that proof it ends no sooner than in
/// 1.0.2.
#[test]
fn an_older_lock_ends_once_another_payment_of_its_coin_is_final() {
    let theirs = contact_address(0).to_string();
    for (to, last) in [
        (&[OTHER][..], LockResolution::NotSent),
        (&[&*theirs], LockResolution::Sent),
        (&[OTHER, &theirs], LockResolution::Sent),
    ] {
        for restarts in [false, true] {
            let wallet = Wallet::new();
            wallet.has_the_contact();
            let paid = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
            let first =
                super::super::spend_of(wallet.coins[0], vec![(paid.script_pubkey(), COIN / 2)]);
            wallet.lock_contact_at(&first, None);
            let says = |step: &str, expected, in_1_0_2| {
                let case = format!("{to:?}, {step}");
                assert_eq!(wallet.evidence(&first), expected, "{case}");
                let then = rule_of_1_0_2(&wallet, &first.txid(), &wallet.coins[..1]);
                assert_eq!(then, in_1_0_2, "{case}, in 1.0.2");
            };
            use LockResolution::{NotSent, Unknown};
            says("nothing took the coin", Unknown, Unknown);
            wallet.spent_with(0, to, Some(COIN / 8));
            says("in a block", Unknown, Unknown);
            wallet.chain_locked();
            if restarts {
                wallet.restart();
                wallet.has_the_contact();
                says("a start later", last, Unknown);
                wallet.rescans();
            }
            assert!(Locked::decode(&wallet.kept()).older);
            says("final", last, NotSent);
            assert!(!wallet.waits());
        }
    }
}

/// Of two coins one does not read: nothing is known, and written again the row
/// is no whole one either.
#[test]
fn a_lock_with_a_coin_that_does_not_read_keeps_the_contact_waiting() {
    let wallet = Wallet::new();
    let coins = [wallet.coins[0], wallet.coins[1]].map(|coin| coin.to_string());
    let row = |coins: &[&str]| format!("v2:2,{},to {FOREIGN}", coins.join(","));
    let [first, second] = [&*coins[0], &*coins[1]];
    assert!(Locked::decode(&row(&[first, second])).to.is_some());
    for form in ["v2:0", "v2:1", "v2:2", "v2:", "v2"] {
        let read = Locked::decode(&format!("{form},to {FOREIGN}"));
        assert!(!read.older && read.to.is_none(), "{form}");
    }
    for broken in ["", "x", &first[1..], &format!("{second}x")] {
        for kept in [[first, broken], [broken, first]] {
            let read = Locked::decode(&row(&kept));
            assert!(!read.older && read.to.is_none(), "{kept:?}");
            let again = Locked::decode(&read.encode());
            assert!(!again.older && again.to.is_none(), "{kept:?}");
        }
    }
    for (kept, evidence) in [
        ([first, second], LockResolution::NotSent),
        ([first, "x"], LockResolution::Unknown),
        (["x", first], LockResolution::Unknown),
        ([first, ""], LockResolution::Unknown),
    ] {
        let wallet = Wallet::new();
        let paid = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let pays = vec![(paid.script_pubkey(), COIN / 2)];
        let payment = super::super::spend_of(wallet.coins[0], pays);
        wallet.lock_row_of(&payment, &row(&kept));
        wallet.spent_with(0, &[OTHER], Some(COIN / 8));
        wallet.chain_locked();
        assert_eq!(wallet.evidence(&payment), evidence, "{kept:?}");
        assert_eq!(wallet.waits(), evidence == LockResolution::Unknown);
    }
}

/// A lock since 1.0.3 is never taken for an older one, whatever its row holds:
/// without a readable address nothing is known.
#[test]
fn a_lock_that_lost_its_address_is_no_older_one() {
    let row = |wallet: &Wallet| format!("v2:1,{},to {FOREIGN}", wallet.coins[0]);
    let wallet = Wallet::new();
    let whole = row(&wallet);
    let read = Locked::decode(&whole);
    assert_eq!(read.encode(), whole);
    assert!(!read.older && read.to.is_some());
    for end in 0..whole.len() {
        let read = Locked::decode(&whole[..end]);
        assert!(!read.older && read.to.is_none(), "{}", &whole[..end]);
    }
    let coin = wallet.coins[0];
    assert!(Locked::decode(&coin.to_string()).older);
    for (kept, evidence) in [
        (whole.clone(), LockResolution::NotSent),
        (whole[..whole.len() - 1].to_owned(), LockResolution::Unknown),
        (whole.replace(FOREIGN, ""), LockResolution::Unknown),
        (format!("v2:1,{coin}"), LockResolution::Unknown),
        (whole.replace("v2:1", "v2"), LockResolution::Unknown),
        (whole.replace("v2:1", "v2:2"), LockResolution::Unknown),
        (whole.replace("v2:1", "v2:01"), LockResolution::Unknown),
        (format!("v?,{coin}"), LockResolution::Unknown),
        (coin.to_string(), LockResolution::NotSent),
    ] {
        let wallet = Wallet::new();
        assert_eq!(row(&wallet), whole, "the same wallet each time");
        let paid = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let pays = vec![(paid.script_pubkey(), COIN / 2)];
        let first = super::super::spend_of(wallet.coins[0], pays);
        wallet.lock_row_of(&first, &kept);
        wallet.spent_with(0, &[OTHER], Some(COIN / 8));
        wallet.chain_locked();
        assert_eq!(wallet.evidence(&first), evidence, "{kept}");
    }
}

/// The app adds the address to an older lock at a start, while the wallet has
/// the payment's record.
#[test]
fn an_older_lock_gets_the_address_at_a_start() {
    let wallet = Wallet::new();
    let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let (sent, seen) = wallet.send(coin, COIN / 2, false, Handed::Maybe, None);
    assert!(sent.is_err());
    let first = &seen[0].0;
    wallet.lock_contact_at(first, None);
    assert_eq!(wallet.kept(), wallet.coins[0].to_string());
    wallet.restart();
    assert_eq!(
        wallet.kept(),
        format!("v2:1,{},to {FOREIGN}", wallet.coins[0])
    );
    wallet.spent_with(0, &[OTHER], Some(COIN / 2));
    wallet.chain_locked();
    (wallet.session().hub.history).with_wallet(wallet.id, |h| h.txs.remove(&first.txid()));
    assert_eq!(wallet.evidence(first), LockResolution::NotSent);
    assert!(!wallet.waits());
}

/// A spend that the wallet has not heard of is found by its change or by a
/// Rescan: until then the contact waits.
#[test]
fn a_coin_taken_after_a_start_is_known_by_its_change_or_a_rescan() {
    for (to, evidence) in [
        (FOREIGN, LockResolution::Sent),
        (OTHER, LockResolution::NotSent),
    ] {
        for back in [Some(COIN / 2), None] {
            let wallet = Wallet::new();
            let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
            let (sent, seen) = wallet.send(coin, COIN / 2, false, Handed::Maybe, None);
            assert!(sent.is_err());
            let first = seen[0].0.clone();
            mempool(&wallet.engine, &wallet.session(), wallet.id, &first);
            wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
            wallet.contact_waits_for(&first);
            wallet.restart();
            assert!(wallet.waits(), "nothing took the coin");
            wallet.spent_with(0, &[to], back);
            assert!(wallet.waits(), "a block alone can be replaced");
            wallet.chain_locked();
            if back.is_none() {
                assert_eq!(wallet.evidence(&first), LockResolution::Unknown);
                assert!(wallet.waits(), "nothing says that it was taken");
                wallet.rescans();
                wallet.chain_locked();
            }
            assert_eq!(wallet.evidence(&first), evidence, "to {to}, {back:?}");
            assert!(!wallet.waits(), "to {to}, {back:?}");
        }
    }
}

/// A third payment of the coin can't confirm any more either: it holds nothing.
#[test]
fn a_payment_that_lost_the_coin_too_keeps_no_contact_waiting() {
    for restarts in [false, true] {
        let wallet = Wallet::new();
        let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
        let first = wallet.abandoned(coin, COIN / 2, false, None);
        wallet.contact_waits_for(&first);
        let third = wallet.pays(wallet.coins[0], COIN / 8, OTHER);
        wait_stored(&wallet.session(), wallet.id, &[third.txid()]);
        if restarts {
            wallet.restart();
        }
        wallet.spent_with(0, &[OTHER], Some(COIN / 2));
        wallet.chain_locked();
        (wallet.session().hub.history).with_wallet(wallet.id, |h| {
            let entry = h.txs.get(&first.txid()).cloned().unwrap();
            let lost = crate::history::TxEntry {
                tx: third.clone(),
                abandoned: false,
                ..entry
            };
            h.txs.insert(third.txid(), lost);
        });
        let evidence = wallet.evidence(&first);
        assert_eq!(evidence, LockResolution::NotSent, "restarts: {restarts}");
        assert!(!wallet.waits());
    }
}

/// A check reads the wallet and its store in turn, never one inside the other:
/// it ends also while blocks and payments keep writing.
#[test]
fn a_check_ends_while_the_wallet_is_written() {
    let (wallet, first, _) = overtaken(1);
    wallet.chain_locked();
    let session = wallet.session();
    let manager = session.manager().unwrap().wallet_manager_arc();
    let writer = async move {
        loop {
            drop(manager.write().await);
            tokio::task::yield_now().await;
        }
    };
    let pair = pair_of(&identity(1), &identity(2)).unwrap();
    let txid = first.txid();
    let checks = async {
        for _ in 0..300 {
            let evidence = session.lock_evidence(wallet.id, &pair, &txid);
            assert_eq!(evidence.await, LockResolution::NotSent);
        }
    };
    wallet.engine.block_on(async {
        let writes = tokio::spawn(writer);
        let ended = tokio::time::timeout(std::time::Duration::from_secs(60), checks).await;
        writes.abort();
        ended.expect("the checks end");
    });
}

/// A payment is lost once another one took a coin of it, not by its own block.
#[test]
fn a_payments_own_block_does_not_make_it_lost() {
    let coins: Vec<_> = (0..2).map(|n| OutPoint::new(id(1), n)).collect();
    let of = coins.iter().copied().collect();
    let spent = |by: Txid| std::collections::HashMap::from([(coins[1], by)]);
    assert!(may_confirm(&id(2), &of, &Default::default()));
    assert!(may_confirm(&id(2), &of, &spent(id(2))));
    assert!(!may_confirm(&id(2), &of, &spent(id(3))));
}

fn id(n: u8) -> Txid {
    Txid::from_byte_array([n; 32])
}

/// How 1.0.2 (9110b065d4) reads a lock's row, `load_payment_locks` and
/// `decode_inputs`: a fixed copy of both rules.
fn read_by_1_0_2(row: &dw_appdb::DpPaymentLockRow) -> Option<(Pair, Txid, Vec<OutPoint>)> {
    let pair = pair_of(&row.identity, &row.contact).ok()?;
    let txid = row.txid.parse().ok()?;
    let inputs = (row.inputs.split(',')).filter_map(|o| o.parse().ok());
    Some((pair, txid, inputs.collect()))
}

/// Back in 1.0.2 the contact is locked by that row as before, with its coins:
/// the address kept beside them is no input to that version.
#[test]
fn version_1_0_2_reads_a_lock_as_before() {
    let wallet = Wallet::new();
    let coins = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    let (sent, seen) = wallet.send(coins, COIN, false, Handed::Maybe, None);
    assert!(sent.is_err());
    let first = &seen[0].0;
    wallet.lock_contact(first);
    assert!(wallet.kept().ends_with(&format!(",to {FOREIGN}")));
    let (pair, txid, inputs) = read_by_1_0_2(&wallet.lock_row()).unwrap();
    assert_eq!(pair, pair_of(&identity(1), &identity(2)).unwrap());
    assert_eq!(txid, first.txid());
    let of = |tx: &Transaction| -> Vec<_> { tx.input.iter().map(|i| i.previous_output).collect() };
    assert_eq!(inputs, of(first));
}

/// The address goes with its lock: one that 1.0.2 makes after it cleared that
/// one has none, and gets nothing of it back in this version.
#[test]
fn a_later_lock_takes_nothing_of_an_earlier_one() {
    let wallet = Wallet::new();
    let coin = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let first = wallet.abandoned(coin, COIN / 2, false, None);
    wallet.lock_contact(&first);
    assert!(wallet.kept().contains(FOREIGN));
    let (session, id) = (wallet.session(), wallet.id);
    let pair = pair_of(&identity(1), &identity(2)).unwrap();
    let txid = first.txid().to_string();
    (wallet.engine).block_on(session.clear_payment_lock(id, pair, &txid));
    let scope = id.to_string();
    let rows = session.appdb_op(move |db| db.dp_payment_locks(&scope));
    assert!(wallet.engine.block_on(rows).unwrap().is_empty());
    drop(session);
    let next = foreign();
    wallet.lock_contact_at(&next, None);
    let of = |tx: &Transaction| tx.input[0].previous_output.to_string();
    assert_eq!(wallet.kept(), of(&next));
    wallet.restart();
    assert_eq!(wallet.kept(), of(&next));
}

/// Without a proof the contact waits: the other payment has no record, or the
/// app holds no header of its block.
#[test]
fn a_contact_waits_without_a_proof() {
    for header in [true, false] {
        let (wallet, first, other) = overtaken(1);
        wallet.chain_locked();
        match header {
            true => (wallet.session().hub.history)
                .with_wallet(wallet.id, |h| drop(h.txs.remove(&other.txid()))),
            false => header_chain(&wallet.session(), &[]),
        }
        let evidence = wallet.evidence(&first);
        assert_eq!(evidence, LockResolution::Unknown, "header: {header}");
        assert!(wallet.waits());
    }
}

/// One coin went to somebody else, the other one to the contact: until that
/// payment is final too, nothing says that they got nothing.
#[test]
fn a_contact_waits_until_each_spent_coin_is_final() {
    let (wallet, first, _) = overtaken(2);
    wallet.chain_locked();
    let again = wallet.pays(wallet.coins[1], COIN / 4, FOREIGN);
    assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "pending");
    wallet.in_the_next_block(&again);
    wallet.scan();
    assert_eq!(
        wallet.evidence(&first),
        LockResolution::Unknown,
        "in a block"
    );
    assert!(wallet.waits());
    wallet.chain_locked();
    assert_eq!(wallet.evidence(&first), LockResolution::Sent);
    assert!(!wallet.waits());
}

/// The other coin went to the contact in a payment that the user abandoned: it
/// can still confirm, until that coin is taken too. One to somebody else holds
/// nothing.
#[test]
fn an_abandoned_payment_to_the_contact_keeps_them_waiting() {
    for (to, evidence) in [
        (FOREIGN, LockResolution::Unknown),
        (OTHER, LockResolution::NotSent),
    ] {
        let (wallet, first, _) = overtaken(2);
        wallet.chain_locked();
        let again = wallet.pays(wallet.coins[1], COIN / 4, to);
        wait_stored(&wallet.session(), wallet.id, &[again.txid()]);
        abandon(&wallet.engine, &wallet.session(), wallet.id, again.txid());
        wallet.scan();
        assert_eq!(wallet.evidence(&first), evidence, "to {to}");
        wallet.spent_with(1, &[OTHER], Some(COIN / 2));
        wallet.chain_locked();
        assert_eq!(wallet.evidence(&first), LockResolution::NotSent, "to {to}");
        assert!(!wallet.waits());
    }
}

/// What ends the contact's wait and what is asked before the next payment to
/// them agree about the same abandoned payment.
#[test]
fn the_lock_and_the_question_agree() {
    let asks = new(&[FOREIGN], 1);
    let (wallet, first, _) = overtaken(1);
    assert!(wallet.waits());
    assert_eq!(wallet.refused(&asks, &first), OPEN);
    wallet.chain_locked();
    assert_eq!(wallet.evidence(&first), LockResolution::NotSent);
    assert!(!wallet.waits());
    wallet.goes(&asks);

    let wallet = Wallet::new();
    let coins = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let first = wallet.abandoned(coins, COIN / 2, false, None);
    wallet.contact_waits_for(&first);
    assert_eq!(wallet.refused(&asks, &first), OPEN);
    wallet.in_the_next_block(&first);
    wallet.scan();
    assert_eq!(wallet.evidence(&first), LockResolution::Sent);
    assert!(!wallet.waits());
    assert_eq!(wallet.refused(&asks, &first), ARRIVED);
    wallet.saw(&first);
    wallet.goes(&asks);
}

/// Another address of the contact's counts as well: they got the coin.
#[test]
fn another_payment_to_another_address_of_the_contacts_was_sent() {
    let wallet = Wallet::new();
    wallet.has_the_contact();
    let [first, next] = [0, 1].map(|n| contact_address(n).to_string());
    let first = wallet.pays(wallet.coins[0], COIN / 4, &first);
    wait_stored(&wallet.session(), wallet.id, &[first.txid()]);
    abandon(&wallet.engine, &wallet.session(), wallet.id, first.txid());
    wallet.scan();
    wallet.lock_contact_at(&first, Some(contact_address(0)));
    wallet.takes(wallet.coins[0], COIN / 4, &next);
    wallet.chain_locked();
    assert_eq!(wallet.evidence(&first), LockResolution::Sent);
    assert!(!wallet.waits());
}

/// A check that ends late frees nothing of a payment made meanwhile.
#[test]
fn a_late_check_leaves_the_lock_of_the_next_payment() {
    let (wallet, ..) = overtaken(1);
    wallet.chain_locked();
    let (session, id) = (wallet.session(), wallet.id);
    let pair = pair_of(&identity(1), &identity(2)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    (session.platform.payments).pause_settle(Arc::clone(&pause));
    let looks = Arc::clone(&session);
    let late = (session.rt).spawn(async move {
        let checked = looks.resolve_payment_lock_of(id, identity(1), identity(2));
        checked.await
    });
    assert!(pause.wait_reached(std::time::Duration::from_secs(30)));
    assert!(
        session.check_payment_lock(id, &pair, None).is_err(),
        "locked"
    );
    assert!(!wallet.waits(), "another check frees the contact");
    session.check_payment_lock(id, &pair, None).unwrap();
    let next = foreign();
    wallet.lock_contact(&next);
    pause.release.notify_one();
    let late = wallet.engine.block_on(late).unwrap().unwrap();
    assert_eq!(late, LockResolution::NotSent);
    let next = Some(next.txid().to_string());
    let held = || (session.platform.payments.get(&id, &pair)).map(|lock| lock.txid);
    assert_eq!(held(), next);
    session.platform.payments.restart();
    wallet.engine.block_on(session.load_payment_locks(id));
    assert_eq!(held(), next, "on disk too");
}

/// A lock of an older version or not, whose payment spent `coins` coins: the
/// first went to `to` for good.
fn lost(older: bool, coins: usize, to: &str) -> (Wallet, Transaction) {
    let wallet = Wallet::new();
    let paid = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
    let pays = vec![(paid.script_pubkey(), COIN / 2)];
    let mut first = super::super::spend_of(wallet.coins[0], pays);
    for coin in &wallet.coins[1..coins] {
        let mut input = first.input[0].clone();
        input.previous_output = *coin;
        first.input.push(input);
    }
    wallet.lock_contact_at(&first, (!older).then_some(paid));
    wallet.spent_with(0, &[to], Some(COIN / 8));
    wallet.chain_locked();
    (wallet, first)
}

/// What can't be read says nothing about the contact.
#[test]
fn a_check_that_can_not_read_the_wallet_frees_nobody() {
    for older in [false, true] {
        for to in [OTHER.to_owned(), contact_address(1).to_string()] {
            let (wallet, first) = lost(older, 1, &to);
            wallet.has_the_contact();
            crate::wallet_read::gone_tests::detach(&wallet.engine, &wallet.session(), wallet.id);
            let evidence = wallet.evidence_now(&first);
            assert_eq!(evidence, LockResolution::Unknown, "older: {older}, {to}");
        }
    }
}

/// Nor does a history that was read in part, or not at all, while one of the
/// coins is free: what else spends it may be missing. Once each is spent for
/// good nothing can, so a history that never loads whole keeps nobody waiting.
#[test]
fn a_check_without_the_whole_history_frees_nobody() {
    for older in [false, true] {
        for (loaded, incomplete) in [(false, false), (true, true)] {
            for coins in [1, 2] {
                let (wallet, first) = lost(older, coins, OTHER);
                let read = |loaded, incomplete| {
                    (wallet.session().hub.history).with_wallet(wallet.id, |h| {
                        h.loaded = loaded;
                        h.load_incomplete = incomplete;
                    });
                    wallet.evidence(&first)
                };
                let case = format!("older: {older}, loaded: {loaded}, {coins} coins");
                let evidence = match coins {
                    1 => LockResolution::NotSent,
                    _ => LockResolution::Unknown,
                };
                assert_eq!(read(loaded, incomplete), evidence, "{case}");
                assert_eq!(read(true, false), LockResolution::NotSent, "{case}");
            }
        }
    }
}

/// The same with a row of the wallet's that never reads again: the contact
/// waits while the payment's second coin is free, and no longer.
#[test]
fn a_damaged_row_keeps_the_contact_waiting_only_while_a_coin_is_free() {
    let (wallet, first) = lost(false, 2, OTHER);
    let damaged = wallet.pays(wallet.coins[2], COIN / 4, OTHER);
    wait_stored(&wallet.session(), wallet.id, &[damaged.txid()]);
    let _row = Unlisted::without(&wallet, damaged.txid());
    let starts = || {
        wallet.restart();
        let read = |h: &crate::history::WalletHistory| h.load_incomplete;
        assert!((wallet.session().hub.history).read_wallet(&wallet.id, read));
    };
    starts();
    assert_eq!(wallet.evidence(&first), LockResolution::Unknown);
    assert!(wallet.waits());
    wallet.spent_with(1, &[OTHER], Some(COIN / 8));
    wallet.chain_locked();
    starts();
    assert_eq!(wallet.evidence(&first), LockResolution::NotSent);
    assert!(!wallet.waits());
}

/// Without the contact's account the wallet doesn't know their addresses.
#[test]
fn a_check_without_the_contacts_account_frees_nobody() {
    for older in [false, true] {
        let (wallet, first) = lost(older, 1, OTHER);
        let evidence = wallet.evidence_now(&first);
        assert_eq!(evidence, LockResolution::Unknown, "older: {older}");
        let evidence = wallet.evidence(&first);
        assert_eq!(evidence, LockResolution::NotSent, "older: {older}");
    }
}

/// The app frees the contact by itself when it opens the wallet.
#[test]
fn a_start_frees_the_contact_by_itself() {
    let (wallet, _) = lost(false, 1, OTHER);
    wallet.has_the_contact();
    let session = wallet.session();
    let pair = pair_of(&identity(1), &identity(2)).unwrap();
    assert!((session.platform.payments).get(&wallet.id, &pair).is_some());
    (wallet.engine).block_on(session.load_payment_locks(wallet.id));
    assert!((session.platform.payments).get(&wallet.id, &pair).is_none());
    assert!(!wallet.waits());
}

/// A payment of the other coin to the contact can still confirm: they wait,
/// also behind a lock of an older version.
#[test]
fn a_pending_payment_of_the_other_coin_keeps_the_contact_waiting() {
    let theirs = contact_address(1).to_string();
    for older in [false, true] {
        let (wallet, first) = lost(older, 2, OTHER);
        wallet.has_the_contact();
        let again = wallet.pays(wallet.coins[1], COIN / 4, &theirs);
        assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "{older}");
        wait_stored(&wallet.session(), wallet.id, &[again.txid()]);
        abandon(&wallet.engine, &wallet.session(), wallet.id, again.txid());
        wallet.scan();
        assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "{older}");
        assert!(wallet.waits());
        wallet.spent_with(1, &[OTHER], Some(COIN / 8));
        wallet.chain_locked();
        assert_eq!(wallet.evidence(&first), LockResolution::NotSent, "{older}");
        assert!(!wallet.waits());
    }
}

/// The other coin went to somebody else before a start: that holds nobody.
#[test]
fn a_coin_that_went_elsewhere_before_a_start_keeps_nobody_waiting() {
    for older in [false, true] {
        let (wallet, first) = lost(older, 2, OTHER);
        wallet.restart();
        wallet.spent_with(1, &[OTHER], Some(COIN / 8));
        wallet.chain_locked();
        assert_eq!(wallet.evidence(&first), LockResolution::NotSent, "{older}");
        assert!(!wallet.waits());
    }
}

/// An address two accounts hold names nobody, whether it is another one of the
/// contact's or the one the lock keeps.
#[test]
fn a_payment_to_an_address_two_accounts_hold_keeps_the_contact_waiting() {
    let theirs = contact_address(1).to_string();
    for older in [false, true] {
        for (to, evidence) in [
            (&*theirs, LockResolution::Unknown),
            (OTHER, LockResolution::NotSent),
        ] {
            let (wallet, first) = lost(older, 1, to);
            wallet.has_the_contact();
            add_contact_account_of(&wallet.engine, &wallet.session(), wallet.id, [3; 32]);
            assert_eq!(wallet.evidence(&first), evidence, "older: {older}, {to}");
            assert_eq!(wallet.waits(), evidence == LockResolution::Unknown);
        }
    }
    let kept = contact_address(0);
    let wallet = Wallet::new();
    wallet.has_the_contact();
    add_contact_account_of(&wallet.engine, &wallet.session(), wallet.id, [3; 32]);
    let first = super::super::spend_of(wallet.coins[0], vec![(kept.script_pubkey(), COIN / 2)]);
    wallet.lock_contact_at(&first, Some(kept.clone()));
    wallet.spent_with(0, &[&kept.to_string()], Some(COIN / 8));
    wallet.chain_locked();
    assert_eq!(wallet.evidence(&first), LockResolution::Unknown);
    assert!(wallet.waits());
}

/// The locked payment itself in a block was sent, whoever else holds the
/// address it paid.
#[test]
fn a_payment_in_a_block_to_an_address_two_accounts_hold_was_sent() {
    for older in [false, true] {
        for closed in [false, true] {
            let wallet = Wallet::new();
            wallet.has_the_contact();
            add_contact_account_of(&wallet.engine, &wallet.session(), wallet.id, [3; 32]);
            let to = contact_address(0);
            let first = wallet.pays(wallet.coins[0], COIN / 4, &to.to_string());
            wallet.lock_contact_at(&first, (!older).then_some(to));
            assert!(wallet.waits());
            wallet.in_the_next_block(&first);
            wallet.scan();
            wallet.chain_locked();
            if closed {
                wallet.restart();
            }
            let case = format!("older: {older}, closed: {closed}");
            assert_eq!(wallet.evidence(&first), LockResolution::Sent, "{case}");
            assert!(!wallet.waits(), "{case}");
        }
    }
}

/// A lock that doesn't say where its payment paid: the payment's record does,
/// and an abandoned payment to the same address can still confirm.
#[test]
fn an_abandoned_payment_to_the_same_address_keeps_the_contact_waiting() {
    for (to, evidence) in [
        (FOREIGN, LockResolution::Unknown),
        (OTHER, LockResolution::NotSent),
    ] {
        let wallet = Wallet::new();
        let coins = CoinSource::Outpoints(wallet.coins[..2].to_vec());
        let first = wallet.abandoned(coins, COIN + COIN / 2, false, None);
        let kept = Locked {
            inputs: first.input.iter().map(|i| i.previous_output).collect(),
            to: None,
            older: false,
        };
        let pair = pair_of(&identity(1), &identity(2)).unwrap();
        let session = wallet.session();
        (wallet.engine).block_on(session.lock_payment(wallet.id, pair, first.txid(), kept));
        wallet.takes(wallet.coins[0], COIN / 4, OTHER);
        wallet.chain_locked();
        let again = wallet.pays(wallet.coins[1], COIN / 4, to);
        wait_stored(&session, wallet.id, &[again.txid()]);
        abandon(&wallet.engine, &session, wallet.id, again.txid());
        drop(session);
        wallet.scan();
        let record = wallet.session().hub.history.get(&wallet.id, &first.txid());
        assert!(record.is_some(), "the wallet has the payment's record");
        assert_eq!(wallet.evidence(&first), evidence, "to {to}");
        assert_eq!(wallet.waits(), evidence == LockResolution::Unknown);
    }
}

/// A contact's account of the wallet, from another key than
/// [`contact_address`]'s.
fn account_of(friend: u8, key: u8) -> (key_wallet::account::AccountType, bip32::ExtendedPubKey) {
    let master = bip32::ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[key; 32]);
    let account = key_wallet::account::AccountType::DashpayExternalAccount {
        index: key_wallet::ChildIndex::ZERO,
        user_identity_id: [1; 32],
        friend_identity_id: [friend; 32],
    };
    (account, bip32::ExtendedPubKey::from_priv(&master.unwrap()))
}

impl Wallet {
    /// The wallet's store gets `friend`'s account from `key`, as the app stores
    /// it. Its first address.
    fn stores_account(&self, friend: u8, key: u8) -> dashcore::Address {
        use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
        use platform_wallet::changeset::{
            AccountAddressPoolEntry, AccountRegistrationEntry, PlatformWalletChangeSet,
            PlatformWalletPersistence,
        };
        let (account_type, account_xpub) = account_of(friend, key);
        let account = key_wallet::managed_account::ManagedCoreFundsAccount::from_account(
            &key_wallet::Account {
                parent_wallet_id: Some(self.id.0),
                account_type,
                network: dashcore::Network::Regtest,
                account_xpub,
                is_watch_only: true,
            },
        )
        .unwrap();
        let pools = account.managed_account_type().address_pools();
        let first = pools[0].addresses()[&0].address.clone();
        let changes = PlatformWalletChangeSet {
            // Another key replaces the one before, as when a contact changes theirs.
            account_pool_resets: vec![account_type],
            account_registrations: vec![AccountRegistrationEntry {
                account_type,
                account_xpub,
            }],
            account_address_pools: (pools.into_iter())
                .map(|pool| AccountAddressPoolEntry {
                    account_type,
                    pool_type: pool.pool_type(),
                    addresses: pool.addresses().values().cloned().collect(),
                })
                .collect(),
            ..Default::default()
        };
        let store = self.session().live().unwrap().store;
        store.store(self.id.0, changes).unwrap();
        first
    }

    /// The wallet's store, beside the app.
    fn store_file(&self) -> rusqlite::Connection {
        let file = self
            .session()
            .data_dir()
            .join(crate::session::WALLET_DB_FILE);
        rusqlite::Connection::open(file).unwrap()
    }
}

/// Every address the app knows of the contact is theirs, and one that it knows
/// of somebody else too names nobody.
#[test]
fn each_known_address_of_the_contact_counts() {
    for older in [false, true] {
        for (accounts, evidence) in [
            (&[(2, 50)][..], LockResolution::Sent),
            (&[(2, 50), (2, 51)], LockResolution::Sent),
            (&[(2, 50), (3, 50)], LockResolution::Unknown),
            (&[(2, 50), (2, 51), (3, 50)], LockResolution::Unknown),
            (&[(2, 51)], LockResolution::NotSent),
            (&[(3, 50)], LockResolution::NotSent),
        ] {
            let to = {
                let (_, xpub) = account_of(2, 50);
                let first = [bip32::ChildNumber::Normal(key_wallet::ChildIndex::ZERO)];
                let key = dashcore::PublicKey::new(xpub.derive_pub(&first).unwrap().public_key);
                dashcore::Address::p2pkh(&key, dashcore::Network::Regtest)
            };
            let (wallet, first) = lost(older, 1, &to.to_string());
            for (friend, key) in accounts {
                let address = wallet.stores_account(*friend, *key);
                assert_eq!(address == to, *key == 50);
            }
            let case = format!("older: {older}, {accounts:?}");
            assert_eq!(wallet.evidence(&first), evidence, "{case}");
            assert_eq!(wallet.waits(), evidence == LockResolution::Unknown);
        }
    }
}

/// While the store's addresses can't be read, nothing is known.
#[test]
fn a_check_that_can_not_read_the_store_frees_nobody() {
    for older in [false, true] {
        for table in ["core_address_pool", "core_address_pool_retired"] {
            let (wallet, first) = lost(older, 1, OTHER);
            wallet.has_the_contact();
            let rename = |from: &str, to: &str| {
                let sql = format!("ALTER TABLE {from} RENAME TO {to}");
                wallet.store_file().execute_batch(&sql).unwrap();
            };
            rename(table, "away");
            let case = format!("older: {older}, {table}");
            assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "{case}");
            assert!(wallet.waits(), "{case}");
            rename("away", table);
            assert_eq!(wallet.evidence(&first), LockResolution::NotSent, "{case}");
            assert!(!wallet.waits(), "{case}");
        }
    }
}

/// A payment that the wallet lists as one to the contact was one, unless
/// somebody else has the same account.
#[test]
fn a_payment_listed_for_the_contact_was_sent() {
    use platform_wallet::wallet::identity::PaymentEntry;
    let lists = |wallet: &Wallet, txid: Txid, contact: u8| {
        let manager = wallet.session().manager().unwrap();
        let id = wallet.id;
        wallet.engine.block_on(async move {
            let handle = manager.get_wallet(&id.0).await.unwrap();
            let mut state = handle.state_mut().await;
            let me = dpp::prelude::Identifier::new([1; 32]);
            let identity = dpp::identity::Identity::V0(dpp::identity::v0::IdentityV0 {
                id: me,
                public_keys: Default::default(),
                balance: 0,
                revision: 0,
            });
            let identities = &mut state.identity_manager;
            (identities.add_identity(identity, 0, id.0, handle.persister())).unwrap();
            let entry = PaymentEntry::new_sent(
                dpp::prelude::Identifier::new([contact; 32]),
                COIN / 4,
                None,
            );
            (identities.managed_identity_mut(&me).unwrap())
                .record_dashpay_payment(txid.to_string(), entry, handle.persister())
                .unwrap();
        });
    };
    for older in [false, true] {
        for (contact, twice, evidence) in [
            (2, false, LockResolution::Sent),
            (2, true, LockResolution::Unknown),
            (3, false, LockResolution::NotSent),
        ] {
            let (wallet, first) = lost(older, 1, OTHER);
            wallet.has_the_contact();
            if twice {
                add_contact_account_of(&wallet.engine, &wallet.session(), wallet.id, [3; 32]);
            }
            let last = wallet.mined.borrow().last().unwrap().1.txid();
            lists(&wallet, last, contact);
            let case = format!("older: {older}, {contact}, {twice}");
            assert_eq!(wallet.evidence(&first), evidence, "{case}");
            assert_eq!(wallet.waits(), evidence == LockResolution::Unknown);
        }
    }
}

/// A pending payment of the other coin to somebody else can't pay the contact.
#[test]
fn a_pending_payment_to_somebody_else_keeps_nobody_waiting() {
    for older in [false, true] {
        let (wallet, first) = lost(older, 2, OTHER);
        wallet.has_the_contact();
        wallet.pays(wallet.coins[1], COIN / 4, OTHER);
        assert_eq!(wallet.evidence(&first), LockResolution::NotSent, "{older}");
        assert!(!wallet.waits());
    }
}

/// A lock ends only where the answer is certain: here where the final payment
/// paid the contact or stayed in the wallet. No clock changes that.
#[test]
fn a_lock_ends_only_once_the_answer_is_certain() {
    use zeroize::Zeroizing;
    let theirs = contact_address(1).to_string();
    let secret = || Some(Zeroizing::new(b"bk".to_vec()));
    for older in [false, true] {
        for (to, evidence) in [
            (&[OTHER][..], LockResolution::Unknown),
            (&[&*theirs], LockResolution::Sent),
            (&[], LockResolution::NotSent),
        ] {
            let wallet = Wallet::new();
            let paid = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
            let pays = vec![(paid.script_pubkey(), COIN / 2)];
            let first = super::super::spend_of(wallet.coins[0], pays);
            let coin = wallet.coins[0];
            let kept = match older {
                true => coin.to_string(),
                false => format!("v2:1,{coin},to {FOREIGN}"),
            };
            let ahead = crate::events::unix_now() + 1_000_000;
            wallet.lock_row_since(&first, &kept, ahead);
            wallet.spent_with(0, to, Some(COIN / 8));
            let file = wallet._dir.path().join("w.dwbackup");
            let (engine, session, id) = (&wallet.engine, wallet.session(), wallet.id);
            let backup = session.backup_wallet(id, file.clone(), secret());
            engine.block_on(backup).unwrap();
            let wipe = (session.vault())
                .authorize(GrantPurpose::Wipe, Some(&id.0), Credential::None)
                .unwrap();
            engine.block_on(session.remove_wallet(id, wipe.id)).unwrap();
            let restore = session.restore_backup(file, secret());
            engine.block_on(restore).unwrap();
            for height in FUNDED_AT..=wallet.tip.get() {
                mined(engine, &session, id, height, wallet.block(height));
            }
            session.hub.settle_rereads();
            drop(session);
            wallet.chain_locked();
            assert_eq!(wallet.lock_row().txid, first.txid().to_string());
            let case = format!("older: {older}, {to:?}");
            assert_eq!(wallet.evidence(&first), evidence, "{case}");
            wallet.restart();
            assert_eq!(wallet.evidence(&first), evidence, "{case}, a start later");
            assert_eq!(wallet.waits(), evidence == LockResolution::Unknown);
        }
    }
}

/// While the app lacks when the lock was made or the wallet added, only a
/// certain answer ends the lock.
#[test]
fn a_check_without_the_times_frees_nobody() {
    for older in [false, true] {
        let (wallet, first) = lost(older, 1, OTHER);
        wallet.has_the_contact();
        let session = wallet.session();
        let name = session.hub.name_of(&wallet.id).unwrap();
        let without = crate::events::WalletName {
            created_at: None,
            ..name.clone()
        };
        session.hub.set_name(wallet.id, without);
        assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "{older}");
        assert!(wallet.waits());
        session.hub.set_name(wallet.id, name);
        session.platform.payments.forget(&wallet.id);
        assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "{older}");
        wallet
            .engine
            .block_on(session.load_payment_locks(wallet.id));
        assert!(!wallet.waits());
    }
}

/// Only what became of its own coins settles a payment: another one to the same
/// address says nothing about it.
#[test]
fn a_payment_of_other_coins_to_the_same_address_says_nothing() {
    for older in [false, true] {
        for closed in [false, true] {
            let wallet = Wallet::new();
            wallet.has_the_contact();
            let to = contact_address(0);
            let pays = vec![(to.script_pubkey(), COIN / 2)];
            let first = super::super::spend_of(wallet.coins[0], pays);
            wallet.lock_contact_at(&first, (!older).then(|| to.clone()));
            wallet.spent_with(1, &[&to.to_string()], Some(COIN / 8));
            wallet.chain_locked();
            if closed {
                wallet.restart();
            }
            let case = format!("older: {older}, closed: {closed}");
            assert_eq!(wallet.evidence(&first), LockResolution::Unknown, "{case}");
            assert!(wallet.waits(), "{case}");
            wallet.spent_with(0, &[OTHER], Some(COIN / 8));
            wallet.chain_locked();
            assert_eq!(wallet.evidence(&first), LockResolution::NotSent, "{case}");
            assert!(!wallet.waits(), "{case}");
        }
    }
}
