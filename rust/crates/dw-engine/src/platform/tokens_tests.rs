//! `tokens.rs` against a scripted [`TokenNet`]: the watch list, proved
//! balances, a token's configuration and decimals, and the history.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpp::data_contract::associated_token::token_configuration::TokenConfiguration;
use dpp::data_contract::associated_token::token_configuration::v0::TokenConfigurationV0;
use dpp::data_contract::associated_token::token_configuration_convention::TokenConfigurationConvention;
use dpp::data_contract::associated_token::token_configuration_convention::v0::TokenConfigurationConventionV0;
use dpp::data_contract::associated_token::token_configuration_localization::TokenConfigurationLocalization;
use dpp::data_contract::associated_token::token_configuration_localization::v0::TokenConfigurationLocalizationV0;
use dpp::data_contract::associated_token::token_keeps_history_rules::TokenKeepsHistoryRules;
use dpp::data_contract::associated_token::token_keeps_history_rules::v0::TokenKeepsHistoryRulesV0;
use dpp::prelude::Identifier;
use dpp::tokens::calculate_token_id;

use super::dashpay::DashPay;
use super::errors::PlatformError;
use super::registration_flow::b58;
use super::runtime::guard;
use super::tokens::{
    ADDED_PREFIX, MAX_TOKEN_TRANSFERS, TokenDirection, TokenSource, TokenUnreadable, balances,
    cap_refused, history, resolve, transfer_plan, transfer_receipt, watch_list,
};
use super::tokens_net::{RawTransfer, TokenConfig, TokenNet, config_of};
use crate::{Engine, NetworkSession, WalletId};

fn id(n: u8) -> Identifier {
    Identifier::new([n; 32])
}

fn token_of(contract: Identifier, position: u16) -> Identifier {
    Identifier::new(calculate_token_id(contract.as_bytes(), position))
}

fn config(decimals: u8, kept: bool) -> TokenConfig {
    TokenConfig {
        singular: "Gem".into(),
        plural: "Gems".into(),
        decimals,
        keeps_transfer_history: kept,
        has_shielded_pool: false,
        transferable: true,
    }
}

#[derive(Default)]
pub(crate) struct FakeNet {
    infos: BTreeMap<Identifier, (Identifier, u16)>,
    configs: BTreeMap<(Identifier, u16), TokenConfig>,
    balances: BTreeMap<Identifier, Option<u64>>,
    transfers: Vec<RawTransfer>,
    unavailable: bool,
    /// Tokens whose contract-info answer fails proof verification.
    bad_proofs: Vec<Identifier>,
    asked_balances: Mutex<Vec<Vec<Identifier>>>,
    asked_transfers: Mutex<Vec<bool>>,
    /// Contract-info reads never answer.
    stalled: bool,
    /// Each contract-info read first blocks its thread this long, as a
    /// proof's wait for SPV to verify its quorum does (`trust.rs`).
    blocks: Option<Duration>,
    /// Each contract-info read first waits for a permit here.
    gate: Option<Arc<tokio::sync::Semaphore>>,
    /// Contract-info reads begun.
    asked_infos: AtomicUsize,
}

impl FakeNet {
    fn with_token(mut self, contract: Identifier, position: u16, cfg: TokenConfig) -> Self {
        self.infos
            .insert(token_of(contract, position), (contract, position));
        self.configs.insert((contract, position), cfg);
        self
    }
}

impl TokenNet for FakeNet {
    async fn contract_info(
        &self,
        token: Identifier,
    ) -> Result<Option<(Identifier, u16)>, PlatformError> {
        self.asked_infos.fetch_add(1, Ordering::SeqCst);
        if self.stalled {
            std::future::pending::<()>().await;
        }
        if let Some(blocks) = self.blocks {
            std::thread::sleep(blocks);
        }
        if let Some(gate) = &self.gate {
            gate.acquire().await.unwrap().forget();
        }
        if self.unavailable {
            return Err(PlatformError::Unavailable);
        }
        if self.bad_proofs.contains(&token) {
            return Err(PlatformError::ProofInvalid);
        }
        Ok(self.infos.get(&token).copied())
    }

    async fn token_config(
        &self,
        contract: Identifier,
        position: u16,
    ) -> Result<Option<TokenConfig>, PlatformError> {
        Ok(self.configs.get(&(contract, position)).cloned())
    }

    async fn balances(
        &self,
        _identity: Identifier,
        tokens: Vec<Identifier>,
    ) -> Result<BTreeMap<Identifier, Option<u64>>, PlatformError> {
        self.asked_balances.lock().unwrap().push(tokens.clone());
        Ok(tokens
            .iter()
            .filter_map(|t| self.balances.get(t).map(|b| (*t, *b)))
            .collect())
    }

