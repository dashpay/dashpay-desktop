//! An earlier payment to a person at their Shielded address, before a payment
//! to them at another one (`platform/earlier_payment.rs`): each way the engine
//! pays them refuses before anything is approved, signed or taken, until the
//! user read what the refusal says.

use super::payout::{DASH, PAY, debit};
use super::*;
use crate::platform::abandoned_payment::left;
use crate::platform::platform_moves::tests::FakeMoves;
use crate::platform::shielded_pool::ShieldedLib;
use crate::platform::shielded_tests::FakeShielded;
use crate::platform::{CreditsError, KnownPayee, PaymentArrival, ShieldPayee, arrived_untold};

const ARRIVED: &str = "shielded.earlier_arrived";

impl Fixture {
    /// An earlier payment to `to` arrived, and the user is still to be told.
    fn untold(&self, to: u8) -> dashcore::Txid {
        let (s, w) = (Arc::clone(&self.session), self.wallet);
        (self.engine).block_on(async move { arrived_untold(&s, w, &b58(to)).await })
    }

    fn unused(&self, grant: &str) -> bool {
        self.session.vault().grant_was_asked(grant).is_ok()
    }

    /// The user read that the payment by lock `txid` arrived.
    fn read(&self, txid: dashcore::Txid) {
        let dp = self.session.dashpay(self.wallet);
        let read = dp.answer_earlier_payment(txid.to_string(), true);
        assert_eq!(self.engine.block_on(read).unwrap(), PaymentArrival::Shown);
    }
}

