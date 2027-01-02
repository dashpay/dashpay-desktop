//! Tests of credit_transfer.rs (C-routes D-C6, slice C6a-1): the rules at
//! every protocol version with address funds, the quote, and the write on
//! withdrawal_tests.rs's scripted Platform: the transition, the nonce it
//! shares with withdrawals, the decision by the proved nonce, and the
//! refusals that keep the grant.

use dpp::platform_value::string_encoding::Encoding;
use dpp::serialization::PlatformSerializable;
use dpp::state_transition::identity_credit_transfer_to_addresses_transition::accessors::IdentityCreditTransferToAddressesTransitionAccessorsV0;
use dpp::state_transition::identity_credit_withdrawal_transition::accessors::IdentityCreditWithdrawalTransitionAccessorsV0;
use dpp::state_transition::{
    StateTransitionHasUserFeeIncrease, StateTransitionIdentityEstimatedFeeValidation,
    StateTransitionStructureValidation,
};
use dpp::version::feature_initial_protocol_versions::ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION;

use super::super::flows::FlowKind;
use super::super::journal_tests::id;
use super::super::platform_moves::tests::{no_p2pkh_receivers, running};
use super::super::withdrawal::document_id;
use super::super::withdrawal::tests::{Answer, DASH, FEE, ME, World, nonce_of, restart};
use super::*;

/// What a transfer Drive executes is charged on top of its amount here.
const TRANSFER_FEE: u64 = 10_000_000;

fn versions() -> impl Iterator<Item = &'static PlatformVersion> {
    (ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION..=PlatformVersion::latest().protocol_version)
        .map(|v| PlatformVersion::get(v).unwrap())
}

fn rules() -> TransferRules {
    TransferRules::at(running()).unwrap()
}

fn me() -> String {
    id(ME).to_string(Encoding::Base58)
}

impl World {
    fn transfer_quote(
        &self,
        amount: WithdrawAmount,
    ) -> Result<WithdrawToPlatformQuote, CreditsError> {
        let me = me();
        self.call(move |net, s, w| async move {
            quote(&*net, &s, &w, s.vault.network(), &me, amount).await
        })
    }

    fn transfer_to(
        &self,
        to: &str,
        amount: WithdrawAmount,
        grant: &str,
    ) -> Result<WithdrawToPlatformOutcome, CreditsError> {
        let (wallet, to, grant, me) = (self.f.wallet, to.to_owned(), grant.to_owned(), me());
        self.call(move |net, s, w| async move {
            transfer(&*net, &s, &w, (wallet, &me), (&to, amount), &grant).await
        })
    }

    /// One of the wallet's own Platform addresses: the quote's.
    fn own(&self) -> String {
        self.transfer_quote(WithdrawAmount::Credits { credits: DASH })
            .unwrap()
            .to
    }

    fn send(&self, credits: u64) -> Result<WithdrawToPlatformOutcome, CreditsError> {
        let to = self.own();
        self.transfer_to(
            &to,
            WithdrawAmount::Credits { credits },
            &self.f.grant(4 * DASH),
        )
    }

    fn executed(&self) -> usize {
        self.net.transfers.lock().unwrap().len()
    }
}

/// An address Platform credits at `version`.
fn credited(version: &PlatformVersion) -> PlatformAddress {
    match super::super::platform_moves::credits_own_addresses(version) {
        true => PlatformAddress::P2pkh([1; 20]),
        false => PlatformAddress::P2pqkh([1; 32]),
    }
}

/// Where Platform credits no P2PKH address, an identity's credits go to no own
/// one: refused at the quote and at the transfer, with nothing signed and the
/// grant kept.
#[test]
fn no_transfer_pays_an_address_platform_does_not_credit() {
    let ask = WithdrawAmount::Credits { credits: DASH };
    let w = World::new(10 * DASH);
    let to = w.own();
    w.net.runs(no_p2pkh_receivers());
    let quoted = w.transfer_quote(ask).unwrap_err();
    assert_eq!(quoted, CreditsError::PreflightRefused);
    let grant = w.f.grant(4 * DASH);
    let refused = w.transfer_to(&to, ask, &grant).unwrap_err();
    assert_eq!(refused, CreditsError::PreflightRefused);
    assert!(w.f.unused(&grant));
    assert!(w.net.sent().is_empty(), "nothing signed");
}

