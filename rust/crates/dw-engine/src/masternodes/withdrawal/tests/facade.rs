//! The facade's withdrawal calls on a real session (MG-13 P13, mn-engine
//! §2.5): `withdrawal_quote`, `withdraw_credits`, `retry_withdrawal`,
//! `withdrawals`, `recheck_withdrawal` and `mark_withdrawal`, over the
//! scripted [`Platform`] (the runtime's [`Seam`]) with the vault's attached
//! keys, a real `MasternodeWithdraw` grant and its lease. Each call's
//! success, the `withdrawal_ready` wait (P4), and each of §4's withdrawal
//! codes from its trigger.

use std::future::Future;
use std::time::Instant;

use super::*;
use crate::masternodes::{
    CreditWithdrawal, CreditWithdrawalState as State, Masternodes, MasternodesError,
    WithdrawalCheckingReason, WithdrawalDestinationCheck, WithdrawalKeyChoice as Key,
    WithdrawalKeySource, WithdrawalMark as Mark, WithdrawalReview,
};
use crate::platform::lease::session_tests::{Fixture, fixture};
use dashcore::{OutPoint, Transaction};
use key_wallet::transaction_checking::TransactionContext;

/// The core tests' waits, with no background recheck during a test.
const FACADE_WAITS: Waits = Waits {
    recheck: Duration::from_secs(3600),
    ..WAITS
};

/// A real session over the scripted Platform.
struct Fa {
    f: Fixture,
    plat: Arc<Platform>,
    mn: Masternodes,
}

fn reviewed(key: Key) -> WithdrawalReview {
    match key {
        Key::Owner => WithdrawalReview::Owner {
            address: address(&payout_script()),
        },
        Key::Payout => WithdrawalReview::Payout {
            identity_key_id: 0,
            source: WithdrawalKeySource::AttachedPayout,
        },
    }
}

impl Fa {
    /// The vault holds the masternode's owner and payout keys when
    /// `attached`; SPV's header tip is Platform's core height.
    fn new(attached: bool) -> Self {
        let f = fixture(false);
        f.session
            .trust
            .set_mode(crate::platform::trust::TrustMode::Enforcing);
        assert_eq!(f.session.trust.rule_5(), Rule5::Enforce);
        if attached {
            for (role, secret) in [("owner", &OWNER_SECRET), ("payout", &PAYOUT_SECRET)] {
                (f.session.vault())
                    .store_masternode_key(&PRO_TX, role, secret)
                    .unwrap();
            }
        }
        let fa = Self {
            mn: f.session.masternodes(),
            plat: Platform::new(&PRO_TX),
            f,
        };
        fa.tip(Some(TIP));
        fa
    }

    fn tip(&self, header_tip: Option<u32>) {
        self.seam(header_tip, FACADE_WAITS);
    }

    fn seam(&self, header_tip: Option<u32>, waits: Waits) {
        *self.f.session.masternodes.withdrawals.seam.lock().unwrap() = Some(Seam {
            platform: Arc::clone(&self.plat),
            header_tip,
            waits,
        });
    }

    fn on<T>(&self, fut: impl Future<Output = T>) -> T {
        self.f.engine.block_on(fut)
    }

    /// The `MasternodeWithdraw` grant the user confirms (P12): the amount
    /// and the fee reserve, and a payout key's destination.
    fn grant(&self, max_credits: u64, destination: Option<&CoreScript>) -> String {
        self.grant_for(&PRO_TX, max_credits, destination)
    }

    /// The grant of [`Self::grant`] bound to the masternode `pro_tx`.
    fn grant_for(
        &self,
        pro_tx: &[u8; 32],
        max_credits: u64,
        destination: Option<&CoreScript>,
    ) -> String {
        self.f.grant(
            GrantPurpose::MasternodeWithdraw {
                pro_tx_hash: *pro_tx,
                max_credits,
                destination: destination.map(|s| WithdrawalDestination::of_script(s.as_bytes())),
            },
            Credential::None,
        )
    }

    /// `withdraw_credits` of `credits` by `key` to `to` (a payout key's
    /// default: its own address), under the grant of exactly that.
    fn withdraw(
        &self,
        key: Key,
        credits: u64,
        to: Option<&CoreScript>,
    ) -> Result<CreditWithdrawal, MasternodesError> {
        let bound = (key == Key::Payout).then(|| to.cloned().unwrap_or_else(payout_script));
        let grant = self.grant(credits + fee(), bound.as_ref());
        self.withdraw_with(key, credits, to, grant)
    }

    fn withdraw_with(
        &self,
        key: Key,
        credits: u64,
        to: Option<&CoreScript>,
        grant: String,
    ) -> Result<CreditWithdrawal, MasternodesError> {
        self.on(self.mn.withdraw_credits(
            self.f.wallet,
            display_hex(&PRO_TX),
            reviewed(key),
            WithdrawAmount::Credits { credits },
            to.map(address),
            grant,
        ))
    }

    fn quote(&self) -> Result<crate::masternodes::WithdrawalQuote, MasternodesError> {
        self.on(self
            .mn
            .withdrawal_quote(self.f.wallet, display_hex(&PRO_TX)))
    }

    fn records(&self) -> Vec<CreditWithdrawal> {
        self.on(self.mn.withdrawals(display_hex(&PRO_TX))).unwrap()
    }

    fn recheck(&self, id: &str) -> Result<CreditWithdrawal, MasternodesError> {
        self.on(self.mn.recheck_withdrawal(id.into()))
    }

    fn generation(&self) -> u64 {
        self.f.session.masternodes.generation()
    }
}

fn fee() -> u64 {
    Rules::at(PlatformVersion::latest()).unwrap().fee
}

/// A ProUpRegTx of `PRO_TX` signed in the app (MG-04's `update_registrar` row).
fn signed_op(id: &str) -> MasternodeOpRow {
    MasternodeOpRow {
        id: id.into(),
        kind: "update_registrar".into(),
        terms: "{}".into(),
        request: "{}".into(),
        unsigned_tx: None,
        sign_address: None,
        sign_message: None,
        fee_inputs: "[]".into(),
        signed_tx: Some(vec![2]),
        txid: Some("ab".repeat(32)),
        pro_tx_hash: Some(display_hex(&PRO_TX)),
        locked_collateral: false,
        fee: 7,
        created_at: 1,
        signed_at: Some(1),
        sent_at: None,
        last_error: None,
    }
}

fn address(script: &CoreScript) -> String {
    dashcore::Address::from_script(
        &dashcore::ScriptBuf::from_bytes(script.as_bytes().to_vec()),
        Network::Regtest,
    )
    .unwrap()
    .to_string()
}

fn code<T: std::fmt::Debug>(r: Result<T, MasternodesError>) -> &'static str {
    r.unwrap_err().code()
}

