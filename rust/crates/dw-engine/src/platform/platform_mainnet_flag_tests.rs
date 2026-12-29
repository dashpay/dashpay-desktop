//! The mainnet flag of the Platform addresses' funds paths, on since #1873:
//! on mainnet, at a protocol version with address funds, the receive
//! address, a move to the Dash wallet, a send and an add from the Dash
//! wallet run as on every other network, and none of them is `platform.feature_off{platform_address_sends}`;
//! below that version each is refused on mainnet too. A move signed before
//! (a held one) still settles, exits or is retried. The paths beside them
//! that stay off on mainnet answer their own flags.

use super::*;
use crate::DashNetwork;

const OFF: &str = "platform_address_sends";

/// Whatever `r` is, it is not the mainnet flag's refusal.
#[track_caller]
fn not_off<T: std::fmt::Debug>(r: Result<T, CreditsError>) {
    if let Err(CreditsError::Platform(PlatformError::FeatureOff { feature })) = &r {
        assert_ne!(feature, OFF, "the mainnet flag refused: {r:?}");
    }
}

/// `r` is `platform.feature_off{feature}`.
#[track_caller]
fn off_by<T: std::fmt::Debug>(feature: &str, r: Result<T, CreditsError>) {
    match r {
        Err(CreditsError::Platform(PlatformError::FeatureOff { feature: f })) if f == feature => {}
        other => panic!("expected feature_off{{{feature}}}, got {other:?}"),
    }
}

fn held(id: &str, kind: MoveKind, input: (&str, u32, u64, u64), to: &str) -> MoveRecord {
    let (address, nonce, credits, before) = input;
    MoveRecord {
        tip: None,
        id: id.into(),
        kind,
        inputs: vec![MoveInput {
            address: address.into(),
            nonce,
            credits,
            before,
            fee_source: true,
            unseen: 0,
        }],
        credits: credits + Limits::at(PlatformVersion::latest()).unwrap().fee(1),
        fee_credits: Limits::at(PlatformVersion::latest()).unwrap().fee(1),
        expected_duffs: 0,
        to: to.into(),
        fee_from_output: false,
        at: 1,
        state: PlatformActivityState::Failed,
        signed: true,
        answered: false,
        can_land: true,
        seen_at: Some(1),
        fee_taken: None,
        group: None,
        unattributed: false,
        version: Some(PlatformVersion::latest().protocol_version),
        rule: HOLD_RULE,
        cancel_of: None,
        exit_of: None,
        link_conflict: false,
    }
}

impl World {
    fn mainnet() -> Self {
        let w = Self::on(DashNetwork::Mainnet);
        assert_eq!(w.network(), Network::Mainnet);
        assert!(PlatformVersion::latest().protocol_version >= ADDRESS_FUNDS);
        w
    }

    /// Stores `record` as the build before the flag left it.
    fn seed(&self, record: &MoveRecord) {
        self.commit(vec![move_write(record).unwrap()]);
    }

    fn try_receive_address(&self) -> Result<PlatformReceiveAddress, CreditsError> {
        self.call(|net, s, w, _| async move {
            Ok(receive_address(&*net, &s, &w, s.vault.network()).await?)
        })
    }

    fn shield_quote_all(&self) -> Result<PlatformShieldQuote, CreditsError> {
        let dp = self.f.s.dashpay(self.f.wallet);
        (self.f.engine).block_on(dp.platform_shield_quote(WithdrawAmount::All))
    }

    /// A Core address of this network that is not the wallet's.
    fn foreign_core(&self) -> String {
        dpp::dashcore::Address::new(
            self.network(),
            dpp::dashcore::address::Payload::PubkeyHash(
                dpp::dashcore::PubkeyHash::from_byte_array([7; 20]),
            ),
        )
        .to_string()
    }

    fn balance_json(&self) -> serde_json::Value {
        let dp = self.f.s.dashpay(self.f.wallet);
        let b = (self.f.engine).block_on(dp.platform_addresses()).unwrap();
        serde_json::to_value(b).unwrap()
    }

