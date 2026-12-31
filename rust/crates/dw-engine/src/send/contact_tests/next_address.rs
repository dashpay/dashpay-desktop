//! Which address the next payment to a contact goes to
//! (`platform/contact_addresses.rs`).

use dashcore::BlockHash;
use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
use platform_wallet::spv::HeaderLookup;

use super::*;
use crate::history::TxEntry;
use crate::kill9;

/// A payment to Bob: where it went, by the index of his address, and what.
struct Sent {
    index: u32,
    tx: Transaction,
}

impl Fixture {
    /// Bob's account and contact stored, as an accept leaves them.
    fn stored(&self, incoming: ContactRequest, xpub: ExtendedPubKey) {
        let stamp = incoming.account_reference;
        self.store_bobs_contact(incoming.clone(), None);
        self.store(self.bobs_account(xpub));
        self.store_bobs_contact(incoming.clone(), Some(stamp));
        self.build_paying_account(BOB, xpub);
        self.with_me(move |me| me.apply_established_contact(bobs_contact(incoming, Some(stamp))));
    }

    /// The app is closed and opened again.
    fn starts(&mut self) {
        let (stamp, _) = self.bobs_stamp();
        self.relaunch();
        self.bobs_account_built_from(Some(stamp));
        self.verify_contacts();
    }

    fn index_from(&self, xpub: ExtendedPubKey, address: &str) -> u32 {
        (0..200)
            .find(|i| address_at(xpub, *i).to_string() == address)
            .expect("an address of the contact's")
    }

    /// A payment to Bob of the coin `seed`, which `net` ends.
    fn pays_bob(&self, seed: u8, net: Net) -> Sent {
        self.credit(seed, COIN);
        let d = self.draft(BOB);
        Seam::install(&d, net);
        let p = self.prepare(&d).unwrap();
        let sent = Sent {
            index: self.index_from(self.bobs_paying_xpub().unwrap(), &paid(&p)),
            tx: p.transaction().unwrap(),
        };
        let coins = p.summary().inputs.clone();
        let ended = self.engine.block_on(d.broadcast(p));
        assert_eq!(ended.is_ok(), net == Net::Accept);
        coins.iter().for_each(|i| self.see_spent(i.outpoint));
        sent
    }

    /// Where the next payment to Bob would go; none goes out.
    fn next(&self) -> u32 {
        self.credit(250, COIN);
        let d = self.draft(BOB);
        let p = self.prepare(&d).unwrap();
        let next = self.index_from(self.bobs_paying_xpub().unwrap(), &paid(&p));
        self.engine.block_on(d.abandon(p)).unwrap();
        next
    }

    /// The address a payment to Bob is given; past the questions about earlier
    /// ones.
    fn offered(&self) -> u32 {
        let (s, w) = (Arc::clone(&self.session), self.wallet);
        let address = self.with_wallet(move |wallet| async move {
            let pair = (id(ME), id(BOB));
            let crypto = s.background_crypto(w).await;
            s.next_contact_address(w, &wallet, pair, crypto.as_ref())
                .await
        });
        let xpub = self.bobs_paying_xpub().unwrap();
        self.index_from(xpub, &address.unwrap().to_string())
    }

    /// The history as the wallet's own events fill it.
    fn history(&self, of: &[&Sent], context: TransactionContext, abandoned: bool) {
        (self.session.hub.history).with_wallet(self.wallet, |h| {
            for (n, sent) in of.iter().enumerate() {
                let entry = TxEntry {
                    tx: sent.tx.clone(),
                    context: context.clone(),
                    instant_locked: false,
                    first_seen: Some(1_000 + n as u64),
                    own_inputs: Default::default(),
                    abandoned,
                };
                h.txs.insert(sent.tx.txid(), entry);
            }
        });
    }

    fn in_blocks(&self, of: &[&Sent]) {
        let block = BlockInfo::new(100, BlockHash::from_byte_array([9; 32]), 1);
        self.history(of, TransactionContext::InBlock(block), false);
    }

    fn unconfirmed(&self, of: &[&Sent]) {
        self.history(of, TransactionContext::Mempool, false);
    }

    fn abandons(&self, of: &[&Sent]) {
        self.history(of, TransactionContext::Mempool, true);
    }

    fn forgets(&self, of: &[&Sent]) {
        (self.session.hub.history).with_wallet(self.wallet, |h| {
            of.iter().for_each(|s| drop(h.txs.remove(&s.tx.txid())));
        });
    }

    /// The next payments to Bob, each in a block at once.
    fn paid_in_blocks(&self, seed: u8, count: u8) -> Vec<Sent> {
        (0..count)
            .map(|n| {
                let sent = self.pays_bob(seed + n, Net::Accept);
                self.in_blocks(&[&sent]);
                sent
            })
            .collect()
    }

    fn payout_addresses(&self) -> Vec<String> {
        let w = self.wallet.to_string();
        let rows = (self.engine)
            .block_on(self.session.appdb_op(move |db| db.dp_contact_payouts(&w)))
            .unwrap();
        rows.into_iter().map(|r| r.address).collect()
    }
}

/// The wallet as at a later start.
fn stored_fixture() -> Fixture {
    let mut f = fixture(false);
    f.stored(request(BOB, ME, 2_000_000), contact_xpub(BOB));
    f.starts();
    f
}

fn all(of: &[Sent]) -> Vec<&Sent> {
    of.iter().collect()
}

fn indexes(of: &[Sent]) -> Vec<u32> {
    of.iter().map(|s| s.index).collect()
}

#[test]
fn a_payment_after_a_start_goes_to_the_next_address() {
    let mut f = stored_fixture();
    let sent = f.paid_in_blocks(10, 25);
    assert_eq!(indexes(&sent), (0..25).collect::<Vec<_>>());
    for start in 0..2 {
        f.starts();
        f.in_blocks(&all(&sent));
        assert_eq!(f.next(), 25, "start {start}");
    }
    let later = f.paid_in_blocks(60, 2);
    assert_eq!(indexes(&later), [25, 26]);
}