/// Waits up to `bound` for `done`.
fn until(bound: Duration, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + bound;
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

// ---------------------------------------------------------------------------
// The calls.

#[test]
fn the_quote_shows_the_held_keys_the_rules_and_each_fixed_destination() {
    let fa = Fa::new(true);
    let q = fa.quote().unwrap();
    assert_eq!(q.pro_tx_hash, display_hex(&PRO_TX));
    let owner = q.owner_key.unwrap();
    assert_eq!(
        (owner.kind, owner.source, owner.identity_key_id),
        (Key::Owner, WithdrawalKeySource::AttachedOwner, 1)
    );
    let [payout] = q.payout_keys.as_slice() else {
        panic!("one payout key: {:?}", q.payout_keys);
    };
    assert_eq!(
        (payout.kind, &payout.source, payout.identity_key_id),
        (Key::Payout, &WithdrawalKeySource::AttachedPayout, 0)
    );
    let rules = Rules::at(PlatformVersion::latest()).unwrap();
    assert_eq!(
        (
            q.rules.min_credits,
            q.rules.max_credits,
            q.rules.fee_credits
        ),
        (rules.min, rules.max, rules.fee)
    );
    let claimable = rules.credits(BALANCE, WithdrawAmount::All).unwrap();
    assert_eq!(q.claimable_credits, claimable);
    assert_eq!(
        q.expected_duffs,
        Some(expected_duffs(claimable, PlatformVersion::latest()).unwrap())
    );
    // The owner key's destination is Drive's window: the payout key's
    // address here, as is the payout key's own.
    let fixed = WithdrawalDestinationCheck::Fixed {
        address: address(&payout_script()),
        platform_height: 10,
        core_height: TIP,
        header_tip: TIP,
        lag: 0,
    };
    assert_eq!(q.owner_destination.as_ref(), Some(&fixed));
    assert_eq!(q.payout_destination.as_ref(), Some(&fixed));
    assert!(q.status.identity_found);
    assert_eq!(q.status.balance, Some(BALANCE));
    let keys: Vec<_> = (q.status.keys.iter())
        .map(|k| (k.id, k.purpose.as_str(), k.disabled))
        .collect();
    assert_eq!(keys, [(0, "transfer", false), (1, "owner", false)]);
    assert_eq!((q.status.header_tip, q.status.lag), (Some(TIP), Some(0)));
    assert!(q.open.is_none());
    assert!(fa.plat.sent().is_empty(), "a quote sends nothing");
}

#[test]
fn a_quote_while_platform_is_behind_returns_checking_at_once_and_signals_when_it_catches_up() {
    let fa = Fa::new(true);
    fa.tip(Some(TIP + 5));
    let before = fa.generation();
    let started = Instant::now();
    let q = fa.quote().unwrap();
    // At once: not after the wait's bound (FACADE_WAITS.quote).
    assert!(
        started.elapsed() < FACADE_WAITS.quote,
        "{:?}",
        started.elapsed()
    );
    let checking = WithdrawalDestinationCheck::Checking {
        reason: WithdrawalCheckingReason::PlatformBehind,
    };
    assert_eq!(q.owner_destination.as_ref(), Some(&checking));
    assert_eq!(q.payout_destination.as_ref(), Some(&checking));
    assert_eq!(q.status.lag, Some(5));
    // The wait reads again in the background; once Platform's core height
    // reaches the header tip, §6's event goes out (`withdrawal_ready`).
    assert!(until(Duration::from_millis(200), || fa
        .plat
        .reads(Read::Identity)
        >= 2));
    fa.plat.with(|w| w.core_height = TIP + 5);
    assert!(
        until(Duration::from_secs(3), || fa.generation() > before),
        "withdrawal_ready"
    );
    let q = fa.quote().unwrap();
    assert!(
        matches!(
            q.owner_destination,
            Some(WithdrawalDestinationCheck::Fixed { lag: 0, .. })
        ),
        "{q:?}"
    );
}

/// Fix round 1 M1: a quote in flight when the close begins starts no
/// `withdrawal_ready` wait. Once the close returns, nothing reads Platform
/// for it, signals, or holds the session.
#[test]
fn a_quote_in_flight_at_close_starts_no_ready_wait() {
    let fa = Fa::new(true);
    fa.tip(Some(TIP + 5));
    // The quote's identity read waits until the close has begun.
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let held: Hook = Box::new(move || {
        entered_tx.send(()).unwrap();
        released.recv().unwrap();
    });
    *fa.plat.hook.lock().unwrap() = Some((Read::Identity, held));
    let withdrawals = &fa.f.session.masternodes.withdrawals;
    std::thread::scope(|scope| {
        let quote = scope.spawn(|| fa.quote());
        entered.recv().unwrap();
        let close = scope.spawn(|| fa.on(fa.f.engine.close_network(crate::DashNetwork::Regtest)));
        assert!(until(Duration::from_secs(5), || withdrawals
            .work
            .is_closed()));
        release.send(()).unwrap();
        let q = quote.join().unwrap().unwrap();
        assert_eq!(
            q.owner_destination,
            Some(WithdrawalDestinationCheck::Checking {
                reason: WithdrawalCheckingReason::PlatformBehind,
            })
        );
        assert!(close.join().unwrap().unwrap());
    });
    // Platform catches up: a wait would read it and signal.
    let (reads, generation) = (fa.plat.reads(Read::Identity), fa.generation());
    fa.plat.with(|w| w.core_height = TIP + 5);
    std::thread::sleep(FACADE_WAITS.poll * 10);
    assert_eq!(fa.plat.reads(Read::Identity), reads, "a wait read Platform");
    assert_eq!(fa.generation(), generation, "withdrawal_ready after close");
    // The test's handles are the session's last.
    let session = Arc::downgrade(&fa.f.session);
    let Fa { f, mn, .. } = fa;
    drop(mn);
    let crate::platform::lease::session_tests::Fixture { session: held, .. } = f;
    drop(held);
    assert!(session.upgrade().is_none(), "something holds the session");
}

/// Fix round 2 m1 (r1 Opus m2, Sol m1): the ready wait reads a barrier's
/// operation row on the tracked app database path. A barrier Platform's
/// window doesn't clear sends the wait to that row; with the read held,
/// close doesn't return until the read has.
#[test]
fn close_waits_for_the_ready_waits_barrier_row_read() {
    let fa = Fa::new(true);
    fa.tip(Some(TIP + 5));
    fa.quote().unwrap();
    let withdrawals = &fa.f.session.masternodes.withdrawals;
    let pause = Arc::new(crate::coins::TestPause::default());
    *withdrawals.pause_op_read.lock().unwrap() = Some(Arc::clone(&pause));
    // A payout change signed in the app to a script the window doesn't pay.
    let row = signed_op("op-1");
    let elsewhere = CoreScript::new_p2pkh([0x66; 20]);
    (fa.f.session.live().unwrap().appdb)
        .insert_masternode_op_with_barrier_durable(
            &fa.f.wallet.to_string(),
            &row,
            &[],
            1,
            Some(elsewhere.as_bytes()),
        )
        .unwrap();
    assert!(
        until(Duration::from_secs(5), || pause
            .reached
            .load(Ordering::SeqCst)),
        "the wait reads the barrier's operation row"
    );
    std::thread::scope(|scope| {
        let close = scope.spawn(|| fa.on(fa.f.engine.close_network(crate::DashNetwork::Regtest)));
        assert!(until(Duration::from_secs(5), || withdrawals
            .work
            .is_closed()));
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !close.is_finished(),
            "close returned while the barrier's row read was running"
        );
        assert!(!pause.done.load(Ordering::SeqCst));
        pause.release.notify_one();
        assert!(close.join().unwrap().unwrap());
        assert!(pause.done.load(Ordering::SeqCst), "the read ended first");
    });
}

#[test]
fn the_ready_wait_stops_at_its_bound_and_one_runs_per_masternode() {
    let fa = Fa::new(true);
    fa.tip(Some(TIP + 5));
    let before = fa.generation();
    fa.quote().unwrap();
    fa.quote().unwrap();
    // Two quotes, one wait: at most one read per poll, plus the quotes'.
    std::thread::sleep(FACADE_WAITS.quote + Duration::from_millis(500));
    let polls = FACADE_WAITS.quote.as_millis() / FACADE_WAITS.poll.as_millis();
    let reads = fa.plat.reads(Read::Identity) as u128;
    assert!(reads <= polls + 3, "{reads} identity reads for one wait");
    assert_eq!(fa.generation(), before, "no withdrawal_ready while behind");
    // Past its bound, a catch-up signals nothing until the next quote.
    fa.plat.with(|w| w.core_height = TIP + 5);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fa.generation(), before);
}

#[test]
fn an_owner_key_withdrawal_is_stored_sent_and_done_on_its_document() {
    let fa = Fa::new(true);
    let before = fa.generation();
    let r = fa.withdraw(Key::Owner, AMOUNT, None).unwrap();
    assert_eq!(r.state, State::Sent);
    assert_eq!((r.key, r.credits, r.nonce), (Key::Owner, AMOUNT, 3));
    assert_eq!(r.pro_tx_hash, display_hex(&PRO_TX));
    assert_eq!(r.identity, shown(&identity_of(&PRO_TX)));
    assert_eq!(r.created_by, fa.f.wallet.to_string());
    assert_eq!(r.destination, None);
    assert_eq!(r.expected_destination, Some(address(&payout_script())));
    assert!(r.sent_at.is_some());
    assert_eq!(fa.plat.sent().len(), 1);
    assert!(fa.generation() > before, "a changed record is §6's event");
    // Platform executes it; the recheck finds its document.
    assert_eq!(fa.plat.block(), 1);
    let done = fa.recheck(&r.id).unwrap();
    assert_eq!(done.state, State::Done);
    assert_eq!(done.paid_to, Some(address(&payout_script())));
    assert_eq!(
        done.document_status,
        Some(crate::platform::WithdrawalStatus::Queued)
    );
    let proof = done.proof.clone().unwrap();
    assert_eq!(
        proof.document_id,
        document_id(&identity_of(&PRO_TX), 3, &payout_script())
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58)
    );
    assert_eq!(fa.records(), vec![done]);
}

#[test]
fn owner_review_is_checked_before_redeeming_the_grant_on_send_and_retry() {
    for retry in [false, true] {
        let fa = Fa::new(true);
        let refused = retry.then(|| {
            fa.plat.answer(Answer::Refused("refused".into()), false);
            fa.withdraw(Key::Payout, AMOUNT, None).unwrap().id
        });
        let before = fa.records();
        let count = fa.plat.sent().len();
        let grant = fa.grant(AMOUNT + fee(), None);
        let send = |address| {
            let review = WithdrawalReview::Owner { address };
            let amount = WithdrawAmount::Credits { credits: AMOUNT };
            match &refused {
                Some(id) => fa.on(fa.mn.retry_withdrawal(
                    fa.f.wallet,
                    display_hex(&PRO_TX),
                    id.clone(),
                    review,
                    amount,
                    None,
                    grant.clone(),
                )),
                None => fa.on(fa.mn.withdraw_credits(
                    fa.f.wallet,
                    display_hex(&PRO_TX),
                    review,
                    amount,
                    None,
                    grant.clone(),
                )),
            }
        };
        assert_eq!(code(send("invalid".into())), "invalid_argument");
        assert_eq!(
            code(send(address(&CoreScript::new_p2pkh([42; 20])))),
            "masternodes.withdraw_destination_changed"
        );
        assert_eq!(fa.records(), before);
        assert_eq!(fa.plat.sent().len(), count);
        send(address(&payout_script())).unwrap();
        assert_eq!(fa.plat.sent().len(), count + 1);
    }
}