    /// Nothing read from Platform, signed, sent or stored.
    #[track_caller]
    fn untouched(&self) {
        assert_eq!(self.net.calls(), 0, "no call of the network");
        assert!(self.net.sent().is_empty(), "nothing broadcast");
        assert!(self.net.recorded_before_signing.lock().unwrap().is_empty());
        assert!(self.moves().is_empty(), "nothing stored");
    }
}

use dpp::version::feature_initial_protocol_versions::ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION as ADDRESS_FUNDS;

/// Fail-first: on mainnet, at a protocol with address funds, the receive
/// address, a move to the Dash wallet and a send run as on a test network,
/// and the balance says the sends are active; testnet and regtest are as
/// before.
#[test]
fn receive_move_and_send_run_on_mainnet_as_on_test_networks() {
    for network in [
        DashNetwork::Mainnet,
        DashNetwork::Testnet,
        DashNetwork::Regtest,
    ] {
        let w = World::on(network.clone());
        assert!(PlatformVersion::latest().protocol_version >= ADDRESS_FUNDS);
        let a = w.address(0);
        w.net.fund(a, 5 * DASH);
        let (_, theirs) = w.theirs(9);
        assert!(w.try_receive_address().is_ok(), "{network:?}");
        w.quote(WithdrawAmount::Credits { credits: DASH }).unwrap();
        let one = WithdrawAmount::Credits { credits: DASH };
        w.send_quote(one, &theirs).unwrap();
        let moved = w.move_to(one, &w.to.clone(), &w.f.grant(2 * DASH)).unwrap();
        assert_eq!(moved.state, PlatformActivityState::Done, "{network:?}");
        let sent = w.send(one, &theirs, &w.f.grant(5 * DASH)).unwrap();
        assert_eq!(sent.state, PlatformActivityState::Done, "{network:?}");
        assert_eq!(w.net.sent().len(), 2, "{network:?}");
        let balance = w.balance_json();
        assert_eq!(balance["sends_active"], true, "{balance}");
        assert!(balance["sends_off"].is_null(), "{balance}");
    }
}

/// Below the protocol version with address funds, mainnet refuses the
/// receive address, a move's quote and the move, a send's quote and its
/// confirm as every network does (`platform_addresses`), with nothing
/// signed or broadcast.
#[test]
fn below_address_funds_mainnet_refuses_every_path() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let (_, theirs) = w.theirs(9);
    let one = WithdrawAmount::Credits { credits: DASH };
    let quote = w.send_quote(one, &theirs).unwrap();
    w.net
        .set_version(PlatformVersion::get(ADDRESS_FUNDS - 1).unwrap());
    let grant = w.f.grant(3 * DASH);
    off_by("platform_addresses", w.try_receive_address());
    off_by("platform_addresses", w.quote(one));
    off_by("platform_addresses", w.move_all(&grant));
    off_by("platform_addresses", w.send_quote(one, &theirs));
    off_by("platform_addresses", w.confirm(&quote.operation, &grant));
    assert!(w.net.sent().is_empty(), "nothing broadcast");
    assert!(w.f.unused(&grant), "the grant is not redeemed");
    assert!(w.balance_json()["sends_off"].is_null());
}

/// "Add from Dash wallet" on mainnet (on since its funds ruling) below the
/// protocol version with address funds: the quote and the fund are
/// refused as on every network (`platform_addresses`), before a lock is
/// taken. No flag of its own refuses it first.
#[test]
fn below_address_funds_mainnet_refuses_a_fund() {
    use crate::platform::platform_fund_tests::{FakeFund, fund_of, quote_of};
    let w = World::mainnet();
    // Refused before any lock: no lock script is derived.
    let mut lib = FakeFund::of(&w.f.s, w.f.wallet, dashcore::ScriptBuf::new());
    lib.network = Network::Mainnet;
    lib.version = ADDRESS_FUNDS - 1;
    let lib = Arc::new(lib);
    off_by("platform_addresses", quote_of(&w.f, &lib, 1_000_000));
    off_by("platform_addresses", fund_of(&w.f, &lib));
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0, "no lock");
}