/// The same for the payments from the Platform and the Shielded balance, and
/// after them.
#[test]
fn each_balance_goes_on_at_the_next_address_after_a_start() {
    let mut f = stored_fixture();
    let sent = f.paid_in_blocks(10, 2);
    let paid_to = |f: &Fixture| {
        let mut to: Vec<u32> = (f.payout_addresses().iter())
            .map(|a| f.index_from(contact_xpub(BOB), a))
            .collect();
        to.sort();
        to
    };
    f.starts();
    f.in_blocks(&all(&sent));
    let (net, _) = f.funded(payout::DASH);
    let grant = f.op_grant(payout::DASH);
    f.paid(&net, BOB, payout::PAY, &grant).unwrap();
    assert_eq!(paid_to(&f), [2]);
    drop(net);

    f.starts();
    f.in_blocks(&all(&sent));
    let lib = f.hooked();
    f.shielded(&lib, BOB, &f.credits_grant()).unwrap();
    assert_eq!(paid_to(&f), [2, 3]);
    drop(lib);

    f.starts();
    f.in_blocks(&all(&sent));
    assert_eq!(f.next(), 4);
}

/// Payments to an account that the contact replaced say nothing of the
/// addresses of the one they have now.
#[test]
fn a_new_account_of_the_contact_starts_at_its_first_address() {
    let mut f = stored_fixture();
    let before = f.paid_in_blocks(10, 3);
    f.stored(bobs_rotated_request(), contact_xpub(CAROL));
    f.verify_contacts();
    assert_eq!(f.next(), 0);
    let after = f.paid_in_blocks(20, 2);
    assert_eq!(indexes(&after), [0, 1]);
    f.starts();
    f.in_blocks(&all(&before));
    f.in_blocks(&all(&after));
    assert_eq!(f.next(), 2);
}

/// What the scan finds is enough, whatever the wallet kept.
#[test]
fn payments_found_by_a_scan_count() {
    let f = stored_fixture();
    let sent = f.paid_in_blocks(10, 12);
    let g = stored_fixture();
    assert_eq!(g.next(), 0);
    let pair = (id(ME), id(BOB));
    let reserved = g.reserved(BOB).unwrap();
    (g.session.platform.payments).drop_reserved(g.wallet, pair, &reserved);
    g.in_blocks(&all(&sent));
    assert_eq!(g.next(), 12);
}

/// Two identities of one wallet, each with a contact of its own.
#[test]
fn each_identitys_contact_has_its_own_addresses() {
    const OTHER_ME: u8 = 5;
    let mut f = stored_fixture();
    let bobs = f.paid_in_blocks(10, 3);
    let add = |f: &Fixture| {
        let xpub = contact_xpub(CAROL);
        let account_type = AccountType::DashpayExternalAccount {
            index: key_wallet::ChildIndex::ZERO,
            user_identity_id: [OTHER_ME; 32],
            friend_identity_id: [CAROL; 32],
        };
        let managed = ManagedCoreFundsAccount::from_account(&key_wallet::Account {
            parent_wallet_id: Some(f.wallet.0),
            account_type,
            network: dashcore::Network::Regtest,
            account_xpub: xpub,
            is_watch_only: true,
        });
        let (manager, wallet) = (f.session.manager().unwrap(), f.wallet);
        f.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (w, info) = wm.get_wallet_mut_and_info_mut(&wallet.0).unwrap();
            w.add_account(account_type, Some(xpub)).unwrap();
            (info.core_wallet.accounts)
                .insert_funds_bearing_account(managed.unwrap())
                .unwrap();
        });
    };
    let next = |f: &Fixture, me: u8, them: u8| {
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let address = f.with_wallet(move |wallet| async move {
            let pair = (id(me), id(them));
            let crypto = s.background_crypto(w).await;
            s.next_contact_address(w, &wallet, pair, crypto.as_ref())
                .await
        });
        f.index_from(contact_xpub(them), &address.unwrap().to_string())
    };
    add(&f);
    let both = |f: &Fixture| (next(f, OTHER_ME, CAROL), next(f, ME, BOB));
    assert_eq!(both(&f), (0, 3));
    f.starts();
    f.in_blocks(&all(&bobs));
    add(&f);
    assert_eq!(both(&f), (0, 3));
}

/// An address that was only reserved is the next one again after a start,
/// however often.
#[test]
fn a_reserved_address_is_offered_again_after_a_start() {
    let mut f = stored_fixture();
    let sent = f.paid_in_blocks(10, 2);
    for _ in 0..12 {
        assert_eq!(f.next(), 2);
        f.starts();
        f.in_blocks(&all(&sent));
    }
}

/// While no payment is in a block, the eleventh goes where the oldest one did:
/// the contact's wallet might not watch an address further out.
#[test]
fn no_payment_goes_past_what_the_contacts_wallet_watches() {
    let mut f = stored_fixture();
    let open: Vec<Sent> = (0..10).map(|n| f.pays_bob(10 + n, Net::Accept)).collect();
    assert_eq!(indexes(&open), (0..10).collect::<Vec<_>>());
    // Their records come later than the next payment.
    assert_eq!(f.next(), 0);
    f.starts();
    let newest_first: Vec<&Sent> = open.iter().rev().collect();
    f.unconfirmed(&newest_first);
    assert_eq!(f.next(), 9, "the oldest open one");
    f.starts();
    f.unconfirmed(&all(&open));
    f.abandons(&[&open[4], &open[6]]);
    assert_eq!(f.offered(), 4, "one that was abandoned");
    f.starts();
    f.unconfirmed(&all(&open));
    f.in_blocks(&[&open[0]]);
    assert_eq!(f.next(), 10, "the 10th past one in a block");
    let last = f.pays_bob(40, Net::Accept);
    let mut now = all(&open);
    now.push(&last);
    f.unconfirmed(&now);
    f.in_blocks(&[&open[0]]);
    assert_eq!(f.next(), 1, "never the 11th past it");
    // Its block was replaced.
    f.starts();
    f.unconfirmed(&all(&open));
    f.abandons(&[&open[8]]);
    assert_eq!(f.offered(), 8, "it no longer counts as in a block");
}