#[test]
fn a_rotated_payout_key_cannot_spend_the_reviewed_grant_on_send_or_retry() {
    for retry in [false, true] {
        let fa = Fa::new(true);
        let refused = retry.then(|| {
            fa.plat.answer(Answer::Refused("refused".into()), false);
            fa.withdraw(Key::Payout, AMOUNT, None).unwrap().id
        });
        let before = fa.records();
        let count = fa.plat.sent().len();
        let to = CoreScript::new_p2pkh([0x42; 20]);
        let grant = fa.grant(AMOUNT + fee(), Some(&to));
        let send = |review| {
            let amount = WithdrawAmount::Credits { credits: AMOUNT };
            let destination = Some(address(&to));
            match &refused {
                Some(id) => fa.on(fa.mn.retry_withdrawal(
                    fa.f.wallet,
                    display_hex(&PRO_TX),
                    id.clone(),
                    review,
                    amount,
                    destination,
                    grant.clone(),
                )),
                None => fa.on(fa.mn.withdraw_credits(
                    fa.f.wallet,
                    display_hex(&PRO_TX),
                    review,
                    amount,
                    destination,
                    grant.clone(),
                )),
            }
        };
        for (identity_key_id, source) in [
            (7, WithdrawalKeySource::AttachedPayout),
            (0, WithdrawalKeySource::WalletPayout { path: "m/1".into() }),
        ] {
            assert_eq!(
                code(send(WithdrawalReview::Payout {
                    identity_key_id,
                    source
                })),
                "masternodes.withdraw_destination_changed"
            );
            assert_eq!(fa.records(), before);
            assert_eq!(fa.plat.sent().len(), count);
        }
        send(reviewed(Key::Payout)).unwrap();
        assert_eq!(fa.plat.sent().len(), count + 1);
    }
}

#[test]
fn a_payout_key_withdrawal_pays_the_destination_its_grant_binds() {
    // By default, the key's own address.
    let fa = Fa::new(true);
    let r = fa.withdraw(Key::Payout, AMOUNT, None).unwrap();
    assert_eq!(r.destination, Some(address(&payout_script())));
    assert_eq!(
        decoded(&fa.plat.sent()[0]).output_script,
        Some(payout_script())
    );

    // A chosen address, under a grant bound to it.
    let fa = Fa::new(true);
    let to = CoreScript::new_p2pkh([0x42; 20]);
    // A grant bound to another destination: the vault's scope refuses to
    // sign (`signer`), and nothing is stored or sent.
    let other = fa.grant(AMOUNT + fee(), Some(&payout_script()));
    let e = fa
        .withdraw_with(Key::Payout, AMOUNT, Some(&to), other)
        .unwrap_err();
    assert_eq!(e.code(), "signer");
    assert!(fa.plat.sent().is_empty());
    assert!(fa.records().is_empty());
    let r = fa.withdraw(Key::Payout, AMOUNT, Some(&to)).unwrap();
    assert_eq!(r.destination, Some(address(&to)));
    assert_eq!(decoded(&fa.plat.sent()[0]).output_script, Some(to.clone()));
    fa.plat.block();
    let done = fa.recheck(&r.id).unwrap();
    assert_eq!(
        (done.state, done.paid_to),
        (State::Done, Some(address(&to)))
    );
}

#[test]
fn try_again_supersedes_the_refused_record_with_a_sibling_at_its_nonce() {
    let fa = Fa::new(true);
    fa.plat
        .answer(Answer::Refused("10001 merits".into()), false);
    let refused = fa.withdraw(Key::Payout, AMOUNT, None).unwrap();
    assert_eq!(refused.state, State::Refused);
    assert_eq!(refused.state_reason.as_deref(), Some("10001 merits"));
    // Another key and amount: P2–P4 apply again.
    let half = AMOUNT / 2;
    let grant = fa.grant(half + fee(), None);
    let sibling = fa
        .on(fa.mn.retry_withdrawal(
            fa.f.wallet,
            display_hex(&PRO_TX),
            refused.id.clone(),
            reviewed(Key::Owner),
            WithdrawAmount::Credits { credits: half },
            None,
            grant,
        ))
        .unwrap();
    assert_eq!(
        (sibling.nonce, sibling.key, sibling.credits),
        (refused.nonce, Key::Owner, half)
    );
    let states: Vec<_> = fa
        .records()
        .iter()
        .map(|r| (r.id.clone(), r.state))
        .collect();
    assert_eq!(
        states,
        [(refused.id, State::Superseded), (sibling.id, State::Sent)]
    );
}

/// Sol M1 (r1): a Try again withdraws from the masternode the user acted
/// on. Evonodes A and B pay different payout addresses, and B has a refused
/// record. With A's quote and a grant from it, B's record signs nothing,
/// sends nothing and redeems no grant, whichever hash the call names; so
/// does a withdrawal of B under A's grant. B's own grant then tries B's
/// record again.
#[test]
fn another_masternodes_record_or_grant_is_withdraw_target_mismatch() {
    let fa = Fa::new(true);
    let a = pro_tx(40);
    let a_script = CoreScript::new_p2pkh([0x55; 20]);
    fa.plat.with(|w| {
        (w.others).push(masternode_identity(
            &a,
            vec![other_key(0, 0x55), owner_key()],
        ));
    });
    (fa.f.session.vault())
        .store_masternode_key(&a, "owner", &OWNER_SECRET)
        .unwrap();
    fa.plat
        .answer(Answer::Refused("10001 merits".into()), false);
    let refused = fa.withdraw(Key::Owner, AMOUNT, None).unwrap();
    assert_eq!(refused.state, State::Refused);
    let sent = fa.plat.sent().len();

    let q = (fa.on(fa.mn.withdrawal_quote(fa.f.wallet, display_hex(&a)))).unwrap();
    let Some(WithdrawalDestinationCheck::Fixed { address: shown, .. }) = &q.owner_destination
    else {
        panic!("A's destination: {q:?}");
    };
    assert_eq!(shown, &address(&a_script));
    assert_ne!(shown, &address(&payout_script()));
    let a_grant = fa.grant_for(&a, AMOUNT + fee(), None);
    let retry = |hash: &[u8; 32], grant: &str| {
        fa.on(fa.mn.retry_withdrawal(
            fa.f.wallet,
            display_hex(hash),
            refused.id.clone(),
            reviewed(Key::Owner),
            WithdrawAmount::Credits { credits: AMOUNT },
            None,
            grant.to_owned(),
        ))
    };
    let unredeemed = |grant: &str| {
        (fa.f.session.vault())
            .check_grant(
                grant,
                dw_vault::GrantKind::MasternodeWithdraw,
                Some(&fa.f.wallet.0),
            )
            .is_ok()
    };
    let mismatch = "masternodes.withdraw_target_mismatch";
    // A's hash, B's record: refused on the record, before any Platform
    // read (the facade and the sign path both check it).
    let reads = fa.plat.reads(Read::Identity);
    assert_eq!(code(retry(&a, &a_grant)), mismatch);
    assert_eq!(fa.plat.reads(Read::Identity), reads);
    // The facade refuses it first: an invalid destination is
    // `invalid_argument` only once the call reaches the request.
    let to_nowhere = fa.on(fa.mn.retry_withdrawal(
        fa.f.wallet,
        display_hex(&a),
        refused.id.clone(),
        reviewed(Key::Payout),
        WithdrawAmount::Credits { credits: AMOUNT },
        Some("not an address".into()),
        a_grant.clone(),
    ));
    assert_eq!(code(to_nowhere), mismatch);
    // B's hash under A's grant: refused on the grant.
    assert_eq!(code(retry(&PRO_TX, &a_grant)), mismatch);
    assert_eq!(
        code(fa.withdraw_with(Key::Owner, AMOUNT, None, a_grant.clone())),
        mismatch
    );
    assert!(unredeemed(&a_grant), "no grant is redeemed");
    assert_eq!(fa.plat.sent().len(), sent, "nothing is sent");
    let states: Vec<_> = (fa.records().into_iter())
        .map(|r| (r.id, r.state))
        .collect();
    assert_eq!(states, [(refused.id.clone(), State::Refused)]);
    let none_of_a = fa.on(fa.mn.withdrawals(display_hex(&a))).unwrap();
    assert!(none_of_a.is_empty(), "nothing is signed for A");

    let b_grant = fa.grant(AMOUNT + fee(), None);
    let sibling = retry(&PRO_TX, &b_grant).unwrap();
    assert_eq!(
        (sibling.pro_tx_hash.as_str(), sibling.nonce),
        (display_hex(&PRO_TX).as_str(), refused.nonce)
    );
    assert!(!unredeemed(&b_grant));
}

#[test]
fn a_mark_applies_to_a_couldnt_confirm_record_only() {
    let fa = Fa::new(true);
    let r = fa.withdraw(Key::Payout, AMOUNT, None).unwrap();
    let mark = |m| fa.on(fa.mn.mark_withdrawal(r.id.clone(), m));
    assert_eq!(
        code(mark(Mark::Received)),
        "masternodes.withdrawal_mark_state"
    );
    fa.plat.lagging(Read::Document);
    let c = fa.recheck(&r.id).unwrap();
    assert_eq!(c.state, State::CouldntConfirm);
    let before = fa.generation();
    let m = mark(Mark::NotReceived).unwrap();
    assert_eq!(m.state, State::MarkedNotReceived);
    assert_eq!(m.mark, Some(Mark::NotReceived));
    assert!(m.marked_at.is_some());
    assert!(fa.generation() > before);
    assert_eq!(
        code(mark(Mark::Received)),
        "masternodes.withdrawal_mark_state"
    );
}

// ---------------------------------------------------------------------------
// §4's withdrawal codes, each from its trigger. Nothing is sent.

#[test]
fn no_usable_key_is_withdrawal_key_missing() {
    let fa = Fa::new(false);
    let q = fa.quote().unwrap();
    assert!(q.owner_key.is_none() && q.payout_keys.is_empty());
    for key in [Key::Owner, Key::Payout] {
        assert_eq!(
            code(fa.withdraw(key, AMOUNT, None)),
            "masternodes.withdrawal_key_missing"
        );
    }
    // The identity's matching key disabled: the same.
    let fa = Fa::new(true);
    fa.plat.with(|w| {
        w.identity = Some(masternode_identity(
            &PRO_TX,
            vec![payout_key(0), disabled(owner_key())],
        ))
    });
    assert_eq!(
        code(fa.withdraw(Key::Owner, AMOUNT, None)),
        "masternodes.withdrawal_key_missing"
    );
    assert!(fa.plat.sent().is_empty());
}