/// A shield from the Platform addresses is gated by Platform's protocol
/// version only: on mainnet no flag refuses it (its gating by version is
/// `platform_shield_tests.rs`'s), so its quote reaches the pool's gates.
#[test]
fn a_shield_from_the_platform_addresses_has_no_mainnet_flag() {
    let w = World::mainnet();
    w.net.fund(w.address(0), 3 * DASH);
    let quoted = w.shield_quote_all();
    if let Err(CreditsError::Platform(PlatformError::FeatureOff { feature })) = &quoted {
        panic!("a mainnet flag refused the shield: {feature}");
    }
    not_off(quoted);
    // A quote stores, redeems and signs nothing.
    w.untouched();
}

/// A "Move to Dash wallet" a build before the flag signed and that may
/// still execute: on mainnet its exit runs, at its very inputs and nonce,
/// even with a larger address funded since; once nothing holds, the next
/// move is a new one.
#[test]
fn a_held_move_from_before_still_exits_on_mainnet() {
    let w = World::mainnet();
    let (a, b) = (w.address(0), w.address(1));
    w.net.fund(a, 3 * DASH);
    w.net.fund(b, 9 * DASH);
    let address = bech32m(&a, Network::Mainnet);
    w.seed(&held(
        "move-1-0",
        MoveKind::ToCore,
        (&address, 1, 3 * DASH, 3 * DASH),
        &w.to.clone(),
    ));

    w.quote(WithdrawAmount::All).unwrap();
    let exit = w.move_all(&w.f.grant(3 * DASH)).unwrap();
    assert_eq!(exit.state, PlatformActivityState::Done);
    let sent = w.net.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].keys().collect::<Vec<_>>(),
        vec![&a],
        "its inputs only"
    );
    assert_eq!(sent[0][&a].0, 1, "at its nonce");
    assert!(w.moves().iter().all(|m| !m.holds()), "{:?}", w.moves());

    w.quote(WithdrawAmount::All).unwrap();
    let next = w.move_all(&w.f.grant(10 * DASH)).unwrap();
    assert_eq!(next.state, PlatformActivityState::Done);
    assert_eq!(w.net.sent().len(), 2, "a new move");
}

/// A send a build before the flag signed and that may still execute: on
/// mainnet its exact retry ("Retry this payment") re-signs its terms; a
/// new send is not refused by the flag.
#[test]
fn a_held_send_from_before_is_retried_on_mainnet() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let (them, theirs) = w.theirs(9);
    let address = bech32m(&a, Network::Mainnet);
    w.seed(&held(
        "move-1-0",
        MoveKind::Transfer,
        (&address, 1, DASH, 3 * DASH),
        &theirs,
    ));

    let one = WithdrawAmount::Credits { credits: DASH };
    not_off(w.send_quote(one, &theirs));
    let quote = w.retry_quote(one, &theirs, Some("move-1-0")).unwrap();
    assert_eq!(quote.retry_of.as_deref(), Some("move-1-0"));
    let retried = w
        .confirm(&quote.operation, &w.f.grant(quote.credits))
        .unwrap();
    assert_eq!(retried.state, PlatformActivityState::Done);
    let sent = w.net.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0][&a], (1, DASH), "its very input, nonce and claim");
    assert_eq!(w.net.credits(them), DASH);

    not_off(w.send_quote(one, &theirs));
    assert_eq!(w.net.sent().len(), 1);
}