/// Payments that take an address at the same moment, on several threads, get
/// one each.
#[test]
fn payments_at_the_same_moment_take_one_address_each() {
    let f = stored_fixture();
    for round in 0..2 {
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let taken = f.with_wallet(move |wallet| async move {
            let pair = (id(ME), id(BOB));
            let all = [(); 5].map(|()| {
                let (s, wallet) = (Arc::clone(&s), Arc::clone(&wallet));
                tokio::spawn(async move {
                    let crypto = s.background_crypto(w).await;
                    (s.next_contact_address(w, &wallet, pair, crypto.as_ref())
                        .await)
                        .unwrap()
                })
            });
            let mut taken = Vec::new();
            for one in all {
                taken.push(one.await.unwrap());
            }
            taken
        });
        let mut taken: Vec<u32> = (taken.iter())
            .map(|a| f.index_from(contact_xpub(BOB), &a.to_string()))
            .collect();
        taken.sort();
        assert_eq!(taken, (5 * round..5 * round + 5).collect::<Vec<_>>());
    }
}

/// A payout that takes an address after a payment read what is known of the
/// earlier ones, and before it chose, counts for it.
#[test]
fn a_payment_that_comes_in_between_counts() {
    let f = stored_fixture();
    f.credit(10, COIN);
    let d = f.draft(BOB);
    let held = f.prepare_held_at(&d, Point::Known, || assert_eq!(f.offered(), 0));
    held.unwrap();
    assert_eq!(f.reserved(BOB).unwrap(), address_at(contact_xpub(BOB), 1));
}

/// So does a payment that the library recorded and the history doesn't have
/// yet, as one from a phone with the same phrase.
#[test]
fn a_payment_that_only_the_library_saw_counts() {
    let f = stored_fixture();
    f.block_pays(150, 0);
    f.block_pays(151, 1);
    (f.session.hub.history).with_wallet(f.wallet, |h| h.txs.clear());
    assert_eq!(f.offered(), 2);
}

/// A contact whose newest request came through a key exchange gives no address
/// in the Dash chain: the account of the request it replaced isn't paid. Nor is
/// one without an account.
#[test]
fn a_contact_without_a_dash_address_is_refused() {
    for replaced in [true, false] {
        let f = stored_fixture();
        match replaced {
            true => {
                let newest = ContactRequest::new(id(BOB), id(ME), 0, 0, 1, Vec::new(), 0, 9);
                assert!(newest.came_through_key_exchange());
                f.with_me(move |me| me.apply_established_contact(bobs_contact(newest, None)));
            }
            false => f.tear_down_paying_account(BOB),
        }
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let refused = f.with_wallet(move |wallet| async move {
            let crypto = s.background_crypto(w).await;
            let pair = (id(ME), id(BOB));
            s.next_contact_address(w, &wallet, pair, crypto.as_ref())
                .await
        });
        let refused = refused.unwrap_err().to_string();
        assert!(
            refused.contains("no address to pay the contact at"),
            "{refused}"
        );
        let drawn = (f.session.platform.payments).drawn(f.wallet, (id(ME), id(BOB)));
        assert!(drawn.is_empty() && f.reserved(BOB).is_none());
    }
}

/// The app is killed again and again after an address was taken and before
/// anything was paid: the next payment is still one that Bob's wallet watches,
/// and that this one watches too.
#[test]
fn kills_before_the_payment_leave_no_gap() {
    let mut f = stored_fixture();
    let sent = f.paid_in_blocks(10, 12);
    let watched = |f: &Fixture, address: &Address| {
        let (manager, w) = (f.session.manager().unwrap(), f.wallet);
        let script = address.script_pubkey();
        use platform_wallet::key_wallet_manager::WalletInterface as _;
        f.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            (wm.monitored_script_pubkeys_for(&w.0)).contains(&script)
        })
    };
    for kill in 0..12 {
        f.starts();
        f.in_blocks(&all(&sent));
        assert_eq!(f.offered(), 12, "kill {kill}");
        assert!(watched(&f, &address_at(contact_xpub(BOB), 12)), "{kill}");
    }
    // The same at their new account.
    f.stored(bobs_rotated_request(), contact_xpub(CAROL));
    f.verify_contacts();
    let after = f.paid_in_blocks(60, 11);
    for kill in 0..3 {
        assert_eq!(f.offered(), 11, "kill {kill}, at the new account");
        assert!(watched(&f, &address_at(contact_xpub(CAROL), 11)), "{kill}");
        f.starts();
        f.in_blocks(&all(&sent));
        f.in_blocks(&all(&after));
    }
}

/// Where the store takes no mark, no address is handed out, and the next one is
/// the same.
#[test]
fn an_address_that_is_not_stored_is_not_taken() {
    let f = stored_fixture();
    let refuse = |sql: &str| {
        let db = f.session.data_dir().join(crate::session::WALLET_DB_FILE);
        (rusqlite::Connection::open(&db).unwrap())
            .execute_batch(sql)
            .unwrap();
    };
    refuse(
        "CREATE TRIGGER no_marks BEFORE UPDATE ON core_address_pool \
         BEGIN SELECT RAISE(ABORT, 'full'); END",
    );
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let refused = f.with_wallet(move |wallet| async move {
        let crypto = s.background_crypto(w).await;
        let pair = (id(ME), id(BOB));
        s.next_contact_address(w, &wallet, pair, crypto.as_ref())
            .await
    });
    assert_eq!(refused.unwrap_err().code(), "storage");
    let marked = f.with_wallet(|wallet| async move {
        let state = wallet.state().await;
        let accounts = &state.core_wallet.accounts.dashpay_external_accounts;
        let pools = accounts[&paying_account_key(BOB)]
            .managed_account_type()
            .address_pools();
        (pools.iter()).any(|pool| pool.addresses().values().any(|a| a.is_used()))
    });
    assert!(!marked, "nor is it marked in memory");
    refuse("DROP TRIGGER no_marks");
    assert_eq!(f.offered(), 0);
}

/// An address that no payment was given comes before a used one. One that a
/// payment was given doesn't, whether that went out or not.
#[test]
fn an_address_that_no_payment_was_given_comes_first() {
    let f = stored_fixture();
    let pair = (id(ME), id(BOB));
    let payments = &f.session.platform.payments;
    let drops = |f: &Fixture| payments.drop_reserved(f.wallet, pair, &f.reserved(BOB).unwrap());
    // Refused at the second look at the contact, before it was kept.
    assert_eq!(f.offered(), 0);
    // Signed for, and dropped.
    assert_eq!(f.next(), 1);
    drops(&f);
    let open: Vec<Sent> = (0..8).map(|n| f.pays_bob(10 + n, Net::Accept)).collect();
    assert_eq!(indexes(&open), (2..10).collect::<Vec<_>>());
    f.unconfirmed(&all(&open));
    let last = f.pays_bob(40, Net::Accept);
    assert_eq!(last.index, 0);
    // It went out just now: before its record is there, and after.
    assert_eq!(f.next(), 2);
    drops(&f);
    f.unconfirmed(&[&last]);
    f.unconfirmed(&all(&open));
    f.abandons(&[&open[2]]);
    assert_eq!(f.offered(), 4);
}