#[test]
fn a_shared_masternode_is_withdrawal_shared() {
    let fa = Fa::new(true);
    let marker = format!("masternodes.shared_seen:{}", display_hex(&PRO_TX));
    fa.on(fa
        .f
        .session
        .appdb_op(move |db| db.set_setting_durable(dw_appdb::GLOBAL_SCOPE, &marker, Some("1"))))
        .unwrap();
    assert_eq!(code(fa.quote()), "masternodes.withdrawal_shared");
    assert_eq!(
        code(fa.withdraw(Key::Owner, AMOUNT, None)),
        "masternodes.withdrawal_shared"
    );
    assert!(fa.plat.sent().is_empty());
}

#[test]
fn a_window_with_no_usable_transfer_key_is_withdrawal_no_payout_key() {
    let fa = Fa::new(true);
    fa.plat.with(|w| {
        w.identity = Some(masternode_identity(
            &PRO_TX,
            vec![disabled(payout_key(0)), owner_key()],
        ))
    });
    let e = fa.withdraw(Key::Owner, AMOUNT, None).unwrap_err();
    assert_eq!(e.code(), "masternodes.withdrawal_no_payout_key");
    assert!(matches!(e, MasternodesError::WithdrawalNoPayoutKey { .. }));
    assert!(fa.plat.sent().is_empty());
}

/// #2729: on a protocol version this build doesn't know, the owner key's
/// destination says so and its withdrawal is refused; the payout key's is
/// fixed and withdraws.
#[test]
fn an_unknown_protocol_version_holds_the_owner_key_only() {
    let fa = Fa::new(true);
    fa.plat.with(|w| w.protocol = 17);
    let q = fa.quote().unwrap();
    let reason = WithdrawalCheckingReason::UnknownProtocol;
    assert_eq!(
        q.owner_destination,
        Some(WithdrawalDestinationCheck::Checking { reason })
    );
    assert!(matches!(
        q.payout_destination,
        Some(WithdrawalDestinationCheck::Fixed { .. })
    ));
    assert_eq!(
        serde_json::to_value(reason).unwrap(),
        serde_json::json!(reason.as_str())
    );
    match fa.withdraw(Key::Owner, AMOUNT, None).unwrap_err() {
        MasternodesError::WithdrawalDestinationChecking { reason: r } => assert_eq!(r, reason),
        e => panic!("{e:?}"),
    }
    assert!(fa.plat.sent().is_empty());
    let r = fa.withdraw(Key::Payout, AMOUNT, None).unwrap();
    assert_eq!(r.state, State::Sent);
}

#[test]
fn each_failing_condition_is_withdrawal_destination_checking_with_its_reason() {
    let fa = Fa::new(true);
    let grant = fa.grant(AMOUNT + fee(), None);
    let reason = |e: MasternodesError| match e {
        MasternodesError::WithdrawalDestinationChecking { reason } => reason,
        e => panic!("{e:?}"),
    };
    let refused = |want| {
        let e = (fa.withdraw_with(Key::Owner, AMOUNT, None, grant.clone())).unwrap_err();
        assert_eq!(e.code(), "masternodes.withdrawal_destination_checking");
        assert_eq!(reason(e), want);
        assert!(fa.plat.sent().is_empty());
        assert!(fa.records().is_empty());
    };
    fa.tip(Some(TIP + 1));
    refused(WithdrawalCheckingReason::PlatformBehind);
    fa.tip(None);
    refused(WithdrawalCheckingReason::SpvUnsynced);
    fa.tip(Some(TIP));
    fa.plat.deviate(Read::Identity, Dev::Unverified, ALWAYS);
    refused(WithdrawalCheckingReason::Unverified);
    fa.plat.calm();
    // Each wait came before the grant: it is still unredeemed (P4).
    let r = fa.withdraw_with(Key::Owner, AMOUNT, None, grant.clone());
    assert_eq!(r.unwrap().state, State::Sent);

    // (b): a payout-change barrier whose operation can't be read (its
    // wallet unknown) holds until Platform pays its script (P16).
    let fa = Fa::new(true);
    let grant = fa.grant(AMOUNT + fee(), None);
    let row = signed_op("op");
    fa.on(fa.f.session.appdb_op(move |db| {
        db.insert_masternode_op_with_barrier_durable("w", &row, &[], 1, Some(&[0x51]))
    }))
    .unwrap();
    let q = fa.quote().unwrap();
    assert_eq!(
        q.owner_destination,
        Some(WithdrawalDestinationCheck::Checking {
            reason: WithdrawalCheckingReason::PayoutChangePending
        })
    );
    let e = (fa.withdraw_with(Key::Owner, AMOUNT, None, grant)).unwrap_err();
    assert_eq!(reason(e), WithdrawalCheckingReason::PayoutChangePending);
    assert!(fa.plat.sent().is_empty());
}

/// H-09 (MG's 1.0 ruling): in the degraded default a masternode
/// withdrawal holds rule 5 too. An identity read SPV did not verify, its
/// probe unverified as well, never shows a destination as checked and
/// sends nothing; an unverified nonce read refuses. Once the reads verify,
/// the same grant withdraws.
#[test]
fn the_degraded_default_refuses_a_withdrawal_on_unverified_reads() {
    let fa = Fa::new(true);
    fa.f.session
        .trust
        .set_mode(crate::platform::trust::TrustMode::Degraded);
    assert_eq!(fa.f.session.trust.rule_5(), Rule5::Probe);
    let grant = fa.grant(AMOUNT + fee(), None);
    fa.plat.deviate(Read::Identity, Dev::Unverified, ALWAYS);
    let checking = Some(WithdrawalDestinationCheck::Checking {
        reason: WithdrawalCheckingReason::Unverified,
    });
    let q = fa.quote().unwrap();
    assert_eq!(q.owner_destination, checking);
    assert_eq!(q.payout_destination, checking);
    assert_eq!(
        code(fa.withdraw_with(Key::Owner, AMOUNT, None, grant.clone())),
        "masternodes.withdrawal_destination_checking"
    );
    assert!(fa.plat.sent().is_empty());
    assert!(fa.records().is_empty());

    fa.plat.calm();
    fa.plat.deviate(Read::Nonce, Dev::Unverified, ALWAYS);
    assert_eq!(
        code(fa.withdraw_with(Key::Owner, AMOUNT, None, grant.clone())),
        "masternodes.withdrawal_unverified"
    );
    assert!(fa.plat.sent().is_empty());

    fa.plat.calm();
    let r = fa.withdraw_with(Key::Owner, AMOUNT, None, grant);
    assert_eq!(r.unwrap().state, State::Sent);
}

/// H-09: a quote whose destinations read `checking{unverified}` starts the
/// ready wait, and §6's event goes out once SPV verifies the read.
#[test]
fn an_unverified_quote_signals_once_its_read_verifies() {
    let fa = Fa::new(true);
    fa.f.session
        .trust
        .set_mode(crate::platform::trust::TrustMode::Degraded);
    fa.plat.deviate(Read::Identity, Dev::Unverified, ALWAYS);
    let before = fa.generation();
    let q = fa.quote().unwrap();
    let checking = Some(WithdrawalDestinationCheck::Checking {
        reason: WithdrawalCheckingReason::Unverified,
    });
    assert_eq!(q.owner_destination, checking);
    assert!(until(Duration::from_millis(500), || fa
        .plat
        .reads(Read::Identity)
        >= 2));
    assert_eq!(
        fa.generation(),
        before,
        "no withdrawal_ready while unverified"
    );
    fa.plat.calm();
    assert!(
        until(Duration::from_secs(3), || fa.generation() > before),
        "withdrawal_ready"
    );
}

/// H-09 (Astra M5): an identity read that is unverified at first, and
/// verified a moment later, withdraws in the same call: `withdraw` waits
/// for SPV within its bound rather than refusing on the first read. The
/// sign wait is long here so a loaded machine cannot run it out before the
/// verified read (#344).
#[test]
fn an_identity_read_verified_during_the_wait_withdraws() {
    let fa = Fa::new(true);
    fa.seam(
        Some(TIP),
        Waits {
            sign: Duration::from_secs(10),
            ..FACADE_WAITS
        },
    );
    fa.f.session
        .trust
        .set_mode(crate::platform::trust::TrustMode::Degraded);
    fa.plat.deviate(Read::Identity, Dev::Unverified, 2);
    let r = fa.withdraw(Key::Owner, AMOUNT, None);
    assert_eq!(r.unwrap().state, State::Sent);
}

#[test]
fn an_open_record_is_withdrawal_pending() {
    let fa = Fa::new(true);
    fa.withdraw(Key::Owner, AMOUNT, None).unwrap();
    assert_eq!(
        code(fa.withdraw(Key::Payout, AMOUNT, None)),
        "masternodes.withdrawal_pending"
    );
    assert_eq!(fa.plat.sent().len(), 1);
}

#[test]
fn an_unverified_nonce_read_under_enforce_is_withdrawal_unverified() {
    let fa = Fa::new(true);
    fa.plat.deviate(Read::Nonce, Dev::Unverified, ALWAYS);
    assert_eq!(
        code(fa.withdraw(Key::Owner, AMOUNT, None)),
        "masternodes.withdrawal_unverified"
    );
    assert!(fa.plat.sent().is_empty());
    assert!(fa.records().is_empty());
}

