//! A payment's approval (`send::approval`) signs that payment and no other.

use dw_psbt::PartiallySignedTransaction;

use super::*;
use crate::platform::FlowKind;
use crate::{PaymentPayee, PaymentTerms};

const AMOUNT: u64 = 20_000_000;

fn terms(f: &Fixture, d: &Arc<TxDraft>) -> PaymentTerms {
    f.engine.block_on(d.terms()).unwrap()
}

fn prepare(f: &Fixture, d: &Arc<TxDraft>, grant: &str) -> Result<Arc<PreparedTx>, EngineError> {
    f.engine
        .block_on(d.prepare_approved(grant.to_owned(), None))
}

fn live(f: &Fixture, grant: &str) -> bool {
    [GrantKind::Payment, GrantKind::Spend].into_iter().any(|k| {
        (f.session.vault())
            .check_grant(grant, k, Some(&f.wallet.0))
            .is_ok()
    })
}

/// An address of another wallet.
fn elsewhere() -> String {
    Address::new(
        dashcore::Network::Regtest,
        Payload::PubkeyHash(PubkeyHash::from_byte_array([0x5a; 20])),
    )
    .to_string()
}

/// Whatever the draft becomes after its approval (another payee, amount,
/// second payee, change address, fee split or memo), the approval signs none
/// of it and stays unused; put back as it was approved, it signs once.
#[test]
fn an_approval_signs_only_the_payment_it_names() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.credit(2, COIN);
    let own = f.own_address();
    let d = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let approved = terms(&f, &d);
    let grant = f.terms_grant(&approved, COIN);
    let subtracting = Recipient {
        subtract_fee_from_amount: true,
        ..pay(FOREIGN, AMOUNT)
    };
    let refused = |what: &str| {
        assert_ne!(terms(&f, &d).id, approved.id, "{what}");
        assert!(
            matches!(
                send_failure(prepare(&f, &d, &grant)),
                SendFailure::GrantInvalid
            ),
            "{what}"
        );
        assert!(live(&f, &grant), "{what}: a refusal keeps the grant");
    };
    for (what, recipients) in [
        ("another payee", vec![pay(&elsewhere(), AMOUNT)]),
        ("one duff more", vec![pay(FOREIGN, AMOUNT + 1)]),
        ("one duff less", vec![pay(FOREIGN, AMOUNT - 1)]),
        (
            "a second payee",
            vec![pay(FOREIGN, AMOUNT), pay(&elsewhere(), 10_000)],
        ),
        ("the fee out of the amount", vec![subtracting]),
        ("the wallet itself", vec![pay(&own, AMOUNT)]),
    ] {
        d.set_recipients(recipients).unwrap();
        refused(what);
    }
    d.set_recipients(vec![pay(FOREIGN, AMOUNT)]).unwrap();
    for change in [elsewhere(), own] {
        d.set_change(ChangePolicy::Address(change)).unwrap();
        refused("a change address");
    }
    d.set_change(ChangePolicy::Auto).unwrap();
    d.set_swap_memo(Some(b"=:BTC.BTC:x".to_vec())).unwrap();
    refused("a memo");
    d.set_swap_memo(None).unwrap();

    assert_eq!(terms(&f, &d), approved);
    let paid = prepare(&f, &d, &grant).unwrap();
    assert!(
        (paid.summary().outputs.iter())
            .any(|o| o.address.as_deref() == Some(FOREIGN) && o.amount == AMOUNT)
    );
    assert!(!live(&f, &grant));
    assert!(matches!(
        send_failure(prepare(&f, &d, &grant)),
        SendFailure::GrantInvalid
    ));
}

/// The coins, the fee rate and a label change nobody's payment: the same
/// approval signs it. Its cap still bounds the fee.
#[test]
fn an_approval_is_of_the_payees_and_amounts_and_its_cap_bounds_the_rest() {
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    let d = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let approved = terms(&f, &d);
    let grant = f.terms_grant(&approved, AMOUNT + FEE_ROOM);
    d.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
    d.set_fee(FeeMode::PerKb(MAX_FEE_PER_KB)).unwrap();
    assert_eq!(terms(&f, &d).id, approved.id);
    assert!(matches!(
        send_failure(prepare(&f, &d, &grant)),
        SendFailure::GrantExceeded { .. }
    ));
    d.set_fee(FeeMode::PerKb(MIN_FEE_PER_KB)).unwrap();
    d.set_recipients(vec![Recipient {
        label: Some("Rent".into()),
        ..pay(FOREIGN, AMOUNT)
    }])
    .unwrap();
    let grant = f.terms_grant(&approved, AMOUNT + FEE_ROOM);
    prepare(&f, &d, &grant).unwrap();
}