/// Two payments never go out to one address in a run, but where no other is
/// left within what the contact's wallet watches. Two that are prepared at once
/// share it, and only one of them goes out.
#[test]
fn two_payments_never_go_out_to_one_address() {
    let f = stored_fixture();
    f.credit(10, COIN);
    f.credit(11, COIN);
    let [first, second] = [(); 2].map(|()| {
        let d = f.draft(BOB);
        Seam::install(&d, Net::Accept);
        d
    });
    let [a, b] = [&first, &second].map(|d| f.prepare(d).unwrap());
    assert_eq!(paid(&a), paid(&b));
    let coins = [&a, &b].map(|p| p.summary().inputs.clone()).concat();
    f.engine.block_on(first.broadcast(a)).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(second.broadcast(b))),
        SendFailure::PreparedTxSpent
    );
    coins.iter().for_each(|i| f.see_spent(i.outpoint));
    assert_eq!(f.next(), 1);
}

/// Where one address was used again, an older payment prepared for it can go
/// out in place of the newer one, but not beside it.
#[test]
fn of_an_older_and_a_newer_payment_to_one_address_only_one_goes_out() {
    for older_first in [true, false] {
        let f = stored_fixture();
        let open: Vec<Sent> = (0..9).map(|n| f.pays_bob(10 + n, Net::Accept)).collect();
        f.unconfirmed(&all(&open));
        let prepared = |seed: u8| {
            f.credit(seed, COIN);
            let d = f.draft(BOB);
            Seam::install(&d, Net::Accept);
            let p = f.prepare(&d).unwrap();
            assert_eq!(paid(&p), f.contact_address(BOB, 9).to_string());
            (d, p)
        };
        let goes_out = |(d, p): (Arc<TxDraft>, Arc<PreparedTx>)| {
            let sent = Sent {
                index: 9,
                tx: p.transaction().unwrap(),
            };
            let coins = p.summary().inputs.clone();
            let ended = f.engine.block_on(d.broadcast(p));
            if ended.is_ok() {
                coins.iter().for_each(|i| f.see_spent(i.outpoint));
            }
            ended.map(|_| sent)
        };
        let [first, older] = [30, 31].map(prepared);
        let first = goes_out(first).unwrap();
        // The longest open one: its address is next again.
        f.unconfirmed(&std::iter::once(&first).chain(&open).collect::<Vec<_>>());
        let newer = prepared(32);
        let (one, other) = match older_first {
            true => (older, newer),
            false => (newer, older),
        };
        goes_out(one).unwrap();
        let refused = goes_out(other).map(|_| ());
        assert_eq!(
            send_failure(refused),
            SendFailure::PreparedTxSpent,
            "the older one first: {older_first}"
        );
    }
}

impl Fixture {
    /// Payouts to Bob that were proved sent at `since`, one to each of his
    /// addresses at `indexes`.
    fn paid_out(&self, indexes: std::ops::Range<u32>, since: u64) {
        for index in indexes {
            let source = ["platform", "shielded"][index as usize % 2];
            let reference = format!("payout-{index}");
            let row = dw_appdb::DpContactPayoutRow {
                address: self.contact_address(BOB, index).to_string(),
                since,
                ..self.payout(BOB, source, &reference, None)
            };
            assert_eq!(self.write_payout(row), None);
            let w = self.wallet.to_string();
            let sent = (self.session)
                .appdb_op(move |db| db.settle_dp_contact_payout(&w, &reference, "sent"));
            assert!(self.engine.block_on(sent).unwrap());
        }
    }

    /// The scan reads a block at `height` that pays Bob at `index`, by a
    /// transaction of no wallet here.
    fn block_pays(&self, height: u32, index: u32) -> BlockHash {
        let tx = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([index as u8 + 1; 32]), 0),
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: 4_000,
                script_pubkey: self.contact_address(BOB, index).script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let hash = crate::mempool_sync_tests::block_with(vec![tx.clone()]).block_hash();
        crate::mempool_sync_tests::mined(
            &self.engine,
            &self.session,
            self.wallet,
            height,
            vec![tx],
        );
        self.session.hub.settle_rereads();
        hash
    }

    /// What the person sees of the payments to Bob: his activity, the wallet's
    /// history and its balance.
    fn shown(&self) -> (Vec<String>, Vec<Txid>, u64) {
        let history = (self.session.hub.history)
            .read_wallet(&self.wallet, |h| h.txs.keys().copied().collect());
        let balance =
            self.with_wallet(|w| async move { w.state().await.core_wallet.balance.total() });
        (self.activity(BOB), history, balance)
    }

    /// The header chain has `hash` at `height`.
    fn header_at(&self, height: u32, hash: BlockHash) {
        (self.session.hub).attach_headers(Arc::new(move |h| {
            Box::pin(async move { (h == height).then_some(hash) })
        }));
    }
}

const NOW: u64 = 1_800_000_000;