fn hash(t: &StateTransition) -> String {
    hex::encode(t.transaction_id().unwrap())
}

fn unknown(t: &StateTransition) -> CreditsError {
    CreditsError::Platform(PlatformError::BroadcastUnknown { artifact: hash(t) })
}

fn landed(artifact: String) -> CreditsError {
    CreditsError::WithdrawalLanded { artifact }
}

/// C6-5: at every version with address funds, Max passes dpp's estimated
/// fee check and the structure check; the reserve covers dpp's minimum and
/// a metered bound above Platform's own per-output price; below address
/// funds the transfer is off.
#[test]
fn max_leaves_the_reserve() {
    for v in versions() {
        let r = TransferRules::at(v).unwrap();
        let fees = &v.fee_version.state_transition_min_fees;
        let min_fee = fees.credit_transfer_to_addresses + fees.address_funds_transfer_output_cost;
        assert!(r.fee >= min_fee, "{}", v.protocol_version);
        assert!(
            r.fee >= fees.identity_update + 2 * fees.address_funds_transfer_output_cost,
            "{}",
            v.protocol_version
        );
        for balance in [r.fee + r.min, 3 * DASH + 7] {
            let max = r.credits(balance, WithdrawAmount::All).unwrap();
            assert_eq!(max, balance - r.fee);
            let t = IdentityCreditTransferToAddressesTransitionV0 {
                recipient_addresses: BTreeMap::from([(credited(v), max)]),
                ..Default::default()
            };
            assert!(t.validate_structure(v).is_valid());
            let t = IdentityCreditTransferToAddressesTransition::V0(t);
            assert!(t.validate_estimated_fee(balance, v).unwrap().is_valid());
        }
    }
    let below = PlatformVersion::get(ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION - 1).unwrap();
    assert_eq!(
        TransferRules::at(below).unwrap_err().code(),
        "platform.feature_off"
    );
    let r = rules();
    let code = |b, a| r.credits(b, a).unwrap_err().code();
    assert_eq!(
        code(r.fee + r.min - 1, WithdrawAmount::All),
        "platform.insufficient_credits"
    );
    let ask = |credits| WithdrawAmount::Credits { credits };
    assert_eq!(
        r.credits(DASH, ask(r.min - 1)).unwrap_err(),
        CreditsError::WithdrawalOutOfRange {
            min: r.min,
            max: DASH - r.fee
        }
    );
    assert_eq!(
        code(DASH, ask(DASH - r.fee + 1)),
        "platform.insufficient_credits"
    );
    assert_eq!(r.credits(DASH, ask(DASH - r.fee)).unwrap(), DASH - r.fee);
}

/// The quote: the plan, the wallet's receive address and the grant of the
/// amount plus the reserve.
#[test]
fn the_quote_is_the_plan_its_address_and_grant() {
    let balance = 3 * DASH + 5;
    let w = World::new(balance);
    let q = w.transfer_quote(WithdrawAmount::All).unwrap();
    let r = rules();
    assert_eq!((q.credits, q.fee_credits), (balance - r.fee, r.fee));
    assert_eq!(
        q.grant,
        GrantRequest {
            max_duffs: 0,
            max_credits: balance
        }
    );
    let receive = w
        .call(|_, s, wallet| async move {
            Ok(next_receive_address(&s, &wallet, s.vault.network())
                .await?
                .address)
        })
        .unwrap();
    assert_eq!(q.to, receive);
    let refused = w
        .transfer_quote(WithdrawAmount::Credits { credits: 1 })
        .unwrap_err();
    assert_eq!(refused.code(), "credits.withdrawal_out_of_range");
}