fn less_fee(amount: u64) -> Recipient {
    Recipient {
        subtract_fee_from_amount: true,
        ..pay(FOREIGN, amount)
    }
}

/// With the fee taken out of the amount, the coins and the fee rate change
/// what the payee gets: an approval signs only the amount its review said,
/// though the payment leaves the wallet no poorer, and stays unused.
#[test]
fn an_approval_signs_only_the_amount_the_payee_was_said_to_get() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(vec![less_fee(AMOUNT)]);
    let approved = terms(&f, &d);
    let grant = f.terms_grant(&approved, COIN);
    let refused = |what: &str| {
        let now = terms(&f, &d);
        assert_ne!(now.amount, approved.amount, "{what}");
        assert_ne!(now.id, approved.id, "{what}");
        assert!(
            matches!(
                send_failure(prepare(&f, &d, &grant)),
                SendFailure::GrantInvalid
            ),
            "{what}"
        );
        assert!(live(&f, &grant), "{what}: a refusal keeps the grant");
        assert!(f.reserved().is_empty(), "{what}");
    };
    d.set_fee(FeeMode::PerKb(MAX_FEE_PER_KB)).unwrap();
    refused("a higher fee rate");
    d.set_fee(FeeMode::PerKb(MIN_FEE_PER_KB)).unwrap();
    refused("a lower fee rate");
    d.set_fee(FeeMode::PerKb(RECOMMENDED_FEE_PER_KB)).unwrap();
    assert_eq!(terms(&f, &d), approved);

    // The draft is as it was approved, and a coin that came meanwhile pays
    // it with no change: a smaller fee, so more for the payee.
    let exact = f.credit(2, AMOUNT);
    refused("another coin");
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![exact]))
        .unwrap();

    let paid = prepare(&f, &d, &grant).unwrap();
    assert_eq!(paid.summary().total_sent, approved.amount);
}

/// A payment is never named without what each payee gets.
#[test]
fn a_payment_missing_a_payees_amount_has_no_id() {
    let network = dashcore::Network::Regtest;
    let to = vec![pay(FOREIGN, AMOUNT), pay(&elsewhere(), AMOUNT)];
    let recipients = validate_recipients(to, network).unwrap();
    let id = |received: &[u64]| {
        super::super::approval::payment_id(
            network,
            &WalletId([1; 32]),
            &recipients,
            received,
            None,
            &ChangeTarget::Auto,
            None,
        )
    };
    assert!(matches!(id(&[AMOUNT]), Err(EngineError::Internal(_))));
    let named = id(&[AMOUNT, AMOUNT]).unwrap();
    assert_eq!(id(&[AMOUNT, AMOUNT, 0]).unwrap(), named);
    assert_ne!(id(&[AMOUNT, AMOUNT - 1]).unwrap(), named);
}

/// So does a lease made from it, and so is each payee's own amount: the
/// same total split otherwise is another payment.
#[test]
fn a_lease_signs_only_what_each_payee_was_said_to_get() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(vec![less_fee(AMOUNT), pay(&elsewhere(), AMOUNT)]);
    let approved = terms(&f, &d);
    let lease = (f.engine)
        .block_on(f.session.begin_lease(
            f.wallet,
            FlowKind::ContactPayment,
            &[f.terms_grant(&approved, COIN)],
        ))
        .unwrap();
    d.set_fee(FeeMode::PerKb(MAX_FEE_PER_KB)).unwrap();
    assert!(matches!(
        send_failure(prepare(&f, &d, &lease.id_string())),
        SendFailure::GrantInvalid
    ));
    d.set_fee(FeeMode::PerKb(RECOMMENDED_FEE_PER_KB)).unwrap();
    d.set_recipients(vec![
        pay(FOREIGN, AMOUNT),
        Recipient {
            subtract_fee_from_amount: true,
            ..pay(&elsewhere(), AMOUNT)
        },
    ])
    .unwrap();
    assert_eq!(terms(&f, &d).amount, approved.amount);
    assert!(matches!(
        send_failure(prepare(&f, &d, &lease.id_string())),
        SendFailure::GrantInvalid
    ));
    d.set_recipients(vec![less_fee(AMOUNT), pay(&elsewhere(), AMOUNT)])
        .unwrap();
    let paid = prepare(&f, &d, &lease.id_string()).unwrap();
    assert_eq!(paid.summary().total_sent, approved.amount);
}