/// Payouts that no block has yet keep the app within what the contact's wallet
/// watches, also after a start. Once a block has one, the addresses go on from
/// there.
#[test]
fn payouts_go_no_further_ahead_until_a_block_has_them() {
    let mut f = stored_fixture();
    f.paid_out(0..10, NOW);
    for start in 0..2 {
        // However long ago they were made.
        (f.session.hub.tracker()).set_tip_time(500, Some(NOW + 400 * 24 * 60 * 60));
        assert_eq!(f.offered(), 0, "start {start}: the oldest again");
        f.starts();
    }
    // One more goes out: to the oldest one's address, not past them.
    let (net, _) = f.funded(payout::DASH);
    let grant = f.op_grant(payout::DASH);
    f.paid(&net, BOB, payout::PAY, &grant).unwrap();
    drop(net);
    let paid_to = f.payout_addresses();
    assert_eq!(paid_to.len(), 11);
    let index = |to: &String| f.index_from(contact_xpub(BOB), to);
    assert!(paid_to.iter().map(index).all(|index| index < 10));
    f.starts();
    assert!(f.offered() < 10);

    let hash = f.block_pays(150, 3);
    for start in 0..2 {
        assert_eq!(f.offered(), 10, "start {start}");
        f.starts();
    }
    // A second one pays the same address, and the chain has another in its
    // place: the first still counts.
    let other = BlockHash::from_byte_array([7; 32]);
    f.header_at(150, hash);
    f.block_pays(151, 3);
    f.header_at(151, other);
    assert!(f.offered() >= 10);
    f.header_at(150, other);
    assert!(f.offered() < 10);
    f.header_at(150, hash);
    assert!(f.offered() >= 10);
}

/// A payout's block counts also where it comes after a start, at an address
/// past the first ones.
#[test]
fn a_payouts_block_counts_after_a_start() {
    let mut f = stored_fixture();
    f.paid_out(0..10, NOW);
    f.block_pays(150, 9);
    let (net, _) = f.funded(payout::DASH);
    let grant = f.op_grant(payout::DASH);
    f.paid(&net, BOB, payout::PAY, &grant).unwrap();
    drop(net);
    let tenth = f.contact_address(BOB, 10);
    assert!(f.payout_addresses().contains(&tenth.to_string()));

    f.starts();
    assert!(f.bobs_pool_holds(tenth.clone()));
    // His account is built again after a start.
    f.stored(request(BOB, ME, 2_000_000), contact_xpub(BOB));
    assert!(!f.bobs_pool_holds(tenth.clone()));
    {
        let manager = f.session.manager().unwrap();
        (f.engine).block_on(f.session.reconcile_rescan(&manager, f.wallet));
    }
    assert!(f.bobs_pool_holds(tenth));
    f.paid_out(11..20, NOW);
    assert!(f.offered() < 20, "its block isn't there yet");
    f.starts();
    let shown = f.shown();
    f.block_pays(160, 10);
    assert_eq!(f.shown(), shown, "the payout is all that is shown");
    assert_eq!(f.offered(), 20);
}

/// Ten payouts and no block known for any: the next payment goes to the oldest
/// one's address, and once a block has it the one after goes to a new one. So
/// it is from each balance, also with a start in between.
#[test]
fn a_payment_to_a_used_address_leads_on_to_new_ones() {
    for (dash, start) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("from the Dash wallet: {dash}, a start in between: {start}");
        let mut f = stored_fixture();
        f.paid_out(0..10, NOW);
        let sent = if dash {
            let sent = f.pays_bob(10, Net::Accept);
            f.unconfirmed(&[&sent]);
            assert_eq!(sent.index, 0, "{case}");
            Some(sent)
        } else {
            let (net, _) = f.funded(payout::DASH);
            let grant = f.op_grant(payout::DASH);
            f.paid(&net, BOB, payout::PAY, &grant).unwrap();
            let first = f.contact_address(BOB, 0).to_string();
            let to_first = f.payout_addresses().iter().filter(|a| **a == first).count();
            assert_eq!(to_first, 2, "{case}");
            None
        };
        if start {
            f.starts();
        }
        if let Some(sent) = &sent {
            f.unconfirmed(&[sent]);
        }
        assert!(f.offered() < 10, "{case}: in no block yet");
        if start {
            f.starts();
        }
        match &sent {
            Some(sent) => f.in_blocks(&[sent]),
            None => {
                f.block_pays(150, 0);
            }
        }
        assert_eq!(f.offered(), 10, "{case}");
        if start {
            f.starts();
            if let Some(sent) = &sent {
                f.in_blocks(&[sent]);
            }
            assert_eq!(f.offered(), 10, "{case}");
        }
    }
}

/// A payout's block counts only while the chain has it. Where the header can't
/// be read now, as at a start before the headers are there, it stays as it was.
#[test]
fn a_payouts_block_counts_while_the_chain_has_it() {
    let mut f = stored_fixture();
    f.paid_out(0..10, NOW);
    let hash = f.block_pays(150, 3);
    let chain = |f: &Fixture, header: HeaderLookup| {
        (f.session.hub).attach_header_source(Arc::new(move |_| {
            let header = header.clone();
            Box::pin(async move { header })
        }));
    };
    for (header, counts) in [
        (HeaderLookup::Found(hash), true),
        (HeaderLookup::Absent, false),
        (HeaderLookup::Unreadable("not now".into()), true),
        (HeaderLookup::NoSource, true),
        (
            HeaderLookup::Found(BlockHash::from_byte_array([7; 32])),
            false,
        ),
    ] {
        f.starts();
        assert_eq!(f.offered(), 10, "a start, before the headers are there");
        f.starts();
        chain(&f, header.clone());
        assert_eq!(f.offered() == 10, counts, "{header:?}");
        assert!(counts || f.offered() < 10, "{header:?}");
    }
}

/// What says of a payout that was not carried out whether it was signed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Signed {
    Yes,
    No,
    /// Its record doesn't read.
    Unread,
    /// It came with a backup.
    Restored,
}

impl Fixture {
    /// A payout to Bob at `index` that ended not carried out.
    fn not_carried_out(&self, index: u32, source: &str, signed: Signed) {
        let (w, reference) = (self.wallet.to_string(), format!("payout-{index}"));
        let shielded = source == "shielded";
        let hash = (shielded && signed != Signed::No).then_some([8; 32]);
        let row = dw_appdb::DpContactPayoutRow {
            address: self.contact_address(BOB, index).to_string(),
            ..self.payout(BOB, source, &reference, hash)
        };
        assert_eq!(self.write_payout(row), None);
        if let Some(hash) = hash {
            self.write_artifact(hash);
            let status = dw_appdb::dispatch::ArtifactStatus::NotExecuted;
            let (leases, wallet) = (Arc::clone(&self.session.leases), self.wallet);
            let settled = self.engine.block_on(async move {
                (leases.settle_shielded_artifact(wallet, hash, status, None, false)).await
            });
            assert!(settled.is_ok());
        }
        let scope = dw_appdb::local_scope(&w);
        let key = crate::platform::payment_locks::move_key(&reference);
        let record = match signed {
            Signed::Unread => "x".to_owned(),
            _ => serde_json::json!({
                "id": reference, "inputs": [], "credits": 1, "fee_credits": 1,
                "expected_duffs": 1, "to": "", "at": 1, "state": "failed",
                "signed": signed != Signed::No,
            })
            .to_string(),
        };
        let done = self.session.appdb_op(move |db| {
            if !shielded {
                db.set_setting(&scope, &key, Some(&record))?;
            }
            if signed == Signed::Restored {
                db.set_setting(&scope, &dw_appdb::dp_payout_marker(&reference), None)?;
            }
            db.settle_dp_contact_payout(&w, &reference, "not_sent")
        });
        assert!(self.engine.block_on(done).unwrap());
    }
}