#[test]
fn a_draft_to_a_person_waits_until_an_arrival_was_told() {
    let f = fixture(false);
    let to_bob = f.contact_address(BOB, 7).to_string();
    let txid = f.untold(BOB);
    let named = |payee: Option<KnownPayee>| {
        let d = f.session.new_tx_draft(f.wallet).unwrap();
        d.set_recipients(vec![Recipient {
            address: to_bob.clone(),
            amount: AMOUNT,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
        d.set_payee(payee, Vec::new()).unwrap();
        d
    };
    let bob = || named(Some(KnownPayee::of(&b58(BOB))));
    for d in [bob(), f.draft(BOB)] {
        let grant = f.approve(&d, COIN);
        let refused = f.engine.block_on(d.prepare(grant.clone()));
        assert_eq!(contact_error(refused).code(), ARRIVED);
        assert!(f.unused(&grant));
    }
    let unsigned = f.engine.block_on(bob().create_unsigned());
    assert_eq!(contact_error(unsigned).code(), ARRIVED);
    assert!(f.reserved(BOB).is_none(), "no address was taken");

    // The fixture's coin has no transaction to build one from; what counts is
    // that no earlier payment is in the way.
    let goes = |d: Arc<TxDraft>| {
        let unsigned = f.engine.block_on(d.create_unsigned());
        matches!(unsigned, Err(EngineError::Internal(_)))
    };
    assert!(goes(named(None)), "an address alone");
    assert!(goes(named(Some(KnownPayee::of(&b58(CAROL))))));

    f.read(txid);
    assert!(goes(bob()));
    let d = f.draft(BOB);
    f.engine.block_on(d.prepare(f.approve(&d, COIN))).unwrap();
}

/// The person named for a contact's draft is that contact.
#[test]
fn a_contact_draft_names_no_other_person() {
    let f = fixture(false);
    let d = f.draft(BOB);
    d.set_payee(Some(KnownPayee::of(&b58(BOB))), Vec::new())
        .unwrap();
    for payee in [Some(KnownPayee::of(&b58(CAROL))), None] {
        assert!(matches!(
            d.set_payee(payee, Vec::new()),
            Err(EngineError::InvalidArgument(_))
        ));
    }
}

#[test]
fn a_contact_waits_from_the_other_balances_too() {
    let f = fixture(false);
    let lib: Arc<FakeShielded> = f.hooked();
    let txid = f.untold(BOB);
    // The scripted library keeps its own list of what is settled.
    let settles = Arc::clone(&lib);
    f.engine
        .block_on(async move { ShieldedLib::settle(&*settles, txid).await })
        .unwrap();
    let grant = f.credits_grant();
    assert_eq!(f.shielded(&lib, BOB, &grant).unwrap_err().code(), ARRIVED);
    assert!(f.unused(&grant) && lib.withdrawn_to().is_empty());
    f.read(txid);
    f.shielded(&lib, BOB, &grant).unwrap();

    let f = fixture(false);
    let (net, _): (Arc<FakeMoves>, _) = f.funded(DASH);
    let txid = f.untold(BOB);
    let grant = f.op_grant(debit());
    assert_eq!(f.paid(&net, BOB, PAY, &grant).unwrap_err().code(), ARRIVED);
    assert!(f.unused(&grant) && f.payout_states().is_empty());
    f.read(txid);
    f.paid(&net, BOB, PAY, &grant).unwrap();
}

#[test]
fn a_payment_from_platform_waits_too() {
    let f = fixture(false);
    f.untold(BOB);
    let dp = f.session.dashpay(f.wallet);
    let sent = |payee| {
        let send = dp.platform_send("op".into(), f.op_grant(debit()), None, payee, Vec::new());
        f.engine.block_on(send).unwrap_err()
    };
    let refused = sent(Some(KnownPayee::of(&b58(BOB))));
    assert!(
        matches!(&refused, CreditsError::Shielded(e) if e.code() == ARRIVED),
        "{refused:?}"
    );
    let unknown = sent(Some(KnownPayee::of(&b58(CAROL))));
    assert!(!matches!(unknown, CreditsError::Shielded(_)), "{unknown:?}");
}

/// A person whom the wallet never paid at a Shielded address is answered for at
/// once from its own records: offline, with the vault locked, and in a
/// watch-only wallet.
#[test]
fn a_person_never_paid_is_answered_for_in_any_state() {
    use key_wallet::bip32::{ChildNumber, ExtendedPrivKey, ExtendedPubKey};
    let f = fixture(true);
    let network = f.session.network.core_network();
    let mut xpub =
        ExtendedPubKey::from_priv(&ExtendedPrivKey::new_master(network, &[7; 64]).unwrap());
    xpub.depth = 3;
    xpub.child_number = ChildNumber::Hardened(key_wallet::ChildIndex::ZERO);
    let watched = f
        .engine
        .block_on((f.session).import_watch_only(xpub.to_string(), Default::default()))
        .unwrap();
    let answers = |wallet, state: &str| {
        let dp = f.session.dashpay(wallet);
        let began = std::time::Instant::now();
        let bob = ShieldPayee {
            identity: b58(BOB),
            username: None,
            dash: None,
        };
        let found = f.engine.block_on(dp.earlier_payments(None, Some(bob)));
        assert_eq!(found.unwrap(), [], "{state}");
        let checked = dp.check_payee(KnownPayee::of(&b58(BOB)), Vec::new());
        f.engine.block_on(checked).unwrap();
        assert!(began.elapsed() < Duration::from_secs(5), "{state}");
    };
    answers(f.wallet, "open");
    answers(watched, "watch-only");
    f.session.vault().lock();
    answers(f.wallet, "locked");
}

/// An abandoned payment to a contact asks before each way to pay them.
#[test]
fn a_contact_waits_for_the_question_about_an_abandoned_payment() {
    const OPEN: &str = "shielded.earlier_open";
    let left = |f: &Fixture| {
        let (s, w, to) = (Arc::clone(&f.session), f.wallet, f.contact_address(BOB, 7));
        f.engine
            .block_on(async move { left(&s, w, &b58(BOB), &to, AMOUNT).await })
    };
    let f = fixture(false);
    let txid = left(&f);
    let d = f.draft(BOB);
    let grant = f.approve(&d, COIN);
    let refused = f.engine.block_on(d.prepare(grant.clone()));
    assert_eq!(contact_error(refused).code(), OPEN);
    assert!(f.unused(&grant) && f.reserved(BOB).is_none());
    d.set_payee(Some(KnownPayee::of(&b58(BOB))), vec![txid.to_string()])
        .unwrap();
    f.engine.block_on(d.prepare(grant)).unwrap();

    let f = fixture(false);
    let lib: Arc<FakeShielded> = f.hooked();
    left(&f);
    let grant = f.credits_grant();
    assert_eq!(f.shielded(&lib, BOB, &grant).unwrap_err().code(), OPEN);
    assert!(f.unused(&grant) && lib.withdrawn_to().is_empty());

    let f = fixture(false);
    let (net, _): (Arc<FakeMoves>, _) = f.funded(DASH);
    left(&f);
    let grant = f.op_grant(debit());
    assert_eq!(f.paid(&net, BOB, PAY, &grant).unwrap_err().code(), OPEN);
    assert!(f.unused(&grant) && f.payout_states().is_empty());

    let dp = f.session.dashpay(f.wallet);
    let bob = Some(KnownPayee::of(&b58(BOB)));
    let send = dp.platform_send("op".into(), f.op_grant(debit()), None, bob, Vec::new());
    let refused = f.engine.block_on(send).unwrap_err();
    assert!(matches!(&refused, CreditsError::Shielded(e) if e.code() == OPEN));
}

/// A payment from the Shielded balance that is being sent to one of a draft's
/// recipients is waited for, before the draft is prepared.
#[test]
fn a_draft_waits_for_a_payment_that_is_being_sent() {
    use crate::platform::Sends;
    use crate::platform::abandoned_payment::To;
    let f = fixture(false);
    let address = f.contact_address(BOB, 7);
    let d = f.session.new_tx_draft(f.wallet).unwrap();
    d.set_recipients(vec![Recipient {
        address: address.to_string(),
        amount: AMOUNT,
        subtract_fee_from_amount: false,
        label: None,
        message: None,
    }])
    .unwrap();
    d.set_payee(None, Vec::new()).unwrap();
    let to = To {
        addresses: vec![address],
        ..To::default()
    };
    let sending = Sends::to(&f.session, f.wallet, to);
    let new = (f.session.rt).spawn(async move { d.create_unsigned().await });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!new.is_finished(), "it did not wait");
    drop(sending);
    let unsigned = f.engine.block_on(async move { new.await.unwrap() });
    assert!(matches!(unsigned, Err(EngineError::Internal(_))));
}