/// A grant that names no payment signs none here, held as a lease or not;
/// the engine's own flows still take it.
#[test]
fn an_approved_payment_takes_no_grant_that_names_none() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let spend = f.spend_grant(COIN);
    assert!(matches!(
        send_failure(prepare(&f, &d, &spend)),
        SendFailure::GrantInvalid
    ));
    assert!(live(&f, &spend));
    let lease = f
        .engine
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::ContactPayment, &[spend]),
        )
        .unwrap();
    assert!(matches!(
        send_failure(prepare(&f, &d, &lease.id_string())),
        SendFailure::GrantInvalid
    ));
    let own_flow = f.engine.block_on(d.prepare(lease.id_string())).unwrap();
    f.engine.block_on(d.abandon(own_flow)).unwrap();
}

/// A lease keeps the approval it was made from, and takes one payment grant.
#[test]
fn a_lease_signs_only_the_payment_its_grant_names() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let grant = f.terms_grant(&terms(&f, &d), COIN);
    let begin = |grants: &[String]| {
        f.engine.block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::ContactPayment, grants),
        )
    };
    let two = begin(&[grant.clone(), f.spend_grant(COIN)]);
    assert_eq!(two.unwrap_err(), LeaseError::Invalid);
    for flow in [FlowKind::Proposal, FlowKind::ShieldDrain, FlowKind::TopUp] {
        let r = (f.engine).block_on(f.session.begin_lease(
            f.wallet,
            flow,
            std::slice::from_ref(&grant),
        ));
        assert_eq!(r.unwrap_err(), LeaseError::Invalid, "{flow:?}");
    }
    let lease = begin(std::slice::from_ref(&grant)).unwrap();
    assert!(!live(&f, &grant));
    d.set_recipients(vec![pay(&elsewhere(), AMOUNT)]).unwrap();
    for r in [
        prepare(&f, &d, &lease.id_string()),
        f.engine.block_on(d.prepare(lease.id_string())),
    ] {
        assert!(matches!(send_failure(r), SendFailure::GrantInvalid));
    }
    d.set_recipients(vec![pay(FOREIGN, AMOUNT)]).unwrap();
    prepare(&f, &d, &lease.id_string()).unwrap();
}

/// However small the payment and large its cap, a lease signs it once; given
/// up before it was sent, it can be signed again.
#[test]
fn a_lease_signs_its_payment_once() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.credit(2, COIN);
    let d = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let grant = f.terms_grant(&terms(&f, &d), 10 * AMOUNT + COIN);
    let lease = (f.engine)
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::ContactPayment, &[grant]),
        )
        .unwrap();
    let first = prepare(&f, &d, &lease.id_string()).unwrap();
    f.engine.block_on(d.abandon(first)).unwrap();
    let _held = prepare(&f, &d, &lease.id_string()).unwrap();
    let again = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    assert!(matches!(
        send_failure(prepare(&f, &again, &lease.id_string())),
        SendFailure::GrantInvalid
    ));
}

/// A PSBT's approval is of that transaction alone, and a draft's is of none.
#[test]
fn a_transaction_is_signed_only_under_its_own_approval() {
    let f = fixture(false);
    for seed in [1, 2] {
        let prev = f.credit_with_prev(seed, COIN);
        f.remember_previous(prev);
    }
    let make = |amount: u64| {
        let d = f.draft(vec![pay(FOREIGN, amount)]);
        let psbt = f.engine.block_on(d.create_unsigned()).unwrap();
        (d, psbt)
    };
    let (d, one) = make(AMOUNT);
    let (_, other) = make(AMOUNT + 1);
    let of = |psbt: &PartiallySignedTransaction| {
        (f.engine)
            .block_on(f.session.psbt_terms(f.wallet, psbt.clone()))
            .unwrap()
    };
    let approved = of(&one);
    assert_eq!(approved.payees, [PaymentPayee::Address(FOREIGN.into())]);
    assert_eq!(approved.amount, AMOUNT);
    assert!(
        (approved.most).is_some_and(|most| most > AMOUNT && most <= AMOUNT + FEE_ROOM),
        "{approved:?}"
    );
    let sign = |psbt: &PartiallySignedTransaction, grant: &str| {
        let r = (f.session).sign_psbt_approved(f.wallet, psbt.clone(), grant.to_owned());
        f.engine.block_on(r)
    };
    let grant = f.terms_grant(&approved, COIN);
    for (psbt, grant) in [
        (&other, grant.clone()),
        (&one, f.terms_grant(&of(&other), COIN)),
        (&one, f.terms_grant(&terms(&f, &d), COIN)),
        (&one, f.spend_grant(COIN)),
    ] {
        assert!(matches!(
            send_failure(sign(psbt, &grant)),
            SendFailure::GrantInvalid
        ));
        assert!(live(&f, &grant));
        let device = (f.session).trezor_sign_psbt_approved(
            f.wallet,
            psbt.clone(),
            grant.clone(),
            "op".into(),
        );
        assert!(f.engine.block_on(device).is_err());
        assert!(live(&f, &grant));
    }
    assert!(matches!(
        send_failure(prepare(&f, &d, &grant)),
        SendFailure::GrantInvalid
    ));
    sign(&one, &grant).unwrap();
}