/// Pay retries a held send from its Activity row, which does not say
/// whether it was Max: its credits first, then Max. On mainnet the credits
/// ask of a held Max send is not the flag's refusal, and the Max ask is its
/// retry.
#[test]
fn a_held_max_send_is_retried_on_mainnet_as_max() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let (them, theirs) = w.theirs(9);
    let mut max = held(
        "move-1-0",
        MoveKind::Transfer,
        (&bech32m(&a, Network::Mainnet), 1, 3 * DASH, 3 * DASH),
        &theirs,
    );
    max.fee_from_output = true;
    max.inputs[0].fee_source = false;
    max.fee_credits = Limits::transfer_at(PlatformVersion::latest()).fee(1);
    max.credits = 3 * DASH;
    w.seed(&max);
    let row = (w.activity().into_iter())
        .find(|r| r.id == "move-1-0")
        .unwrap();

    let credits = WithdrawAmount::Credits {
        credits: row.credits,
    };
    not_off(w.retry_quote(credits, &theirs, Some("move-1-0")));
    let quote = (w.retry_quote(WithdrawAmount::All, &theirs, Some("move-1-0"))).unwrap();
    assert_eq!(quote.retry_of.as_deref(), Some("move-1-0"));
    let retried = w
        .confirm(&quote.operation, &w.f.grant(quote.credits))
        .unwrap();
    assert_eq!(retried.state, PlatformActivityState::Done);
    let sent = w.net.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0][&a],
        (1, 3 * DASH),
        "its very input, nonce and claim"
    );
    assert!(w.net.credits(them) > 0);
}

/// A move a build before the flag signed settles on mainnet by the proof
/// of its nonce: Activity still reads and settles it.
#[test]
fn a_pending_move_from_before_settles_on_mainnet() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let (them, theirs) = w.theirs(9);
    let address = bech32m(&a, Network::Mainnet);
    let mut record = held(
        "move-1-0",
        MoveKind::Transfer,
        (&address, 1, DASH, 3 * DASH),
        &theirs,
    );
    record.state = PlatformActivityState::Pending;
    w.seed(&record);
    // It lands after all.
    assert!(w.net.execute(
        &BTreeMap::from([(a, (1, DASH))]),
        Some(a),
        Some((them, DASH))
    ));

    let row = (w.activity().into_iter())
        .find(|r| r.id == "move-1-0")
        .unwrap();
    assert_eq!(row.state, PlatformActivityState::Done, "{row:?}");
    assert_eq!(w.moves()[0].state, PlatformActivityState::Done);
    assert!(w.net.sent().is_empty(), "settling signs nothing");
}

fn identity_b58() -> String {
    dpp::prelude::Identifier::new([7; 32]).to_string(Encoding::Base58)
}

/// A top-up from Platform a build before the flag signed and that may
/// still execute: on mainnet its exit ("Move to Dash wallet") runs at its
/// very inputs and nonce to the wallet's own address; a move to an address
/// outside the wallet beside it is not the flag's refusal.
#[test]
fn a_held_top_up_exits_on_mainnet_at_its_exact_terms() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let address = bech32m(&a, Network::Mainnet);
    let mut top_up = held(
        "move-1-0",
        MoveKind::ToIdentity,
        (&address, 1, 2 * DASH, 3 * DASH),
        &identity_b58(),
    );
    top_up.expected_duffs = 0;
    w.seed(&top_up);

    let grant = w.f.grant(3 * DASH);
    let foreign = w.move_to(WithdrawAmount::All, &w.foreign_core(), &grant);
    assert!(foreign.is_err(), "{foreign:?}");
    not_off(foreign);
    assert!(w.net.sent().is_empty());
    assert!(w.f.unused(&grant));

    let exit = w.move_all(&w.f.grant(3 * DASH)).unwrap();
    let sent = w.net.sent();
    assert_eq!(sent.len(), 1, "{exit:?}");
    assert_eq!(sent[0].keys().collect::<Vec<_>>(), vec![&a]);
    assert_eq!(sent[0][&a].0, 1, "at its nonce");
    assert_eq!(exit.state, PlatformActivityState::Done);
}

/// A held record whose nonce is not the one a move would sign at now
/// (another key): on mainnet the move is not the flag's refusal.
#[test]
fn a_move_beside_a_held_record_of_another_key_passes_the_flag_on_mainnet() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let address = bech32m(&a, Network::Mainnet);
    w.seed(&held(
        "move-1-0",
        MoveKind::ToIdentity,
        (&address, 5, 2 * DASH, 3 * DASH),
        &identity_b58(),
    ));
    not_off(w.move_all(&w.f.grant(3 * DASH)));
}

