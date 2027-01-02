//! H-03 rows for money on its way from the Dash wallet: a shield, a payment
//! to a Shielded address, "Move mixed coins", "Add from Dash wallet" and a
//! top-up, killed with SIGKILL in a child process.
//!
//! - **While funding**, on the real library, whose asset lock passes through
//!   two databases: the dispatch journal records it, `wallet.sqlite` tracks
//!   it, and only then is it sent. Killed once every input is signed, between
//!   the two databases, and once both have it. After the relaunch nothing is
//!   funded twice, the coins of a lock that may be out are held, and a step
//!   nothing was sent for lets the next one through once the chain shows it.
//! - **At the apply**, on the scripted library, once Platform took a shield
//!   or a payment and nothing here recorded it: after the relaunch the lock
//!   is listed and in the way of nothing, and finishing it makes no second
//!   lock; a payment goes to the address it was made for.
//! - **Around an answer** to whether an earlier payment arrived: once it is
//!   kept, and once the next payment's approval was used and nothing of it was
//!   signed. After the relaunch the answer stands, nothing was sent, and only
//!   a new approval pays.

use zeroize::Zeroizing;

use super::*;
use crate::coins::TestPause;
use crate::platform::lease::{CallPermit, FundingBlock, Lease};
use crate::platform::platform_fund::{FundLib, PwFund};
use crate::platform::registration_flow::PwLib;
use crate::platform::topup::{self, TopUpLib};
use crate::platform::{DispatchState, platform_fund};
use crate::store::LockHold;
use crate::{Engine, ImportOptions, WalletId, kill9};

const FUNDING_ROW: &str = "funding";
const FUNDING_CHILD: &str = "platform::shielded_tests::kill9::funding_child";
const APPLY_ROW: &str = "shield_apply";
const APPLY_CHILD: &str = "platform::shielded_tests::kill9::apply_child";
const ANSWER_ROW: &str = "earlier_answer";
const ANSWER_CHILD: &str = "platform::shielded_tests::kill9::answer_child";
/// Encrypted: an unencrypted vault's key is in an OS store the relaunch
/// would not have.
const PASS: &[u8] = b"kill9 money in flight";
const COIN: u64 = 100_000_000;
const DAY: u64 = 24 * 60 * 60;

struct At {
    engine: Engine,
    s: Arc<NetworkSession>,
    wallet: WalletId,
}

/// The engine on `root`, its wallet imported on the first launch and opened
/// as stored on the relaunch.
fn opened(root: &std::path::Path, first: bool) -> At {
    let (engine, s) = kill9::engine_at(root, PASS, false);
    let wallet = if first {
        let phrase = Zeroizing::new(super::super::journal_tests::ABANDON_12.to_vec());
        let options = ImportOptions::default();
        (engine.block_on(s.import_wallet(phrase, Zeroizing::new(Vec::new()), options))).unwrap()
    } else {
        let wallets = s.wallet_infos().unwrap();
        assert_eq!(wallets.len(), 1);
        wallets[0].wallet_id
    };
    assert!(engine.block_on(s.leases.refresh_funding(wallet)));
    At { engine, s, wallet }
}

impl At {
    fn grant(&self, purpose: dw_vault::GrantPurpose) -> String {
        let pass = dw_vault::Credential::Passphrase(PASS);
        (self.s.vault.authorize(purpose, Some(&self.wallet.0), pass))
            .unwrap()
            .id
    }