/// What a data output takes along leaves the wallet too: it is in the amount,
/// and counts as one more beside the payee, so the amount is not said to be
/// the payee's alone. One that takes nothing doesn't.
#[test]
fn a_transactions_amount_holds_what_a_data_output_takes() {
    let f = fixture(false);
    let prev = f.credit_with_prev(1, COIN);
    f.remember_previous(prev);
    let d = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let mut psbt = f.engine.block_on(d.create_unsigned()).unwrap();
    let of = |psbt: &PartiallySignedTransaction| {
        (f.engine)
            .block_on(f.session.psbt_terms(f.wallet, psbt.clone()))
            .unwrap()
    };
    let before = of(&psbt);
    let outputs = &mut psbt.unsigned_tx.output;
    let change = outputs.iter_mut().find(|o| o.value > AMOUNT).unwrap();
    change.value -= 30_000_000;
    outputs.push(dashcore::TxOut {
        value: 30_000_000,
        script_pubkey: dashcore::ScriptBuf::new_op_return(&[7]),
    });
    psbt.outputs.push(Default::default());
    let said = of(&psbt);
    assert_eq!(said.payees[..1], before.payees);
    assert_eq!(said.payees.len(), 2);
    assert_eq!(said.amount, AMOUNT + 30_000_000);
    assert_eq!(said.most, before.most.map(|most| most + 30_000_000));
    // First in the transaction, it is still not whom the payment names.
    psbt.unsigned_tx.output.reverse();
    psbt.outputs.reverse();
    assert_eq!(of(&psbt).payees, said.payees);
    // With no payee beside it, it is nobody to name.
    let mut only_data = psbt.clone();
    for o in &mut only_data.unsigned_tx.output {
        if o.value == AMOUNT {
            o.script_pubkey = dashcore::ScriptBuf::new_op_return(&[8]);
        }
    }
    let nobody = of(&only_data);
    assert!(nobody.payees.is_empty(), "{nobody:?}");
    assert_eq!((nobody.amount, nobody.most), (said.amount, said.most));
    let data = psbt.unsigned_tx.output.first_mut().unwrap();
    data.value = 0;
    assert_eq!(of(&psbt).payees, before.payees);
}

/// What an approval says: the payees in order, what they get, and the most
/// that may leave. A change address of someone else's is one more payee, its
/// share known only once the coins are picked.
#[test]
fn terms_say_whom_a_payment_pays() {
    let f = fixture(false);
    let (own, other) = (f.own_address(), elsewhere());
    let d = f.draft(vec![pay(FOREIGN, AMOUNT), pay(&other, 10_000)]);
    let said = terms(&f, &d);
    assert_eq!(said.wallet, f.wallet);
    assert_eq!(
        said.payees,
        [FOREIGN, &other].map(|a| PaymentPayee::Address(a.into()))
    );
    assert_eq!(said.amount, AMOUNT + 10_000);
    assert_eq!(said.most, Some(AMOUNT + 10_000 + MAX_TX_FEE));
    d.set_recipients(vec![pay(FOREIGN, AMOUNT)]).unwrap();
    d.set_change(ChangePolicy::Address(own)).unwrap();
    assert_eq!(terms(&f, &d).payees.len(), 1);
    assert_eq!(terms(&f, &d).most, Some(AMOUNT + MAX_TX_FEE));
    d.set_change(ChangePolicy::Address(other.clone())).unwrap();
    let said = terms(&f, &d);
    assert_eq!(
        said.payees,
        [FOREIGN, &other].map(|a| PaymentPayee::Address(a.into()))
    );
    assert_eq!(said.most, None);
    let empty = f.session.new_tx_draft(f.wallet).unwrap();
    assert!(matches!(
        send_failure(f.engine.block_on(empty.terms())),
        SendFailure::NoRecipients
    ));
}