/// The retry of a held send on mainnet with another recipient or amount,
/// or of a send that settled, is not the flag's refusal, and a quote signs
/// nothing.
#[test]
fn a_retry_on_other_terms_or_of_a_settled_send_passes_the_flag_on_mainnet() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let (_, theirs) = w.theirs(9);
    let (_, other) = w.theirs(8);
    let address = bech32m(&a, Network::Mainnet);
    w.seed(&held(
        "move-1-0",
        MoveKind::Transfer,
        (&address, 1, DASH, 3 * DASH),
        &theirs,
    ));
    let mut done = held(
        "move-2-1",
        MoveKind::Transfer,
        (&address, 1, DASH, 3 * DASH),
        &theirs,
    );
    done.state = PlatformActivityState::Done;
    w.seed(&done);

    let one = WithdrawAmount::Credits { credits: DASH };
    not_off(w.retry_quote(one, &other, Some("move-1-0")));
    not_off(w.retry_quote(
        WithdrawAmount::Credits { credits: 2 * DASH },
        &theirs,
        Some("move-1-0"),
    ));
    not_off(w.retry_quote(WithdrawAmount::All, &theirs, Some("move-1-0")));
    not_off(w.retry_quote(one, &theirs, Some("move-2-1")));
    assert!(w.net.sent().is_empty());
}

/// A hold that settles in the move's own read (its nonce taken since): on
/// mainnet the quote and the move are not the flag's refusal.
#[test]
fn a_hold_that_settles_during_the_read_passes_the_flag_on_mainnet() {
    let w = World::mainnet();
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let address = bech32m(&a, Network::Mainnet);
    w.seed(&held(
        "move-1-0",
        MoveKind::ToCore,
        (&address, 1, 3 * DASH, 3 * DASH),
        &w.to.clone(),
    ));
    // Another device took the record's nonce: the read shows it.
    w.net.take_nonce(a);
    not_off(w.quote(WithdrawAmount::All));
    not_off(w.move_all(&w.f.grant(3 * DASH)));
}

#[test]
fn an_exit_whose_inputs_differ_from_the_held_record_passes_the_flag_on_mainnet() {
    let w = World::mainnet();
    let (a, b) = (w.address(0), w.address(1));
    w.net.fund(a, 3 * DASH);
    let mut top_up = held(
        "move-1-0",
        MoveKind::ToIdentity,
        (&bech32m(&a, Network::Mainnet), 1, 2 * DASH, 3 * DASH),
        &identity_b58(),
    );
    top_up.inputs.push(MoveInput {
        address: bech32m(&b, Network::Mainnet),
        nonce: 1,
        credits: DASH,
        before: DASH,
        fee_source: false,
        unseen: 0,
    });
    top_up.expected_duffs = 0;
    w.seed(&top_up);
    not_off(w.move_all(&w.f.grant(3 * DASH)));
}

#[test]
fn a_smaller_exit_on_part_of_the_held_inputs_passes_the_flag_on_mainnet() {
    let w = World::mainnet();
    let (a, b) = (w.address(0), w.address(1));
    w.net.fund(a, 3 * DASH);
    w.net.fund(b, 3 * DASH);
    let mut moved = held(
        "move-1-0",
        MoveKind::ToCore,
        (&bech32m(&a, Network::Mainnet), 1, 3 * DASH, 3 * DASH),
        &w.to.clone(),
    );
    moved.inputs.push(MoveInput {
        address: bech32m(&b, Network::Mainnet),
        nonce: 1,
        credits: 3 * DASH,
        before: 3 * DASH,
        fee_source: false,
        unseen: 0,
    });
    w.seed(&moved);
    not_off(w.move_to(
        WithdrawAmount::Credits { credits: DASH },
        &w.to.clone(),
        &w.f.grant(6 * DASH),
    ));
}