/// C6-2: dpp's own construction, one recipient, no fee increase, signed
/// with the CRITICAL TRANSFER key at the engine's nonce; executed, the
/// outcome names Platform's hash of it.
#[test]
fn the_transfer_is_dpps_own_construction() {
    let balance = 2 * DASH;
    let w = World::new(balance);
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let to = w.own();
    let out = w
        .transfer_to(
            &to,
            WithdrawAmount::Credits { credits: DASH },
            &w.f.grant(2 * DASH),
        )
        .unwrap();
    let sent = w.net.sent();
    let [signed] = sent.as_slice() else {
        panic!("one broadcast: {sent:?}");
    };
    let StateTransition::IdentityCreditTransferToAddresses(t) = signed else {
        panic!("a transfer to addresses");
    };
    let address = parse(&to).unwrap();
    assert_eq!(t.recipient_addresses(), &BTreeMap::from([(address, DASH)]));
    assert_eq!(t.user_fee_increase(), 0);
    assert_eq!(
        signed.signature_public_key_id(),
        Some(3),
        "the TRANSFER key"
    );
    assert_eq!(t.nonce(), 5, "one past Platform's");

    let me = w.me();
    let lease_id = w.f.flow(FlowKind::Withdraw, vec![w.f.grant(1)]);
    let lease = w.f.s.lease_for(&w.f.wallet, &lease_id).unwrap().unwrap();
    let signer = lease.identity_signer(&[0]).unwrap();
    let platforms = w.f.engine.block_on(async move {
        IdentityCreditTransferToAddressesTransition::try_from_identity(
            &me,
            BTreeMap::from([(address, DASH)]),
            0,
            &signer,
            None,
            5,
            running(),
            None,
        )
        .await
        .unwrap()
    });
    lease.end();
    assert_eq!(
        signed.serialize_to_bytes().unwrap(),
        platforms.serialize_to_bytes().unwrap()
    );
    assert_eq!(
        out,
        WithdrawToPlatformOutcome {
            credits: DASH,
            to,
            remaining_credits: Some(balance - DASH - TRANSFER_FEE),
            transition: hash(signed),
        }
    );
    assert_eq!(w.executed(), 1);
}

/// C6-1: anything but the wallet's own Platform address is
/// `invalid_argument`, before the grant; so is the quote's refusal.
#[test]
fn transfer_to_a_foreign_address_is_refused() {
    let w = World::new(2 * DASH);
    let grant = w.f.grant(2 * DASH);
    let network = w.f.s.vault.network();
    let foreign = bech32m(&PlatformAddress::P2pkh([9; 20]), network);
    let core =
        w.f.engine
            .block_on(w.f.s.next_receive_address(w.f.wallet, None))
            .unwrap();
    let ask = WithdrawAmount::Credits { credits: DASH };
    for to in [foreign.as_str(), core.address.as_str(), "nonsense"] {
        assert_eq!(
            w.transfer_to(to, ask, &grant).unwrap_err().code(),
            "invalid_argument"
        );
    }
    let small = w.f.grant(DASH);
    assert_eq!(
        w.transfer_to(&w.own(), ask, &small).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    // One issued for a withdrawal to someone else moves nothing here.
    let named = w.f.grant(2 * DASH);
    let payment =
        crate::platform::PlatformPayment::withdrawal(&me(), core.address.as_str(), ask).unwrap();
    w.f.s.bind_platform_grant(w.f.wallet, &named, payment);
    assert_eq!(
        w.transfer_to(&w.own(), ask, &named).unwrap_err().code(),
        "platform.grant_invalid"
    );
    assert!(w.f.unused(&named));
    assert!(w.f.unused(&grant) && w.f.unused(&small));
    assert!(w.net.sent().is_empty());
}

/// Protocol version 16, whose fee is higher, becomes active after the review:
/// nothing is sent. It credits no address of the wallet's either, which the
/// refusal says.
#[test]
fn a_transfer_reviewed_before_version_16_is_not_sent() {
    let w = World::new(2 * DASH);
    let ask = WithdrawAmount::Credits { credits: DASH };
    let v = |n| PlatformVersion::get(n).unwrap();
    let fee = |n| TransferRules::at(v(n)).unwrap().fee;
    assert!(fee(16) > fee(15));
    let (own, grant) = (w.own(), w.f.grant(DASH + fee(15)));
    w.net.runs(v(16));
    let refused = w.transfer_to(&own, ask, &grant).unwrap_err();
    assert_eq!(refused.code(), "credits.preflight_refused");
    assert!(w.f.unused(&grant) && w.net.sent().is_empty());
}

/// C6-7: with only the transfer signed at N, a used N is the transfer
/// executed, whatever the answer; a nonce below N leaves it unresolved
/// (`platform.broadcast_unknown` naming the transition, never retried).
#[test]
fn only_the_transfer_at_a_used_nonce_executed() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::LandedUnanswered);
    let out = w.send(DASH).unwrap();
    assert_eq!((out.credits, out.remaining_credits), (DASH, None));
    assert_eq!(out.transition, hash(&w.net.sent()[0]));

    w.net.answer(Answer::Unknown);
    let refused = w.send(DASH).unwrap_err();
    assert_eq!(refused, unknown(&w.net.sent()[1]));
    assert_eq!(w.executed(), 1);
}