    async fn transfers(
        &self,
        token: Identifier,
        identity: Identifier,
        incoming: bool,
        limit: u32,
    ) -> Result<Vec<RawTransfer>, PlatformError> {
        let _ = token;
        self.asked_transfers.lock().unwrap().push(incoming);
        let mut out: Vec<RawTransfer> = (self.transfers.iter())
            .filter(|t| {
                if incoming {
                    t.recipient == identity
                } else {
                    t.sender == identity
                }
            })
            .cloned()
            .collect();
        out.sort_by_key(|t| std::cmp::Reverse(t.created_at_ms));
        out.truncate(limit as usize);
        Ok(out)
    }
}

fn transfer(
    doc: u8,
    sender: Identifier,
    recipient: Identifier,
    amount: u64,
    at: u64,
) -> RawTransfer {
    RawTransfer {
        document: id(doc),
        sender,
        recipient,
        amount,
        created_at_ms: Some(at),
        public_note: None,
    }
}

#[test]
fn watch_list_puts_defaults_first_then_added_by_time_without_repeats() {
    let (a, b, c) = (id(1), id(2), id(3));
    let rows = vec![
        (format!("{ADDED_PREFIX}{}", b58(&c)), "200".to_owned()),
        (format!("{ADDED_PREFIX}{}", b58(&b)), "100".to_owned()),
        (format!("{ADDED_PREFIX}{}", b58(&a)), "50".to_owned()),
        (format!("{ADDED_PREFIX}not-base58!"), "10".to_owned()),
    ];
    let list = watch_list(&[&b58(&a)], &rows);
    assert_eq!(
        list,
        vec![
            (a, TokenSource::Default),
            (b, TokenSource::Added),
            (c, TokenSource::Added),
        ]
    );
    assert!(watch_list(&[], &[]).is_empty());
}

#[tokio::test]
async fn transfer_requires_a_listed_token_and_a_proved_sufficient_balance() {
    let contract = id(3);
    let token = token_of(contract, 1);
    let list = [(token, TokenSource::Added)];
    let mut net = FakeNet::default().with_token(contract, 1, config(8, true));
    let sender = id(4);
    assert!(transfer_plan(&net, &[], token, sender, 1).await.is_err());
    assert!(net.asked_balances.lock().unwrap().is_empty());
    assert_eq!(
        transfer_plan(&net, &list, token, sender, 1).await,
        Err(PlatformError::ProofInvalid)
    );
    net.balances.insert(token, None);
    assert!(transfer_plan(&net, &list, token, sender, 1).await.is_err());
    net.balances.insert(token, Some(5));
    for amount in [0, 6] {
        assert!(
            transfer_plan(&net, &list, token, sender, amount)
                .await
                .is_err()
        );
    }
    let plan = transfer_plan(&net, &list, token, sender, 5).await.unwrap();
    assert_eq!((plan.contract_id, plan.position), (b58(&contract), 1));
    net.bad_proofs.push(token);
    assert_eq!(
        transfer_plan(&net, &list, token, sender, 5).await,
        Err(PlatformError::ProofInvalid)
    );
}

#[test]
fn only_a_transfer_document_matching_the_payment_confirms_it() {
    use dash_sdk::platform::tokens::transitions::TransferResult;
    use dpp::document::{Document, DocumentV0};
    use dpp::platform_value::Value;

    let (token, sender, recipient) = (id(1), id(2), id(3));
    let receipt = TransferResult::HistoricalDocument(Document::V0(DocumentV0 {
        id: id(4),
        owner_id: sender,
        properties: BTreeMap::from([
            ("tokenId".into(), Value::Identifier(token.to_buffer())),
            (
                "toIdentityId".into(),
                Value::Identifier(recipient.to_buffer()),
            ),
            ("amount".into(), Value::U64(10)),
        ]),
        ..Default::default()
    }));
    assert_eq!(
        transfer_receipt(&receipt, token, sender, recipient, 10),
        Some(b58(&id(4)))
    );
    assert_eq!(
        transfer_receipt(&receipt, id(5), sender, recipient, 10),
        None
    );
    assert_eq!(
        transfer_receipt(&receipt, token, id(5), recipient, 10),
        None
    );
    assert_eq!(transfer_receipt(&receipt, token, sender, id(5), 10), None);
    assert_eq!(
        transfer_receipt(&receipt, token, sender, recipient, 11),
        None
    );
    let snapshot = TransferResult::IdentitiesBalances(BTreeMap::from([(recipient, 10)]));
    assert_eq!(
        transfer_receipt(&snapshot, token, sender, recipient, 10),
        None
    );
}

#[tokio::test]
async fn resolve_reads_the_contract_and_carries_its_decimals() {
    let contract = id(7);
    let net = FakeNet::default().with_token(contract, 2, config(8, true));
    let token = token_of(contract, 2);
    let info = resolve(&net, token, TokenSource::Added).await.unwrap();
    assert_eq!(info.token_id, b58(&token));
    assert_eq!(info.contract_id, b58(&contract));
    assert_eq!(info.position, 2);
    assert_eq!(
        (info.name.as_str(), info.plural_name.as_str()),
        ("Gem", "Gems")
    );
    assert_eq!(info.decimals, 8);
    assert!(info.keeps_transfer_history);
    assert_eq!(info.source, TokenSource::Added);
}

