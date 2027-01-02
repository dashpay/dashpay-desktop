use super::*;
use crate::coins::{CoinHold, CoinSnapshot};
use crate::platform::MaxHeldReason;
use crate::platform::platform_fund::{self, FundLib, PwFund};
use crate::platform::shielded_pool::{self, PwShielded, ShieldedLib};
use crate::platform::topup::{self, TopUpLib};
use dw_protx::params::{EVONODE_COLLATERAL, MASTERNODE_COLLATERAL};
use platform_wallet::AssetLockFundingType as Kind;
use platform_wallet::changeset::{
    CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
};

const ACTIONS: [FlowKind; 4] = [
    FlowKind::Registration,
    FlowKind::TopUp,
    FlowKind::PlatformAddressFund,
    FlowKind::Shield,
];

struct Funding {
    lib: flow::PwLib,
    lease: Lease,
    key: FundingKey,
    step: String,
}

impl Funding {
    fn new(f: &Fixture, action: FlowKind) -> Self {
        let (funding_type, identity_index, step) = match action {
            FlowKind::Registration => (
                Kind::IdentityRegistration,
                1,
                flow::funding_step(prepared(f, 1)),
            ),
            FlowKind::TopUp => (Kind::IdentityTopUp, 1, topup::top_up_step(1, 0)),
            FlowKind::PlatformAddressFund => {
                (Kind::AssetLockAddressTopUp, 0, platform_fund::fund_step(0))
            }
            FlowKind::Shield => (
                Kind::AssetLockShieldedAddressTopUp,
                0,
                shielded_pool::shield_step(0),
            ),
            _ => unreachable!(),
        };
        let grant = f.grant(COIN, 0, Credential::None);
        let lease = f
            .engine
            .block_on(f.session.begin_lease(f.wallet, action, &[grant]))
            .unwrap();
        let (_, lib) = f
            .engine
            .block_on(flow::PwLib::open(&f.session, f.wallet))
            .unwrap();
        Self {
            lib,
            lease,
            key: FundingKey {
                funding_type,
                identity_index,
                account: 0,
            },
            step,
        }
    }

    async fn permit(&self) -> Result<CallPermit, FundError> {
        RegistrationLib::funding_permit(
            &self.lib,
            &self.lease,
            self.step.clone(),
            self.key,
            flow::LOCK_DUFFS,
        )
        .await
    }

    async fn fund(&self, permit: &CallPermit) -> Result<OutPoint, FundError> {
        let lib = &self.lib;
        let index = self.key.identity_index;
        match self.lease.flow() {
            FlowKind::Registration => {
                RegistrationLib::fund(lib, flow::LOCK_DUFFS, index, permit).await
            }
            FlowKind::TopUp => TopUpLib::fund(lib, flow::LOCK_DUFFS, index, permit).await,
            FlowKind::PlatformAddressFund => {
                PwFund::open(&lib.session, lib.wallet_id)
                    .await
                    .unwrap()
                    .fund(flow::LOCK_DUFFS, permit)
                    .await
            }
            FlowKind::Shield => {
                PwShielded::open(&lib.session, lib.wallet_id)
                    .await
                    .unwrap()
                    .fund(flow::LOCK_DUFFS, permit)
                    .await
            }
            _ => unreachable!(),
        }
    }