/// #994, a node behind: the transfer executes unanswered. Read back, its
/// nonce is used and its recipient holds its credits, but the identity's
/// balance first comes from a node a block behind, from before it
/// executed. That read decides nothing: the next, current one shows the
/// transfer done, so it is never reported unknown and never sent again.
#[test]
fn a_balance_read_from_before_the_transfer_never_reads_it_undone() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::LandedUnanswered);
    w.net.balance_lag_for(w.net.balance_snapshot(), 1);
    let out = w.send(DASH).unwrap();
    assert_eq!(out.transition, hash(&w.net.sent()[0]));
    assert_eq!(w.net.sent().len(), 1);
    assert_eq!(w.executed(), 1);
}

/// C6-8: while a transfer may still execute, a second transfer is
/// `credits.move_pending{id}` naming it, its grant kept and nothing sent;
/// a withdrawal still signs at its nonce, and once that executes the
/// transfer never can.
#[test]
fn no_second_transfer_while_one_is_unresolved() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    let first = w.send(DASH).unwrap_err();
    let t = w.net.sent()[0].clone();
    assert_eq!(first, unknown(&t));
    let grant = w.f.grant(4 * DASH);
    let refused = w
        .transfer_to(&w.own(), WithdrawAmount::Credits { credits: DASH }, &grant)
        .unwrap_err();
    assert_eq!(refused, CreditsError::MovePending { id: hash(&t) });
    assert!(w.f.unused(&grant));
    assert_eq!(w.net.sent().len(), 1);

    let withdrawal = w.withdraw(
        WithdrawAmount::Credits { credits: DASH },
        &w.f.grant(4 * DASH),
    );
    let sent = w.net.sent();
    assert_eq!(nonce_of(&sent[1]), nonce_of(&t), "the transfer's nonce");
    assert!(withdrawal.is_err());
    w.net.execute_pending();
    assert_eq!(
        (w.net.landed(), w.executed()),
        (0, 1),
        "the transfer, first in"
    );
}

/// C6-7 at a shared nonce: a withdrawal and a transfer both signed at N
/// and N used. The withdrawal's document there says it executed and the
/// transfer did not; none says the transfer did. Either way the next write
/// is refused once as `credits.withdrawal_landed` and the one after signs
/// past N.
#[test]
fn a_shared_nonce_is_decided_by_the_withdrawal_document() {
    let ask = WithdrawAmount::Credits { credits: DASH };
    for withdrawal_first in [true, false] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        if withdrawal_first {
            w.withdraw(ask, &w.f.grant(4 * DASH)).unwrap_err();
            w.send(DASH).unwrap_err();
        } else {
            w.send(DASH).unwrap_err();
            w.withdraw(ask, &w.f.grant(4 * DASH)).unwrap_err();
        }
        let sent = w.net.sent();
        let k = nonce_of(&sent[0]);
        assert_eq!(nonce_of(&sent[1]), k, "one nonce");
        w.net.execute_pending();
        let (withdrawal, transfer) = if withdrawal_first {
            (&sent[0], &sent[1])
        } else {
            (&sent[1], &sent[0])
        };
        let want = if withdrawal_first {
            assert_eq!((w.net.landed(), w.executed()), (1, 0));
            let StateTransition::IdentityCreditWithdrawal(wd) = withdrawal else {
                panic!("a withdrawal");
            };
            let script = wd.output_script().unwrap();
            landed(document_id(&id(ME), k, &script).to_string(Encoding::Base58))
        } else {
            assert_eq!((w.net.landed(), w.executed()), (0, 1));
            landed(hash(transfer))
        };
        w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
        let grant = w.f.grant(4 * DASH);
        let to = w.own();
        assert_eq!(w.transfer_to(&to, ask, &grant).unwrap_err(), want);
        assert!(w.f.unused(&grant));
        w.transfer_to(&to, ask, &grant).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[2]), k + 1);
    }
}