#[test]
fn try_again_from_another_state_is_withdrawal_retry_state() {
    let fa = Fa::new(true);
    let r = fa.withdraw(Key::Owner, AMOUNT, None).unwrap();
    assert_eq!(r.state, State::Sent);
    let grant = fa.grant(AMOUNT + fee(), None);
    let retry = fa.on(fa.mn.retry_withdrawal(
        fa.f.wallet,
        display_hex(&PRO_TX),
        r.id,
        reviewed(Key::Owner),
        WithdrawAmount::Credits { credits: AMOUNT },
        None,
        grant,
    ));
    assert_eq!(code(retry), "masternodes.withdrawal_retry_state");
    assert_eq!(fa.plat.sent().len(), 1);
}

#[test]
fn amounts_outside_drives_rules_are_withdrawal_amount_codes() {
    let fa = Fa::new(true);
    let rules = Rules::at(PlatformVersion::latest()).unwrap();
    let e = fa.withdraw(Key::Owner, rules.min - 1, None).unwrap_err();
    assert_eq!(e.code(), "masternodes.withdrawal_amount_out_of_range");
    assert!(matches!(
        e,
        MasternodesError::WithdrawalAmountOutOfRange { min, max } if (min, max) == (rules.min, rules.max)
    ));
    let e = fa.withdraw(Key::Owner, BALANCE, None).unwrap_err();
    assert_eq!(e.code(), "masternodes.withdrawal_amount_insufficient");
    assert!(matches!(
        e,
        MasternodesError::WithdrawalAmountInsufficient { needed, available }
            if needed == BALANCE + rules.fee && available == BALANCE
    ));
    // A grant short of the amount and the reserve: the lease refuses the
    // charge and nothing is signed.
    let short = fa.grant(AMOUNT, None);
    let e = fa
        .withdraw_with(Key::Owner, AMOUNT, None, short)
        .unwrap_err();
    assert_eq!(e.code(), "platform.grant_exceeded");
    assert!(fa.plat.sent().is_empty());
    assert!(fa.records().is_empty());
}

#[test]
fn unknown_records_identities_and_malformed_arguments_are_refused() {
    let fa = Fa::new(true);
    let unknown = "00".repeat(16);
    assert_eq!(
        code(fa.recheck(&unknown)),
        "masternodes.withdrawal_not_found"
    );
    assert_eq!(
        code(fa.on(fa.mn.mark_withdrawal(unknown.clone(), Mark::Received))),
        "masternodes.withdrawal_not_found"
    );
    let grant = fa.grant(AMOUNT + fee(), None);
    let retry = |id: String| {
        fa.on(fa.mn.retry_withdrawal(
            fa.f.wallet,
            display_hex(&PRO_TX),
            id,
            reviewed(Key::Owner),
            WithdrawAmount::All,
            None,
            grant.clone(),
        ))
    };
    assert_eq!(code(retry(unknown)), "masternodes.withdrawal_not_found");
    for bad in ["zz".to_string(), "AB".repeat(16), "ab".repeat(32)] {
        assert_eq!(code(fa.recheck(&bad)), "invalid_argument");
        assert_eq!(code(retry(bad)), "invalid_argument");
    }
    assert_eq!(
        code(fa.on(fa.mn.withdrawals("zz".into()))),
        "invalid_argument"
    );
    assert_eq!(
        code(fa.on(fa.mn.withdrawal_quote(fa.f.wallet, "zz".into()))),
        "invalid_argument"
    );
    // An owner key takes no destination.
    let to = CoreScript::new_p2pkh([0x42; 20]);
    assert_eq!(
        code(fa.withdraw_with(Key::Owner, AMOUNT, Some(&to), grant.clone())),
        "invalid_argument"
    );
    // Platform has no identity for the masternode.
    fa.plat.with(|w| w.identity = None);
    assert_eq!(code(fa.quote()), "masternodes.no_identity");
    assert!(fa.plat.sent().is_empty());
}

// ---------------------------------------------------------------------------
// #361: a payout change only the wallet's history holds (another
// installation's, or a restore's: no barrier row).

/// A ProUpRegTx of `pro_tx` changing its payout to `to`, spending the coin
/// `spends`.
fn payout_change(pro_tx: &[u8; 32], to: &CoreScript, spends: OutPoint) -> Transaction {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::provider_update_registrar::ProviderUpdateRegistrarPayload;
    Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: spends,
            ..Default::default()
        }],
        output: vec![],
        special_transaction_payload: Some(TransactionPayload::ProviderUpdateRegistrarPayloadType(
            ProviderUpdateRegistrarPayload {
                version: 2,
                pro_tx_hash: dashcore::Txid::from_byte_array(*pro_tx),
                provider_mode: 0,
                operator_public_key: dashcore::bls_sig_utils::BLSPublicKey::from_bytes([0; 48]),
                voting_key_hash: dashcore::PubkeyHash::all_zeros(),
                script_payout: dashcore::ScriptBuf::from_bytes(to.as_bytes().to_vec()),
                inputs_hash: dashcore::hash_types::InputsHash::all_zeros(),
                payload_sig: vec![],
                payouts: None,
            },
        )),
    }
}

fn coin(n: u8) -> OutPoint {
    OutPoint::new(dashcore::Txid::from_byte_array([n; 32]), 0)
}

fn in_block(height: u32) -> TransactionContext {
    TransactionContext::InBlock(key_wallet::transaction_checking::BlockInfo::new(
        height,
        dashcore::BlockHash::all_zeros(),
        0,
    ))
}

/// `pro_tx`'s ProUpRegTx at version 3, paying `to` in DIP-0026 shares.
fn payout_change_v3(pro_tx: &[u8; 32], to: &[&CoreScript], spends: OutPoint) -> Transaction {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::provider_registration::MasternodePayoutShare;
    let mut tx = payout_change(pro_tx, to[0], spends);
    let Some(TransactionPayload::ProviderUpdateRegistrarPayloadType(p)) =
        &mut tx.special_transaction_payload
    else {
        unreachable!()
    };
    p.version = 3;
    p.script_payout = dashcore::ScriptBuf::new();
    p.payouts = Some(
        (to.iter())
            .map(|s| MasternodePayoutShare {
                script_payout: dashcore::ScriptBuf::from_bytes(s.as_bytes().to_vec()),
                reward: (10_000 / to.len()) as u16,
            })
            .collect(),
    );
    tx
}

/// A ProUpRegTx of `pro_tx` whose payload this version does not decode
/// (a newer payload version): its version, then the ProTx hash.
fn undecoded_payout_change(pro_tx: &[u8; 32], spends: OutPoint) -> Transaction {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    let mut bytes = 9u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(pro_tx);
    bytes.extend_from_slice(&[0xee; 40]);
    let mut tx = payout_change(pro_tx, &payout_script(), spends);
    tx.special_transaction_payload = Some(TransactionPayload::RawPayloadType(3, bytes));
    tx
}

fn in_chain_locked_block(height: u32) -> TransactionContext {
    TransactionContext::InChainLockedBlock(key_wallet::transaction_checking::BlockInfo::new(
        height,
        dashcore::BlockHash::all_zeros(),
        0,
    ))
}

/// A transaction spending `tx`'s inputs.
fn rival_of(tx: &Transaction) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: tx.input.clone(),
        output: vec![],
        special_transaction_payload: None,
    }
}

/// Another wallet loaded beside the fixture's.
const OTHER_WALLET: crate::WalletId = crate::WalletId([0x50; 32]);

impl Fa {
    /// `tx` in the wallet's history at `context`, as SPV hands it over.
    fn seen(&self, tx: &Transaction, context: TransactionContext) {
        self.seen_in(self.f.wallet, tx, context);
    }

    /// `tx` in `wallet`'s history at `context`.
    fn seen_in(&self, wallet: crate::WalletId, tx: &Transaction, context: TransactionContext) {
        let entry = crate::history::TxEntry {
            tx: tx.clone(),
            context,
            instant_locked: false,
            first_seen: None,
            own_inputs: Default::default(),
            abandoned: false,
        };
        (self.f.session.hub.history).with_wallet(wallet, |h| {
            h.txs.insert(tx.txid(), entry);
        });
    }

    /// A record of the SPV header chain's block at `height`.
    fn block(&self, height: u32) -> TransactionContext {
        TransactionContext::InBlock(key_wallet::transaction_checking::BlockInfo::new(
            height,
            self.f.chain.hash(height),
            0,
        ))
    }

    /// SPV's ChainLock of the header chain's block at `height`.
    fn chainlock(&self, height: u32) {
        (self.f.session.hub).note_chainlock(height, self.f.chain.hash(height));
    }

    /// What `abandon_transaction` leaves in the history for `tx`.
    fn abandoned(&self, tx: &Transaction) {
        (self.f.session.hub.history).with_wallet(self.f.wallet, |h| {
            h.txs.get_mut(&tx.txid()).unwrap().abandoned = true;
        });
    }

    /// Both keys' destinations read `checking{reason}`, and a withdrawal by
    /// `key` is refused with it, nothing signed or sent.
    fn held_by(&self, key: Key, reason: &str) {
        let q = self.quote().unwrap();
        for d in [&q.owner_destination, &q.payout_destination] {
            match d {
                Some(WithdrawalDestinationCheck::Checking { reason: r }) => {
                    assert_eq!(r.as_str(), reason, "{key:?}");
                }
                d => panic!("{key:?}: {d:?}"),
            }
        }
        match self.withdraw(key, AMOUNT, None).unwrap_err() {
            MasternodesError::WithdrawalDestinationChecking { reason: r } => {
                assert_eq!(r.as_str(), reason, "{key:?}");
            }
            e => panic!("{key:?}: {e:?}"),
        }
        assert!(self.plat.sent().is_empty(), "{key:?}");
        assert!(self.records().is_empty(), "{key:?}");
    }