#[tokio::test]
async fn resolve_refuses_an_unknown_token_and_a_position_that_does_not_derive_it() {
    let net = FakeNet::default();
    let err = resolve(&net, id(9), TokenSource::Added).await.unwrap_err();
    assert_eq!(err.code(), "invalid_argument");

    let mut net = FakeNet::default().with_token(id(7), 0, config(0, false));
    let wrong = id(9);
    net.infos.insert(wrong, (id(7), 0));
    let err = resolve(&net, wrong, TokenSource::Added).await.unwrap_err();
    assert_eq!(err.code(), PlatformError::ProofInvalid.code());

    let mut net = FakeNet::default().with_token(id(7), 0, config(0, false));
    net.configs.clear();
    let err = (resolve(&net, token_of(id(7), 0), TokenSource::Added).await).unwrap_err();
    assert_eq!(err.code(), "invalid_argument");
}

#[tokio::test]
async fn balances_are_proved_answers_absence_zero_and_unanswered_none() {
    let (c1, c2, c3) = (id(1), id(2), id(3));
    let (t1, t2, t3) = (token_of(c1, 0), token_of(c2, 0), token_of(c3, 1));
    let mut net = FakeNet::default()
        .with_token(c1, 0, config(2, true))
        .with_token(c2, 0, config(0, false))
        .with_token(c3, 1, config(18, true));
    net.balances.insert(t1, Some(12_345));
    net.balances.insert(t2, None);
    let list = vec![
        (t1, TokenSource::Default),
        (t2, TokenSource::Added),
        (t3, TokenSource::Added),
    ];
    let rows = balances(&net, Some(id(50)), &list).await.unwrap();
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.token_id.clone(),
                r.balance,
                r.token.as_ref().map(|t| t.decimals),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (b58(&t1), Some(12_345), Some(2)),
            (b58(&t2), Some(0), Some(0)),
            (b58(&t3), None, Some(18)),
        ]
    );
    assert_eq!(*net.asked_balances.lock().unwrap(), vec![vec![t1, t2, t3]]);
}