/// C6-8: a failed transfer holds the route. Drive's CheckTx refusal (here
/// a fee above the balance) reaches the engine as no answer, and a node's
/// refusal with the nonce still free is unproved: either way every later
/// transfer is `credits.move_pending` naming it, its grant kept. A
/// withdrawal that executes at that nonce unlocks it.
#[test]
fn a_failed_transfer_keeps_the_route_held() {
    for answer in [Answer::Applied { fee: 100 * DASH }, Answer::Refused] {
        let w = World::new(10 * DASH);
        let checktx = matches!(answer, Answer::Applied { .. });
        w.net.answer(answer);
        let failed = w.send(DASH).unwrap_err();
        let t = w.net.sent()[0].clone();
        if checktx {
            assert_eq!(failed, unknown(&t));
        } else {
            assert_eq!(failed.code(), "platform.insufficient_credits");
        }
        assert_eq!(w.executed(), 0);

        w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
        let grant = w.f.grant(4 * DASH);
        let held = w
            .transfer_to(&w.own(), WithdrawAmount::Credits { credits: DASH }, &grant)
            .unwrap_err();
        assert_eq!(held, CreditsError::MovePending { id: hash(&t) });
        assert!(w.f.unused(&grant));
        assert_eq!(w.net.sent().len(), 1);

        w.withdraw(
            WithdrawAmount::Credits { credits: DASH },
            &w.f.grant(4 * DASH),
        )
        .unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), nonce_of(&t));
        w.send(DASH).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[2]), nonce_of(&t) + 1);
        assert_eq!((w.net.landed(), w.executed()), (1, 1));
    }
}

/// C6-7: an `Ok` from the broadcast is not the transfer executed; with its
/// nonce still free it is `platform.broadcast_unknown`, and it still holds
/// the route.
#[test]
fn a_successful_answer_is_never_evidence() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::LyingSuccess);
    let t = w.send(DASH).unwrap_err();
    assert_eq!(t, unknown(&w.net.sent()[0]));
    assert_eq!(w.executed(), 0);
    assert_eq!(
        w.send(DASH).unwrap_err(),
        CreditsError::MovePending {
            id: hash(&w.net.sent()[0])
        }
    );
}

/// C6-7: a nonce read older than the one the transfer was signed after
/// decides nothing, not even a refusal; read again current, the transfer
/// that executed is `credits.withdrawal_landed` once.
#[test]
fn a_lagging_read_decides_nothing() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    w.send(DASH).unwrap();
    let net = Arc::downgrade(&w.net);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |_: &StateTransition| {
        net.upgrade().unwrap().lag(before);
    }));
    w.net.answer(Answer::LandedRefused);
    let refused = w.send(DASH).unwrap_err();
    assert_eq!(refused.code(), "platform.insufficient_credits");
    assert_eq!(w.executed(), 2);

    *w.net.before_send.lock().unwrap() = None;
    w.net.caught_up();
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let t = w.net.sent()[1].clone();
    assert_eq!(w.send(DASH).unwrap_err(), landed(hash(&t)));
    w.send(DASH).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[2]), nonce_of(&t) + 1);
}