    /// A withdrawal by `key` is signed and sent.
    fn released(&self, key: Key) {
        let q = self.quote().unwrap();
        let Some(WithdrawalDestinationCheck::Fixed { address, .. }) = q.owner_destination else {
            panic!("{key:?}: {q:?}");
        };
        let r = match key {
            Key::Owner => self
                .on(self.mn.withdraw_credits(
                    self.f.wallet,
                    display_hex(&PRO_TX),
                    WithdrawalReview::Owner { address },
                    WithdrawAmount::Credits { credits: AMOUNT },
                    None,
                    self.grant(AMOUNT + fee(), None),
                ))
                .unwrap(),
            Key::Payout => self.withdraw(key, AMOUNT, None).unwrap(),
        };
        assert_eq!(r.state, State::Sent, "{key:?}");
    }
}

const UNCONFIRMED: &str = "payout_change_unconfirmed";

#[test]
fn another_installations_unconfirmed_payout_change_holds_both_keys() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        fa.seen(
            &payout_change(&PRO_TX, &moved, coin(1)),
            TransactionContext::Mempool,
        );
        fa.held_by(key, UNCONFIRMED);
    }
    // InstantSend-locked, still out of a block.
    let fa = Fa::new(true);
    fa.seen(
        &payout_change(&PRO_TX, &moved, coin(1)),
        TransactionContext::InstantSend(Default::default()),
    );
    fa.held_by(Key::Owner, UNCONFIRMED);
}

#[test]
fn a_payout_change_to_the_paid_script_or_of_another_masternode_holds_nothing() {
    let fa = Fa::new(true);
    fa.seen(
        &payout_change(&PRO_TX, &payout_script(), coin(1)),
        TransactionContext::Mempool,
    );
    fa.seen(
        &payout_change(&pro_tx(0x70), &CoreScript::new_p2pkh([0x22; 20]), coin(2)),
        TransactionContext::Mempool,
    );
    fa.released(Key::Owner);
}

#[test]
fn a_payout_change_holds_until_platforms_core_height_covers_its_block() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        let change = payout_change(&PRO_TX, &moved, coin(1));
        fa.seen(&change, TransactionContext::Mempool);
        fa.held_by(key, UNCONFIRMED);
        // Mined above the proved core height: Platform hasn't applied it.
        fa.seen(&change, in_block(TIP + 1));
        fa.held_by(key, "platform_behind");
        // At it: Drive has applied it.
        fa.seen(&change, in_block(TIP));
        fa.released(key);
    }
}

/// The way out of a change that never mines: abandoning it in History.
#[test]
fn an_abandoned_payout_change_holds_nothing() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        let change = payout_change(&PRO_TX, &moved, coin(1));
        fa.seen(&change, TransactionContext::Mempool);
        fa.held_by(key, UNCONFIRMED);
        fa.abandoned(&change);
        fa.released(key);
    }
}

#[test]
fn a_conflicted_payout_change_holds_nothing() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        let change = payout_change(&PRO_TX, &moved, coin(1));
        fa.seen(&change, TransactionContext::Mempool);
        // A rival of its input seen unconfirmed conflicts with nothing yet.
        let rival = rival_of(&change);
        fa.seen(&rival, TransactionContext::Mempool);
        fa.held_by(key, UNCONFIRMED);
        // A block a reorg can undo releases nothing until a ChainLock
        // covers it.
        fa.seen(&rival, fa.block(TIP - 3));
        fa.held_by(key, UNCONFIRMED);
        fa.chainlock(TIP - 3);
        fa.released(key);
    }
}

/// #740: a change paid from an unconfirmed payment P's output can never
/// mine once a block holds a rival of P's input, so it holds nothing then;
/// with the rival only unconfirmed, it holds.
#[test]
fn mg740_a_payout_change_paid_from_a_beaten_payment_holds_nothing() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        let payment = rival_of(&payout_change(&PRO_TX, &moved, coin(2)));
        let change = payout_change(&PRO_TX, &moved, OutPoint::new(payment.txid(), 0));
        fa.seen_in(OTHER_WALLET, &payment, TransactionContext::Mempool);
        fa.seen(&change, TransactionContext::Mempool);
        let mut rival = rival_of(&payment);
        rival.lock_time = 1;
        fa.seen(&rival, TransactionContext::Mempool);
        fa.held_by(key, UNCONFIRMED);
        fa.seen(&rival, fa.block(TIP - 3));
        fa.held_by(key, UNCONFIRMED);
        fa.chainlock(TIP);
        fa.released(key);
    }
}

/// #740 across wallets that hold different mined copies of the rival: one
/// in a block a reorg replaced, one in the final block. The proven copy is
/// the one the descendant rule reads, in either wallet order; with only the
/// replaced copy, the change holds.
#[test]
fn mg740_a_payout_change_reads_the_rivals_final_copy_over_a_replaced_one() {
    use super::super::session::payout_changes_in;
    use crate::history::{Finality, TxEntry};
    use std::collections::HashMap;
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let payment = rival_of(&payout_change(&PRO_TX, &moved, coin(2)));
    let change = payout_change(&PRO_TX, &moved, OutPoint::new(payment.txid(), 0));
    let mut rival = rival_of(&payment);
    rival.lock_time = 1;
    let entry = |tx: &Transaction, context: TransactionContext| TxEntry {
        tx: tx.clone(),
        context,
        instant_locked: false,
        first_seen: None,
        own_inputs: Default::default(),
        abandoned: false,
    };
    let at = |hash: [u8; 32]| {
        TransactionContext::InBlock(key_wallet::transaction_checking::BlockInfo::new(
            TIP - 3,
            dashcore::BlockHash::from_byte_array(hash),
            0,
        ))
    };
    let one = |tx: &Transaction, context| HashMap::from([(tx.txid(), entry(tx, context))]);
    let mut paying = one(&payment, TransactionContext::Mempool);
    paying.insert(change.txid(), entry(&change, TransactionContext::Mempool));
    let replaced = one(&rival, at([0x60; 32]));
    let proven = one(&rival, at([0x61; 32]));
    let tip = dashcore::BlockHash::from_byte_array([0x64; 32]);
    let finality = Finality {
        chainlock: Some((TIP, tip)),
        active: HashMap::from([
            (TIP - 3, dashcore::BlockHash::from_byte_array([0x61; 32])),
            (TIP, tip),
        ]),
    };
    let changes = |rivals: [&HashMap<_, _>; 2]| {
        payout_changes_in(
            &[&paying, rivals[0], rivals[1]],
            &PRO_TX,
            Some(TIP),
            &finality,
        )
        .len()
    };
    assert_eq!(changes([&replaced, &replaced]), 1, "only the replaced copy");
    assert_eq!(changes([&replaced, &proven]), 0, "replaced first");
    assert_eq!(changes([&proven, &replaced]), 0, "proven first");
}

/// #953: an unconfirmed payout change whose fee-parent payment was swept out
/// of history clears once the persisted `SweptBy` note names a final winning
/// block, while a claim-only note or an unproven block keeps the hold.
#[test]
fn mg953_payout_change_paid_from_swept_payment_clears_when_rival_final() {
    use super::super::session::{payout_change_rival_heights, payout_changes_in_with_swept};
    use crate::history::{Finality, SweptBy, TxEntry};
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let payment = rival_of(&payout_change(&PRO_TX, &moved, coin(2)));
    let change = payout_change(&PRO_TX, &moved, OutPoint::new(payment.txid(), 0));
    let mut rival = rival_of(&payment);
    rival.lock_time = 1;

    let change_only = HashMap::from([(
        change.txid(),
        TxEntry {
            tx: change.clone(),
            context: TransactionContext::Mempool,
            instant_locked: false,
            first_seen: None,
            own_inputs: Default::default(),
            abandoned: false,
        },
    )]);
    let proven_block = (TIP - 3, dashcore::BlockHash::from_byte_array([0x61; 32]));
    let unproven_block = (TIP - 3, dashcore::BlockHash::from_byte_array([0x60; 32]));
    let tip = dashcore::BlockHash::from_byte_array([0x64; 32]);
    let finality = Finality {
        chainlock: Some((TIP, tip)),
        active: HashMap::from([
            (TIP - 3, dashcore::BlockHash::from_byte_array([0x61; 32])),
            (TIP, tip),
        ]),
    };

    let note = |claim, block| {
        BTreeMap::from([(
            payment.txid(),
            SweptBy {
                claim,
                winner: rival.txid(),
                block: Some(block),
                tx: payment.clone(),
            },
        )])
    };

    let claim_note = note(true, proven_block);
    assert_eq!(
        payout_changes_in_with_swept(
            &[&change_only],
            &[&claim_note],
            &PRO_TX,
            Some(TIP),
            &finality
        )
        .len(),
        1,
        "a claim-only sweep note never releases the payout hold"
    );

    let unproven_note = note(false, unproven_block);
    assert_eq!(
        payout_changes_in_with_swept(
            &[&change_only],
            &[&unproven_note],
            &PRO_TX,
            Some(TIP),
            &finality
        )
        .len(),
        1,
        "an unproven block on a sweep note keeps the hold"
    );

    let proven_note = note(false, proven_block);
    assert_eq!(
        payout_change_rival_heights(&[&change_only], &[&proven_note], &PRO_TX, TIP),
        BTreeSet::from([TIP - 3])
    );
    assert_eq!(
        payout_changes_in_with_swept(
            &[&change_only],
            &[&proven_note],
            &PRO_TX,
            Some(TIP),
            &finality
        )
        .len(),
        0,
        "a final winning block on the swept parent clears the payout hold"
    );
}