/// The amount said is the approved payment's, whatever the draft becomes
/// while it is worked out.
#[test]
fn the_amount_said_is_of_the_payment_the_approval_names() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(vec![less_fee(AMOUNT)]);
    let approved = terms(&f, &d);
    assert!(approved.amount < AMOUNT && approved.amount > AMOUNT - FEE_ROOM);
    let said = f.engine.block_on(async {
        let fence = f.session.coin_fence(f.wallet).await.unwrap();
        let mut said = Box::pin(d.terms());
        let waits = tokio::time::timeout(Duration::from_millis(200), &mut said).await;
        assert!(waits.is_err(), "the plan waits for the coins");
        d.set_recipients(vec![less_fee(1_000_000)]).unwrap();
        drop(fence);
        said.await.unwrap()
    });
    assert_eq!(said, approved);
    assert_ne!(terms(&f, &d), approved);
}

/// With the fee taken out of it, what the payee gets is not known until the
/// payment can be planned: there is nothing to approve, for the same reason
/// the payment itself is refused.
#[test]
fn a_payment_whose_fee_is_not_known_has_no_terms() {
    let f = fixture(false);
    let d = f.draft(vec![Recipient {
        subtract_fee_from_amount: true,
        ..pay(FOREIGN, AMOUNT)
    }]);
    assert!(matches!(
        send_failure(f.engine.block_on(d.terms())),
        SendFailure::AmountExceedsBalance { .. }
    ));
    f.credit(1, COIN);
    assert!(terms(&f, &d).amount < AMOUNT);
}

/// A payment named by its address before its draft exists is the draft's:
/// with the fee taken out of it, only for what the payee gets.
#[test]
fn an_address_payments_terms_are_its_drafts() {
    let f = fixture(false);
    f.credit(1, COIN);
    let named = |received| {
        (f.session)
            .address_terms(f.wallet, FOREIGN, AMOUNT, received)
            .unwrap()
    };
    let on_top = terms(&f, &f.draft(vec![pay(FOREIGN, AMOUNT)]));
    assert_eq!(on_top.amount, AMOUNT);
    assert_eq!(named(None), on_top);
    let less = terms(&f, &f.draft(vec![less_fee(AMOUNT)]));
    assert!(less.amount < AMOUNT);
    assert_eq!(named(Some(less.amount)), less);
    for other in [less.amount - 1, less.amount + 1, AMOUNT] {
        assert_ne!(named(Some(other)).id, less.id);
    }
    for never in [0, AMOUNT + 1] {
        assert!(matches!(
            (f.session).address_terms(f.wallet, FOREIGN, AMOUNT, Some(never)),
            Err(EngineError::InvalidArgument(_))
        ));
    }
    assert!(matches!(
        send_failure(f.session.address_terms(f.wallet, "nope", AMOUNT, None)),
        SendFailure::InvalidAddress { index: 0 }
    ));
}

/// The limit a review asks for, its total, is within what the approval may
/// allow and exactly what the payment takes at the recommended rate: with
/// change, with small change given to the fee, and with the fee out of the
/// whole balance. One duff less refuses it.
#[test]
fn an_approval_of_the_reviews_total_covers_the_recommended_fee() {
    let max = Recipient {
        subtract_fee_from_amount: true,
        ..pay(FOREIGN, COIN)
    };
    for (to, small_change, fee) in [
        (pay(FOREIGN, AMOUNT), false, 22_600),
        (pay(FOREIGN, COIN - SMALL_CHANGE), true, SMALL_CHANGE),
        (max, false, 19_200),
    ] {
        let f = fixture(false);
        f.credit(1, COIN);
        let d = f.draft(vec![to]);
        if small_change {
            d.small_change_to_fee();
        }
        let shown = f.engine.block_on(d.estimate()).unwrap();
        assert_eq!(shown.fee, fee);
        let total = shown.total_sent + shown.fee;
        let approved = terms(&f, &d);
        assert!(approved.most.unwrap() >= total);

        let short = f.terms_grant(&approved, total - 1);
        assert!(matches!(
            send_failure(prepare(&f, &d, &short)),
            SendFailure::GrantExceeded { .. }
        ));
        let grant = f.terms_grant(&approved, total);
        let paid = prepare(&f, &d, &grant).unwrap();
        assert_eq!(paid.summary().total_debit, total);
    }
}