/// Payouts that were signed and proved not carried out keep their addresses
/// used, also after a start, and none of them counts as in a block: ten in a
/// row lead to one address used again.
#[test]
fn payouts_not_carried_out_keep_their_addresses() {
    let mut f = stored_fixture();
    f.not_carried_out(0, "shielded", Signed::Yes);
    (1..10).for_each(|index| f.not_carried_out(index, "platform", Signed::Yes));
    for start in 0..2 {
        assert_eq!(f.offered(), 0, "start {start}");
        f.starts();
    }
    let scope = dw_appdb::local_scope(&f.wallet.to_string());
    let block = format!("150:{}", BlockHash::from_byte_array([7; 32]));
    let noted = (f.session)
        .appdb_op(move |db| db.set_setting(&scope, "payout_block:payout-3", Some(&block)));
    f.engine.block_on(noted).unwrap();
    assert!(f.offered() < 10, "with a block noted for one");
}

/// One that nothing was signed for gives its address back; where that can't be
/// told, it stays used. One whose address doesn't read is in nobody's way.
#[test]
fn a_payout_not_carried_out_gives_its_address_back_if_nothing_was_signed() {
    for (source, signed, next) in [
        ("platform", Signed::No, 0),
        ("shielded", Signed::No, 0),
        ("platform", Signed::Yes, 1),
        ("shielded", Signed::Yes, 1),
        ("platform", Signed::Unread, 1),
        ("platform", Signed::Restored, 1),
        ("shielded", Signed::Restored, 1),
    ] {
        let mut f = stored_fixture();
        f.not_carried_out(0, source, signed);
        for start in 0..2 {
            assert_eq!(f.offered(), next, "{source}, {signed:?}, start {start}");
            f.starts();
        }
        let damaged = "UPDATE dp_contact_payout SET address = 'x'";
        assert_eq!(f.sqlite().execute(damaged, []).unwrap(), 1);
        f.starts();
        assert_eq!(f.offered(), 0, "{source}, {signed:?}, its address unread");
    }
}

/// Payouts and payments from the Dash wallet count together.
#[test]
fn payouts_and_payments_share_what_is_watched() {
    let mut f = stored_fixture();
    f.paid_out(0..5, NOW);
    let sent: Vec<Sent> = (0..5).map(|n| f.pays_bob(10 + n, Net::Accept)).collect();
    assert_eq!(indexes(&sent), [5, 6, 7, 8, 9]);
    for start in 0..2 {
        f.unconfirmed(&all(&sent));
        assert!(f.offered() < 10, "start {start}: none is in a block");
        f.starts();
    }
    f.unconfirmed(&all(&sent));
    f.in_blocks(&[&sent[0]]);
    assert_eq!(f.offered(), 10);
}

/// A history that lacks a payment: the wallet's own marks count too, also of
/// an address that was only reserved.
#[test]
fn a_history_that_is_not_whole_uses_the_wallets_marks() {
    let mut f = stored_fixture();
    let sent = f.paid_in_blocks(10, 3);
    f.starts();
    f.forgets(&all(&sent));
    assert_eq!(f.next(), 0, "nothing says that they were paid");
    let cases = [(true, true), (false, true), (false, false)];
    for ((loaded, incomplete), next) in cases.into_iter().zip(3..) {
        f.starts();
        f.forgets(&all(&sent));
        (f.session.hub.history).with_wallet(f.wallet, |h| {
            h.loaded = loaded;
            h.load_incomplete = incomplete;
        });
        assert_eq!(f.next(), next, "{loaded}, {incomplete}");
    }
}

/// How a wallet comes into the app.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Added {
    Created,
    Imported,
    /// Removed, and back from its recovery phrase.
    FromThePhrase,
    FromABackup,
}

/// A wallet that was added in this session has loaded no history yet: its
/// payments go out at once all the same, each to an address of its own. After
/// the next start one that was only taken is offered again.
#[test]
fn a_wallet_added_now_pays_each_address_once() {
    for added in [
        Added::Created,
        Added::Imported,
        Added::FromThePhrase,
        Added::FromABackup,
    ] {
        let mut f = fixture(false);
        let contact = |f: &Fixture| f.stored(request(BOB, ME, 2_000_000), contact_xpub(BOB));
        let import = |f: &Fixture| {
            let phrase = Zeroizing::new(PHRASE.as_bytes().to_vec());
            let options = ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            };
            let import = (f.session).import_wallet(phrase, Zeroizing::new(Vec::new()), options);
            assert_eq!(f.engine.block_on(import).unwrap(), f.wallet);
        };
        let remove = |f: &Fixture| {
            let wipe = f.grant(GrantPurpose::Wipe);
            let removed = f.session.remove_wallet(f.wallet, wipe);
            f.engine.block_on(removed).unwrap();
        };
        let mut before = Vec::new();
        if added == Added::Created {
            // Two wallets never have one identity.
            remove(&f);
            let created = f.engine.block_on(f.session.create_wallet(12)).unwrap();
            f.wallet = created.wallet_id;
            f.give_me();
        }
        if matches!(added, Added::FromThePhrase | Added::FromABackup) {
            contact(&f);
            before = f.paid_in_blocks(10, 2);
            let file = f._dir.as_ref().unwrap().path().join("w.dwbackup");
            let secret = || Some(Zeroizing::new(b"bk".to_vec()));
            let backup = f.session.backup_wallet(f.wallet, file.clone(), secret());
            f.engine.block_on(backup).unwrap();
            remove(&f);
            match added {
                Added::FromABackup => {
                    let restored = f.session.restore_backup(file, secret());
                    f.engine.block_on(restored).unwrap();
                }
                _ => import(&f),
            }
            f.give_me();
            f.in_blocks(&all(&before));
        }
        contact(&f);
        f.verify_contacts();
        assert!(!(f.session.hub.history).read_wallet(&f.wallet, |h| h.loaded));

        let first = before.len() as u32;
        let started = Instant::now();
        let sent = f.paid_in_blocks(20, 2);
        assert!(started.elapsed() < Duration::from_secs(5), "{added:?}");
        assert_eq!(indexes(&sent), [first, first + 1], "{added:?}");
        assert_eq!(f.next(), first + 2, "{added:?}");
        for _ in 0..2 {
            f.starts();
            f.in_blocks(&all(&before));
            f.in_blocks(&all(&sent));
            assert!((f.session.hub.history).read_wallet(&f.wallet, |h| h.loaded));
            assert_eq!(f.next(), first + 2, "{added:?}, only taken before");
        }
        assert_eq!(f.pays_bob(30, Net::Accept).index, first + 2, "{added:?}");
    }
}