/// #982: `payout_change_rival_heights` skips unrelated confirmed spends in
/// wallet history and returns only candidate rival heights for unconfirmed
/// payout changes of `pro_tx_hash`.
#[test]
fn mg982_payout_change_rival_heights_skips_unrelated_confirmed_spends() {
    use super::super::session::payout_change_rival_heights;
    use crate::history::TxEntry;
    use std::collections::{BTreeSet, HashMap};

    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let entry = |tx: &Transaction, context: TransactionContext| TxEntry {
        tx: tx.clone(),
        context,
        instant_locked: false,
        first_seen: None,
        own_inputs: Default::default(),
        abandoned: false,
    };
    let parent = rival_of(&payout_change(&PRO_TX, &moved, coin(10)));
    let child = rival_of(&payout_change(
        &PRO_TX,
        &moved,
        OutPoint::new(parent.txid(), 0),
    ));
    let change = payout_change(&PRO_TX, &moved, coin(20));
    let mut rival = rival_of(&change);
    rival.lock_time = 2;

    let mut history = HashMap::from([
        (parent.txid(), entry(&parent, in_block(11))),
        (child.txid(), entry(&child, in_block(12))),
        (change.txid(), entry(&change, TransactionContext::Mempool)),
        (rival.txid(), entry(&rival, in_block(20))),
    ]);
    assert_eq!(
        payout_change_rival_heights(&[&history], &[], &PRO_TX, TIP),
        BTreeSet::from([20]),
        "only the rival height of the unconfirmed payout change is requested"
    );
    history.insert(change.txid(), entry(&change, in_block(19)));
    assert_eq!(
        payout_change_rival_heights(&[&history], &[], &PRO_TX, TIP),
        BTreeSet::new(),
        "no heights are requested once every payout change is confirmed"
    );
}

/// #740's rule reads every wallet: a change InstantSend-locked, or paid
/// from a payment another wallet reads mined, still holds when a final
/// block holds a rival of the payment's input. One paid from a payment
/// another wallet reads InstantSend-locked holds until a ChainLock covers
/// that block (DIP-10).
#[test]
fn mg740_a_payout_change_holds_while_any_wallet_reads_it_or_its_payment_settled() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let payment = rival_of(&payout_change(&PRO_TX, &moved, coin(2)));
    let change = payout_change(&PRO_TX, &moved, OutPoint::new(payment.txid(), 0));
    let mut rival = rival_of(&payment);
    rival.lock_time = 1;
    let locked = || TransactionContext::InstantSend(Default::default());
    let cases: [(&str, TransactionContext, Option<TransactionContext>); 3] = [
        ("the change locked", locked(), None),
        (
            "the payment locked elsewhere",
            TransactionContext::Mempool,
            Some(locked()),
        ),
        (
            "the payment mined elsewhere",
            TransactionContext::Mempool,
            Some(in_block(TIP - 5)),
        ),
    ];
    for (case, change_context, elsewhere) in cases {
        let fa = Fa::new(true);
        fa.seen(&payment, TransactionContext::Mempool);
        if let Some(context) = elsewhere {
            fa.seen_in(OTHER_WALLET, &payment, context);
        }
        fa.seen(&change, change_context);
        fa.seen(&rival, fa.block(TIP - 3));
        fa.chainlock(TIP - 4);
        eprintln!("{case}");
        fa.held_by(Key::Owner, UNCONFIRMED);
        fa.chainlock(TIP);
        match case {
            "the payment locked elsewhere" => fa.released(Key::Owner),
            _ => fa.held_by(Key::Owner, UNCONFIRMED),
        }
    }
}

/// A wallet the change only pays (or names a key of) records it with
/// nothing of its own to abandon: the paying wallet's abandon, or a block
/// in the paying wallet's history spending its input, releases it.
#[test]
fn a_payout_change_in_several_wallets_is_released_by_any_wallets_abandon_or_conflict() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        let change = payout_change(&PRO_TX, &moved, coin(1));
        fa.seen_in(OTHER_WALLET, &change, TransactionContext::Mempool);
        fa.held_by(key, UNCONFIRMED);
        fa.seen(&change, TransactionContext::Mempool);
        fa.held_by(key, UNCONFIRMED);
        fa.abandoned(&change);
        fa.released(key);

        let fa = Fa::new(true);
        let change = payout_change(&PRO_TX, &moved, coin(1));
        fa.seen_in(OTHER_WALLET, &change, TransactionContext::Mempool);
        fa.seen(&rival_of(&change), fa.block(TIP - 3));
        fa.chainlock(TIP);
        fa.released(key);
    }
    // Mined as one wallet sees it, out of a block as the other still does.
    let fa = Fa::new(true);
    let change = payout_change(&PRO_TX, &moved, coin(1));
    fa.seen_in(OTHER_WALLET, &change, TransactionContext::Mempool);
    fa.seen(&change, in_block(TIP));
    fa.released(Key::Owner);
}

#[test]
fn an_undecoded_payout_change_of_the_masternode_holds() {
    for key in [Key::Owner, Key::Payout] {
        let fa = Fa::new(true);
        fa.seen(
            &undecoded_payout_change(&PRO_TX, coin(1)),
            TransactionContext::Mempool,
        );
        fa.held_by(key, UNCONFIRMED);
    }
    let fa = Fa::new(true);
    fa.seen(
        &undecoded_payout_change(&pro_tx(0x70), coin(1)),
        TransactionContext::Mempool,
    );
    fa.released(Key::Owner);
}

/// key-wallet's finality order: only a ChainLocked block beats an
/// InstantSend lock, and a record's ChainLocked context alone, naming a
/// block the header chain doesn't hold, proves nothing.
#[test]
fn an_instant_send_locked_payout_change_is_conflicted_only_by_a_chain_locked_block() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let fa = Fa::new(true);
    let change = payout_change(&PRO_TX, &moved, coin(1));
    fa.seen(&change, TransactionContext::InstantSend(Default::default()));
    let rival = rival_of(&change);
    fa.seen(&rival, fa.block(TIP - 3));
    fa.held_by(Key::Owner, UNCONFIRMED);
    fa.seen(&rival, in_chain_locked_block(TIP - 3));
    fa.chainlock(TIP);
    fa.held_by(Key::Owner, UNCONFIRMED);
    fa.seen(&rival, fa.block(TIP - 3));
    fa.released(Key::Owner);
    // Locked as another wallet saw it: still locked.
    let fa = Fa::new(true);
    fa.seen_in(
        OTHER_WALLET,
        &change,
        TransactionContext::InstantSend(Default::default()),
    );
    fa.seen(&change, TransactionContext::Mempool);
    fa.abandoned(&change);
    fa.seen(&rival, in_block(TIP - 3));
    fa.held_by(Key::Owner, UNCONFIRMED);
}

/// A plain block at or below the best ChainLock is ChainLocked: it beats
/// an InstantSend-locked change.
#[test]
fn a_block_at_or_below_the_best_chain_lock_conflicts_an_instant_send_locked_change() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    for (chainlock, holds) in [(TIP - 4, true), (TIP - 3, false), (TIP, false)] {
        let fa = Fa::new(true);
        let change = payout_change(&PRO_TX, &moved, coin(1));
        fa.seen(&change, TransactionContext::InstantSend(Default::default()));
        fa.seen(&rival_of(&change), fa.block(TIP - 3));
        fa.chainlock(chainlock);
        match holds {
            true => fa.held_by(Key::Owner, UNCONFIRMED),
            false => fa.released(Key::Owner),
        }
    }
}

/// During a reorg one wallet may still read the change in an older, lower
/// block: the highest block read decides, which holds longer.
#[test]
fn the_highest_block_any_wallet_reads_a_change_in_decides() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let fa = Fa::new(true);
    let change = payout_change(&PRO_TX, &moved, coin(1));
    fa.seen_in(OTHER_WALLET, &change, in_block(TIP - 3));
    fa.seen(&change, in_block(TIP + 1));
    fa.held_by(Key::Owner, "platform_behind");
}

/// In the wallet's own history a version-3 change makes the masternode
/// shared (D25), refused before any hold; another loaded wallet's holds
/// unless its one payee is the paid script.
#[test]
fn a_v3_payout_change_holds_unless_its_one_payee_is_the_paid_script() {
    let moved = CoreScript::new_p2pkh([0x22; 20]);
    let paid = payout_script();
    let fa = Fa::new(true);
    fa.seen(
        &payout_change_v3(&PRO_TX, &[&paid], coin(1)),
        TransactionContext::Mempool,
    );
    assert_eq!(
        code(fa.withdraw(Key::Owner, AMOUNT, None)),
        "masternodes.withdrawal_shared"
    );
    for (to, holds) in [
        (vec![&moved], true),
        (vec![&paid], false),
        (vec![&paid, &moved], true),
    ] {
        let fa = Fa::new(true);
        fa.seen_in(
            OTHER_WALLET,
            &payout_change_v3(&PRO_TX, &to, coin(1)),
            TransactionContext::Mempool,
        );
        match holds {
            true => fa.held_by(Key::Owner, UNCONFIRMED),
            false => fa.released(Key::Owner),
        }
    }
}

// ---------------------------------------------------------------------------
// A P2SH payout: Drive builds the owner identity's TRANSFER key from the
// payout's 20 bytes as P2PKH, so an owner-key withdrawal would pay a script
// nobody can spend (dashpay/platform#5840).