    /// A confirmed coin of `value`, of the CoinJoin account if `mixed`; the
    /// same outpoint on each launch.
    fn coin(&self, seed: u8, value: u64, mixed: bool) -> OutPoint {
        let (s, id) = (Arc::clone(&self.s), self.wallet);
        (self.engine)
            .block_on(self.s.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                let address = match mixed {
                    true => (s.reserve_coinjoin_addresses(id, 1, false).await?).remove(0),
                    false => wallet.core().next_receive_address_for_account(0).await?,
                };
                let coin = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
                let txout = dashcore::TxOut {
                    value,
                    script_pubkey: address.script_pubkey(),
                };
                let mut utxo = key_wallet::Utxo::new(coin, txout, address, 1, false);
                utxo.is_confirmed = true;
                let mut state = wallet.state_mut().await;
                let accounts = &mut state.core_wallet.accounts;
                let account = match mixed {
                    true => accounts
                        .coinjoin_accounts
                        .get_mut(&key_wallet::ChildIndex::ZERO),
                    false => accounts
                        .standard_bip44_accounts
                        .get_mut(&key_wallet::ChildIndex::ZERO),
                };
                account.expect("the account").utxos.insert(coin, utxo);
                Ok(coin)
            }))
            .unwrap()
    }

    /// SPV synced to a block of now, `step` signed `ago` seconds before it.
    fn synced(&self, step: &str, ago: u64) {
        let now = crate::events::unix_now();
        (self.s.leases).set_release_at(self.wallet, step, now - ago);
        let (s, id) = (Arc::clone(&self.s), self.wallet);
        (self.engine)
            .block_on(self.s.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                crate::events::set_checkpoint(&mut wallet.state_mut().await.core_wallet, 1000);
                Ok(())
            }))
            .unwrap();
        (self.s.hub).update_wallet_state(self.wallet, |s| {
            (s.synced_height, s.scan_target) = (1000, 1000);
        });
        let mut tracker = self.s.hub.tracker();
        tracker.set_tip_height(1000);
        tracker.set_tip_time(1000, Some(now));
    }

    fn settle(&self) {
        (self.engine).block_on(self.s.settle_unsent_fundings(self.wallet));
    }

    fn status(&self, step: &str) -> Option<DispatchState> {
        self.s.leases.funding_status(self.wallet, step)
    }

    fn block(&self, step: &str) -> Option<FundingBlock> {
        self.s.leases.funding_block(self.wallet, step)
    }

    fn held(&self) -> HashSet<OutPoint> {
        self.s.leases.unresolved_lock_inputs(self.wallet)
    }

    /// The library's tracked locks.
    fn tracked(&self) -> Vec<(String, AssetLockStatus)> {
        let (s, id) = (Arc::clone(&self.s), self.wallet);
        (self.engine)
            .block_on(self.s.on_runtime(async move {
                let locks = s
                    .wallet(&id)
                    .await?
                    .asset_locks()
                    .list_tracked_locks()
                    .await;
                Ok((locks.into_iter())
                    .map(|l| (l.out_point.txid.to_string(), l.status))
                    .collect())
            }))
            .unwrap()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Shield,
    Payment,
    Mixed,
    Add,
    TopUp,
}

const FLOWS: [(&str, Flow); 5] = [
    ("shield", Flow::Shield),
    ("shielded_payment", Flow::Payment),
    ("mixed_coins", Flow::Mixed),
    ("platform_add", Flow::Add),
    ("top_up", Flow::TopUp),
];

impl Flow {
    fn step(self) -> String {
        match self {
            Self::Shield | Self::Mixed => pool::shield_step(0),
            Self::Payment => format!("shield/pay-{}/funding", "ab".repeat(32)),
            Self::Add => platform_fund::fund_step(0),
            Self::TopUp => topup::top_up_step(0, 0),
        }
    }

    fn key(self) -> FundingKey {
        let funding_type = match self {
            Self::Add => AssetLockFundingType::AssetLockAddressTopUp,
            Self::TopUp => AssetLockFundingType::IdentityTopUp,
            _ => return pool::SHIELD_KEY,
        };
        FundingKey {
            funding_type,
            identity_index: 0,
            account: 0,
        }
    }

    /// The two coins its lock spends.
    fn coins(self, at: &At) -> HashSet<OutPoint> {
        let mixed = self == Self::Mixed;
        let value = match mixed {
            true => dw_coinjoin::denoms::DENOMINATIONS[1],
            false => COIN + 50_000,
        };
        [0x61, 0x62].map(|seed| at.coin(seed, value, mixed)).into()
    }