/// A payout to the contact that doesn't read back may have paid any of their
/// addresses: the marks count. Its address counts whenever that reads.
#[test]
fn a_payout_that_does_not_read_uses_the_wallets_marks() {
    for column in ["address", "contact", "identity"] {
        let mut f = stored_fixture();
        let (net, _) = f.funded(payout::DASH);
        let grant = f.op_grant(payout::DASH);
        f.paid(&net, BOB, payout::PAY, &grant).unwrap();
        drop(net);
        let changed =
            (f.sqlite()).execute(&format!("UPDATE dp_contact_payout SET {column} = 'x'"), []);
        assert_eq!(changed.unwrap(), 1);
        f.starts();
        assert_eq!(f.next(), 1, "{column}");
        // Nor does the store have it.
        let (reserved, pair) = (f.reserved(BOB).unwrap(), (id(ME), id(BOB)));
        (f.session.platform.payments).drop_reserved(f.wallet, pair, &reserved);
        let db = f.session.data_dir().join(crate::session::WALLET_DB_FILE);
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("UPDATE core_address_pool SET used = 0", [])
            .unwrap();
        drop(conn);
        f.starts();
        if column != "address" {
            assert_eq!(f.next(), 1, "{column}");
            continue;
        }
        // Any address may be the one.
        f.credit(200, COIN);
        assert_eq!(platform_error(f.prepare(&f.draft(BOB))), "storage");
        assert!(f.reserved(BOB).is_none());
    }
}

/// A change of Bob's that can't be worked off, and stays.
fn a_stuck_change() -> PendingContactCryptoOp {
    PendingContactCryptoOp::RegisterExternal {
        encrypted_public_key: vec![0; 96],
        our_decryption_key_index: 0,
        contact_encryption_key_index: 0,
    }
}

/// The next address to Bob below the limit, of the app's own call or the
/// library's, and how often what the contacts changed was worked off.
fn next_and_worked_off(f: &Fixture, ours: bool) -> (Result<Address, PlatformError>, u32) {
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    f.with_wallet(move |wallet| async move {
        let pair = (id(ME), id(BOB));
        let crypto = s.background_crypto(w).await.unwrap();
        let address = if ours {
            s.next_contact_address(w, &wallet, pair, Some(&crypto))
                .await
        } else {
            let dashpay = wallet.identity().dashpay();
            (dashpay
                .reserve_payment_address(&pair.0, &pair.1, &crypto)
                .await)
                .map_err(Into::into)
        };
        (address, crypto.asked.load(Ordering::SeqCst))
    })
}

fn works_off(queued: bool, whole: bool, ours: bool) -> u32 {
    let f = fixture(false);
    (f.session.hub.history).with_wallet(f.wallet, |h| h.loaded = whole);
    if queued {
        f.queue_for_bob(a_stuck_change());
    }
    let (address, asked) = next_and_worked_off(&f, ours);
    assert_eq!(address.unwrap(), address_at(contact_xpub(BOB), 0));
    asked
}

/// As often as the library's own call: once, and not at all with none.
#[test]
fn a_new_address_works_the_changes_off_once() {
    for (queued, times) in [(false, 0), (true, 1)] {
        for ours in [false, true] {
            assert_eq!(works_off(queued, true, ours), times, "{queued} {ours}");
        }
    }
}

/// Where the marks count, that comes before they are read.
#[test]
fn the_changes_come_first_where_the_marks_count() {
    assert_eq!(works_off(false, false, true), 0);
    assert_eq!(works_off(true, false, true), 1);
    // Neither works here: the change is what refuses.
    let f = fixture(false);
    (f.session.hub.history).with_wallet(f.wallet, |h| h.loaded = false);
    f.queue_for_bob(a_stuck_change());
    let db = f.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let away = "ALTER TABLE core_address_pool RENAME TO away";
    (rusqlite::Connection::open(&db).unwrap())
        .execute_batch(away)
        .unwrap();
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let refused = f.with_wallet(move |wallet| async move {
        let pair = (id(ME), id(BOB));
        s.next_contact_address(w, &wallet, pair, None).await
    });
    assert_eq!(refused.unwrap_err().code(), "platform.signer_unavailable");
}

/// Where the marks count and the contact has no account yet, no address is
/// taken.
#[test]
fn a_contact_without_an_account_waits_where_the_marks_count() {
    let f = fixture(false);
    f.tear_down_paying_account(BOB);
    f.queue_for_bob(a_stuck_change());
    let (refused, asked) = next_and_worked_off(&f, true);
    assert_eq!(refused.unwrap_err().code(), "platform.context_unavailable");
    assert_eq!(asked, 1, "the library was not asked for an address");
}