/// C6-7: a read-back older than the pre-sign read is skipped, even one so
/// far behind that Drive could not take N from it; the next, current, read
/// decides the transfer executed.
#[test]
fn a_read_far_behind_is_skipped() {
    let w = World::new(10 * DASH);
    let (behind, _) = w.net.snapshot();
    for n in 5..=30 {
        w.net.other_write(n);
    }
    let net = Arc::downgrade(&w.net);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |_: &StateTransition| {
        net.upgrade().unwrap().lag_for((behind, 0), 1);
    }));
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let out = w.send(DASH);
    assert_eq!(nonce_of(&w.net.sent()[0]), 31, "more than 24 past the read");
    assert_eq!(w.executed(), 1);
    assert_eq!(out.unwrap().transition, hash(&w.net.sent()[0]));
}

/// R1 for the nonce record: the transfer is in the session's record at its
/// nonce before it leaves, so nothing it signed can execute unrecorded.
#[test]
fn the_transfer_is_recorded_before_it_is_sent() {
    let w = World::new(10 * DASH);
    let s = Arc::clone(&w.f.s);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |t: &StateTransition| {
        let (k, signed) = s.withdrawal_nonces.unconfirmed(id(ME)).expect("recorded");
        assert_eq!(k, nonce_of(t));
        let st_hash = t.transaction_id().unwrap();
        assert!(
            matches!(signed.as_slice(), [Signed::Transfer { st_hash: h, .. }] if *h == st_hash),
            "{signed:?}"
        );
    }));
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    w.send(DASH).unwrap();
    assert!(
        w.f.s.withdrawal_nonces.unconfirmed(id(ME)).is_none(),
        "executed"
    );
}

/// A restart forgets the session's record (BL-335), and the decision
/// Platform holds stands: a transfer seen executed is never signed again
/// at its nonce, and the next transfer after an unknown one signs at that
/// same nonce, so at most one of them executes.
#[test]
fn a_restart_keeps_the_decision() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.send(DASH).unwrap_err();
    let k = nonce_of(&w.net.sent()[0]);
    restart(&w);
    w.send(2 * DASH).unwrap_err();
    assert_eq!(nonce_of(&w.net.sent()[1]), k);
    w.net.execute_pending();
    assert_eq!(w.executed(), 1);
    assert_eq!(w.net.balance_now(), 10 * DASH - DASH - FEE, "the first one");

    restart(&w);
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    w.send(DASH).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[2]), k + 1);
    assert_eq!(w.executed(), 2);
}

/// #994, another device: a write of the same identity from another wallet
/// takes N just before this transfer reaches Drive, which refuses it. N
/// used is no evidence this transfer moved anything: it is never reported
/// as done, no credits moved, and the next transfer signs past N and
/// executes once.
#[test]
fn a_nonce_another_device_used_is_not_this_transfer() {
    let w = World::new(10 * DASH);
    let net = Arc::downgrade(&w.net);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |t: &StateTransition| {
        net.upgrade().unwrap().other_write(nonce_of(t));
    }));
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let to = w.own();
    let first = w.send(DASH).unwrap_err();
    let t = w.net.sent()[0].clone();
    assert_eq!(first, unknown(&t), "never done");
    assert_eq!(w.executed(), 0);
    assert_eq!(w.net.address_credits_now(parse(&to).unwrap()), 0);

    *w.net.before_send.lock().unwrap() = None;
    let out = w.send(DASH).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), nonce_of(&t) + 1);
    assert_eq!(out.transition, hash(&w.net.sent()[1]));
    assert_eq!(w.executed(), 1);
    assert_eq!(w.net.address_credits_now(parse(&to).unwrap()), DASH);
}