#[test]
fn a_held_moves_quote_takes_what_its_exit_signs() {
    for network in [DashNetwork::Testnet, DashNetwork::Mainnet] {
        let w = World::on(network.clone());
        let (a, b) = (w.address(0), w.address(1));
        w.net.fund(a, 3 * DASH);
        w.net.fund(b, 9 * DASH);
        w.seed(&held(
            "move-1-0",
            MoveKind::ToCore,
            (&bech32m(&a, w.network()), 1, 3 * DASH, 3 * DASH),
            &w.to.clone(),
        ));
        let quote = w.quote(WithdrawAmount::All).unwrap();
        let exit = w.move_all(&w.f.grant(quote.credits)).unwrap();
        assert_eq!(exit.state, PlatformActivityState::Done, "{network:?}");
        let sent = w.net.sent();
        assert_eq!(sent.len(), 1, "{network:?}");
        assert_eq!(sent[0].keys().collect::<Vec<_>>(), vec![&a], "{network:?}");
        let exit = (w.moves().into_iter()).find(|m| m.id == exit.id).unwrap();
        let signed: u64 = sent[0].values().map(|(_, credits)| *credits).sum();
        assert_eq!(
            (quote.credits, exit.credits),
            (3 * DASH, 3 * DASH),
            "{network:?}: Confirm showed what was signed"
        );
        assert!(signed <= quote.credits, "{network:?}");
    }
}

impl World {
    /// A held top-up's exit as the host confirms it: its quote's
    /// `exit_of`, at the quote's planned withdrawal.
    fn named_exit(
        &self,
        q: &MoveToCoreQuote,
        grant: &str,
    ) -> Result<MoveToCoreOutcome, CreditsError> {
        let (to, exit_of, grant) = (q.to.clone(), q.exit_of.clone(), grant.to_owned());
        let amount = WithdrawAmount::Credits {
            credits: q.credits - q.fee_credits,
        };
        self.call(move |net, s, w, id| async move {
            move_to_core(
                &*net,
                &s,
                &w,
                id,
                (
                    amount,
                    (to.as_str(), crate::platform::MovePurpose::Own),
                    exit_of.as_deref(),
                ),
                &grant,
            )
            .await
        })
    }
}

/// A held top-up's exit named by its quote: on mainnet each way it no
/// longer stands (the top-up settled since the quote, the plan is not at
/// its nonces, another record holds beside it) is not the flag's refusal.
#[test]
fn a_named_top_up_exit_that_no_longer_stands_passes_the_flag_on_mainnet() {
    let setup = || {
        let w = World::mainnet();
        let a = w.address(0);
        w.net.fund(a, 3 * DASH);
        let address = bech32m(&a, Network::Mainnet);
        let top_up = held(
            "move-1-0",
            MoveKind::ToIdentity,
            (&address, 1, 3 * DASH, 3 * DASH),
            "identity",
        );
        w.seed(&top_up);
        let q = w.quote(WithdrawAmount::All).unwrap();
        assert_eq!(q.exit_of.as_deref(), Some("move-1-0"));
        (w, top_up, q)
    };
    let named = |w: &World, q: &MoveToCoreQuote| not_off(w.named_exit(q, &w.f.grant(q.credits)));

    let (w, mut top_up, q) = setup();
    (top_up.state, top_up.can_land) = (PlatformActivityState::Done, false);
    w.seed(&top_up);
    named(&w, &q);

    let (w, mut top_up, q) = setup();
    top_up.inputs[0].nonce = 3;
    w.seed(&top_up);
    named(&w, &q);

    let (w, _, q) = setup();
    let b = w.address(1);
    w.net.fund(b, DASH);
    let other = held(
        "move-2-0",
        MoveKind::ToCore,
        (&bech32m(&b, Network::Mainnet), 1, DASH, DASH),
        &w.to.clone(),
    );
    w.seed(&other);
    named(&w, &q);

    let (w, mut top_up, q) = setup();
    (top_up.state, top_up.can_land) = (PlatformActivityState::Done, false);
    w.seed(&top_up);
    let b = w.address(1);
    w.net.fund(b, DASH);
    w.seed(&held(
        "move-2-0",
        MoveKind::ToCore,
        (&bech32m(&b, Network::Mainnet), 1, DASH, DASH),
        &w.to.clone(),
    ));
    named(&w, &q);
}