/// `PRO_TX`'s ProRegTx, paying `to`.
fn registration(to: &CoreScript) -> Transaction {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::provider_registration::{
        ProviderMasternodeType, ProviderRegistrationPayload,
    };
    use dashcore::sml::masternode_list_entry::MasternodeNetInfo;
    let payload = ProviderRegistrationPayload {
        version: 2,
        masternode_type: ProviderMasternodeType::HighPerformance,
        masternode_mode: 0,
        collateral_outpoint: coin(0x60),
        service_address: MasternodeNetInfo::Legacy("127.0.0.1:19899".parse().unwrap()),
        owner_key_hash: dashcore::PubkeyHash::from_byte_array(hash_of(&OWNER_SECRET)),
        operator_public_key: dashcore::bls_sig_utils::BLSPublicKey::from_bytes([2; 48]),
        voting_key_hash: dashcore::PubkeyHash::all_zeros(),
        operator_reward: 0,
        script_payout: dashcore::ScriptBuf::from_bytes(to.as_bytes().to_vec()),
        inputs_hash: dashcore::hash_types::InputsHash::all_zeros(),
        signature: Vec::new(),
        platform_node_id: Some([5; 20].into()),
        platform_p2p_port: Some(26656),
        platform_http_port: Some(443),
        payouts: None,
        shared_collateral: None,
    };
    Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn::default()],
        output: vec![],
        special_transaction_payload: Some(TransactionPayload::ProviderRegistrationPayloadType(
            payload,
        )),
    }
}

/// `PRO_TX`'s ProRegTx at version 3, paying `to` in DIP-0026 shares.
fn registration_v3(to: &[&CoreScript]) -> Transaction {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::provider_registration::MasternodePayoutShare;
    let mut tx = registration(to[0]);
    let Some(TransactionPayload::ProviderRegistrationPayloadType(p)) =
        &mut tx.special_transaction_payload
    else {
        unreachable!()
    };
    p.version = 3;
    p.script_payout = dashcore::ScriptBuf::new();
    p.payouts = Some(
        (to.iter())
            .map(|s| MasternodePayoutShare {
                script_payout: dashcore::ScriptBuf::from_bytes(s.as_bytes().to_vec()),
                reward: (10_000 / to.len()) as u16,
            })
            .collect(),
    );
    tx
}

impl Fa {
    /// `PRO_TX`'s ProRegTx paying `to`, mined long ago: the history keeps it
    /// under its txid, the ProTx hash.
    fn registered(&self, to: &CoreScript) {
        self.registered_in(self.f.wallet, registration(to));
    }

    /// `PRO_TX`'s ProRegTx `tx` in `wallet`'s history, mined long ago.
    fn registered_in(&self, wallet: crate::WalletId, tx: Transaction) {
        let entry = crate::history::TxEntry {
            tx,
            context: in_block(TIP - 50),
            instant_locked: false,
            first_seen: None,
            own_inputs: Default::default(),
            abandoned: false,
        };
        (self.f.session.hub.history).with_wallet(wallet, |h| {
            h.txs.insert(dashcore::Txid::from_byte_array(PRO_TX), entry);
        });
    }

    /// The owner key's destination reads `checking{owner_payout_p2sh}` and
    /// an owner-key withdrawal is refused with it; the payout key's is
    /// fixed and withdraws.
    fn owner_held_by_p2sh(&self) {
        let q = self.quote().unwrap();
        match &q.owner_destination {
            Some(WithdrawalDestinationCheck::Checking { reason }) => {
                assert_eq!(reason.as_str(), "owner_payout_p2sh");
            }
            d => panic!("{d:?}"),
        }
        assert!(
            matches!(
                q.payout_destination,
                Some(WithdrawalDestinationCheck::Fixed { .. })
            ),
            "{q:?}"
        );
        match self.withdraw(Key::Owner, AMOUNT, None).unwrap_err() {
            MasternodesError::WithdrawalDestinationChecking { reason } => {
                assert_eq!(reason.as_str(), "owner_payout_p2sh");
            }
            e => panic!("{e:?}"),
        }
        assert!(self.plat.sent().is_empty());
        assert!(self.records().is_empty());
        let r = self.withdraw(Key::Payout, AMOUNT, None).unwrap();
        assert_eq!(r.state, State::Sent);
    }
}

#[test]
fn a_p2sh_payout_registered_refuses_the_owner_key_only() {
    let fa = Fa::new(true);
    fa.registered(&p2sh_payout());
    fa.owner_held_by_p2sh();
}

#[test]
fn the_latest_payout_change_decides_whether_the_payout_is_p2sh() {
    // Registered P2PKH, changed to P2SH.
    let fa = Fa::new(true);
    fa.registered(&payout_script());
    fa.seen(
        &payout_change(&PRO_TX, &p2sh_payout(), coin(1)),
        in_block(TIP - 10),
    );
    fa.owner_held_by_p2sh();

    // Registered P2SH, changed back to P2PKH.
    let fa = Fa::new(true);
    fa.registered(&p2sh_payout());
    fa.seen(
        &payout_change(&PRO_TX, &p2sh_payout(), coin(1)),
        in_block(TIP - 10),
    );
    fa.seen(
        &payout_change(&PRO_TX, &payout_script(), coin(2)),
        in_block(TIP - 5),
    );
    fa.released(Key::Owner);
}

#[test]
fn an_abandoned_or_conflicted_p2sh_change_does_not_make_the_payout_p2sh() {
    for conflicted in [false, true] {
        let fa = Fa::new(true);
        fa.registered(&payout_script());
        let change = payout_change(&PRO_TX, &p2sh_payout(), coin(1));
        fa.seen(&change, TransactionContext::Mempool);
        if conflicted {
            fa.seen(&rival_of(&change), fa.block(TIP - 3));
            fa.chainlock(TIP);
        } else {
            fa.abandoned(&change);
        }
        fa.released(Key::Owner);
    }
}

#[test]
fn a_masternode_with_no_payout_in_the_history_withdraws_by_owner_key() {
    let fa = Fa::new(true);
    fa.seen(
        &payout_change(&pro_tx(0x70), &p2sh_payout(), coin(1)),
        in_block(TIP - 10),
    );
    let q = fa.quote().unwrap();
    assert!(
        matches!(
            q.owner_destination,
            Some(WithdrawalDestinationCheck::Fixed { .. })
        ),
        "{q:?}"
    );
    fa.released(Key::Owner);
}

#[test]
fn an_undecoded_or_other_history_payout_still_withdraws_when_not_known_p2sh() {
    let fa = Fa::new(true);
    fa.registered(&payout_script());
    fa.seen(
        &undecoded_payout_change(&PRO_TX, coin(1)),
        in_block(TIP - 10),
    );
    fa.released(Key::Owner);
}

/// Once Drive's window pays a P2SH TRANSFER key itself (dashpay/platform#5840
/// fixed), a P2SH payout refuses nothing.
#[test]
fn a_p2sh_payout_refuses_the_owner_key_only_while_drives_window_pays_p2pkh() {
    let fa = Fa::new(true);
    fa.registered(&p2sh_payout());
    fa.owner_held_by_p2sh();

    let fa = Fa::new(true);
    fa.registered(&p2sh_payout());
    let sh = key(
        0,
        Purpose::TRANSFER,
        KeyType::BIP13_SCRIPT_HASH,
        &p2sh_hash(),
    );
    fa.plat
        .with(|w| w.identity = Some(masternode_identity(&PRO_TX, vec![sh, owner_key()])));
    fa.released(Key::Owner);
}

/// Several DIP-0026 shares of which one is P2SH, in another loaded
/// wallet's history: the owner key is refused, and the payout key
/// withdraws. In this wallet's own history, version 3 is
/// `withdrawal_shared` first.
#[test]
fn a_v3_payout_with_a_p2sh_share_refuses_the_owner_key() {
    let other = CoreScript::new_p2pkh([0x22; 20]);
    let fa = Fa::new(true);
    fa.registered_in(OTHER_WALLET, registration_v3(&[&other, &p2sh_payout()]));
    fa.owner_held_by_p2sh();

    let fa = Fa::new(true);
    fa.registered(&payout_script());
    fa.seen_in(
        OTHER_WALLET,
        &payout_change_v3(&PRO_TX, &[&other, &p2sh_payout()], coin(1)),
        in_block(TIP - 10),
    );
    fa.owner_held_by_p2sh();
}

/// A version-3 payload with one P2SH payee, in another loaded wallet's
/// history (in this wallet's own, version 3 is `withdrawal_shared` first).
#[test]
fn a_v3_single_p2sh_payee_refuses_the_owner_key() {
    let fa = Fa::new(true);
    fa.registered_in(OTHER_WALLET, registration_v3(&[&p2sh_payout()]));
    fa.owner_held_by_p2sh();

    let fa = Fa::new(true);
    fa.registered(&payout_script());
    fa.seen_in(
        OTHER_WALLET,
        &payout_change_v3(&PRO_TX, &[&p2sh_payout()], coin(1)),
        in_block(TIP - 10),
    );
    fa.owner_held_by_p2sh();
}

/// The other holds keep their order: an unconfirmed change shows first.
#[test]
fn another_reason_shows_before_owner_payout_p2sh() {
    let fa = Fa::new(true);
    fa.registered(&p2sh_payout());
    fa.seen(
        &payout_change(&PRO_TX, &p2sh_payout(), coin(1)),
        TransactionContext::Mempool,
    );
    fa.held_by(Key::Owner, UNCONFIRMED);
}

/// The way out the copy offers: change the payout to a regular address.
#[test]
fn a_p2sh_registration_and_one_mined_p2pkh_change_release_the_owner_key() {
    let fa = Fa::new(true);
    fa.registered(&p2sh_payout());
    fa.seen(
        &payout_change(&PRO_TX, &payout_script(), coin(1)),
        in_block(TIP - 5),
    );
    fa.released(Key::Owner);
}