/// #994, a restart: the session's nonce record is gone, and the first
/// nonce read comes from a node behind the transfer that executed at N
/// before the restart. The next transfer signs at N, which Drive refuses;
/// read back current, N is used, by the earlier transfer. That is not
/// this one executing: it is never reported as done, and only the first
/// transfer's credits moved.
#[test]
fn a_restart_and_a_lagging_read_never_report_a_refused_transfer_done() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let to = parse(&w.own()).unwrap();
    w.send(DASH).unwrap();
    let k = nonce_of(&w.net.sent()[0]);
    restart(&w);
    w.net.lag_for(before, 1);
    let second = w.send(2 * DASH).unwrap_err();
    let t = w.net.sent()[1].clone();
    assert_eq!(nonce_of(&t), k, "signed at the used nonce");
    assert_eq!(second, unknown(&t), "never done");
    assert_eq!(w.executed(), 1);
    assert_eq!(w.net.address_credits_now(to), DASH);

    w.send(2 * DASH).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[2]), k + 1);
    assert_eq!(w.net.address_credits_now(to), 3 * DASH);
}

/// #994: a used nonce and an unrelated deposit to the recipient are not
/// the transfer either, while the identity's credits show nothing of it.
#[test]
fn a_deposit_beside_another_write_is_not_this_transfer() {
    let w = World::new(10 * DASH);
    let to = parse(&w.own()).unwrap();
    let net = Arc::downgrade(&w.net);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |t: &StateTransition| {
        let net = net.upgrade().unwrap();
        net.other_write(nonce_of(t));
        net.deposit(to, DASH);
    }));
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let first = w.send(DASH).unwrap_err();
    assert_eq!(first, unknown(&w.net.sent()[0]));
    assert_eq!(w.executed(), 0);
}

/// Its own mainnet flag (`identity_to_platform_addresses`, until #1068):
/// on mainnet, at a protocol with address funds, the quote and the
/// transfer are refused before the identity, a read, a nonce or the grant,
/// though the Platform addresses' sends are on there; a test network moves
/// as before.
#[test]
fn a_transfer_to_the_platform_addresses_is_off_on_mainnet() {
    use super::super::platform_moves::IDENTITY_TO_PLATFORM_ADDRESSES;
    let off = |r: Result<(), CreditsError>| match r {
        Err(CreditsError::Platform(PlatformError::FeatureOff { feature }))
            if feature == IDENTITY_TO_PLATFORM_ADDRESSES => {}
        other => panic!("{other:?}"),
    };
    let w = World::on(crate::DashNetwork::Mainnet, 3 * DASH);
    let to = w
        .call(|_, s, wallet| async move {
            Ok(next_receive_address(&s, &wallet, s.vault.network())
                .await?
                .address)
        })
        .unwrap();
    let grant = w.f.grant(4 * DASH);
    off(w.transfer_quote(WithdrawAmount::All).map(drop));
    off(w
        .transfer_to(&to, WithdrawAmount::Credits { credits: DASH }, &grant)
        .map(drop));
    assert!(w.net.sent().is_empty(), "nothing broadcast");
    assert_eq!(w.executed(), 0);
    assert!(w.f.unused(&grant), "the grant is not redeemed");

    let t = World::on(crate::DashNetwork::Testnet, 3 * DASH);
    t.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    t.send(DASH).unwrap();
    assert_eq!(t.executed(), 1);
}

/// Everything moved to the wallet's own Platform address is signed as its quote showed it: unchanged it goes, and
/// with more or less on the identity it is `credits.quote_changed`, nothing
/// signed and the grant unused.
#[test]
fn everything_transferred_is_what_was_approved_or_nothing() {
    for change in [0i64, 1, -1] {
        let w = World::new(3 * DASH);
        let q = w.transfer_quote(WithdrawAmount::All).unwrap();
        let amount = WithdrawAmount::QuotedAll {
            credits: q.credits,
            max_credits: q.grant.max_credits,
        };
        w.net.answer(Answer::Applied { fee: q.fee_credits });
        let now = (3 * DASH).saturating_add_signed(change * DASH as i64);
        *w.net.balance.lock().unwrap() = Some(now);
        let grant = w.f.grant(q.grant.max_credits);
        let signed = w.transfer_to(&q.to, amount, &grant);
        if change == 0 {
            assert_eq!(signed.unwrap().credits, q.credits);
            continue;
        }
        assert_eq!(signed.unwrap_err().code(), "credits.quote_changed");
        assert!(w.f.unused(&grant), "nothing redeemed");
        assert!(w.executed() == 0, "nothing signed");
    }
}
