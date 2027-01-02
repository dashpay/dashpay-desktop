//! The futures of the engine's calls stay small. A debug build gives every
//! future a caller awaits its own room on the stack of the thread that polls
//! it, so a test awaiting many calls from one block needs the sum of them:
//! `mn_masternodes_contract`'s refusal test overflowed Windows' 2 MiB test
//! thread when they held their whole body. `on_runtime` and the bounded reads
//! box what they run (and `interactive` the reads a screen waits on), so each
//! call's future holds a pointer instead.

use std::sync::Arc;

use dw_engine::governance::ProposalDraft;
use dw_engine::masternodes::*;
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, SessionOptions, WalletId,
};
use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use zeroize::Zeroizing;

struct NoSink;
impl EventSink for NoSink {
    fn emit(&self, _: EngineEvent) {}
}

/// The most any call below may take, in a debug build.
const MAX_FUTURE: usize = 2048;

#[test]
fn the_engine_calls_futures_stay_small() {
    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NoSink),
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    let wallet = WalletId([1; 32]);
    let mn = session.masternodes();
    let gov = session.governance();
    let dp = session.dashpay(wallet);
    let req = || RegistrationRequest {
        kind: MasternodeType::Regular,
        collateral: CollateralChoice::FundNew,
        service: "1.2.3.4".into(),
        operator: OperatorChoice::NextUnused,
        operator_reward: 0,
        owner_index: None,
        voting: VotingChoice::NextUnused,
        payout: PayoutChoice::NewAddress,
        evonode: None,
    };
    let draft = || ProposalDraft {
        name: "n".into(),
        url: "u".into(),
        payment_address: "a".into(),
        payment_amount: 1,
        payment_count: 1,
        first_superblock_height: 1,
        coins: vec![],
    };
    let mut big = Vec::new();
    macro_rules! z {
        ($name:expr, $e:expr) => {{
            let size = std::mem::size_of_val(&$e);
            eprintln!("{size:>8} {}", $name);
            if size > MAX_FUTURE {
                big.push(($name, size));
            }
        }};
    }
    z!(
        "Masternodes::preview_registration",
        mn.preview_registration(wallet, req())
    );
    z!(
        "Masternodes::register",
        mn.register(wallet, req(), "g".into())
    );
    z!(
        "Masternodes::prepare_external_registration",
        mn.prepare_external_registration(wallet, req())
    );
    z!("Masternodes::list", mn.list(wallet));
    z!(
        "Governance::preview_proposal",
        gov.preview_proposal(wallet, draft())
    );
    z!(
        "DashPay::marketplace_name_state",
        dp.marketplace_name_state("n".into())
    );
    z!("DashPay::find_identity", dp.find_identity("q".into()));
    z!(
        "DashPay::platform_receive_address",
        dp.platform_receive_address()
    );
    z!(
        "DashPay::token_balances",
        dp.token_balances(Some("i".into()))
    );
    z!(
        "DashPay::token_history",
        dp.token_history("i".into(), "t".into())
    );
    z!("DashPay::add_token", dp.add_token("t".into(), "a".into()));
    z!(
        "DashPay::shielded_token_quote",
        dp.shielded_token_quote("t".into(), 1, "r".into())
    );
    z!(
        "DashPay::shielded_token_transfer",
        dp.shielded_token_transfer("t".into(), 1, "r".into(), "g".into())
    );
    z!(
        "DashPay::token_transfer",
        dp.token_transfer("i".into(), "t".into(), 1, "r".into(), None, "g".into())
    );
    z!(
        "DashPay::name_availability",
        dp.name_availability("n".into())
    );
    z!("DashPay::search_users", dp.search_users("a".into(), 5));
    z!("DashPay::resolve_user", dp.resolve_user("a".into()));
    z!("DashPay::refresh_identity", dp.refresh_identity("i".into()));
    z!("DashPay::refresh_balance", dp.refresh_balance("i".into()));
    z!("DashPay::tip_addresses", dp.tip_addresses("i".into(), None));
    z!(
        "DashPay::unowned_tip_addresses",
        dp.unowned_tip_addresses("i".into())
    );
    z!(
        "DashPay::platform_send_quote",
        dp.platform_send_quote("a".into(), dw_engine::platform::WithdrawAmount::All, None)
    );
    z!(
        "DashPay::contact_pay_quote",
        dp.contact_pay_quote(
            "i".into(),
            "c".into(),
            1,
            dw_engine::platform::PaymentSource::Platform
        )
    );
    z!(
        "NetworkSession::import_wallet",
        session.import_wallet(
            Zeroizing::new(vec![]),
            Zeroizing::new(vec![]),
            Default::default()
        )
    );
    z!(
        "NetworkSession::import_generated_wallet",
        session.import_generated_wallet(
            Zeroizing::new(vec![]),
            Zeroizing::new(vec![]),
            Default::default()
        )
    );
    assert!(big.is_empty(), "futures over {MAX_FUTURE} bytes: {big:?}");
}