    /// The funding the flow makes, by the real library, under a lease and a
    /// call permit of its step.
    async fn fund(self, s: Arc<NetworkSession>, wallet: WalletId, grant: String) -> OutPoint {
        let kind = match self {
            Self::Shield | Self::Payment => FlowKind::Shield,
            Self::Mixed => FlowKind::ShieldDrain,
            Self::Add => FlowKind::PlatformAddressFund,
            Self::TopUp => FlowKind::TopUp,
        };
        let duffs = COIN + COIN / 2;
        let lease: Lease = s.begin_lease(wallet, kind, &[grant]).await.unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let fence = s.coin_fence(wallet).await.unwrap();
        let (step, key) = (self.step(), self.key());
        let funded = if self == Self::Mixed {
            let coins = drain::read_drain_coins(&s, &fence).await.unwrap();
            let total = coins.iter().map(|c| c.value).sum();
            let permit = (s
                .drain_call_permit(&lease, step.clone(), total, step, key, fence)
                .await)
                .unwrap();
            let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
            lib.fund_drain(&coins, total, 1, &permit).await
        } else {
            let permit: CallPermit = (s
                .funding_call_permit(&lease, step.clone(), duffs, step, key, fence)
                .await)
                .unwrap();
            match self {
                Self::Add => {
                    let lib = PwFund::open(&s, wallet).await.unwrap();
                    FundLib::fund(&lib, duffs, &permit).await
                }
                Self::TopUp => {
                    let (_, lib) = PwLib::open(&s, wallet).await.unwrap();
                    TopUpLib::fund(&lib, duffs, 0, &permit).await
                }
                _ => {
                    let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
                    ShieldedLib::fund(&lib, duffs, &permit).await
                }
            }
        };
        funded.expect("held before the send")
    }
}

/// Run by the funding rows in a child process: `flow/point`, its funding
/// held as its lock reaches the store, reported with the lock it signed.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn funding_child() {
    let Some(child) = kill9::child(FUNDING_ROW) else {
        return;
    };
    let (flow, point) = child.point.split_once('/').unwrap();
    let flow = FLOWS.iter().find(|(name, _)| *name == flow).unwrap().1;
    let at = opened(&child.root, true);
    flow.coins(&at);
    let max_duffs = 3 * COIN;
    let grant = at.grant(match flow {
        Flow::Mixed => dw_vault::GrantPurpose::Spend { max_duffs },
        _ => dw_vault::GrantPurpose::PlatformOp {
            max_duffs,
            max_credits: 0,
        },
    });
    let hold = match point {
        "signed" => LockHold::Signed,
        "recorded" => LockHold::Recorded,
        "stored" => LockHold::Stored,
        _ => panic!("no point {point:?}"),
    };
    let pause = Arc::new(TestPause::default());
    *at.s.live().unwrap().store.hold_lock.lock().unwrap() = Some((hold, Arc::clone(&pause)));
    let funding = flow.fund(Arc::clone(&at.s), at.wallet, grant);
    let funding = at.s.rt.spawn(funding);
    while !pause.wait_reached(std::time::Duration::from_millis(200)) {
        assert!(!funding.is_finished(), "the lock reaches the store");
    }
    let signed: Vec<String> = (at
        .s
        .leases
        .signed_lock_txids(at.wallet, &flow.step())
        .iter())
    .map(ToString::to_string)
    .collect();
    kill9::reached(&child, &serde_json::to_string(&signed).unwrap());
}

/// `flow` killed at `point` and opened again: the relaunch and the lock the
/// child reported.
fn relaunched(name: &str, point: &str) -> (tempfile::TempDir, At, Vec<String>) {
    let (dir, report) = kill9::killed_at(FUNDING_CHILD, FUNDING_ROW, &format!("{name}/{point}"));
    let at = opened(dir.path(), false);
    (dir, at, serde_json::from_str(&report).unwrap())
}

/// Killed once its inputs are signed, before anything names the lock: no coin
/// is held and nothing is tracked, and after an hour of chain the next
/// funding goes through.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_a_funding_killed_while_signing_lets_the_next_one_through() {
    for (name, flow) in FLOWS {
        let (_dir, at, signed) = relaunched(name, "signed");
        let step = flow.step();
        assert!(signed.is_empty(), "{name}");
        assert_eq!(at.status(&step), Some(DispatchState::MaybeSent), "{name}");
        assert!(at.tracked().is_empty() && at.held().is_empty(), "{name}");
        at.synced(&step, 50 * 60);
        at.settle();
        let maybe = Some(FundingBlock::Step(Some(DispatchState::MaybeSent)));
        assert_eq!(at.block(&step), maybe, "{name}: not funded again yet");
        at.synced(&step, 61 * 60);
        at.settle();
        assert_eq!(at.block(&step), None, "{name}");
        drop(at.s);
        kill9::close(at.engine);
    }
}