    async fn build(&self, expected: OutPoint, excluded: &[OutPoint]) {
        let call = self.permit().await.unwrap();
        let wallet = &self.lib.wallet;
        {
            let state = wallet.state().await;
            let utxos = &state.core_wallet.accounts.standard_bip44_accounts[&0].utxos;
            assert!(!utxos[&expected].is_locked);
            for coin in excluded {
                assert!(
                    utxos[coin].is_locked,
                    "{:?}: {coin} left selectable",
                    self.lease.flow()
                );
            }
        }
        let (tx, _) = wallet
            .asset_locks()
            .build_asset_lock_transaction(
                flow::LOCK_DUFFS,
                0,
                self.key.funding_type,
                self.key.identity_index,
                &call.funding_signer().unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(tx.input.len(), 1);
        assert_eq!(tx.input[0].previous_output, expected);
        assert!(!tx.input[0].script_sig.is_empty());
        assert!(call.signatures().released() > 0);
        call.finish(true);
    }
}

fn snapshot(f: &Fixture) -> CoinSnapshot {
    f.engine.block_on(async {
        let fence = f.session.coin_fence(f.wallet).await.unwrap();
        f.session.fenced_coins(&fence).await.unwrap()
    })
}

fn credit(f: &Fixture, value: u64, seen: bool) -> OutPoint {
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    let coin = f.engine.block_on(credit_unseen(f, &wallet, value, false));
    if seen {
        f.session.hub.history.hold_funding(f.wallet, coin.txid);
    }
    coin
}

fn reserve(f: &Fixture, coin: OutPoint) {
    f.session.spends.reserve(
        f.wallet,
        SpendOwner::Tx(Txid::from_byte_array([0x13; 32])),
        [coin],
    );
}

fn manual(f: &Fixture, coin: OutPoint) {
    f.appdb()
        .lock_manual(&f.wallet.to_string(), &coin.txid.to_string(), coin.vout, 1)
        .unwrap();
}

fn protects(f: &Fixture, threshold: Option<u64>) {
    f.engine
        .block_on(f.session.set_dust_protection(threshold))
        .unwrap();
}

/// Dust-locks `coin`, with dust protection's limit at the `value` it holds.
fn dust(f: &Fixture, coin: OutPoint, value: u64) {
    let key = crate::coins::DUST_PROTECTION_KEY;
    f.appdb()
        .set_setting(dw_appdb::GLOBAL_SCOPE, key, Some(&value.to_string()))
        .unwrap();
    assert!(
        f.appdb()
            .lock_dust(&f.wallet.to_string(), &coin.txid.to_string(), coin.vout, 1)
            .unwrap()
    );
}

fn operation(f: &Fixture, coin: OutPoint, row: bool) {
    let locks = [(coin.txid.to_string(), coin.vout)];
    f.appdb()
        .insert_masternode_op_durable(
            &f.wallet.to_string(),
            &dw_appdb::MasternodeOpRow {
                id: "op".into(),
                kind: "registration".into(),
                terms: "{}".into(),
                request: "{}".into(),
                unsigned_tx: None,
                sign_address: None,
                sign_message: None,
                fee_inputs: format!(r#"["{coin}"]"#),
                signed_tx: Some(vec![1]),
                txid: Some("t".into()),
                pro_tx_hash: None,
                locked_collateral: false,
                fee: 1,
                created_at: 1,
                signed_at: Some(1),
                sent_at: None,
                last_error: None,
            },
            if row { &locks } else { &[] },
            1,
        )
        .unwrap();
}

fn shared_session(f: &Fixture, coin: OutPoint) {
    f.appdb()
        .insert_shared_session_durable(
            &f.wallet.to_string(),
            &dw_appdb::SharedSessionRow {
                id: "11".repeat(32),
                kind: "registration".into(),
                role: "coordinator".into(),
                envelope: "{}".into(),
                my_shares: "{}".into(),
                contribution: None,
                reserved: format!(r#"["{coin}"]"#),
                approved_terms: None,
                base_keys: None,
                signed_tx: None,
                txid: None,
                out_at: None,
                abandon_txid: None,
                created_at: 1,
                updated_at: 1,
                last_error: None,
                abandon_tx: None,
                abandon_log: None,
                legacy_bound: false,
                resend_marked: false,
            },
            1,
        )
        .unwrap();
}

#[test]
fn builds_sign_only_the_free_coin_and_preserve_each_hold() {
    for action in ACTIONS {
        let f = fixture(false);
        let (_, free) = f.coin();
        let (_, user) = f.coin_at(1);
        let (wallet, reserved) = f.coin_at(2);
        f.engine.block_on(async {
            let mut state = wallet.state_mut().await;
            let account = state
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&0)
                .unwrap();
            account.utxos.get_mut(&reserved).unwrap().txout.value = 10_000;
        });
        let small = credit(&f, 700, true);
        manual(&f, user);
        dust(&f, small, 700);
        reserve(&f, reserved);
        let funding = Funding::new(&f, action);
        let before = snapshot(&f);
        assert_eq!(before.funding_policy().free_duffs(), COIN);
        f.engine
            .block_on(funding.build(free, &[user, small, reserved]));
        let after = snapshot(&f);
        for (op, hold) in [
            (user, CoinHold::UserLock),
            (small, CoinHold::DustLock),
            (reserved, CoinHold::Reserved),
        ] {
            assert!(
                after
                    .funding_held_coins()
                    .any(|c| c.outpoint == op && c.hold == hold)
            );
        }
        assert!(after.coins.iter().all(|c| !c.utxo.is_locked));
    }
}

/// With dust protection on, small coins that others sent are no part of what a
/// shortfall names, whatever else holds coins back. Off, they are Dash like
/// any other, also those it had locked.
#[test]
fn a_shortfall_never_names_dust() {
    for reserved in [false, true] {
        let f = fixture(false);
        let small = credit(&f, 70_000, true);
        let by_hand = credit(&f, 90_000, true);
        let paying = credit(&f, 50_000, true);
        let (_, coin) = f.coin();
        let funding = Funding::new(&f, ACTIONS[0]);
        let read = || {
            let read = f.engine.block_on(RegistrationLib::spendable(&funding.lib));
            let read = read.unwrap();
            (read.duffs, read.held_duffs, read.held_reason)
        };
        assert_eq!(read(), (COIN + 70_000 + 90_000 + 50_000, 0, None), "off");

        protects(&f, Some(100_000));
        assert_eq!(read(), (COIN, 0, None));
        manual(&f, by_hand);
        assert_eq!(read(), (COIN, 0, None), "locked by hand too");
        reserve(&f, paying);
        assert_eq!(read(), (COIN, 0, None), "in a payment too");
        let locked = f.engine.block_on(f.session.locked_coins(f.wallet));
        let locked = locked.unwrap();
        let dust = |coin: &OutPoint| locked.contains(&(*coin, dw_appdb::LockReason::Dust));
        assert!(locked.len() == 3 && [small, by_hand, paying].iter().all(dust));
        let policy = snapshot(&f).funding_policy();
        assert!(
            [small, by_hand, paying]
                .iter()
                .all(|o| policy.excluded.contains(o))
        );

        let why = if reserved {
            reserve(&f, coin);
            MaxHeldReason::Reserved
        } else {
            manual(&f, coin);
            MaxHeldReason::UserLocked
        };
        assert_eq!(read(), (0, COIN, Some(why)));

        // The limit set now decides, whatever was locked before.
        let user = Some(MaxHeldReason::UserLocked);
        protects(&f, Some(70_000));
        assert_eq!(read().0, 0);
        protects(&f, Some(69_999));
        assert_eq!(read(), (70_000, COIN + 90_000, user), "a lower limit");
        let locks = f.engine.block_on(f.session.locked_outpoints(f.wallet));
        let locks = locks.unwrap();
        assert!(!locks.contains(&small) && locks.contains(&by_hand));
        protects(&f, Some(100_000));
        assert_eq!(read(), (0, COIN, Some(why)));
        protects(&f, None);
        assert_eq!(read(), (70_000, COIN + 90_000 + 50_000, user), "off again");
    }
}

#[test]
fn a_manual_lock_after_planning_is_a_shortfall_before_signing() {
    shortfall_after_planning(MaxHeldReason::UserLocked);
}

#[test]
fn dust_and_a_payments_coin_after_planning_are_shortfalls_before_signing() {
    shortfall_after_planning(MaxHeldReason::Dust);
    shortfall_after_planning(MaxHeldReason::Reserved);
}

fn shortfall_after_planning(reason: MaxHeldReason) {
    for action in ACTIONS {
        let f = fixture(false);
        let (_, coin) = f.coin();
        let funding = Funding::new(&f, action);
        f.engine.block_on(async {
            let before = RegistrationLib::spendable(&funding.lib).await.unwrap();
            assert_eq!(before.duffs, COIN);
            match reason {
                MaxHeldReason::UserLocked => f
                    .session
                    .lock_outpoints(f.wallet, vec![coin])
                    .await
                    .unwrap(),
                MaxHeldReason::Dust => dust(&f, coin, COIN),
                MaxHeldReason::Reserved => reserve(&f, coin),
                _ => unreachable!(),
            }
            let call = funding.permit().await.unwrap();
            let funded = funding.fund(&call).await;
            assert_eq!(
                funded,
                Err(FundError::Insufficient {
                    available: 0,
                    needed: flow::LOCK_DUFFS + crate::fees::asset_lock_fee_bound(before.inputs),
                }),
                "{action:?}"
            );
            assert_eq!(call.signatures().released(), 0);
            call.finish_funded(&funded).await;
            let balance = RegistrationLib::spendable(&funding.lib).await.unwrap();
            // What dust protection keeps out is not named as held Dash.
            let held = match reason {
                MaxHeldReason::Dust => (0, None),
                _ => (COIN, Some(reason)),
            };
            assert_eq!(
                (balance.duffs, (balance.held_duffs, balance.held_reason)),
                (0, held)
            );
        });
    }
}

#[test]
fn an_arriving_coin_reports_the_late_shortfall_before_signing() {
    for action in ACTIONS {
        let f = fixture(false);
        let (wallet, held) = f.coin();
        let (_, free) = f.coin_at(1);
        let (_, arriving) = f.coin_at(2);
        let funding = Funding::new(&f, action);
        f.engine.block_on(async {
            {
                let mut state = wallet.state_mut().await;
                let coins = &mut state
                    .core_wallet
                    .accounts
                    .standard_bip44_accounts
                    .get_mut(&0)
                    .unwrap()
                    .utxos;
                coins.get_mut(&arriving).unwrap().is_confirmed = false;
                coins.get_mut(&free).unwrap().txout.value = 20_000;
            }
            let before = RegistrationLib::spendable(&funding.lib).await.unwrap();
            assert_eq!(before.duffs, COIN + 20_000);
            f.session
                .lock_outpoints(f.wallet, vec![held])
                .await
                .unwrap();
            let budget = || funding.lease.available(BudgetPurpose::Funding).unwrap();
            let initial = budget();
            let call = funding.permit().await.unwrap();
            assert_eq!(budget(), initial - call.funding_charge());
            let funded = funding.fund(&call).await;
            assert_eq!(
                funded,
                Err(FundError::Insufficient {
                    available: 20_000,
                    needed: flow::LOCK_DUFFS + crate::fees::asset_lock_fee_bound(1),
                }),
                "{action:?}"
            );
            assert_eq!(call.signatures().released(), 0);
            assert!(wallet.asset_locks().list_tracked_locks().await.is_empty());
            assert_eq!(
                call.finish_funded(&funded).await,
                crate::platform::lease::FlowOutcome::Cancelled
            );
            assert_eq!(budget(), initial);
        });
    }
}

#[test]
fn a_coin_credited_after_the_fenced_read_still_reports_coins_changed() {
    for action in ACTIONS {
        for value in [MASTERNODE_COLLATERAL, EVONODE_COLLATERAL] {
            let f = fixture(false);
            let funding = Funding::new(&f, action);
            f.engine.block_on(async {
                let call = funding.permit().await.unwrap();
                credit_unseen(&f, &funding.lib.wallet, value, false).await;
                let funded = funding.fund(&call).await;
                assert_eq!(funded, Err(FundError::CoinsChanged), "{action:?}");
                assert_eq!(call.signatures().released(), 0);
                call.finish_funded(&funded).await;
            });
        }
    }
}

/// An approved funding signs the coins it was approved with, though dust
/// protection is turned off before it signs.
#[test]
fn dust_freed_after_the_approval_is_not_spent_with_it() {
    for action in ACTIONS {
        let f = fixture(false);
        let (_, free) = f.coin();
        credit(&f, 700, true);
        protects(&f, Some(1_000));
        let funding = Funding::new(&f, action);
        f.engine.block_on(async {
            let call = funding.permit().await.unwrap();
            f.session.set_dust_protection(None).await.unwrap();
            let funded = funding.fund(&call).await;
            assert!(funded.is_err(), "Platform is not reached here");
            let signed = f.session.leases.unresolved_lock_inputs(f.wallet);
            assert_eq!(signed, [free].into(), "{action:?}");
            call.finish_funded(&funded).await;
        });
    }
}

#[test]
fn funding_releases_the_fence_at_tracking_before_the_offline_call_ends() {
    for action in ACTIONS {
        let f = fixture(false);
        let (_, free) = f.coin();
        let (_, held) = f.coin_at(1);
        manual(&f, held);
        let funding = Funding::new(&f, action);
        f.engine.block_on(async {
            let call = funding.permit().await.unwrap();
            assert!(f.session.try_coin_fence(f.wallet).await.unwrap().is_none());
            let funded = funding.fund(&call).await;
            assert_eq!(
                funded,
                Err(FundError::Rejected(PlatformError::ContextUnavailable)),
                "{action:?}"
            );
            assert!(call.signatures().released() > 0);
            assert!(f.session.try_coin_fence(f.wallet).await.unwrap().is_some());
            assert_eq!(
                f.session.leases.unresolved_lock_inputs(f.wallet),
                [free].into()
            );
            call.finish_funded(&funded).await;
        });
        assert!(
            snapshot(&f)
                .funding_held_coins()
                .any(|c| c.outpoint == held && c.hold == CoinHold::UserLock)
        );
    }
}

#[test]
fn an_unresolved_lock_of_another_kind_leaves_the_free_coin_for_funding() {
    for action in ACTIONS {
        let f = fixture(false);
        let (_, free) = f.coin();
        let (_, held) = f.coin_at(1);
        let prior = Funding::new(
            &f,
            if action == FlowKind::Shield {
                FlowKind::TopUp
            } else {
                FlowKind::Shield
            },
        );
        f.engine.block_on(async {
            let call = prior.permit().await.unwrap();
            let hash = [0x45; 32];
            call.note_signed(hash);
            f.session.leases.record_signed_locks(
                f.wallet,
                &[StoredLock {
                    txid: Txid::from_byte_array(hash),
                    inputs: vec![held],
                    sighashes: Some(vec![hash]),
                    built: true,
                }],
            );
            call.finish(false);
        });
        drop(prior);
        let funding = Funding::new(&f, action);
        let held_by_lock = || {
            snapshot(&f)
                .funding_held_coins()
                .any(|c| c.outpoint == held && c.hold == CoinHold::UnresolvedLock)
        };
        assert!(held_by_lock());
        f.engine.block_on(funding.build(free, &[held]));
        assert!(held_by_lock());
    }
}

#[test]
fn a_coin_locked_only_by_the_library_stays_locked_through_funding() {
    for action in ACTIONS {
        let f = fixture(false);
        let (wallet, free) = f.coin();
        let held = credit(&f, MASTERNODE_COLLATERAL, true);
        f.engine.block_on(async {
            assert!(wallet.state_mut().await.core_wallet.lock_outpoint(held));
        });
        let funding = Funding::new(&f, action);
        let locked = || {
            let read = snapshot(&f);
            let coin = read.coins.iter().find(|c| c.utxo.outpoint == held).unwrap();
            assert!(coin.utxo.is_locked && !coin.user_locked && !coin.dust_locked);
            assert_eq!(read.funding_policy().free_duffs(), COIN);
        };
        locked();
        f.engine.block_on(funding.build(free, &[held]));
        locked();
    }
}

/// The permit itself keeps a held coin from the library, also where the
/// funding's own fence didn't.
#[test]
fn a_permit_alone_keeps_a_held_coin_out() {
    for action in ACTIONS {
        let f = fixture(false);
        let (_, coin) = f.coin();
        manual(&f, coin);
        let funding = Funding::new(&f, action);
        f.engine.block_on(async {
            let fence = f.session.coin_fence(f.wallet).await.unwrap();
            let read = f.session.fenced_coins(&fence).await.unwrap();
            assert_eq!(read.funding_policy().excluded, [coin]);
            let call = f
                .session
                .funding_call_permit(
                    &funding.lease,
                    funding.step.clone(),
                    flow::LOCK_DUFFS,
                    funding.step.clone(),
                    funding.key,
                    fence,
                )
                .await
                .unwrap();
            let funded = funding.fund(&call).await;
            assert_eq!(
                funded,
                Err(FundError::Insufficient {
                    available: 0,
                    needed: flow::LOCK_DUFFS + crate::fees::asset_lock_fee_bound(0),
                }),
                "{action:?}"
            );
            assert_eq!(call.signatures().released(), 0);
            call.finish_funded(&funded).await;
            assert!(
                funding
                    .lib
                    .wallet
                    .asset_locks()
                    .list_tracked_locks()
                    .await
                    .is_empty()
            );
        });
    }
}

#[test]
fn free_collateral_pays_and_an_arriving_coin_does_not_block() {
    for action in ACTIONS {
        for (value, arriving) in [
            (MASTERNODE_COLLATERAL, true),
            (MASTERNODE_COLLATERAL, false),
            (EVONODE_COLLATERAL, false),
        ] {
            let f = fixture(false);
            let coin = credit(&f, value, true);
            let free = if arriving {
                let (wallet, free) = f.coin();
                f.engine.block_on(async {
                    wallet
                        .state_mut()
                        .await
                        .core_wallet
                        .accounts
                        .standard_bip44_accounts
                        .get_mut(&0)
                        .unwrap()
                        .utxos
                        .get_mut(&coin)
                        .unwrap()
                        .is_confirmed = false;
                });
                free
            } else {
                coin
            };
            let funding = Funding::new(&f, action);
            f.engine.block_on(funding.build(free, &[]));
        }
    }
}

#[test]
fn held_collateral_and_its_neighbors_follow_the_same_rule_on_every_route() {
    for action in ACTIONS {
        for size in [MASTERNODE_COLLATERAL, EVONODE_COLLATERAL] {
            for hold in ["reserved", "operation", "session", "history"] {
                for value in [size - 1, size, size + 1] {
                    if hold == "history" && size != value {
                        continue;
                    }
                    let f = fixture(false);
                    let (_, free) = f.coin();
                    let coin = credit(&f, value, hold != "history");
                    match hold {
                        "reserved" => reserve(&f, coin),
                        "operation" => operation(&f, coin, true),
                        "session" => shared_session(&f, coin),
                        "history" => manual(&f, coin),
                        _ => unreachable!(),
                    }
                    let read = snapshot(&f);
                    let c = read.coins.iter().find(|c| c.utxo.outpoint == coin).unwrap();
                    assert_eq!(c.user_locked, hold != "reserved");
                    assert_eq!(c.awaiting_history, hold == "history");
                    let funding = Funding::new(&f, action);
                    if value == size {
                        assert_eq!(
                            f.engine.block_on(funding.permit()).unwrap_err(),
                            FundError::CoinsLocked,
                            "{action:?} {value} {hold}"
                        );
                    } else {
                        f.engine.block_on(funding.build(free, &[coin]));
                    }
                }
            }
        }
    }
}

#[test]
fn an_operation_fee_coin_without_a_row_cannot_lower_the_input_count() {
    let f = fixture(false);
    let (_, coin) = f.coin();
    operation(&f, coin, false);
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    small_coins(&f, &wallet, 60_000);
    let read = snapshot(&f);
    assert!(!read.free_outpoints().contains(&coin));
    f.engine.block_on(async {
        let platform = PwFund::open(&f.session, f.wallet).await.unwrap();
        let shield = PwShielded::open(&f.session, f.wallet).await.unwrap();
        for values in [
            platform.coin_values().await.unwrap(),
            shield.coin_values().await.unwrap(),
        ] {
            assert_eq!(
                crate::platform::lock_inputs::least(&values, flow::LOCK_DUFFS + 1),
                Some(51)
            );
        }
    });
}

fn store_coins(f: &Fixture, lock: Option<&platform_wallet::TrackedAssetLock>) {
    use platform_wallet::changeset::{AssetLockChangeSet, AssetLockEntry};
    let new_utxos = snapshot(f).coins.into_iter().map(|c| c.utxo).collect();
    let changes = PlatformWalletChangeSet {
        core: Some(CoreChangeSet {
            new_utxos,
            synced_height: Some(1_000),
            ..Default::default()
        }),
        asset_locks: lock.map(|row| AssetLockChangeSet {
            asset_locks: [(row.out_point, AssetLockEntry::from(row))].into(),
            removed: Default::default(),
        }),
        ..Default::default()
    };
    f.session
        .live()
        .unwrap()
        .store
        .store(f.wallet.0, changes)
        .unwrap();
}

#[test]
fn a_row_added_during_exclusion_survives_release_and_reopen() {
    for action in ACTIONS {
        let mut f = fixture(false);
        let (_, free) = f.coin();
        let (_, user) = f.coin_at(1);
        let small = credit(&f, 700, true);
        let collateral = credit(&f, MASTERNODE_COLLATERAL, true);
        for coin in [user, small] {
            reserve(&f, coin);
        }
        manual(&f, collateral);
        store_coins(&f, None);
        {
            let funding = Funding::new(&f, action);
            let call = f.engine.block_on(funding.permit()).unwrap();
            f.engine.block_on(async {
                let state = funding.lib.wallet.state().await;
                for coin in [user, small, collateral] {
                    assert!(state.core_wallet.is_outpoint_locked(&coin));
                }
            });
            manual(&f, user);
            dust(&f, small, 700);
            call.finish(false);
        }
        let check = |f: &Fixture| {
            let read = snapshot(f);
            for op in [user, small, collateral, free] {
                let coin = read.coins.iter().find(|c| c.utxo.outpoint == op).unwrap();
                assert_eq!(coin.user_locked, op != free, "{action:?} {op}");
                assert_eq!(coin.dust_locked, op == small);
                assert!(!coin.utxo.is_locked);
            }
        };
        check(&f);
        reopen_with(&mut f, None);
        check(&f);
    }
}

#[test]
fn a_reopened_tracked_input_keeps_its_lock_and_resumes_after_funding() {
    use dashcore::ephemerealdata::instant_lock::InstantLock;
    use dpp::identity::state_transition::asset_lock_proof::InstantAssetLockProof;
    use dpp::prelude::AssetLockProof;
    for action in ACTIONS {
        for (value, other, own_lock) in [
            (2 * COIN, COIN, false),
            (MASTERNODE_COLLATERAL, MASTERNODE_COLLATERAL + COIN, false),
            (MASTERNODE_COLLATERAL, COIN, false),
            (MASTERNODE_COLLATERAL, COIN, true),
            (EVONODE_COLLATERAL, EVONODE_COLLATERAL + COIN, false),
            (EVONODE_COLLATERAL, COIN, false),
            (EVONODE_COLLATERAL, COIN, true),
        ] {
            let mut f = fixture(false);
            let input = credit(&f, value, true);
            let tx = {
                let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
                let lease = f.lease();
                let signer = lease.uncounted_funding_signer().unwrap();
                f.engine
                    .block_on(wallet.asset_locks().build_asset_lock_transaction(
                        flow::LOCK_DUFFS,
                        0,
                        Kind::IdentityRegistration,
                        9,
                        &signer,
                    ))
                    .unwrap()
                    .0
            };
            assert_eq!(tx.input[0].previous_output, input);
            let point = OutPoint::new(tx.txid(), 0);
            let tracked = platform_wallet::TrackedAssetLock {
                transaction: tx.clone(),
                identity_index: 9,
                ..built_lock(point, input)
            };
            let (wallet, free) = f.coin();
            if own_lock {
                manual(&f, input);
            }
            f.engine.block_on(async {
                let mut state = wallet.state_mut().await;
                let account = state
                    .core_wallet
                    .accounts
                    .standard_bip44_accounts
                    .get_mut(&0)
                    .unwrap();
                account.utxos.get_mut(&free).unwrap().txout.value = other;
            });
            drop(wallet);
            store_coins(&f, Some(&tracked));
            reopen_with(&mut f, None);
            let funding = Funding::new(&f, action);
            let wallet = &funding.lib.wallet;
            let read = snapshot(&f);
            let coin = read
                .coins
                .iter()
                .find(|c| c.utxo.outpoint == input)
                .unwrap();
            assert!(coin.lock_input && !coin.utxo.is_locked);
            assert_eq!(coin.user_locked, own_lock);
            let excluded = !matches!(value, MASTERNODE_COLLATERAL | EVONODE_COLLATERAL) || own_lock;
            f.engine.block_on(async {
                let fence = funding.lib.fence().await.unwrap();
                assert_eq!(
                    wallet
                        .state()
                        .await
                        .core_wallet
                        .accounts
                        .standard_bip44_accounts[&0]
                        .utxos[&input]
                        .is_locked,
                    excluded
                );
                assert!(!fence.checked_coins().unwrap().contains(&input));
                drop(fence);
                f.session.leases.note_resumed(f.wallet, point.txid);
                if excluded {
                    funding.build(free, &[input]).await;
                } else if other > value {
                    funding.build(free, &[]).await;
                } else {
                    let call = funding.permit().await.unwrap();
                    let funded = funding.fund(&call).await;
                    assert_eq!(funded, Err(FundError::CoinsLocked));
                    assert_eq!(call.signatures().released(), 0);
                    call.finish_funded(&funded).await;
                }
                {
                    let mut state = wallet.state_mut().await;
                    let row = state.tracked_asset_locks.get_mut(&point).unwrap();
                    assert_eq!(row.transaction, tx);
                    let islock = InstantLock {
                        txid: point.txid,
                        ..Default::default()
                    };
                    row.proof = Some(AssetLockProof::Instant(InstantAssetLockProof::new(
                        islock,
                        tx.clone(),
                        0,
                    )));
                    row.status = platform_wallet::AssetLockStatus::InstantSendLocked;
                }
                f.session
                    .resume_asset_lock_once(Arc::clone(wallet), point, Duration::ZERO)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
            });
        }
    }
}

#[test]
fn three_hundred_dust_locks_leave_the_large_coin_for_funding() {
    for action in ACTIONS {
        let f = fixture(false);
        let (wallet, free) = f.coin();
        let coins = f.engine.block_on(async {
            let mut state = wallet.state_mut().await;
            let account = state
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&0)
                .unwrap();
            let mut utxo = account.utxos[&free].clone();
            utxo.txout.value = 700;
            (1..=300)
                .map(|vout| {
                    utxo.outpoint.vout = vout;
                    account.utxos.insert(utxo.outpoint, utxo.clone());
                    utxo.outpoint
                })
                .collect::<Vec<_>>()
        });
        for &coin in &coins {
            dust(&f, coin, 700);
        }
        let funding = Funding::new(&f, action);
        f.engine.block_on(async {
            let fence = f.session.coin_fence(f.wallet).await.unwrap();
            let read = f.session.fenced_coins(&fence).await.unwrap();
            let start = Instant::now();
            f.session.exclude_funding_under_fence(&fence, &read).await.unwrap();
            let excluded = start.elapsed();
            let start = Instant::now();
            drop(fence);
            drop(f.session.coin_fence(f.wallet).await.unwrap());
            let released = start.elapsed();
            eprintln!("{action:?}: 300 dust locks, exclude {excluded:?}, release and reacquire {released:?}");
            funding.build(free, &coins).await;
        });
        assert_eq!(
            snapshot(&f)
                .funding_held_coins()
                .filter(|c| c.hold == CoinHold::DustLock)
                .count(),
            300
        );
    }
}