/// At the limit too, what the contact changed is worked off before an address
/// is chosen, and one of an account they replaced is never paid.
#[test]
fn a_changed_contact_at_the_limit_is_paid_at_their_new_account() {
    let at_the_limit = |f: Fixture| {
        let open: Vec<Sent> = (0..10).map(|n| f.pays_bob(10 + n, Net::Accept)).collect();
        f.unconfirmed(&all(&open));
        f
    };
    // Nothing can work it off yet: no address is handed out.
    let f = at_the_limit(stored_fixture());
    f.queue_for_bob(a_stuck_change());
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let refused = f.with_wallet(move |wallet| async move {
        let pair = (id(ME), id(BOB));
        s.next_contact_address(w, &wallet, pair, None).await
    });
    assert_eq!(refused.unwrap_err().code(), "platform.signer_unavailable");
    // It is left as it was: the old account is not paid, whatever the setting.
    for (mode, set) in EVERY_RULE {
        let f = at_the_limit(fixture(false));
        set(&f);
        f.bob_rotated_before_the_sweep();
        f.verify_contacts();
        f.queue_for_bob(a_stuck_change());
        f.credit(200, COIN);
        assert_eq!(
            platform_error(f.prepare(&f.draft(BOB))),
            "platform.context_unavailable",
            "{mode}"
        );
        assert!(f.reserved(BOB).is_none(), "{mode}");
    }
    // Once it is worked off, their new account's first address is next.
    let f = at_the_limit(stored_fixture());
    f.stored(bobs_rotated_request(), contact_xpub(CAROL));
    f.verify_contacts();
    assert_eq!(f.next(), 0);
    let reserved = f.reserved(BOB).unwrap();
    assert_eq!(reserved, address_at(contact_xpub(CAROL), 0));
}

/// Neither the history nor the marks: nothing is paid and no address taken.
#[test]
fn a_payment_waits_while_nothing_says_what_was_paid() {
    let mut f = stored_fixture();
    let sent = f.paid_in_blocks(10, 3);
    f.starts();
    f.forgets(&all(&sent));
    (f.session.hub.history).with_wallet(f.wallet, |h| h.load_incomplete = true);
    let db = f.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let rename = |from: &str, to: &str| {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        conn.execute_batch(&sql).unwrap();
    };
    f.credit(200, COIN);
    rename("core_address_pool", "away");
    // Neither is a history that was not loaded yet a way around that.
    for incomplete in [true, false] {
        (f.session.hub.history).with_wallet(f.wallet, |h| {
            h.loaded = false;
            h.load_incomplete = incomplete;
        });
        let d = f.draft(BOB);
        assert_eq!(platform_error(f.prepare(&d)), "storage");
        assert!(f.reserved(BOB).is_none());
    }
    rename("away", "core_address_pool");
    assert_eq!(f.next(), 3);
}

/// Where the history lacks the ten payments past the last one in a block, only
/// the marks say that their addresses are used: the lowest paid one is next. A
/// whole history never comes to that.
#[test]
fn ten_marks_without_a_payment_end_at_the_lowest_address() {
    let mut f = stored_fixture();
    let first = f.paid_in_blocks(10, 1);
    let open: Vec<Sent> = (0..10).map(|n| f.pays_bob(20 + n, Net::Accept)).collect();
    assert_eq!(indexes(&open), (1..11).collect::<Vec<_>>());
    f.starts();
    f.forgets(&all(&open));
    f.in_blocks(&all(&first));
    (f.session.hub.history).with_wallet(f.wallet, |h| h.load_incomplete = true);
    assert_eq!(f.next(), 0);
    f.starts();
    f.unconfirmed(&all(&open));
    f.in_blocks(&all(&first));
    assert_eq!(f.next(), 1);
}

/// The note of a payment that went out holds its transaction, which a start
/// puts into the history. Where that doesn't read, and only there, the marks
/// count.
#[test]
fn a_sent_payment_whose_copy_does_not_read_uses_the_marks() {
    for damaged in [false, true] {
        let mut f = stored_fixture();
        let sent = f.pays_bob(10, Net::Accept);
        assert_eq!(f.next(), 1);
        if damaged {
            let key = format!("senttx:{}", sent.tx.txid());
            let changed = (f.sqlite()).execute(
                "UPDATE settings_kv SET value = 'x' WHERE key = ?1",
                rusqlite::params![key],
            );
            assert_eq!(changed.unwrap(), 1);
        }
        f.starts();
        let known = (f.session.hub.history).get(&f.wallet, &sent.tx.txid());
        assert_eq!(known.is_none(), damaged);
        // Address 1 was only reserved: it is marked as well.
        assert_eq!(f.next(), if damaged { 2 } else { 1 });
    }
}

/// A wallet that paid some addresses several times goes on at the first one
/// that was never paid.
#[test]
fn addresses_paid_several_times_are_not_paid_again() {
    let f = stored_fixture();
    let [first, second] = [0, 1].map(|index| f.contact_address(BOB, index));
    let paid: Vec<Sent> = [&first, &second, &first, &second, &first]
        .iter()
        .enumerate()
        .map(|(n, to)| Sent {
            index: 0,
            tx: Transaction {
                version: 2,
                lock_time: n as u32,
                input: Vec::new(),
                output: vec![TxOut {
                    value: AMOUNT,
                    script_pubkey: to.script_pubkey(),
                }],
                special_transaction_payload: None,
            },
        })
        .collect();
    f.in_blocks(&all(&paid));
    assert_eq!(f.next(), 2);
}

const ROW: &str = "contact_next_address";
const CHILD: &str = "send::contact_tests::next_address::paying_child";

/// Two payments to Bob, the app killed right after the second went out.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn paying_child() {
    let Some(child) = kill9::child(ROW) else {
        return;
    };
    let f = super::fixture_at(&child.root, true);
    f.stored(request(BOB, ME, 2_000_000), contact_xpub(BOB));
    let sent = [f.pays_bob(10, Net::Accept), f.pays_bob(11, Net::Accept)];
    assert_eq!(indexes(&sent), [0, 1]);
    kill9::reached(&child, &f.wallet.to_string());
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_a_payment_right_before_the_end_keeps_its_address() {
    let (dir, wallet) = kill9::killed_at(CHILD, ROW, "paid");
    let (engine, session) = kill9::engine_at(dir.path(), PASS, true);
    let f = Fixture {
        _dir: Some(dir),
        engine,
        session,
        wallet: wallet.trim().parse().unwrap(),
        seeded: std::sync::atomic::AtomicBool::new(true),
    };
    f.bobs_account_built_from(Some(0));
    f.verify_contacts();
    assert_eq!(f.next(), 2);
}