/// Killed between the two databases: the journal names the lock and the
/// wallet does not, so its coins are held and it is not funded again; a day
/// of chain without it frees both, for good. A top-up stays for Repair.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_a_funding_killed_between_the_two_databases_comes_back() {
    for (name, flow) in FLOWS {
        let (dir, at, signed) = relaunched(name, "recorded");
        let step = flow.step();
        assert_eq!(signed.len(), 1, "{name}");
        assert_eq!(at.status(&step), Some(DispatchState::MaybeSent), "{name}");
        assert!(at.tracked().is_empty(), "{name}");
        let coins = flow.coins(&at);
        assert_eq!(at.held(), coins, "{name}");
        at.synced(&step, DAY - 600);
        at.settle();
        assert_eq!(at.held(), coins, "{name}: it may still be out");
        let maybe = Some(FundingBlock::Step(Some(DispatchState::MaybeSent)));
        assert_eq!(at.block(&step), maybe, "{name}: not funded again");
        at.synced(&step, DAY + 600);
        at.settle();
        if flow == Flow::TopUp {
            assert_eq!(at.held(), coins, "{name}");
            assert_eq!(at.block(&step), maybe, "{name}");
            drop(at.s);
            kill9::close(at.engine);
            continue;
        }
        assert!(at.held().is_empty(), "{name}");
        assert_eq!(at.block(&step), None, "{name}");
        drop(at.s);
        kill9::close(at.engine);
        let at = opened(dir.path(), false);
        assert_eq!(at.block(&step), None, "{name}: after another start");
        drop(at.s);
        kill9::close(at.engine);
    }
}

/// Killed once both databases have the lock, before it was sent: it is
/// tracked as built, which the wallet sends once it has a peer, its coins are
/// held, and it is never funded again, however long that takes.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_a_funding_killed_before_its_send_is_kept_and_not_funded_again() {
    for (name, flow) in FLOWS {
        let (_dir, at, signed) = relaunched(name, "stored");
        let step = flow.step();
        let built = [(signed[0].clone(), AssetLockStatus::Built)];
        assert_eq!(at.tracked(), built, "{name}");
        assert_eq!(at.status(&step), Some(DispatchState::WillBeSent), "{name}");
        let coins = flow.coins(&at);
        at.synced(&step, 2 * DAY);
        at.settle();
        assert_eq!(at.held(), coins, "{name}");
        assert_eq!(at.status(&step), Some(DispatchState::WillBeSent), "{name}");
        assert!(at.block(&step).is_some(), "{name}: not funded again");
        drop(at.s);
        kill9::close(at.engine);
    }
}

// MARK: the apply

const AMOUNT: u64 = 1_000_000;

fn library(at: &At) -> Arc<FakeShielded> {
    let lib = Arc::new(FakeShielded {
        real_rows: true,
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&at.s), at.wallet));
    lib
}

/// Run by the apply rows in a child process: a shield, or a payment to
/// [`stranger`], held once Platform took its lock, reported with it.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn apply_child() {
    let Some(child) = kill9::child(APPLY_ROW) else {
        return;
    };
    let at = opened(&child.root, true);
    let lib = library(&at);
    let pause = Arc::new(TestPause::default());
    *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&pause));
    *lib.row_after.lock().unwrap() = RowAfter::ChainLocked;
    let to = stranger().to_bech32m_string(Network::Regtest);
    let grant = match child.point.as_str() {
        "shield" => at.grant(dw_vault::GrantPurpose::PlatformOp {
            max_duffs: 2 * AMOUNT,
            max_credits: 0,
        }),
        "payment" => {
            let quote = (at.engine)
                .block_on(pool::payment_quote(&at.s, &*lib, &to, AMOUNT))
                .unwrap();
            at.grant(dw_vault::GrantPurpose::ShieldPayment {
                max_duffs: quote.total_duffs,
                plan: quote.payment_plan.unwrap(),
            })
        }
        point => panic!("no point {point:?}"),
    };
    let (s, wallet, run) = (Arc::clone(&at.s), at.wallet, Arc::clone(&lib));
    let recipient = (child.point == "payment").then_some(to);
    let _task = at.s.rt.spawn(async move {
        let amount = FundAmount::Duffs { duffs: AMOUNT };
        let to = recipient.as_deref();
        pool::shield_from(&s, wallet, &*run, amount, &grant, to, None, None, &[]).await
    });
    assert!(pause.wait_reached(kill9::WAIT), "Platform took the lock");
    let lock = lib.funded.lock().unwrap()[0].outpoint.txid.to_string();
    kill9::reached(&child, &lock);
}