#[tokio::test]
async fn a_token_platform_refuses_is_an_unreadable_row_and_asked_no_balance() {
    let (c1, c2) = (id(1), id(2));
    let (t1, missing) = (token_of(c1, 0), id(9));
    let mut net = FakeNet::default()
        .with_token(c1, 0, config(2, true))
        .with_token(c2, 3, config(0, false));
    let (mismatched, unverified) = (id(8), id(7));
    net.infos.insert(mismatched, (c2, 3));
    net.bad_proofs.push(unverified);
    net.balances.insert(t1, Some(7));
    let list = vec![
        (missing, TokenSource::Added),
        (t1, TokenSource::Default),
        (mismatched, TokenSource::Added),
        (unverified, TokenSource::Added),
    ];
    let rows = balances(&net, Some(id(50)), &list).await.unwrap();
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            let read = r.token.is_some();
            (r.token_id.clone(), r.source, read, r.unreadable, r.balance)
        })
        .collect();
    let (not_found, bad) = (
        Some(TokenUnreadable::NotFound),
        Some(TokenUnreadable::Unverified),
    );
    assert_eq!(
        got,
        vec![
            (b58(&missing), TokenSource::Added, false, not_found, None),
            (b58(&t1), TokenSource::Default, true, None, Some(7)),
            (b58(&mismatched), TokenSource::Added, false, bad, None),
            (b58(&unverified), TokenSource::Added, false, bad, None),
        ]
    );
    assert_eq!(*net.asked_balances.lock().unwrap(), vec![vec![t1]]);

    let only_missing = balances(&net, Some(id(50)), &[(missing, TokenSource::Added)]).await;
    assert_eq!(only_missing.unwrap()[0].token, None);
    assert_eq!(net.asked_balances.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn balances_of_an_empty_list_ask_nothing_and_a_failed_read_fails() {
    let net = FakeNet::default();
    assert!(balances(&net, Some(id(50)), &[]).await.unwrap().is_empty());
    assert!(net.asked_balances.lock().unwrap().is_empty());

    let net = FakeNet {
        unavailable: true,
        ..FakeNet::default()
    };
    let err = (balances(&net, Some(id(50)), &[(id(1), TokenSource::Added)]).await).unwrap_err();
    assert_eq!(err.code(), PlatformError::Unavailable.code());
}

#[tokio::test]
async fn history_of_a_token_without_kept_transfers_asks_for_none() {
    let net = FakeNet::default().with_token(id(4), 0, config(0, false));
    let h = history(&net, id(50), token_of(id(4), 0), TokenSource::Added)
        .await
        .unwrap();
    assert!(!h.kept);
    assert!(h.transfers.is_empty());
    assert!(net.asked_transfers.lock().unwrap().is_empty());
}

#[tokio::test]
async fn history_merges_both_ways_newest_first_with_a_self_transfer_once() {
    let (me, them, other) = (id(50), id(60), id(70));
    let mut net = FakeNet::default().with_token(id(4), 0, config(2, true));
    net.transfers = vec![
        transfer(1, them, me, 500, 1_000),
        transfer(2, me, them, 125, 3_000),
        transfer(3, me, me, 1, 2_000),
        transfer(4, them, other, 9, 4_000),
    ];
    let h = history(&net, me, token_of(id(4), 0), TokenSource::Default)
        .await
        .unwrap();
    assert!(h.kept);
    let got: Vec<_> = h
        .transfers
        .iter()
        .map(|t| (t.id.clone(), t.direction, t.counterparty.clone(), t.amount))
        .collect();
    assert_eq!(
        got,
        vec![
            (b58(&id(2)), TokenDirection::Sent, b58(&them), 125),
            (b58(&id(3)), TokenDirection::Sent, b58(&me), 1),
            (b58(&id(1)), TokenDirection::Received, b58(&them), 500),
        ]
    );
    assert_eq!(*net.asked_transfers.lock().unwrap(), vec![false, true]);
}

#[tokio::test]
async fn history_keeps_at_most_the_newest_transfers() {
    let (me, them) = (id(50), id(60));
    let mut net = FakeNet::default().with_token(id(4), 0, config(0, true));
    net.transfers = (0..(MAX_TOKEN_TRANSFERS as u64 * 2))
        .map(|i| {
            let mut t = transfer(0, them, me, i, i);
            t.document = Identifier::new({
                let mut b = [0u8; 32];
                b[..8].copy_from_slice(&i.to_be_bytes());
                b
            });
            t
        })
        .collect();
    let h = history(&net, me, token_of(id(4), 0), TokenSource::Added)
        .await
        .unwrap();
    assert_eq!(h.transfers.len(), MAX_TOKEN_TRANSFERS);
    assert_eq!(
        h.transfers.first().unwrap().amount,
        MAX_TOKEN_TRANSFERS as u64 * 2 - 1
    );
}

fn localized(pairs: &[(&str, &str, &str)], decimals: u8, kept: bool) -> TokenConfiguration {
    let mut v0 = TokenConfigurationV0::default_most_restrictive();
    v0.conventions = TokenConfigurationConvention::V0(TokenConfigurationConventionV0 {
        localizations: pairs
            .iter()
            .map(|(code, singular, plural)| {
                (
                    (*code).to_owned(),
                    TokenConfigurationLocalization::V0(TokenConfigurationLocalizationV0 {
                        should_capitalize: true,
                        singular_form: (*singular).to_owned(),
                        plural_form: (*plural).to_owned(),
                    }),
                )
            })
            .collect(),
        decimals,
    });
    v0.keeps_history = TokenKeepsHistoryRules::V0(
        TokenKeepsHistoryRulesV0::default_for_keeping_all_history(kept),
    );
    TokenConfiguration::V0(v0)
}

#[test]
fn config_of_prefers_english_then_any_name_then_none() {
    let both = localized(
        &[("de", "Edelstein", "Edelsteine"), ("en", "Gem", "Gems")],
        8,
        true,
    );
    assert_eq!(config_of(&both), config(8, true));

    let german = config_of(&localized(&[("de", "Edelstein", "Edelsteine")], 0, false));
    assert_eq!(
        (german.singular.as_str(), german.plural.as_str()),
        ("Edelstein", "Edelsteine")
    );
    assert!(!german.keeps_transfer_history);

    let quoted = config_of(&localized(&[("en", "a\"b", "Gems")], 0, false));
    assert_eq!(
        (quoted.singular.as_str(), quoted.plural.as_str()),
        ("", "Gems")
    );

    let bare = config_of(&localized(&[], 16, false));
    assert_eq!((bare.singular.as_str(), bare.decimals), ("", 16));
}

#[test]
fn the_cap_refusal_keeps_the_words_the_add_sheet_looks_for() {
    let refused = cap_refused();
    assert_eq!(refused.code(), "invalid_argument");
    assert!(refused.to_string().contains("at most 50"), "{refused}");
}

/// A session whose token reads ask `net`, with `budget` for each.
struct Adds {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    dp: Arc<DashPay>,
    net: Arc<FakeNet>,
}

impl Adds {
    fn new(net: FakeNet, budget: Duration) -> Self {
        let dir = dw_testutil::private_tempdir();
        let events = Arc::new(super::journal_tests::Recorder::default());
        let engine = super::journal_tests::engine(dir.path(), events as Arc<dyn crate::EventSink>);
        let (session, wallet) = super::journal_tests::session(&engine, false);
        let net = Arc::new(net);
        *guard(&session.platform.token_adds.net) = Some(Arc::clone(&net));
        *guard(&session.platform.read_budget) = Some(budget);
        let dp = session.dashpay(wallet);
        Self {
            _dir: dir,
            engine,
            session,
            wallet,
            dp,
            net,
        }
    }

    /// The add, failed if it has not ended within a minute.
    fn add(&self, token: Identifier) -> Result<super::tokens::TokenInfo, PlatformError> {
        self.add_as(token, "add")
    }

    /// The add of id `add`.
    fn add_as(
        &self,
        token: Identifier,
        add: &str,
    ) -> Result<super::tokens::TokenInfo, PlatformError> {
        let (dp, add) = (Arc::clone(&self.dp), add.to_owned());
        self.engine
            .block_on(async move {
                tokio::time::timeout(Duration::from_secs(60), dp.add_token(b58(&token), add)).await
            })
            .expect("the add never ended")
    }

    fn cancel(&self, token: Identifier) {
        self.cancel_as(token, "add");
    }

    fn cancel_as(&self, token: Identifier, add: &str) {
        self.engine
            .block_on(self.dp.cancel_add_token(b58(&token), add.to_owned()))
            .unwrap();
    }

    /// Holds the next add's write once it is claimed.
    fn hold_write(&self) -> Arc<crate::coins::TestPause> {
        let pause = Arc::new(crate::coins::TestPause::default());
        *guard(&self.session.platform.token_adds.hold_write) = Some(Arc::clone(&pause));
        pause
    }

    /// Holds the next add once its write is noted.
    fn hold_wrote(&self) -> Arc<crate::coins::TestPause> {
        let pause = Arc::new(crate::coins::TestPause::default());
        *guard(&self.session.platform.token_adds.hold_wrote) = Some(Arc::clone(&pause));
        pause
    }

    /// Until `n` adds are in flight.
    fn wait_in_flight(&self, n: usize) {
        let t = Instant::now();
        while self.session.platform.token_adds.in_flight() != n {
            assert!(
                t.elapsed() < Duration::from_secs(30),
                "adds in flight never {n}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The tokens the user added, as stored.
    fn stored(&self) -> Vec<String> {
        let scope = self.wallet.to_string();
        self.engine
            .block_on(
                (self.session).appdb_op(move |db| db.settings_with_prefix(&scope, ADDED_PREFIX)),
            )
            .unwrap()
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    }

    fn wait_for_infos(&self, n: usize) {
        let t = Instant::now();
        while self.net.asked_infos.load(Ordering::SeqCst) < n {
            assert!(
                t.elapsed() < Duration::from_secs(30),
                "the check never asked"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn gem() -> (Identifier, FakeNet) {
    let contract = id(40);
    let net = FakeNet::default().with_token(contract, 0, config(2, false));
    (token_of(contract, 0), net)
}

/// The owner's iPhone: Platform's answer never came, and "Checking…" never
/// ended. The add ends at the budget with `platform.timeout`, adding nothing.
#[test]
fn a_token_add_whose_check_never_answers_ends_at_the_budget_and_adds_nothing() {
    let (token, net) = gem();
    let t = Adds::new(
        FakeNet {
            stalled: true,
            ..net
        },
        Duration::from_millis(300),
    );
    let started = Instant::now();
    assert_eq!(t.add(token), Err(PlatformError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(t.stored().is_empty());
}

/// A proof waiting for SPV to verify its quorum blocks the worker it runs
/// on (`trust.rs` `wait_for_verified`): the budget still ends the add on
/// time, and the answer that comes later adds nothing.
#[test]
fn a_token_add_whose_proof_blocks_its_worker_still_ends_at_the_budget() {
    let (token, net) = gem();
    let t = Adds::new(
        FakeNet {
            blocks: Some(Duration::from_secs(3)),
            ..net
        },
        Duration::from_millis(300),
    );
    let started = Instant::now();
    assert_eq!(t.add(token), Err(PlatformError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(t.stored().is_empty());
}

/// A list or a history makes more rounds of reads than an add: each round
/// has the budget.
#[test]
fn a_token_read_has_the_budget_for_each_of_its_rounds() {
    let (_, net) = gem();
    let t = Adds::new(net, Duration::from_millis(300));
    let dp = Arc::clone(&t.dp);
    let started = Instant::now();
    let read = t.engine.block_on(async move {
        (dp.token_read(3, |_, _, _| async {
            std::future::pending::<Result<(), PlatformError>>().await
        }))
        .await
    });
    assert_eq!(read, Err(PlatformError::Timeout));
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(900), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn a_token_add_of_an_id_platform_does_not_know_is_no_token() {
    let (_, net) = gem();
    let t = Adds::new(net, Duration::from_secs(30));
    let refused = t.add(id(77)).unwrap_err();
    assert_eq!(refused.code(), "invalid_argument");
    assert!(refused.to_string().contains("no token"), "{refused}");
    assert!(t.stored().is_empty());
}

/// The user leaves the add sheet while it checks: the cancel drops the add,
/// which writes nothing when Platform answers; a later add is unaffected.
#[test]
fn a_token_add_cancelled_while_it_checks_adds_nothing() {
    let (token, net) = gem();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let t = Adds::new(
        FakeNet {
            gate: Some(Arc::clone(&gate)),
            ..net
        },
        Duration::from_secs(30),
    );
    std::thread::scope(|s| {
        let adding = s.spawn(|| t.add(token));
        t.wait_for_infos(1);
        t.cancel(token);
        gate.add_permits(1);
        assert_eq!(adding.join().unwrap(), Err(PlatformError::Cancelled));
    });
    assert!(t.stored().is_empty());

    gate.add_permits(1);
    assert_eq!(t.add(token).unwrap().token_id, b58(&token));
    assert_eq!(t.stored(), vec![format!("{ADDED_PREFIX}{}", b58(&token))]);
}

/// A cancel while the check's proof blocks its worker cannot stop the read:
/// the add finds itself cancelled before it writes.
#[test]
fn a_token_add_cancelled_while_its_proof_blocks_is_dropped_before_the_write() {
    let (token, net) = gem();
    let t = Adds::new(
        FakeNet {
            blocks: Some(Duration::from_millis(800)),
            ..net
        },
        Duration::from_secs(30),
    );
    std::thread::scope(|s| {
        let adding = s.spawn(|| t.add(token));
        t.wait_for_infos(1);
        t.cancel(token);
        assert_eq!(adding.join().unwrap(), Err(PlatformError::Cancelled));
    });
    assert!(t.stored().is_empty());
}

/// Leaving the sheet of an add whose token the list already holds (a list
/// read before it was added) keeps the token: a cancel deletes nothing the
/// add did not write.
#[test]
fn a_cancelled_add_of_a_listed_token_keeps_it() {
    let (token, net) = gem();
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let t = Adds::new(
        FakeNet {
            gate: Some(Arc::clone(&gate)),
            ..net
        },
        Duration::from_secs(30),
    );
    t.add(token).unwrap();
    let stored = t.stored();
    assert_eq!(stored.len(), 1);
    std::thread::scope(|s| {
        let adding = s.spawn(|| t.add(token));
        t.wait_for_infos(2);
        t.cancel(token);
        assert_eq!(adding.join().unwrap(), Err(PlatformError::Cancelled));
    });
    assert_eq!(t.stored(), stored);
}

/// Another window's add finds the token listed, by an add still in flight
/// that is then cancelled: the cancel's delete leaves the row the other
/// window was told is there.
#[test]
fn a_cancelled_adds_delete_leaves_the_row_another_add_found_listed() {
    let (token, net) = gem();
    let t = Adds::new(net, Duration::from_secs(30));
    let pause = t.hold_wrote();
    struct Release<'a>(&'a crate::coins::TestPause);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            self.0.release.notify_one();
        }
    }
    std::thread::scope(|s| {
        let a = s.spawn(|| t.add_as(token, "a"));
        let release = Release(&pause);
        assert!(
            pause.wait_reached(Duration::from_secs(30)),
            "the add never wrote"
        );
        let cancel = s.spawn(|| t.cancel_as(token, "a"));
        t.wait_in_flight(0);
        let b = s.spawn(|| t.add_as(token, "b"));
        t.wait_for_infos(2);
        drop(release);
        cancel.join().unwrap();
        assert_eq!(a.join().unwrap(), Err(PlatformError::Cancelled));
        assert!(b.join().unwrap().is_ok(), "the other add answers listed");
    });
    assert_eq!(t.stored().len(), 1, "the row it answered with stays");
}

#[test]
fn a_cancel_deletes_only_what_its_add_created_and_no_add_wrote_since() {
    let adds = super::tokens::TokenAdds::default();
    let (wallet, token) = (WalletId([1; 32]), id(9));
    let pair = || crate::bounded_read::read_handles().0;
    let checking = adds.begin(wallet, token, "a".into(), pair());
    assert_eq!(adds.cancel(wallet, token, "a"), None, "nothing written yet");
    assert!(!adds.claim_write(checking.ticket));

    let writing = adds.begin(wallet, token, "b".into(), pair());
    let other = adds.begin(wallet, token, "c".into(), pair());
    assert!(adds.claim_write(writing.ticket));
    assert_eq!(adds.cancel(wallet, id(8), "b"), None, "another token");
    assert_eq!(adds.cancel(wallet, token, "x"), None, "another add");
    adds.wrote(writing.ticket, wallet, token, true);
    assert_eq!(adds.cancel(wallet, token, "b"), Some(writing.ticket));
    assert!(adds.live(other.ticket), "the other add goes on");
    assert!(
        adds.created_last(writing.ticket, wallet, token),
        "its row is deleted"
    );

    let first = adds.begin(wallet, token, "d".into(), pair());
    assert!(adds.claim_write(first.ticket));
    adds.wrote(first.ticket, wallet, token, true);
    assert!(adds.claim_write(other.ticket));
    adds.wrote(other.ticket, wallet, token, false);
    assert_eq!(adds.cancel(wallet, token, "d"), Some(first.ticket));
    assert!(
        !adds.created_last(first.ticket, wallet, token),
        "written since: it stays"
    );
}

/// Two windows of one wallet add the same token. B's check and write end
/// first; A's check read the list before B's write, so A writes the row
/// again. The user leaves A mid-write: B's confirmed row stays.
#[test]
fn leaving_one_add_keeps_the_row_another_add_created() {
    let (token, net) = gem();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let t = Adds::new(
        FakeNet {
            gate: Some(Arc::clone(&gate)),
            ..net
        },
        Duration::from_secs(30),
    );
    std::thread::scope(|s| {
        let b = s.spawn(|| t.add_as(token, "b"));
        t.wait_for_infos(1);
        let a = s.spawn(|| t.add_as(token, "a"));
        t.wait_for_infos(2);
        gate.add_permits(1);
        assert_eq!(b.join().unwrap().unwrap().token_id, b58(&token));
        let pause = t.hold_write();
        gate.add_permits(1);
        assert!(pause.wait_reached(Duration::from_secs(30)), "A never wrote");
        let cancel = s.spawn(|| t.cancel_as(token, "a"));
        t.wait_in_flight(0);
        pause.release.notify_one();
        cancel.join().unwrap();
        assert_eq!(a.join().unwrap(), Err(PlatformError::Cancelled));
    });
    assert_eq!(t.stored(), vec![format!("{ADDED_PREFIX}{}", b58(&token))]);
}

/// Leaving one window's add while another's checks the same token: only
/// the add left is dropped.
#[test]
fn leaving_one_add_keeps_another_add_of_the_token_checking() {
    let (token, net) = gem();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let t = Adds::new(
        FakeNet {
            gate: Some(Arc::clone(&gate)),
            ..net
        },
        Duration::from_secs(30),
    );
    std::thread::scope(|s| {
        let b = s.spawn(|| t.add_as(token, "b"));
        t.wait_for_infos(1);
        let a = s.spawn(|| t.add_as(token, "a"));
        t.wait_for_infos(2);
        t.cancel_as(token, "a");
        gate.add_permits(2);
        assert_eq!(a.join().unwrap(), Err(PlatformError::Cancelled));
        assert_eq!(b.join().unwrap().unwrap().token_id, b58(&token));
    });
    assert_eq!(t.stored(), vec![format!("{ADDED_PREFIX}{}", b58(&token))]);
}

/// A cancel that comes once the add has claimed its write, through the real
/// write: the row the add created is deleted, and the add is not answered
/// as a success.
#[test]
fn a_cancel_after_the_claim_deletes_the_row_the_add_created() {
    let (token, net) = gem();
    let t = Adds::new(net, Duration::from_secs(30));
    let pause = t.hold_write();
    std::thread::scope(|s| {
        let a = s.spawn(|| t.add_as(token, "a"));
        assert!(
            pause.wait_reached(Duration::from_secs(30)),
            "the add never wrote"
        );
        let cancel = s.spawn(|| t.cancel_as(token, "a"));
        t.wait_in_flight(0);
        pause.release.notify_one();
        cancel.join().unwrap();
        assert_eq!(a.join().unwrap(), Err(PlatformError::Cancelled));
    });
    assert!(t.stored().is_empty());
}

/// A close ends the read of the tokens and balances (#3242), long before its
/// budget: the call says that the session closed.
#[test]
fn a_close_does_not_wait_for_the_token_balances() {
    let (token, net) = gem();
    let t = Adds::new(
        FakeNet {
            stalled: true,
            ..net
        },
        Duration::from_secs(60),
    );
    let (scope, key) = (
        t.wallet.to_string(),
        format!("{ADDED_PREFIX}{}", b58(&token)),
    );
    (t.engine)
        .block_on((t.session).appdb_op(move |db| db.set_setting(&scope, &key, Some("1"))))
        .unwrap();
    let dp = Arc::clone(&t.dp);
    let read = (t.session.rt).spawn(async move { dp.token_balances(None).await });
    t.wait_for_infos(1);
    let s = Arc::clone(&t.session);
    let closing = t.session.rt.spawn(async move { s.close().await });
    let (closed, read) = t.engine.block_on(async {
        let closed = tokio::time::timeout(Duration::from_secs(20), closing).await;
        (
            closed,
            tokio::time::timeout(Duration::from_secs(60), read).await,
        )
    });
    closed.expect("the close waits for the read").unwrap();
    let read = read.expect("the read outlives the close").unwrap();
    assert_eq!(read.unwrap_err().code(), "network_not_open");
    assert_eq!(t.net.asked_balances.lock().unwrap().len(), 0);
}

/// Removing an added token needs only the app database: with the Shielded
/// store unable to open, the token still comes off the list.
#[test]
fn a_token_comes_off_the_list_while_the_shielded_store_cannot_open() {
    use super::unfinished::{LockKindId, open_fails};
    let (token, net) = gem();
    let t = Adds::new(net, Duration::from_secs(30));
    t.add(token).unwrap();
    assert_eq!(t.stored().len(), 1);
    open_fails::set(&t.session, LockKindId::Shielded, true);
    t.engine.block_on(t.dp.remove_token(b58(&token))).unwrap();
    open_fails::set(&t.session, LockKindId::Shielded, false);
    assert!(t.stored().is_empty());
}

/// What runs beside a token removal in [`a_token_removal_and_the_wallet_s_close_both_end`].
#[derive(Clone, Copy)]
enum WalletEnd {
    Remove,
    Close,
}

/// A token removal held under the wallet's Shielded lock while Remove Wallet
/// or Close Wallet of the same wallet waits for its first lock: once let go,
/// both end. Taking the two locks in opposite orders, they would wait for
/// each other.
fn a_token_removal_and_the_wallet_s_close_both_end(end: WalletEnd) {
    use dw_vault::{Credential, GrantPurpose};
    let (token, net) = gem();
    let t = Adds::new(net, Duration::from_secs(30));
    t.add(token).unwrap();
    let s = Arc::clone(&t.session);
    let wallet = t.wallet;
    let wipe = (s.vault())
        .authorize(GrantPurpose::Wipe, Some(&wallet.0), Credential::None)
        .unwrap()
        .id;
    // The import's automatic backup takes the lifecycle too: ended first.
    super::requests::tests::wait_until("the automatic backup", Duration::from_secs(60), || {
        s.backups.settled()
    });
    let pause = Arc::new(crate::coins::TestPause::default());
    *guard(&s.platform.token_adds.hold_remove) = Some(Arc::clone(&pause));
    let removal = s.rt.spawn({
        let (dp, token) = (Arc::clone(&t.dp), b58(&token));
        async move { dp.remove_token(token).await }
    });
    assert!(
        pause.wait_reached(Duration::from_secs(30)),
        "the removal never held the Shielded lock"
    );
    let removal_holds_lifecycle = s.wallet_lifecycle.held();
    assert_eq!(
        s.wallet_lifecycle.waiting(),
        0,
        "nothing else waits for the lifecycle"
    );
    let other = s.rt.spawn({
        let s = Arc::clone(&s);
        async move {
            match end {
                WalletEnd::Remove => s.remove_wallet(wallet, wipe).await,
                WalletEnd::Close => s.unload_wallet(wallet).await,
            }
        }
    });
    super::requests::tests::wait_until("the wallet's close", Duration::from_secs(60), || {
        other.is_finished()
            || if removal_holds_lifecycle {
                s.wallet_lifecycle.waiting() == 1
            } else {
                s.wallet_lifecycle.held()
            }
    });
    pause.release.notify_one();
    let ended = t.engine.block_on(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            (removal.await.unwrap(), other.await.unwrap())
        })
        .await
    });
    let (removed, closed) =
        ended.expect("the token removal and the wallet's close wait for each other");
    removed.unwrap();
    closed.unwrap();
    if let WalletEnd::Close = end {
        assert!(t.stored().is_empty(), "the token came off the list");
    }
}

#[test]
fn a_token_removal_and_remove_wallet_both_end() {
    a_token_removal_and_the_wallet_s_close_both_end(WalletEnd::Remove);
}

#[test]
fn a_token_removal_and_close_wallet_both_end() {
    a_token_removal_and_the_wallet_s_close_both_end(WalletEnd::Close);
}

/// A read's quorum-wait bound reaches the task each engine hop spawns
/// (`on_runtime`, `DashPay::on_wallet`, `topup::on_lib`), read as the hop is
/// first polled: hops made before the bound and awaited under it carry it,
/// and one awaited outside it carries none.
#[test]
fn each_engine_hop_carries_the_read_bound_into_its_task() {
    use super::trust::WaitBound;
    type Seen = Option<Arc<WaitBound>>;
    let (_, net) = gem();
    let t = Adds::new(net, Duration::from_secs(30));
    let (session, dp, wallet) = (Arc::clone(&t.session), Arc::clone(&t.dp), t.wallet);
    let bound = WaitBound::new(Duration::from_secs(60));
    let under = Arc::clone(&bound);
    let (runtime, on_wallet, on_lib, outside) = t.engine.block_on(async move {
        let runtime = session.on_runtime(async { Ok(WaitBound::current()) });
        let on_wallet =
            dp.on_wallet(|_, _, _| async { Ok::<Seen, PlatformError>(WaitBound::current()) });
        let on_lib = super::topup::on_lib(&session, wallet, |_, _| async {
            Ok::<Seen, PlatformError>(WaitBound::current())
        });
        let carried = WaitBound::scope(under, async {
            (runtime.await, on_wallet.await, on_lib.await)
        })
        .await;
        let outside = session.on_runtime(async { Ok(WaitBound::current()) }).await;
        (carried.0, carried.1, carried.2, outside)
    });
    let is_bound = |seen: Seen| seen.is_some_and(|b| Arc::ptr_eq(&b, &bound));
    assert!(is_bound(runtime.unwrap()), "on_runtime");
    assert!(is_bound(on_wallet.unwrap()), "on_wallet");
    assert!(is_bound(on_lib.unwrap()), "on_lib");
    assert!(outside.unwrap().is_none(), "no bound outside a read");
}