/// Killed at the apply, the lock is listed, and finishing it makes no second
/// one. One Platform had not taken is applied, a payment to the address it was
/// made for. One it had taken is settled, with nothing signed: a payment only
/// once its note shows that it arrived, and then as paid to that address. The
/// next shield goes through in every case.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_a_shield_killed_at_its_apply_finishes_with_the_same_lock() {
    for (point, taken, arrived) in [
        ("shield", true, false),
        ("shield", false, false),
        ("payment", true, true),
        ("payment", true, false),
        ("payment", false, false),
    ] {
        let (dir, lock) = kill9::killed_at(APPLY_CHILD, APPLY_ROW, point);
        let at = opened(dir.path(), false);
        let lib = library(&at);
        let what = format!("{point}, taken: {taken}, arrived: {arrived}");
        let pending = |lib: &Arc<FakeShielded>| {
            let (s, wallet, lib) = (Arc::clone(&at.s), at.wallet, Arc::clone(lib));
            (at.engine).block_on(async move {
                let status = pool::status(&*lib).await.unwrap();
                (pool::marked_status(&s, wallet, &*lib, status)
                    .await
                    .unwrap())
                .pending_shields
            })
        };
        let listed = pending(&lib);
        assert_eq!(listed.len(), 1, "{what}");
        assert_eq!(listed[0].txid, lock, "{what}");
        let payee = (point == "payment").then(|| stranger().to_bech32m_string(Network::Regtest));
        assert_eq!(listed[0].recipient, payee, "{what}");

        let outpoint = OutPoint::new(lock.parse().unwrap(), 0);
        if let Some(to) = payee.clone().filter(|_| !taken) {
            use crate::platform::shielded::EarlierState;
            let (s, wallet, run) = (Arc::clone(&at.s), at.wallet, Arc::clone(&lib));
            let open = at.engine.block_on(async move {
                super::super::earlier_payment::standing(&s, wallet, &*run, Some(&to), None).await
            });
            let open: Vec<_> = open.unwrap().into_iter().map(|p| p.state).collect();
            let warn = EarlierState::Warn;
            assert_eq!(open, [warn], "{what}: it may have been sent");
        }
        if taken {
            lib.consumed.store(true, Ordering::SeqCst);
            (lib.spent_reads.lock().unwrap()).insert(outpoint, SpentRead::Consumed);
            if arrived {
                let value = listed[0].duffs * 1_000 - lib.shield_fee().unwrap();
                *lib.sent.lock().unwrap() = vec![ShieldedOutgoingNote {
                    cmx: [6; 32],
                    recipient: stranger().to_raw_bytes().to_vec(),
                    value,
                    memo: Vec::new(),
                    block_height: 1,
                }];
                *lib.rows.lock().unwrap() = vec![ShieldedActivityEntry {
                    note_cmxs: vec![[6; 32]],
                    ..entry(Kind::Sent, value, Status::Confirmed)
                }];
            }
        } else {
            *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
        }
        let grant = at.grant(match listed[0].payment_plan {
            Some(plan) => dw_vault::GrantPurpose::ShieldPayment { max_duffs: 1, plan },
            None => dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 1,
                max_credits: 0,
            },
        });
        let (s, wallet, run) = (Arc::clone(&at.s), at.wallet, Arc::clone(&lib));
        let finished = at.engine.block_on(async move {
            pool::resume(&s, wallet, &*run, &outpoint.txid.to_string(), &grant).await
        });
        finished.unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let left: Vec<_> = (pending(&lib).iter())
            .map(|p| (p.txid.clone(), p.consumption_unknown, p.used))
            .collect();
        match point == "payment" && taken && !arrived {
            true => assert_eq!(left, [(lock.clone(), true, true)], "{what}"),
            false => assert!(left.is_empty(), "{what}: settled"),
        }
        let linked = lib.linked.lock().unwrap().clone();
        assert_eq!(linked.len(), usize::from(arrived), "{what}");
        if let Some((txid, row)) = linked.first() {
            assert_eq!(*txid, outpoint.txid, "{what}");
            let payee = stranger().to_raw_bytes().to_vec();
            assert_eq!(row.counterparty, Some(payee), "{what}: says who was paid");
        }
        assert!(pool::next_step(&at.s, at.wallet).is_ok(), "{what}");
        assert!(lib.funded.lock().unwrap().is_empty(), "{what}: no new lock");
        let (applied, paid) = (
            lib.applied.lock().unwrap().clone(),
            lib.recipients.lock().unwrap().clone(),
        );
        match taken {
            true => assert!(applied.is_empty(), "{what}: nothing signed"),
            false => {
                assert_eq!(applied, [outpoint], "{what}");
                assert_eq!(paid, [payee.map(|_| stranger())], "{what}");
            }
        }
        drop(lib);
        drop(at.s);
        kill9::close(at.engine);
    }
}

// MARK: around an answer

/// Run by the answer rows in a child process: a payment to [`stranger`] with
/// no result, whose Dash was used, answered for; at "approved" the next one
/// too, held once its approval is used and before anything is signed.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn answer_child() {
    let Some(child) = kill9::child(ANSWER_ROW) else {
        return;
    };
    let at = opened(&child.root, true);
    let lib = library(&at);
    let to = stranger().to_bech32m_string(Network::Regtest);
    let approve = || {
        let quote = (at.engine).block_on(pool::payment_quote(&at.s, &*lib, &to, AMOUNT));
        let quote = quote.unwrap();
        at.grant(dw_vault::GrantPurpose::ShieldPayment {
            max_duffs: quote.total_duffs,
            plan: quote.payment_plan.unwrap(),
        })
    };
    let pay = |grant: String| {
        let (s, wallet, run, to) = (Arc::clone(&at.s), at.wallet, Arc::clone(&lib), to.clone());
        async move {
            let amount = FundAmount::Duffs { duffs: AMOUNT };
            pool::shield_from(
                &s,
                wallet,
                &*run,
                amount,
                &grant,
                Some(&to),
                None,
                None,
                &[],
            )
            .await
        }
    };
    *lib.row_after.lock().unwrap() = RowAfter::ChainLocked;
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let first = at.engine.block_on(pay(approve())).unwrap().txid;
    let lock = OutPoint::new(first.parse().unwrap(), 0);
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(lock, SpentRead::Consumed);
    let (s, wallet, run, txid) = (
        Arc::clone(&at.s),
        at.wallet,
        Arc::clone(&lib),
        first.clone(),
    );
    let kept = at.engine.block_on(async move {
        super::super::earlier_payment::answer(&s, wallet, &*run, &txid, false).await
    });
    assert_eq!(kept.unwrap(), crate::platform::PaymentArrival::Said);
    if child.point == "answered" {
        kill9::reached(&child, &format!("{first} -"));
    }
    let pause = Arc::new(TestPause::default());
    *lib.fund_hold.lock().unwrap() = Some(Arc::clone(&pause));
    let grant = approve();
    let _task = at.s.rt.spawn(pay(grant.clone()));
    assert!(pause.wait_reached(kill9::WAIT), "the approval was used");
    assert!(
        at.s.vault.grant_was_asked(&grant).is_err(),
        "the approval was used"
    );
    kill9::reached(&child, &format!("{first} {grant}"));
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_an_answer_stands_and_sends_nothing_by_itself() {
    use super::super::earlier_payment::{admit, standing};
    for point in ["answered", "approved"] {
        let (dir, reported) = kill9::killed_at(ANSWER_CHILD, ANSWER_ROW, point);
        let (lock, grant) = reported.split_once(' ').unwrap();
        let at = opened(dir.path(), false);
        let lib = library(&at);
        lib.spent_hangs.store(true, Ordering::SeqCst);
        let locks: Vec<_> = (at.s.leases.shield_payments(at.wallet).into_iter())
            .map(|p| p.txid.to_string())
            .collect();
        assert_eq!(locks, [lock], "{point}: no second payment was signed");
        assert!(at.s.vault.grant_was_asked(grant).is_err(), "{point}");
        let (s, wallet, run) = (Arc::clone(&at.s), at.wallet, Arc::clone(&lib));
        let looks = Arc::clone(&lib);
        let (said, open, free) = at.engine.block_on(async move {
            let status = pool::status(&*run).await.unwrap();
            let status = pool::marked_status(&s, wallet, &*looks, status)
                .await
                .unwrap();
            let said = status.pending_shields[0].said;
            let to = stranger().to_bech32m_string(Network::Regtest);
            let open = standing(&s, wallet, &*run, Some(&to), None).await.unwrap();
            let free = admit(&s, wallet, &*run, &to, None, &[], true).await;
            (said, open, free)
        });
        assert_eq!(said.map(|said| said.arrived), Some(false), "{point}");
        assert_eq!(open, [], "{point}");
        free.unwrap();
        assert!(lib.funded.lock().unwrap().is_empty(), "{point}");
        assert!(lib.recipients.lock().unwrap().is_empty(), "{point}");
        drop(lib);
        drop(at.s);
        kill9::close(at.engine);
    }
}
