//! Tests of shielded_pool.rs (0.1 E1): the protocol-version gate, the
//! status and history read from the library, the quotes' fees and
//! refusals, and the spends on requests_tests.rs's fixture over a scripted
//! library ([`FakeShielded`]): what a spend charges its lease, which
//! refusals keep the grant, and how the library's failures map. Then the
//! real library on topup_tests.rs's fixture: the viewing key binds from the
//! vault once and from storage after a restart with the vault locked, and
//! the facade shows the mobile wallets' address for "abandon … about".
//! The testnet round trip is the smoke (`/work/scratch/dw-rel/e1/smoke.md`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dashcore::address::Payload;
use dashcore::ephemerealdata::instant_lock::InstantLock;
use dashcore::{Address, Network, OutPoint, PubkeyHash, Txid};
use dpp::address_funds::{OrchardAddress, PlatformAddress};
use dpp::identity::state_transition::asset_lock_proof::InstantAssetLockProof;
use dpp::identity::state_transition::asset_lock_proof::chain::ChainAssetLockProof;
use dpp::prelude::AssetLockProof;
use dpp::shielded::ShieldedMemo;
use dpp::version::PlatformVersion;
use dw_appdb::dispatch::{ArtifactKind, ArtifactOrigin, NewShieldedArtifact};
use dw_vault::VaultError;
use platform_wallet::changeset::{
    AssetLockChangeSet, AssetLockEntry, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet::wallet::shielded::note_selection::{ShieldedFeeKind, select_notes_with_fee};
use platform_wallet::wallet::shielded::store::StalePendingSpend;
use platform_wallet::wallet::shielded::{
    OrchardKeySet, ShieldedActivityEntry, ShieldedActivityKind as Kind,
    ShieldedActivityStatus as Status, ShieldedDirection as Direction, ShieldedNote,
    ShieldedOutgoingNote,
};
use platform_wallet::{
    AssetLockFundingType, AssetLockStatus, PlatformWalletError, TrackedAssetLock,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::credits::FundAmount;
use super::errors::{PlatformError, ShieldedError, ShieldedSyncWait};
use super::flows::FlowKind;
use super::lease::{CallPermit, FundingKey, Lease};
use super::registration::{
    RegistrationWait, SHIELDED_REST_SECS, ShieldedCheck, ShieldedFacts, shielded_readiness,
};
use super::registration_flow::{FundError, LockInfo, LockStatus, Spendable};
use super::requests::tests::Fixture;
use super::shield_drain::{self as drain, DrainCoin};
use super::shielded::{
    SHIELDED_ACTIVATION_VERSION, ShieldState, ShieldedAccount, ShieldedActivityKind,
    ShieldedActivityStatus, ShieldedDirection, ShieldedScanProgress, ShieldedSpendState,
    UnresolvedSpend,
};
use super::shielded_pool::{
    self as pool, Applied, Ledger, MAX_LOCK_INPUTS, ShieldedLib, SpendError, SyncState, on_pool,
};
use super::shielded_restored::{CoreLeg, CoreLegs};
use super::unfinished_locks::SpentRead;
use super::withdrawal::{Rules, expected_duffs};
use crate::{DashNetwork, ImportOptions, NetworkSession};

mod archive_fee;
mod earlier;
#[cfg(unix)]
mod kill9;
mod known_payee;
mod moves;
mod paid_again;
mod to_platform;
mod too_many_notes;
mod unfinished;

const LATEST: u32 = 15;
const NOTE: u64 = 300_000_000;
/// The fee quote of a lock, of one coin.
const LOCK_FEE: u64 = 41_200;
/// Lane V's reference: iOS and Android show this shielded address for
/// "abandon … about" on mainnet.
pub(super) const ABANDON_MAINNET: &str =
    "dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj";

/// A shielded address of an unrelated regtest wallet.
pub(super) fn payee() -> OrchardAddress {
    let keys = OrchardKeySet::from_seed(&[7; 64], Network::Regtest, 0).unwrap();
    let raw = keys.viewing_keys().default_address.to_raw_address_bytes();
    OrchardAddress::from_raw_bytes(&raw).unwrap()
}

fn payee_text() -> String {
    payee().to_bech32m_string(Network::Regtest)
}

/// A shielded address of another unrelated regtest wallet: [`payee`] is
/// the fake's own address.
pub(super) fn stranger() -> OrchardAddress {
    address_of(8)
}

/// The Shielded address of the wallet whose seed is all `seed`.
fn address_of(seed: u8) -> OrchardAddress {
    let keys = OrchardKeySet::from_seed(&[seed; 64], Network::Regtest, 0).unwrap();
    let raw = keys.viewing_keys().default_address.to_raw_address_bytes();
    OrchardAddress::from_raw_bytes(&raw).unwrap()
}

/// That wallet's address for a fundraiser.
fn fundraisers_address_of(seed: u8) -> OrchardAddress {
    use crate::platform::shielded_fundraising::FUNDRAISING_INDEX;
    let keys = OrchardKeySet::from_seed(&[seed; 64], Network::Regtest, 0).unwrap();
    let raw = keys.address_at(FUNDRAISING_INDEX).to_raw_address_bytes();
    OrchardAddress::from_raw_bytes(&raw).unwrap()
}

/// The `n`th address of the wallet's Platform payment account.
fn own_platform(n: u8) -> PlatformAddress {
    PlatformAddress::P2pkh([n.wrapping_add(0x50); 20])
}

fn platform_text(address: PlatformAddress) -> String {
    address.to_bech32m_string(Network::Regtest)
}

pub(super) fn core_address(n: u8) -> Address {
    Address::new(
        Network::Regtest,
        Payload::PubkeyHash(PubkeyHash::from_byte_array([n; 20])),
    )
}

fn note(position: u64, value: u64) -> ShieldedNote {
    ShieldedNote {
        position,
        cmx: [position as u8; 32],
        nullifier: [position as u8 + 100; 32],
        block_height: 1,
        is_spent: false,
        value,
        note_data: Vec::new(),
    }
}

/// The signed transition of spend `n` of `kind`'s family, publishing
/// `nullifiers` against `anchor`.
pub(super) fn signed_spend(
    n: u8,
    kind: &platform_wallet::wallet::shielded::ShieldedDispatchKind,
    anchor: [u8; 32],
    nullifiers: &[[u8; 32]],
) -> Vec<u8> {
    use dpp::identity::core_script::CoreScript;
    use dpp::serialization::PlatformSerializable;
    use dpp::shielded::SerializedAction;
    use dpp::state_transition::StateTransition;
    use dpp::state_transition::identity_top_up_from_shielded_pool_transition::IdentityTopUpFromShieldedPoolTransition;
    use dpp::state_transition::identity_top_up_from_shielded_pool_transition::v0::IdentityTopUpFromShieldedPoolTransitionV0;
    use dpp::state_transition::shielded_transfer_transition::ShieldedTransferTransition;
    use dpp::state_transition::shielded_transfer_transition::v0::ShieldedTransferTransitionV0;
    use dpp::state_transition::shielded_withdrawal_transition::ShieldedWithdrawalTransition;
    use dpp::state_transition::shielded_withdrawal_transition::v0::ShieldedWithdrawalTransitionV0;
    use dpp::state_transition::state_transitions::shielded::identity_create_from_shielded_pool_transition::IdentityCreateFromShieldedPoolTransition;
    use dpp::state_transition::state_transitions::shielded::identity_create_from_shielded_pool_transition::v0::IdentityCreateFromShieldedPoolTransitionV0;
    use dpp::state_transition::unshield_transition::UnshieldTransition;
    use dpp::state_transition::unshield_transition::v0::UnshieldTransitionV0;
    use dpp::state_transition::token_shielded_transfer_with_shielded_fee_transition::TokenShieldedTransferWithShieldedFeeTransition;
    use dpp::state_transition::token_shielded_transfer_with_shielded_fee_transition::v0::TokenShieldedTransferWithShieldedFeeTransitionV0;
    use platform_wallet::wallet::shielded::ShieldedDispatchKind as K;
    let actions: Vec<SerializedAction> = (nullifiers.iter())
        .map(|&nullifier| SerializedAction {
            nullifier,
            rk: [n; 32],
            cmx: [0x30 + n; 32],
            encrypted_note: vec![0x40 + n; 216],
            cv_net: [0x50 + n; 32],
            spend_auth_sig: [0x60 + n; 64],
        })
        .collect();
    let (proof, binding_signature) = (vec![0x70; 512], [0x71; 64]);
    let st = match kind {
        K::Transfer => StateTransition::ShieldedTransfer(ShieldedTransferTransition::V0(
            ShieldedTransferTransitionV0 {
                actions,
                value_balance: 1_000 + u64::from(n),
                anchor,
                proof,
                binding_signature,
            },
        )),
        K::TokenTransfer { .. } => StateTransition::TokenShieldedTransferWithShieldedFee(
            TokenShieldedTransferWithShieldedFeeTransition::V0(
                TokenShieldedTransferWithShieldedFeeTransitionV0 {
                    data_contract_id: [0x52; 32].into(),
                    token_contract_position: 0,
                    token_id: [0x53; 32].into(),
                    token_actions: Vec::new(),
                    token_anchor: anchor,
                    token_proof: proof.clone(),
                    token_binding_signature: binding_signature,
                    fee_actions: actions,
                    fee_anchor: anchor,
                    fee_proof: proof,
                    fee_binding_signature: binding_signature,
                    credit_amount: 1_000 + u64::from(n),
                },
            ),
        ),
        K::Unshield => StateTransition::Unshield(UnshieldTransition::V0(UnshieldTransitionV0 {
            output_address: PlatformAddress::P2pkh([0x51; 20]),
            actions,
            unshielding_amount: 100_000_000 + u64::from(n),
            anchor,
            proof,
            binding_signature,
        })),
        K::Withdraw => StateTransition::ShieldedWithdrawal(ShieldedWithdrawalTransition::V0(
            ShieldedWithdrawalTransitionV0 {
                actions,
                unshielding_amount: 100_000_000 + u64::from(n),
                anchor,
                proof,
                binding_signature,
                core_fee_per_byte: 1,
                pooling: dpp::withdrawal::Pooling::Never,
                output_script: CoreScript::new_p2pkh([n; 20]),
            },
        )),
        K::IdentityTopUp { identity_id } => StateTransition::IdentityTopUpFromShieldedPool(
            IdentityTopUpFromShieldedPoolTransition::V0(
                IdentityTopUpFromShieldedPoolTransitionV0 {
                    identity_id: (*identity_id).into(),
                    actions,
                    top_up_amount: 100_000_000 + u64::from(n),
                    anchor,
                    proof,
                    binding_signature,
                },
            ),
        ),
        K::IdentityCreate { identity_id } => StateTransition::IdentityCreateFromShieldedPool(
            IdentityCreateFromShieldedPoolTransition::V0(
                IdentityCreateFromShieldedPoolTransitionV0 {
                    public_keys: Vec::new(),
                    denomination: 100_000_000,
                    actions,
                    anchor,
                    proof,
                    binding_signature,
                    send_to_address_on_creation_failure: PlatformAddress::P2pkh([0x52; 20]),
                    identity_id: (*identity_id).into(),
                },
            ),
        ),
        K::PrivateDocumentCreate => panic!("no spend of the engine's is a private document"),
        K::TokenPurchase { .. } | K::TokenUnshield { .. } | K::TokenBurn { .. } => {
            panic!("no such token spend is the engine's")
        }
    };
    st.serialize_to_bytes().unwrap()
}

fn entry(kind: Kind, amount: u64, status: Status) -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        id: [amount as u8; 32],
        kind,
        direction: Direction::Out,
        amount,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status,
        created_at_ms: 0,
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: Vec::new(),
    }
}

/// #2225 (2): the rows a Shielded payment of 50 credits to `[9; 43]` may
/// find added while it applied. Only its own row is labelled Sent: not
/// another install's shield to this wallet (an own note), nor its payment
/// to someone else or of another value (outgoing notes), nor a shield of
/// another amount; and nothing when two rows could be it.
#[test]
fn a_shielded_payment_labels_only_its_own_new_row() {
    let to = [9; 43];
    let row = |cmx: u8, amount| ShieldedActivityEntry {
        id: [cmx; 32],
        direction: Direction::In,
        note_cmxs: vec![[cmx; 32]],
        ..entry(Kind::ShieldFromAssetLock, amount, Status::Confirmed)
    };
    let sent = |cmx: u8, recipient: [u8; 43], value| ShieldedOutgoingNote {
        cmx: [cmx; 32],
        recipient: recipient.to_vec(),
        value,
        memo: Vec::new(),
        block_height: 1,
    };
    let own = [note(1, 50)];
    let outgoing = [sent(2, [8; 43], 50), sent(3, to, 40), sent(5, to, 50)];
    let pick = |added: Vec<ShieldedActivityEntry>| {
        pool::payment_row(added, &own, &outgoing, &to, 50).map(|r| (r.id, r.kind, r.counterparty))
    };
    for unrelated in [row(1, 50), row(2, 50), row(3, 50), row(4, 60)] {
        assert_eq!(pick(vec![unrelated.clone()]), None, "{:?}", unrelated.id);
        assert_eq!(
            pick(vec![unrelated, row(6, 50)]),
            Some(([6; 32], Kind::Sent, Some(to.to_vec())))
        );
    }
    assert_eq!(
        pick(vec![row(5, 50)]),
        Some(([5; 32], Kind::Sent, Some(to.to_vec()))),
        "a pass recovered the payment's note already"
    );
    assert_eq!(pick(vec![row(6, 50), row(7, 50)]), None);
    let two_notes = ShieldedActivityEntry {
        note_cmxs: vec![[6; 32], [7; 32]],
        ..row(6, 50)
    };
    assert_eq!(pick(vec![two_notes]), None);
}

#[test]
fn only_the_recovered_external_output_marks_a_shield_as_a_payment() {
    let rows = &mut [1, 2, 3].map(|index| ShieldedActivityEntry {
        created_at_ms: 1,
        direction: Direction::In,
        note_cmxs: vec![[index; 32]],
        ..entry(Kind::ShieldFromAssetLock, 50, Status::Confirmed)
    });
    let outgoing = [1, 2].map(|index| ShieldedOutgoingNote {
        cmx: [index; 32],
        recipient: vec![index; 43],
        value: 50,
        memo: Vec::new(),
        block_height: 1,
    });
    let provisional = rows[1].clone();
    pool::mark_shield_payments(rows, &[note(1, 50)], outgoing.into());
    assert_eq!(rows[0].direction, Direction::In);
    assert_eq!(rows[1].kind, Kind::Sent);
    assert_eq!(rows[1].direction, Direction::Out);
    assert_eq!(rows[1].counterparty, Some(vec![2; 43]));
    assert_eq!(rows[2].direction, Direction::In);
    let corrected = super::shielded_kept::to_keep(&rows[1..2], std::slice::from_ref(&provisional));
    assert_eq!(corrected[0].direction, Direction::Out);
    assert_eq!(corrected[0].kind, Kind::Sent);
    let db = dw_appdb::AppDb::open_in_memory().unwrap();
    let dir = dw_testutil::private_tempdir();
    let vault = super::shielded_metadata::test_vault(dir.path());
    let wallet = crate::WalletId([7; 32]);
    let txid = Txid::from_byte_array([42; 32]);
    super::shielded_kept::write(&db, &vault, wallet, std::slice::from_ref(&provisional)).unwrap();
    super::shielded_kept::write_payment(&db, &vault, wallet, txid, &corrected[0]).unwrap();
    assert_eq!(
        db.setting(
            &format!("shield-dispatch:{wallet}"),
            &format!("activity:{txid}")
        )
        .unwrap(),
        Some(hex::encode(corrected[0].id))
    );
    super::shielded_kept::write(&db, &vault, wallet, std::slice::from_ref(&provisional)).unwrap();
    let saved = super::shielded_kept::read(&db, &vault, wallet).unwrap();
    assert_eq!(saved[0].kind, Kind::Sent);
    assert_eq!(saved[0].counterparty, Some(vec![2; 43]));
    let merged = super::shielded_kept::merge(vec![provisional], corrected, &HashSet::new());
    assert_eq!(merged[0].direction, Direction::Out);
    assert_eq!(merged[0].counterparty, Some(vec![2; 43]));
}

/// The library's spend kinds the wallet does not make show as own spends,
/// with credits only where the entry's amount is credits: a token amount
/// (in the token's units) never reads as credits, and a private document's
/// or contact request's amount, its fee, is shown as the fee, not as
/// credits moved besides it.
#[test]
fn a_spend_shows_credits_only_where_its_amount_is_credits() {
    let shown = |kind: Kind, amount: u64, fee: u64| {
        let row = pool::activity(
            ShieldedActivityEntry {
                fee: Some(fee),
                ..entry(kind.clone(), amount, Status::Confirmed)
            },
            Network::Testnet,
        );
        assert_eq!(row.kind, ShieldedActivityKind::Spend, "{kind:?}");
        (row.credits, row.fee_credits)
    };
    let fee = 20_000_000;
    assert_eq!(
        shown(Kind::TokenPurchase, 500_000_000, fee),
        (500_000_000, Some(fee))
    );
    assert_eq!(shown(Kind::ShieldedSpend, 0, fee), (0, Some(fee)));
    for kind in [
        Kind::TokenShieldedTransfer,
        Kind::TokenUnshield { identity_id: None },
        Kind::TokenUnshield {
            identity_id: Some([3; 32]),
        },
    ] {
        assert_eq!(
            shown(kind, 7, fee),
            (0, Some(fee)),
            "tokens are not credits"
        );
    }
}

#[test]
fn a_private_spend_reports_the_fee_once() {
    let fee = 20_000_000;
    for kind in [Kind::PrivateDocumentCreate, Kind::PrivateContactRequest] {
        let row = pool::activity(
            ShieldedActivityEntry {
                fee: Some(fee),
                ..entry(kind, fee, Status::Confirmed)
            },
            Network::Testnet,
        );
        assert_eq!(
            (row.kind, row.credits, row.fee_credits),
            (ShieldedActivityKind::Spend, 0, Some(fee))
        );
    }
}

#[tokio::test]
async fn a_pending_token_quantity_is_not_pending_credits() {
    let lib = FakeShielded {
        activity: vec![
            entry(Kind::TokenShieldedTransfer, 777, Status::Pending),
            entry(Kind::Sent, 120, Status::Pending),
        ],
        ..FakeShielded::default()
    };
    assert_eq!(pool::status(&lib).await.unwrap().pending, 120);
}

fn lock(n: u8, status: LockStatus) -> LockInfo {
    LockInfo {
        outpoint: OutPoint::new(Txid::from_byte_array([n; 32]), 0),
        registration: false,
        identity_index: 0,
        account: 0,
        amount: 1_000_000 * u64::from(n),
        status,
    }
}

/// A shield's asset-lock transaction of its own (input `0x66…:n`, one
/// credit output), for a tracked row of the real library.
fn lock_transaction(n: u8) -> dashcore::Transaction {
    use dashcore::transaction::special_transaction::TransactionPayload;
    use dashcore::transaction::special_transaction::asset_lock::AssetLockPayload;
    dashcore::Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([0x66; 32]), u32::from(n)),
            ..Default::default()
        }],
        output: Vec::new(),
        special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
            AssetLockPayload {
                version: 1,
                credit_outputs: vec![dashcore::TxOut {
                    value: 1_000_000,
                    script_pubkey: core_address(n).script_pubkey(),
                }],
            },
        )),
    }
}

/// The InstantSend proof of output 0 of `tx`.
fn instant_proof(tx: &dashcore::Transaction) -> AssetLockProof {
    let islock = InstantLock {
        txid: tx.txid(),
        ..InstantLock::default()
    };
    AssetLockProof::Instant(InstantAssetLockProof::new(islock, tx.clone(), 0))
}

/// The dispatch hook's answer to a create, as a test scripts it.
pub(super) type CreateHook = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// What a spend handed the library.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spent {
    operation: &'static str,
    /// The account it spends from.
    account: u32,
    to: String,
    credits: u64,
    memo: Vec<u8>,
    /// The full viewing key of the key set the lease released.
    fvk: [u8; 96],
}

/// What the scripted library holds of a send that failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AfterFailure {
    /// Nothing: its notes are free.
    #[default]
    Free,
    /// Its notes, resolved with no proof of either outcome.
    Held,
    /// Its signed transition, still armed, and its reservations: the write
    /// that ends the spend failed, so a later pass may send it.
    Armed,
    /// Unknown: the read of the held spends fails.
    Unreadable,
    /// Unknown: the read of the stored transitions fails.
    StoredUnreadable,
}

/// platform-wallet's shielded side, scripted.
/// What runs after a spend that succeeds, with its 0-based index.
pub(super) type AfterSpend = Box<dyn FnMut(usize, &FakeShielded) + Send>;

/// A test's hook on [`FakeShielded`]'s next receive address.
type OnReceiveAddress = Box<dyn FnOnce(&FakeShielded) + Send>;
type OnNotesRead = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct FakeShielded {
    version: u32,
    /// What a proved read of the version returns.
    refreshed: u32,
    /// Platform does not answer.
    silent: std::sync::atomic::AtomicBool,
    pub(crate) refreshes: AtomicU32,
    sync_success: AtomicBool,
    /// How many background refreshes were asked for.
    pub(crate) refreshes_later: AtomicU32,
    ledger_missing_after_scan: AtomicBool,
    bound: bool,
    /// What a bind says while not `bound`.
    unbound_as: ShieldedAccount,
    ledger: Option<Ledger>,
    notes: Vec<ShieldedNote>,
    /// The unspent notes from now on, when set (a pass moved them).
    notes_now: Mutex<Option<Vec<ShieldedNote>>>,
    activity: Vec<ShieldedActivityEntry>,
    kept: Vec<ShieldedActivityEntry>,
    locks: Vec<LockInfo>,
    /// The locks the wallet's shield steps signed; `None` while the
    /// journal is unread.
    own: Option<HashSet<Txid>>,
    /// The locks the journal records settled.
    settled: Mutex<HashSet<Txid>>,
    /// Every settle, in order.
    settles: Mutex<Vec<Txid>>,
    /// The next apply's answer.
    applies: Mutex<Option<Result<Applied, PlatformError>>>,
    /// The answers after it, in order.
    queued: Mutex<std::collections::VecDeque<Result<Applied, PlatformError>>>,
    /// The outpoint of every apply, in order.
    applied: Mutex<Vec<OutPoint>>,
    recipients: Mutex<Vec<Option<OrchardAddress>>>,
    /// The next proof wait holds here, as the library's does until its
    /// proof or its bound.
    proof_hold: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// A proof wait ends with the lock's proof.
    pub(super) proof_comes: AtomicBool,
    /// How many proof waits ran.
    pub(super) proof_waits: AtomicU32,
    /// The coordinator has no dispatch hook.
    unhooked: AtomicBool,
    /// The library's key set spends are off.
    no_keyset: AtomicBool,
    /// What the next `sync_now` does before it returns (a pass's writes).
    pub(super) on_sync: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// What the next read of the notes to spend does before it answers.
    pub(super) on_sources: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Run once as the next withdrawal is proved, before the hook is asked.
    pub(super) on_proof: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The same, once the withdrawal's artifact is written.
    pub(super) on_artifact: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The withdrawals refused after their artifact was written.
    refused_written: AtomicU32,
    /// Run once at the next receive address issued, before it is answered.
    pub(super) on_receive_address: Mutex<Option<OnReceiveAddress>>,
    /// Runs as each read of all the notes begins.
    pub(super) on_notes_read: Mutex<Option<OnNotesRead>>,
    /// Runs as each refresh of the protocol version (a read of the network) begins.
    pub(super) on_refresh: Mutex<Option<OnNotesRead>>,
    /// Platform's shielded note count; unknown when `None`.
    pub(super) pool_notes: Mutex<Option<u64>>,
    /// What an identity create asks of the dispatch hook before it signs
    /// (`Err`: the hook refused it).
    pub(super) create_hook: Mutex<Option<CreateHook>>,
    /// The answers of the next reads of the hook, in order, before
    /// `unhooked` answers.
    hook_reads: Mutex<std::collections::VecDeque<bool>>,
    /// The library cannot spend from the key set.
    pub(super) no_keyset_spends: AtomicBool,
    /// The spends the library resolved unproved and holds the notes of.
    held: Mutex<HashSet<[u8; 32]>>,
    /// What `holds` reads; `held` is not derived from it.
    holds: Mutex<Vec<pool::Hold>>,
    /// Every note, spent ones too; `notes` when `None`.
    all_notes: Mutex<Option<Vec<ShieldedNote>>>,
    /// The wallet's Core legs of moves to and from the pool.
    pub(super) legs: CoreLegs,
    /// The wallet's shield locks that may have paid someone else.
    pub(super) paying: Vec<CoreLeg>,
    /// `all_notes` cannot be read.
    notes_unreadable: AtomicBool,
    /// How many times `all_notes` was read.
    notes_reads: AtomicU32,
    /// What a send that fails (not an unconfirmed one) leaves.
    after_failure: Mutex<AfterFailure>,
    /// The library's held spends cannot be read.
    held_unreadable: AtomicBool,
    /// Every acknowledgement of a spend's outcome, in order.
    pub(super) acks: Mutex<Vec<[u8; 32]>>,
    /// The library's stored transitions cannot be read.
    stored_unreadable: AtomicBool,
    /// The receive addresses issued.
    issued: AtomicU32,
    /// The session a shield's funding records its lock in; none for tests
    /// that fund nothing.
    funder: Mutex<Option<(std::sync::Weak<NetworkSession>, crate::WalletId)>>,
    /// The locks the fundings built, proved.
    funded: Mutex<Vec<LockInfo>>,
    syncs: AtomicU32,
    spendable: Spendable,
    /// The coins a funding may select.
    coins: Vec<u64>,
    /// Coin control: the coins an asset lock may spend, with their values;
    /// a chosen coin not among them reads unusable.
    pub(super) chosen: Mutex<super::coin_choice::ChosenCoins>,
    /// Every read of chosen coins (the coins, whether it held the others)
    /// and every lock funded from chosen coins (the coins, its duffs).
    pub(super) chosen_reads: Mutex<Vec<(Vec<OutPoint>, bool)>>,
    pub(super) chosen_funded: Mutex<Vec<(Vec<OutPoint>, u64)>>,
    receive: String,
    /// The wallet's Platform payment account; its pool read fails when
    /// `None`.
    platform: Mutex<Option<pool::PlatformPool>>,
    network: Network,
    /// Settings turned the registration from the Shielded balance off.
    registration_off: bool,
    /// The next spend's failure, after the keys are out.
    fails: Mutex<Option<PlatformWalletError>>,
    spent: Mutex<Vec<Spent>>,
    /// As the library keeps them: the records of unconfirmed spends, and
    /// their activity rows (shown before `activity`).
    unresolved: Mutex<Vec<UnresolvedSpend>>,
    /// The anchored reservations, as the library holds them in memory: an
    /// unconfirmed spend adds its notes' (`reserved(n)`).
    reserved: Mutex<Vec<StalePendingSpend>>,
    /// An unconfirmed spend's record write fails (`arm_redrive_record`):
    /// the library keeps its reservations but no record.
    loses_record: AtomicBool,
    rows: Mutex<Vec<ShieldedActivityEntry>>,
    /// What the next pass finds of the unconfirmed spends: `Confirmed`
    /// (their notes spent) or `Failed` (the prune backstop released them).
    scan_finds: Mutex<Option<Status>>,
    /// The ledger the next pass establishes (the notes it found), when set.
    scan_ledger: Mutex<Option<Ledger>>,
    scanned_until: std::sync::atomic::AtomicU64,
    /// The newest block time proved, and when rows were first missed by it.
    proved_at: std::sync::atomic::AtomicU64,
    missed: Mutex<HashMap<[u8; 32], u64>>,
    kept_unread: AtomicBool,
    /// The library's sync loop as the status reads it.
    sync: Mutex<SyncState>,
    /// The locks of unknown consumption, as `app.sqlite` keeps them.
    unknown: Mutex<HashSet<Txid>>,
    /// Platform uses each lock it is asked to apply, whatever the answer.
    uses_locks: AtomicBool,
    /// The shield lock rows, when set: exactly these (else `locks` and
    /// `funded`, each with its status's proof, the payload's credit
    /// outputs counted by txid).
    lock_rows: Mutex<Option<Vec<super::unfinished_locks::KindLock>>>,
    /// The credit script every lock's row names (without `real_rows`).
    script: Mutex<Option<dashcore::ScriptBuf>>,
    /// The keys the next apply signs with, through its signer, before it
    /// answers; and whether each signed.
    sign_next: Mutex<Vec<key_wallet::bip32::DerivationPath>>,
    signed: Mutex<Vec<bool>>,
    /// The next funding's inputs and credit script, when set (with
    /// `real_rows`): a drain of the CoinJoin account into Shielded, funded
    /// under the shield's own step (MIX-SHIELD).
    funds_next: Mutex<Option<(Vec<OutPoint>, dashcore::ScriptBuf)>>,
    /// Asked during each spend's library call; its answers, in order.
    probe: Mutex<Option<Box<dyn Fn() -> bool + Send>>>,
    probed: Mutex<Vec<bool>>,
    /// The shield locks are the library's own tracked rows, in the
    /// funder's wallet and store, read through the real [`pool::PwShielded`]
    /// with its journal and `app.sqlite` marks (DEC-1051 tests).
    real_rows: bool,
    /// The next apply answers as the library does on Platform's "already
    /// consumed" (`PlatformWalletError::AssetLockAlreadyConsumed`), after
    /// its transition was signed.
    consumed: AtomicBool,
    /// Platform never answers whether a lock is used.
    spent_hangs: AtomicBool,
    /// Runs once, inside the next proved read of a lock.
    spent_probe: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// How often the history of sends was read.
    pub(super) history_reads: AtomicU32,
    /// Whether an address is the wallet's own can't be told.
    owner_unread: AtomicBool,
    /// A scan with a limit takes all of it, and goes on after it.
    scan_hangs: AtomicBool,
    /// A scan keeps what the wallet knows of its notes to itself.
    scan_holds: AtomicBool,
    /// A scan holds the wallet's own history.
    history_hangs: AtomicBool,
    /// How long the wallet's own history takes to read.
    history_takes: Mutex<Duration>,
    /// The notes the wallet sent can't be read.
    sent_unread: AtomicBool,
    /// What the library's rows of the shield locks read as: none, or this.
    rows_read: Mutex<Option<Option<LockStatus>>>,
    /// The pool's fee on a shield, unless the version's.
    pool_fee: Mutex<Option<u64>>,
    /// A lock can't be recorded settled.
    settle_fails: AtomicBool,
    /// Recording a lock settled never ends.
    settle_hangs: AtomicBool,
    /// The links of payments to their notes never read.
    links_hang: AtomicBool,
    /// They can't be read.
    links_fail: AtomicBool,
    /// The record of settled locks can't be read.
    settled_fails: AtomicBool,
    /// Platform's proved spent read of each outpoint; unread when unset.
    pub(super) spent_reads: Mutex<std::collections::HashMap<OutPoint, SpentRead>>,
    /// The notes the wallet sent, as a pass recovers them.
    pub(super) sent: Mutex<Vec<ShieldedOutgoingNote>>,
    /// What a pass found of each spend of the journal.
    spends: Mutex<Vec<([u8; 32], pool::ScannedOutputs)>>,
    /// The payments linked to their row (`link_payment`).
    pub(super) linked: Mutex<Vec<(Txid, ShieldedActivityEntry)>>,
    /// Each outpoint a spent read was made for, in order.
    pub(super) spent_asked: Mutex<Vec<OutPoint>>,
    /// The locks Platform proved partly used, unless `real_rows`.
    pub(super) partly_used: Mutex<HashSet<OutPoint>>,
    /// The next applies end with these library errors, in order, after
    /// their transitions were signed, mapped as `PwShielded::apply` maps
    /// them.
    lib_errors: Mutex<std::collections::VecDeque<PlatformWalletError>>,
    /// What the next apply leaves of the lock's real row.
    row_after: Mutex<RowAfter>,
    /// The coin reads and the funding permits asked for.
    coin_reads: AtomicU32,
    permits: AtomicU32,
    /// What holds a shield's funding back (`funding_hold`), whether the
    /// bring-up runs (`startup_running`) and whether SPV is stopped.
    hold: Mutex<Option<RegistrationWait>>,
    no_peers: AtomicBool,
    startup_running: AtomicBool,
    spv_stopped: AtomicBool,
    /// CoinJoin account 0's coins (`drain_coins`).
    drain: Mutex<Vec<DrainCoin>>,
    /// The coins a drain's build spends, as the library selects them when
    /// it builds (every coin of the account, so also one that came after
    /// the plan); the plan's when unset.
    pub(super) drain_built: Mutex<Option<Vec<DrainCoin>>>,
    /// Each drain's inputs.
    drained: Mutex<Vec<Vec<OutPoint>>>,
    /// Per drain funding: whether the wallet's CoinJoin account was
    /// claimed for it (`claim_sweep` refused `MoveRunning`).
    drain_claimed: Mutex<Vec<bool>>,
    /// Per drain funding: the smallest lock it may build.
    pub(super) drain_floors: Mutex<Vec<u64>>,
    /// BIP44 account 0 as a Core Max reads it (`core_coins`); a Core Max's
    /// funding is a drain's over these, its build `drain_built`'s.
    pub(super) core: Mutex<super::core_max::CoreCoins>,
    /// How the next funding (a shield's or a drain's) ends once its
    /// inputs are signed; it funds a proved lock when unset.
    pub(super) fund_end: Mutex<Option<FundEnd>>,
    /// The rest clock as `app.sqlite` keeps it; `None` when unreadable.
    rest: Mutex<Option<pool::RestClock>>,
    /// The clock's writes return `Ok` and keep nothing.
    drops_rest: AtomicBool,
    /// A withdrawal runs the engine's hook steps in the funder's session
    /// first, as the library's first send does: the payout's accept, then
    /// the artifact, unless `drops_artifact`.
    hooks: AtomicBool,
    drops_artifact: AtomicBool,
    /// A spend that succeeds marks the notes the library selects spent
    /// (moves out of Shielded).
    pub(super) consumes: AtomicBool,
    /// The tip accounts spent from beside account 0, each with the
    /// nullifiers of its notes; a note of none is account 0's.
    pub(super) tips: Mutex<std::collections::BTreeMap<u32, HashSet<[u8; 32]>>>,
    /// Runs after each spend that succeeds, with its 0-based index.
    pub(super) after_spend: Mutex<Option<AfterSpend>>,
    /// Run at each check of a Core address's ownership, with its count
    /// from 0.
    pub(super) on_address_check: Mutex<Option<AfterSpend>>,
    address_checks: AtomicU32,
    /// The spend of this 0-based index fails with this error.
    pub(super) fail_at: Mutex<Option<(usize, PlatformWalletError)>>,
    /// Core addresses the wallet derives besides `receive`.
    pub(super) own_core: Mutex<HashSet<String>>,
    /// The notes stop reading once a spend returns.
    pub(super) unreadable_after_spend: AtomicBool,
    /// The next apply holds here once Platform took its lock.
    apply_hold: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Held while it is asked whose an address is.
    owns_hold: Mutex<Option<Arc<crate::coins::TestPause>>>,
    short_at_build: bool,
    /// Holds a funding once its permit is given, before anything is signed.
    fund_hold: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// A spend that succeeds adds no activity row of its own.
    pub(super) no_row_on_spend: AtomicBool,
    /// Once a spend went, a move's read of a fee fails.
    pub(super) fee_fails_after_a_spend: AtomicBool,
}

/// A funding that fails after its signatures, as platform-wallet ends one
/// at the pin (`build.rs` `broadcast_funded_asset_lock_with_funding`),
/// mapped by the engine's own `fund_error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FundEnd {
    /// The broadcaster refused the lock: its tracked row removed and its
    /// inputs released (`TransactionBroadcast`).
    Rejected,
    /// A drain built below its floor, dropped before it was tracked or
    /// sent (`AssetLockTransaction`).
    BelowFloor,
    /// No verdict from the broadcaster (`TransactionBroadcastUnconfirmed`);
    /// the row is lost here, so only the step's record knows the lock.
    Unknown,
    /// Sent, and no proof within the wait (`FinalityTimeout`): its row
    /// stays `Broadcast` with no proof, stored (`real_rows`, shields only).
    ProofTimeout,
    /// Its wallet removed or re-created after the last signature, before
    /// the tracking write: nothing tracked or sent
    /// (`WalletRemovedBeforeSend`).
    RemovedBeforeSend,
    /// Over the asset lock's input cap after the last signature: nothing
    /// tracked or sent (`AssetLockTooManyInputs`).
    OverInputCap,
}

impl FundEnd {
    /// Whether the library tracked the lock first, so the session's tap
    /// recorded it as the step's.
    fn tracked(self) -> bool {
        !matches!(
            self,
            Self::BelowFloor | Self::RemovedBeforeSend | Self::OverInputCap
        )
    }

    fn error(self) -> FundError {
        use platform_wallet::PlatformWalletError as E;
        super::registration_flow::fund_error(match self {
            Self::Rejected => E::TransactionBroadcast("rejected".into()),
            Self::BelowFloor => E::AssetLockTransaction("below the required minimum".into()),
            Self::Unknown => E::TransactionBroadcastUnconfirmed("no verdict".into()),
            Self::ProofTimeout => E::FinalityTimeout(OutPoint::null()),
            Self::RemovedBeforeSend => E::WalletRemovedBeforeSend("w".into()),
            Self::OverInputCap => E::AssetLockTooManyInputs {
                resumed: false,
                count: 101,
                max: 100,
            },
        })
    }
}

/// What a library call leaves of a lock's tracked row (`real_rows`), as
/// platform-wallet changes it at the pin (`pool::resume`'s doc).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum RowAfter {
    #[default]
    Unchanged,
    /// "Already consumed" with its ChainLock proof: `RecoveredFromChain`
    /// (`orchestration.rs:478-521`, `sync/tracking.rs:351`).
    Recovered,
    /// Chain-locked locally: `ChainLocked` with the outpoint's ChainLock
    /// proof (`sync/recovery.rs:1693`, `sync/proof.rs:443-455`).
    ChainLocked,
    /// A ChainLock proof refused, the record's InstantSend proof back
    /// (`sync/tracking.rs:564-620`).
    InstantSend,
    /// A ChainLock proof refused with nothing better: `Broadcast`, no proof.
    Broadcast,
}

impl Default for FakeShielded {
    fn default() -> Self {
        Self {
            version: LATEST,
            refreshed: LATEST,
            silent: Default::default(),
            refreshes: AtomicU32::new(0),
            sync_success: AtomicBool::new(true),
            refreshes_later: AtomicU32::new(0),
            ledger_missing_after_scan: AtomicBool::new(false),
            bound: true,
            unbound_as: ShieldedAccount::Binding,
            ledger: Some(Ledger {
                spendable: 2 * NOTE,
                synced_index: Some(42),
            }),
            notes: vec![note(1, NOTE), note(2, NOTE)],
            notes_now: Mutex::default(),
            activity: Vec::new(),
            kept: Vec::new(),
            locks: Vec::new(),
            own: Some(HashSet::new()),
            settled: Mutex::default(),
            settles: Mutex::default(),
            applies: Mutex::new(None),
            queued: Mutex::default(),
            applied: Mutex::default(),
            recipients: Mutex::default(),
            proof_hold: Mutex::default(),
            proof_comes: AtomicBool::new(false),
            proof_waits: AtomicU32::new(0),
            unhooked: AtomicBool::new(false),
            no_keyset: AtomicBool::new(false),
            on_sync: Mutex::default(),
            on_sources: Mutex::default(),
            on_proof: Mutex::default(),
            on_artifact: Mutex::default(),
            refused_written: AtomicU32::default(),
            on_receive_address: Mutex::default(),
            on_notes_read: Mutex::default(),
            on_refresh: Mutex::default(),
            pool_notes: Mutex::new(None),
            create_hook: Mutex::new(None),
            hook_reads: Mutex::default(),
            no_keyset_spends: AtomicBool::new(false),
            held: Mutex::default(),
            holds: Mutex::default(),
            all_notes: Mutex::default(),
            legs: CoreLegs::default(),
            paying: Vec::new(),
            notes_unreadable: AtomicBool::new(false),
            notes_reads: AtomicU32::new(0),
            after_failure: Mutex::default(),
            held_unreadable: AtomicBool::new(false),
            acks: Mutex::default(),
            stored_unreadable: AtomicBool::new(false),
            issued: AtomicU32::new(0),
            funder: Mutex::default(),
            funded: Mutex::default(),
            syncs: AtomicU32::new(0),
            spendable: Spendable {
                duffs: 10_000_000_000,
                inputs: 1,
                protected: 0,
                held_duffs: 0,
                held_reason: None,
            },
            coins: vec![10_000_000_000],
            chosen: Mutex::default(),
            chosen_reads: Mutex::default(),
            chosen_funded: Mutex::default(),
            receive: core_address(9).to_string(),
            platform: Mutex::new(Some(pool::PlatformPool {
                receive: own_platform(0),
                addresses: (0..3).map(own_platform).collect(),
            })),
            network: Network::Regtest,
            registration_off: false,
            fails: Mutex::new(None),
            spent: Mutex::new(Vec::new()),
            unresolved: Mutex::default(),
            reserved: Mutex::default(),
            loses_record: AtomicBool::new(false),
            rows: Mutex::default(),
            scan_finds: Mutex::new(None),
            scan_ledger: Mutex::default(),
            scanned_until: std::sync::atomic::AtomicU64::new(0),
            proved_at: std::sync::atomic::AtomicU64::new(0),
            missed: Mutex::default(),
            kept_unread: AtomicBool::new(false),
            sync: Mutex::new(SyncState {
                last_sync_at: Some(1_700_000_000),
                ..SyncState::default()
            }),
            unknown: Mutex::default(),
            uses_locks: AtomicBool::new(false),
            lock_rows: Mutex::default(),
            script: Mutex::new(Some(dashcore::ScriptBuf::new())),
            sign_next: Mutex::default(),
            signed: Mutex::default(),
            funds_next: Mutex::default(),
            probe: Mutex::new(None),
            probed: Mutex::default(),
            real_rows: false,
            consumed: AtomicBool::new(false),
            lib_errors: Mutex::default(),
            row_after: Mutex::default(),
            coin_reads: AtomicU32::new(0),
            permits: AtomicU32::new(0),
            hold: Mutex::new(None),
            no_peers: AtomicBool::new(false),
            startup_running: AtomicBool::new(false),
            spv_stopped: AtomicBool::new(false),
            drain: Mutex::default(),
            drain_built: Mutex::default(),
            drained: Mutex::default(),
            drain_claimed: Mutex::default(),
            drain_floors: Mutex::default(),
            core: Mutex::default(),
            fund_end: Mutex::default(),
            rest: Mutex::new(Some(pool::RestClock::default())),
            drops_rest: AtomicBool::new(false),
            hooks: AtomicBool::new(false),
            drops_artifact: AtomicBool::new(false),
            spent_hangs: AtomicBool::new(false),
            spent_probe: Mutex::default(),
            history_reads: AtomicU32::new(0),
            owner_unread: AtomicBool::new(false),
            scan_hangs: AtomicBool::new(false),
            scan_holds: AtomicBool::new(false),
            history_hangs: AtomicBool::new(false),
            history_takes: Mutex::default(),
            sent_unread: AtomicBool::new(false),
            rows_read: Mutex::default(),
            pool_fee: Mutex::default(),
            settle_fails: AtomicBool::new(false),
            settle_hangs: AtomicBool::new(false),
            links_hang: AtomicBool::new(false),
            links_fail: AtomicBool::new(false),
            settled_fails: AtomicBool::new(false),
            spent_reads: Mutex::default(),
            sent: Mutex::default(),
            spends: Mutex::default(),
            linked: Mutex::default(),
            spent_asked: Mutex::default(),
            partly_used: Mutex::default(),
            consumes: AtomicBool::new(false),
            tips: Mutex::default(),
            after_spend: Mutex::new(None),
            on_address_check: Mutex::new(None),
            address_checks: AtomicU32::new(0),
            fail_at: Mutex::new(None),
            own_core: Mutex::default(),
            unreadable_after_spend: AtomicBool::new(false),
            apply_hold: Mutex::default(),
            owns_hold: Mutex::default(),
            short_at_build: false,
            fund_hold: Mutex::default(),
            no_row_on_spend: AtomicBool::new(false),
            fee_fails_after_a_spend: AtomicBool::new(false),
        }
    }
}

impl FakeShielded {
    /// A funding whose lock `txid` over `inputs` was signed, then failed
    /// as `end`: recorded as its step's when the library tracked it.
    fn signed_and_failed(
        &self,
        end: FundEnd,
        txid: Txid,
        inputs: Vec<OutPoint>,
        sighashes: Vec<[u8; 32]>,
    ) -> FundError {
        if end.tracked() {
            let (session, wallet) = self.funder();
            session.leases.record_signed_locks(
                wallet,
                &[super::lease::StoredLock {
                    txid,
                    inputs,
                    sighashes: Some(sighashes),
                    built: true,
                }],
            );
        }
        end.error()
    }

    /// The session and wallet a shield's funding records its lock for.
    fn funder(&self) -> (Arc<NetworkSession>, crate::WalletId) {
        let funder = self.funder.lock().unwrap().clone();
        let (session, wallet) = funder.expect("a test that funds a shield");
        (session.upgrade().expect("the fixture's session"), wallet)
    }

    /// The real library of the funder's wallet (`real_rows`).
    async fn real(&self) -> pool::PwShielded {
        let (session, wallet) = self.funder();
        pool::PwShielded::open(&session, wallet).await.unwrap()
    }

    /// The funder's wallet's tracked row of `outpoint`.
    async fn row(&self, outpoint: OutPoint) -> Option<TrackedAssetLock> {
        let (session, wallet) = self.funder();
        let w = session.wallet(&wallet).await.unwrap();
        w.state().await.tracked_asset_locks.get(&outpoint).cloned()
    }

    /// Tracks `lock` as the library does: in the wallet's state and,
    /// through the session's store, in `wallet.sqlite`.
    async fn track(&self, lock: TrackedAssetLock, stored: bool) {
        let (session, wallet) = self.funder();
        let (outpoint, entry) = (lock.out_point, AssetLockEntry::from(&lock));
        let w = session.wallet(&wallet).await.unwrap();
        w.state_mut()
            .await
            .tracked_asset_locks
            .insert(outpoint, lock);
        if stored {
            let changes = PlatformWalletChangeSet {
                asset_locks: Some(AssetLockChangeSet {
                    asset_locks: [(outpoint, entry)].into(),
                    removed: Default::default(),
                }),
                ..Default::default()
            };
            (session.live().unwrap().store)
                .store(wallet.0, changes)
                .unwrap();
        }
    }

    /// Changes the real row of `outpoint` as `after` says.
    async fn change_row(&self, outpoint: OutPoint, after: RowAfter) {
        let Some(mut lock) = self.row(outpoint).await else {
            panic!("a tracked row of {outpoint}");
        };
        let chain = || {
            Some(AssetLockProof::Chain(ChainAssetLockProof::new(
                100,
                outpoint.into(),
            )))
        };
        (lock.status, lock.proof) = match after {
            RowAfter::Unchanged => return,
            RowAfter::Recovered => (AssetLockStatus::RecoveredFromChain, chain()),
            RowAfter::ChainLocked => (AssetLockStatus::ChainLocked, chain()),
            RowAfter::InstantSend => (
                AssetLockStatus::InstantSendLocked,
                Some(instant_proof(&lock.transaction)),
            ),
            RowAfter::Broadcast => (AssetLockStatus::Broadcast, None),
        };
        self.track(lock, true).await;
    }

    /// A library whose withdrawals pass the engine's hook steps in
    /// `session` for `wallet` ([`Self::dispatch_withdrawal`]).
    pub(crate) fn hooked_to(session: &Arc<NetworkSession>, wallet: crate::WalletId) -> Self {
        let lib = Self::default();
        *lib.funder.lock().unwrap() = Some((Arc::downgrade(session), wallet));
        lib.hooks.store(true, Ordering::SeqCst);
        lib
    }

    /// The transition the `n`th spend signs.
    pub(crate) fn st_hash(n: u8) -> [u8; 32] {
        [0xb0 + n; 32]
    }

    /// The hook's steps for the next transfer, as `EngineDispatch` takes
    /// them: the invoice's binding, then the artifact.
    async fn dispatch_transfer(&self) -> Result<(), SpendError> {
        let (session, wallet) = self.funder();
        let n = self.spent.lock().unwrap().len() as u8;
        let refused = |reason: String| {
            SpendError::Library(Box::new(PlatformWalletError::ShieldedDispatchRefused {
                reason,
            }))
        };
        (super::shielded_invoice::bind(&session, wallet, Self::st_hash(n)).await)
            .map_err(refused)?;
        let artifact = NewShieldedArtifact {
            source_account: 0,
            activity: [n; 32],
            origin: ArtifactOrigin::Dispatched,
            st_hash: Some(Self::st_hash(n)),
            kind: Some(ArtifactKind::Transfer),
            anchor: Some([7; 32]),
            identity_id: None,
            selected: vec![[n.wrapping_add(100); 32]],
            published: vec![[n.wrapping_add(100); 32]],
        };
        (session
            .leases
            .record_shielded_artifact(wallet, artifact)
            .await)
            .map(drop)
            .map_err(refused)
    }

    /// Spend `n` went out: the library marks its notes spent, and the wallet's
    /// store tells the journal.
    async fn proves(&self, n: u8) {
        if self.hooks.load(Ordering::SeqCst) {
            let (session, wallet) = self.funder();
            let spent = vec![[n.wrapping_add(100); 32]];
            (session.leases)
                .note_spent_nullifiers_off_thread(wallet, spent)
                .await;
        }
    }

    /// The hook's steps for the next withdrawal, as `EngineDispatch`
    /// takes them: the payout's accept, the artifact, the payment's rescan.
    /// A refusal is
    /// the library's `ShieldedDispatchRefused`, nothing sent.
    async fn dispatch_withdrawal(&self) -> Result<(), SpendError> {
        let (session, wallet) = self.funder();
        let refused_written = self.refused_written.load(Ordering::SeqCst) as u8;
        let n = self.spent.lock().unwrap().len() as u8 + refused_written;
        let st_hash = Self::st_hash(n);
        let kind = platform_wallet::wallet::shielded::ShieldedDispatchKind::Withdraw;
        let refused = |reason: String| {
            SpendError::Library(Box::new(PlatformWalletError::ShieldedDispatchRefused {
                reason,
            }))
        };
        if let Some(hook) = self.on_proof.lock().unwrap().take() {
            hook();
        }
        let named = (session.accept_payout_spend(wallet, &kind, st_hash).await).map_err(refused)?;
        if self.drops_artifact.load(Ordering::SeqCst) {
            return Err(refused("the artifact was not written".into()));
        }
        let artifact = NewShieldedArtifact {
            source_account: 0,
            activity: [n; 32],
            origin: ArtifactOrigin::Dispatched,
            st_hash: Some(st_hash),
            kind: Some(ArtifactKind::Withdraw),
            anchor: Some([7; 32]),
            identity_id: None,
            selected: vec![[n.wrapping_add(100); 32]],
            published: vec![[n.wrapping_add(100); 32]],
        };
        match session
            .leases
            .record_shielded_artifact(wallet, artifact)
            .await
        {
            Ok(true) => {
                if let Some(hook) = self.on_artifact.lock().unwrap().take() {
                    hook();
                }
                (session
                    .confirm_payout_dispatch(wallet, named, st_hash)
                    .await)
                    .map_err(refused)?;
                let Err(e) = super::payment_sync::hand_over(&session, wallet).await else {
                    return Ok(());
                };
                self.refused_written.fetch_add(1, Ordering::SeqCst);
                (session.leases)
                    .settle_shielded_artifact(
                        wallet,
                        st_hash,
                        dw_appdb::dispatch::ArtifactStatus::NotExecuted,
                        Some(("not_executed", Some("refused"))),
                        false,
                    )
                    .await
                    .unwrap();
                Err(refused(e))
            }
            other => Err(refused(format!("the artifact was not written: {other:?}"))),
        }
    }

    /// The next withdrawal's artifact write fails after the accept.
    pub(crate) fn drop_artifacts(&self) {
        self.drops_artifact.store(true, Ordering::SeqCst);
    }

    /// A failed send's notes stay held, as the pinned library leaves a
    /// hooked spend whose broadcast failed (`Unresolved(Cancelled)`).
    pub(crate) fn hold_failed(&self) {
        *self.after_failure.lock().unwrap() = AfterFailure::Held;
    }

    /// The addresses the withdrawals paid, in order.
    pub(crate) fn withdrawn_to(&self) -> Vec<String> {
        (self.spent().into_iter())
            .filter(|s| s.operation == "withdraw")
            .map(|s| s.to)
            .collect()
    }

    /// The full viewing keys of the key sets the spends were released.
    pub(crate) fn spent_fvks(&self) -> Vec<[u8; 96]> {
        self.spent().into_iter().map(|s| s.fvk).collect()
    }

    fn at(version: u32, refreshed: u32) -> Self {
        Self {
            version,
            refreshed,
            ..Self::default()
        }
    }

    fn spent(&self) -> Vec<Spent> {
        self.spent.lock().unwrap().clone()
    }

    pub(crate) fn fail_with(&self, e: PlatformWalletError) {
        *self.fails.lock().unwrap() = Some(e);
    }

    /// A spend under `keys`, which the adapter releases before the library
    /// runs (and so before its dispatch hook).
    fn spend(
        &self,
        keys: OrchardKeySet,
        account: u32,
        operation: &'static str,
        to: String,
        credits: u64,
        memo: &[u8],
    ) -> Result<(), SpendError> {
        if let Some(probe) = &*self.probe.lock().unwrap() {
            self.probed.lock().unwrap().push(probe());
        }
        // The 0-based index of this spend.
        let n = self.spent.lock().unwrap().len() as u8;
        {
            let mut fail_at = self.fail_at.lock().unwrap();
            if fail_at
                .as_ref()
                .is_some_and(|(at, _)| *at == usize::from(n))
            {
                let (_, e) = fail_at.take().unwrap();
                *self.fails.lock().unwrap() = Some(e);
            }
        }
        self.spent.lock().unwrap().push(Spent {
            operation,
            account,
            to: to.clone(),
            credits,
            memo: memo.to_vec(),
            fvk: keys.viewing_keys().to_fvk_bytes(),
        });
        if self.unreadable_after_spend.load(Ordering::SeqCst) {
            self.notes_unreadable.store(true, Ordering::SeqCst);
        }
        match self.fails.lock().unwrap().take() {
            Some(e) => {
                // The library arms its re-drive record and keeps the row
                // pending (`arm_redrive_record`).
                if matches!(e, PlatformWalletError::ShieldedSpendUnconfirmed { .. }) {
                    if self.consumes.load(Ordering::SeqCst) {
                        self.consume(operation, account, credits, false);
                    }
                    self.reserved.lock().unwrap().extend(reserved(n));
                    if !self.loses_record.load(Ordering::SeqCst) {
                        self.unresolved.lock().unwrap().push(unresolved(n));
                    }
                    let mut row = entry(Kind::Sent, credits, Status::Pending);
                    row.id = [n; 32];
                    self.rows.lock().unwrap().push(row);
                } else {
                    match *self.after_failure.lock().unwrap() {
                        AfterFailure::Free => {}
                        AfterFailure::Held => {
                            self.held.lock().unwrap().insert([n; 32]);
                            if self.consumes.load(Ordering::SeqCst) {
                                self.consume(operation, account, credits, false);
                            }
                        }
                        AfterFailure::Armed => {
                            self.reserved.lock().unwrap().extend(reserved(n));
                            self.unresolved.lock().unwrap().push(unresolved(n));
                        }
                        AfterFailure::Unreadable => {
                            self.held_unreadable.store(true, Ordering::SeqCst)
                        }
                        AfterFailure::StoredUnreadable => {
                            self.stored_unreadable.store(true, Ordering::SeqCst)
                        }
                    }
                }
                Err(SpendError::Library(Box::new(e)))
            }
            None => {
                if self.consumes.load(Ordering::SeqCst) {
                    let spent = self.consume(operation, account, credits, true);
                    if !self.no_row_on_spend.load(Ordering::SeqCst) {
                        let mut row = spend_row(operation, &to, credits);
                        row.id = [n.wrapping_add(150); 32];
                        row.spent_nullifiers = spent;
                        self.rows.lock().unwrap().push(row);
                    }
                }
                if let Some(after) = self.after_spend.lock().unwrap().as_mut() {
                    after(usize::from(n), self);
                }
                Ok(())
            }
        }
    }

    fn account_of(&self, note: &ShieldedNote) -> u32 {
        (self.tips.lock().unwrap().iter())
            .find(|(_, notes)| notes.contains(&note.nullifier))
            .map_or(dw_vault::SHIELDED_ACCOUNT, |(account, _)| *account)
    }

    /// Every free note, account 0's and each tip account's.
    fn free_now(&self) -> Vec<ShieldedNote> {
        let now = self.notes_now.lock().unwrap().clone();
        now.unwrap_or_else(|| self.notes.clone())
    }

    /// Takes the notes the library's selection takes for `credits` out of
    /// the free ones: spent (`spent`), or held for a spend it finishes.
    fn consume(&self, operation: &str, account: u32, credits: u64, spent: bool) -> Vec<[u8; 32]> {
        let kind = match operation {
            "withdraw" => ShieldedFeeKind::Withdrawal,
            "unshield" => ShieldedFeeKind::Unshield,
            _ => ShieldedFeeKind::Base,
        };
        let mut now = self.notes_now.lock().unwrap();
        let notes = now.clone().unwrap_or_else(|| self.notes.clone());
        let source: Vec<ShieldedNote> = (notes.iter())
            .filter(|n| self.account_of(n) == account)
            .cloned()
            .collect();
        let Ok((selected, _, _)) =
            super::shielded_bound::select(&source, credits, kind, version(self.version))
        else {
            return Vec::new();
        };
        let taken: HashSet<[u8; 32]> = selected.iter().map(|n| n.nullifier).collect();
        let mut all = self.all_notes.lock().unwrap();
        let mut every = all.clone().unwrap_or_else(|| notes.clone());
        for n in &notes {
            if !every.iter().any(|e| e.nullifier == n.nullifier) {
                every.push(n.clone());
            }
        }
        for n in every.iter_mut() {
            if spent && taken.contains(&n.nullifier) {
                n.is_spent = true;
            }
        }
        *all = Some(every);
        *now = Some(
            notes
                .into_iter()
                .filter(|n| !taken.contains(&n.nullifier))
                .collect(),
        );
        taken.into_iter().collect()
    }
}

/// The library's row of an own spend of `credits` by `operation` to `to`.
pub(super) fn spend_row(operation: &str, to: &str, credits: u64) -> ShieldedActivityEntry {
    let (kind, counterparty) = match operation {
        "withdraw" => (
            Kind::Withdrawal,
            Some(
                (to.parse::<Address<dashcore::address::NetworkUnchecked>>())
                    .unwrap()
                    .assume_checked()
                    .script_pubkey()
                    .to_bytes(),
            ),
        ),
        "unshield" => (
            Kind::Unshield,
            Some(PlatformAddress::from_bech32m_string(to).unwrap().to_bytes()),
        ),
        _ => (Kind::Sent, None),
    };
    ShieldedActivityEntry {
        counterparty,
        ..entry(kind, credits, Status::Confirmed)
    }
}

/// The reservations of the `n`th spend, unconfirmed: two notes, its
/// anchor, its activity row.
fn reserved(n: u8) -> [StalePendingSpend; 2] {
    [
        ([n.wrapping_add(100); 32], [7; 32], Some([n; 32]), None),
        ([n.wrapping_add(200); 32], [7; 32], Some([n; 32]), None),
    ]
}

/// The library's record of the `n`th spend, unconfirmed.
fn unresolved(n: u8) -> UnresolvedSpend {
    UnresolvedSpend {
        activity_id: hex::encode([n; 32]),
        transition: hex::encode(Sha256::digest([n; 8])),
        attempts: 0,
    }
}

impl ShieldedLib for FakeShielded {
    fn network(&self) -> Network {
        self.network
    }

    fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        let off =
            feature == crate::ExperimentalFeature::ShieldedRegistration && self.registration_off;
        !off && feature.default_for_core(self.network)
    }

    fn protocol_version(&self) -> u32 {
        self.version
    }

    async fn refresh_protocol_version(&self) -> u32 {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        let hook = self.on_refresh.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        self.refreshed
    }

    async fn asked_protocol_version(&self) -> Result<u32, PlatformError> {
        match self.silent.load(Ordering::SeqCst) {
            true => Err(PlatformError::Unavailable),
            false => Ok(self.refresh_protocol_version().await),
        }
    }

    async fn bind(&self) -> Result<ShieldedAccount, PlatformError> {
        Ok(if self.bound {
            ShieldedAccount::Bound
        } else {
            self.unbound_as
        })
    }

    async fn address(&self) -> Option<[u8; 43]> {
        self.bound.then(|| payee().to_raw_bytes())
    }

    async fn owns_address(&self, address: [u8; 43]) -> Option<bool> {
        crate::coins::pause_at(&self.owns_hold).await;
        let keys = OrchardKeySet::from_seed(&[7; 64], Network::Regtest, 0).unwrap();
        let ivk = keys.viewing_keys().incoming_viewing_key;
        let own = OrchardAddress::from_raw_bytes(&address)
            .is_ok_and(|a| ivk.diversifier_index(a.inner()).is_some());
        (self.bound && !self.owner_unread.load(Ordering::SeqCst)).then_some(own)
    }

    fn scanned_until(&self) -> u64 {
        self.scanned_until.load(Ordering::SeqCst)
    }

    fn note_missed(&self, rows: Vec<[u8; 32]>) {
        let at = self.proved_at.load(Ordering::SeqCst);
        let mut missed = self.missed.lock().unwrap();
        for id in rows.into_iter().filter(|_| at > 0) {
            missed.entry(id).or_insert(at);
        }
    }

    fn missed(&self) -> HashMap<[u8; 32], u64> {
        self.missed.lock().unwrap().clone()
    }

    async fn kept_rows(&self) -> pool::KeptRows {
        pool::KeptRows {
            rows: self.kept.clone(),
            unread: self.kept_unread.load(Ordering::SeqCst),
            ..Default::default()
        }
    }

    async fn ledger(&self) -> Result<Option<Ledger>, PlatformError> {
        if self.scan_holds.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.ledger_missing_after_scan.load(Ordering::SeqCst)
            && self.syncs.load(Ordering::SeqCst) > 0
        {
            return Ok(None);
        }
        Ok(self.scan_ledger.lock().unwrap().or(self.ledger))
    }

    async fn unspent(&self) -> Result<Vec<ShieldedNote>, PlatformError> {
        Ok((self.free_now().into_iter())
            .filter(|n| self.account_of(n) == dw_vault::SHIELDED_ACCOUNT)
            .collect())
    }

    async fn accounts(&self) -> Vec<u32> {
        let tips = self
            .tips
            .lock()
            .unwrap()
            .keys()
            .copied()
            .collect::<Vec<_>>();
        std::iter::once(dw_vault::SHIELDED_ACCOUNT)
            .chain(tips)
            .collect()
    }

    async fn spend_sources(
        &self,
    ) -> Result<std::collections::BTreeMap<u32, Vec<ShieldedNote>>, PlatformError> {
        if let Some(run) = self.on_sources.lock().unwrap().take() {
            run();
        }
        let mut sources = std::collections::BTreeMap::new();
        for account in self.accounts().await {
            sources.insert(account, Vec::new());
        }
        for n in self.free_now() {
            sources.entry(self.account_of(&n)).or_default().push(n);
        }
        Ok(sources)
    }

    async fn activity(
        &self,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<ShieldedActivityEntry>, PlatformError> {
        let rows = self.rows.lock().unwrap().clone();
        Ok((rows.iter().chain(&self.activity))
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn sync_within(&self, limit: std::time::Duration) -> pool::PassOutcome {
        if self.scan_hangs.load(Ordering::SeqCst) {
            self.scan_holds.store(true, Ordering::SeqCst);
            tokio::time::sleep(limit).await;
            return pool::PassOutcome::Stopped;
        }
        (tokio::time::timeout(limit, self.sync_now()).await).unwrap_or(pool::PassOutcome::Stopped)
    }

    async fn sync_now(&self) -> pool::PassOutcome {
        self.syncs.fetch_add(1, Ordering::SeqCst);
        if let Some(on_sync) = self.on_sync.lock().unwrap().take() {
            on_sync();
        }
        if let Some(ledger) = self.scan_ledger.lock().unwrap().as_mut() {
            ledger.synced_index = ledger.synced_index.or(Some(1));
        }
        if let Some(found) = self.scan_finds.lock().unwrap().take() {
            self.unresolved.lock().unwrap().clear();
            for row in self.rows.lock().unwrap().iter_mut() {
                row.status = found;
            }
        }
        if self.sync_success.load(Ordering::SeqCst) {
            pool::PassOutcome::Ran
        } else {
            pool::PassOutcome::RanUnscanned
        }
    }

    fn refresh_later(&self) {
        self.refreshes_later.fetch_add(1, Ordering::SeqCst);
    }

    fn sync_state(&self) -> SyncState {
        *self.sync.lock().unwrap()
    }

    fn prover_ready(&self) -> bool {
        true
    }

    async fn transfer(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &OrchardAddress,
        credits: u64,
        memo: [u8; 36],
    ) -> Result<(), SpendError> {
        let to = to.to_bech32m_string(Network::Regtest);
        let keys = permit.shielded_account_keys(account)?;
        let n = self.spent.lock().unwrap().len() as u8;
        if self.hooks.load(Ordering::SeqCst) {
            self.dispatch_transfer().await?;
        }
        self.spend(keys, account, "transfer", to, credits, &memo)?;
        self.proves(n).await;
        Ok(())
    }

    async fn withdraw(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &Address,
        credits: u64,
    ) -> Result<(), SpendError> {
        let keys = permit.shielded_account_keys(account)?;
        let refused_written = self.refused_written.load(Ordering::SeqCst) as u8;
        let n = self.spent.lock().unwrap().len() as u8 + refused_written;
        if self.hooks.load(Ordering::SeqCst) {
            self.dispatch_withdrawal().await?;
        }
        self.spend(keys, account, "withdraw", to.to_string(), credits, &[])?;
        self.proves(n).await;
        Ok(())
    }

    async fn receive_address(&self) -> Result<String, PlatformError> {
        self.issued.fetch_add(1, Ordering::SeqCst);
        let hook = self.on_receive_address.lock().unwrap().take();
        if let Some(hook) = hook {
            hook(self);
        }
        Ok(self.receive.clone())
    }

    async fn owns_core_address(&self, address: &Address) -> Result<bool, PlatformError> {
        let n = self.address_checks.fetch_add(1, Ordering::SeqCst) as usize;
        if let Some(check) = self.on_address_check.lock().unwrap().as_mut() {
            check(n, self);
        }
        let address = address.to_string();
        Ok(address == self.receive || self.own_core.lock().unwrap().contains(&address))
    }

    fn transition_fee(
        &self,
        kind: ShieldedFeeKind,
        notes: usize,
        gross: u64,
        version: &PlatformVersion,
    ) -> Result<u64, ShieldedError> {
        if self.fee_fails_after_a_spend.load(Ordering::SeqCst)
            && !self.spent.lock().unwrap().is_empty()
        {
            return Err(PlatformError::Internal {
                detail: "the fee could not be read".into(),
            }
            .into());
        }
        super::shielded_bound::fee(kind, notes, gross, version)
    }

    async fn owns_platform_address(
        &self,
        address: &PlatformAddress,
    ) -> Result<bool, PlatformError> {
        let pool = self.platform.lock().unwrap().clone();
        let pool = pool.ok_or(PlatformError::Storage {
            detail: "the payment account could not be read".into(),
        })?;
        Ok(pool.addresses.contains(address))
    }

    async fn activity_ids(&self) -> Result<HashSet<[u8; 32]>, PlatformError> {
        let rows = self.rows.lock().unwrap().clone();
        Ok((rows.iter().chain(&self.activity)).map(|r| r.id).collect())
    }

    async fn unshield(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &PlatformAddress,
        credits: u64,
    ) -> Result<(), SpendError> {
        self.spend(
            permit.shielded_account_keys(account)?,
            account,
            "unshield",
            platform_text(*to),
            credits,
            &[],
        )
    }

    async fn identity_create(
        &self,
        permit: &CallPermit,
        create: &pool::ShieldedCreate,
    ) -> Result<(), SpendError> {
        permit.identity_signer(&[create.index])?;
        let hook = self.create_hook.lock().unwrap().clone();
        if let Some(hook) = hook
            && let Err(reason) = hook().await
        {
            return Err(SpendError::Library(Box::new(
                PlatformWalletError::ShieldedDispatchRefused { reason },
            )));
        }
        self.spend(
            permit.shielded_keys()?,
            dw_vault::SHIELDED_ACCOUNT,
            "identity_create",
            platform_text(create.fallback),
            create.denomination,
            &[],
        )
    }

    async fn pool_notes(&self) -> Option<u64> {
        *self.pool_notes.lock().unwrap()
    }

    async fn platform_pool(&self) -> Result<pool::PlatformPool, PlatformError> {
        (self.platform.lock().unwrap().clone()).ok_or(PlatformError::Storage {
            detail: "the payment account could not be read".into(),
        })
    }

    fn shield_fee(&self) -> Result<u64, PlatformError> {
        let fee = *self.pool_fee.lock().unwrap();
        let rules = PlatformVersion::get(self.protocol_version()).unwrap();
        Ok(fee.unwrap_or_else(|| pool::shield_pool_fee(rules).unwrap()))
    }

    async fn shield_locks(&self) -> Vec<LockInfo> {
        if self.real_rows {
            let mut rows = self.real().await.shield_locks().await;
            match *self.rows_read.lock().unwrap() {
                None => {}
                Some(None) => rows.clear(),
                Some(Some(status)) => rows.iter_mut().for_each(|row| row.status = status),
            }
            return rows;
        }
        (self.shield_lock_rows().await.into_iter())
            .map(|l| l.info)
            .collect()
    }

    async fn shield_lock_rows(&self) -> Vec<super::unfinished_locks::KindLock> {
        if self.real_rows {
            return self.real().await.shield_lock_rows().await;
        }
        if let Some(rows) = &*self.lock_rows.lock().unwrap() {
            return rows.clone();
        }
        let funded = self.funded.lock().unwrap().clone();
        let infos: Vec<LockInfo> = self.locks.iter().cloned().chain(funded).collect();
        let outputs = |txid: Txid| infos.iter().filter(|l| l.outpoint.txid == txid).count();
        (infos.iter())
            .map(|l| super::unfinished_locks::KindLock {
                info: l.clone(),
                proof: l.status.has_proof(),
                credit_outputs: outputs(l.outpoint.txid),
            })
            .collect()
    }

    fn own_locks(&self) -> Option<HashSet<Txid>> {
        if self.real_rows {
            let (session, wallet) = self.funder();
            return session.leases.shield_lock_txids(wallet);
        }
        // A lock a shield step here funded is the journal's, as the real
        // funding records it.
        let funded = self.funded.lock().unwrap().clone();
        (self.own.clone()).map(|own| {
            own.into_iter()
                .chain(funded.iter().map(|l| l.outpoint.txid))
                .collect()
        })
    }

    async fn unknown_locks(&self) -> HashSet<Txid> {
        if self.real_rows {
            return self.real().await.unknown_locks().await;
        }
        self.unknown.lock().unwrap().clone()
    }

    async fn mark_unknown(&self, txid: Txid) {
        if self.real_rows {
            return self.real().await.mark_unknown(txid).await;
        }
        self.unknown.lock().unwrap().insert(txid);
    }

    /// The field's, and with a funder the session's own records.
    async fn partly_used(&self) -> Result<HashSet<OutPoint>, PlatformError> {
        if self.real_rows {
            return self.real().await.partly_used().await;
        }
        let mut out = self.partly_used.lock().unwrap().clone();
        let funder = self.funder.lock().unwrap().clone();
        if let Some((session, wallet)) = funder.and_then(|(s, w)| Some((s.upgrade()?, w))) {
            let kind = crate::platform::unfinished_locks::LockKindId::Shielded;
            let kept = crate::platform::unfinished_locks::remaining_of(&session, wallet, kind);
            out.extend(kept.await?.into_keys());
        }
        Ok(out)
    }

    async fn recorded_settled(&self) -> Result<HashSet<Txid>, PlatformError> {
        if self.settled_fails.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable);
        }
        if self.real_rows {
            return self.real().await.recorded_settled().await;
        }
        Ok(self.settled.lock().unwrap().clone())
    }

    async fn spent(&self, outpoint: OutPoint) -> SpentRead {
        self.spent_asked.lock().unwrap().push(outpoint);
        if self.spent_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let probe = self.spent_probe.lock().unwrap().take();
        if let Some(probe) = probe {
            probe();
        }
        (self.spent_reads.lock().unwrap().get(&outpoint)).map_or(SpentRead::Unspent, |r| *r)
    }

    async fn settle(&self, txid: Txid) -> Result<(), PlatformError> {
        self.settles.lock().unwrap().push(txid);
        if self.settle_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.settle_fails.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable);
        }
        if self.real_rows {
            return self.real().await.settle(txid).await;
        }
        self.settled.lock().unwrap().insert(txid);
        Ok(())
    }

    async fn hooked(&self) -> bool {
        if let Some(answer) = self.hook_reads.lock().unwrap().pop_front() {
            return answer;
        }
        !self.unhooked.load(Ordering::SeqCst)
    }

    fn keyset_spends(&self) -> bool {
        !(self.no_keyset.load(Ordering::SeqCst) || self.no_keyset_spends.load(Ordering::SeqCst))
    }

    async fn rest_clock(&self) -> Result<pool::RestClock, PlatformError> {
        (self.rest.lock().unwrap().clone()).ok_or(PlatformError::Storage {
            detail: "the rest clock cannot be read".into(),
        })
    }

    async fn record_rest(
        &self,
        seen: Vec<[u8; 32]>,
        (at, now): (u64, u64),
        scanned: bool,
    ) -> Result<(), PlatformError> {
        let mut rest = self.rest.lock().unwrap();
        let clock = rest.as_mut().ok_or(PlatformError::Unavailable)?;
        if self.drops_rest.load(Ordering::SeqCst) {
            return Ok(());
        }
        let at = if clock.scanned { now } else { at };
        for cmx in seen {
            clock.seen.entry(cmx).or_insert(at);
        }
        clock.scanned |= scanned;
        Ok(())
    }

    async fn held_spends(&self) -> Result<HashSet<[u8; 32]>, PlatformError> {
        if self.held_unreadable.load(Ordering::SeqCst) {
            return Err(PlatformError::Internal {
                detail: "the dispositions cannot be read".into(),
            });
        }
        Ok(self.held.lock().unwrap().clone())
    }

    async fn ack_spend(&self, st_hash: [u8; 32]) -> Result<bool, PlatformError> {
        self.acks.lock().unwrap().push(st_hash);
        Ok(self.held.lock().unwrap().remove(&st_hash))
    }

    async fn holds(&self) -> Result<Vec<pool::Hold>, PlatformError> {
        if self.held_unreadable.load(Ordering::SeqCst) {
            return Err(PlatformError::Internal {
                detail: "the dispositions cannot be read".into(),
            });
        }
        Ok(self.holds.lock().unwrap().clone())
    }

    async fn core_legs(&self) -> CoreLegs {
        self.legs.clone()
    }

    async fn paying_locks(&self) -> Vec<CoreLeg> {
        self.paying.clone()
    }

    async fn all_notes(&self) -> Result<Vec<ShieldedNote>, PlatformError> {
        self.notes_reads.fetch_add(1, Ordering::SeqCst);
        // Taken out first: a hook may itself read the notes, on another thread.
        let hook = self.on_notes_read.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        if self.notes_unreadable.load(Ordering::SeqCst) {
            return Err(PlatformError::Internal {
                detail: "the notes cannot be read".into(),
            });
        }
        let all = self.all_notes.lock().unwrap().clone();
        Ok(all.unwrap_or_else(|| self.notes.clone()))
    }

    async fn sent_notes(&self) -> Result<Vec<ShieldedOutgoingNote>, PlatformError> {
        if self.sent_unread.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable);
        }
        Ok(self.sent.lock().unwrap().clone())
    }

    async fn known_history(&self) -> Result<pool::KnownHistory, PlatformError> {
        self.history_reads.fetch_add(1, Ordering::SeqCst);
        if self.history_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let takes = *self.history_takes.lock().unwrap();
        tokio::time::sleep(takes).await;
        let spends = self.spends.lock().unwrap().clone();
        Ok((self.activity(0, u32::MAX).await?, spends))
    }

    async fn linked_payments(&self) -> Result<Vec<(Txid, [u8; 32])>, PlatformError> {
        if self.links_hang.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.links_fail.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable);
        }
        if self.real_rows {
            return self.real().await.linked_payments().await;
        }
        let linked = self.linked.lock().unwrap();
        Ok(linked.iter().map(|(txid, row)| (*txid, row.id)).collect())
    }

    async fn link_payment(
        &self,
        txid: Txid,
        row: ShieldedActivityEntry,
    ) -> Result<(), PlatformError> {
        self.linked.lock().unwrap().push((txid, row.clone()));
        if self.real_rows {
            return self.real().await.link_payment(txid, row).await;
        }
        Ok(())
    }

    async fn unresolved(&self) -> Result<Vec<UnresolvedSpend>, PlatformError> {
        if self.stored_unreadable.load(Ordering::SeqCst) {
            return Err(PlatformError::Internal {
                detail: "the stored spends cannot be read".into(),
            });
        }
        Ok(self.unresolved.lock().unwrap().clone())
    }

    async fn reservations(&self) -> Result<Vec<StalePendingSpend>, PlatformError> {
        Ok(self.reserved.lock().unwrap().clone())
    }

    async fn coin_values(&self) -> Result<Vec<u64>, PlatformError> {
        self.coin_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.coins.clone())
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        Ok(self.spendable)
    }

    async fn fee_bound(&self, _duffs: u64) -> Result<u64, PlatformError> {
        Ok(LOCK_FEE)
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        *self.hold.lock().unwrap()
    }

    fn no_peers(&self) -> bool {
        self.no_peers.load(Ordering::SeqCst)
    }

    fn startup_running(&self) -> bool {
        self.startup_running.load(Ordering::SeqCst)
    }

    fn spv_running(&self) -> bool {
        !self.spv_stopped.load(Ordering::SeqCst)
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        duffs: u64,
    ) -> Result<CallPermit, FundError> {
        self.permits.fetch_add(1, Ordering::SeqCst);
        let (session, _) = self.funder();
        let fence =
            (session.coin_fence(lease.wallet).await).map_err(|e| FundError::Refused(e.into()))?;
        (session
            .funding_call_permit(lease, step.clone(), duffs, step, key, fence)
            .await)
            .map_err(FundError::Refused)
    }

    /// A new lock of the wallet's coins (input `0x66…:n`), signed by the
    /// permit's funding signer and recorded as the step's own, proved; with
    /// `real_rows` also the library's tracked row, in the wallet's state
    /// only while the call runs (the session's store refuses a lock its
    /// call's signatures do not cover yet).
    async fn fund(&self, duffs: u64, permit: &CallPermit) -> Result<OutPoint, FundError> {
        crate::coins::pause_at(&self.fund_hold).await;
        if self.short_at_build {
            return Err(FundError::Insufficient {
                needed: duffs + self.fee_bound(duffs).await.unwrap(),
                available: 0,
            });
        }
        let n = self.funded.lock().unwrap().len() as u8 + 0x70;
        let (inputs, script) = match self.funds_next.lock().unwrap().take() {
            Some((inputs, script)) => (inputs, Some(script)),
            None => (
                vec![OutPoint::new(
                    Txid::from_byte_array([0x66; 32]),
                    u32::from(n),
                )],
                None,
            ),
        };
        let end = self.fund_end.lock().unwrap().take();
        if let Some(end) = end.filter(|e| *e != FundEnd::ProofTimeout) {
            let txid = Txid::from_byte_array([n; 32]);
            permit.note_signed(txid.to_byte_array());
            return Err(self.signed_and_failed(end, txid, inputs, vec![txid.to_byte_array()]));
        }
        let timeout = end == Some(FundEnd::ProofTimeout);
        assert!(
            !timeout || self.real_rows,
            "a proof timeout needs real rows"
        );
        let outpoint = if self.real_rows {
            use dashcore::transaction::special_transaction::TransactionPayload;
            let mut transaction = lock_transaction(n);
            transaction.input = (inputs.iter())
                .map(|&previous_output| dashcore::TxIn {
                    previous_output,
                    ..Default::default()
                })
                .collect();
            if let (Some(script), Some(TransactionPayload::AssetLockPayloadType(payload))) =
                (&script, &mut transaction.special_transaction_payload)
            {
                payload.credit_outputs[0].script_pubkey = script.clone();
            }
            let outpoint = OutPoint::new(transaction.txid(), 0);
            let (proof, status) = if timeout {
                (None, AssetLockStatus::Broadcast)
            } else {
                (
                    Some(instant_proof(&transaction)),
                    AssetLockStatus::InstantSendLocked,
                )
            };
            let row = TrackedAssetLock {
                operation_id: None,
                shielded_recipient: None,
                identity_recipient: None,
                minimum_recipient_credits: None,
                platform_address_recipients: None,
                out_point: outpoint,
                proof,
                transaction,
                account_index: 0,
                funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
                identity_index: 0,
                amount: duffs,
                status,
            };
            self.track(row, timeout).await;
            outpoint
        } else {
            OutPoint::new(Txid::from_byte_array([n; 32]), 0)
        };
        let (session, wallet) = self.funder();
        let sighash = outpoint.txid.to_byte_array();
        permit.note_signed(sighash);
        session.leases.record_signed_locks(
            wallet,
            &[super::lease::StoredLock {
                txid: outpoint.txid,
                inputs,
                sighashes: Some(vec![sighash]),
                built: true,
            }],
        );
        self.funded.lock().unwrap().push(LockInfo {
            outpoint,
            amount: duffs,
            ..lock(n, LockStatus::InstantSendLocked)
        });
        match end {
            Some(end) => Err(end.error()),
            None => Ok(outpoint),
        }
    }

    async fn wait_proof(&self, _: OutPoint, _: Duration) -> Result<(), FundError> {
        self.proof_waits.fetch_add(1, Ordering::SeqCst);
        crate::coins::pause_at(&self.proof_hold).await;
        if self.proof_comes.load(Ordering::SeqCst) {
            return Ok(());
        }
        Err(FundError::Refused(PlatformError::Unavailable))
    }

    async fn credit_script(&self, outpoint: OutPoint) -> Option<dashcore::ScriptBuf> {
        if self.real_rows {
            return self.real().await.credit_script(outpoint).await;
        }
        self.script.lock().unwrap().clone()
    }

    /// Signs with `sign_next` through the shield's own `Witnessed` wrapper,
    /// as the library's transition does, then answers as scripted.
    async fn apply<S>(
        &self,
        outpoint: OutPoint,
        recipient: Option<pool::ShieldRecipient>,
        signer: &S,
    ) -> Result<Applied, PlatformError>
    where
        S: key_wallet::ExtendedPubKeySigner
            + key_wallet::Signer<Error = dw_vault::SignerError>
            + Send
            + Sync,
    {
        self.recipients
            .lock()
            .unwrap()
            .push(recipient.map(|to| to.address));
        self.applied.lock().unwrap().push(outpoint);
        if self.uses_locks.load(Ordering::SeqCst) {
            (self.spent_reads.lock().unwrap()).insert(outpoint, SpentRead::Consumed);
        }
        if self.real_rows {
            let after = std::mem::take(&mut *self.row_after.lock().unwrap());
            self.change_row(outpoint, after).await;
        }
        let witnessed = pool::Witnessed::new(signer);
        let paths = std::mem::take(&mut *self.sign_next.lock().unwrap());
        for path in &paths {
            let signed = key_wallet::Signer::sign_ecdsa(&witnessed, path, [7; 32]).await;
            self.signed.lock().unwrap().push(signed.is_ok());
        }
        crate::coins::pause_at(&self.apply_hold).await;
        if self.consumed.swap(false, Ordering::SeqCst) {
            // As platform-wallet answers it, mapped by the real function.
            let consumed = PlatformWalletError::AssetLockAlreadyConsumed(outpoint);
            return pool::applied_from(Err(consumed), outpoint, true);
        }
        if let Some(e) = self.lib_errors.lock().unwrap().pop_front() {
            return pool::applied_from(Err(e), outpoint, true);
        }
        let answer = (self.applies.lock().unwrap().take()).expect("a scripted apply");
        *self.applies.lock().unwrap() = self.queued.lock().unwrap().pop_front();
        answer
    }

    async fn drain_coins(
        &self,
        _: &crate::coins::CoinFence,
    ) -> Result<Vec<DrainCoin>, ShieldedError> {
        Ok(self.drain.lock().unwrap().clone())
    }

    async fn fund_drain(
        &self,
        coins: &[DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        self.drain_lock((coins, total_duffs), minimum_lock_duffs, permit, false)
            .await
    }

    async fn core_coins(
        &self,
        _: &crate::coins::CoinFence,
    ) -> Result<super::core_max::CoreCoins, PlatformError> {
        Ok(self.core.lock().unwrap().clone())
    }

    async fn fund_core_max(
        &self,
        coins: &[DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        self.drain_lock((coins, total_duffs), minimum_lock_duffs, permit, true)
            .await
    }

    async fn chosen_coins(
        &self,
        _: &crate::coins::CoinFence,
        chosen: &[OutPoint],
        hold: bool,
    ) -> Result<super::coin_choice::ChosenCoins, PlatformError> {
        (self.chosen_reads.lock().unwrap()).push((chosen.to_vec(), hold));
        let known = self.chosen.lock().unwrap().coins.clone();
        let mut read = super::coin_choice::ChosenCoins::default();
        for outpoint in super::coin_choice::distinct(chosen) {
            match known.iter().find(|(o, _)| *o == outpoint) {
                Some(coin) => read.coins.push(*coin),
                None => read.unusable += 1,
            }
        }
        Ok(read)
    }

    async fn fund_chosen(
        &self,
        coins: &[OutPoint],
        duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        (self.chosen_funded.lock().unwrap()).push((coins.to_vec(), duffs));
        self.fund(duffs, permit).await
    }
}

impl FakeShielded {
    /// A new lock of the planned coins (or `drain_built`'s), shown to the
    /// permit's drain signer as the library's builder shows it, then each
    /// input signed through it over a sighash of the whole transaction, as
    /// `SIGHASH_ALL` commits to every input and output and the payload,
    /// recorded under its own txid as the step's lock, proved. A signer's
    /// refusal fails the build, as the library's does: nothing is stored.
    pub(super) async fn drain_lock(
        &self,
        (coins, total_duffs): (&[DrainCoin], u64),
        minimum_lock_duffs: u64,
        permit: &CallPermit,
        instant_locked: bool,
    ) -> Result<OutPoint, FundError> {
        self.drain_floors.lock().unwrap().push(minimum_lock_duffs);
        let (session, wallet) = self.funder();
        self.drain_claimed.lock().unwrap().push(matches!(
            session.coinjoin.claim_sweep(wallet),
            Err(crate::coinjoin::CoinJoinFailure::MoveRunning)
        ));
        let signer = drain::drain_signer(
            permit,
            coins,
            total_duffs,
            minimum_lock_duffs,
            fake_credit_script(),
            instant_locked,
        )?;
        let built = (self.drain_built.lock().unwrap().clone()).unwrap_or_else(|| coins.to_vec());
        let (tx, sighashes) = sign_fake_drain(&signer, permit, &built).await?;
        let n = self.funded.lock().unwrap().len() as u8 + 0x90;
        let outpoint = OutPoint::new(tx.txid(), 0);
        let inputs: Vec<OutPoint> = coins.iter().map(|c| c.outpoint).collect();
        if let Some(end) = self.fund_end.lock().unwrap().take() {
            return Err(self.signed_and_failed(end, outpoint.txid, inputs, sighashes));
        }
        session.leases.record_signed_locks(
            wallet,
            &[super::lease::StoredLock {
                txid: outpoint.txid,
                inputs: inputs.clone(),
                sighashes: Some(sighashes),
                built: true,
            }],
        );
        self.drained.lock().unwrap().push(inputs);
        self.funded.lock().unwrap().push(LockInfo {
            outpoint,
            amount: total_duffs,
            ..lock(n, LockStatus::InstantSendLocked)
        });
        Ok(outpoint)
    }
}

/// The library's drain build of `built` ([`fake_drain_build`]) shown to
/// the drain `signer` as the library's builder shows it, then each input
/// signed through it over a sighash of the whole transaction, as
/// `SIGHASH_ALL` commits to every input and output and the payload. A
/// refusal fails the build, as the library's does.
pub(super) async fn sign_fake_drain(
    signer: &super::signers::CountingFundingSigner,
    permit: &CallPermit,
    built: &[DrainCoin],
) -> Result<(dashcore::Transaction, Vec<[u8; 32]>), FundError> {
    let (tx, utxos) = fake_drain_build(built);
    if key_wallet::Signer::approve_inputs(signer, &tx, &utxos)
        .await
        .is_err()
        && let Some(refusal) = signer.drain_refusal()
    {
        return Err(drain::drain_refused(permit, refusal));
    }
    let unsigned = dashcore::consensus::serialize(&tx);
    let mut sighashes = Vec::new();
    for (i, coin) in built.iter().enumerate() {
        let sighash: [u8; 32] = Sha256::new()
            .chain_update(&unsigned)
            .chain_update((i as u32).to_le_bytes())
            .finalize()
            .into();
        if let Err(e) = key_wallet::Signer::sign_ecdsa(signer, &coin.path, sighash).await {
            return Err(match signer.drain_refusal() {
                Some(refusal) => drain::drain_refused(permit, refusal),
                None if signer.capped() => FundError::TooManyInputs {
                    max: MAX_LOCK_INPUTS as u64,
                },
                None => FundError::NotSent(PlatformError::Internal {
                    detail: format!("the drain's signer refused: {e}"),
                }),
            });
        }
        sighashes.push(sighash);
    }
    Ok((tx, sighashes))
}

/// The credit script of the fake's drain locks.
pub(super) fn fake_credit_script() -> dashcore::ScriptBuf {
    dashcore::ScriptBuf::new_p2pkh(&PubkeyHash::from_byte_array([0x5c; 20]))
}

/// The library's drain lock of `coins` as its builder hands it to the
/// signer: every coin in, one burn of Σ − the fee bound, one credit of it
/// to [`fake_credit_script`]; and the coins as the wallet's UTXOs.
fn fake_drain_build(coins: &[DrainCoin]) -> (dashcore::Transaction, Vec<key_wallet::Utxo>) {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;
    let utxos: Vec<key_wallet::Utxo> = (coins.iter())
        .map(|c| {
            let address = Address::p2pkh(
                &dashcore::PublicKey::from_slice(&[2; 33]).unwrap(),
                Network::Testnet,
            );
            let txout = dashcore::TxOut {
                value: c.value,
                script_pubkey: address.script_pubkey(),
            };
            let mut u = key_wallet::Utxo::new(c.outpoint, txout, address, 100, false);
            u.is_confirmed = c.confirmed;
            u.is_instantlocked = !c.confirmed;
            u
        })
        .collect();
    let total: u64 = coins.iter().map(|c| c.value).sum();
    let credit = total.saturating_sub(crate::fees::asset_lock_drain_fee(coins.len()));
    let tx = dashcore::Transaction {
        version: 3,
        lock_time: 0,
        input: (coins.iter())
            .map(|c| dashcore::TxIn {
                previous_output: c.outpoint,
                ..Default::default()
            })
            .collect(),
        output: vec![dashcore::TxOut {
            value: credit,
            script_pubkey: dashcore::ScriptBuf::new_op_return(&[]),
        }],
        special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
            AssetLockPayload {
                version: 1,
                credit_outputs: vec![dashcore::TxOut {
                    value: credit,
                    script_pubkey: fake_credit_script(),
                }],
            },
        )),
    };
    (tx, utxos)
}

fn run<T: Send + 'static, Fut>(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    body: impl FnOnce(Arc<NetworkSession>, Arc<FakeShielded>) -> Fut,
) -> T
where
    Fut: std::future::Future<Output = T> + Send + 'static,
{
    let fut = body(Arc::clone(&fx.s), Arc::clone(lib));
    fx.engine.block_on(fut)
}

fn code<T: std::fmt::Debug>(r: Result<T, ShieldedError>) -> &'static str {
    r.unwrap_err().code()
}

fn version(v: u32) -> &'static PlatformVersion {
    PlatformVersion::get(v).unwrap()
}

/// The library's fee for a spend of `credits` from the default notes.
fn fee_of(credits: u64, kind: ShieldedFeeKind) -> u64 {
    let notes = FakeShielded::default().notes;
    select_notes_with_fee(&notes, credits, 2, kind, version(LATEST))
        .unwrap()
        .2
}

#[test]
fn the_activation_is_platforms_and_testnet_and_mainnet_are_past_it() {
    assert_eq!(SHIELDED_ACTIVATION_VERSION, 12);
    for network in [DashNetwork::Mainnet, DashNetwork::Testnet] {
        let starts_at = crate::platform::protocol::public_network_version(&network).unwrap();
        assert!(starts_at.protocol_version >= SHIELDED_ACTIVATION_VERSION);
    }
}

/// Below the activation every call but the status refuses
/// `shielded.not_active` after one proved read; a proved version at or
/// above it opens them; a held version above it reads nothing.
#[test]
fn the_gate_refuses_below_the_activation_after_a_proved_read() {
    let fx = Fixture::new(0);
    let below = Arc::new(FakeShielded::at(11, 11));
    let status = run(&fx, &below, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(!status.active);
    assert_eq!(
        (status.protocol_version, status.activation_version),
        (11, 12)
    );
    assert!(!status.ready && status.balance == 0 && status.pending_shields.is_empty());
    assert_eq!(
        below.refreshes.load(Ordering::SeqCst),
        0,
        "the status reads none"
    );

    let wallet = fx.wallet;
    let refused = run(&fx, &below, move |s, lib| async move {
        let lib = &*lib;
        vec![
            code(pool::receive_address(lib).await),
            code(pool::history(lib, 0, 10).await),
            code(pool::send_quote(lib, &payee_text(), 1).await),
            code(pool::unshield_quote(lib, 1, None).await),
            code(pool::shield_quote(&s, wallet, lib, 1).await),
            code(pool::sync(&s, lib).await),
        ]
    });
    assert!(
        refused.iter().all(|c| *c == "shielded.not_active"),
        "{refused:?}"
    );
    assert_eq!(below.refreshes.load(Ordering::SeqCst), 6);

    let proved = Arc::new(FakeShielded::at(11, 12));
    run(&fx, &proved, |_, lib| async move {
        pool::receive_address(&*lib).await.unwrap()
    });
    assert_eq!(proved.refreshes.load(Ordering::SeqCst), 1);

    let held = Arc::new(FakeShielded::at(12, 0));
    run(&fx, &held, |_, lib| async move {
        pool::receive_address(&*lib).await.unwrap()
    });
    assert_eq!(held.refreshes.load(Ordering::SeqCst), 0);
}

/// A shield from the Platform addresses passes the pool's gates before
/// anything else (C-routes C1-6): active after a proved read, then the
/// account's viewing keys bound; its rules are the proved version's.
#[test]
fn the_platform_shield_gate_is_active_then_bound() {
    let fx = Fixture::new(0);
    let gate = |lib: FakeShielded| {
        run(&fx, &Arc::new(lib), |_, lib| async move {
            (pool::platform_shield_gate(&*lib).await).map(|v| v.protocol_version)
        })
    };
    let below_unbound = FakeShielded {
        bound: false,
        ..FakeShielded::at(11, 11)
    };
    assert_eq!(code(gate(below_unbound)), "shielded.not_active");
    let unbound = FakeShielded {
        bound: false,
        ..FakeShielded::at(11, 12)
    };
    assert_eq!(
        gate(unbound),
        Err(ShieldedError::not_synced(ShieldedSyncWait::Account))
    );
    assert_eq!(gate(FakeShielded::at(11, 12)), Ok(12));
}

/// The fundraising count is the account's notes from the note store, spent
/// ones too, each once, whatever the history holds; with no ledger yet it
/// is unknown, and no note is read.
#[test]
fn the_fundraising_count_is_the_note_stores_notes_once_the_ledger_is_established() {
    let fx = Fixture::new(0);
    let count = |lib: FakeShielded| {
        let lib = Arc::new(lib);
        let count = run(&fx, &lib, |_, lib| async move {
            super::shielded_fundraising::received_notes(&*lib)
                .await
                .unwrap()
        });
        (count, lib.notes_reads.load(Ordering::SeqCst))
    };
    let spent = ShieldedNote {
        is_spent: true,
        ..note(3, 11)
    };
    let all = vec![note(1, NOTE), note(2, NOTE), spent.clone(), spent];
    let lib = |ledger: Option<Ledger>| FakeShielded {
        ledger,
        all_notes: Mutex::new(Some(all.clone())),
        activity: vec![ShieldedActivityEntry {
            direction: Direction::In,
            ..entry(Kind::Received, NOTE, Status::Confirmed)
        }],
        ..FakeShielded::default()
    };
    let established = FakeShielded::default().ledger;
    assert!(established.is_some());
    assert_eq!(count(lib(established)), (Some(3), 1));
    assert_eq!(count(lib(None)), (None, 0), "unknown, not 0");
}

/// The status shows each held spend and the credits of the unspent notes
/// they hold, each note once; nothing held reads 0, and holds that cannot
/// be read show none. The balance stays the ledger's.
#[test]
fn the_status_shows_the_held_spends_and_their_unspent_notes() {
    let fx = Fixture::new(0);
    let status_of = |lib: FakeShielded| {
        let lib = Arc::new(lib);
        let status = run(&fx, &lib, |_, lib| async move {
            pool::status(&*lib).await.unwrap()
        });
        (status, lib.notes_reads.load(Ordering::SeqCst))
    };
    // No hold: 0, and the notes are not read.
    let (none, reads) = status_of(FakeShielded::default());
    assert!(none.held_spends.is_empty());
    assert_eq!((none.held, reads), (0, 0));

    let spent = ShieldedNote {
        is_spent: true,
        ..note(5, 17)
    };
    let all = vec![
        note(1, NOTE),
        note(2, NOTE),
        note(3, 11),
        note(4, 13),
        spent,
    ];
    let hold = |n: u8, notes: &[&ShieldedNote]| pool::Hold {
        transition: [n; 32],
        activity: [n + 1; 32],
        nullifiers: notes.iter().map(|note| note.nullifier).collect(),
    };
    // A note the wallet does not have (never scanned, or purged).
    let unknown = note(9, 7);
    let holds = vec![
        hold(0xa0, &[&all[2], &all[3]]),
        hold(0xb0, &[&all[3], &all[4]]),
        // Its one note seen spent: listed, holding nothing.
        hold(0xc0, &[&all[4]]),
        hold(0xd0, &[&unknown]),
    ];
    let held = || FakeShielded {
        holds: Mutex::new(holds.clone()),
        all_notes: Mutex::new(Some(all.clone())),
        ..FakeShielded::default()
    };
    let (status, reads) = status_of(held());
    assert_eq!(reads, 1);
    assert_eq!(status.held, 11 + 13);
    assert_eq!(status.held, pool::held_credits(&holds, &all));
    assert_eq!(status.balance, 2 * NOTE);
    let shown: Vec<_> = (status.held_spends.iter())
        .map(|h| (h.activity_id.clone(), h.transition.clone(), h.credits))
        .collect();
    let spend = |n: u8, credits| (hex::encode([n + 1; 32]), hex::encode([n; 32]), credits);
    assert_eq!(
        shown,
        [
            spend(0xa0, 11 + 13),
            spend(0xb0, 13),
            spend(0xc0, 0),
            spend(0xd0, 0)
        ]
    );

    let notes_fail = held();
    notes_fail.notes_unreadable.store(true, Ordering::SeqCst);
    let (status, _) = status_of(notes_fail);
    assert!(status.held_spends.is_empty());
    assert_eq!((status.held, status.balance), (0, 2 * NOTE));

    let unreadable = held();
    unreadable.held_unreadable.store(true, Ordering::SeqCst);
    let (status, _) = status_of(unreadable);
    assert!(status.held_spends.is_empty());
    assert_eq!((status.held, status.balance), (0, 2 * NOTE));
}

/// What the wallet's own operations left it is `unseen` until a pass finds
/// one of their notes, however long that takes: neither it nor the balance
/// says before that the wallet has less than it has.
#[test]
fn the_status_counts_what_its_own_operations_left_until_a_pass_finds_it() {
    let fx = Fixture::new(0);
    let status_of = |lib: FakeShielded| {
        run(&fx, &Arc::new(lib), |_, lib| async move {
            pool::status(&*lib).await.unwrap()
        })
    };
    // This device's own row, unlike a scan's: it has a time.
    let own = |kind, amount, status, cmxs: &[u8], spent: &[&ShieldedNote]| ShieldedActivityEntry {
        fee: Some(5),
        created_at_ms: 1_700_000_000_000,
        counterparty: Some(stranger().to_raw_bytes().to_vec()),
        note_cmxs: cmxs.iter().map(|c| [*c; 32]).collect(),
        spent_nullifiers: spent.iter().map(|n| n.nullifier).collect(),
        ..entry(kind, amount, status)
    };
    let gone = |n: u64, value| ShieldedNote {
        is_spent: true,
        ..note(n, value)
    };
    let (a, b) = (gone(1, 1_000), gone(2, 500));
    let unseen = |rows: Vec<ShieldedActivityEntry>, found: &[ShieldedNote]| {
        let notes = [a.clone(), b.clone()].into_iter().chain(found.to_vec());
        status_of(FakeShielded {
            activity: rows,
            all_notes: Mutex::new(Some(notes.collect())),
            ..FakeShielded::default()
        })
        .unseen
        .unwrap()
    };

    // 1,500 spent, 200 of it paid and 5 the fee: 1,295 comes back.
    let paid = own(Kind::Sent, 200, Status::Confirmed, &[50, 51], &[&a, &b]);
    assert_eq!(unseen(vec![paid.clone()], &[]), 1_295);
    // Found as either output: the change is in the balance.
    assert_eq!(unseen(vec![paid.clone()], &[note(51, 1_295)]), 0);
    // Another payment's note says nothing of this one's.
    assert_eq!(unseen(vec![paid.clone()], &[note(60, 1)]), 1_295);
    // Two operations at once: each until its own is found.
    let second = own(Kind::Unshield, 100, Status::Confirmed, &[61], &[&b]);
    let first = own(Kind::Withdrawal, 300, Status::Confirmed, &[60], &[&a]);
    let both = vec![first.clone(), second];
    assert_eq!(unseen(both.clone(), &[]), 695 + 395);
    assert_eq!(unseen(both, &[note(60, 695)]), 395);

    // Paid again from the first one's change before the second one's is found:
    // the first one's was found, though it is spent since.
    let change = gone(50, 795);
    let once = own(Kind::Sent, 200, Status::Confirmed, &[50], &[&a]);
    let again = own(Kind::Sent, 90, Status::Confirmed, &[52], &[&change]);
    let twice = vec![again, once.clone()];
    assert_eq!(unseen(twice.clone(), std::slice::from_ref(&change)), 700);
    assert_eq!(unseen(twice, &[change.clone(), note(52, 700)]), 0);
    // So it is when another device on the same recovery phrase spent it: its
    // payment is a scan's row here, and no row of this device's.
    let theirs = ShieldedActivityEntry {
        created_at_ms: 0,
        ..own(Kind::Sent, 90, Status::Confirmed, &[53], &[&change])
    };
    assert_eq!(unseen(vec![theirs, once], &[change]), 0);

    // The result not known yet: the change comes, or the notes are free again.
    let unresolved = own(Kind::Sent, 200, Status::Pending, &[50], &[&a]);
    assert_eq!(unseen(vec![unresolved], &[]), 795);
    // It never went through: its notes are the balance's again.
    let failed = own(Kind::Sent, 200, Status::Failed, &[50], &[&a]);
    assert_eq!(unseen(vec![failed], &[]), 0);

    // To this wallet's own address all but the fee comes back.
    let to_self = ShieldedActivityEntry {
        counterparty: Some(payee().to_raw_bytes().to_vec()),
        ..paid.clone()
    };
    assert_eq!(unseen(vec![to_self], &[]), 1_495);
    // A token's amount counts tokens: only its fee left the credits.
    let token = own(
        Kind::TokenShieldedTransfer,
        900,
        Status::Confirmed,
        &[50],
        &[&a],
    );
    assert_eq!(unseen(vec![token], &[]), 995);

    // Into Shielded: once it has gone through.
    let shield = |status| ShieldedActivityEntry {
        direction: Direction::In,
        ..own(Kind::ShieldFromAssetLock, 700, status, &[70], &[])
    };
    assert_eq!(unseen(vec![shield(Status::Confirmed)], &[]), 700);
    assert_eq!(unseen(vec![shield(Status::Pending)], &[]), 0);
    assert_eq!(unseen(vec![shield(Status::Confirmed)], &[note(70, 700)]), 0);

    // A row a scan built is of notes it found.
    let scanned = ShieldedActivityEntry {
        created_at_ms: 0,
        ..paid.clone()
    };
    assert_eq!(unseen(vec![scanned], &[]), 0);

    // A spend held for good is in `held`, not here.
    let held = status_of(FakeShielded {
        activity: vec![paid.clone()],
        holds: Mutex::new(vec![pool::Hold {
            transition: [9; 32],
            activity: paid.id,
            nullifiers: paid.spent_nullifiers.clone(),
        }]),
        all_notes: Mutex::new(Some(vec![note(1, 1_000), note(2, 500)])),
        ..FakeShielded::default()
    });
    assert_eq!((held.held, held.unseen), (1_500, Some(0)));

    // The notes unreadable: not known, which is not none; the rest reads.
    let unread = FakeShielded {
        activity: vec![paid.clone()],
        ..FakeShielded::default()
    };
    unread.notes_unreadable.store(true, Ordering::SeqCst);
    let unread = status_of(unread);
    assert_eq!((unread.balance, unread.unseen), (2 * NOTE, None));
    // Nothing scanned yet: no balance either.
    let first_scan = status_of(FakeShielded {
        activity: vec![paid.clone()],
        ledger: None,
        ..FakeShielded::default()
    });
    assert_eq!((first_scan.ready, first_scan.unseen), (false, Some(0)));

    // What one spent is not among the notes: not known either.
    let of_unknown = status_of(FakeShielded {
        activity: vec![paid.clone()],
        all_notes: Mutex::new(Some(vec![a.clone()])),
        ..FakeShielded::default()
    });
    assert_eq!(of_unknown.unseen, None);

    // An hour of blocks scanned since they were first missed and none of its
    // notes found: they won't come. The library names no block for an operation
    // confirmed here.
    assert_eq!(paid.block_height, None);
    let pending = ShieldedActivityEntry {
        status: Status::Pending,
        ..paid.clone()
    };
    assert_eq!(
        waits_by_block_time(&fx, vec![paid], vec![], &[a.clone(), b.clone()]),
        1_295
    );
    let lib = missing(vec![pending], vec![], &[a, b]);
    for scanned_until in [MISSED, MISSED + 86_400] {
        lib.scanned_until.store(scanned_until, Ordering::SeqCst);
        assert_eq!(unseen_of(&fx, &lib), Some(1_295), "it may still go through");
    }
}

/// The newest block time proved as the tests' operations are first missed.
const MISSED: u64 = 1_700_000_000;

/// A wallet with these rows, whose own operations' notes no pass has found.
fn missing(
    activity: Vec<ShieldedActivityEntry>,
    kept: Vec<ShieldedActivityEntry>,
    notes: &[ShieldedNote],
) -> Arc<FakeShielded> {
    let lib = FakeShielded {
        activity,
        kept,
        all_notes: Mutex::new(Some(notes.to_vec())),
        ..FakeShielded::default()
    };
    lib.proved_at.store(MISSED, Ordering::SeqCst);
    Arc::new(lib)
}

fn unseen_of(fx: &Fixture, lib: &Arc<FakeShielded>) -> Option<u64> {
    run(fx, lib, |_, lib| async move {
        pool::status(&*lib).await.unwrap().unseen
    })
}

/// What these rows leave unseen, which lasts until a scan began an hour of
/// blocks after the first look, and no longer.
fn waits_by_block_time(
    fx: &Fixture,
    activity: Vec<ShieldedActivityEntry>,
    kept: Vec<ShieldedActivityEntry>,
    notes: &[ShieldedNote],
) -> u64 {
    let lib = missing(activity, kept, notes);
    let first = unseen_of(fx, &lib);
    lib.proved_at.store(MISSED + 3_599, Ordering::SeqCst);
    for scanned_until in [MISSED, MISSED + 3_599] {
        lib.scanned_until.store(scanned_until, Ordering::SeqCst);
        assert_eq!(unseen_of(fx, &lib), first);
    }
    lib.scanned_until.store(MISSED + 3_600, Ordering::SeqCst);
    assert_eq!(unseen_of(fx, &lib), Some(0));
    first.unwrap()
}

/// After the app's start the library holds no row of a payment sent before it,
/// and the first scan can end at a node that lacks the payment's block: its
/// kept row still counts, until a scan finds a note of it or an hour of blocks
/// went by. This computer's clock may be four days ahead or a day behind as it
/// was sent: it makes the wait neither longer nor shorter.
#[test]
fn a_payment_from_before_the_start_counts_until_its_change_is_found() {
    let fx = Fixture::new(0);
    let day = 86_400;
    let now = MISSED - 20;
    let spent = ShieldedNote {
        is_spent: true,
        ..note(1, 1_000)
    };
    let row = |status, sent: u64| ShieldedActivityEntry {
        id: [50; 32],
        fee: Some(5),
        created_at_ms: sent * 1_000,
        counterparty: Some(stranger().to_raw_bytes().to_vec()),
        note_cmxs: vec![[50; 32]],
        spent_nullifiers: vec![spent.nullifier],
        ..entry(Kind::Sent, 200, status)
    };
    let received = entry(Kind::Received, 999, Status::Confirmed);
    let notes = [spent.clone()];
    for sent in [now, now + 4 * day, now - day] {
        let paid = row(Status::Confirmed, sent);
        let left = waits_by_block_time(&fx, vec![received.clone()], vec![paid.clone()], &notes);
        assert_eq!(left, 795, "sent at {sent}");
        // The same in the run of the app that sent it.
        assert_eq!(
            waits_by_block_time(&fx, vec![paid.clone()], vec![], &notes),
            795
        );

        let found = [spent.clone(), note(50, 795)];
        assert_eq!(
            unseen_of(&fx, &missing(vec![], vec![paid.clone()], &found)),
            Some(0)
        );
        // No block time proved yet: nothing ends the wait.
        let unproved = missing(vec![], vec![paid], &notes);
        unproved.proved_at.store(0, Ordering::SeqCst);
        unproved.scanned_until.store(MISSED + day, Ordering::SeqCst);
        assert_eq!(unseen_of(&fx, &unproved), Some(795));
    }
    let unread = missing(vec![], vec![], &notes);
    unread.kept_unread.store(true, Ordering::SeqCst);
    assert_eq!(unseen_of(&fx, &unread), None, "nobody knows what was sent");
    let failed = missing(vec![], vec![row(Status::Failed, now)], &notes);
    assert_eq!(unseen_of(&fx, &failed), Some(0));
}

/// A payment from before the start whose change never came stops counting once
/// a block time is proved more than three days after it, and not before. One of
/// this run counts whatever this computer's clock said.
#[test]
fn a_payment_from_long_before_the_start_counts_only_until_a_block_time_is_proved() {
    let fx = Fixture::new(0);
    let day = 86_400;
    let spent = ShieldedNote {
        is_spent: true,
        ..note(1, 1_000)
    };
    let row = |sent: u64| ShieldedActivityEntry {
        fee: Some(5),
        created_at_ms: sent * 1_000,
        note_cmxs: vec![[50; 32]],
        spent_nullifiers: vec![spent.nullifier],
        ..entry(Kind::Unshield, 200, Status::Confirmed)
    };
    let notes = [spent.clone()];
    for (sent, left) in [
        (MISSED - 400 * day, 0),
        (MISSED - 3 * day - 1, 0),
        (MISSED - 3 * day, 795),
    ] {
        let lib = missing(vec![], vec![row(sent)], &notes);
        lib.proved_at.store(0, Ordering::SeqCst);
        assert_eq!(unseen_of(&fx, &lib), Some(795), "no block time yet");
        lib.proved_at.store(MISSED, Ordering::SeqCst);
        assert_eq!(unseen_of(&fx, &lib), Some(left));
    }
    let this_run = row(MISSED - 400 * day);
    assert_eq!(
        waits_by_block_time(&fx, vec![this_run.clone()], vec![this_run], &notes),
        795
    );
}

/// Of several payments from before the start only the one whose change is
/// missing counts, however old the others are; with none missing, nothing is
/// waited for.
#[test]
fn only_the_missing_one_of_several_payments_from_before_the_start_counts() {
    let fx = Fixture::new(0);
    let now = MISSED;
    let gone = |n: u64, value| ShieldedNote {
        is_spent: true,
        ..note(n, value)
    };
    let row = |cmx: u8, spent: &ShieldedNote, sent: u64| ShieldedActivityEntry {
        id: [cmx; 32],
        fee: Some(5),
        created_at_ms: sent * 1_000,
        note_cmxs: vec![[cmx; 32]],
        spent_nullifiers: vec![spent.nullifier],
        ..entry(Kind::Unshield, 200, Status::Confirmed)
    };
    // Each spends the change of the one before it.
    let (first, second, third) = (gone(1, 1_000), gone(50, 795), gone(51, 590));
    let old = row(50, &first, now - 400 * 86_400);
    let last_week = row(51, &second, now - 7 * 86_400);
    let just_now = row(52, &third, now - 20);
    let notes = [first, second, third];
    let kept = vec![just_now, old.clone(), last_week.clone()];
    assert_eq!(waits_by_block_time(&fx, vec![], kept.clone(), &notes), 385);
    let all = [notes.to_vec(), vec![note(52, 385)]].concat();
    assert_eq!(unseen_of(&fx, &missing(vec![], kept, &all)), Some(0));
    let only_old = missing(vec![], vec![old, last_week], &notes);
    only_old.proved_at.store(0, Ordering::SeqCst);
    assert_eq!(unseen_of(&fx, &only_old), Some(0));
}

/// An operation whose notes don't come is named once: as the scan passes the
/// end of the wait for them.
#[test]
fn an_own_operation_whose_notes_do_not_come_is_named_once() {
    let fx = Fixture::new(0);
    let row = |status| ShieldedActivityEntry {
        created_at_ms: 1_700_000_000_000,
        note_cmxs: vec![[50; 32]],
        ..entry(Kind::Sent, 200, status)
    };
    let paid = row(Status::Confirmed);
    let end = MISSED + 3_600;
    let named = |row: &ShieldedActivityEntry, notes: &[ShieldedNote], from, to| {
        let lib = missing(vec![row.clone()], vec![], notes);
        unseen_of(&fx, &lib);
        run(&fx, &lib, move |_, lib| async move {
            pool::note_unfound(&*lib, from, to).await.unwrap()
        })
    };
    assert!(named(&paid, &[], end - 60, end));
    assert!(!named(&paid, &[note(50, 1)], end - 60, end));
    assert!(!named(&paid, &[], end - 120, end - 60), "still waited for");
    assert!(!named(&paid, &[], end, end + 60), "named before");
    assert!(!named(&row(Status::Pending), &[], end - 60, end));
    let scanned = ShieldedActivityEntry {
        created_at_ms: 0,
        ..paid
    };
    assert!(!named(&scanned, &[], 0, end));
}

#[test]
fn the_status_reads_the_ledger_pending_rows_and_open_shields() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        activity: vec![
            entry(Kind::Sent, 100, Status::Pending),
            ShieldedActivityEntry {
                id: [42; 32],
                ..entry(Kind::Unshield, 0, Status::Pending)
            },
            entry(Kind::Received, 999, Status::Confirmed),
            entry(Kind::Sent, 7, Status::Pending),
        ],
        kept: vec![ShieldedActivityEntry {
            id: [42; 32],
            ..entry(Kind::Unshield, 50, Status::Pending)
        }],
        locks: vec![
            lock(3, LockStatus::Broadcast),
            lock(1, LockStatus::InstantSendLocked),
            lock(2, LockStatus::Consumed),
            lock(4, LockStatus::RecoveredFromChain),
            // Applied in an earlier session, back from SPV's rescan.
            lock(5, LockStatus::ChainLocked),
        ],
        settled: Mutex::new(HashSet::from([lock(5, LockStatus::ChainLocked)
            .outpoint
            .txid])),
        own: Some(HashSet::from([
            lock(1, LockStatus::InstantSendLocked).outpoint.txid,
            lock(3, LockStatus::Broadcast).outpoint.txid,
        ])),
        ..FakeShielded::default()
    });
    let status = run(&fx, &lib, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(status.active && status.ready);
    assert_eq!(status.balance, 2 * NOTE);
    assert_eq!(status.synced_index, Some(42));
    // The leading pending rows: the sort puts pending first.
    assert_eq!(status.pending, 150);
    assert_eq!(status.last_sync_at, Some(1_700_000_000));
    assert!(status.prover_ready && !status.syncing);
    let shields: Vec<_> = (status.pending_shields.iter())
        .map(|p| (p.duffs, p.proved, p.pending_dispatch))
        .collect();
    assert_eq!(
        shields,
        [
            (1_000_000, true, super::flows::PendingDispatch::Broadcast),
            (3_000_000, false, super::flows::PendingDispatch::Queued),
        ]
    );

    // Unbound, or bound with nothing restored or scanned: not a reading.
    for lib in [
        FakeShielded {
            bound: false,
            ..FakeShielded::default()
        },
        FakeShielded {
            ledger: None,
            ..FakeShielded::default()
        },
    ] {
        let lib = Arc::new(lib);
        let status = run(&fx, &lib, |_, lib| async move {
            pool::status(&*lib).await.unwrap()
        });
        assert!(status.active && !status.ready);
        assert_eq!((status.balance, status.synced_index), (0, None));
        let refused = run(&fx, &lib, |_, lib| async move {
            code(pool::send_quote(&*lib, &payee_text(), 1).await)
        });
        assert_eq!(refused, "shielded.not_synced");
    }
}

#[test]
fn the_receive_address_is_the_accounts_bech32m_address() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let address = run(&fx, &lib, |_, lib| async move {
        pool::receive_address(&*lib).await.unwrap()
    });
    assert_eq!(address.address, payee_text());
    assert!(address.address.starts_with("tdash1z"));
    assert_eq!(address.account, 0);
}

/// What holds an unbound account is the status's `account`: a first bind
/// the vault refused says unlock, unlock fully, or watch-only; a pass that
/// held the bind back says binding. None of them gives an address, and
/// none is a reading.
#[test]
fn an_unbound_account_says_why_and_gives_no_address() {
    let fx = Fixture::new(0);
    for why in [
        ShieldedAccount::Locked,
        ShieldedAccount::MixingOnly,
        ShieldedAccount::WatchOnly,
        ShieldedAccount::Binding,
    ] {
        let lib = Arc::new(FakeShielded {
            bound: false,
            unbound_as: why,
            ..FakeShielded::default()
        });
        let (status, address) = run(&fx, &lib, |_, lib| async move {
            let status = pool::status(&*lib).await.unwrap();
            (status, code(pool::receive_address(&*lib).await))
        });
        assert_eq!(status.account, Some(why));
        assert!(status.active && !status.ready);
        assert_eq!(address, "shielded.not_synced");
    }
    let bound = Arc::new(FakeShielded::default());
    let status = run(&fx, &bound, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert_eq!(status.account, Some(ShieldedAccount::Bound));
    // Not active: no account at all.
    let inactive = Arc::new(FakeShielded {
        version: SHIELDED_ACTIVATION_VERSION - 1,
        ..FakeShielded::default()
    });
    let status = run(&fx, &inactive, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert_eq!(status.account, None);
}

/// The vault's refusals of a first bind map to what the user can do; any
/// other vault error stays the call's error.
#[test]
fn a_vault_refusal_of_the_viewing_key_maps_to_an_account_state() {
    assert_eq!(
        pool::vault_blocked(VaultError::Locked),
        Ok(ShieldedAccount::Locked)
    );
    assert_eq!(
        pool::vault_blocked(VaultError::MixingOnly),
        Ok(ShieldedAccount::MixingOnly)
    );
    assert_eq!(
        pool::vault_blocked(VaultError::NoSecret),
        Ok(ShieldedAccount::WatchOnly)
    );
    assert!(pool::vault_blocked(VaultError::NoVault).is_err());
}

/// Bound and not scanned yet, the account's address reads: a note paid to
/// it while the first pass runs is the pass's to find, and shows once the
/// pass establishes the account.
#[test]
fn the_address_reads_before_the_first_scan_and_its_note_shows_after() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        ledger: None,
        ..FakeShielded::default()
    });
    *lib.sync.lock().unwrap() = SyncState {
        syncing: true,
        last_sync_at: None,
        scan: Some(ShieldedScanProgress {
            checked: 4_000,
            total: 10_000,
        }),
        last_pass_failed: false,
        last_pass_failure_reason: None,
    };
    let (early, before) = run(&fx, &lib, |_, lib| async move {
        let address = pool::receive_address(&*lib).await.unwrap();
        (address, pool::status(&*lib).await.unwrap())
    });
    assert_eq!(early.address, payee_text());
    assert_eq!(before.account, Some(ShieldedAccount::Bound));
    assert!(!before.ready && before.syncing);
    assert_eq!(
        before.scan,
        Some(ShieldedScanProgress {
            checked: 4_000,
            total: 10_000
        })
    );
    // Mid-pass, a payment to `early` lands in the tree; the pass finds it.
    *lib.scan_ledger.lock().unwrap() = Some(Ledger {
        spendable: NOTE,
        synced_index: None,
    });
    *lib.sync.lock().unwrap() = SyncState {
        last_sync_at: Some(1_700_000_100),
        ..SyncState::default()
    };
    let (after, address) = run(&fx, &lib, |_, lib| async move {
        lib.sync_now().await;
        let status = pool::status(&*lib).await.unwrap();
        (status, pool::receive_address(&*lib).await.unwrap())
    });
    assert!(after.ready && !after.syncing);
    assert_eq!(after.balance, NOTE);
    assert_eq!(after.scan, None);
    assert_eq!(address, early);
}

/// The status passes the hub's reading of the last pass through, and the
/// scan progress only while a pass runs.
#[test]
fn the_status_reports_a_failed_pass_and_no_progress_between_passes() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    *lib.sync.lock().unwrap() = SyncState {
        syncing: false,
        last_sync_at: Some(1_700_000_000),
        scan: Some(ShieldedScanProgress {
            checked: 1,
            total: 2,
        }),
        last_pass_failed: true,
        last_pass_failure_reason: None,
    };
    let status = run(&fx, &lib, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(status.ready && status.last_pass_failed);
    assert_eq!(status.scan, None);
}

#[test]
fn a_send_quote_takes_the_fee_of_the_notes_it_would_select() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let quote = run(&fx, &lib, |_, lib| async move {
        pool::send_quote(&*lib, &format!(" {} ", payee_text()), NOTE).await
    })
    .unwrap();
    let fee = fee_of(NOTE, ShieldedFeeKind::Base);
    assert!(fee > 0);
    assert_eq!(
        (quote.credits, quote.fee_credits, quote.total_credits),
        (NOTE, fee, NOTE + fee)
    );
    assert_eq!(quote.expected_duffs, None);
    assert_eq!(
        (quote.grant.max_duffs, quote.grant.max_credits),
        (0, NOTE + fee)
    );

    let refused = run(&fx, &lib, |_, lib| async move {
        let lib = &*lib;
        vec![
            // Another network's, a Core address, not an address.
            pool::send_quote(lib, ABANDON_MAINNET, 1).await.unwrap_err(),
            pool::send_quote(lib, &core_address(1).to_string(), 1)
                .await
                .unwrap_err(),
            pool::send_quote(lib, "tdash1zxyz", 1).await.unwrap_err(),
            pool::send_quote(lib, &payee_text(), 0).await.unwrap_err(),
            pool::send_quote(lib, &payee_text(), 2 * NOTE)
                .await
                .unwrap_err(),
        ]
    });
    let codes: Vec<_> = refused.iter().map(ShieldedError::code).collect();
    assert_eq!(
        codes,
        [
            "shielded.invalid_address",
            "shielded.invalid_address",
            "shielded.invalid_address",
            "shielded.below_minimum",
            "shielded.insufficient_funds",
        ]
    );
    let needed = 2 * NOTE + fee_of(NOTE, ShieldedFeeKind::Base);
    assert_eq!(
        refused[4],
        ShieldedError::InsufficientFunds {
            needed,
            available: 2 * NOTE,
        }
    );
}

#[test]
fn an_unshield_quote_follows_platforms_withdrawal_rules() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let rules = Rules::at(version(LATEST)).unwrap();
    let credits = rules.min.max(NOTE / 2);
    let quote = run(&fx, &lib, move |_, lib| async move {
        pool::unshield_quote(&*lib, credits, None).await
    })
    .unwrap();
    let fee = fee_of(credits, ShieldedFeeKind::Withdrawal);
    assert_eq!(
        (quote.fee_credits, quote.total_credits),
        (fee, credits + fee)
    );
    assert_eq!(
        quote.expected_duffs,
        Some(expected_duffs(credits, version(LATEST)).unwrap())
    );
    assert!(fee > fee_of(credits, ShieldedFeeKind::Base));

    let refused = run(&fx, &lib, move |_, lib| async move {
        let lib = &*lib;
        let mainnet = Address::new(
            Network::Mainnet,
            Payload::PubkeyHash(PubkeyHash::from_byte_array([1; 20])),
        );
        vec![
            code(pool::unshield_quote(lib, rules.min - 1, None).await),
            code(pool::unshield_quote(lib, rules.max + 1, None).await),
            code(pool::unshield_quote(lib, credits, Some(&mainnet.to_string())).await),
            code(pool::unshield_quote(lib, credits, Some(&payee_text())).await),
        ]
    });
    assert_eq!(
        refused,
        [
            "shielded.below_minimum",
            "invalid_argument",
            "shielded.invalid_address",
            "shielded.invalid_address",
        ]
    );
}

fn username_payee() -> crate::platform::ShieldPayee {
    crate::platform::ShieldPayee {
        identity: dpp::prelude::Identifier::new([0x42; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: Some("alice".into()),
        dash: None,
    }
}

/// A send to a username names it to the hook while the library signs, and
/// only then; a plain send names no one.
#[test]
fn a_tip_names_its_payee_to_the_hook() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    for tip in [Some(username_payee()), None] {
        let (s, want) = (Arc::clone(&fx.s), tip.clone());
        *lib.probe.lock().unwrap() = Some(Box::new(move || {
            s.platform.shielded_payees.lock().unwrap().get(&wallet) == want.as_ref()
        }));
        let l = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
        run(&fx, &lib, move |s, lib| async move {
            let options = crate::platform::ShieldedSendOptions {
                confirm_unrecorded: false,
                tip,
                invoice: None,
                accept_earlier: Vec::new(),
            };
            pool::send(
                &s,
                wallet,
                &*lib,
                (&payee_text(), NOTE / 2),
                None,
                &l,
                options,
            )
            .await
        })
        .unwrap();
        assert!(fx.s.platform.shielded_payees.lock().unwrap().is_empty());
    }
    assert_eq!(lib.probed.lock().unwrap().as_slice(), [true, true]);
}

#[test]
fn a_tip_waits_for_a_pending_redrive_before_redeeming_the_grant() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let grant = fx.grant(10 * NOTE);
    lib.unresolved.lock().unwrap().push(unresolved(1));
    let g = grant.clone();
    let refusal = run(&fx, &lib, move |s, lib| async move {
        pool::send(
            &s,
            wallet,
            &*lib,
            (&payee_text(), NOTE),
            None,
            &g,
            crate::platform::ShieldedSendOptions {
                confirm_unrecorded: true,
                tip: Some(username_payee()),
                invoice: None,
                accept_earlier: Vec::new(),
            },
        )
        .await
    });
    assert_eq!(code(refusal), "shielded.tip_pending");
    assert!(fx.unused(&grant));
    lib.unresolved.lock().unwrap().clear();
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![grant]);
    let sent = run(&fx, &lib, move |s, lib| async move {
        pool::send(
            &s,
            wallet,
            &*lib,
            (&payee_text(), NOTE),
            None,
            &lease,
            crate::platform::ShieldedSendOptions {
                confirm_unrecorded: false,
                tip: Some(username_payee()),
                invoice: None,
                accept_earlier: Vec::new(),
            },
        )
        .await
    });
    assert_eq!(sent.unwrap().state, ShieldedSpendState::Done);
}

/// A payment's move waits for the sync, as nothing else shows its Dash
/// ([`crate::platform::MovePurpose`]). A send that pays an invoice moves
/// nothing to the Dash wallet, so it goes in every state.
#[test]
fn a_send_pays_its_invoice_with_the_sync_off() {
    for (n, state) in [crate::SpvState::Stopped, crate::SpvState::Starting]
        .into_iter()
        .enumerate()
    {
        let fx = Fixture::new(0);
        let wallet = fx.wallet;
        *fx.s.platform.spv_state_in_tests.lock().unwrap() = Some(state);
        let lib = Arc::new(FakeShielded::hooked_to(&fx.s, wallet));
        let key = [n as u8 + 1; 32];
        let grant = fx.grant(10 * NOTE);
        let sent = run(&fx, &lib, move |s, lib| async move {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
            let options = crate::platform::ShieldedSendOptions {
                invoice: Some(crate::platform::ShieldedInvoice { key, deadline }),
                ..Default::default()
            };
            let to = (&*payee_text(), NOTE);
            pool::send(&s, wallet, &*lib, to, None, &grant, options).await
        });
        assert_eq!(sent.unwrap().state, ShieldedSpendState::Done, "{state:?}");
        let s = Arc::clone(&fx.s);
        let paid = fx
            .engine
            .block_on(async move { s.invoice_payment(key).await });
        assert!(paid.unwrap().is_some(), "{state:?}");
    }
}

/// A send names its invoice to the hook while the library signs it, and only
/// then: the invoice is bound to the transition that pays it, a second send of
/// it is refused before its grant, and a send of no invoice binds none.
#[test]
fn a_send_pays_its_invoice_once() {
    const INVOICE: [u8; 32] = [0x1c; 32];
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let lib = Arc::new(FakeShielded::hooked_to(&fx.s, wallet));
    let send = |grant: String, invoice: bool| {
        run(&fx, &lib, move |s, lib| async move {
            let options = crate::platform::ShieldedSendOptions {
                invoice: invoice.then(|| crate::platform::ShieldedInvoice {
                    key: INVOICE,
                    deadline: tokio::time::Instant::now() + std::time::Duration::from_secs(600),
                }),
                ..Default::default()
            };
            let to = (&*payee_text(), NOTE);
            pool::send(&s, wallet, &*lib, to, None, &grant, options).await
        })
    };
    let paid = || {
        let s = Arc::clone(&fx.s);
        (fx.engine)
            .block_on(async move { s.invoice_payment(INVOICE).await })
            .unwrap()
    };
    assert_eq!(
        send(fx.grant(10 * NOTE), false).unwrap().state,
        ShieldedSpendState::Done
    );
    assert_eq!(paid(), None);
    assert_eq!(
        send(fx.grant(10 * NOTE), true).unwrap().state,
        ShieldedSpendState::Done
    );
    let payment = Some(hex::encode(FakeShielded::st_hash(1)));
    assert_eq!(paid(), payment);
    assert!(fx.s.platform.invoice_intents.lock().unwrap().is_empty());

    let grant = fx.grant(10 * NOTE);
    assert_eq!(code(send(grant.clone(), true)), "shielded.spend_refused");
    assert!(fx.unused(&grant));
    assert_eq!(lib.spent.lock().unwrap().len(), 2);
    assert_eq!(send(grant, false).unwrap().state, ShieldedSpendState::Done);
    assert_eq!(paid(), payment);
}

/// A Shielded token send takes only a grant a credential was given for: the
/// signing window's limit counts its fee, not the tokens. One of the window
/// is refused and kept, and so is a lease made from one; it still pays an
/// ordinary Shielded send.
#[test]
fn a_token_send_takes_only_a_grant_a_credential_was_given_for() {
    const PASS: &[u8] = b"token passphrase";
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    fx.engine
        .block_on(fx.s.vault_op(|v| {
            let change = v.authorize(
                dw_vault::GrantPurpose::ChangeCredential,
                None,
                dw_vault::Credential::None,
            )?;
            v.encrypt(PASS, &change.id)?;
            v.unlock(PASS, dw_vault::UnlockScope::Full)?;
            v.set_signing_window_allowed(&v.vault_id().unwrap(), true);
            Ok::<_, dw_vault::VaultError>(())
        }))
        .unwrap();
    let grant = |credential| {
        let purpose = dw_vault::GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 10 * NOTE,
        };
        (fx.s.vault)
            .authorize(purpose, Some(&wallet.0), credential)
            .unwrap()
            .id
    };
    let send = |g: String| {
        code(run(&fx, &lib, move |s, lib| async move {
            let payment = pool::TokenPayment {
                token: dpp::prelude::Identifier::new([7; 32]),
                contract: dpp::prelude::Identifier::new([8; 32]),
                position: 0,
                amount: 1,
            };
            pool::send_token(&s, wallet, &*lib, payment, &payee_text(), &g).await
        }))
    };
    let window = grant(dw_vault::Credential::None);
    assert_eq!(send(window.clone()), "platform.needs_grant");
    assert!(fx.unused(&window));
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![window]);
    assert_eq!(send(lease.clone()), "platform.grant_invalid");
    assert!(lib.spent.lock().unwrap().is_empty());
    let paid = run(&fx, &lib, move |s, lib| async move {
        let options = crate::platform::ShieldedSendOptions {
            confirm_unrecorded: false,
            tip: None,
            invoice: None,
            accept_earlier: Vec::new(),
        };
        let to = (&*payee_text(), NOTE);
        pool::send(&s, wallet, &*lib, to, None, &lease, options).await
    });
    assert_eq!(paid.unwrap().state, ShieldedSpendState::Done);
    // Asked for: past the check, to the quote, which this library cannot give.
    let typed = grant(dw_vault::Credential::Passphrase(PASS));
    let refusal = send(typed.clone());
    assert!(!refusal.starts_with("platform.needs_grant"), "{refusal}");
    assert_ne!(refusal, "platform.grant_invalid");
    // One asked for to pay Dash sends no tokens, nor does its lease begin.
    let payment = crate::platform::PlatformPayment::shielded(&payee_text(), NOTE);
    fx.s.bind_platform_grant(wallet, &typed, payment);
    assert_eq!(send(typed.clone()), "platform.grant_invalid");
    let begun = fx.engine.block_on({
        let (s, grants) = (Arc::clone(&fx.s), vec![typed.clone()]);
        async move {
            s.begin_flow(wallet, FlowKind::ShieldedSpend, grants, None)
                .await
        }
    });
    assert_eq!(begun.unwrap_err().code(), "platform.grant_invalid");
    assert!(fx.unused(&typed));
}

/// A Shielded token send while an earlier spend of the wallet may still go
/// through (its signed transition kept, its notes reserved, or its dispatch
/// journaled and unproved), or while that cannot be read: refused before the
/// quote, the grant or a key, and its quote refused too. A
/// token transfer of unknown result is one of these, so no second transfer
/// spends other notes while it is unresolved.
#[test]
fn a_token_send_waits_for_an_earlier_spend_to_settle() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let grant = fx.grant(10 * NOTE);
    let send = |lib: &Arc<FakeShielded>| {
        let g = grant.clone();
        run(&fx, lib, move |s, lib| async move {
            let payment = pool::TokenPayment {
                token: dpp::prelude::Identifier::new([7; 32]),
                contract: dpp::prelude::Identifier::new([8; 32]),
                position: 0,
                amount: 1,
            };
            pool::send_token(&s, wallet, &*lib, payment, &payee_text(), &g).await
        })
    };
    lib.unresolved.lock().unwrap().push(unresolved(1));
    assert_eq!(code(send(&lib)), "shielded.spend_pending");
    lib.unresolved.lock().unwrap().clear();
    lib.reserved.lock().unwrap().extend(reserved(1));
    assert_eq!(code(send(&lib)), "shielded.spend_pending");
    lib.reserved.lock().unwrap().clear();
    lib.stored_unreadable.store(true, Ordering::SeqCst);
    assert_eq!(code(send(&lib)), "internal");
    lib.stored_unreadable.store(false, Ordering::SeqCst);
    assert!(fx.unused(&grant));
    assert!(lib.spent.lock().unwrap().is_empty());
    // Settled: past the wait, to the quote, which this library cannot give.
    assert_ne!(code(send(&lib)), "shielded.spend_pending");
    // A transfer the dispatch journal recorded and no scan proved yet, with
    // nothing of it left in the library.
    let journaled = NewShieldedArtifact {
        source_account: 0,
        activity: [9; 32],
        origin: ArtifactOrigin::Dispatched,
        st_hash: Some([11; 32]),
        kind: Some(ArtifactKind::Transfer),
        anchor: Some([2; 32]),
        identity_id: None,
        selected: vec![[10; 32]],
        published: vec![[10; 32]],
    };
    let recorded = fx
        .engine
        .block_on(fx.s.leases.record_shielded_artifact(wallet, journaled));
    assert_eq!(recorded, Ok(true));
    assert_eq!(code(send(&lib)), "shielded.spend_pending");
    let quote = run(&fx, &lib, move |s, lib| async move {
        let payment = pool::TokenPayment {
            token: dpp::prelude::Identifier::new([7; 32]),
            contract: dpp::prelude::Identifier::new([8; 32]),
            position: 0,
            amount: 1,
        };
        pool::token_quote(&s, wallet, &*lib, &payment, &payee_text()).await
    });
    assert_eq!(code(quote), "shielded.spend_pending");
    assert!(fx.unused(&grant));
    assert!(lib.spent.lock().unwrap().is_empty());
}

/// A send charges its quote to the lease and hands the library the key set
/// of the wallet's account 0; every refusal before the keys keeps the
/// grant and reaches no library spend.
#[test]
fn a_send_charges_its_quote_and_a_refusal_keeps_the_grant() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let grant = fx.grant(10 * NOTE);
    for (to, credits, memo) in [
        (payee_text(), NOTE, Some("x".repeat(33))),
        (ABANDON_MAINNET.to_owned(), NOTE, None),
        (payee_text(), 0, None),
        (payee_text(), 2 * NOTE, None),
    ] {
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            pool::send(
                &s,
                wallet,
                &*lib,
                (&to, credits),
                memo.as_deref(),
                &g,
                Default::default(),
            )
            .await
        });
        assert!(refused.is_err());
        assert!(fx.unused(&grant));
    }
    assert!(lib.spent().is_empty());

    let lease = fx.flow(FlowKind::ShieldedSpend, vec![grant]);
    let l = lease.clone();
    let sent = run(&fx, &lib, move |s, lib| async move {
        let to = format!("{} ", payee_text());
        pool::send(
            &s,
            wallet,
            &*lib,
            (&to, NOTE),
            Some("thanks"),
            &l,
            Default::default(),
        )
        .await
    })
    .unwrap();
    assert_eq!((sent.credits, sent.balance), (NOTE, 2 * NOTE));
    assert_eq!(
        (sent.state, sent.unresolved),
        (ShieldedSpendState::Done, None)
    );
    // The balance after is the ledger's; a background pass finds the change.
    assert_eq!(lib.syncs.load(Ordering::SeqCst), 0);
    assert_eq!(lib.refreshes_later.load(Ordering::SeqCst), 1);
    assert_eq!(sent.to, payee_text());
    let fee = fee_of(NOTE, ShieldedFeeKind::Base);
    assert_eq!(fx.credits_spent(&lease), NOTE + fee);
    let fvk = fx.s.vault.shielded_viewing_key(&wallet.0).unwrap();
    let memo = ShieldedMemo::text("thanks").unwrap().to_bytes().to_vec();
    assert_eq!(
        lib.spent(),
        [Spent {
            account: 0,
            operation: "transfer",
            to: payee_text(),
            credits: NOTE,
            memo,
            fvk,
        }]
    );

    // Another flow's lease is not a shielded spend's.
    let other = fx.flow(FlowKind::Withdraw, vec![fx.grant(NOTE)]);
    let refused = run(&fx, &lib, move |s, lib| async move {
        code(
            pool::send(
                &s,
                wallet,
                &*lib,
                (&payee_text(), 1),
                None,
                &other,
                Default::default(),
            )
            .await,
        )
    });
    assert_eq!(refused, "platform.grant_invalid");
}

/// Opus r1 m1: a pass that moves the notes between a send's first quote
/// and its library call cannot raise the fee the library builds above what
/// the grant confirmed. The send quotes again under the pass hold, where
/// nothing moves them, and charges that: a total above the grant is
/// `platform.grant_exceeded` before the grant is redeemed or any key
/// leaves the vault.
#[test]
fn a_spend_quotes_again_under_the_hold_and_refuses_a_fee_above_its_grant() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    // The user confirmed the quote of the notes as they are.
    let quoted = NOTE + fee_of(NOTE, ShieldedFeeKind::Base);
    let grant = fx.grant(quoted);
    // A pass is in flight; it moves the notes before it ends: the send
    // now needs three smaller ones, so a higher fee.
    let smaller: Vec<_> = (3..7).map(|n| note(n, NOTE / 2)).collect();
    let higher = select_notes_with_fee(&smaller, NOTE, 2, ShieldedFeeKind::Base, version(LATEST))
        .unwrap()
        .2;
    assert!(NOTE + higher > quoted);
    let (s, l, lib2) = (Arc::clone(&fx.s), grant.clone(), Arc::clone(&lib));
    let sent = fx.engine.block_on(async move {
        let pass = s.platform.shielded_spends.read().await;
        let send = {
            let (s, lib) = (Arc::clone(&s), Arc::clone(&lib2));
            tokio::spawn(async move {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), NOTE),
                    None,
                    &l,
                    Default::default(),
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        *lib2.notes_now.lock().unwrap() = Some(smaller);
        drop(pass);
        send.await.unwrap()
    });
    assert_eq!(code(sent), "platform.grant_exceeded");
    assert!(lib.spent().is_empty(), "no key left the vault");
    assert!(fx.unused(&grant), "the refusal keeps the grant");
}

/// Once the key set is out the quote stays charged whatever the library
/// returns; its failures map to the facade's kinds.
#[test]
fn a_failed_spend_keeps_its_quote_and_maps_the_librarys_error() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let rules = Rules::at(version(LATEST)).unwrap();
    let credits = rules.min.max(NOTE / 2);
    let pool_text = "state transition broadcast failed: Shielded pool has insufficient notes \
                     for outgoing transition: pool has 3 notes but minimum 250 required";
    let cases: [(PlatformWalletError, bool, ShieldedError); 3] = [
        (
            PlatformWalletError::ShieldedBroadcastFailed(pool_text.into()),
            true,
            ShieldedError::PoolTooSmall {
                notes: 3,
                required: 250,
            },
        ),
        (
            PlatformWalletError::ShieldedNoRecordedAnchor("tree moved".into()),
            false,
            ShieldedError::NotSynced {
                reason: ShieldedSyncWait::Tree,
            },
        ),
        (
            PlatformWalletError::ShieldedInsufficientBalance {
                available: 5,
                required: 9,
            },
            true,
            ShieldedError::InsufficientFunds {
                needed: 9,
                available: 5,
            },
        ),
    ];
    for (failure, unshield, want) in cases {
        lib.fail_with(failure);
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
        let l = lease.clone();
        let got = run(&fx, &lib, move |s, lib| async move {
            match unshield {
                true => pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    credits,
                    None,
                    &l,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
                .map(drop),
                false => pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), credits),
                    None,
                    &l,
                    Default::default(),
                )
                .await
                .map(drop),
            }
        });
        assert_eq!(got.unwrap_err(), want);
        let kind = match unshield {
            true => ShieldedFeeKind::Withdrawal,
            false => ShieldedFeeKind::Base,
        };
        assert_eq!(fx.credits_spent(&lease), credits + fee_of(credits, kind));
    }
    // Unconfirmed text is not the pool's floor.
    assert_eq!(
        pool::spend_error(PlatformWalletError::ShieldedBroadcastFailed(
            "rejected".into()
        ))
        .code(),
        PlatformError::from(PlatformWalletError::ShieldedBroadcastFailed(
            "rejected".into()
        ))
        .code()
    );
}

/// A held pool-floor refusal stays pending with the notes held, and carries
/// the pool-floor reason (`pool_too_small`) instead of reading only as an
/// unconfirmed spend.
#[test]
fn a_held_pool_floor_refusal_of_unshield_to_core_carries_the_pool_floor_reason() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let rules = Rules::at(version(LATEST)).unwrap();
    let credits = rules.min.max(NOTE / 2);
    let pool_text = "state transition broadcast failed: Shielded pool has insufficient notes \
                     for outgoing transition: pool has 3 notes but minimum 250 required";

    *lib.after_failure.lock().unwrap() = AfterFailure::Held;
    lib.fail_with(PlatformWalletError::ShieldedBroadcastFailed(
        pool_text.into(),
    ));
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    let out = run(&fx, &lib, move |s, lib| async move {
        pool::unshield(
            &s,
            wallet,
            &*lib,
            credits,
            None,
            &lease,
            (false, crate::platform::MovePurpose::Own),
        )
        .await
    })
    .unwrap();
    assert_eq!(out.state, ShieldedSpendState::Pending);
    assert_eq!(
        serde_json::to_value(&out).unwrap()["pending_reason"],
        serde_json::json!({ "kind": "pool_too_small", "notes": 3, "required": 250 })
    );
    assert!(!lib.held.lock().unwrap().is_empty());

    lib.fail_with(PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "withdraw",
        reason: pool_text.into(),
    });
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    let out = run(&fx, &lib, move |s, lib| async move {
        pool::unshield(
            &s,
            wallet,
            &*lib,
            credits,
            None,
            &lease,
            (false, crate::platform::MovePurpose::Own),
        )
        .await
    })
    .unwrap();
    assert_eq!(out.state, ShieldedSpendState::Pending);
    assert!(out.unresolved.is_some());
    assert_eq!(
        serde_json::to_value(&out).unwrap()["pending_reason"],
        serde_json::json!({ "kind": "pool_too_small", "notes": 3, "required": 250 })
    );
}

#[test]
fn an_unshield_pays_the_address_given_or_a_fresh_receive_address() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let credits = Rules::at(version(LATEST)).unwrap().min.max(NOTE / 2);
    for to in [None, Some(core_address(3).to_string())] {
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
        let t = to.clone();
        let out = run(&fx, &lib, move |s, lib| async move {
            pool::unshield(
                &s,
                wallet,
                &*lib,
                credits,
                t.as_deref(),
                &lease,
                (false, crate::platform::MovePurpose::Own),
            )
            .await
        })
        .unwrap();
        let want = to.unwrap_or_else(|| lib.receive.clone());
        assert_eq!(out.to, want);
        let last = lib.spent().pop().unwrap();
        assert_eq!(
            (last.operation, last.to, last.credits),
            ("withdraw", want, credits)
        );
    }
}

/// A memo reads as the text its writer put in it: one of any Dash wallet, a
/// payment reference that is text, and one a build before the memo's kind
/// wrote from byte 0. A kind this build does not know shows nothing.
#[test]
fn history_reads_every_text_memo() {
    let fx = Fixture::new(0);
    let raw = |text: &[u8]| {
        let mut memo = text.to_vec();
        memo.resize(36, 0);
        memo
    };
    let cases = [
        (
            ShieldedMemo::text("a".repeat(32))
                .unwrap()
                .to_bytes()
                .to_vec(),
            Some("a".repeat(32)),
        ),
        (
            ShieldedMemo::payment_ref(b"INV-42")
                .unwrap()
                .to_bytes()
                .to_vec(),
            Some("INV-42".into()),
        ),
        (raw(b"lunch"), Some("lunch".into())),
        (raw(b"a"), Some("a".into())),
        (
            raw("\u{1f355} Freitag".as_bytes()),
            Some("\u{1f355} Freitag".into()),
        ),
        (raw(&[b'b'; 36]), Some("b".repeat(36))),
        (raw(&[3, 0, 0, 0, b'x']), None),
        (raw(&[2, 0, 0, 0, 0xff]), None),
        (raw(&[]), None),
    ];
    let lib = Arc::new(FakeShielded {
        activity: (cases.iter())
            .map(|(memo, _)| ShieldedActivityEntry {
                memo: Some(memo.clone()),
                ..entry(Kind::Sent, 100, Status::Confirmed)
            })
            .collect(),
        ..FakeShielded::default()
    });
    let shown = run(&fx, &lib, |_, lib| async move {
        pool::history(&*lib, 0, 500).await.unwrap()
    });
    let shown: Vec<_> = shown.into_iter().map(|a| a.memo).collect();
    assert_eq!(shown, cases.map(|(_, text)| text));
}

/// A send to a new address of the wallet's own reads so at once, before a
/// pass stores its notes.
#[test]
fn a_send_to_a_new_address_of_the_wallet_is_a_self_transfer_at_once() {
    let fx = Fixture::new(0);
    let keys = OrchardKeySet::from_seed(&[7; 64], Network::Regtest, 0).unwrap();
    let new = keys.address_at(7).to_raw_address_bytes();
    assert_ne!(new, payee().to_raw_bytes());
    let sent = |to: [u8; 43], amount| ShieldedActivityEntry {
        counterparty: Some(to.to_vec()),
        created_at_ms: 1_700_000_000_000,
        ..entry(Kind::Sent, amount, Status::Pending)
    };
    let lib = Arc::new(FakeShielded {
        activity: vec![sent(new, 100), sent(stranger().to_raw_bytes(), 50)],
        ..FakeShielded::default()
    });
    let shown = run(&fx, &lib, |_, lib| async move {
        pool::history(&*lib, 0, 500).await.unwrap()
    });
    let directions: Vec<_> = shown.iter().map(|a| a.direction).collect();
    assert_eq!(
        directions,
        [ShieldedDirection::SelfTransfer, ShieldedDirection::Out]
    );
}

#[test]
fn history_shows_the_librarys_rows() {
    let fx = Fixture::new(0);
    let mut memo = b"lunch".to_vec();
    memo.resize(36, 0);
    let platform = PlatformAddress::P2pkh([4; 20]);
    let rows = vec![
        ShieldedActivityEntry {
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            memo: Some(memo),
            fee: Some(20),
            created_at_ms: 1_700_000_000_999,
            ..entry(Kind::Sent, 100, Status::Pending)
        },
        ShieldedActivityEntry {
            counterparty: Some(core_address(5).script_pubkey().to_bytes()),
            block_height: Some(77),
            ..entry(Kind::Withdrawal, 200, Status::Confirmed)
        },
        ShieldedActivityEntry {
            counterparty: Some(platform.to_bytes()),
            ..entry(Kind::Unshield, 30, Status::Failed)
        },
        ShieldedActivityEntry {
            direction: Direction::In,
            ..entry(
                Kind::ShieldFromIdentity {
                    identity_id: [1; 32],
                },
                40,
                Status::Confirmed,
            )
        },
        entry(Kind::ShieldFromAssetLock, 50, Status::Unknown),
    ];
    let lib = Arc::new(FakeShielded {
        activity: rows,
        ..FakeShielded::default()
    });
    let shown = run(&fx, &lib, |_, lib| async move {
        pool::history(&*lib, 0, 500).await.unwrap()
    });
    let kinds: Vec<_> = shown.iter().map(|a| (a.kind, a.status)).collect();
    assert_eq!(
        kinds,
        [
            (ShieldedActivityKind::Sent, ShieldedActivityStatus::Pending),
            (
                ShieldedActivityKind::Withdrawal,
                ShieldedActivityStatus::Confirmed
            ),
            (
                ShieldedActivityKind::Unshield,
                ShieldedActivityStatus::Failed
            ),
            (
                ShieldedActivityKind::Shield,
                ShieldedActivityStatus::Confirmed
            ),
            (
                ShieldedActivityKind::ShieldFromCore,
                ShieldedActivityStatus::Unknown
            ),
        ]
    );
    let sent = &shown[0];
    assert_eq!(sent.id, hex::encode([100u8; 32]));
    assert_eq!(
        sent.counterparty,
        Some(stranger().to_bech32m_string(Network::Regtest))
    );
    assert_eq!(sent.memo.as_deref(), Some("lunch"));
    assert_eq!(
        (sent.fee_credits, sent.created_at),
        (Some(20), Some(1_700_000_000))
    );
    assert_eq!(sent.direction, ShieldedDirection::Out);
    assert_eq!(shown[1].counterparty, Some(core_address(5).to_string()));
    assert_eq!(shown[1].block_height, Some(77));
    assert_eq!(
        shown[2].counterparty,
        Some(platform.to_bech32m_string(Network::Regtest))
    );
    assert_eq!(shown[3].direction, ShieldedDirection::In);
    assert!(shown[4].counterparty.is_none() && shown[4].created_at.is_none());

    let paged = run(&fx, &lib, |_, lib| async move {
        let page = pool::history(&*lib, 1, 2).await.unwrap();
        (page.len(), code(pool::history(&*lib, 0, 501).await))
    });
    assert_eq!(paged, (2, "invalid_argument"));
}

#[test]
fn a_shield_quote_refuses_while_a_lock_pends_or_core_falls_short() {
    let fx = Fixture::new(0);
    let quote = |lib: FakeShielded, duffs: u64| {
        let wallet = fx.wallet;
        run(&fx, &Arc::new(lib), move |s, lib| async move {
            pool::shield_quote(&s, wallet, &*lib, duffs).await
        })
    };
    let pool_fee = pool::shield_pool_fee(version(LATEST)).unwrap();
    let min = pool_fee / 1_000 + 1;
    let q = quote(FakeShielded::default(), 1_000_000).unwrap();
    assert_eq!(
        (q.fee_duffs, q.total_duffs),
        (LOCK_FEE, 1_000_000 + LOCK_FEE)
    );
    assert_eq!(q.credits, 1_000_000_000 - pool_fee);
    assert_eq!(
        (q.grant.max_duffs, q.grant.max_credits),
        (1_000_000 + LOCK_FEE, 0)
    );

    assert_eq!(
        quote(FakeShielded::default(), min - 1).unwrap_err(),
        ShieldedError::BelowMinimum { min, max: None }
    );
    let pending = FakeShielded {
        locks: vec![
            lock(2, LockStatus::Consumed),
            lock(1, LockStatus::Broadcast),
        ],
        own: Some(HashSet::from([lock(1, LockStatus::Broadcast)
            .outpoint
            .txid])),
        ..FakeShielded::default()
    };
    assert_eq!(code(quote(pending, 1_000_000)), "shielded.shield_pending");
    let short = FakeShielded {
        spendable: Spendable {
            duffs: 1_000_500,
            inputs: 1,
            protected: 0,
            held_duffs: 0,
            held_reason: None,
        },
        ..FakeShielded::default()
    };
    assert_eq!(
        quote(short, 1_000_000).unwrap_err(),
        ShieldedError::FundingInsufficient {
            needed: 1_000_000 + LOCK_FEE,
            available: 1_000_500,
            held: Some(0),
            held_reason: None,
        }
    );
    let locked = FakeShielded {
        spendable: Spendable {
            protected: 1,
            held_duffs: 0,
            held_reason: None,
            ..FakeShielded::default().spendable
        },
        ..FakeShielded::default()
    };
    assert_eq!(code(quote(locked, 1_000_000)), "shielded.coins_locked");
}

#[test]
fn resume_refuses_an_unknown_lock_and_waits_for_a_proof() {
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let grant = fx.grant(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(1, LockStatus::Broadcast)],
        own: Some(HashSet::from([lock(1, LockStatus::Broadcast)
            .outpoint
            .txid])),
        ..FakeShielded::default()
    });
    let txid = lock(1, LockStatus::Broadcast).outpoint.txid.to_string();
    let g = grant.clone();
    let (unknown, waiting) = run(&fx, &lib, move |s, lib| async move {
        let unknown = code(pool::resume(&s, wallet, &*lib, &"ab".repeat(32), &g).await);
        let waiting = pool::resume(&s, wallet, &*lib, &txid, &g).await.unwrap();
        (unknown, waiting)
    });
    assert_eq!(unknown, "invalid_argument");
    assert_eq!(waiting.state, super::shielded::ShieldState::ProofWaiting);
    assert_eq!(
        serde_json::to_value(&waiting).unwrap()["pending_dispatch"],
        "queued"
    );
    assert!(fx.unused(&grant));
}

pub(super) async fn record_deposit(
    session: &NetworkSession,
    wallet: crate::WalletId,
    lease: &Lease,
    outpoint: OutPoint,
) -> String {
    let step = "shield/0/funding".to_owned();
    lease
        .scope_step(Some(step.clone()), async {
            let fence = session.coin_fence(wallet).await.unwrap();
            let permit = session
                .funding_call_permit(
                    lease,
                    step.clone(),
                    1_000_000,
                    step.clone(),
                    pool::SHIELD_KEY,
                    fence,
                )
                .await
                .unwrap();
            let sighash = outpoint.txid.to_byte_array();
            permit.note_signed(sighash);
            session.leases.record_signed_locks(
                wallet,
                &[super::lease::StoredLock {
                    txid: outpoint.txid,
                    inputs: vec![OutPoint::new(Txid::from_byte_array([0x66; 32]), 0)],
                    sighashes: Some(vec![sighash]),
                    built: true,
                }],
            );
            permit.finish(true);
        })
        .await;
    step
}

#[test]
fn finish_lock_reports_broadcast_only_with_matching_fund_evidence() {
    use super::flows::PendingDispatch;
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let grant = shield_grant(&fx, 1_000_000 + LOCK_FEE);
    let pending = lock(1, LockStatus::Broadcast);
    let outpoint = pending.outpoint;
    let lib = Arc::new(FakeShielded {
        locks: vec![pending],
        ..FakeShielded::default()
    });
    let (broadcast_out, queued_out) = run(&fx, &lib, move |s, lib| async move {
        let lease = s
            .begin_lease(wallet, FlowKind::Shield, &[grant])
            .await
            .unwrap();
        let signer = lease.uncounted_funding_signer().unwrap();
        let step = record_deposit(&s, wallet, &lease, outpoint).await;
        let broadcast_out = pool::finish_lock(
            &s,
            wallet,
            &*lib,
            &lease,
            &signer,
            step.clone(),
            Ok(outpoint),
        )
        .await
        .unwrap();
        let queued_out = pool::finish_lock(
            &s,
            wallet,
            &*lib,
            &lease,
            &signer,
            step,
            Err(FundError::NotSent(PlatformError::Unavailable)),
        )
        .await
        .unwrap();
        (broadcast_out, queued_out)
    });
    assert_eq!(broadcast_out.state, ShieldState::ProofWaiting);
    assert_eq!(
        broadcast_out.pending_dispatch,
        Some(PendingDispatch::Broadcast)
    );
    assert_eq!(queued_out.state, ShieldState::ProofWaiting);
    assert_eq!(queued_out.pending_dispatch, Some(PendingDispatch::Queued));
}

/// #879: a close that starts while "Check again" waits for a shield lock's
/// proof does not wait for it: the press is "waiting for proof", with
/// nothing applied.
#[test]
fn a_close_ends_a_shield_resumes_proof_wait_as_waiting_for_proof() {
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let grant = shield_grant(&fx, 1);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(1, LockStatus::Broadcast)],
        own: Some(HashSet::from([lock(1, LockStatus::Broadcast)
            .outpoint
            .txid])),
        ..FakeShielded::default()
    });
    let hold = Arc::new(crate::coins::TestPause::default());
    *lib.proof_hold.lock().unwrap() = Some(Arc::clone(&hold));
    let txid = lock(1, LockStatus::Broadcast).outpoint.txid.to_string();
    let (s, run) = (Arc::clone(&fx.s), Arc::clone(&lib));
    let press = fx.s.rt.spawn(async move {
        let _op = s.enter().await.map_err(PlatformError::from)?;
        pool::resume(&s, wallet, &*run, &txid, &grant).await
    });
    assert!(hold.wait_reached(Duration::from_secs(30)), "the proof wait");
    let s = Arc::clone(&fx.s);
    let closing = fx.s.rt.spawn(async move { s.close().await });
    let resumed = fx
        .engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(10), press).await });
    hold.release.notify_one();
    let resumed = resumed.expect("the close ended the proof wait").unwrap();
    fx.engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(60), closing).await })
        .expect("the close ends")
        .unwrap();
    assert_eq!(resumed.unwrap().state, ShieldState::ProofWaiting);
    assert!(lib.applied.lock().unwrap().is_empty(), "no apply");
}

/// E0-04 Q15, ruling (c): a spend whose broadcast the library could not
/// confirm is `pending`, never an error, with the transition the library
/// keeps to re-send (its hash) in the outcome and the status. A pass that
/// sees it executed resolves it to done (the row confirms), one where the
/// prune backstop released the notes to not executed (the row fails), and
/// no second transition is built either way: the facade has no resend.
#[test]
fn an_unconfirmed_spend_stays_pending_until_a_scan_resolves_it() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let credits = Rules::at(version(LATEST)).unwrap().min.max(NOTE / 2);
    let unconfirmed = || PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "transfer",
        reason: "proof fetch failed".into(),
    };
    let row = |n: u8| {
        let id = hex::encode([n; 32]);
        let lib = Arc::clone(&lib);
        let history = run(&fx, &lib, |_, lib| async move {
            pool::history(&*lib, 0, 10).await.unwrap()
        });
        (history.into_iter().find(|r| r.id == id)).unwrap().status
    };
    let status = || {
        run(&fx, &lib, |_, lib| async move {
            pool::status(&*lib).await.unwrap()
        })
    };

    // No pass can be admitted while a spend's library call runs (one could
    // re-send what the library stores on an unknown result unchecked).
    let s = Arc::clone(&fx.s);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        s.platform.shielded_spends.try_read().is_err()
    }));

    for (n, unshield, found, want) in [
        (
            0u8,
            false,
            Status::Confirmed,
            ShieldedActivityStatus::Confirmed,
        ),
        (1, true, Status::Failed, ShieldedActivityStatus::Failed),
    ] {
        lib.fail_with(unconfirmed());
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
        let l = lease.clone();
        let syncs = lib.syncs.load(Ordering::SeqCst);
        let out = run(&fx, &lib, move |s, lib| async move {
            if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    credits,
                    None,
                    &l,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), credits),
                    None,
                    &l,
                    Default::default(),
                )
                .await
            }
        })
        .unwrap();
        assert_eq!(out.state, ShieldedSpendState::Pending);
        assert_eq!(out.unresolved, Some(unresolved(n)));
        let kind = if unshield {
            ShieldedFeeKind::Withdrawal
        } else {
            ShieldedFeeKind::Base
        };
        // The balance it leaves, not the notes less those it holds.
        assert_eq!(out.balance, 2 * NOTE - credits - fee_of(credits, kind));
        assert_eq!(
            lib.probed.lock().unwrap().last(),
            Some(&true),
            "passes held"
        );
        assert!(
            fx.s.platform.shielded_spends.try_read().is_ok(),
            "and let go"
        );
        // The quote stays charged; no pass ran for it.
        assert_eq!(fx.credits_spent(&lease), credits + fee_of(credits, kind));
        assert_eq!(lib.syncs.load(Ordering::SeqCst), syncs);
        assert_eq!(status().unresolved_spends, [unresolved(n)]);
        assert_eq!(row(n), ShieldedActivityStatus::Pending);

        // The session's next pass resolves it.
        *lib.scan_finds.lock().unwrap() = Some(found);
        run(&fx, &lib, |_, lib| async move {
            assert_eq!(lib.sync_now().await, pool::PassOutcome::Ran)
        });
        assert_eq!(row(n), want);
        assert!(status().unresolved_spends.is_empty());
        assert_eq!(
            lib.spent().len(),
            usize::from(n) + 1,
            "no second transition"
        );
    }
}

/// A payment of a note that is spent on Platform already, which the wallet did
/// not know yet: Platform's refusal proves nothing of it by itself, so it waits
/// for a pass and what it would leave is `unseen` meanwhile, so that Send waits
/// too. The pass that reads the note spent by another transition ends it as not
/// sent, and nothing of it stays held, pending or missing.
#[test]
fn a_payment_of_a_note_spent_before_ends_as_not_sent_and_holds_nothing() {
    let fx = Fixture::new(0);
    let spent = note(1, NOTE);
    let lib = Arc::new(FakeShielded {
        all_notes: Mutex::new(Some(vec![spent.clone(), note(2, NOTE)])),
        ..FakeShielded::default()
    });
    lib.proved_at.store(MISSED, Ordering::SeqCst);
    let credits = Rules::at(version(LATEST)).unwrap().min.max(NOTE / 2);
    lib.fail_with(PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "transfer",
        reason: "the nullifier is already spent".into(),
    });
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    let (wallet, l) = (fx.wallet, lease.clone());
    let out = run(&fx, &lib, move |s, lib| async move {
        let to = (&*payee_text(), credits);
        pool::send(&s, wallet, &*lib, to, None, &l, Default::default()).await
    });
    assert_eq!(out.unwrap().state, ShieldedSpendState::Pending);
    for row in lib.rows.lock().unwrap().iter_mut() {
        row.created_at_ms = 1;
        row.fee = Some(5);
        row.note_cmxs = vec![[50; 32]];
        row.spent_nullifiers = vec![spent.nullifier];
    }
    let read = || {
        run(&fx, &lib, |_, lib| async move {
            let row = pool::history(&*lib, 0, 1).await.unwrap().remove(0).status;
            (row, pool::status(&*lib).await.unwrap())
        })
    };
    let (row, status) = read();
    assert_eq!(row, ShieldedActivityStatus::Pending);
    assert_eq!(status.unresolved_spends.len(), 1);
    assert_eq!(status.unseen, Some(NOTE - credits - 5));

    *lib.scan_finds.lock().unwrap() = Some(Status::Failed);
    run(&fx, &lib, |_, lib| async move {
        assert_eq!(lib.sync_now().await, pool::PassOutcome::Ran)
    });
    let (row, status) = read();
    assert_eq!(row, ShieldedActivityStatus::Failed);
    assert!(status.unresolved_spends.is_empty() && status.held_spends.is_empty());
    assert_eq!(
        (status.held, status.pending, status.unseen),
        (0, 0, Some(0))
    );
    assert_eq!(lib.spent().len(), 1, "nothing is sent again");
}

/// A refusal as the host reads it: `not_synced:<reason>`, or the code.
fn wait_of<T: std::fmt::Debug>(r: Result<T, ShieldedError>) -> String {
    match r {
        Err(ShieldedError::NotSynced { reason }) => format!("not_synced:{reason}"),
        Ok(_) => "ok".to_owned(),
        Err(e) => e.code().to_owned(),
    }
}

/// DEC-1058 #4, at the pool layer with the fake library (not the host's
/// session admission): the refusals of a shield, a quote, a send, an
/// unshield, a resume and an address read that wait for something still
/// syncing are `shielded.not_synced` with what it waits for, never a
/// Platform refusal ("Dash Platform did not answer"); what does not clear on
/// its own keeps its code.
/// - `account`: the account is not bound, or bound and not scanned yet
///   (the seven calls that bind; `shield_quote` reads no shielded account).
///   For now this also covers a vault that cannot bind (locked,
///   mixing-only, watch-only); 0.1.x gives that its own refusal.
/// - `core` / `startup`: a shield's funding waits for Core (SPV catching
///   up, Platform writes waiting for masternode sync) or for a running
///   DashPay bring-up. A stopped SPV is still `platform.context_unavailable`,
///   a bring-up that ended without Platform's answers `platform.unavailable`,
///   a locked vault `platform.signer_unavailable`.
/// - `journal`: the dispatch journal is not read (the session reads it
///   before it opens, so only a closing one, as here); one that cannot be
///   (unopenable, a newer schema) is still `platform.unavailable`.
/// - `tree`: platform-wallet's `ShieldedNoRecordedAnchor` (the spend-error
///   table in `a_failed_spend_keeps_its_quote_and_maps_the_librarys_error`).
#[test]
fn a_refusal_while_shielded_syncs_is_not_synced_with_what_it_waits_for() {
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let credits = NOTE / 2;
    let txid = "11".repeat(32);
    // The calls named, as the host makes them, each with its refusal.
    let all = |fx: &Fixture, lib: &Arc<FakeShielded>, names: &[&str]| -> Vec<(String, String)> {
        let grant = fx.grant(10 * NOTE);
        let txid = txid.clone();
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        run(fx, lib, move |s, lib| async move {
            let lib = &*lib;
            let mut out = Vec::new();
            for name in names {
                let wait = match name.as_str() {
                    "send_quote" => wait_of(pool::send_quote(lib, &payee_text(), credits).await),
                    "unshield_quote" => wait_of(pool::unshield_quote(lib, credits, None).await),
                    "shield_quote" => wait_of(pool::shield_quote(&s, wallet, lib, 100_000).await),
                    "shield" => wait_of(
                        pool::shield(
                            &s,
                            wallet,
                            lib,
                            FundAmount::Duffs { duffs: 100_000 },
                            &grant,
                        )
                        .await,
                    ),
                    "resume" => wait_of(pool::resume(&s, wallet, lib, &txid, &grant).await),
                    "drain_quote" => wait_of(drain::quote(&s, wallet, lib).await),
                    "drain" => wait_of(drain::drain(&s, wallet, lib, &grant).await),
                    "send" => {
                        let to = (payee_text(), credits);
                        wait_of(
                            pool::send(
                                &s,
                                wallet,
                                lib,
                                (&to.0, to.1),
                                None,
                                &grant,
                                Default::default(),
                            )
                            .await,
                        )
                    }
                    "unshield" => wait_of(
                        pool::unshield(
                            &s,
                            wallet,
                            lib,
                            credits,
                            None,
                            &grant,
                            (false, crate::platform::MovePurpose::Own),
                        )
                        .await,
                    ),
                    "address" => wait_of(pool::receive_address(lib).await),
                    other => unreachable!("{other}"),
                };
                out.push((name, wait));
            }
            out
        })
    };
    let expect = |names: &[&str], wait: &str| -> Vec<(String, String)> {
        (names.iter())
            .map(|n| ((*n).to_owned(), wait.to_owned()))
            .collect()
    };

    // The account: not bound (a first bind needs the vault unlocked).
    let unbound = Arc::new(FakeShielded {
        bound: false,
        ..FakeShielded::default()
    });
    let needs_account = [
        "send_quote",
        "unshield_quote",
        "shield",
        "resume",
        "drain",
        "send",
        "unshield",
        "address",
    ];
    assert_eq!(
        all(&fx, &unbound, &needs_account),
        expect(&needs_account, "not_synced:account")
    );
    // Bound, not scanned yet: what reads the notes waits.
    let unscanned = Arc::new(FakeShielded {
        ledger: None,
        ..FakeShielded::default()
    });
    let reads_notes = ["send_quote", "unshield_quote", "send", "unshield"];
    assert_eq!(
        all(&fx, &unscanned, &reads_notes),
        expect(&reads_notes, "not_synced:account")
    );

    // A shield's funding hold.
    let lib = Arc::new(FakeShielded::default());
    // (hold, bring-up running, SPV stopped, refusal)
    for (hold, running, stopped, want) in [
        (RegistrationWait::Sync, false, false, "not_synced:core"),
        (
            RegistrationWait::Sync,
            false,
            true,
            "platform.context_unavailable",
        ),
        (RegistrationWait::Startup, true, false, "not_synced:startup"),
        (
            RegistrationWait::Startup,
            false,
            false,
            "platform.unavailable",
        ),
        (
            RegistrationWait::Network,
            false,
            false,
            "platform.unavailable",
        ),
        (
            RegistrationWait::Unlock,
            false,
            false,
            "platform.signer_unavailable",
        ),
    ] {
        *lib.hold.lock().unwrap() = Some(hold);
        lib.startup_running.store(running, Ordering::SeqCst);
        lib.spv_stopped.store(stopped, Ordering::SeqCst);
        assert_eq!(
            all(&fx, &lib, &["shield", "drain"]),
            expect(&["shield", "drain"], want),
            "{hold:?} running {running} stopped {stopped}"
        );
    }
    *lib.hold.lock().unwrap() = None;
    lib.startup_running.store(false, Ordering::SeqCst);
    lib.spv_stopped.store(false, Ordering::SeqCst);

    // The dispatch journal: not read (closed, as a closing session's is),
    // then found unopenable.
    let journaled = [
        "shield_quote",
        "shield",
        "resume",
        "drain_quote",
        "drain",
        "send",
        "unshield",
    ];
    fx.engine.block_on(fx.s.leases.close_journal());
    assert!(fx.s.leases.journal_loading());
    assert_eq!(
        all(&fx, &lib, &journaled),
        expect(&journaled, "not_synced:journal")
    );
    fx.s.leases.load_journal(None, Vec::new(), Vec::new());
    assert!(!fx.s.leases.journal_loading() && !fx.s.leases.journal_ready());
    assert_eq!(
        all(&fx, &lib, &journaled),
        expect(&journaled, "platform.unavailable")
    );
    // These refusals stop before dispatch: no spend, and no funding permit
    // of the shield. (A `tree` refusal comes later, after the spend's permit,
    // with the quote kept charged: the spend-error table's test.)
    assert!(lib.spent().is_empty() && unbound.spent().is_empty() && unscanned.spent().is_empty());
    assert_eq!(lib.permits.load(Ordering::SeqCst), 0);
}

/// DEC-1057: a spend of unknown result whose record the library could not
/// write (`arm_redrive_record` failed: no `unresolved`) is marked by the
/// engine before the send returns, from the reservations the library made
/// for it (its activity, anchor and nullifiers), in the dispatch journal.
/// The next send and unshield of the wallet are refused with
/// `shielded.unrecorded_spend` until confirmed, before any key leaves the
/// vault, then run. A marker that cannot be written (here: no reservation
/// of a new activity to mark) makes the spend `platform.broadcast_unknown`,
/// never a quiet pending.
#[test]
fn a_spend_the_library_kept_no_record_of_is_marked_and_gates_the_next_spends() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let credits = Rules::at(version(LATEST)).unwrap().min.max(NOTE / 4);
    let unconfirmed = || PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "transfer",
        reason: "proof fetch failed".into(),
    };
    let lease = |fx: &Fixture| fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    lib.loses_record.store(true, Ordering::SeqCst);
    assert!(fx.s.leases.journal_ready());

    lib.fail_with(unconfirmed());
    let l = lease(&fx);
    let out = run(&fx, &lib, move |s, lib| async move {
        pool::send(
            &s,
            wallet,
            &*lib,
            (&payee_text(), credits),
            None,
            &l,
            Default::default(),
        )
        .await
    })
    .unwrap();
    assert_eq!(
        (out.state, out.unresolved),
        (ShieldedSpendState::Pending, None)
    );
    let fee = fee_of(credits, ShieldedFeeKind::Base);
    assert_eq!(out.balance, 2 * NOTE - credits - fee);
    let markers = fx
        .engine
        .block_on(fx.s.leases.unrecorded_spends(wallet))
        .unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!((markers[0].activity, markers[0].anchor), ([0; 32], [7; 32]));
    let mut want: Vec<_> = reserved(0).iter().map(|r| (r.0, false)).collect();
    want.sort();
    assert_eq!(markers[0].nullifiers, want);
    assert_eq!(fx.s.leases.journal_synchronous(), Some(2), "written FULL");

    // Gated: refused before any key leaves the vault, the grant unused.
    let spent = lib.spent().len();
    for unshield in [false, true] {
        let grant = fx.grant(10 * NOTE);
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            code(if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    credits,
                    None,
                    &g,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), credits),
                    None,
                    &g,
                    Default::default(),
                )
                .await
            })
        });
        assert_eq!(refused, "shielded.unrecorded_spend");
        assert!(fx.unused(&grant));
    }
    assert_eq!(lib.spent().len(), spent);
    // Confirmed, both run.
    for unshield in [false, true] {
        let l = lease(&fx);
        let out = run(&fx, &lib, move |s, lib| async move {
            if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    credits,
                    None,
                    &l,
                    (true, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), credits),
                    None,
                    &l,
                    crate::platform::ShieldedSendOptions {
                        confirm_unrecorded: true,
                        tip: None,
                        invoice: None,
                        accept_earlier: Vec::new(),
                    },
                )
                .await
            }
        })
        .unwrap();
        assert_eq!(out.state, ShieldedSpendState::Done);
    }
    assert_eq!(lib.spent().len(), spent + 2);

    // The fourth spend (index 3) finds its reservations there already:
    // nothing new to mark.
    lib.reserved.lock().unwrap().extend(reserved(3));
    lib.fail_with(unconfirmed());
    let l = lease(&fx);
    let failed = run(&fx, &lib, move |s, lib| async move {
        code(
            pool::send(
                &s,
                wallet,
                &*lib,
                (&payee_text(), credits),
                None,
                &l,
                crate::platform::ShieldedSendOptions {
                    confirm_unrecorded: true,
                    tip: None,
                    invoice: None,
                    accept_earlier: Vec::new(),
                },
            )
            .await,
        )
    });
    assert_eq!(failed, "platform.broadcast_unknown");
    let markers = fx
        .engine
        .block_on(fx.s.leases.unrecorded_spends(wallet))
        .unwrap();
    assert_eq!(markers.len(), 1, "only the first spend's");
}

/// Q15's lease confinement for the facade's own passes: a shielded call
/// runs in `on_pool`'s task under the session's operation guard, so the
/// close waits for it and never drops it partway (a shield between its
/// lock and the apply, a spend after its keys are out).
#[test]
fn a_close_waits_for_a_shielded_call_and_never_drops_it() {
    use std::sync::atomic::AtomicBool;
    let fx = Fixture::new(0);
    let (wallet, session) = (fx.wallet, Arc::clone(&fx.s));
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));
    let f = Arc::clone(&finished);
    std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            fx.engine
                .block_on(on_pool(&session, wallet, move |_, _| async move {
                    entered_tx.send(()).unwrap();
                    released.await.ok();
                    f.store(true, Ordering::SeqCst);
                    Ok(())
                }))
        });
        entered.recv_timeout(Duration::from_secs(120)).unwrap();
        let network = fx.s.network.clone();
        let closing = scope.spawn(|| fx.engine.block_on(fx.engine.close_network(network)));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!closing.is_finished(), "the close waits for the call");
        release.send(()).unwrap();
        assert!(closing.join().unwrap().unwrap());
        assert!(finished.load(Ordering::SeqCst), "the call ran to its end");
        call.join().unwrap().unwrap();
    });
}

/// A `PlatformOp` grant of the fixture's wallet for `max_duffs`.
fn shield_grant(fx: &Fixture, max_duffs: u64) -> String {
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs,
        max_credits: 0,
    };
    let granted =
        fx.s.vault
            .authorize(purpose, Some(&fx.wallet.0), dw_vault::Credential::None);
    granted.unwrap().id
}

/// Resumes the pending shield `n` with `answer` as the library's.
fn resume_with(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    n: u8,
    answer: Result<Applied, PlatformError>,
) -> ShieldState {
    *lib.applies.lock().unwrap() = Some(answer);
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 1));
    let txid = lock(n, LockStatus::Broadcast).outpoint.txid.to_string();
    run(fx, lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid, &grant).await
    })
    .unwrap()
    .state
}

fn pending_of(fx: &Fixture, lib: &Arc<FakeShielded>) -> Vec<(String, bool, bool)> {
    let pending = run(fx, lib, |_, lib| async move {
        pool::status(&*lib).await.unwrap().pending_shields
    });
    (pending.into_iter())
        .map(|p| (p.txid, p.proved, p.consumption_unknown))
        .collect()
}

/// Platform's proved state settles a move into Shielded it shows used,
/// before "Check again" signs, and after an apply with no proved answer.
#[test]
fn a_move_platform_proved_used_is_settled() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::InstantSendLocked);
    let txid = own.outpoint.txid;
    let new = || {
        let lib = Arc::new(FakeShielded {
            locks: vec![own.clone()],
            own: Some(HashSet::from([txid])),
            ..FakeShielded::default()
        });
        lib.consumed.store(true, Ordering::SeqCst);
        lib
    };
    let used = |lib: &Arc<FakeShielded>| {
        (lib.spent_reads.lock().unwrap()).insert(own.outpoint, SpentRead::Consumed)
    };

    let lib = new();
    used(&lib);
    let state = resume_with(&fx, &lib, 1, Ok(Applied::Taken));
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    assert!(lib.applied.lock().unwrap().is_empty(), "nothing is signed");
    assert_eq!(*lib.settles.lock().unwrap(), [txid]);
    assert!(pending_of(&fx, &lib).is_empty());

    // Unused before its apply, and used after it.
    for answer in [Applied::Taken, Applied::Unknown] {
        let lib = new();
        lib.consumed.store(false, Ordering::SeqCst);
        lib.uses_locks.store(true, Ordering::SeqCst);
        let state = resume_with(&fx, &lib, 1, Ok(answer));
        assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
        assert_eq!(*lib.applied.lock().unwrap(), [own.outpoint]);
        assert_eq!(*lib.settles.lock().unwrap(), [txid]);
    }

    // Unread, it stays as it was, and "already consumed" settles nothing.
    let lib = new();
    (lib.spent_reads.lock().unwrap()).insert(own.outpoint, SpentRead::Unread);
    let state = resume_with(&fx, &lib, 1, Ok(Applied::Taken));
    assert_eq!(state, ShieldState::ConsumptionUnknown);
    assert_eq!(*lib.applied.lock().unwrap(), [own.outpoint]);
    assert!(lib.settles.lock().unwrap().is_empty());
}

/// The background check settles what Platform used, looks at each lock once,
/// and leaves an unused one to its finish.
#[test]
fn the_check_of_open_shields_settles_the_used_ones() {
    use crate::platform::{shield_used, unfinished_auto::KindChecks};
    let fx = Fixture::new(0);
    let (used, unused, unproved) = (
        lock(1, LockStatus::ChainLocked),
        lock(2, LockStatus::ChainLocked),
        lock(3, LockStatus::Broadcast),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![used.clone(), unused.clone(), unproved.clone()],
        own: Some([&used, &unused, &unproved].map(|l| l.outpoint.txid).into()),
        ..FakeShielded::default()
    });
    (lib.spent_reads.lock().unwrap()).insert(used.outpoint, SpentRead::Consumed);
    let checks = Arc::new(KindChecks::default());
    let pass = || {
        let (wallet, checks) = (fx.wallet, Arc::clone(&checks));
        run(&fx, &lib, move |s, lib| async move {
            let mut looks = 0;
            while shield_used::check_next(&s, wallet, &*lib, &checks).await {
                looks += 1;
            }
            looks
        })
    };
    assert_eq!(pass(), 2, "one with no proof was never applied");
    assert_eq!(*lib.settles.lock().unwrap(), [used.outpoint.txid]);
    assert_eq!(pass(), 0, "not read again at once");
    checks.age(crate::platform::unfinished_auto::RECHECK_AFTER);
    assert_eq!(pass(), 1);
    let refreshes = lib.refreshes_later.load(Ordering::SeqCst);
    assert_eq!(
        refreshes, 1,
        "the balance is read for the settled one alone"
    );
    let left: Vec<_> = pending_of(&fx, &lib).into_iter().map(|p| p.0).collect();
    assert_eq!(left.len(), 2);
    assert!(!left.contains(&used.outpoint.txid.to_string()));
}

/// When a used lock's payment counts as paid: a note to the recipient of
/// exactly what the payment delivers that no other payment accounts for, one
/// for each open payment like it, and none the lock could have made back at
/// the wallet.
#[test]
fn a_used_payment_is_paid_only_when_a_note_shows_it() {
    use crate::platform::shield_used::{Alike, Notes};
    const LOCK: u64 = 1_000;
    const FEE: u64 = 50;
    let to = [9; 43];
    let sent = |cmx: u8, recipient: [u8; 43], value| ShieldedOutgoingNote {
        cmx: [cmx; 32],
        recipient: recipient.to_vec(),
        value,
        memo: Vec::new(),
        block_height: u64::from(cmx),
    };
    // As a scan derives it: no time.
    let scanned = |cmx: u8| ShieldedActivityEntry {
        id: [cmx; 32],
        note_cmxs: vec![[cmx; 32]],
        ..entry(Kind::Sent, LOCK - FEE, Status::Confirmed)
    };
    let notes = |sent: Vec<ShieldedOutgoingNote>, rows: Vec<ShieldedActivityEntry>| Notes {
        rows,
        spent: HashSet::new(),
        linked: HashSet::new(),
        own: Vec::new(),
        sent,
        before: Some(HashSet::new()),
    };
    let paid = |n: Notes, open| {
        let alike = Alike {
            open,
            ..Alike::default()
        };
        (n.paying(&to, LOCK, FEE, alike)).map(|row| {
            assert_eq!(row.counterparty, Some(to.to_vec()));
            assert_eq!(row.direction, Direction::Out);
            row.id[0]
        })
    };
    let one = || notes(vec![sent(1, to, 950)], vec![scanned(1)]);
    assert_eq!(paid(one(), 1), Some(1));

    assert_eq!(paid(notes(vec![], vec![]), 1), None, "no note");
    let other = notes(vec![sent(1, [8; 43], 950)], vec![scanned(1)]);
    assert_eq!(paid(other, 1), None, "to someone else");
    let less = notes(vec![sent(1, to, 949)], vec![scanned(1)]);
    assert_eq!(paid(less, 1), None, "of another amount");
    let two = || {
        let sent = vec![sent(1, to, 950), sent(2, to, 950)];
        notes(sent, vec![scanned(1), scanned(2)])
    };
    assert_eq!(paid(one(), 2), None, "one note for two open payments");
    assert_eq!(paid(two(), 2), Some(1));

    // A note from before the payment: not its own, whether known as such or
    // not kept (an earlier version's payment, or one before the first scan).
    let since = |known: Option<[u8; 32]>, n: Notes| Notes {
        before: known.map(|cmx| HashSet::from([cmx])),
        ..n
    };
    assert_eq!(paid(since(Some([1; 32]), one()), 1), None, "an older one");
    assert_eq!(paid(since(Some([1; 32]), two()), 1), Some(2));
    assert_eq!(paid(since(None, two()), 1), None, "either may be older");
    assert_eq!(paid(since(None, one()), 1), Some(1));

    let mut settled = one();
    settled.linked = HashSet::from([[1; 32]]);
    assert_eq!(paid(settled, 1), None, "another payment's");
    let mut settled = two();
    settled.linked = HashSet::from([[1; 32]]);
    assert_eq!(paid(settled, 1), Some(2));
    // One settled without its note being named: a note is one of the two's.
    let beside_all = |settled: &[&[u8]], n: Notes| {
        let kept = |cmxs: &&[u8]| cmxs.iter().map(|cmx| [*cmx; 32]).collect();
        let alike = Alike {
            open: 1,
            settled: settled.iter().map(kept).collect(),
            ..Alike::default()
        };
        n.paying(&to, LOCK, FEE, alike).map(|row| row.id[0])
    };
    let beside = |n: Notes| beside_all(&[&[]], n);
    assert_eq!(beside(one()), None);
    assert_eq!(beside(two()), Some(1));
    assert_eq!(beside(since(None, two())), Some(1));
    assert_eq!(beside(since(Some([1; 32]), two())), Some(2));
    // Notes 1 to `old` were there before the open payment, of `all`.
    let of = |old: u8, all: u8| {
        let sent = (1..=all).map(|cmx| sent(cmx, to, 950)).collect();
        Notes {
            before: Some((1..=old).map(|cmx| [cmx; 32]).collect()),
            ..notes(sent, (1..=all).map(scanned).collect())
        }
    };
    // The older note was there before the settled one too: the new note may
    // be the settled one's.
    assert_eq!(beside_all(&[&[1]], of(1, 2)), None);
    assert_eq!(beside_all(&[&[1]], of(1, 3)), Some(2));
    // One older note is one settled one's.
    assert_eq!(beside_all(&[&[], &[]], of(1, 2)), None);
    assert_eq!(beside_all(&[&[], &[]], of(1, 3)), Some(2));
    assert_eq!(beside_all(&[&[], &[1]], of(1, 2)), None);
    assert_eq!(beside_all(&[&[], &[1]], of(1, 3)), Some(2));
    // The older note is another payment's: it excuses no settled one.
    let mut taken = of(1, 2);
    taken.linked = HashSet::from([[1; 32]]);
    assert_eq!(beside_all(&[&[]], taken), None);
    // Two older ones are the two's.
    assert_eq!(beside_all(&[&[], &[1]], of(2, 3)), Some(3));
    assert_eq!(beside_all(&[&[1], &[1]], of(2, 3)), None);
    // The one with the fewest to choose from chooses first: note 3.
    assert_eq!(beside_all(&[&[], &[], &[1, 2]], of(3, 4)), Some(4));
    let recorded = ShieldedActivityEntry {
        created_at_ms: 1,
        ..scanned(1)
    };
    let from_balance = notes(vec![sent(1, to, 950)], vec![recorded.clone()]);
    assert_eq!(paid(from_balance, 1), None, "recorded as it was sent");
    // Its row forgot, after a restart, that the Shielded balance paid it: the
    // journal has not.
    let mut spend = one();
    spend.spent = HashSet::from([[1; 32]]);
    assert_eq!(paid(spend, 1), None, "a payment from the Shielded balance");
    let mut spend = two();
    spend.spent = HashSet::from([[1; 32]]);
    assert_eq!(paid(spend, 1), Some(2));
    let landed = ShieldedActivityEntry {
        kind: Kind::ShieldFromAssetLock,
        ..recorded
    };
    let own_apply = notes(vec![sent(1, to, 950)], vec![landed.clone()]);
    assert_eq!(paid(own_apply, 1), Some(1), "this payment's own row");

    // Another device of the phrase finished the lock to itself.
    for back in [950, 900, 999] {
        let mut swept = one();
        swept.own = vec![note(5, back)];
        assert_eq!(paid(swept, 1), None, "{back} came back");
    }
    for unrelated in [899, 1_000] {
        let mut fine = one();
        fine.own = vec![note(5, unrelated)];
        assert_eq!(paid(fine, 1), Some(1), "{unrelated} is not of this lock");
    }
    let mut explained = one();
    explained.own = vec![note(5, 950)];
    explained.rows.push(ShieldedActivityEntry {
        id: [5; 32],
        note_cmxs: vec![[5; 32]],
        ..landed
    });
    assert_eq!(paid(explained, 1), Some(1), "a move of the wallet's own");
}

/// Settled payments of which no older notes were kept count as they did
/// before those were read: a note for each payment in all, and a new one for
/// each open one.
#[test]
fn settled_payments_with_no_older_notes_kept_count_by_number() {
    use crate::platform::shield_used::{Alike, Notes};
    let to = [9; 43];
    for (open, settled, old, new) in (0..=3u8)
        .flat_map(|o| (0..=3u8).map(move |s| (o, s)))
        .flat_map(|(o, s)| (0..=3u8).map(move |n| (o, s, n)))
        .flat_map(|(o, s, n)| (0..=6u8).map(move |m| (o, s, n, m)))
    {
        let sent = (0..old + new).map(|cmx| ShieldedOutgoingNote {
            cmx: [cmx; 32],
            recipient: to.to_vec(),
            value: 950,
            memo: Vec::new(),
            block_height: u64::from(cmx),
        });
        let notes = Notes {
            rows: Vec::new(),
            spent: HashSet::new(),
            linked: HashSet::new(),
            own: Vec::new(),
            sent: sent.collect(),
            before: Some((0..old).map(|cmx| [cmx; 32]).collect()),
        };
        let alike = Alike {
            open: usize::from(open),
            settled: vec![HashSet::new(); usize::from(settled)],
            ..Alike::default()
        };
        let paid = notes.paying(&to, 1_000, 50, alike);
        let counts = open > 0 && new >= open && old + new >= open + settled;
        let first = counts.then_some(vec![[old; 32]]);
        let at = (open, settled, old, new);
        assert_eq!(paid.map(|row| row.note_cmxs), first, "{at:?}");
    }
}

/// Over every small number of payments and notes, an open payment settles
/// only with a new note for each open one, for each settled one made after it,
/// and for each earlier one that none of the older notes can be the own of;
/// and never where a note for each payment in all, and a new one for each open
/// one, would not have been enough.
#[test]
fn settled_payments_count_by_when_they_were_made() {
    use crate::platform::shield_used::{Alike, Notes};
    /// How many of the settled ones, by the older notes each can own, get one
    /// of the `free` ones at best.
    fn matched(owns: &[u8], free: u8) -> usize {
        let Some((first, rest)) = owns.split_first() else {
            return 0;
        };
        let with = (0..8)
            .filter(|n| first & free & (1 << n) != 0)
            .map(|n| 1 + matched(rest, free & !(1 << n)));
        with.max().unwrap_or(0).max(matched(rest, free))
    }
    let to = [9; 43];
    let (mut looked, mut waits_longer) = (0, 0);
    for old in 0..=3u8 {
        let every = (1u8 << old) - 1;
        // Each settled one: made later, or earlier with one of the lists.
        let kinds: Vec<Option<u8>> = (0..=every).map(Some).chain([None]).collect();
        let mut settled: Vec<Vec<Option<u8>>> = vec![vec![]];
        for n in 0..3 {
            let longer: Vec<_> = (settled.iter().filter(|s| s.len() == n))
                .flat_map(|s| kinds.iter().map(|k| [&s[..], &[*k]].concat()))
                .collect();
            settled.extend(longer);
        }
        for settled in &settled {
            let lists: Vec<u8> = settled.iter().copied().flatten().collect();
            let later = settled.len() - lists.len();
            let owns: Vec<u8> = lists.iter().map(|list| every & !list).collect();
            let need = later + lists.len() - matched(&owns, every);
            // A list holds the first notes there were.
            let nested = lists.iter().all(|list| (list & (list + 1)) == 0);
            for (open, new, listed) in (0..=2usize)
                .flat_map(|o| (0..=6u8).map(move |n| (o, n)))
                .flat_map(|(o, n)| [(o, n, true), (o, n, false)])
            {
                let sent = (0..old + new).map(|cmx| ShieldedOutgoingNote {
                    cmx: [cmx; 32],
                    recipient: to.to_vec(),
                    value: 950,
                    memo: Vec::new(),
                    block_height: u64::from(cmx),
                });
                let notes_in = |list: u8| -> HashSet<[u8; 32]> {
                    let there = (0..old).filter(|n| list & (1 << n) != 0);
                    there.map(|cmx| [cmx; 32]).collect()
                };
                let notes = Notes {
                    rows: Vec::new(),
                    spent: HashSet::new(),
                    linked: HashSet::new(),
                    own: Vec::new(),
                    sent: sent.collect(),
                    before: listed.then(|| notes_in(every)),
                };
                let alike = Alike {
                    open,
                    later,
                    settled: lists.iter().map(|list| notes_in(*list)).collect(),
                };
                let paid = notes.paying(&to, 1_000, 50, alike).is_some();
                let at = (open, settled, old, new, listed);
                let all = usize::from(old + new);
                let new = usize::from(new);
                let by_number = match listed {
                    true => new >= open && all >= open + settled.len(),
                    false => all == open + settled.len(),
                };
                let by_number = open > 0 && by_number;
                assert!(!paid || by_number, "settled too soon: {at:?}");
                let enough = open > 0 && new >= open + need;
                match (listed, nested) {
                    (false, _) => assert_eq!(paid, by_number, "{at:?}"),
                    (true, true) => assert_eq!(paid, enough, "{at:?}"),
                    (true, false) => assert!(!paid || enough, "{at:?}"),
                }
                looked += 1;
                waits_longer += usize::from(by_number && !paid);
            }
        }
    }
    assert!(
        looked > 30_000 && waits_longer > 0,
        "{looked} {waits_longer}"
    );
}

/// Only a payment known to be signed after another one counts as later.
#[test]
fn a_payment_is_later_only_where_the_order_says_so() {
    use crate::platform::shield_used::signed_after;
    let [first, next, other] = [1, 2, 3].map(|n| Txid::from_byte_array([n; 32]));
    let order = HashMap::from([(first, 4), (next, 9)]);
    assert!(signed_after(&order, next, first));
    assert!(!signed_after(&order, first, next));
    assert!(!signed_after(&order, first, first));
    assert!(!signed_after(&order, other, first), "not known");
    assert!(!signed_after(&order, next, other), "not known");
}

/// A scan after a restart puts what one batch found in one row: a payment's
/// note beside the wallet's own shield or spend still shows that it arrived,
/// and a lock that came back beside a spend's change still shows that.
#[test]
fn a_used_payment_is_told_from_its_batch() {
    use crate::platform::shield_used::{Alike, Notes};
    use platform_wallet::wallet::shielded::{
        activity::ScanDeriveInput, compute_activity_id, derive_activity_from_scan_data,
    };
    const LOCK: u64 = 1_000;
    const FEE: u64 = 50;
    let (to, me) = ([9u8; 43], [7u8; 43]);
    let own = |cmx: u8, value, by: Option<[u8; 32]>| {
        let mut note_data = vec![0; 115];
        note_data[51..83].copy_from_slice(&by.unwrap_or([0xEE; 32]));
        ShieldedNote {
            block_height: 5,
            note_data,
            ..note(u64::from(cmx), value)
        }
    };
    let out = |cmx: u8, recipient: [u8; 43], value, block_height| ShieldedOutgoingNote {
        cmx: [cmx; 32],
        recipient: recipient.to_vec(),
        value,
        memo: vec![0; 36],
        block_height,
    };
    let paid = |passes: Vec<(Vec<ShieldedNote>, Vec<ShieldedOutgoingNote>)>, before| {
        let (mut notes, mut outgoing) = (Vec::new(), Vec::new());
        let mut rows: Vec<ShieldedActivityEntry> = Vec::new();
        for (n, o) in passes {
            notes.extend(n);
            outgoing.extend(o);
            let existing = (rows.iter())
                .flat_map(|e| e.note_cmxs.iter().map(|c| (*c, e.id)))
                .collect();
            let input = ScanDeriveInput {
                received_memos: Default::default(),
                notes: notes.clone(),
                outgoing: outgoing.clone(),
                own_addresses: vec![me.to_vec()],
            };
            rows.extend(derive_activity_from_scan_data(&input, &existing).new_entries);
        }
        let notes = Notes {
            rows,
            spent: HashSet::new(),
            linked: HashSet::new(),
            own: notes,
            sent: outgoing,
            before,
        };
        let one = Alike {
            open: 1,
            ..Alike::default()
        };
        notes.paying(&to, LOCK, FEE, one)
    };
    let shield = || (vec![own(20, 3_000, None)], vec![out(20, me, 3_000, 5)]);
    let spend_with = |left: u64| {
        let spent = own(30, 5_000, None);
        let change = own(31, left, Some(spent.nullifier));
        let spent = ShieldedNote {
            is_spent: true,
            ..spent
        };
        (vec![spent, change], vec![out(31, me, left, 5)])
    };
    let spend = || spend_with(4_000);
    // A spend's change of what the lock could have made did not come of it.
    for (what, (own, mut sent)) in [
        ("a shield", shield()),
        ("a spend", spend()),
        ("a spend with change like it", spend_with(950)),
    ] {
        sent.push(out(1, to, 950, 5));
        let scan = vec![(own, sent)];
        // Not known to be newer than the payment, it may be the spend's own.
        let older = paid(scan.clone(), None);
        assert_eq!(older.is_some(), what == "a shield", "{what}");
        let row = paid(scan, Some(HashSet::new())).unwrap_or_else(|| panic!("beside {what}"));
        assert_eq!(row.id, compute_activity_id(&[[1; 32]]), "{what}");
        assert_eq!(row.note_cmxs, [[1; 32]], "{what}");
        assert_eq!((row.amount, row.memo), (950, None), "{what}");
        assert_eq!(row.counterparty, Some(to.to_vec()), "{what}");
        assert_eq!(row.status, Status::Confirmed, "{what}");
    }

    let (mut own_notes, mut sent) = spend();
    own_notes.push(own(32, 950, None));
    sent.push(out(32, me, 950, 5));
    let later = (vec![], vec![out(1, to, 950, 6)]);
    let scan = vec![(own_notes, sent), later];
    for before in [None, Some(HashSet::new())] {
        assert_eq!(paid(scan.clone(), before), None, "it came back");
    }
}

/// Lets the next payment go to whom the open ones paid, as the user does: an
/// answer for each known used, and a warning for each other, whose lock reads
/// unused until [`Again::done`].
struct Again {
    warned: Vec<Txid>,
    reads: std::collections::HashMap<OutPoint, SpentRead>,
}

impl Again {
    fn paying(fx: &Fixture, lib: &Arc<FakeShielded>) -> Self {
        let wallet = fx.wallet;
        let warned = run(fx, lib, move |s, lib| async move {
            let mut warned = Vec::new();
            for open in pool::open_shields(&*lib).await.unwrap() {
                let txid = open.lock.outpoint.txid;
                if !crate::platform::shield_used::is_used(&s, wallet, txid).await {
                    warned.push(txid);
                    continue;
                }
                let scope = format!("shield-dispatch:{wallet}");
                let said = r#"[{"arrived":false,"at":1}]"#;
                s.appdb_op(move |db| {
                    db.set_setting_durable(&scope, &format!("said:{txid}"), Some(said))
                })
                .await
                .unwrap();
            }
            warned
        });
        let reads = std::mem::take(&mut *lib.spent_reads.lock().unwrap());
        Self { warned, reads }
    }

    fn done(self, lib: &FakeShielded) {
        *lib.spent_reads.lock().unwrap() = self.reads;
    }
}

/// A payment to someone of 1,000,000 duffs whose apply went unanswered and
/// whose lock Platform then proves used, with no doubt noted about it.
fn used_payment(fx: &Fixture, lib: &Arc<FakeShielded>) -> OutPoint {
    used_payment_to(fx, lib, stranger())
}

fn used_payment_to(fx: &Fixture, lib: &Arc<FakeShielded>, to: OrchardAddress) -> OutPoint {
    let wallet = fx.wallet;
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let to = to.to_bech32m_string(Network::Regtest);
    let again = Again::paying(fx, lib);
    let warned = again.warned.clone();
    let at = run(fx, lib, move |s, lib| async move {
        let quote = pool::payment_quote(&s, &*lib, &to, 1_000_000).await;
        let quote = quote.unwrap();
        let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
        let amount = FundAmount::Duffs { duffs: 1_000_000 };
        let paid = pool::shield_from(
            &s,
            wallet,
            &*lib,
            amount,
            &grant,
            Some(&to),
            None,
            None,
            &warned,
        )
        .await;
        let txid = paid.unwrap().txid;
        let open = pool::open_shields(&*lib).await.unwrap();
        let at = open.iter().map(|o| o.lock.outpoint);
        at.into_iter()
            .find(|at| at.txid.to_string() == txid)
            .unwrap()
    });
    again.done(lib);
    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Consumed);
    earlier::untell(fx, at);
    at
}

fn checked_open(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    checks: &Arc<crate::platform::unfinished_auto::KindChecks>,
) {
    let (wallet, checks) = (fx.wallet, Arc::clone(checks));
    run(fx, lib, move |s, lib| async move {
        while crate::platform::shield_used::check_next(&s, wallet, &*lib, &checks).await {}
    });
}

/// The note, `cmx` its commitment, by which the payment at `at` arrives.
fn delivered(lib: &FakeShielded, at: OutPoint, cmx: u8) -> ShieldedOutgoingNote {
    let funded = lib.funded.lock().unwrap();
    let lock = funded.iter().find(|l| l.outpoint == at).unwrap().amount;
    ShieldedOutgoingNote {
        cmx: [cmx; 32],
        recipient: stranger().to_raw_bytes().to_vec(),
        value: lock * 1_000 - lib.shield_fee().unwrap(),
        memo: Vec::new(),
        block_height: u64::from(cmx),
    }
}

/// A used payment is not taken for another one like it: not for one from
/// before it, not while a second one is open and one note shows, and not for
/// one already named. Each takes a note of its own, which the check's scan
/// finds.
#[test]
fn a_used_payment_takes_no_note_of_another_one_like_it() {
    use crate::platform::shield_used::{Scan, check};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let settles = |lib: &Arc<FakeShielded>, at: OutPoint| {
        let wallet = fx.wallet;
        run(&fx, lib, move |s, lib| async move {
            check(&s, wallet, &*lib, at, Scan::Now).await.1
        })
    };
    // The older note's payment is known only by the note.
    let probe = used_payment(&fx, &lib);
    let old = delivered(&lib, probe, 1);
    lib.sent.lock().unwrap().push(old);
    assert!(settles(&lib, probe));
    assert_eq!(
        lib.linked.lock().unwrap().pop().unwrap().1.note_cmxs,
        [[1; 32]]
    );

    let (first, second) = (used_payment(&fx, &lib), used_payment(&fx, &lib));
    for at in [first, second] {
        assert!(!settles(&lib, at), "only the older note");
    }
    let found = |cmx: u8| {
        let (note, scanned) = (delivered(&lib, first, cmx), Arc::clone(&lib));
        *lib.on_sync.lock().unwrap() = Some(Box::new(move || {
            scanned.sent.lock().unwrap().push(note);
        }));
    };
    found(2);
    assert!(!settles(&lib, first), "one note for two open payments");
    assert!(!settles(&lib, second), "one note for two open payments");
    found(3);
    assert!(settles(&lib, second), "found by the check's own scan");
    assert!(settles(&lib, first), "the note that is left");
    let named: Vec<_> = (lib.linked.lock().unwrap().iter())
        .map(|(txid, row)| (*txid, row.note_cmxs.clone()))
        .collect();
    let want = [(second.txid, vec![[2; 32]]), (first.txid, vec![[3; 32]])];
    assert_eq!(named, want);
    assert!(pending_of(&fx, &lib).is_empty());
}

/// A payment to the wallet's own Shielded address is a move of its own: used
/// is enough.
#[test]
fn a_used_payment_to_the_wallet_itself_is_settled() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let own = OrchardAddress::from_raw_bytes(&fx.engine.block_on(lib.address()).unwrap()).unwrap();
    let at = used_payment_to(&fx, &lib, own);
    let syncs = lib.syncs.load(Ordering::SeqCst);
    checked_open(&fx, &lib, &Arc::default());
    assert_eq!(*lib.settles.lock().unwrap(), [at.txid]);
    assert_eq!(
        lib.syncs.load(Ordering::SeqCst),
        syncs,
        "nothing to look for"
    );
}

/// The background check scans for a used payment once, without the lock a
/// payment the user starts needs, and then only looks at what later passes
/// find.
#[test]
fn the_check_of_a_used_payment_scans_once_and_holds_nothing_up() {
    use crate::platform::unfinished_auto::{KindChecks, RECHECK_AFTER};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let syncs = lib.syncs.load(Ordering::SeqCst);
    let at = used_payment(&fx, &lib);
    assert_eq!(
        lib.syncs.load(Ordering::SeqCst),
        syncs,
        "the payment itself waits for no scan"
    );
    let checks = Arc::new(KindChecks::default());
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let free = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&free);
    *lib.on_sync.lock().unwrap() = Some(Box::new(move || {
        seen.store(
            pool::wallet_lock(&s, wallet).try_lock().is_ok(),
            Ordering::SeqCst,
        );
    }));
    let reads = || lib.spent_asked.lock().unwrap().len();
    checked_open(&fx, &lib, &checks);
    assert!(free.load(Ordering::SeqCst), "the wallet's lock is free");
    let once = (syncs + 1, reads());
    for _ in 0..2 {
        checks.age(RECHECK_AFTER);
        checked_open(&fx, &lib, &checks);
    }
    assert_eq!((lib.syncs.load(Ordering::SeqCst), reads()), once);
    assert_eq!(pending_of(&fx, &lib).len(), 1);

    let note = delivered(&lib, at, 2);
    lib.sent.lock().unwrap().push(note);
    checks.age(RECHECK_AFTER);
    checked_open(&fx, &lib, &checks);
    assert!(pending_of(&fx, &lib).is_empty(), "a later pass found it");
    let refreshes = lib.refreshes_later.load(Ordering::SeqCst);
    assert_eq!(refreshes, 0, "a payment to someone changes no balance");
}

/// An older note of that amount to that person, of a payment this
/// install knows nothing of but the note, is not taken for a lost payment.
#[test]
fn a_used_payment_beside_an_older_note_nobody_named() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let value = delivered(&lib, used_payment(&fx, &lib), 1);
    drop((lib, fx));
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    lib.sent.lock().unwrap().push(value);
    let at = used_payment(&fx, &lib);
    checked_open(&fx, &lib, &Arc::default());
    assert!(lib.linked.lock().unwrap().is_empty(), "took the older note");
    assert_eq!(pending_of(&fx, &lib).len(), 1);
    assert!(!lib.settles.lock().unwrap().contains(&at.txid));
}

/// A payment like [`used_payment`]'s that Platform proves at once, without
/// its note being named.
fn proved_payment(fx: &Fixture, lib: &Arc<FakeShielded>) -> OutPoint {
    let wallet = fx.wallet;
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let to = stranger().to_bech32m_string(Network::Regtest);
    let again = Again::paying(fx, lib);
    let warned = again.warned.clone();
    let at = run(fx, lib, move |s, lib| async move {
        let quote = pool::payment_quote(&s, &*lib, &to, 1_000_000).await;
        let quote = quote.unwrap();
        let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
        let amount = FundAmount::Duffs { duffs: 1_000_000 };
        let paid = pool::shield_from(
            &s,
            wallet,
            &*lib,
            amount,
            &grant,
            Some(&to),
            None,
            None,
            &warned,
        )
        .await;
        let paid = paid.unwrap();
        assert!(matches!(paid.state, ShieldState::Applied { .. }), "set up");
        let locks = lib.shield_locks().await;
        (locks.iter().map(|l| l.outpoint))
            .find(|at| at.txid.to_string() == paid.txid)
            .unwrap()
    });
    again.done(lib);
    at
}

/// Paying the same amount again: the second payment's note is its own. It
/// does not show that the first arrived, with or without an older note like
/// both, and whether or not the notes from before the second were kept. Once
/// there is a note for each, the first is settled, by either.
#[test]
fn the_next_payments_note_does_not_settle_the_one_before() {
    let old = {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        delivered(&lib, proved_payment(&fx, &lib), 1)
    };
    for (older, kept) in [(false, true), (true, true), (false, false), (true, false)] {
        let case = format!("older note: {older}, kept: {kept}");
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let add = |at: OutPoint, cmx: u8| {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
        };
        if older {
            // An older note.
            lib.sent.lock().unwrap().push(old.clone());
        }
        let first = used_payment(&fx, &lib);
        checked_open(&fx, &lib, &Arc::default());
        let next = proved_payment(&fx, &lib);
        if !kept {
            let wallet = fx.wallet;
            run(&fx, &lib, move |s, _| async move {
                forget_before(&s, wallet, next.txid).await;
            });
        }
        add(next, 2);
        checked_open(&fx, &lib, &Arc::default());
        assert!(
            lib.linked.lock().unwrap().is_empty(),
            "took the next one's note ({case})"
        );
        assert!(!lib.settles.lock().unwrap().contains(&first.txid));
        assert_eq!(pending_of(&fx, &lib).len(), 1);

        add(first, 3);
        checked_open(&fx, &lib, &Arc::default());
        assert!(lib.settles.lock().unwrap().contains(&first.txid));
        assert!(pending_of(&fx, &lib).is_empty(), "a note for each: {case}");
    }
}

/// A used payment nothing shows the arrival of stays listed, and once the user
/// said whether it arrived, the same address can be paid from both balances.
#[test]
fn a_used_payment_holds_up_no_other_to_its_address() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let wallet = fx.wallet;
    let at = used_payment(&fx, &lib);
    checked_open(&fx, &lib, &Arc::default());
    let open = [(at.txid.to_string(), true, true)];
    assert_eq!(pending_of(&fx, &lib), open);

    proved_payment(&fx, &lib);

    lib.hooks.store(true, Ordering::SeqCst);
    let grant = fx.grant(10 * NOTE);
    let sent = run(&fx, &lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let options = crate::platform::ShieldedSendOptions::default();
        pool::send(&s, wallet, &*lib, (&to, NOTE), None, &grant, options).await
    });
    assert_eq!(sent.unwrap().state, ShieldedSpendState::Done);
    assert_eq!(pending_of(&fx, &lib), open);
}

/// Takes away what was kept of the notes from before the payment by `txid`.
async fn forget_before(s: &NetworkSession, wallet: crate::WalletId, txid: Txid) {
    let step = s.leases.shield_payment_step(wallet, txid);
    let key = crate::platform::shield_used::before_key(&step.unwrap().unwrap());
    let scope = format!("shield-dispatch:{wallet}");
    s.appdb_op(move |db| {
        assert!(db.setting(&scope, &key)?.is_some(), "set up");
        db.set_setting_durable(&scope, &key, None)
    })
    .await
    .unwrap();
}

/// A payment proved before it, its note there but not named, holds up no
/// used payment, whether or not the notes from before the proved one were
/// kept: the used one settles by the first new note.
#[test]
fn a_used_payment_after_a_proved_one_settles_by_its_own_note() {
    for kept in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let add = |at: OutPoint, cmx: u8| {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
        };
        let proved = proved_payment(&fx, &lib);
        if !kept {
            let wallet = fx.wallet;
            run(&fx, &lib, move |s, _| async move {
                forget_before(&s, wallet, proved.txid).await;
            });
        }
        add(proved, 1);
        let at = used_payment(&fx, &lib);
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(pending_of(&fx, &lib).len(), 1, "only the older note");
        add(at, 2);
        checked_open(&fx, &lib, &Arc::default());
        // No longer listed as open, so a username it paid is free again.
        assert!(pending_of(&fx, &lib).is_empty(), "kept: {kept}");
        let linked = lib.linked.lock().unwrap();
        assert_eq!(linked.last().unwrap().0, at.txid);
        assert_eq!(linked.last().unwrap().1.note_cmxs, [[2; 32]]);
    }
}

/// A payment Platform refused after a penalty made no note: once the rest of
/// its lock is used up, it holds up no other like it. It still counts while
/// that rest is there, where either is not proved, and where the notes from
/// before the open payment were not kept.
#[test]
fn a_payment_that_was_partly_used_accounts_for_no_note() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Rest {
        /// Kept as proved, in credits short of the whole lock.
        Short(u64),
        Zero,
        None,
        Unreadable,
        OfAnother,
    }
    const PENALTY: u64 = 1_000_000;
    let left = Some(SpentRead::Remaining { credits: 1 });
    let used_up = Some(SpentRead::Consumed);
    for (rest, now, settled, listed, counts) in [
        // Recovered, and used up by something else.
        (Rest::Short(PENALTY), used_up, true, true, false),
        (Rest::Short(PENALTY), used_up, false, true, false),
        (Rest::Short(PENALTY), used_up, true, false, true),
        (Rest::Short(PENALTY), left, false, true, true),
        (Rest::Short(PENALTY), left, true, true, true),
        (
            Rest::Short(PENALTY),
            Some(SpentRead::Unread),
            true,
            true,
            true,
        ),
        (Rest::Short(PENALTY), None, true, true, true),
        (Rest::Short(0), used_up, true, true, true),
        (Rest::Zero, used_up, true, true, true),
        (Rest::None, used_up, true, true, true),
        (Rest::Unreadable, used_up, true, true, true),
        (Rest::OfAnother, used_up, true, true, true),
    ] {
        let case = (rest, now, settled, listed);
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let add = |at: OutPoint, cmx: u8| {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
        };
        let probe = used_payment(&fx, &lib);
        let whole = {
            let funded = lib.funded.lock().unwrap();
            funded.iter().find(|l| l.outpoint == probe).unwrap().amount * 1_000
        };
        add(probe, 1);
        checked_open(&fx, &lib, &Arc::default());
        assert!(pending_of(&fx, &lib).is_empty(), "set up");

        let (refused, open) = (used_payment(&fx, &lib), used_payment(&fx, &lib));
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, lib| async move {
            let kept =
                |at, credits| record_remaining(&s, wallet, LockKindId::Shielded, at, credits);
            match rest {
                Rest::Short(by) => kept(refused, whole - by).await,
                Rest::Zero => kept(refused, 0).await,
                Rest::OfAnother => kept(probe, whole - PENALTY).await,
                Rest::Unreadable => {
                    kept(refused, whole - PENALTY).await;
                    let key = format!("recovery.shield.remaining.{refused}");
                    let scope = dw_appdb::local_scope(&wallet.to_string());
                    s.appdb_op(move |db| {
                        assert!(db.setting(&scope, &key)?.is_some(), "set up");
                        db.set_setting_durable(&scope, &key, Some("?"))
                    })
                    .await
                    .unwrap();
                }
                Rest::None => {}
            }
            if settled {
                ShieldedLib::settle(&*lib, refused.txid).await.unwrap();
            }
            if !listed {
                forget_before(&s, wallet, open.txid).await;
            }
        });
        match now {
            Some(now) => lib.spent_reads.lock().unwrap().insert(refused, now),
            None => lib.spent_reads.lock().unwrap().remove(&refused),
        };
        let look = || {
            let wallet = fx.wallet;
            run(&fx, &lib, move |s, lib| async move {
                use crate::platform::shield_used::{Scan, check};
                check(&s, wallet, &*lib, open, Scan::Now).await.1
            })
        };
        assert!(!look(), "no note at all: {case:?}");
        // A shield of the rest delivers less than either payment.
        let mut less = delivered(&lib, open, 2);
        less.value -= PENALTY;
        lib.sent.lock().unwrap().push(less);
        assert!(!look(), "a note of less: {case:?}");
        add(open, 3);
        assert_eq!(look(), !counts, "{case:?}");
        add(open, 4);
        assert!(look(), "a note for each: {case:?}");
    }
}

/// A payment whose rest was recovered made no note, so one like it settles by
/// its own, the first new one, with an older note like both or without one. A
/// payment that did arrive still needs one of its own beside it.
#[test]
fn a_recovered_payment_takes_no_note_from_another() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    let old = {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        delivered(&lib, proved_payment(&fx, &lib), 1)
    };
    // Recovered before the open one or after it, an older note, another
    // payment settled after both; and the new notes the open one then needs.
    for (recovered_first, older, another, needs) in [
        (true, false, false, 1),
        (true, true, false, 1),
        (false, false, false, 1),
        (false, true, false, 1),
        (true, false, true, 2),
        (true, true, true, 2),
        (false, false, true, 2),
        (false, true, true, 2),
    ] {
        for kept in [true, false] {
            let case = (recovered_first, older, another, kept);
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            if older {
                lib.sent.lock().unwrap().push(old.clone());
            }
            let (one, two) = (used_payment(&fx, &lib), used_payment(&fx, &lib));
            let (recovered, open) = match recovered_first {
                true => (one, two),
                false => (two, one),
            };
            if another {
                proved_payment(&fx, &lib);
            }
            let wallet = fx.wallet;
            run(&fx, &lib, move |s, lib| async move {
                let shield = LockKindId::Shielded;
                record_remaining(&s, wallet, shield, recovered, 5_000_000).await;
                ShieldedLib::settle(&*lib, recovered.txid).await.unwrap();
                if !kept {
                    forget_before(&s, wallet, recovered.txid).await;
                }
            });
            let settled = |new: u8| {
                if new > 0 {
                    let note = delivered(&lib, open, 1 + new);
                    lib.sent.lock().unwrap().push(note);
                }
                checked_open(&fx, &lib, &Arc::default());
                pending_of(&fx, &lib).is_empty()
            };
            let after: Vec<_> = (0..=needs).map(settled).collect();
            let expected: Vec<_> = (0..=needs).map(|new| new == needs).collect();
            assert_eq!(after, expected, "{case:?}");
        }
    }
}

/// Looks at the used payment by `at` as "Check again" does; whether it is
/// settled now.
fn looked_at(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint) -> bool {
    use crate::platform::shield_used::{Scan, check};
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        check(&s, wallet, &*lib, at, Scan::Now).await.1
    })
}

/// A payment proved to have made no note is never settled by another one's,
/// whichever of the two is looked at first, whichever was made first, and
/// whether or not the notes from before it were kept. The other one is settled
/// by its own. Where that is not proved, each waits for a note of its own.
#[test]
fn a_payment_that_made_no_note_takes_none_from_another() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    for n in 0..16 {
        let [refused_first, looks_first, kept, proved] = [1, 2, 4, 8].map(|bit| n & bit != 0);
        let case = format!(
            "made first: {refused_first}, looked at first: {looks_first}, \
             kept: {kept}, proved: {proved}"
        );
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let (one, two) = (used_payment(&fx, &lib), used_payment(&fx, &lib));
        let (refused, open) = match refused_first {
            true => (one, two),
            false => (two, one),
        };
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            if proved {
                record_remaining(&s, wallet, LockKindId::Shielded, refused, 5_000_000).await;
            }
            if !kept {
                forget_before(&s, wallet, refused.txid).await;
            }
        });
        let add = |cmx: u8| {
            let note = delivered(&lib, open, cmx);
            lib.sent.lock().unwrap().push(note);
        };
        let order = match looks_first {
            true => [refused, open],
            false => [open, refused],
        };
        lib.spent_asked.lock().unwrap().clear();
        assert!(!looked_at(&fx, &lib, refused), "no note at all: {case}");
        // Its own look has proved its lock used: a second read could fail.
        let asked = lib.spent_asked.lock().unwrap().clone();
        let again = asked.iter().filter(|at| **at == refused).count();
        assert_eq!(again, 1, "{case}");
        add(1);
        for at in order {
            let settled = looked_at(&fx, &lib, at);
            assert_eq!(settled, proved && at == open, "one note: {case}");
        }
        let linked: Vec<_> = {
            let linked = lib.linked.lock().unwrap();
            (linked.iter())
                .map(|(txid, row)| (*txid, row.note_cmxs.clone()))
                .collect()
        };
        match proved {
            true => assert_eq!(linked, [(open.txid, vec![[1; 32]])], "{case}"),
            false => assert_eq!(linked, [], "{case}"),
        }
        // Another note of theirs is not the refused one's either.
        add(2);
        assert_eq!(looked_at(&fx, &lib, refused), !proved, "two notes: {case}");
    }
}

/// What Platform says of several payments like the one looked at is waited for
/// once, not once each. Without an answer they count, so nothing is settled;
/// with one, the payment is settled by its own note.
#[test]
fn a_silent_platform_holds_a_look_up_once() {
    use crate::platform::shield_used::RESTS_WAIT;
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    const MANY: u32 = 6;
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let refused: Vec<_> = (0..MANY).map(|_| used_payment(&fx, &lib)).collect();
    let open = used_payment(&fx, &lib);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        for at in refused {
            record_remaining(&s, wallet, LockKindId::Shielded, at, 5_000_000).await;
        }
    });
    // Known used from here on: its own look asks nothing.
    checked_open(&fx, &lib, &Arc::default());
    let note = delivered(&lib, open, 1);
    lib.sent.lock().unwrap().push(note);

    lib.spent_hangs.store(true, Ordering::SeqCst);
    let began = std::time::Instant::now();
    checked_open(&fx, &lib, &Arc::default());
    let took = began.elapsed();
    assert!(took >= RESTS_WAIT, "set up: {took:?}");
    assert!(took < RESTS_WAIT * (MANY - 1), "{took:?}");
    assert!(lib.settles.lock().unwrap().is_empty());
    assert!(lib.linked.lock().unwrap().is_empty());

    lib.spent_hangs.store(false, Ordering::SeqCst);
    checked_open(&fx, &lib, &Arc::default());
    assert_eq!(*lib.settles.lock().unwrap(), [open.txid]);
}

/// Where what is left of the wallet's locks does not read, a used payment with
/// no note found is not marked as one that nothing shows the arrival of.
#[test]
fn a_rest_that_does_not_read_is_no_sign_of_a_missing_payment() {
    use crate::platform::shield_used::used_key;
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let (one, at) = (used_payment(&fx, &lib), used_payment(&fx, &lib));
    let wallet = fx.wallet;
    let set = move |value: Option<&'static str>| {
        run(&fx, &lib, move |s, _| async move {
            record_remaining(&s, wallet, LockKindId::Shielded, one, 5_000_000).await;
            s.appdb_op(move |db| {
                let scope = dw_appdb::local_scope(&wallet.to_string());
                let kept = db.settings_with_prefix(&scope, "recovery.")?;
                let (key, _) = (kept.iter())
                    .find(|(key, _)| key.contains(".remaining."))
                    .expect("set up");
                db.set_setting_durable(&scope, key, value)
            })
            .await
            .unwrap();
        });
        assert!(!looked_at(&fx, &lib, at));
        let scope = format!("shield-dispatch:{wallet}");
        run(&fx, &lib, move |s, _| async move {
            (s.appdb_op(move |db| db.setting(&scope, &used_key(at.txid)))
                .await)
                .unwrap()
        })
    };
    assert_eq!(set(Some("?")), None);
    assert!(set(None).is_some());
}

/// Alone, or beside a payment that is settled, a payment proved to have made
/// no note stays open too, whatever notes there are.
#[test]
fn a_payment_that_made_no_note_stays_open_beside_a_settled_one() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    for n in 0..8 {
        let [beside, linked, kept] = [1, 2, 4].map(|bit| n & bit != 0);
        let case = format!("beside: {beside}, linked: {linked}, kept: {kept}");
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let refused = used_payment(&fx, &lib);
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            record_remaining(&s, wallet, LockKindId::Shielded, refused, 5_000_000).await;
            if !kept {
                forget_before(&s, wallet, refused.txid).await;
            }
        });
        let add = |cmx: u8| {
            let note = delivered(&lib, refused, cmx);
            lib.sent.lock().unwrap().push(note);
        };
        if beside && linked {
            let other = used_payment(&fx, &lib);
            add(1);
            assert!(looked_at(&fx, &lib, other), "set up: {case}");
        } else if beside {
            proved_payment(&fx, &lib);
            add(1);
        }
        for cmx in 2..=4 {
            assert!(!looked_at(&fx, &lib, refused), "before note {cmx}: {case}");
            add(cmx);
        }
        assert!(!looked_at(&fx, &lib, refused), "{case}");
        let links = lib.linked.lock().unwrap();
        assert!(
            links.iter().all(|(txid, _)| *txid != refused.txid),
            "{case}"
        );
    }
}

/// A payment settled without its note being named leaves a note that
/// is not taken for another payment like it.
#[test]
fn a_used_payment_beside_a_settled_one_with_no_link() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let (settled, open) = (used_payment(&fx, &lib), used_payment(&fx, &lib));
    let (l, txid) = (Arc::clone(&lib), settled.txid);
    fx.engine
        .block_on(async move { ShieldedLib::settle(&*l, txid).await.unwrap() });
    let note = delivered(&lib, settled, 1);
    lib.sent.lock().unwrap().push(note);
    checked_open(&fx, &lib, &Arc::default());
    let settles = lib.settles.lock().unwrap().clone();
    assert!(settles.contains(&settled.txid), "set up");
    assert!(!settles.contains(&open.txid), "took the settled one's note");
}

/// A stop between naming a payment's note and settling its lock: the next
/// look takes it as arrived, with nothing to scan for.
#[test]
fn a_used_payment_whose_note_is_named_is_settled() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = used_payment(&fx, &lib);
    let row = ShieldedActivityEntry {
        note_cmxs: vec![[1; 32]],
        ..entry(Kind::Sent, 1, Status::Confirmed)
    };
    let l = Arc::clone(&lib);
    fx.engine
        .block_on(async move { ShieldedLib::link_payment(&*l, at.txid, row).await })
        .unwrap();
    checked_open(&fx, &lib, &Arc::default());
    assert_eq!(*lib.settles.lock().unwrap(), [at.txid]);
}

/// A look due soon is not kept waiting by one due later.
#[test]
fn the_check_of_open_shields_wakes_for_the_soonest() {
    use std::time::{Duration, Instant};
    let checks = crate::platform::shield_used::OwnChecks::default();
    let wallet = crate::WalletId([1; 32]);
    let now = Instant::now();
    let (soon, later) = (
        now + Duration::from_secs(30),
        now + Duration::from_secs(600),
    );
    assert!(checks.wakes_at(wallet, later));
    assert!(!checks.wakes_at(wallet, later), "one wait is enough");
    assert!(checks.wakes_at(wallet, soon));
    assert!(!checks.wakes_at(wallet, later));
    assert!(checks.woke(wallet, soon));
    assert!(!checks.woke(wallet, later), "its place was taken");
    assert!(checks.wakes_at(wallet, later), "none is waited for");
}

/// While another pass runs, the check can't scan: it says nothing of the
/// payment yet, and looks again soon, not after its usual ten minutes.
#[test]
fn a_used_payment_is_looked_at_soon_again_where_the_scan_could_not_run() {
    use crate::platform::unfinished_auto::{KindChecks, PUT_OFF};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = used_payment(&fx, &lib);
    let checks = Arc::new(KindChecks::default());
    let used = || {
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            crate::platform::shield_used::is_used(&s, wallet, at.txid).await
        })
    };
    let syncs = || lib.syncs.load(Ordering::SeqCst);
    let first = syncs();
    lib.sync_success.store(false, Ordering::SeqCst);
    checked_open(&fx, &lib, &checks);
    assert!(!used());
    assert!(checks.next_wakeup() <= PUT_OFF);
    checked_open(&fx, &lib, &checks);
    assert_eq!(syncs(), first + 1, "not at once");
    checks.age(PUT_OFF);
    checked_open(&fx, &lib, &checks);
    assert_eq!(syncs(), first + 2);
    assert!(checks.next_wakeup() > PUT_OFF, "then less often");
    lib.sync_success.store(true, Ordering::SeqCst);
    checks.age(PUT_OFF * 2);
    checked_open(&fx, &lib, &checks);
    assert!(used());
}

/// A stop between Platform's taking a payment and the wallet's noting it
/// leaves the lock as one never applied. Once the check finds it used, it
/// blocks no new shield.
#[test]
fn a_used_payment_the_check_finds_blocks_no_new_shield() {
    let fx = Fixture::new(0);
    let at = used_payment(&fx, &real_rows(&fx));
    let restarted = Arc::new(FakeShielded {
        locks: vec![LockInfo {
            outpoint: at,
            ..lock(1, LockStatus::InstantSendLocked)
        }],
        own: Some(HashSet::from([at.txid])),
        ..FakeShielded::default()
    });
    (restarted.spent_reads.lock().unwrap()).insert(at, SpentRead::Consumed);
    let quote = || {
        let wallet = fx.wallet;
        run(&fx, &restarted, move |s, lib| async move {
            pool::shield_quote(&s, wallet, &*lib, 1_000_000)
                .await
                .map(drop)
        })
    };
    assert_eq!(code(quote()), "shielded.shield_pending");
    checked_open(&fx, &restarted, &Arc::default());
    assert_eq!(
        pending_of(&fx, &restarted),
        [(at.txid.to_string(), true, true)]
    );
    quote().unwrap();
}

/// What was sent before a payment is kept only when it can be known at once.
#[test]
fn a_payment_waits_for_no_running_scan() {
    use crate::platform::shield_used::sent_before;
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let to = stranger().to_raw_bytes();
    lib.sent.lock().unwrap().push(ShieldedOutgoingNote {
        cmx: [3; 32],
        recipient: to.to_vec(),
        value: 1,
        memo: Vec::new(),
        block_height: 1,
    });
    let before = || {
        run(&fx, &lib, move |_, lib| async move {
            sent_before(&*lib, &to).await
        })
    };
    assert_eq!(before(), Some(hex::encode([3; 32])));
    lib.sync.lock().unwrap().syncing = true;
    assert_eq!(before(), None);
}

/// DEC-1045 (c): Platform's "already consumed" is no settle evidence. A
/// lock it answers so pends "Checking" however often a resume hears it,
/// until a proved apply settles it, and each resume applies the same
/// outpoint (b). A lock of ours a restore read back from the chain pends
/// the same; one no shield step signed is history. Neither blocks a new
/// shield (it may never settle); any other pending lock does. Nothing is
/// told apart before the journal is read.
#[test]
fn a_shield_lock_of_unknown_consumption_pends_until_a_proved_apply() {
    let fx = Fixture::new(0);
    let txid = |n: u8| lock(n, LockStatus::Broadcast).outpoint.txid;
    let quote = |lib: &Arc<FakeShielded>| {
        let wallet = fx.wallet;
        run(&fx, lib, move |s, lib| async move {
            pool::shield_quote(&s, wallet, &*lib, 1_000_000)
                .await
                .map(drop)
        })
    };
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(1, LockStatus::InstantSendLocked)],
        own: Some(HashSet::from([txid(1)])),
        ..FakeShielded::default()
    });
    // Not applied yet: it blocks a new shield.
    assert_eq!(code(quote(&lib)), "shielded.shield_pending");
    for _ in 0..2 {
        let state = resume_with(&fx, &lib, 1, Ok(Applied::Taken));
        assert_eq!(state, ShieldState::ConsumptionUnknown);
        assert!(lib.settles.lock().unwrap().is_empty(), "nothing settled");
        assert_eq!(pending_of(&fx, &lib), [(txid(1).to_string(), true, true)]);
        quote(&lib).unwrap();
    }
    let state = resume_with(&fx, &lib, 1, Ok(Applied::Done));
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    assert_eq!(*lib.settles.lock().unwrap(), [txid(1)]);
    assert!(pending_of(&fx, &lib).is_empty());
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [lock(1, LockStatus::Broadcast).outpoint; 3]
    );

    // The library holds ours `RecoveredFromChain`, as a restore reads it
    // back; lock 6 is another install's; lock 2 is ours, not applied.
    let lib = Arc::new(FakeShielded {
        locks: vec![
            lock(1, LockStatus::RecoveredFromChain),
            lock(6, LockStatus::RecoveredFromChain),
        ],
        own: Some(HashSet::from([txid(1), txid(2)])),
        ..FakeShielded::default()
    });
    assert_eq!(pending_of(&fx, &lib), [(txid(1).to_string(), true, true)]);
    quote(&lib).unwrap();
    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
    let history = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid(6).to_string(), &grant).await
    });
    assert_eq!(code(history), "invalid_argument");
    let lib = Arc::new(FakeShielded {
        locks: vec![
            lock(1, LockStatus::RecoveredFromChain),
            lock(2, LockStatus::InstantSendLocked),
        ],
        own: Some(HashSet::from([txid(1), txid(2)])),
        ..FakeShielded::default()
    });
    assert_eq!(code(quote(&lib)), "shielded.shield_pending");

    // Before the journal is read: no pending list, the shield calls wait.
    let unread = Arc::new(FakeShielded {
        locks: vec![lock(1, LockStatus::Broadcast)],
        own: None,
        ..FakeShielded::default()
    });
    let status = run(&fx, &unread, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(status.pending_shields.is_empty());
    assert_eq!(code(quote(&unread)), "platform.unavailable");
}

/// #402: this device's own shield that Platform refused after a penalty (its
/// apply failed after the signature, and Platform's proved state shows the
/// lock partly used) is kept with what is left: no longer a pending shield,
/// so it blocks no shield and its "Check again" signs nothing, and the
/// unfinished transfers list it Recoverable. A lock Platform has not proved
/// partly used stays pending.
#[test]
fn an_own_shield_refused_after_a_penalty_leaves_the_pending_shields() {
    let fx = Fixture::new(0);
    let (partly, plain) = (
        lock(1, LockStatus::InstantSendLocked),
        lock(2, LockStatus::InstantSendLocked),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![partly.clone(), plain.clone()],
        own: Some(HashSet::from([partly.outpoint.txid, plain.outpoint.txid])),
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    lib.spent_reads.lock().unwrap().insert(
        partly.outpoint,
        SpentRead::Remaining {
            credits: 600_000_000,
        },
    );

    for n in [1, 2] {
        assert_eq!(
            resume_with(&fx, &lib, n, Ok(Applied::Unknown)),
            ShieldState::ConsumptionUnknown
        );
    }
    let pending: Vec<_> = pending_of(&fx, &lib).into_iter().map(|p| p.0).collect();
    assert_eq!(
        pending,
        [plain.outpoint.txid.to_string()],
        "only the unproved one pends"
    );

    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
    let txid = partly.outpoint.txid.to_string();
    let again = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid, &grant).await
    });
    let again = again.unwrap();
    assert_eq!(
        (again.state, again.used_before),
        (ShieldState::ConsumptionUnknown, true),
        "no Check again of a partly used lock"
    );
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [plain.outpoint],
        "none is signed for a lock partly used"
    );

    let listed = run(&fx, &lib, move |s, lib| async move {
        let kind = crate::platform::unfinished_shields::ShieldLocks::new(&s, wallet, &*lib);
        crate::platform::unfinished_locks::detect(&kind)
            .await
            .unwrap()
    });
    let state = |at: OutPoint| {
        let l = listed
            .iter()
            .find(|l| l.txid == at.txid.to_string())
            .unwrap();
        (l.state, l.remaining_credits)
    };
    use crate::platform::unfinished_locks::UnfinishedState;
    assert_eq!(
        state(partly.outpoint),
        (UnfinishedState::Recoverable, Some(600_000_000))
    );
    assert_eq!(state(plain.outpoint).0, UnfinishedState::Checking);
}

/// E1 r1 R1-2: a shield whose apply failed after its transition was
/// signed may have executed: it pends "Checking", never `NotApplied`, and
/// blocks no new shield. That shield funds a new lock of the wallet's
/// coins and applies that lock, never the pending one; "Check again"
/// applies the pending one's same outpoint (DEC-1045 (b)), and only its
/// proved apply settles it.
#[test]
fn an_unknown_shield_pends_and_resume_applies_the_same_lock() {
    let fx = Fixture::new(0);
    let pending = lock(1, LockStatus::InstantSendLocked);
    let lib = Arc::new(FakeShielded {
        locks: vec![pending.clone()],
        own: Some(HashSet::from([pending.outpoint.txid])),
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));

    // The pending lock's apply fails after its signature.
    let state = resume_with(&fx, &lib, 1, Ok(Applied::Unknown));
    assert_eq!(state, ShieldState::ConsumptionUnknown);
    assert!(lib.unknown.lock().unwrap().contains(&pending.outpoint.txid));
    assert!(lib.settles.lock().unwrap().is_empty());

    // A new shield: a new lock, applied itself; its apply is lost too.
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 2_000_000));
    let shielded = run(&fx, &lib, move |s, lib| async move {
        pool::shield(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
        )
        .await
    })
    .unwrap();
    let new = lib.funded.lock().unwrap()[0].outpoint;
    assert_ne!(new, pending.outpoint);
    assert_eq!(shielded.txid, new.txid.to_string());
    assert_eq!(shielded.state, ShieldState::ConsumptionUnknown);
    assert_eq!(*lib.applied.lock().unwrap(), [pending.outpoint, new]);
    let mut listed = pending_of(&fx, &lib);
    listed.sort();
    let mut expected = vec![
        (pending.outpoint.txid.to_string(), true, true),
        (new.txid.to_string(), true, true),
    ];
    expected.sort();
    assert_eq!(listed, expected);

    // "Check again" on the new one: the same outpoint, proved, settled.
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let (txid, grant) = (new.txid.to_string(), shield_grant(&fx, 1));
    let state = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid, &grant).await
    })
    .unwrap()
    .state;
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    assert_eq!(*lib.applied.lock().unwrap(), [pending.outpoint, new, new]);
    assert_eq!(*lib.settles.lock().unwrap(), [new.txid]);
    assert_eq!(lib.funded.lock().unwrap().len(), 1, "no other lock");
}

/// A refusal before the lock's key signed anything is `NotApplied`:
/// nothing reached Platform, the lock pends as not applied (it blocks a
/// new shield) and is not marked unknown.
#[test]
fn a_shield_refused_before_its_signature_is_not_applied() {
    let fx = Fixture::new(0);
    let pending = lock(1, LockStatus::InstantSendLocked);
    let lib = Arc::new(FakeShielded {
        locks: vec![pending.clone()],
        own: Some(HashSet::from([pending.outpoint.txid])),
        ..FakeShielded::default()
    });
    let state = resume_with(&fx, &lib, 1, Err(PlatformError::Unavailable));
    assert_eq!(
        state,
        ShieldState::NotApplied {
            error: "platform.unavailable".into()
        }
    );
    assert!(lib.unknown.lock().unwrap().is_empty());
    assert_eq!(
        pending_of(&fx, &lib),
        [(pending.outpoint.txid.to_string(), true, false)]
    );
}

/// The library's result maps by whether the lock's key signed: an error
/// after a signature is unknown (it may follow the submission), before
/// one it is a refusal; "already consumed" is `Taken` either way.
#[test]
fn a_shield_result_is_unknown_once_its_transition_was_signed() {
    let lost = || PlatformWalletError::ShieldedBuildError("no result".into());
    assert_eq!(
        pool::applied_from(Ok(()), OutPoint::null(), true).unwrap(),
        Applied::Done
    );
    assert_eq!(
        pool::applied_from(Err(lost()), OutPoint::null(), true).unwrap(),
        Applied::Unknown
    );
    assert!(pool::applied_from(Err(lost()), OutPoint::null(), false).is_err());
    for signed in [false, true] {
        let consumed = PlatformWalletError::AssetLockAlreadyConsumed(OutPoint::null());
        assert_eq!(
            pool::applied_from(Err(consumed), OutPoint::null(), signed).unwrap(),
            Applied::Taken
        );
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        use key_wallet::Signer;
        let path = key_wallet::bip32::DerivationPath::default();
        let refusing = TestSigner(false);
        let witness = pool::Witnessed::new(&refusing);
        assert!(witness.public_key(&path).await.is_ok());
        assert!(witness.sign_ecdsa(&path, [1; 32]).await.is_err());
        assert!(!witness.signed(), "a refused signature is none");
        let signing = TestSigner(true);
        let witness = pool::Witnessed::new(&signing);
        witness.sign_ecdsa(&path, [1; 32]).await.unwrap();
        assert!(witness.signed());
    });
}

/// Signs with a fixed key when `.0`, else refuses.
struct TestSigner(bool);

fn test_key() -> secp256k1::SecretKey {
    secp256k1::SecretKey::from_secret_bytes([7; 32]).unwrap()
}

#[async_trait::async_trait]
impl key_wallet::Signer for TestSigner {
    type Error = dw_vault::SignerError;

    fn supported_methods(&self) -> &[key_wallet::SignerMethod] {
        &[key_wallet::SignerMethod::Digest]
    }

    async fn sign_ecdsa(
        &self,
        _: &key_wallet::bip32::DerivationPath,
        sighash: [u8; 32],
    ) -> Result<
        (
            dashcore::ecdsa::EcdsaSignature,
            dashcore::ecdsa::EcdsaPublicKey,
        ),
        Self::Error,
    > {
        if !self.0 {
            return Err(dw_vault::SignerError::PathNotAllowed("refused".into()));
        }
        let key = test_key();
        let message = secp256k1::Message::from_digest(sighash);
        Ok((
            secp256k1::ecdsa::sign(message, &key).into(),
            key.public_key().into(),
        ))
    }

    async fn public_key(
        &self,
        _: &key_wallet::bip32::DerivationPath,
    ) -> Result<dashcore::ecdsa::EcdsaPublicKey, Self::Error> {
        Ok(test_key().public_key().into())
    }
}

/// The unknown marks live in `app.sqlite`, per wallet, across a reopen.
#[test]
fn unknown_shield_marks_survive_a_reopen() {
    let dir = dw_testutil::private_tempdir();
    let path = dir.path().join("app.sqlite");
    let (a, b) = (crate::WalletId([1; 32]), crate::WalletId([2; 32]));
    let txid = |n: u8| lock(n, LockStatus::Broadcast).outpoint.txid;
    {
        let db = dw_appdb::AppDb::open(&path).unwrap();
        assert!(pool::read_unknown_shields(&db, a).unwrap().is_empty());
        pool::mark_unknown_shield(&db, a, txid(1)).unwrap();
        pool::mark_unknown_shield(&db, a, txid(1)).unwrap();
        pool::mark_unknown_shield(&db, a, txid(3)).unwrap();
    }
    let db = dw_appdb::AppDb::open(&path).unwrap();
    assert_eq!(
        pool::read_unknown_shields(&db, a).unwrap(),
        HashSet::from([txid(1), txid(3)])
    );
    assert!(pool::read_unknown_shields(&db, b).unwrap().is_empty());
}

/// An incoming row (cmx `n`, `created_at_ms` `at_ms`) or an outgoing one.
fn row(n: u32, direction: Direction, at_ms: u64) -> ShieldedActivityEntry {
    let mut id = [0xEE; 32];
    id[..4].copy_from_slice(&n.to_be_bytes());
    ShieldedActivityEntry {
        id,
        direction,
        created_at_ms: at_ms,
        note_cmxs: vec![id],
        ..entry(Kind::Received, 1, Status::Confirmed)
    }
}

fn facts(fx: &Fixture, lib: &Arc<FakeShielded>) -> ShieldedFacts {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let mut facts = ShieldedFacts::default();
        pool::registration_facts(&s, wallet, &*lib, &mut facts)
            .await
            .unwrap();
        facts
    })
}

/// A registration's quote and start read their facts here: while the
/// library cannot spend from the key set they refuse `platform.unavailable`
/// before any read, so before the start takes a fallback. Mutant: no check.
#[test]
fn registration_facts_refuse_first_while_spends_are_off() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    *lib.pool_notes.lock().unwrap() = Some(300);
    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    let (refused, read) = run(&fx, &lib, move |s, lib| async move {
        let mut facts = ShieldedFacts::default();
        let refused = pool::registration_facts(&s, wallet, &*lib, &mut facts).await;
        (refused.unwrap_err().code(), facts.pool_notes)
    });
    assert_eq!(refused, "platform.unavailable");
    assert_eq!(read, None, "nothing read");
    lib.no_keyset_spends.store(false, Ordering::SeqCst);
    assert_eq!(facts(&fx, &lib).pool_notes, Some(300));
}

fn rested(facts: &ShieldedFacts, now: u64) -> (bool, Option<u64>) {
    let r = shielded_readiness(version(LATEST), facts, Some(NOTE), now);
    let rested = r.checks.iter().find(|c| c.check == ShieldedCheck::Rested);
    (rested.unwrap().ready, r.ready_at)
}

/// C-funding F16, F17: each source of an unsettled spend holds the
/// registration alone (the journal's and the markers' also with the pool
/// unbound), and the rest runs from the newest incoming row in seconds,
/// past the first history page.
#[test]
fn registration_facts_read_each_unsettled_source_and_the_newest_incoming_row() {
    let fx = Fixture::new(0);
    let at = 1_700_000_000;
    let mut activity: Vec<_> = (0..520)
        .map(|n| row(n, Direction::Out, (at + 99) * 1000))
        .collect();
    activity.push(ShieldedActivityEntry {
        kind: Kind::ShieldFromAssetLock,
        ..row(520, Direction::In, at * 1000 + 999)
    });
    let payment = ShieldedActivityEntry {
        kind: Kind::ShieldFromAssetLock,
        ..row(521, Direction::In, (at + 100) * 1000)
    };
    activity.push(payment.clone());
    let lib = Arc::new(FakeShielded {
        notes: Vec::new(),
        activity,
        kept: vec![ShieldedActivityEntry {
            kind: Kind::Sent,
            direction: Direction::Out,
            ..payment
        }],
        rest: Mutex::new(Some(pool::RestClock {
            scanned: true,
            ..Default::default()
        })),
        ..FakeShielded::default()
    });
    let settled = facts(&fx, &lib);
    assert!(settled.synced && settled.rest_known && !settled.unsettled);
    assert_eq!(settled.latest_incoming, Some(at));
    lib.held.lock().unwrap().insert([1; 32]);
    assert!(facts(&fx, &lib).unsettled, "held");
    lib.held.lock().unwrap().clear();
    lib.unresolved.lock().unwrap().push(unresolved(1));
    assert!(facts(&fx, &lib).unsettled, "unresolved");
    lib.unresolved.lock().unwrap().clear();
    assert!(!facts(&fx, &lib).unsettled);
    let unbound = Arc::new(FakeShielded {
        bound: false,
        ..FakeShielded::default()
    });
    assert!(!facts(&fx, &unbound).unsettled);
    (fx.engine.block_on(fx.s.leases.record_unrecorded_spend(
        fx.wallet,
        [9; 32],
        [7; 32],
        vec![[8; 32]],
    )))
    .unwrap();
    assert!(facts(&fx, &lib).unsettled, "marked");
    assert!(facts(&fx, &unbound).unsettled, "marked, unbound");
    let fx = Fixture::new(0);
    fx.engine.block_on(fx.s.leases.close_journal());
    assert!(!fx.s.leases.journal_ready());
    assert!(facts(&fx, &lib).unsettled, "journal");
    assert!(facts(&fx, &unbound).unsettled, "journal, unbound");
}

/// Ruling M2a: a note first seen in the wallet's first completed scan is
/// restored and rested once synced; one first seen after it rests three
/// hours from then, and a later pass does not move that; before the first
/// scan completes the rest is unknown.
#[test]
fn a_note_seen_after_the_first_scan_rests_three_hours_and_the_first_scans_at_once() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        activity: vec![row(1, Direction::In, 0)],
        ..FakeShielded::default()
    });
    let now = crate::events::unix_now();
    let before = facts(&fx, &lib);
    assert!(!before.rest_known);
    assert_eq!(rested(&before, now), (false, None), "first scan pending");
    let pass = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, |_, lib| async move {
            pool::observe_rest(&*lib, true, crate::events::unix_now())
                .await
                .unwrap()
        })
    };
    assert_eq!(pass(&lib), Some(None));
    let restored = facts(&fx, &lib);
    assert!(restored.rest_known);
    assert_eq!(rested(&restored, now), (true, None), "restored, synced");
    let unsynced = ShieldedFacts {
        synced: false,
        ..restored
    };
    assert!(!rested(&unsynced, now).0);

    lib.rows.lock().unwrap().push(row(2, Direction::In, 0));
    let first = pass(&lib).flatten().unwrap();
    assert!(first >= now);
    lib.rows.lock().unwrap().push(row(3, Direction::Out, 0));
    let later = facts(&fx, &lib);
    assert_eq!(later.latest_incoming, Some(first), "a later pass keeps it");
    let end = first + SHIELDED_REST_SECS;
    assert_eq!(rested(&later, end - 1), (false, Some(end)));
    assert_eq!(rested(&later, end), (true, None));
}

/// A payment another wallet sent, found by a pass after the wallet's first
/// scan, is dated when the engine first saw it, before and after the rest
/// clock records it; one restored in the first scan stays undated, and so
/// does a row a scan derived that is not incoming.
#[test]
fn a_shielded_payment_received_after_the_first_scan_is_dated_when_first_seen() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        activity: vec![row(1, Direction::In, 0)],
        ..FakeShielded::default()
    });
    let observe = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, |_, lib| async move {
            pool::observe_rest(&*lib, true, crate::events::unix_now())
                .await
                .unwrap()
        })
    };
    let dates = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, |_, lib| async move {
            (pool::history(&*lib, 0, 10).await.unwrap().into_iter())
                .map(|a| (a.id, a.created_at))
                .collect::<std::collections::HashMap<_, _>>()
        })
    };
    let id = |n: u32| hex::encode(row(n, Direction::In, 0).id);
    assert_eq!(dates(&lib)[&id(1)], None, "before the first scan");
    observe(&lib);
    assert_eq!(dates(&lib)[&id(1)], None, "restored");

    let before = crate::events::unix_now();
    lib.rows.lock().unwrap().push(row(2, Direction::In, 0));
    lib.rows.lock().unwrap().push(row(3, Direction::Out, 0));
    let unrecorded = dates(&lib)[&id(2)].expect("dated before the clock records it");
    assert!(unrecorded >= before);
    let recorded = observe(&lib).flatten().unwrap();
    let shown = dates(&lib);
    assert_eq!(shown[&id(2)], Some(recorded));
    assert_eq!(shown[&hex::encode(row(3, Direction::Out, 0).id)], None);
    assert_eq!(shown[&id(1)], None);
}

/// A receipt a scan derives late (a library upgrade splits it out of
/// another row) is first seen long after its note arrived, so the recorded
/// notes after it in the commitment tree date it: restored before a
/// restored note, that note's time before a dated one, in the history and
/// in the rest, before and after the clock records it. A note with none
/// after it, and an unspent one, is first seen now; so is one before a note
/// of a row this device recorded, whose time may be from before it reached
/// the chain. Mutants: no order; an unspent note ordered; a recorded row's
/// note a bound.
#[test]
fn a_spent_note_first_seen_late_is_dated_by_the_notes_after_it() {
    let fx = Fixture::new(0);
    let id = |n: u32| row(n, Direction::In, 0).id;
    let own = |n: u32, position: u64, is_spent: bool| ShieldedNote {
        cmx: id(n),
        is_spent,
        ..note(position, 1)
    };
    let with = |notes: Vec<ShieldedNote>| {
        Arc::new(FakeShielded {
            activity: (1..=notes.len() as u32)
                .map(|n| row(n, Direction::In, 0))
                .collect(),
            notes,
            rest: Mutex::new(Some(pool::RestClock {
                scanned: true,
                seen: [(id(2), 0), (id(4), 50)].into(),
            })),
            ..FakeShielded::default()
        })
    };
    let observe = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, |_, lib| async move {
            pool::observe_rest(&*lib, true, crate::events::unix_now())
                .await
                .unwrap()
        })
    };
    let dates = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, |_, lib| async move {
            (pool::history(&*lib, 0, 10).await.unwrap().into_iter())
                .map(|a| (a.id, a.created_at))
                .collect::<std::collections::HashMap<_, _>>()
        })
    };
    let date = |lib: &Arc<FakeShielded>, n: u32| dates(lib)[&hex::encode(id(n))];
    let old = vec![
        own(1, 10, true),
        own(2, 20, false),
        own(3, 30, true),
        own(4, 40, false),
    ];

    let lib = with(old.clone());
    assert_eq!(date(&lib, 1), None, "before a restored note");
    assert_eq!(date(&lib, 3), Some(50), "before a note seen at 50");
    assert_eq!(observe(&lib), Some(Some(50)), "neither rests from now");
    let recorded = lib.rest.lock().unwrap().clone().unwrap();
    assert!(recorded.seen[&id(1)] > 50 && recorded.seen[&id(3)] > 50);
    assert_eq!((date(&lib, 1), date(&lib, 3)), (None, Some(50)), "recorded");
    assert_eq!(facts(&fx, &lib).latest_incoming, Some(50));

    let before = crate::events::unix_now();
    let lib = with([old, vec![own(5, 35, false), own(6, 60, true)]].concat());
    assert!(
        date(&lib, 5).unwrap() >= before,
        "unspent: seen as it arrived"
    );
    assert!(
        date(&lib, 6).unwrap() >= before,
        "no recorded note after it"
    );
    assert!(observe(&lib).flatten().unwrap() >= before);

    let lib = Arc::new(FakeShielded {
        activity: vec![row(1, Direction::In, 0), row(2, Direction::In, 70_000)],
        notes: vec![own(1, 10, true), own(2, 20, false)],
        rest: Mutex::new(Some(pool::RestClock {
            scanned: true,
            seen: [(id(2), 0)].into(),
        })),
        ..FakeShielded::default()
    });
    assert!(
        date(&lib, 1).unwrap() >= before,
        "a recorded row is no bound"
    );
    assert!(observe(&lib).flatten().unwrap() >= before);
}

/// Ruling M9: a note the clock's write dropped (a removed wallet's insert
/// is ignored, `Ok`) is first seen now, never rested.
#[test]
fn a_note_the_write_dropped_rests_from_now() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        rest: Mutex::new(Some(pool::RestClock {
            scanned: true,
            ..Default::default()
        })),
        drops_rest: AtomicBool::new(true),
        ..FakeShielded::default()
    });
    let now = crate::events::unix_now();
    let facts = facts(&fx, &lib);
    assert!(lib.rest.lock().unwrap().as_ref().unwrap().seen.is_empty());
    let seen = facts.latest_incoming.unwrap();
    assert!(seen >= now);
    assert_eq!(
        rested(&facts, now),
        (false, Some(seen + SHIELDED_REST_SECS))
    );
}

/// Ruling M2a: a rest clock that cannot be read is not rested, with no
/// time to wait for, and the quote still reads.
#[test]
fn an_unreadable_rest_clock_is_not_rested() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        activity: vec![row(1, Direction::In, 0)],
        ..FakeShielded::default()
    });
    *lib.rest.lock().unwrap() = None;
    let facts = facts(&fx, &lib);
    assert!(!facts.rest_known && facts.synced);
    assert_eq!(rested(&facts, crate::events::unix_now()), (false, None));
}

/// The library's premise the clock answers (platform-wallet 72d0a3e7
/// `activity.rs:455-473`): a scan-derived `Received` row carries no time,
/// and its note's commitment.
#[test]
fn a_scanned_receive_has_no_time_but_its_commitment() {
    let input = platform_wallet::wallet::shielded::activity::ScanDeriveInput {
        received_memos: Default::default(),
        notes: vec![ShieldedNote {
            note_data: vec![0; 115],
            ..note(0, NOTE)
        }],
        outgoing: Vec::new(),
        own_addresses: vec![vec![1; 43]],
    };
    let derived = platform_wallet::wallet::shielded::derive_activity_from_scan_data(
        &input,
        &Default::default(),
    );
    let [row] = &derived.new_entries[..] else {
        panic!("{derived:?}")
    };
    assert_eq!(
        (row.kind.clone(), row.direction),
        (Kind::Received, Direction::In)
    );
    assert_eq!(row.created_at_ms, 0);
    assert_eq!(row.note_cmxs, vec![note(0, NOTE).cmx]);
}

/// Ruling M2b: an unspent own note rests whatever row the library files it
/// under, as platform-wallet's scan derives them: a shield from another
/// device of a wallet that has spent (a `SelfTransfer`, not incoming), and a
/// payment in the same batch as an own operation.
#[test]
fn every_unspent_own_note_rests_whatever_row_it_has() {
    use platform_wallet::wallet::shielded::{
        ScanDeriveInput, ShieldedOutgoingNote, derive_activity_from_scan_data,
    };
    let own = vec![1u8; 43];
    let at = |n, height| ShieldedNote {
        block_height: height,
        note_data: vec![0; 115],
        ..note(n, NOTE)
    };
    let (spent, shield) = (
        ShieldedNote {
            is_spent: true,
            ..at(1, 1)
        },
        at(2, 5),
    );
    let from_device = derive_activity_from_scan_data(
        &ScanDeriveInput {
            received_memos: Default::default(),
            notes: vec![spent, shield.clone()],
            outgoing: vec![ShieldedOutgoingNote {
                cmx: shield.cmx,
                recipient: own.clone(),
                value: NOTE,
                memo: vec![0; 36],
                block_height: 5,
            }],
            own_addresses: vec![own.clone()],
        },
        &Default::default(),
    )
    .new_entries;
    let filed = (from_device.iter()).find(|e| e.note_cmxs.contains(&shield.cmx));
    assert_eq!(filed.unwrap().direction, Direction::SelfTransfer);
    let (change, theirs) = (at(3, 7), at(4, 7));
    let batched = derive_activity_from_scan_data(
        &ScanDeriveInput {
            received_memos: Default::default(),
            notes: vec![change.clone(), theirs.clone()],
            outgoing: Vec::new(),
            own_addresses: vec![own],
        },
        &[(change.cmx, [0xAA; 32])].into_iter().collect(),
    );
    assert_eq!(batched.confirmations, [([0xAA; 32], 7)]);
    assert_eq!(batched.new_entries.len(), 1);
    let receipt = &batched.new_entries[0];
    assert_eq!(receipt.kind, Kind::Received);
    assert_eq!(receipt.note_cmxs, [theirs.cmx]);
    assert_eq!(receipt.amount, theirs.value);

    let fx = Fixture::new(0);
    for (rows, fresh) in [(from_device, shield), (batched.new_entries, theirs)] {
        let restored = (rows.iter())
            .filter(|e| e.direction == Direction::In)
            .flat_map(|e| e.note_cmxs.iter().map(|cmx| (*cmx, 0)))
            .filter(|(cmx, _)| *cmx != fresh.cmx)
            .collect();
        let lib = Arc::new(FakeShielded {
            notes: vec![fresh],
            activity: rows,
            rest: Mutex::new(Some(pool::RestClock {
                scanned: true,
                seen: restored,
            })),
            ..FakeShielded::default()
        });
        let now = crate::events::unix_now();
        let facts = facts(&fx, &lib);
        let seen = facts.latest_incoming.unwrap();
        assert!(seen >= now);
        assert_eq!(
            rested(&facts, now),
            (false, Some(seen + SHIELDED_REST_SECS))
        );
    }
}

/// The rest clock lives in the wallet's local scope of `app.sqlite`,
/// across a reopen; a row that does not read fails the read.
#[test]
fn the_rest_clock_survives_a_reopen_never_moves_and_a_bad_row_fails_it() {
    let dir = dw_testutil::private_tempdir();
    let path = dir.path().join("app.sqlite");
    let (a, b) = (crate::WalletId([1; 32]), crate::WalletId([2; 32]));
    {
        let db = dw_appdb::AppDb::open(&path).unwrap();
        assert_eq!(pool::read_rest_clock(&db, a).unwrap(), Default::default());
        pool::write_rest_clock(&db, a, &[[3; 32]], (0, 5), true).unwrap();
        pool::write_rest_clock(&db, a, &[[4; 32]], (17, 17), false).unwrap();
        // An observer that read the clock before the mark: it neither
        // lowers a recorded time nor records a later note as restored.
        pool::write_rest_clock(&db, a, &[[4; 32], [5; 32]], (0, 20), false).unwrap();
    }
    let db = dw_appdb::AppDb::open(&path).unwrap();
    let clock = pool::read_rest_clock(&db, a).unwrap();
    assert!(clock.scanned);
    assert_eq!(
        clock.seen,
        [([3; 32], 0), ([4; 32], 17), ([5; 32], 20)].into()
    );
    assert_eq!(pool::read_rest_clock(&db, b).unwrap(), Default::default());
    let scope = dw_appdb::local_scope(&a.to_string());
    db.set_setting(&scope, "shielded.rest.zz", Some("1"))
        .unwrap();
    assert!(pool::read_rest_clock(&db, a).is_err());
}

/// A shield's lock spends at most 50 coins (its InstantSend proof stops
/// fitting a transition from about 65 inputs): the quote refuses when the
/// fewest coins that cover it, largest first, are more.
#[test]
fn a_shield_quote_refuses_a_lock_of_more_than_50_coins() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        coins: vec![100_000; 51],
        spendable: Spendable {
            duffs: 5_100_000,
            inputs: 51,
            protected: 0,
            held_duffs: 0,
            held_reason: None,
        },
        ..FakeShielded::default()
    });
    let quote = |duffs: u64| {
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, lib| async move {
            pool::shield_quote(&s, wallet, &*lib, duffs).await
        })
    };
    assert_eq!(MAX_LOCK_INPUTS, 50);
    // 50 coins cover `most` and the fee of 50; one duff more takes 51.
    let most = 5_000_000 - crate::fees::asset_lock_least_fee(50);
    quote(4_240_000).unwrap();
    quote(most).unwrap();
    assert_eq!(
        quote(most + 1).unwrap_err(),
        ShieldedError::TooManyInputs {
            inputs: 51,
            max: 50
        }
    );
    // Larger coins first: one big coin covers it.
    let lib = Arc::new(FakeShielded {
        coins: [vec![100_000; 50], vec![5_000_000]].concat(),
        ..FakeShielded::default()
    });
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, lib| async move {
        pool::shield_quote(&s, wallet, &*lib, most + 1).await
    })
    .unwrap();
}

// MARK: the real library

/// The account's address through the real library: what its bind says,
/// and the address once bound.
fn bound_address(
    engine: &crate::Engine,
    session: &Arc<NetworkSession>,
    wallet: crate::WalletId,
) -> (ShieldedAccount, Option<String>) {
    engine
        .block_on(on_pool(session, wallet, |_, lib| async move {
            let bound = lib.bind().await?;
            let address = (lib.address().await)
                .map(|raw| OrchardAddress::from_raw_bytes(&raw).unwrap())
                .map(|a| a.to_bech32m_string(Network::Regtest));
            Ok((bound, address))
        }))
        .unwrap()
}

/// The viewing key binds from the vault while it needs no prompt, and is
/// persisted, so after a restart the account binds with the vault locked;
/// a wallet never bound stays unbound while the vault is locked.
#[test]
fn the_viewing_key_binds_once_and_from_storage_after_a_restart() {
    use super::topup_tests::{fixture, options};
    let mut f = fixture(true);
    let fvk = f.session.vault.shielded_viewing_key(&f.wallet.0).unwrap();
    let views =
        platform_wallet::wallet::shielded::AccountViewingKeys::from_fvk_bytes(&fvk).unwrap();
    let want = OrchardAddress::from_raw_bytes(&views.default_address.to_raw_address_bytes())
        .unwrap()
        .to_bech32m_string(Network::Regtest);
    assert_eq!(
        bound_address(&f.engine, &f.session, f.wallet),
        (ShieldedAccount::Bound, Some(want.clone()))
    );

    f.engine
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    f.session = (f.engine)
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    f.session.vault.lock();
    assert_eq!(
        f.session.vault.shielded_viewing_key(&f.wallet.0),
        Err(VaultError::Locked)
    );
    assert_eq!(
        bound_address(&f.engine, &f.session, f.wallet),
        (ShieldedAccount::Bound, Some(want))
    );
    assert!(f.session.data_dir().join(pool::SHIELDED_DB_FILE).exists());

    // Never bound and locked: the status says unlock, and no address reads.
    let fresh = fixture(true);
    fresh.session.vault.lock();
    assert_eq!(
        bound_address(&fresh.engine, &fresh.session, fresh.wallet),
        (ShieldedAccount::Locked, None)
    );
    let (account, address) = fresh
        .engine
        .block_on(on_pool(&fresh.session, fresh.wallet, |_, lib| async move {
            let status = pool::status(&lib).await?;
            Ok((
                status.account,
                pool::receive_address(&lib).await.map_err(|e| e.code()),
            ))
        }))
        .unwrap();
    assert_eq!(account, Some(ShieldedAccount::Locked));
    assert_eq!(address, Err("shielded.not_synced"));

    // An unlock for mixing only still holds it back; after a full unlock the
    // next bind binds the key and the address reads.
    let unlock = |scope| {
        let session = Arc::clone(&fresh.session);
        (fresh.engine)
            .block_on(session.vault_op(move |v| v.unlock(super::topup_tests::PASS, scope)))
            .unwrap();
    };
    unlock(dw_vault::UnlockScope::MixingOnly);
    assert_eq!(
        bound_address(&fresh.engine, &fresh.session, fresh.wallet).0,
        ShieldedAccount::MixingOnly
    );
    fresh.session.vault.lock();
    unlock(dw_vault::UnlockScope::Full);
    let (account, address) = bound_address(&fresh.engine, &fresh.session, fresh.wallet);
    assert_eq!(account, ShieldedAccount::Bound);
    assert!(address.is_some(), "the address reads once bound");
}

/// Puts an identity (no keys) at `index` on file for `wallet`.
fn add_identity(f: &super::topup_tests::Fixture, wallet: crate::WalletId, index: u32) {
    use dpp::identity::Identity;
    use dpp::identity::v0::IdentityV0;
    let manager = f.session.manager().unwrap();
    f.engine.block_on(async move {
        let pw = manager.get_wallet(&wallet.0).await.unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&wallet.0).unwrap();
        let identity = Identity::V0(IdentityV0 {
            id: [index as u8 + 7; 32].into(),
            public_keys: Default::default(),
            balance: 0,
            revision: 0,
        });
        (info.identity_manager)
            .add_identity(identity, index, wallet.0, pw.persister())
            .unwrap();
    });
}

/// The wallet's accounts the coordinator scans.
fn registered(f: &super::topup_tests::Fixture, wallet: crate::WalletId) -> Vec<u32> {
    let (s, manager) = (Arc::clone(&f.session), f.session.manager().unwrap());
    f.engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &manager, None).await.unwrap();
        let mut accounts: Vec<u32> = (coordinator.registered_subwallets().await)
            .into_iter()
            .filter(|s| s.wallet_id == wallet.0)
            .map(|s| s.account_index)
            .collect();
        accounts.sort();
        accounts
    })
}

/// platform-wallet's seedless bind also takes each identity's tip account
/// (`SHIELDED_IDENTITY_ACCOUNT_BASE` plus its index): a wallet with an
/// identity binds both from the vault, and after a restart from storage
/// with the vault locked; account 0's key and address stay as they were.
#[test]
fn a_wallet_with_an_identity_binds_its_tip_account_and_again_after_a_restart() {
    use super::topup_tests::{fixture, options};
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    let mut f = fixture(true);
    let fvk = f.session.vault.shielded_viewing_key(&f.wallet.0).unwrap();
    add_identity(&f, f.wallet, 0);
    let (account, want) = bound_address(&f.engine, &f.session, f.wallet);
    assert_eq!(account, ShieldedAccount::Bound);
    assert_eq!(registered(&f, f.wallet), [0, tip]);

    f.engine
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    f.session = (f.engine)
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    f.session.vault.lock();
    assert_eq!(
        bound_address(&f.engine, &f.session, f.wallet),
        (ShieldedAccount::Bound, want)
    );
    assert_eq!(registered(&f, f.wallet), [0, tip]);
    unlock_full(&f);
    assert_eq!(f.session.vault.shielded_viewing_key(&f.wallet.0), Ok(fvk));
}

fn unlock_full(f: &super::topup_tests::Fixture) {
    let session = Arc::clone(&f.session);
    (f.engine)
        .block_on(
            session
                .vault_op(move |v| v.unlock(super::topup_tests::PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();
}

/// An identity found after the bind (registered, restored or discovered)
/// has its tip account bound at the next periodic pass, beside account 0,
/// whose address does not change; once the vault gives no key, the next
/// one after an unlock. A second run changes nothing.
#[test]
fn an_identity_found_after_the_bind_binds_its_tip_account_at_the_next_pass() {
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    let f = super::topup_tests::fixture(true);
    let (account, want) = bound_address(&f.engine, &f.session, f.wallet);
    assert_eq!(account, ShieldedAccount::Bound);
    assert_eq!(registered(&f, f.wallet), [0]);
    let next_pass = || {
        let (s, manager) = (Arc::clone(&f.session), f.session.manager().unwrap());
        *s.platform.notes_count.lock().unwrap() = Some(Some(0));
        f.engine.block_on(pool::periodic_pass(s, manager, |_| true));
    };

    add_identity(&f, f.wallet, 1);
    f.session.vault.lock();
    next_pass();
    assert_eq!(registered(&f, f.wallet), [0], "no key while locked");
    assert_eq!(
        bound_address(&f.engine, &f.session, f.wallet),
        (ShieldedAccount::Bound, want.clone()),
        "account 0 stays bound"
    );

    unlock_full(&f);
    next_pass();
    assert_eq!(registered(&f, f.wallet), [0, tip + 1]);
    next_pass();
    assert_eq!(registered(&f, f.wallet), [0, tip + 1]);
    assert_eq!(
        bound_address(&f.engine, &f.session, f.wallet),
        (ShieldedAccount::Bound, want)
    );
}

#[test]
fn an_identity_found_after_the_bind_binds_its_tip_account_inline() {
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    let f = super::topup_tests::fixture(true);
    let before = bound_address(&f.engine, &f.session, f.wallet);
    add_identity(&f, f.wallet, 1);
    assert_eq!(registered(&f, f.wallet), [0]);
    assert_eq!(bound_address(&f.engine, &f.session, f.wallet), before);
    assert_eq!(registered(&f, f.wallet), [0, tip + 1]);
}

#[test]
fn a_bound_receive_address_never_waits_for_a_tip_key_while_mixing_only() {
    let f = super::topup_tests::fixture(true);
    let (_, address) = bound_address(&f.engine, &f.session, f.wallet);
    add_identity(&f, f.wallet, 0);
    f.session.vault.lock();
    f.session
        .vault
        .unlock(super::topup_tests::PASS, dw_vault::UnlockScope::MixingOnly)
        .unwrap();
    let (s, wallet) = (Arc::clone(&f.session), f.wallet);
    f.engine.block_on(async move {
        let _pass = s.platform.shielded_passes.read().await;
        let receive = on_pool(&s, wallet, |_, lib| async move {
            pool::receive_address(&lib).await
        });
        let got = tokio::time::timeout(Duration::from_secs(1), receive)
            .await
            .expect("the bound receive address should not wait for the pass")
            .unwrap();
        assert_eq!(got.address, address.unwrap());
    });
}

#[test]
fn a_periodic_pass_binds_an_upgraded_wallet_after_full_unlock() {
    use super::topup_tests::{PASS, fixture, options};
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    for mixing_only in [false, true] {
        let mut f = fixture(true);
        assert!(bound_address(&f.engine, &f.session, f.wallet).0.is_bound());
        add_identity(&f, f.wallet, 0);
        assert_eq!(registered(&f, f.wallet), [0]);
        f.engine
            .block_on(f.engine.close_network(DashNetwork::Regtest))
            .unwrap();
        f.session = f
            .engine
            .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
            .unwrap();
        f.session.vault.lock();
        let expected = if mixing_only {
            f.session
                .vault
                .unlock(PASS, dw_vault::UnlockScope::MixingOnly)
                .unwrap();
            ShieldedAccount::MixingOnly
        } else {
            ShieldedAccount::Locked
        };
        let dp = f.session.dashpay(f.wallet);
        assert_eq!(
            f.engine.block_on(dp.shielded_sync_info()).unwrap().account,
            Some(expected)
        );
        unlock_full(&f);
        *f.session.platform.notes_count.lock().unwrap() = Some(Some(0));
        f.engine.block_on(pool::periodic_pass(
            Arc::clone(&f.session),
            f.session.manager().unwrap(),
            |_| true,
        ));
        assert_eq!(
            f.engine.block_on(dp.shielded_sync_info()).unwrap().account,
            Some(ShieldedAccount::Bound)
        );
        assert_eq!(registered(&f, f.wallet), [0, tip]);
    }
}

#[test]
fn a_missing_tip_does_not_overwrite_a_different_account_zero_key() {
    use platform_wallet::changeset::ShieldedChangeSet;
    use platform_wallet::wallet::shielded::SubwalletId;
    let f = super::topup_tests::fixture(true);
    add_identity(&f, f.wallet, 0);
    let account = SubwalletId::new(f.wallet.0, 0);
    let other = OrchardKeySet::from_seed(&[71; 32], Network::Regtest, 0)
        .unwrap()
        .full_viewing_key
        .to_bytes();
    let store = f.session.live().unwrap().store;
    let mut shielded = ShieldedChangeSet::default();
    shielded.record_viewing_key(account, other);
    store
        .store(
            f.wallet.0,
            PlatformWalletChangeSet {
                shielded: Some(shielded),
                ..Default::default()
            },
        )
        .unwrap();
    let before = store.load().unwrap().shielded.viewing_keys;
    let dp = f.session.dashpay(f.wallet);
    assert!(f.engine.block_on(dp.shielded_status()).is_err());
    assert_eq!(store.load().unwrap().shielded.viewing_keys, before);
}

#[test]
fn a_tip_account_can_fund_a_payment_without_a_sweep() {
    use platform_wallet::wallet::shielded::{ShieldedStore, SubwalletId};
    let f = super::topup_tests::fixture(true);
    add_identity(&f, f.wallet, 0);
    let wallet = f.wallet;
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    assert!(bound_address(&f.engine, &f.session, wallet).0.is_bound());
    f.engine
        .block_on(on_pool(&f.session, wallet, move |s, lib| async move {
            assert!(lib.bind().await?.is_bound());
            let coordinator = pool::coordinator(&s, &s.manager().unwrap(), None)
                .await
                .unwrap();
            let mut store = coordinator.store().write().await;
            for (account, n) in [(0, 1), (tip, 2)] {
                let sub = SubwalletId::new(wallet.0, account);
                store.save_note(sub, &note(n, n * NOTE)).unwrap();
                store.set_last_synced_note_index(sub, 3).unwrap();
            }
            Ok(())
        }))
        .unwrap();
    assert_eq!(
        f.engine
            .block_on(f.session.dashpay(wallet).shielded_status())
            .unwrap()
            .balance,
        3 * NOTE
    );
    let quote = f
        .engine
        .block_on(
            f.session.dashpay(wallet).shielded_send_quote(
                f.engine
                    .block_on(f.session.dashpay(wallet).shielded_receive_address())
                    .unwrap()
                    .address,
                NOTE,
            ),
        )
        .unwrap();
    assert!(quote.total_credits > NOTE && quote.total_credits < 2 * NOTE);
    assert!(matches!(
        f.engine.block_on(f.session.dashpay(wallet).shielded_send_quote(
            f.engine
                .block_on(f.session.dashpay(wallet).shielded_receive_address())
                .unwrap()
                .address,
            2 * NOTE,
        )),
        Err(ShieldedError::InsufficientFunds { available, .. }) if available == 2 * NOTE
    ));
}

#[test]
fn tip_receipts_join_wallet_history_and_balance_but_notes_stay_separate() {
    use platform_wallet::wallet::shielded::{
        ShieldedDispatch, ShieldedDispatchKind, ShieldedDispatchPayload, ShieldedStore, SubwalletId,
    };
    let f = super::topup_tests::fixture(true);
    add_identity(&f, f.wallet, 0);
    assert!(bound_address(&f.engine, &f.session, f.wallet).0.is_bound());
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    let wallet = f.wallet;
    f.engine
        .block_on(on_pool(&f.session, wallet, move |s, lib| async move {
            let m = s.manager().unwrap();
            let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
            let primary = SubwalletId::new(wallet.0, 0);
            let tip_wallet = SubwalletId::new(wallet.0, tip);
            let pending = note(2, 9_000_000);
            {
                let mut store = coordinator.store().write().await;
                store.save_note(primary, &note(1, NOTE)).unwrap();
                store.set_last_synced_note_index(primary, 2).unwrap();
                store.save_note(tip_wallet, &pending).unwrap();
                store
                    .save_activity(
                        tip_wallet,
                        &ShieldedActivityEntry {
                            direction: Direction::In,
                            created_at_ms: 1000,
                            ..entry(Kind::Received, 10_000_000, Status::Confirmed)
                        },
                    )
                    .unwrap();
                store.save_note(tip_wallet, &note(3, 10_000_000)).unwrap();
                store.set_last_synced_note_index(tip_wallet, 4).unwrap();
                store
                    .save_activity(tip_wallet, &entry(Kind::Sent, 11, Status::Pending))
                    .unwrap();
                assert!(store.mark_pending(tip_wallet, &pending.nullifier).unwrap());
                store
                    .set_pending_spend(tip_wallet, &pending.nullifier, [4; 32], [5; 32], None)
                    .unwrap();
            }
            assert_eq!(
                lib.ledger().await.unwrap().unwrap().spendable,
                NOTE + 10_000_000
            );
            assert_eq!(
                lib.unspent()
                    .await
                    .unwrap()
                    .iter()
                    .map(|n| n.value)
                    .collect::<Vec<_>>(),
                [NOTE]
            );
            assert_eq!(lib.all_notes().await.unwrap().len(), 3);
            assert_eq!(lib.activity(0, 1).await.unwrap()[0].status, Status::Pending);
            let rows = pool::history(&lib, 1, 1).await.unwrap();
            assert_eq!(rows[0].kind, ShieldedActivityKind::Received);
            assert_eq!(rows[0].credits, 10_000_000);
            assert_eq!(lib.reservations().await.unwrap().len(), 1);
            let status = pool::status(&lib).await.unwrap();
            assert_eq!(
                (status.balance, status.pending, status.held),
                (NOTE + 10_000_000, 11, 9_000_000)
            );

            let refused = pool::EngineDispatch::new(&s, &coordinator)
                .dispatch(ShieldedDispatchPayload {
                    token_spend: None,
                    kind: ShieldedDispatchKind::Transfer,
                    wallet_id: wallet.0,
                    account_index: 1,
                    activity_id: [5; 32],
                    st_hash: [6; 32],
                    st_bytes: Vec::new(),
                    anchor: [4; 32],
                    selected_notes: Vec::new(),
                    published_nullifiers: Vec::new(),
                })
                .await
                .unwrap_err();
            assert!(refused.reason.contains("account"), "{refused:?}");
            Ok(())
        }))
        .unwrap();
}

/// Review: a pass holds the note store for the whole of a first scan. The
/// status bar's sync read and a bound key's address answer under it; the
/// full status waits for the store.
#[test]
fn the_sync_read_and_a_bound_address_answer_while_a_pass_holds_the_store() {
    let f = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    let (account, want) = bound_address(engine, session, wallet);
    assert!(account.is_bound());
    let manager = session.manager().unwrap();
    let dp = session.dashpay(wallet);
    let s = Arc::clone(session);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &manager, None).await.unwrap();
        let _pass = coordinator.store().write().await;
        let wait = Duration::from_secs(10);
        let info = (tokio::time::timeout(wait, dp.shielded_sync_info()).await)
            .expect("the sync read waits for no store")
            .unwrap();
        assert!(info.active);
        assert_eq!(info.account, Some(ShieldedAccount::Bound));
        let address = (tokio::time::timeout(wait, dp.shielded_receive_address()).await)
            .expect("a bound key's address waits for no store")
            .unwrap();
        assert_eq!(Some(address.address), want);
        let status = tokio::time::timeout(Duration::from_millis(300), dp.shielded_status());
        assert!(status.await.is_err(), "the full status reads the store");
    });
}

/// While the library cannot spend from the key set, every quote and every
/// way into the pool refuses before the coordinator opens: a pass holding
/// the note store delays none of them. With spends on, the same quote gets
/// past that refusal to the address check, which comes before any note is
/// read (the line's coordinator opens without reading the store, so the
/// open itself does not wait).
#[test]
fn the_spends_off_refusals_wait_for_no_pass() {
    let f = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    assert!(bound_address(engine, session, wallet).0.is_bound());
    let manager = session.manager().unwrap();
    let dp = session.dashpay(wallet);
    let s = Arc::clone(session);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &manager, None).await.unwrap();
        let _pass = coordinator.store().write().await;
        s.keyset_spends_off.store(true, Ordering::SeqCst);
        let wait = Duration::from_secs(10);
        macro_rules! refused {
            ($call:expr) => {
                (tokio::time::timeout(wait, $call).await)
                    .expect("the refusal waits for no store")
                    .unwrap_err()
                    .code()
            };
        }
        let one = FundAmount::Duffs { duffs: 100_000 };
        let codes = [
            refused!(dp.shielded_send_quote(String::new(), 1)),
            refused!(dp.unshield_quote(1, None)),
            refused!(dp.unshield_to_platform_quote(1, None)),
            refused!(dp.shield_quote(one)),
            refused!(dp.shield_quote(FundAmount::All)),
            refused!(dp.shield_mixed_quote()),
            refused!(dp.platform_shield_quote(super::WithdrawAmount::All)),
            refused!(dp.platform_shield(super::WithdrawAmount::All, String::new(), None)),
            refused!(dp.shielded_send(
                String::new(),
                1,
                None,
                String::new(),
                crate::platform::ShieldedSendOptions {
                    confirm_unrecorded: true,
                    tip: None,
                    invoice: None,
                    accept_earlier: Vec::new(),
                },
                None,
            )),
            refused!(dp.unshield_to_core(
                1,
                None,
                String::new(),
                true,
                crate::platform::MovePurpose::Own,
                None
            )),
            refused!(dp.unshield_to_platform(1, None, String::new(), true, None, None)),
            refused!(dp.shield_from_core(one, String::new(), None)),
            refused!(dp.shield_mixed_coins(String::new())),
        ];
        assert_eq!(codes, ["platform.unavailable"; 13]);

        s.keyset_spends_off.store(false, Ordering::SeqCst);
        let quote = dp.shielded_send_quote(String::new(), 1);
        assert_eq!(
            refused!(quote),
            "shielded.invalid_address",
            "with spends on, the quote opens the pool"
        );
    });
}

/// Each move between the wallet's own balances ends by itself when its check
/// gets no answer; the same call for a payment or an order waits on. Nothing
/// admits a call here, so only its check's limit can end it.
#[test]
fn only_the_checks_of_the_users_own_moves_have_a_limit() {
    use crate::platform::{
        FundAmount, MoveFor, MovePurpose, ReviewedMove, ShieldedMoveTo, WithdrawAmount,
    };
    let reviewed = ReviewedMove {
        total_credits: 1,
        expected_duffs: None,
        transitions: 1,
    };
    let f = super::topup_tests::fixture(true);
    let (session, dp) = (Arc::clone(&f.session), f.session.dashpay(f.wallet));
    *session.platform.move_checks.limit.lock().unwrap() = Some(Duration::from_millis(120));
    let paused = session.gate.pause();
    f.engine.block_on(async {
        let (one, all) = (FundAmount::Duffs { duffs: 1 }, WithdrawAmount::All);
        let none = String::new;
        macro_rules! ends {
            ($call:expr) => {
                (tokio::time::timeout(Duration::from_secs(20), $call).await)
                    .expect("its check ends by itself")
                    .unwrap_err()
                    .code()
            };
        }
        macro_rules! waits {
            ($call:expr) => {
                (tokio::time::timeout(Duration::from_millis(700), $call).await)
                    .expect_err("a payment's check has no limit")
            };
        }
        let to_core = |purpose| dp.move_to_core(all, none(), None, none(), Some(7), purpose);
        let moved = |what| dp.shielded_move(ShieldedMoveTo::Core, 1, none(), false, Some(7), what);
        let ended = [
            ends!(dp.shield_from_core(one, none(), Some(7))),
            ends!(dp.platform_fund(one, none(), Some(7))),
            ends!(dp.platform_shield(all, none(), Some(7))),
            ends!(to_core(MovePurpose::Own)),
            ends!(moved(MoveFor::Own(reviewed))),
        ];
        assert_eq!(ended, ["platform.cancelled"; 5]);
        waits!(to_core(MovePurpose::Payment));
        waits!(moved(MoveFor::Payment));
        waits!(dp.shielded_move_finish("7".into(), none(), Some(7)));
    });
    drop(paused);
}

/// Everything is signed only as its quote showed it: a call that asks for
/// "all" without the figures is refused whatever the wallet holds.
#[test]
fn everything_without_its_figures_signs_nothing() {
    use crate::platform::{MovePurpose, WithdrawAmount};
    let (f, _) = note_fixture(1);
    let dp = f.session.dashpay(f.wallet);
    let (all, none) = (WithdrawAmount::All, String::new);
    f.engine.block_on(async {
        let codes = [
            (dp.move_to_core(all, none(), None, none(), None, MovePurpose::Own)
                .await)
                .unwrap_err()
                .code(),
            (dp.withdraw(none(), none(), all, none()).await)
                .unwrap_err()
                .code(),
            (dp.withdraw_to_platform(none(), none(), all, none()).await)
                .unwrap_err()
                .code(),
            (dp.top_up_from_platform(none(), all, None, none()).await)
                .unwrap_err()
                .code(),
            (dp.platform_shield(all, none(), None).await)
                .unwrap_err()
                .code(),
        ];
        assert_eq!(codes, ["credits.quote_changed"; 5]);
    });
}

/// A Shielded-funded registration's quote, start and unsent create refuse
/// before the pool opens while spends are off; settling a create that
/// already named its identity still runs, on evidence alone (with no
/// artifact and no identity read it stays unknown, and signs nothing).
/// With spends on, the quote reads the account's notes, so it waits for
/// the pass.
#[test]
fn a_shielded_registration_refuses_before_the_pool_while_spends_are_off() {
    use super::registration::{RegistrationFunding, RegistrationRequest};
    use super::registration_flow::{PwLib, RegistrationLib};
    use super::registration_shielded::{ShieldedAsk, ShieldedOutcome};
    let f = super::topup_tests::fixture(false);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    let manager = session.manager().unwrap();
    let dp = session.dashpay(wallet);
    let grant = || {
        let purpose = dw_vault::GrantPurpose::PlatformOp {
            max_duffs: 100_000_000,
            max_credits: 100_000_000_000_000,
        };
        let credential = dw_vault::Credential::None;
        (session
            .vault()
            .authorize(purpose, Some(&wallet.0), credential))
        .unwrap()
        .id
    };
    let (start_grant, lease_grant) = (grant(), grant());
    let s = Arc::clone(session);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &manager, None).await.unwrap();
        let _pass = coordinator.store().write().await;
        let (_, lib) = PwLib::open(&s, wallet).await.unwrap();
        let lease = (s
            .begin_lease(wallet, FlowKind::Registration, &[lease_grant])
            .await)
            .unwrap();
        let req = || RegistrationRequest {
            identity_only: false,
            label: "spendsoff2".into(),
            temporary_label: None,
            funding: RegistrationFunding::Shielded { denomination: 0 },
            initial_profile: None,
        };
        let ask = |identity: Option<String>| ShieldedAsk {
            named_by: 0,
            draft: 1,
            owner: 0,
            index: 0,
            denomination: 0,
            fallback: String::new(),
            identity,
        };
        s.keyset_spends_off.store(true, Ordering::SeqCst);
        let wait = Duration::from_secs(10);
        macro_rules! refused {
            ($call:expr) => {
                (tokio::time::timeout(wait, $call).await)
                    .expect("the refusal waits for no store")
                    .unwrap_err()
                    .code()
            };
        }
        let codes = [
            refused!(dp.registration_quote(req())),
            refused!(dp.start_registration(req(), start_grant)),
            refused!(lib.shielded_fund(ask(None), Some(&lease))),
        ];
        assert_eq!(codes, ["platform.unavailable"; 3]);

        let named = dpp::prelude::Identifier::new([7; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58);
        let settle = lib.shielded_fund(ask(Some(named)), Some(&lease));
        let settle = (tokio::time::timeout(wait, settle).await)
            .expect("settling a named create reads no note");
        assert!(
            matches!(settle, Ok(ShieldedOutcome::Unknown)),
            "settling a named create opens the pool: {settle:?}"
        );

        s.keyset_spends_off.store(false, Ordering::SeqCst);
        let quote = tokio::time::timeout(Duration::from_millis(300), dp.registration_quote(req()));
        assert!(
            quote.await.is_err(),
            "with spends on, the quote opens the pool"
        );
    });
}

/// An engine with a regtest session and no vault.
fn vaultless(no_platform: bool) -> (tempfile::TempDir, crate::Engine, Arc<NetworkSession>) {
    struct Quiet;
    impl crate::EventSink for Quiet {
        fn emit(&self, _: crate::EngineEvent) {}
    }
    let dir = dw_testutil::private_tempdir();
    let engine = crate::Engine::new(
        crate::EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: dw_vault::VaultConfig {
                kdf: dw_vault::KdfPolicy::Fixed(dw_vault::KdfParams::TEST),
                os_store: Arc::new(dw_vault::MemoryOsStore::new()),
                ..dw_vault::VaultConfig::default()
            },
        },
        Arc::new(Quiet),
    )
    .unwrap();
    let options = crate::SessionOptions {
        no_platform,
        ..super::topup_tests::options()
    };
    let session = (engine.block_on(engine.open_network(DashNetwork::Regtest, options))).unwrap();
    (dir, engine, session)
}

fn watch_only_xpub() -> String {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[7; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap()).to_string()
}

/// Review: a wallet without a seed is watch-only whatever the vault's
/// state: unlocked for mixing only it is not asked for a full unlock (a
/// seeded wallet still is), and with no vault at all its status reads.
#[test]
fn a_watch_only_wallet_is_watch_only_in_every_vault_state() {
    let f = super::topup_tests::fixture(true);
    let watch = (f.engine)
        .block_on(
            f.session
                .import_watch_only(watch_only_xpub(), crate::WatchOnlyOptions::default()),
        )
        .unwrap();
    f.session.vault.lock();
    (f.engine)
        .block_on(
            f.session.vault_op(|v| {
                v.unlock(super::topup_tests::PASS, dw_vault::UnlockScope::MixingOnly)
            }),
        )
        .unwrap();
    assert_eq!(
        bound_address(&f.engine, &f.session, watch),
        (ShieldedAccount::WatchOnly, None)
    );
    let info = (f.engine)
        .block_on(f.session.dashpay(watch).shielded_sync_info())
        .unwrap();
    assert_eq!(info.account, Some(ShieldedAccount::WatchOnly));
    assert_eq!(
        bound_address(&f.engine, &f.session, f.wallet).0,
        ShieldedAccount::MixingOnly
    );
    let info = (f.engine)
        .block_on(f.session.dashpay(f.wallet).shielded_sync_info())
        .unwrap();
    assert_eq!(info.account, Some(ShieldedAccount::MixingOnly));

    let (_dir, engine, session) = vaultless(false);
    let watch = engine
        .block_on(session.import_watch_only(watch_only_xpub(), crate::WatchOnlyOptions::default()))
        .unwrap();
    let status = engine
        .block_on(session.dashpay(watch).shielded_status())
        .unwrap();
    assert_eq!(status.account, Some(ShieldedAccount::WatchOnly));
    let info = engine
        .block_on(session.dashpay(watch).shielded_sync_info())
        .unwrap();
    assert_eq!(info.account, Some(ShieldedAccount::WatchOnly));
    assert!(info.spends_available && status.spends_available);
}

/// Review: a session without Platform (`--no-platform`) runs no pass, so
/// Shielded is not active there and nothing waits on it.
#[test]
fn shielded_is_not_active_in_a_session_without_platform() {
    let (_dir, engine, session) = vaultless(true);
    let watch = engine
        .block_on(session.import_watch_only(watch_only_xpub(), crate::WatchOnlyOptions::default()))
        .unwrap();
    let dp = session.dashpay(watch);
    let status = engine.block_on(dp.shielded_status()).unwrap();
    assert!(!status.active);
    let info = engine.block_on(dp.shielded_sync_info()).unwrap();
    assert!(!info.active);
    assert_eq!(info.account, None);
    assert!(status.spends_available, "this pin's library spends");
    assert_eq!(info.spends_available, status.spends_available, "one switch");
    let sync = dp.sync_status().unwrap();
    assert!(!sync.platform_enabled);
}

/// A spend stored under the hook is represented by its artifact, while a
/// spend that predates the hook, which has none, is refused by the hook's
/// admit before any re-send and never recorded in the schema-9 journal.
#[test]
fn a_pass_leaves_hooked_spends_to_their_artifact_and_admit_refuses_unrecorded_ones() {
    use platform_wallet::wallet::shielded::store::PendingRedrive;
    use platform_wallet::wallet::shielded::{
        DispatchedNote, ShieldedDispatch, ShieldedDispatchKind, ShieldedDispatchPayload,
        ShieldedStore, SubwalletId,
    };
    let f = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    assert!(bound_address(engine, session, wallet).0.is_bound());
    let manager = session.manager().unwrap();
    let selected_note = note(6, NOTE);
    let hooked_bytes = signed_spend(
        5,
        &ShieldedDispatchKind::Transfer,
        [0; 32],
        &[selected_note.nullifier, [0xee; 32]],
    );
    let hooked_hash: [u8; 32] = Sha256::digest(&hooked_bytes).into();
    let s = Arc::clone(session);
    let m = Arc::clone(&manager);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let hooked = PendingRedrive {
            spend_context: None,
            activity_id: [5; 32],
            anchor: [0; 32],
            nullifiers: vec![selected_note.nullifier],
            st_bytes: hooked_bytes.clone(),
            attempts: 0,
            identity_nonce_finalized: false,
            identity_user_abandoned: false,
            anchor_height: Some(1_000),
        };
        let subwallet = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        let payload = ShieldedDispatchPayload {
            token_spend: None,
            kind: ShieldedDispatchKind::Transfer,
            wallet_id: wallet.0,
            account_index: dw_vault::SHIELDED_ACCOUNT,
            activity_id: [5; 32],
            st_hash: hooked_hash,
            st_bytes: hooked_bytes,
            anchor: [0; 32],
            selected_notes: vec![DispatchedNote {
                nullifier: selected_note.nullifier,
                cmx: selected_note.cmx,
                value: selected_note.value,
                position: selected_note.position,
            }],
            published_nullifiers: vec![selected_note.nullifier, [0xee; 32]],
        };
        (coordinator.store().write().await)
            .save_note(subwallet, &selected_note)
            .unwrap();
        (coordinator.store().write().await)
            .arm_redrive(subwallet, hooked)
            .unwrap();
        assert_eq!(
            pool::EngineDispatch::new(&s, &coordinator)
                .dispatch(payload)
                .await,
            Ok(())
        );
        s.ensure_background().await;
        assert!(s.leases.background(&wallet).is_some());
        assert!(pool::admit_pass(&s, &m).await.is_ok());
    });
    assert_eq!(
        engine
            .block_on(session.leases.shielded_artifact(wallet, [5; 32]))
            .unwrap()
            .unwrap()
            .st_hash,
        Some(hooked_hash)
    );
    assert!(
        engine
            .block_on(session.leases.shielded_redrives(wallet))
            .unwrap()
            .is_empty()
    );

    // A record armed before the hook is set has no artifact: the hook's
    // admit refuses its re-send, with or without the background lease, and
    // nothing is recorded in the schema-9 journal.
    let g = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&g.engine, &g.session, g.wallet);
    let manager = session.manager().unwrap();
    let st_bytes = b"a pre-hook transition".to_vec();
    let hash: [u8; 32] = Sha256::digest(&st_bytes).into();
    let s = Arc::clone(session);
    let m = Arc::clone(&manager);
    engine.block_on(async move {
        m.configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        let coordinator = m.shielded_coordinator().await.unwrap();
        let subwallet = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        (coordinator.store().write().await)
            .arm_redrive(
                subwallet,
                PendingRedrive {
                    spend_context: None,
                    activity_id: [7; 32],
                    anchor: [1; 32],
                    nullifiers: vec![[8; 32]],
                    st_bytes,
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                    anchor_height: Some(1_000),
                },
            )
            .unwrap();
        pool::coordinator(&s, &m, None).await.unwrap();
        s.ensure_background().await;
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        let hook = pool::EngineDispatch::new(&s, &coordinator);
        let unrecorded = (hook
            .admit(wallet.0, dw_vault::SHIELDED_ACCOUNT, [7; 32], hash)
            .await)
            .unwrap_err()
            .reason;
        assert!(unrecorded.contains("no artifact"), "{unrecorded}");
        s.lock_vault().await.unwrap();
        assert!(s.leases.background(&wallet).is_none());
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        let unleased = (hook
            .admit(wallet.0, dw_vault::SHIELDED_ACCOUNT, [7; 32], hash)
            .await)
            .unwrap_err()
            .reason;
        assert!(unleased.contains("background lease"), "{unleased}");
        let stored = (coordinator.store().read().await)
            .pending_redrives_for_wallet(wallet.0)
            .unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].1.activity_id, [7; 32]);
    });
    assert!(
        engine
            .block_on(session.leases.shielded_redrives(wallet))
            .unwrap()
            .is_empty()
    );

    // A hooked-only wallet does not depend on the schema-9 journal, even
    // while its vault is locked; the hook gates its re-send per artifact.
    let g = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&g.engine, &g.session, g.wallet);
    assert!(bound_address(engine, session, wallet).0.is_bound());
    let manager = session.manager().unwrap();
    let s = Arc::clone(session);
    let m = Arc::clone(&manager);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let subwallet = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        let bytes = b"journal-independent transition".to_vec();
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        (coordinator.store().write().await)
            .arm_redrive(
                subwallet,
                PendingRedrive {
                    spend_context: None,
                    activity_id: [9; 32],
                    anchor: [2; 32],
                    nullifiers: vec![[10; 32]],
                    st_bytes: bytes,
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                    anchor_height: Some(1_000),
                },
            )
            .unwrap();
        s.leases
            .record_shielded_artifact(
                wallet,
                NewShieldedArtifact {
                    source_account: 0,
                    activity: [9; 32],
                    origin: ArtifactOrigin::Dispatched,
                    st_hash: Some(hash),
                    kind: Some(ArtifactKind::Transfer),
                    anchor: Some([2; 32]),
                    identity_id: None,
                    selected: vec![[10; 32]],
                    published: vec![[10; 32]],
                },
            )
            .await
            .unwrap();
        s.ensure_background().await;
        let journal = s.leases.journal.get();
        s.leases.journal.set(None);
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        let unread = pool::EngineDispatch::new(&s, &coordinator)
            .admit(wallet.0, dw_vault::SHIELDED_ACCOUNT, [9; 32], hash)
            .await
            .unwrap_err()
            .reason;
        assert!(unread.contains("could not be read"), "{unread}");
        s.leases.journal.set(journal);
        s.lock_vault().await.unwrap();
        let journal = s.leases.journal.get();
        s.leases.journal.set(None);
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        s.leases.journal.set(journal);
    });
}

/// A spend stored under the hook is represented by its artifact, while a
/// spend that predates the hook is re-recorded in the schema-9 journal.
#[test]
#[ignore = "P13b: upstream asks admit before every re-send, so the engine no longer re-records a pre-hook spend in the schema-9 journal or holds the pass for it (PassHeld::Journal, PassHeld::NoLease)"]
fn a_pass_records_spends_stored_before_the_hook_and_leaves_hooked_ones_to_their_artifact() {
    panic!("needs the hookless re-record of a pre-hook spend, which P13b replaced with admit");
}

#[cfg(any())]
#[test]
fn a_pass_records_spends_stored_before_the_hook_and_leaves_hooked_ones_to_their_artifact() {
    use platform_wallet::wallet::shielded::store::PendingRedrive;
    use platform_wallet::wallet::shielded::{
        DispatchedNote, ShieldedDispatch, ShieldedDispatchKind, ShieldedDispatchPayload,
        ShieldedStore, SubwalletId,
    };
    let f = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    assert!(bound_address(engine, session, wallet).0.is_bound());
    let manager = session.manager().unwrap();
    let selected_note = note(6, NOTE);
    let hooked_bytes = b"a hooked transition".to_vec();
    let hooked_hash: [u8; 32] = Sha256::digest(&hooked_bytes).into();
    let s = Arc::clone(session);
    let m = Arc::clone(&manager);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let hooked = PendingRedrive {
            activity_id: [5; 32],
            anchor: [0; 32],
            nullifiers: vec![selected_note.nullifier],
            st_bytes: hooked_bytes.clone(),
            attempts: 0,
            identity_nonce_finalized: false,
            identity_user_abandoned: false,
        };
        let subwallet = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        let payload = ShieldedDispatchPayload {
            kind: ShieldedDispatchKind::Transfer,
            wallet_id: wallet.0,
            account_index: dw_vault::SHIELDED_ACCOUNT,
            activity_id: [5; 32],
            st_hash: hooked_hash,
            st_bytes: hooked_bytes,
            anchor: [0; 32],
            selected_notes: vec![DispatchedNote {
                nullifier: selected_note.nullifier,
                cmx: selected_note.cmx,
                value: selected_note.value,
                position: selected_note.position,
            }],
            published_nullifiers: vec![selected_note.nullifier, [0xee; 32]],
        };
        (coordinator.store().write().await)
            .save_note(subwallet, &selected_note)
            .unwrap();
        (coordinator.store().write().await)
            .arm_unsent_redrive(subwallet, hooked)
            .unwrap();
        assert_eq!(
            pool::EngineDispatch::new(&s, &coordinator)
                .dispatch(payload)
                .await,
            Ok(())
        );
        s.ensure_background().await;
        assert!(s.leases.background(&wallet).is_some());
        assert!(pool::admit_pass(&s, &m).await.is_ok());
    });
    assert_eq!(
        engine
            .block_on(session.leases.shielded_artifact(wallet, [5; 32]))
            .unwrap()
            .unwrap()
            .st_hash,
        Some(hooked_hash)
    );
    assert!(
        engine
            .block_on(session.leases.shielded_redrives(wallet))
            .unwrap()
            .is_empty()
    );

    // A record armed before the hook is set remains unmarked and is
    // re-recorded at admission; the wallet-wide lease still holds it.
    let g = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&g.engine, &g.session, g.wallet);
    let manager = session.manager().unwrap();
    let st_bytes = b"a pre-hook transition".to_vec();
    let hash: [u8; 32] = Sha256::digest(&st_bytes).into();
    let s = Arc::clone(session);
    let m = Arc::clone(&manager);
    engine.block_on(async move {
        m.configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        let coordinator = m.shielded_coordinator().await.unwrap();
        let subwallet = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        (coordinator.store().write().await)
            .arm_redrive(
                subwallet,
                PendingRedrive {
                    activity_id: [7; 32],
                    anchor: [1; 32],
                    nullifiers: vec![[8; 32]],
                    st_bytes,
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                },
            )
            .unwrap();
        pool::coordinator(&s, &m, None).await.unwrap();
        s.ensure_background().await;
        let journal = s.leases.journal.get();
        s.leases.journal.set(None);
        assert!(matches!(
            pool::admit_pass(&s, &m).await,
            Err(pool::PassHeld::Journal(_))
        ));
        s.leases.journal.set(journal);
        assert!(pool::admit_pass(&s, &m).await.is_ok());
    });
    let recorded = engine
        .block_on(session.leases.shielded_redrives(wallet))
        .unwrap();
    assert_eq!(recorded, [([7; 32], hash)]);

    engine.block_on(session.lock_vault()).unwrap();
    assert!(session.leases.background(&wallet).is_none());
    let s = Arc::clone(session);
    let held = engine.block_on(async move { pool::admit_pass(&s, &manager).await.err() });
    assert_eq!(held, Some(pool::PassHeld::NoLease(wallet)));

    // A hooked-only wallet does not depend on the schema-9 journal, even
    // while its vault is locked; the hook gates its re-send per artifact.
    let g = super::topup_tests::fixture(true);
    let (engine, session, wallet) = (&g.engine, &g.session, g.wallet);
    assert!(bound_address(engine, session, wallet).0.is_bound());
    let manager = session.manager().unwrap();
    let s = Arc::clone(session);
    let m = Arc::clone(&manager);
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let subwallet = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        let bytes = b"journal-independent transition".to_vec();
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        (coordinator.store().write().await)
            .arm_unsent_redrive(
                subwallet,
                PendingRedrive {
                    activity_id: [9; 32],
                    anchor: [2; 32],
                    nullifiers: vec![[10; 32]],
                    st_bytes: bytes,
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                },
            )
            .unwrap();
        s.leases
            .record_shielded_artifact(
                wallet,
                NewShieldedArtifact {
                    source_account: 0,
                    activity: [9; 32],
                    origin: ArtifactOrigin::Dispatched,
                    st_hash: Some(hash),
                    kind: Some(ArtifactKind::Transfer),
                    anchor: Some([2; 32]),
                    identity_id: None,
                    selected: vec![[10; 32]],
                    published: vec![[10; 32]],
                },
            )
            .await
            .unwrap();
        s.ensure_background().await;
        let journal = s.leases.journal.get();
        s.leases.journal.set(None);
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        let unread = pool::EngineDispatch::new(&s, &coordinator)
            .admit(wallet.0, dw_vault::SHIELDED_ACCOUNT, [9; 32], hash)
            .await
            .unwrap_err()
            .reason;
        assert!(unread.contains("could not be read"), "{unread}");
        s.leases.journal.set(journal);
        s.lock_vault().await.unwrap();
        let journal = s.leases.journal.get();
        s.leases.journal.set(None);
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        s.leases.journal.set(journal);
    });
}

/// R1-3 (E1 review r1): the wallets the library's pass covers are the ones
/// its admission checked. A pass is paused after admitting wallet A alone;
/// meanwhile wallet B, unloaded with a stored spend of unknown result and
/// its viewing key persisted, is loaded and bound while the vault is locked.
/// The load and the bind wait for the pass to end, so the library never
/// syncs or re-sends for B in a pass that did not check it. B's spend
/// predates the hook and has no artifact, so the hook's admit refuses its
/// re-send, locked or unlocked, and it is never recorded in the journal.
#[test]
fn a_wallet_bound_during_a_pass_waits_for_it_and_its_unrecorded_spend_is_never_sent() {
    use platform_wallet::wallet::shielded::store::PendingRedrive;
    use platform_wallet::wallet::shielded::{ShieldedDispatch, ShieldedStore, SubwalletId};
    const PHRASE_B: &str =
        "legal winner thank year wave sausage worth useful legal winner thank yellow";
    let mut f = super::topup_tests::fixture(true);
    let (engine, a) = (&f.engine, f.wallet);
    let b = engine
        .block_on(f.session.import_wallet(
            Zeroizing::new(PHRASE_B.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    assert!(bound_address(engine, &f.session, a).0.is_bound());
    assert!(
        bound_address(engine, &f.session, b).0.is_bound(),
        "B's viewing key persisted"
    );
    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
    f.session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, super::topup_tests::options()))
        .unwrap();
    // The reopen loads every wallet; B joins only during the pass.
    engine.block_on(f.session.unload_wallet(b)).unwrap();
    let st_bytes = b"B's signed transfer".to_vec();
    let redrive = PendingRedrive {
        spend_context: None,
        activity_id: [0xb1; 32],
        anchor: [0xb2; 32],
        nullifiers: vec![[0xb3; 32]],
        st_bytes: st_bytes.clone(),
        attempts: 0,
        identity_nonce_finalized: false,
        identity_user_abandoned: false,
        anchor_height: Some(1_000),
    };
    let manager = f.session.manager().unwrap();
    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    engine.block_on(async move {
        m.configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        let coordinator = m.shielded_coordinator().await.unwrap();
        let sub = SubwalletId::new(b.0, dw_vault::SHIELDED_ACCOUNT);
        // A spend stored before the hook (a 0.1 spend): the one admission holds.
        (coordinator.store().write().await)
            .arm_redrive(sub, redrive)
            .unwrap();
        pool::coordinator(&s, &m, None).await.unwrap();
    });
    engine.block_on(f.session.lock_vault()).unwrap();
    assert!(f.session.leases.background(&a).is_none());

    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    engine.block_on(async move {
        let (reached_tx, reached) = tokio::sync::oneshot::channel();
        let (resume, resume_rx) = tokio::sync::oneshot::channel();
        *s.platform.pass_pause.lock().unwrap() = Some(pool::PassPause {
            reached: reached_tx,
            resume: resume_rx,
        });
        let pass = {
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            tokio::spawn(async move { pool::guarded_pass(&s, &m, true).await })
        };
        tokio::time::timeout(Duration::from_secs(60), reached)
            .await
            .expect("the pass was held before its rendezvous")
            .unwrap();
        let joined = {
            let s = Arc::clone(&s);
            tokio::spawn(async move {
                s.load_wallet(b).await.unwrap();
                on_pool(&s, b, |_, lib| async move { Ok(lib.bind().await?) }).await
            })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !joined.is_finished(),
            "B joined while a pass that did not check it ran"
        );
        assert!(
            !(m.shielded_coordinator()
                .await
                .unwrap()
                .registered_subwallets()
                .await)
                .iter()
                .any(|sub| sub.wallet_id == b.0)
        );
        resume.send(()).unwrap();
        assert!(pass.await.unwrap(), "the paused pass was admitted (A only)");
        assert!(
            joined.await.unwrap().unwrap().is_bound(),
            "B bound from storage, vault locked"
        );

        // B's spend predates the hook and has no artifact: a pass runs, and
        // the hook's admit refuses the re-send, so nothing is sent.
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        assert!(pool::guarded_pass(&s, &m, true).await);
        let coordinator = m.shielded_coordinator().await.unwrap();
        let stored = (coordinator.store().read().await)
            .pending_redrives_for_wallet(b.0)
            .unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].1.attempts, 0, "never re-sent");
        let hash: [u8; 32] = Sha256::digest(&stored[0].1.st_bytes).into();
        let unleased = (pool::EngineDispatch::new(&s, &coordinator)
            .admit(b.0, dw_vault::SHIELDED_ACCOUNT, [0xb1; 32], hash)
            .await)
            .unwrap_err()
            .reason;
        assert!(unleased.contains("background lease"), "{unleased}");
    });
    assert!(
        engine
            .block_on(f.session.leases.shielded_redrives(b))
            .unwrap()
            .is_empty()
    );

    engine
        .block_on(
            f.session
                .vault_op(|v| v.unlock(super::topup_tests::PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();
    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    let hash: [u8; 32] = Sha256::digest(&st_bytes).into();
    engine.block_on(async move {
        s.ensure_background().await;
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        let coordinator = m.shielded_coordinator().await.unwrap();
        let unrecorded = (pool::EngineDispatch::new(&s, &coordinator)
            .admit(b.0, dw_vault::SHIELDED_ACCOUNT, [0xb1; 32], hash)
            .await)
            .unwrap_err()
            .reason;
        assert!(unrecorded.contains("no artifact"), "{unrecorded}");
    });
    assert!(
        engine
            .block_on(f.session.leases.shielded_redrives(b))
            .unwrap()
            .is_empty()
    );
}

/// R1-3 (E1 review r1): the wallets the library's pass covers are the ones
/// its admission checked. A pass is paused after admitting wallet A alone;
/// meanwhile wallet B, unloaded with a stored spend of unknown result and
/// its viewing key persisted, is loaded and bound while the vault is locked.
/// The load and the bind wait for the pass to end, so the library never
/// syncs or re-sends for B in a pass that did not check it. The next pass
/// is held back for B (no background lease, nothing re-sent), and once the
/// vault is unlocked B's spend is on record, by hash, before a pass runs.
#[test]
#[ignore = "P13b: upstream asks admit before every re-send, so the engine no longer holds the pass for a pre-hook spend (PassHeld::NoLease) or re-records it in the schema-9 journal"]
fn a_wallet_bound_during_a_pass_waits_for_it_and_is_admitted_before_its_spend_is_sent() {
    panic!("needs the hookless re-record of a pre-hook spend, which P13b replaced with admit");
}

#[cfg(any())]
#[test]
fn a_wallet_bound_during_a_pass_waits_for_it_and_is_admitted_before_its_spend_is_sent() {
    use platform_wallet::wallet::shielded::store::PendingRedrive;
    use platform_wallet::wallet::shielded::{ShieldedStore, SubwalletId};
    const PHRASE_B: &str =
        "legal winner thank year wave sausage worth useful legal winner thank yellow";
    let mut f = super::topup_tests::fixture(true);
    let (engine, a) = (&f.engine, f.wallet);
    let b = engine
        .block_on(f.session.import_wallet(
            Zeroizing::new(PHRASE_B.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    assert!(bound_address(engine, &f.session, a).0.is_bound());
    assert!(
        bound_address(engine, &f.session, b).0.is_bound(),
        "B's viewing key persisted"
    );
    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
    f.session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, super::topup_tests::options()))
        .unwrap();
    // The reopen loads every wallet; B joins only during the pass.
    engine.block_on(f.session.unload_wallet(b)).unwrap();
    let st_bytes = b"B's signed transfer".to_vec();
    let redrive = PendingRedrive {
        activity_id: [0xb1; 32],
        anchor: [0xb2; 32],
        nullifiers: vec![[0xb3; 32]],
        st_bytes: st_bytes.clone(),
        attempts: 0,
        identity_nonce_finalized: false,
        identity_user_abandoned: false,
    };
    let manager = f.session.manager().unwrap();
    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    engine.block_on(async move {
        m.configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        let coordinator = m.shielded_coordinator().await.unwrap();
        let sub = SubwalletId::new(b.0, dw_vault::SHIELDED_ACCOUNT);
        // A spend stored before the hook (a 0.1 spend): the one admission holds.
        (coordinator.store().write().await)
            .arm_redrive(sub, redrive)
            .unwrap();
        pool::coordinator(&s, &m, None).await.unwrap();
    });
    engine.block_on(f.session.lock_vault()).unwrap();
    assert!(f.session.leases.background(&a).is_none());

    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    engine.block_on(async move {
        let (reached_tx, reached) = tokio::sync::oneshot::channel();
        let (resume, resume_rx) = tokio::sync::oneshot::channel();
        *s.platform.pass_pause.lock().unwrap() = Some(pool::PassPause {
            reached: reached_tx,
            resume: resume_rx,
        });
        let pass = {
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            tokio::spawn(async move { pool::guarded_pass(&s, &m, true).await })
        };
        tokio::time::timeout(Duration::from_secs(60), reached)
            .await
            .expect("the pass was held before its rendezvous")
            .unwrap();
        let joined = {
            let s = Arc::clone(&s);
            tokio::spawn(async move {
                s.load_wallet(b).await.unwrap();
                on_pool(
                    &s,
                    b,
                    |_, lib| async move { Ok(lib.bind().await?.is_bound()) },
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !joined.is_finished(),
            "B joined while a pass that did not check it ran"
        );
        assert!(
            !(m.shielded_coordinator()
                .await
                .unwrap()
                .registered_subwallets()
                .await)
                .iter()
                .any(|sub| sub.wallet_id == b.0)
        );
        resume.send(()).unwrap();
        assert!(pass.await.unwrap(), "the paused pass was admitted (A only)");
        assert!(
            joined.await.unwrap().unwrap(),
            "B bound from storage, vault locked"
        );

        // B now holds a stored spend and no background lease: held back,
        // nothing re-sent, nothing recorded yet.
        assert_eq!(
            pool::admit_pass(&s, &m).await.err(),
            Some(pool::PassHeld::NoLease(b))
        );
        assert!(!pool::guarded_pass(&s, &m, true).await);
        let coordinator = m.shielded_coordinator().await.unwrap();
        let stored = (coordinator.store().read().await)
            .pending_redrives_for_wallet(b.0)
            .unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].1.attempts, 0, "never re-sent");
    });
    assert!(
        engine
            .block_on(f.session.leases.shielded_redrives(b))
            .unwrap()
            .is_empty()
    );

    engine
        .block_on(
            f.session
                .vault_op(|v| v.unlock(super::topup_tests::PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();
    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    engine.block_on(async move {
        s.ensure_background().await;
        assert!(pool::admit_pass(&s, &m).await.is_ok());
    });
    let hash: [u8; 32] = Sha256::digest(&st_bytes).into();
    assert_eq!(
        engine
            .block_on(f.session.leases.shielded_redrives(b))
            .unwrap(),
        [([0xb1; 32], hash)]
    );
}

/// Lane V's reference through the facade: a mainnet session of the
/// "abandon … about" wallet shows the mobile wallets' shielded address.
#[test]
fn the_facade_shows_the_mobile_wallets_address_for_the_abandon_wallet() {
    use super::journal_tests::{ABANDON_12, Recorder, engine};
    use super::topup_tests::options;
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Mainnet, options()))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let wallet = engine
        .block_on(s.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    let address = engine
        .block_on(s.dashpay(wallet).shielded_receive_address())
        .unwrap();
    assert_eq!(address.address, ABANDON_MAINNET);
    assert_eq!(address.account, 0);
}

#[test]
fn a_new_address_is_another_one_of_the_same_account() {
    use super::journal_tests::{ABANDON_12, Recorder, engine};
    use super::topup_tests::options;
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Mainnet, options()))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let wallet = engine
        .block_on(s.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    let dp = s.dashpay(wallet);
    let fresh = [(); 2].map(|()| engine.block_on(dp.shielded_new_address()).unwrap());
    assert_ne!(fresh[0].address, fresh[1].address);
    for new in &fresh {
        assert_ne!(new.address, ABANDON_MAINNET);
        assert_eq!(new.account, 0);
        assert!(new.address.starts_with("dash1z"));
        let parsed = dpp::address_funds::OrchardAddress::from_bech32m_string(&new.address);
        let raw = parsed.unwrap().to_raw_bytes().to_vec();
        let owned = engine.block_on(pool::owns_shielded_address(&s, wallet, &[], raw));
        assert_eq!(owned.unwrap(), Some(true));
    }
    let default = engine.block_on(dp.shielded_receive_address()).unwrap();
    assert_eq!(default.address, ABANDON_MAINNET);
}

/// The shipped switch is on for mainnet and testnet. Devnet and regtest stay
/// off because they are not release networks.
#[test]
fn the_shipped_switch_is_on_for_mainnet_and_testnet() {
    for network in [
        Network::Mainnet,
        Network::Testnet,
        Network::Devnet,
        Network::Regtest,
    ] {
        assert_eq!(
            pool::release_keyset_spends(network),
            matches!(network, Network::Mainnet | Network::Testnet),
            "{network:?}"
        );
    }
}

/// The test override can still disable Shielded spends on mainnet and testnet
/// (read by `tests/shielded_spends_off.rs`). With the switch off, through
/// the real library the sync read says so and a send and an unshield to Core are
/// `platform.unavailable` before the grant is redeemed; forced on, the sync
/// read says spends are available and the same calls get past it to later
/// gates. An unshield to a Platform address is refused as an unshield to
/// Core is, on mainnet too.
#[test]
fn shielded_spends_respect_the_runtime_disable_override() {
    use super::journal_tests::{ABANDON_12, Recorder, engine};
    use super::topup_tests::options;
    const CREDITS: u64 = 1_000_000;
    for network in [DashNetwork::Mainnet, DashNetwork::Testnet] {
        let dir = dw_testutil::private_tempdir();
        let events = Arc::new(Recorder::default());
        let engine = engine(dir.path(), Arc::clone(&events) as _);
        let s = engine
            .block_on(engine.open_network(network.clone(), options()))
            .unwrap();
        engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
        let wallet = engine
            .block_on(s.import_wallet(
                Zeroizing::new(ABANDON_12.to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions::default(),
            ))
            .unwrap();
        let dp = s.dashpay(wallet);
        let to = (engine.block_on(dp.shielded_receive_address()))
            .unwrap()
            .address;
        pool::force_keyset_spends(&s, false);
        let switch = engine
            .block_on(on_pool(&s, wallet, |_, lib| async move {
                Ok(lib.keyset_spends())
            }))
            .unwrap();
        assert!(!switch, "{network:?} forced off");
        let info = engine.block_on(dp.shielded_sync_info()).unwrap();
        assert!(!info.spends_available, "{network:?}");
        let refusals = |forced: Option<bool>| {
            if let Some(on) = forced {
                pool::force_keyset_spends(&s, on);
            }
            let grant = (s.vault())
                .authorize(
                    dw_vault::GrantPurpose::PlatformOp {
                        max_duffs: 0,
                        max_credits: 2 * CREDITS,
                    },
                    Some(&wallet.0),
                    dw_vault::Credential::None,
                )
                .unwrap()
                .id;
            let sent = engine.block_on(dp.shielded_send(
                to.clone(),
                CREDITS,
                None,
                grant.clone(),
                Default::default(),
                Some(7),
            ));
            let unshielded = engine.block_on(dp.unshield_to_core(
                CREDITS,
                None,
                grant.clone(),
                false,
                crate::platform::MovePurpose::Own,
                None,
            ));
            let kept = (s.vault())
                .grant_purpose(&grant, dw_vault::GrantKind::PlatformOp, Some(&wallet.0))
                .is_ok();
            (
                sent.unwrap_err().code(),
                unshielded.unwrap_err().code(),
                kept,
            )
        };
        let (sent, unshielded, kept) = refusals(None);
        assert_eq!(
            (sent, unshielded, kept),
            ("platform.unavailable", "platform.unavailable", true),
            "{network:?}"
        );
        let told: Vec<_> = (events.0.lock().unwrap().iter())
            .filter_map(|event| match event {
                crate::EngineEvent::MoveProgress {
                    progress_id: 7,
                    stage,
                    status,
                    ..
                } => Some((*stage, status.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            told,
            [
                crate::MoveProgressStatus::Running,
                crate::MoveProgressStatus::Failed {
                    code: "platform.unavailable".into()
                },
            ]
            .map(|status| (crate::MoveStage::CheckTransfer, status)),
            "{network:?}: a send tells its steps under the host's id"
        );
        let to_platform =
            engine.block_on(dp.unshield_to_platform(CREDITS, None, "g".into(), false, None, None));
        assert_eq!(
            to_platform.unwrap_err().code(),
            "platform.unavailable",
            "{network:?}"
        );
        let (sent, unshielded, kept) = refusals(Some(true));
        let info = engine.block_on(dp.shielded_sync_info()).unwrap();
        assert!(info.spends_available, "{network:?} forced on");
        assert_ne!(sent, "platform.unavailable", "{network:?} forced on");
        assert_ne!(unshielded, "platform.unavailable", "{network:?} forced on");
        assert!(kept, "{network:?}: refused before the grant");
    }
}

/// X1b-1 / DEC-1032 (owner, M3): a shield's lock spends at most 50 coins
/// whatever key-wallet's selection picks. Through the real build
/// (platform-wallet's `create_funded_asset_lock_proof`, key-wallet's
/// BranchAndBound over 51 coins of 0.01 DASH, every one needed), the
/// funding signer refuses the build when the builder shows it, before any
/// signature: the call is `shielded.too_many_inputs`-bound
/// (`FundError::TooManyInputs`), releases nothing and keeps no charge, the
/// fence recognises no lock of it, no lock is tracked (platform-wallet
/// tracks before it sends, so none was sent), no coin stays reserved, and
/// the step ends `Cancelled`, so the next shield is not held behind it and
/// Repair lists nothing.
#[test]
fn a_shield_lock_of_51_coins_is_refused_by_its_signer_and_leaves_nothing() {
    use super::lease::FlowOutcome;
    use platform_wallet::AssetLockFundingType;
    const COIN_DUFFS: u64 = 1_000_000;
    let f = super::topup_tests::fixture(false);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    let pw = engine.block_on(session.wallet(&wallet)).unwrap();
    let coins: Vec<OutPoint> = (0..51)
        .map(|vout| OutPoint::new(Txid::from_byte_array([0xef; 32]), vout))
        .collect();
    engine.block_on(async {
        let address = (pw.core().next_receive_address_for_account(0).await).unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        for &outpoint in &coins {
            let mut utxo = key_wallet::Utxo::new(
                outpoint,
                dashcore::TxOut {
                    value: COIN_DUFFS,
                    script_pubkey: address.script_pubkey(),
                },
                address.clone(),
                1,
                false,
            );
            utxo.is_confirmed = true;
            account.utxos.insert(outpoint, utxo);
        }
    });
    let reserved = || {
        engine.block_on(async {
            let fence = session.coin_fence(wallet).await.unwrap();
            let view = session.fenced_coins(&fence).await.unwrap();
            (view.coins.iter())
                .filter(|c| c.reserved && coins.contains(&c.utxo.outpoint))
                .count()
        })
    };
    let grant = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 100 * COIN_DUFFS,
                max_credits: 0,
            },
            Some(&wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let s = Arc::clone(session);
    let (funded, outcome, released, budget, tracked, next) = engine.block_on(async move {
        use crate::platform::flows::BudgetPurpose;
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant]).await).unwrap();
        let before = lease.available(BudgetPurpose::Funding).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = pool::next_step(&s, wallet).unwrap();
        let key = FundingKey {
            funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
            identity_index: 0,
            account: 0,
        };
        // 50 coins pay it, but not its fee: all 51 are needed.
        let duffs = 50 * COIN_DUFFS;
        let permit = (lib.funding_permit(&lease, step.clone(), key, duffs).await).unwrap();
        let funded = lib.fund(duffs, &permit).await;
        let released = permit.signatures().released();
        let outcome = permit.finish(funded.is_ok());
        let after = lease.available(BudgetPurpose::Funding).unwrap();
        let shield_locks = lib.shield_locks().await.len();
        let next = pool::next_step(&s, wallet);
        (
            funded,
            outcome,
            released,
            (before, after),
            shield_locks,
            next,
        )
    });
    let tracked = tracked + engine.block_on(pw.asset_locks().list_tracked_locks()).len();
    assert_eq!(funded, Err(FundError::TooManyInputs { max: 50 }));
    assert_eq!(released, 0, "refused before any signature");
    assert_eq!(outcome, FlowOutcome::Cancelled);
    assert_eq!(budget.0, budget.1, "its Funding charge refunded");
    assert_eq!(
        session.leases.ended_funding_steps(wallet),
        Vec::<String>::new(),
        "the fence recognises no lock of it"
    );
    assert_eq!(
        session.leases.stuck_shield_steps(wallet).unwrap(),
        vec![],
        "nothing for Repair"
    );
    assert_eq!(tracked, 0, "no lock tracked, so none sent");
    assert_eq!(reserved(), 0, "no coin stays reserved");
    assert!(next.is_ok(), "the next shield is not held: {next:?}");
}

/// A coin of a masternode collateral amount credited after a shield's coin
/// check and before the library's selection, the wallet's only coin: the
/// funding signer refuses the build before any signature, as no coin the
/// check read free, and the shield reads `CoinsChanged` with nothing
/// released, no lock tracked and the call `Cancelled`.
#[test]
fn a_shield_refuses_a_coin_credited_after_its_coin_check() {
    use super::lease::FlowOutcome;
    use platform_wallet::AssetLockFundingType;
    let f = super::topup_tests::fixture(false);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    let pw = engine.block_on(session.wallet(&wallet)).unwrap();
    let grant = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 100_000_000,
                max_credits: 0,
            },
            Some(&wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let s = Arc::clone(session);
    let wallet_handle = Arc::clone(&pw);
    let (funded, outcome, released) = engine.block_on(async move {
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant]).await).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = pool::next_step(&s, wallet).unwrap();
        let key = FundingKey {
            funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
            identity_index: 0,
            account: 0,
        };
        let duffs = 10_000_000;
        let permit = (lib.funding_permit(&lease, step, key, duffs).await).unwrap();
        let address = (wallet_handle
            .core()
            .next_receive_address_for_account(0)
            .await)
            .unwrap();
        let coin = OutPoint::new(Txid::from_byte_array([0xe8; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(
            coin,
            dashcore::TxOut {
                value: dw_protx::params::collateral_amount(false),
                script_pubkey: address.script_pubkey(),
            },
            address,
            1,
            false,
        );
        utxo.is_confirmed = true;
        (wallet_handle
            .state_mut()
            .await
            .core_wallet
            .accounts
            .standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos
            .insert(coin, utxo);
        let funded = lib.fund(duffs, &permit).await;
        let released = permit.signatures().released();
        (funded, permit.finish(false), released)
    });
    assert_eq!(funded, Err(FundError::CoinsChanged));
    assert_eq!(released, 0, "refused before any signature");
    assert_eq!(outcome, FlowOutcome::Cancelled);
    assert!(
        engine
            .block_on(pw.asset_locks().list_tracked_locks())
            .is_empty(),
        "no lock tracked, so none sent"
    );
}

#[test]
fn ordinary_shield_funding_leaves_bip44_denominations_alone() {
    use super::lease::FlowOutcome;
    use dw_coinjoin::denoms::DENOMINATIONS;
    use platform_wallet::AssetLockFundingType;

    let f = super::topup_tests::fixture(false);
    let (engine, session, wallet) = (&f.engine, &f.session, f.wallet);
    let pw = engine.block_on(session.wallet(&wallet)).unwrap();
    let d = DENOMINATIONS[2];
    let denom_op = OutPoint::new(Txid::from_byte_array([0xd1; 32]), 0);
    engine.block_on(async {
        let address = (pw.core().next_receive_address_for_account(0).await).unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        let mut utxo = key_wallet::Utxo::new(
            denom_op,
            dashcore::TxOut {
                value: d,
                script_pubkey: address.script_pubkey(),
            },
            address,
            1,
            false,
        );
        utxo.is_confirmed = true;
        account.utxos.insert(denom_op, utxo);
    });

    let grant = || {
        session
            .vault()
            .authorize(
                dw_vault::GrantPurpose::PlatformOp {
                    max_duffs: 100_000_000,
                    max_credits: 0,
                },
                Some(&wallet.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id
    };
    let key = FundingKey {
        funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
        identity_index: 0,
        account: 0,
    };

    let s = Arc::clone(session);
    let (values, spendable, only_denom_res, only_denom_sigs) = engine.block_on(async move {
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let values = lib.coin_values().await.unwrap();
        let spendable = lib.spendable().await.unwrap();
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant()]).await).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = pool::next_step(&s, wallet).unwrap();
        let permit = (lib.funding_permit(&lease, step, key, d - 30_000).await).unwrap();
        let funded = lib.fund(d - 30_000, &permit).await;
        let released = permit.signatures().released();
        let _ = permit.finish(false);
        (values, spendable, funded, released)
    });
    assert!(values.is_empty());
    assert_eq!(spendable.duffs, 0);
    assert!(
        matches!(
            only_denom_res,
            Err(FundError::Insufficient { available: 0, .. })
        ),
        "expected a shortfall, got {only_denom_res:?}"
    );
    assert_eq!(only_denom_sigs, 0);
    let unlocked_after = engine.block_on(async {
        let state = pw.state().await;
        !state.core_wallet.accounts.standard_bip44_accounts[&key_wallet::ChildIndex::ZERO].utxos
            [&denom_op]
            .is_locked
    });
    assert!(unlocked_after, "temporary selection lock is lifted on drop");

    // Credit an ordinary BIP44 coin beside the denomination and shield an amount
    // where BranchAndBound would prefer `denom_op` if it were selectable.
    let ordinary_op = OutPoint::new(Txid::from_byte_array([0xd2; 32]), 0);
    engine.block_on(async {
        let address = (pw.core().next_receive_address_for_account(0).await).unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        let mut utxo = key_wallet::Utxo::new(
            ordinary_op,
            dashcore::TxOut {
                value: 50_000_000,
                script_pubkey: address.script_pubkey(),
            },
            address,
            1,
            false,
        );
        utxo.is_confirmed = true;
        account.utxos.insert(ordinary_op, utxo);
    });
    let s = Arc::clone(session);
    let (values, sigs) = engine.block_on(async move {
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let values = lib.coin_values().await.unwrap();
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant()]).await).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = pool::next_step(&s, wallet).unwrap();
        let target = d - 20_000;
        let permit = (lib.funding_permit(&lease, step, key, target).await).unwrap();
        let _ = lib.fund(target, &permit).await;
        let sigs = permit.signatures().released();
        let _ = permit.finish(false);
        (values, sigs)
    });
    assert_eq!(values, vec![50_000_000]);
    assert_eq!(
        sigs, 1,
        "selected and signed the ordinary coin, not the denomination"
    );

    // Pre-signing backstop: a denomination credited after the check is refused by the signer.
    let f2 = super::topup_tests::fixture(false);
    let (engine2, session2, wallet2) = (&f2.engine, &f2.session, f2.wallet);
    let pw2 = engine2.block_on(session2.wallet(&wallet2)).unwrap();
    let grant2 = session2
        .vault()
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 100_000_000,
                max_credits: 0,
            },
            Some(&wallet2.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let s2 = Arc::clone(session2);
    let wh2 = Arc::clone(&pw2);
    let (late_res, late_outcome, late_sigs) = engine2.block_on(async move {
        let lib = pool::PwShielded::open(&s2, wallet2).await.unwrap();
        let lease = (s2.begin_lease(wallet2, FlowKind::Shield, &[grant2]).await).unwrap();
        assert!(s2.leases.refresh_funding(wallet2).await);
        let step = pool::next_step(&s2, wallet2).unwrap();
        let permit = (lib.funding_permit(&lease, step, key, d - 100_000).await).unwrap();
        let address = (wh2.core().next_receive_address_for_account(0).await).unwrap();
        let late = OutPoint::new(Txid::from_byte_array([0xd3; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(
            late,
            dashcore::TxOut {
                value: d,
                script_pubkey: address.script_pubkey(),
            },
            address,
            1,
            false,
        );
        utxo.is_confirmed = true;
        (wh2.state_mut()
            .await
            .core_wallet
            .accounts
            .standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos
            .insert(late, utxo);
        let funded = lib.fund(d - 100_000, &permit).await;
        let released = permit.signatures().released();
        (funded, permit.finish(false), released)
    });
    assert_eq!(late_res, Err(FundError::CoinsChanged));
    assert_eq!(late_sigs, 0);
    assert_eq!(late_outcome, FlowOutcome::Cancelled);
}

/// A fake over the fixture's wallet whose shield locks are the real
/// library's tracked rows (`FakeShielded::real_rows`).
fn real_rows(fx: &Fixture) -> Arc<FakeShielded> {
    let lib = Arc::new(FakeShielded {
        real_rows: true,
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    lib
}

/// A shield of 1,000,000 duffs on `lib`, its apply answered as scripted.
fn shield_on(fx: &Fixture, lib: &Arc<FakeShielded>) -> (OutPoint, ShieldState) {
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 2_000_000));
    let funded = lib.funded.lock().unwrap().len();
    let shielded = run(fx, lib, move |s, lib| async move {
        pool::shield(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
        )
        .await
    })
    .unwrap();
    let outpoint = lib.funded.lock().unwrap()[funded].outpoint;
    assert_eq!(shielded.txid, outpoint.txid.to_string());
    (outpoint, shielded.state)
}

pub(super) fn payment_grant(
    session: &NetworkSession,
    wallet: crate::WalletId,
    max_duffs: u64,
    plan: Option<[u8; 32]>,
) -> String {
    session
        .vault
        .authorize(
            dw_vault::GrantPurpose::ShieldPayment {
                max_duffs,
                plan: plan.unwrap(),
            },
            Some(&wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id
}

#[test]
fn shield_payments_reject_deposit_authority_substitution_and_replay() {
    let fixture = Fixture::new(0);
    let lib = real_rows(&fixture);
    let wallet = fixture.wallet;
    let deposit = shield_grant(&fixture, 2_000_000);
    run(&fixture, &lib, move |session, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let quote = pool::payment_quote(&session, &*lib, &to, 1_000_000)
            .await
            .unwrap();
        let plan = quote.payment_plan.unwrap();
        let total = quote.total_duffs;
        let lease = pool::authority(&session, wallet, &deposit, FlowKind::Shield)
            .await
            .unwrap();
        assert!(
            session
                .shield_payment_lease(wallet, &lease.id_string(), total, plan)
                .await
                .is_err()
        );
        let grant = payment_grant(&session, wallet, total, Some(plan));
        for (destination, amount) in [(payee_text(), 1_000_000), (to, 999_999)] {
            let changed = pool::payment_quote(&session, &*lib, &destination, amount)
                .await
                .unwrap();
            assert!(
                session
                    .shield_payment_lease(wallet, &grant, total, changed.payment_plan.unwrap())
                    .await
                    .is_err()
            );
        }
        assert!(
            session
                .shield_payment_lease(wallet, &grant, total + 1, plan)
                .await
                .is_err()
        );
        session
            .shield_payment_lease(wallet, &grant, total, plan)
            .await
            .unwrap();
        assert!(
            session
                .shield_payment_lease(wallet, &grant, total, plan)
                .await
                .is_err()
        );
        assert!(lib.funded.lock().unwrap().is_empty());
    });
}

async fn pay_from_core(
    session: &Arc<NetworkSession>,
    wallet: crate::WalletId,
    lib: &FakeShielded,
    to: &str,
) -> super::shielded::ShieldOutcome {
    let quote = pool::payment_quote(session, lib, to, 1_000_000)
        .await
        .unwrap();
    let grant = payment_grant(session, wallet, quote.total_duffs, quote.payment_plan);
    pool::shield_to(
        session,
        wallet,
        lib,
        FundAmount::Duffs { duffs: 1_000_000 },
        &grant,
        Some(to),
    )
    .await
    .unwrap()
}

#[test]
fn core_payment_history_only_counts_a_foreign_recipient_as_spending() {
    use crate::history::TxPurpose;
    for (recipient, expected) in [
        (payee(), TxPurpose::Shield),
        (stranger(), TxPurpose::ShieldPayment { activity_id: None }),
    ] {
        let fixture = Fixture::new(0);
        let lib = real_rows(&fixture);
        let wallet = fixture.wallet;
        *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
        run(&fixture, &lib, move |session, lib| async move {
            let to = recipient.to_bech32m_string(Network::Regtest);
            let result = pay_from_core(&session, wallet, &lib, &to).await;
            assert!(matches!(result.state, ShieldState::Applied { .. }));
            assert_eq!(*lib.recipients.lock().unwrap(), [Some(recipient)]);
            let labels = session
                .labels(&session.live().unwrap().appdb, wallet)
                .await
                .unwrap();
            assert_eq!(labels.purpose.get(&result.txid), Some(&expected));
            lib.real().await.recover_payment_rows().await.unwrap();
            assert_eq!(
                session
                    .platform
                    .payment_scans
                    .lock()
                    .unwrap()
                    .contains_key(&wallet),
                expected != TxPurpose::Shield
            );
        });
    }
}

#[test]
fn a_refused_shield_payment_only_exposes_its_proved_remainder() {
    use super::platform_fund_tests::unfinished_remainder_tests::{recover_payment, shield_script};
    use super::unfinished_locks::{LockKind, UnfinishedState, detect};
    let fixture = Fixture::new(0);
    let lib = real_rows(&fixture);
    let wallet = fixture.wallet;
    let input = OutPoint::new(Txid::from_byte_array([0x66; 32]), 0);
    *lib.funds_next.lock().unwrap() = Some((vec![input], shield_script(&fixture)));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let row = run(&fixture, &lib, move |session, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let result = pay_from_core(&session, wallet, &lib, &to).await;
        assert_eq!(result.state, ShieldState::ConsumptionUnknown);
        let kind = super::unfinished_shields::ShieldLocks::new(&session, wallet, &*lib);
        assert!(kind.locks().await.is_empty());
        lib.real().await.recover_payment_rows().await.unwrap();
        assert!(session.platform.payment_scans.lock().unwrap().is_empty());
        let outpoint = lib.funded.lock().unwrap()[0].outpoint;
        lib.spent_reads.lock().unwrap().insert(
            outpoint,
            SpentRead::Remaining {
                credits: 600_000_000,
            },
        );
        super::unfinished_shields::read_spent(&session, wallet, &*lib, outpoint).await;
        assert!(
            pool::status(&*lib)
                .await
                .unwrap()
                .pending_shields
                .is_empty()
        );
        let listed = detect(&kind).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].txid, result.txid);
        assert_eq!(listed[0].state, UnfinishedState::Recoverable);
        assert_eq!(listed[0].remaining_credits, Some(600_000_000));
        assert!(kind.deposits_only().locks().await.is_empty());
        lib.row(outpoint).await.unwrap()
    });
    let txid = row.out_point.txid;
    recover_payment(&fixture, row, 600_000_000);
    run(&fixture, &lib, move |session, lib| async move {
        let db = session.live().unwrap().appdb;
        db.delete_wallet(&wallet.to_string()).unwrap();
        assert!(db.readmit_wallet(&wallet.to_string()).unwrap());
        let settled = session.leases.top_ups_settled(wallet).await.unwrap();
        assert!(settled.contains(&txid));
        let labels = session.labels(&db, wallet).await.unwrap();
        assert!(!labels.purpose.contains_key(&txid.to_string()));
        lib.real().await.recover_payment_rows().await.unwrap();
        assert!(session.platform.payment_scans.lock().unwrap().is_empty());
    });
}

#[test]
fn core_payment_funds_the_shielded_recipient_even_on_resume() {
    let fixture = Fixture::new(0);
    let lib = real_rows(&fixture);
    let wallet = fixture.wallet;
    let to = stranger().to_bech32m_string(Network::Regtest);
    let grant = shield_grant(&fixture, 2_000_000);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let result = run(&fixture, &lib, move |session, lib| async move {
        let quote = pool::payment_quote(&session, &*lib, &to, 1_000_000)
            .await
            .unwrap();
        assert_eq!(quote.credits / 1000, 1_000_000);
        assert!(quote.total_duffs > 1_000_000);
        assert!(
            pool::shield_to(
                &session,
                wallet,
                &*lib,
                FundAmount::Duffs { duffs: 1_000_000 },
                &grant,
                Some(&to)
            )
            .await
            .is_err()
        );
        let grant = payment_grant(&session, wallet, quote.total_duffs, quote.payment_plan);
        pool::shield_to(
            &session,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
            Some(&to),
        )
        .await
    })
    .unwrap();
    assert_eq!(result.state, ShieldState::ConsumptionUnknown);
    let grant = shield_grant(&fixture, 1);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    run(&fixture, &lib, move |session, lib| async move {
        assert!(
            pool::resume(&session, wallet, &*lib, &result.txid, &grant)
                .await
                .is_err()
        );
        let status =
            pool::marked_status(&session, wallet, &*lib, pool::status(&*lib).await.unwrap())
                .await
                .unwrap();
        let grant = payment_grant(&session, wallet, 1, status.pending_shields[0].payment_plan);
        pool::resume(&session, wallet, &*lib, &result.txid, &grant).await
    })
    .unwrap();
    assert_eq!(lib.funded.lock().unwrap().len(), 1);
    assert_eq!(
        *lib.recipients.lock().unwrap(),
        [Some(stranger()), Some(stranger())]
    );
}

#[test]
fn a_missing_shield_payment_recipient_never_falls_back_to_the_wallet() {
    let fixture = Fixture::new(0);
    let lib = real_rows(&fixture);
    let wallet = fixture.wallet;
    *lib.fund_end.lock().unwrap() = Some(FundEnd::ProofTimeout);
    run(&fixture, &lib, move |session, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let outcome = pay_from_core(&session, wallet, &lib, &to).await;
        assert_eq!(outcome.state, ShieldState::ProofWaiting);
        let outpoint = lib.funded.lock().unwrap()[0].outpoint;
        let status =
            pool::marked_status(&session, wallet, &*lib, pool::status(&*lib).await.unwrap())
                .await
                .unwrap();
        assert_eq!(
            status.pending_shields[0].recipient.as_deref(),
            Some(to.as_str())
        );
        let key = session
            .leases
            .shield_payment_step(wallet, outpoint.txid)
            .unwrap()
            .unwrap();
        assert!(!key.contains(&to));
        session
            .appdb_op(move |db| db.delete_wallet(&wallet.to_string()))
            .await
            .unwrap();
        assert_eq!(
            pool::payment_recipient(&session, wallet, outpoint.txid)
                .await
                .unwrap(),
            Some(stranger())
        );
        session
            .appdb_op(move |db| {
                db.set_setting_durable(&format!("shield-dispatch:{wallet}"), &key, None)
            })
            .await
            .unwrap();
        assert!(
            pool::payment_recipient(&session, wallet, outpoint.txid)
                .await
                .is_err()
        );
        let status =
            pool::marked_status(&session, wallet, &*lib, pool::status(&*lib).await.unwrap())
                .await
                .unwrap();
        assert!(status.pending_shields[0].recipient_unavailable);
        assert!(status.pending_shields[0].payment_plan.is_none());
        use super::unfinished_locks::LockKind;
        let kind = super::unfinished_shields::ShieldLocks::new(&session, wallet, &*lib);
        assert!(kind.locks().await.is_empty());
        assert!(kind.deposits_only().locks().await.is_empty());
    });
}

fn alice() -> super::shielded::ShieldPayee {
    super::shielded::ShieldPayee {
        identity: dpp::prelude::Identifier::new([0x41; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: Some("a".repeat(60) + "-23"),
        dash: None,
    }
}

fn paid_row(id: &str) -> super::shielded::ShieldedActivity {
    use super::shielded::{
        ShieldedActivity, ShieldedActivityKind, ShieldedActivityStatus, ShieldedDirection,
    };
    ShieldedActivity {
        id: id.into(),
        kind: ShieldedActivityKind::Sent,
        direction: ShieldedDirection::Out,
        credits: 1,
        fee_credits: None,
        counterparty: Some(stranger().to_bech32m_string(Network::Regtest)),
        memo: None,
        block_height: None,
        status: ShieldedActivityStatus::Confirmed,
        created_at: None,
        contact: None,
        refusal: None,
        core_txid: None,
        not_before: None,
        not_after: None,
        paid_from_core: false,
    }
}

/// A payment to a username keeps the username beside its lock: the pending
/// lock, read back from the stored marks alone, names it with its address,
/// and once settled its Core record and its Shielded row name it too. A
/// payment to an address alone names no one, as before.
#[test]
fn a_payment_to_a_username_names_it_pending_settled_and_in_history() {
    use crate::history::TxPurpose;
    for payee in [Some(alice()), None] {
        let fixture = Fixture::new(0);
        let lib = real_rows(&fixture);
        let wallet = fixture.wallet;
        *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
        let to = stranger().to_bech32m_string(Network::Regtest);
        let named = payee
            .clone()
            .map(super::shielded::ShieldPayee::counterparty);
        let (result, plan) = {
            let (to, payee, named) = (to.clone(), payee.clone(), named.clone());
            run(&fixture, &lib, move |session, lib| async move {
                let quote = pool::payment_quote(&session, &*lib, &to, 1_000_000)
                    .await
                    .unwrap();
                let grant = payment_grant(&session, wallet, quote.total_duffs, quote.payment_plan);
                let amount = FundAmount::Duffs { duffs: 1_000_000 };
                let result = pool::shield_from(
                    &session,
                    wallet,
                    &*lib,
                    amount,
                    &grant,
                    Some(&to),
                    None,
                    payee.as_ref(),
                    &[],
                )
                .await
                .unwrap();
                assert_eq!(result.state, ShieldState::ConsumptionUnknown);
                assert_eq!(
                    pool::status(&*lib).await.unwrap().pending_shields[0].recipient_user,
                    None
                );
                let status = pool::marked_status(
                    &session,
                    wallet,
                    &*lib,
                    pool::status(&*lib).await.unwrap(),
                )
                .await
                .unwrap();
                let pending = &status.pending_shields[0];
                assert_eq!(pending.recipient.as_deref(), Some(to.as_str()));
                assert_eq!(pending.recipient_user, named);
                (result, pending.payment_plan)
            })
        };
        *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
        let txid: Txid = result.txid.parse().unwrap();
        run(&fixture, &lib, move |session, lib| async move {
            let grant = payment_grant(&session, wallet, 1, plan);
            pool::resume(&session, wallet, &*lib, &result.txid, &grant)
                .await
                .unwrap();
            let labels = session
                .labels(&session.live().unwrap().appdb, wallet)
                .await
                .unwrap();
            assert!(matches!(
                labels.purpose.get(&result.txid),
                Some(TxPurpose::ShieldPayment { .. })
            ));
            assert_eq!(labels.payees.get(&result.txid), named.as_ref());
            session
                .appdb_op(move |db| {
                    db.set_setting_durable(
                        &format!("shield-dispatch:{wallet}"),
                        &format!("activity:{txid}"),
                        Some("paid"),
                    )
                })
                .await
                .unwrap();
            let mut rows = vec![paid_row("paid"), paid_row("other")];
            session.mark_core_payments(wallet, &mut rows).await;
            assert!(rows[0].paid_from_core && !rows[1].paid_from_core);
            assert_eq!(rows[0].contact, named);
            assert_eq!(rows[1].contact, None);
        });
    }
}

/// The payee is display only and checked before anything is signed: an
/// identity that is not base58 or a username DPNS would refuse never pays.
#[test]
fn a_shield_payee_is_a_base58_identity_with_a_valid_username() {
    use super::shielded::ShieldPayee;
    assert!(alice().valid());
    assert!(
        ShieldPayee {
            username: None,
            ..alice()
        }
        .valid()
    );
    assert!(
        ShieldPayee {
            username: Some("a--b".into()),
            ..alice()
        }
        .valid()
    );
    for bad in [
        ShieldPayee {
            identity: "not base58!".into(),
            ..alice()
        },
        ShieldPayee {
            username: Some("a".repeat(64)),
            ..alice()
        },
        ShieldPayee {
            username: Some("al ice".into()),
            ..alice()
        },
        ShieldPayee {
            username: Some("ab".into()),
            ..alice()
        },
    ] {
        assert!(!bad.valid(), "{bad:?}");
    }
}

#[test]
fn shield_move_reports_order_and_the_failed_step() {
    use super::shielded::move_progress;
    use crate::{EngineEvent, MoveProgressStatus as Status, MoveStage as Stage};

    for applied in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        *lib.applies.lock().unwrap() = Some(if applied {
            Ok(Applied::Done)
        } else {
            Err(PlatformError::Unavailable)
        });
        if applied {
            *lib.sign_next.lock().unwrap() = vec!["m/9'/1'/5'/5'/0".parse().unwrap()];
        }
        let (wallet, grant) = (fx.wallet, shield_grant(&fx, 2_000_000));
        let result = run(&fx, &lib, move |s, lib| async move {
            move_progress::report(
                &s,
                wallet,
                Some(42),
                pool::shield(
                    &s,
                    wallet,
                    &*lib,
                    FundAmount::Duffs { duffs: 1_000_000 },
                    &grant,
                ),
                move_progress::shield_outcome,
            )
            .await
        })
        .unwrap();
        assert_eq!(matches!(result.state, ShieldState::Applied { .. }), applied);
        let events: Vec<_> = fx
            .events
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| {
                let EngineEvent::MoveProgress {
                    network,
                    wallet_id,
                    progress_id,
                    stage,
                    status,
                    can_cancel: _,
                } = event
                else {
                    return None;
                };
                assert_eq!(
                    (network, *wallet_id, *progress_id),
                    (fx.s.network(), wallet, 42)
                );
                Some((*stage, status.clone()))
            })
            .collect();
        // The second says that no cancel stops it any more.
        let mut expected = vec![
            (Stage::CheckTransfer, Status::Running),
            (Stage::CheckTransfer, Status::Running),
            (Stage::CoreAssetLock, Status::Running),
            (Stage::ShieldedProof, Status::Running),
        ];
        if applied {
            assert_eq!(*lib.signed.lock().unwrap(), [true]);
            expected.extend([
                (Stage::PlatformSubmission, Status::Running),
                (Stage::PlatformSubmission, Status::Done),
            ]);
        } else {
            expected.push((
                Stage::ShieldedProof,
                Status::Failed {
                    code: "platform.unavailable".into(),
                },
            ));
        }
        assert_eq!(events, expected);
    }
}

#[test]
fn broadcast_unknown_keeps_the_current_move_stage_pending() {
    use super::shielded::move_progress;
    use crate::{EngineEvent, MoveProgressStatus, MoveStage};

    let fx = Fixture::new(0);
    let result = fx.engine.block_on(move_progress::report(
        &fx.s,
        fx.wallet,
        Some(42),
        async {
            move_progress::advance(MoveStage::PlatformSubmission);
            Err::<(), _>(
                PlatformError::BroadcastUnknown {
                    artifact: "fixture".into(),
                }
                .into(),
            )
        },
        |()| MoveProgressStatus::Done,
    ));
    assert_eq!(result.unwrap_err().code(), "platform.broadcast_unknown");
    assert!(fx.events.0.lock().unwrap().iter().any(|event| matches!(
        event,
        EngineEvent::MoveProgress {
            stage: MoveStage::PlatformSubmission,
            status: MoveProgressStatus::Pending,
            ..
        }
    )));
}

#[test]
fn refresh_uses_only_this_wallet_in_this_pass() {
    use platform_wallet::manager::shielded_sync::{ShieldedSyncPassSummary, WalletShieldedOutcome};
    let wallet = crate::WalletId([1; 32]);
    let other = crate::WalletId([2; 32]);
    let scanned = platform_wallet::wallet::shielded::ShieldedSyncSummary {
        balances: [(dw_vault::SHIELDED_ACCOUNT, 0)].into(),
        ..Default::default()
    };
    let mut pass = ShieldedSyncPassSummary::default();
    assert!(!pool::wallet_scanned(&pass, wallet));
    pass.wallet_results
        .insert(other.0, WalletShieldedOutcome::Ok(scanned.clone()));
    assert!(!pool::wallet_scanned(&pass, wallet));
    for outcome in [
        WalletShieldedOutcome::Err("scan failed".into()),
        WalletShieldedOutcome::Skipped,
        WalletShieldedOutcome::Ok(Default::default()),
        WalletShieldedOutcome::Ok(platform_wallet::wallet::shielded::ShieldedSyncSummary {
            is_cooldown_skip: true,
            ..scanned.clone()
        }),
    ] {
        pass.wallet_results.insert(wallet.0, outcome);
        assert!(!pool::wallet_scanned(&pass, wallet));
    }
    pass.wallet_results
        .insert(other.0, WalletShieldedOutcome::Err("other wallet".into()));
    pass.wallet_results
        .insert(wallet.0, WalletShieldedOutcome::Ok(scanned));
    assert!(pool::wallet_scanned(&pass, wallet));
}

/// #1877: a confirmed move ends on Platform's confirmation. It scans
/// nothing itself, asks for one background refresh, and its last progress
/// event is the confirmation's step done, never the refresh. The balance it
/// reports is the ledger's spendable one, never more.
#[test]
fn a_confirmed_move_completes_before_the_refresh_and_asks_for_it_in_the_background() {
    use super::shielded::move_progress;
    use crate::{EngineEvent, MoveProgressStatus, MoveStage};

    for shield in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
        let wallet = fx.wallet;
        let balance = if shield {
            let grant = shield_grant(&fx, 2_000_000);
            let result = run(&fx, &lib, move |s, lib| async move {
                move_progress::report(
                    &s,
                    wallet,
                    Some(43),
                    pool::shield(
                        &s,
                        wallet,
                        &*lib,
                        FundAmount::Duffs { duffs: 1_000_000 },
                        &grant,
                    ),
                    move_progress::shield_outcome,
                )
                .await
            })
            .unwrap();
            let ShieldState::Applied { balance } = result.state else {
                panic!("applied: {:?}", result.state);
            };
            balance
        } else {
            let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
            let result = run(&fx, &lib, move |s, lib| async move {
                move_progress::report(
                    &s,
                    wallet,
                    Some(43),
                    pool::unshield(
                        &s,
                        wallet,
                        &*lib,
                        NOTE,
                        None,
                        &lease,
                        (false, crate::platform::MovePurpose::Own),
                    ),
                    |o| move_progress::spend_outcome(o.state),
                )
                .await
            })
            .unwrap();
            assert_eq!(result.state, ShieldedSpendState::Done);
            result.balance
        };
        let stages: Vec<_> = (fx.events.0.lock().unwrap().iter())
            .filter_map(|event| match event {
                EngineEvent::MoveProgress { stage, status, .. } => Some((*stage, status.clone())),
                _ => None,
            })
            .collect();
        assert!(
            !stages
                .iter()
                .any(|(stage, _)| *stage == MoveStage::RefreshShielded),
            "shield {shield}: the refresh is no step of the move: {stages:?}"
        );
        assert_eq!(
            stages.last().map(|(_, status)| status),
            Some(&MoveProgressStatus::Done),
            "shield {shield}: {stages:?}"
        );
        assert_eq!(
            lib.syncs.load(Ordering::SeqCst),
            0,
            "shield {shield}: no scan in the move"
        );
        assert_eq!(
            lib.refreshes_later.load(Ordering::SeqCst),
            1,
            "shield {shield}"
        );
        let spendable = fx
            .engine
            .block_on(lib.ledger())
            .unwrap()
            .map_or(0, |l| l.spendable);
        assert!(
            balance <= spendable,
            "shield {shield}: {balance} > {spendable}"
        );
    }
}

/// "Check again" on the pending shield of `outpoint`, its apply (if any)
/// answered as scripted.
fn check_again(fx: &Fixture, lib: &Arc<FakeShielded>, outpoint: OutPoint) -> ShieldState {
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 1));
    let txid = outpoint.txid.to_string();
    run(fx, lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid, &grant).await
    })
    .unwrap()
    .state
}

/// The real tracked row of `outpoint`.
fn row_of(fx: &Fixture, lib: &FakeShielded, outpoint: OutPoint) -> TrackedAssetLock {
    fx.engine
        .block_on(lib.row(outpoint))
        .expect("a tracked row")
}

/// The locks the dispatch journal records settled.
fn journal_settled(fx: &Fixture) -> HashSet<Txid> {
    fx.engine
        .block_on(fx.s.leases.top_ups_settled(fx.wallet))
        .unwrap()
}

/// `outpoint` is "Checking": listed `consumption_unknown`, not settled in
/// the journal, and blocking no new shield.
fn assert_checking(fx: &Fixture, lib: &Arc<FakeShielded>, outpoint: OutPoint, proved: bool) {
    let txid = outpoint.txid.to_string();
    let listed = pending_of(fx, lib);
    assert!(
        listed.contains(&(txid.clone(), proved, true)),
        "{txid} in {listed:?}"
    );
    assert!(
        !journal_settled(fx).contains(&outpoint.txid),
        "never settled"
    );
    assert!(lib.settles.lock().unwrap().is_empty(), "no settle");
    let wallet = fx.wallet;
    let quoted = run(fx, lib, move |s, lib| async move {
        pool::shield_quote(&s, wallet, &*lib, 1_000_000)
            .await
            .map(drop)
    });
    assert!(
        quoted.is_ok(),
        "a Checking lock blocks no new shield: {quoted:?}"
    );
}

/// Since `before` (coin reads, permits, locks funded), nothing funded a
/// lock or read the coins: "Check again" only applied.
fn assert_no_funding(lib: &FakeShielded, before: (u32, u32, usize)) {
    let now = (
        lib.coin_reads.load(Ordering::SeqCst),
        lib.permits.load(Ordering::SeqCst),
        lib.funded.lock().unwrap().len(),
    );
    assert_eq!(now, before, "no coin read, no funding permit, no new lock");
}

fn funding_counts(lib: &FakeShielded) -> (u32, u32, usize) {
    (
        lib.coin_reads.load(Ordering::SeqCst),
        lib.permits.load(Ordering::SeqCst),
        lib.funded.lock().unwrap().len(),
    )
}

/// DEC-1045 (b) as DEC-1051 widened it: a shield's apply hands the library
/// the tracked lock of its outpoint and nothing else to fund it.
#[test]
fn a_shields_apply_funds_from_the_tracked_lock_of_its_outpoint_only() {
    use platform_wallet::wallet::asset_lock::AssetLockFunding;
    let outpoint = OutPoint::new(Txid::from_byte_array([0x42; 32]), 3);
    match pool::shield_funding(outpoint) {
        AssetLockFunding::FromExistingAssetLock {
            out_point,
            consume_invitation_voucher,
        } => {
            assert_eq!(out_point, outpoint);
            assert!(!consume_invitation_voucher);
        }
        other => panic!("a shield's apply funded {other:?}"),
    }
}

/// DEC-1045 (c), r2 condition 2 (`orchestration.rs:478`): Platform's
/// "already consumed" never settles a shield. The library keeps the lock
/// "consumption unknown" with its ChainLock proof (`RecoveredFromChain`,
/// the real tracked row here), or, with no ChainLock proof to get, leaves
/// the row as it was; either way the lock is listed "Checking" with no
/// settle in the dispatch journal, and "Check again" stays available: the
/// pin re-submits the row's proof for the same outpoint
/// (`sync/recovery.rs:1696-1741`), and another "already consumed" leaves
/// it Checking again.
#[test]
fn already_consumed_leaves_a_shield_checking_and_check_again_available() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);

    // The library promotes the lock: RecoveredFromChain, ChainLock proof.
    lib.consumed.store(true, Ordering::SeqCst);
    *lib.row_after.lock().unwrap() = RowAfter::Recovered;
    let (promoted, state) = shield_on(&fx, &lib);
    assert_eq!(state, ShieldState::ConsumptionUnknown);
    let row = row_of(&fx, &lib, promoted);
    assert_eq!(row.status, AssetLockStatus::RecoveredFromChain);
    assert!(
        matches!(row.proof, Some(AssetLockProof::Chain(_))),
        "{:?}",
        row.proof
    );
    assert_eq!(row.proof.and_then(|p| p.out_point()), Some(promoted));
    assert_checking(&fx, &lib, promoted, true);

    // No ChainLock proof within the bound: the row stays as it was.
    lib.consumed.store(true, Ordering::SeqCst);
    let (kept, state) = shield_on(&fx, &lib);
    assert_ne!(kept, promoted);
    assert_eq!(state, ShieldState::ConsumptionUnknown);
    assert_eq!(
        row_of(&fx, &lib, kept).status,
        AssetLockStatus::InstantSendLocked
    );
    assert_checking(&fx, &lib, kept, true);

    let before = funding_counts(&lib);
    for round in 1..=2 {
        for outpoint in [promoted, kept] {
            lib.consumed.store(true, Ordering::SeqCst);
            let state = check_again(&fx, &lib, outpoint);
            assert_eq!(state, ShieldState::ConsumptionUnknown, "round {round}");
            assert_checking(&fx, &lib, outpoint, true);
        }
    }
    assert_eq!(
        row_of(&fx, &lib, promoted).status,
        AssetLockStatus::RecoveredFromChain
    );
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [promoted, kept, promoted, kept, promoted, kept]
    );
    let before = (before.0 + 4, before.1, before.2); // the four quotes' coin reads
    assert_no_funding(&lib, before);
}

/// r2 condition 1 (DEC-1051): "Check again" reuses the identical outpoint
/// whatever proof the library derives for it, and never funds or selects
/// coins: (i) plain, the tracked InstantSend proof; (ii) the lock
/// chain-locked locally meanwhile, the library swapping to its ChainLock
/// proof inside the call; (iii) that ChainLock proof refused, the row
/// falling back to the record's InstantSend proof, or, with nothing better,
/// to no proof (`Broadcast`: "Check again" then waits for one and applies
/// nothing). The real tracked rows carry each proof; only the proved apply
/// at the end settles the lock. The seam is `ShieldedLib::apply`: each
/// proof change is simulated on the real row there, as the pin's
/// derivation would leave it (proof.rs:443-455, tracking.rs:564-620,
/// fund_from_asset_lock.rs:245-262); that derivation itself does not run.
#[test]
fn check_again_keeps_the_outpoint_whatever_proof_the_library_derives() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let (outpoint, state) = shield_on(&fx, &lib);
    assert_eq!(state, ShieldState::ConsumptionUnknown);
    let before = funding_counts(&lib);
    let proof_of = |fx: &Fixture| row_of(fx, &lib, outpoint).proof;
    let applied = |n: usize| assert_eq!(*lib.applied.lock().unwrap(), vec![outpoint; n]);

    // (i) Plain: the tracked InstantSend proof.
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    assert_eq!(
        check_again(&fx, &lib, outpoint),
        ShieldState::ConsumptionUnknown
    );
    let proof = proof_of(&fx);
    assert!(
        matches!(proof, Some(AssetLockProof::Instant(_))),
        "{proof:?}"
    );
    assert_eq!(proof.and_then(|p| p.out_point()), Some(outpoint));
    applied(2);

    // (ii) Chain-locked locally: the library carries the ChainLock proof.
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    *lib.row_after.lock().unwrap() = RowAfter::ChainLocked;
    assert_eq!(
        check_again(&fx, &lib, outpoint),
        ShieldState::ConsumptionUnknown
    );
    let proof = proof_of(&fx);
    assert!(matches!(proof, Some(AssetLockProof::Chain(_))), "{proof:?}");
    assert_eq!(proof.and_then(|p| p.out_point()), Some(outpoint));
    assert_eq!(
        row_of(&fx, &lib, outpoint).status,
        AssetLockStatus::ChainLocked
    );
    applied(3);
    assert_checking(&fx, &lib, outpoint, true);

    // (iii) The ChainLock proof refused: the record's InstantSend proof.
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    *lib.row_after.lock().unwrap() = RowAfter::InstantSend;
    assert_eq!(
        check_again(&fx, &lib, outpoint),
        ShieldState::ConsumptionUnknown
    );
    let proof = proof_of(&fx);
    assert!(
        matches!(proof, Some(AssetLockProof::Instant(_))),
        "{proof:?}"
    );
    assert_eq!(proof.and_then(|p| p.out_point()), Some(outpoint));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    assert_eq!(
        check_again(&fx, &lib, outpoint),
        ShieldState::ConsumptionUnknown
    );
    applied(5);
    // ... or nothing better: no proof, so "Check again" applies nothing.
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    *lib.row_after.lock().unwrap() = RowAfter::Broadcast;
    assert_eq!(
        check_again(&fx, &lib, outpoint),
        ShieldState::ConsumptionUnknown
    );
    assert_eq!(check_again(&fx, &lib, outpoint), ShieldState::ProofWaiting);
    applied(6);
    let refused = fx
        .engine
        .block_on(pool::shield_quote(&fx.s, fx.wallet, &*lib, 1_000_000))
        .unwrap_err();
    assert_eq!(
        refused,
        ShieldedError::Platform(PlatformError::WillBeSent {
            artifact: outpoint.txid.to_string(),
        })
    );
    assert_eq!(shield_with(&fx, &lib).unwrap_err(), refused);
    fx.s.leases.note_resumed(fx.wallet, outpoint.txid);
    assert_checking(&fx, &lib, outpoint, false);

    // Its ChainLock proof again, and a proved apply: settled.
    fx.engine
        .block_on(lib.change_row(outpoint, RowAfter::ChainLocked));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let state = check_again(&fx, &lib, outpoint);
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    applied(7);
    assert!(journal_settled(&fx).contains(&outpoint.txid));
    assert!(pending_of(&fx, &lib).is_empty());
    let before = (before.0 + 4, before.1, before.2); // three quotes and the refused shield
    assert_no_funding(&lib, before);
}

/// A shield of 1,000,000 duffs on `lib` (no real rows), its apply answered
/// as scripted.
fn shield_with(fx: &Fixture, lib: &Arc<FakeShielded>) -> Result<ShieldState, ShieldedError> {
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 2_000_000));
    run(fx, lib, move |s, lib| async move {
        pool::shield(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
        )
        .await
    })
    .map(|o| o.state)
}

/// A shield whose lock signed and then failed without a clear refusal may
/// be out: a stored lock is the step's until Repair's self-spend shows the
/// conflict. Its step stays possibly
/// sent, a stored lock's inputs held, and the next shield is refused.
#[test]
fn a_shield_failing_after_its_signature_stays_possibly_sent() {
    use super::flows::DispatchState;
    let step = pool::shield_step(0);
    for (end, error) in [
        (FundEnd::BelowFloor, "platform.broadcast_unknown"),
        (FundEnd::Unknown, "platform.broadcast_unknown"),
    ] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeShielded::default());
        *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
        *lib.fund_end.lock().unwrap() = Some(end);
        assert_eq!(code(shield_with(&fx, &lib)), error, "{end:?}");
        assert_eq!(
            fx.s.leases.funding_status(fx.wallet, &step),
            Some(DispatchState::MaybeSent),
            "{end:?}"
        );
        assert_eq!(
            fx.s.leases.unresolved_lock_inputs(fx.wallet).is_empty(),
            end == FundEnd::BelowFloor,
            "{end:?}"
        );
        assert_eq!(code(shield_with(&fx, &lib)), "platform.broadcast_unknown");
        assert!(lib.funded.lock().unwrap().is_empty());
    }
}

#[test]
fn a_late_shortfall_reports_the_held_coin_on_a_shield() {
    let fx = Fixture::new(0);
    let mut lib = FakeShielded {
        short_at_build: true,
        ..Default::default()
    };
    lib.spendable.held_duffs = 100_000_000;
    lib.spendable.held_reason = Some(super::MaxHeldReason::UserLocked);
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    assert_eq!(
        shield_with(&fx, &Arc::new(lib)).unwrap_err(),
        ShieldedError::FundingInsufficient {
            needed: 1_000_000 + LOCK_FEE,
            available: 0,
            held: Some(100_000_000),
            held_reason: Some(super::MaxHeldReason::UserLocked)
        }
    );
}

#[test]
fn a_payment_quote_names_an_unresolved_payment_despite_free_coins() {
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let lib = Arc::new(FakeShielded::default());
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), wallet));
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    run(&fx, &lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let quote = || pool::checked_payment_quote(&s, wallet, &*lib, &to, 1_000_000);
        let plan = quote().await.unwrap();
        let grant = payment_grant(&s, wallet, plan.total_duffs, plan.payment_plan);
        let refused = pool::shield_to(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
            Some(&to),
        )
        .await
        .unwrap_err();
        let ShieldedError::Platform(PlatformError::BroadcastUnknown { artifact }) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(
            quote().await.unwrap_err(),
            ShieldedError::EarlierStep {
                artifact,
                sending: false
            }
        );
    });
}

#[test]
fn a_shield_quote_names_an_unresolved_step_despite_free_coins() {
    use super::platform_fund_tests::{FakeFund, quote_of};
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    let quote = || {
        fx.engine
            .block_on(pool::shield_quote(&fx.s, fx.wallet, &*lib, 1_000_000))
    };
    quote().unwrap();
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    let refused = shield_with(&fx, &lib).unwrap_err();
    assert_eq!(refused.code(), "platform.broadcast_unknown");
    assert_eq!(quote().unwrap_err(), refused);
    quote_of(&fx, &Arc::new(FakeFund::new(&fx)), 1_000_000).unwrap();
}

/// While an earlier shield may have been sent, its coins are what the next
/// one lacks: the quote's refusal names that shield, which Repair settles.
#[test]
fn a_shield_short_of_coins_an_earlier_one_holds_names_that_one() {
    let refusals = [
        ShieldedError::FundingInsufficient {
            needed: 2,
            available: 1,
            held: None,
            held_reason: None,
        },
        ShieldedError::CoinsLocked,
        ShieldedError::MaxHeld {
            reason: crate::platform::MaxHeldReason::Reserved,
        },
        ShieldedError::BelowMinimum { min: 1, max: None },
    ];
    let named = |fx: &Fixture, refused: ShieldedError| {
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        (fx.engine.block_on(pool::or_stuck(&s, wallet, refused))).code()
    };
    let fx = Fixture::new(0);
    for refused in refusals.clone() {
        let code = refused.code();
        assert_eq!(named(&fx, refused), code, "no earlier one");
    }
    let lib = Arc::new(FakeShielded::default());
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    assert_eq!(code(shield_with(&fx, &lib)), "platform.broadcast_unknown");
    let codes = refusals.map(|refused| named(&fx, refused));
    let stuck = "platform.broadcast_unknown";
    assert_eq!(codes, [stuck, stuck, stuck, "shielded.below_minimum"]);
}

/// A shield whose signed lock the library refused to send, and dropped,
/// ends as not sent: no coin held, nothing to repair, and the next shield
/// goes through on the same step.
#[test]
fn a_shield_refused_for_want_of_a_peer_frees_its_coins() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Rejected);
    assert_eq!(code(shield_with(&fx, &lib)), "platform.context_unavailable");
    assert!(fx.s.leases.unresolved_lock_inputs(fx.wallet).is_empty());
    assert!(
        fx.s.leases
            .stuck_shield_steps(fx.wallet)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        pool::next_step(&fx.s, fx.wallet).unwrap(),
        pool::shield_step(0)
    );
    *lib.fund_end.lock().unwrap() = None;
    // No peer yet: nothing is signed.
    lib.no_peers.store(true, Ordering::SeqCst);
    assert_eq!(code(shield_with(&fx, &lib)), "platform.context_unavailable");
    assert_eq!(
        fx.s.leases.funding_status(fx.wallet, &pool::shield_step(0)),
        Some(super::flows::DispatchState::NotSent)
    );
    assert!(lib.funded.lock().unwrap().is_empty());
    lib.no_peers.store(false, Ordering::SeqCst);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let state = shield_with(&fx, &lib).unwrap();
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
}

/// A shield whose wallet was removed or re-created after its lock was
/// signed, before the library tracked or sent it: its
/// released signature leaves the step possibly sent, so the call reads
/// `broadcast_unknown` whatever the library said, and the next shield is
/// refused on the step.
#[test]
fn a_shield_whose_wallet_left_after_its_signature_reads_broadcast_unknown() {
    shield_refused_after_the_signature(FundEnd::RemovedBeforeSend);
}

/// A shield the library refuses over the asset lock's input cap after
/// signing it reads the same.
#[test]
fn a_shield_over_the_asset_lock_input_cap_reads_broadcast_unknown() {
    shield_refused_after_the_signature(FundEnd::OverInputCap);
}

fn shield_refused_after_the_signature(end: FundEnd) {
    use super::flows::DispatchState;
    let step = pool::shield_step(0);
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    *lib.fund_end.lock().unwrap() = Some(end);
    let unknown = |r: Result<ShieldState, ShieldedError>| match r {
        Err(ShieldedError::Platform(PlatformError::BroadcastUnknown { artifact })) => artifact,
        other => panic!("not broadcast_unknown: {other:?}"),
    };
    assert_eq!(unknown(shield_with(&fx, &lib)), step);
    assert_eq!(
        fx.s.leases.funding_status(fx.wallet, &step),
        Some(DispatchState::MaybeSent)
    );
    assert!(fx.s.leases.signed_lock_txids(fx.wallet, &step).is_empty());
    assert_eq!(unknown(shield_with(&fx, &lib)), step);
    assert!(lib.funded.lock().unwrap().is_empty());
}

/// A library that cannot spend from the key set: the status says so, active
/// or not, and a send, an unshield and their quotes (a contact payment's
/// too) are refused before anything else, so
/// nothing is quoted, no receive address is issued, the grant is kept and no
/// key leaves the vault. When it can again, the same send runs.
#[test]
fn a_spend_is_refused_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    let status = run(&fx, &lib, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(!status.spends_available);
    let below = Arc::new(FakeShielded::at(11, 11));
    below.no_keyset_spends.store(true, Ordering::SeqCst);
    let inactive = run(&fx, &below, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(!inactive.active);
    assert!(
        !inactive.spends_available,
        "read on an inactive network too"
    );
    for unshield in [false, true] {
        let grant = fx.grant(10 * NOTE);
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            code(if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    NOTE,
                    None,
                    &g,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), NOTE),
                    None,
                    &g,
                    Default::default(),
                )
                .await
            })
        });
        assert_eq!(refused, "platform.unavailable");
        assert!(fx.unused(&grant), "the refusal keeps the grant");
    }
    let quotes = run(&fx, &lib, |_, lib| async move {
        let lib = &*lib;
        vec![
            code(pool::send_quote(lib, &payee_text(), NOTE).await),
            code(pool::unshield_quote(lib, NOTE, None).await),
            code(pool::unshield_to_platform_quote(lib, NOTE, None).await),
            (super::shielded_payout::quote(lib, NOTE).await)
                .unwrap_err()
                .code(),
        ]
    });
    assert_eq!(quotes, ["platform.unavailable"; 4], "no quote either");
    assert!(lib.spent().is_empty(), "no key left the vault");
    assert_eq!(
        lib.refreshes.load(Ordering::SeqCst),
        0,
        "the refusal quoted nothing"
    );
    assert_eq!(
        lib.issued.load(Ordering::SeqCst),
        0,
        "the refusal issued no receive address"
    );

    lib.no_keyset_spends.store(false, Ordering::SeqCst);
    let status = run(&fx, &lib, |_, lib| async move {
        pool::status(&*lib).await.unwrap()
    });
    assert!(status.spends_available);
    run(&fx, &lib, |_, lib| async move {
        pool::send_quote(&*lib, &payee_text(), NOTE).await.unwrap()
    });
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    let sent = run(&fx, &lib, move |s, lib| async move {
        pool::send(
            &s,
            wallet,
            &*lib,
            (&payee_text(), NOTE),
            None,
            &lease,
            Default::default(),
        )
        .await
    });
    assert_eq!(sent.unwrap().state, ShieldedSpendState::Done);
}

/// A library that cannot spend from the key set refuses a new move into the
/// pool before anything else: no quote, no lock, the grant kept. When it can
/// again, the same shield runs.
#[test]
fn a_shield_is_refused_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let wallet = fx.wallet;
    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    let quoted = run(&fx, &lib, move |s, lib| async move {
        code(pool::shield_quote(&s, wallet, &*lib, 1_000_000).await)
    });
    assert_eq!(quoted, "platform.unavailable");
    let max = run(&fx, &lib, move |s, lib| async move {
        code(pool::shield_max_quote(&s, wallet, &*lib, false).await)
    });
    assert_eq!(max, "platform.unavailable");
    let mixed = run(&fx, &lib, move |s, lib| async move {
        code(super::shield_drain::quote(&s, wallet, &*lib).await)
    });
    assert_eq!(mixed, "platform.unavailable");
    let grant = shield_grant(&fx, 2_000_000);
    let g = grant.clone();
    let shielded = run(&fx, &lib, move |s, lib| async move {
        code(
            pool::shield(
                &s,
                wallet,
                &*lib,
                FundAmount::Duffs { duffs: 1_000_000 },
                &g,
            )
            .await,
        )
    });
    assert_eq!(shielded, "platform.unavailable");
    assert!(fx.unused(&grant), "the refusal keeps the grant");
    assert!(lib.funded.lock().unwrap().is_empty(), "no lock was funded");

    lib.no_keyset_spends.store(false, Ordering::SeqCst);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    shield_on(&fx, &lib);
}

/// A shield already sent still finishes while the library cannot spend from
/// the key set: only a new move into the pool is refused, so what is locked
/// for Shielded is never stranded.
#[test]
fn a_shield_already_sent_finishes_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let (outpoint, state) = shield_on(&fx, &lib);
    assert_eq!(state, ShieldState::ConsumptionUnknown);

    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let state = check_again(&fx, &lib, outpoint);
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    assert_eq!(*lib.applied.lock().unwrap(), vec![outpoint; 2]);
}

/// A library that cannot spend from the key set issues no receive address
/// and quotes no shield from the Platform addresses: both refuse
/// `platform.unavailable` before any read. When it can again, both answer.
#[test]
fn no_way_in_opens_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::at(11, 12));
    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    let refused = run(&fx, &lib, |_, lib| async move {
        let lib = &*lib;
        vec![
            code(pool::receive_address(lib).await),
            code(pool::platform_shield_gate(lib).await),
        ]
    });
    assert_eq!(refused, ["platform.unavailable"; 2]);
    assert_eq!(
        lib.refreshes.load(Ordering::SeqCst),
        0,
        "refused before any read"
    );

    lib.no_keyset_spends.store(false, Ordering::SeqCst);
    let (address, version) = run(&fx, &lib, |_, lib| async move {
        let address = pool::receive_address(&*lib).await.unwrap();
        let version = pool::platform_shield_gate(&*lib).await.unwrap();
        (address, version.protocol_version)
    });
    assert_eq!((address.address, version), (payee_text(), 12));
}

/// A payment to an address given out before the library lost key-set
/// spends still lands: the engine's sync runs its pass, which finds it, and
/// the status shows it in the balance, while no new address is issued.
#[test]
fn a_payment_to_an_earlier_address_shows_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::with_platform();
    let lib = Arc::new(FakeShielded::default());
    let early = run(&fx, &lib, |_, lib| async move {
        pool::receive_address(&*lib).await.unwrap()
    });
    assert_eq!(early.address, payee_text());

    let (cancel, _cancelled) = tokio::sync::watch::channel(false);
    let (signals, _signalled) = tokio::sync::mpsc::unbounded_channel();
    *super::runtime::guard(&fx.s.platform.supervisor) = Some(super::runtime::Supervisor {
        cancel,
        signals,
        task: None,
        running: true,
    });
    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    *lib.scan_ledger.lock().unwrap() = Some(Ledger {
        spendable: NOTE,
        synced_index: None,
    });
    let (status, again) = run(&fx, &lib, |s, lib| async move {
        let status = pool::sync(&s, &*lib).await.unwrap();
        (status, code(pool::receive_address(&*lib).await))
    });
    let synced = lib
        .scan_ledger
        .lock()
        .unwrap()
        .as_ref()
        .map(|l| l.synced_index);
    assert_eq!(synced, Some(Some(1)), "the sync ran its pass");
    assert_eq!(
        status.synced_index,
        Some(1),
        "the returned status includes the pass"
    );
    assert_eq!(status.balance, NOTE);
    assert!(!status.spends_available);
    assert_eq!(again, "platform.unavailable");
}

/// Through the real library: while it cannot spend from the key set the
/// facade issues no address, neither a bound key's (read during a pass)
/// nor a first bind's, and quotes no shield from the Platform addresses
/// (refused first, where with spends on a later gate refuses it); when it
/// can again, the same address.
#[test]
fn the_facade_issues_no_address_while_the_library_cannot_spend_from_the_key_set() {
    use super::topup_tests::fixture;
    let f = fixture(true);
    let dp = f.session.dashpay(f.wallet);
    assert!(bound_address(&f.engine, &f.session, f.wallet).0.is_bound());
    let address = f.engine.block_on(dp.shielded_receive_address()).unwrap();

    f.session.keyset_spends_off.store(true, Ordering::SeqCst);
    let refused = f.engine.block_on(dp.shielded_receive_address());
    assert_eq!(code(refused), "platform.unavailable", "the bound key's");
    let fresh = fixture(true);
    let off = &fresh.session.keyset_spends_off;
    off.store(true, Ordering::SeqCst);
    let first_dp = fresh.session.dashpay(fresh.wallet);
    let first = fresh.engine.block_on(first_dp.shielded_receive_address());
    assert_eq!(
        code(first),
        "platform.unavailable",
        "a first bind's, by either check"
    );
    // A wallet never bound, with the vault locked: with spends on, a later
    // gate refuses its Platform shield quote with another code.
    fresh.session.vault.lock();
    let shield_quote = || {
        let all = super::WithdrawAmount::All;
        let quote = fresh.engine.block_on(first_dp.platform_shield_quote(all));
        quote.unwrap_err().code()
    };
    assert_eq!(
        shield_quote(),
        "platform.unavailable",
        "no shield from Platform"
    );
    off.store(false, Ordering::SeqCst);
    assert_eq!(shield_quote(), "shielded.not_synced", "a later gate's");
    let status = (f.engine)
        .block_on(on_pool(&f.session, f.wallet, |_, lib| async move {
            pool::status(&lib).await
        }))
        .unwrap();
    assert!(!status.spends_available, "the status reads the same switch");

    f.session.keyset_spends_off.store(false, Ordering::SeqCst);
    let again = f.engine.block_on(dp.shielded_receive_address()).unwrap();
    assert_eq!(again, address);
}

/// Without the dispatch hook no spend starts: a send and an unshield are
/// refused before anything else, so nothing is quoted, no receive address
/// is issued, the grant is kept and no key leaves the vault.
#[test]
fn a_spend_is_refused_while_the_hook_is_not_set() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    lib.unhooked.store(true, Ordering::SeqCst);
    for unshield in [false, true] {
        let grant = fx.grant(10 * NOTE);
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            code(if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    NOTE,
                    None,
                    &g,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), NOTE),
                    None,
                    &g,
                    Default::default(),
                )
                .await
            })
        });
        assert_eq!(refused, "platform.unavailable");
        assert!(fx.unused(&grant), "the refusal keeps the grant");
    }
    assert!(lib.spent().is_empty(), "no key left the vault");
    assert_eq!(
        lib.refreshes.load(Ordering::SeqCst),
        0,
        "the refusal quoted nothing"
    );
    assert_eq!(
        lib.issued.load(Ordering::SeqCst),
        0,
        "the refusal issued no receive address"
    );

    // The hook is read again under the wallet's lock, after the quote:
    // one that is gone by then still refuses before the grant or a key.
    for unshield in [false, true] {
        *lib.hook_reads.lock().unwrap() = [true].into();
        let grant = fx.grant(10 * NOTE);
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            code(if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    NOTE,
                    None,
                    &g,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), NOTE),
                    None,
                    &g,
                    Default::default(),
                )
                .await
            })
        });
        assert_eq!(refused, "platform.unavailable", "read again under the lock");
        assert!(fx.unused(&grant), "the later refusal keeps the grant");
    }
    assert!(lib.spent().is_empty(), "no key left the vault");

    // With the hook the same send runs.
    lib.unhooked.store(false, Ordering::SeqCst);
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    let sent = run(&fx, &lib, move |s, lib| async move {
        pool::send(
            &s,
            wallet,
            &*lib,
            (&payee_text(), NOTE),
            None,
            &lease,
            Default::default(),
        )
        .await
    });
    assert_eq!(sent.unwrap().state, ShieldedSpendState::Done);
}

/// While the library's key set spends are off a send, a withdrawal and an
/// unshield are `platform.unavailable` before anything else: nothing is
/// quoted, no receive address is issued, no key leaves the vault, nothing is
/// stored, reserved or recorded, and the grant is kept.
#[test]
fn a_spend_is_unavailable_while_key_set_spends_are_off() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    lib.no_keyset.store(true, Ordering::SeqCst);
    for route in ["send", "withdraw", "unshield"] {
        let grant = fx.grant(10 * NOTE);
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            match route {
                "send" => code(
                    pool::send(
                        &s,
                        wallet,
                        &*lib,
                        (&payee_text(), NOTE),
                        None,
                        &g,
                        Default::default(),
                    )
                    .await,
                ),
                "withdraw" => code(
                    pool::unshield(
                        &s,
                        wallet,
                        &*lib,
                        NOTE,
                        None,
                        &g,
                        (false, crate::platform::MovePurpose::Own),
                    )
                    .await,
                ),
                _ => {
                    code(pool::unshield_to_platform(&s, wallet, &*lib, NOTE, None, &g, false).await)
                }
            }
        });
        assert_eq!(refused, "platform.unavailable", "{route}");
        assert!(fx.unused(&grant), "{route} keeps the grant");
    }
    assert!(lib.spent().is_empty(), "no key left the vault");
    assert_eq!(lib.refreshes.load(Ordering::SeqCst), 0, "nothing quoted");
    assert_eq!(lib.issued.load(Ordering::SeqCst), 0, "no address issued");
    let (reserved, unresolved, held) = run(&fx, &lib, |_, lib| async move {
        (
            lib.reservations().await.unwrap(),
            lib.unresolved().await.unwrap(),
            lib.held_spends().await.unwrap(),
        )
    });
    assert!(reserved.is_empty() && unresolved.is_empty() && held.is_empty());
}

/// What a failed send returns follows what the library holds of it. A
/// spend refused before anything was sent (by the hook) is
/// `shielded.spend_refused`. A send that
/// failed after the library stored the spend, which then holds its notes
/// with no proof of either outcome, is pending, never failed, whatever the
/// error says, and writes no 0.1 record or marker. When what the library
/// holds cannot be read the payment may still go through:
/// `platform.broadcast_unknown`.
#[test]
fn a_failed_send_is_an_error_only_when_the_library_holds_nothing_of_it() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let credits = Rules::at(version(LATEST)).unwrap().min.max(NOTE / 4);
    let refused = || PlatformWalletError::ShieldedDispatchRefused {
        reason: "the plan check failed".into(),
    };
    let rejected = || PlatformWalletError::ShieldedBroadcastFailed("rejected".into());
    let send = |unshield: bool| {
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
        run(&fx, &lib, move |s, lib| async move {
            if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    credits,
                    None,
                    &lease,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), credits),
                    None,
                    &lease,
                    Default::default(),
                )
                .await
            }
        })
    };

    // Nothing held: errors.
    lib.fail_with(refused());
    assert_eq!(code(send(false)), "shielded.spend_refused");
    lib.fail_with(refused());
    assert_eq!(code(send(true)), "shielded.spend_refused");
    lib.fail_with(rejected());
    assert_eq!(
        code(send(false)),
        PlatformError::from(rejected()).code(),
        "a failed send the library freed is the library's error"
    );

    // Held: pending, for a failed broadcast and for a refusal alike.
    *lib.after_failure.lock().unwrap() = AfterFailure::Held;
    for (failure, unshield) in [(rejected(), false), (refused(), true)] {
        lib.fail_with(failure);
        let out = send(unshield).unwrap();
        assert_eq!(
            (out.state, out.unresolved),
            (ShieldedSpendState::Pending, None)
        );
        let kind = if unshield {
            ShieldedFeeKind::Withdrawal
        } else {
            ShieldedFeeKind::Base
        };
        assert_eq!(out.balance, 2 * NOTE - credits - fee_of(credits, kind));
    }
    let markers = fx
        .engine
        .block_on(fx.s.leases.unrecorded_spends(wallet))
        .unwrap();
    assert!(markers.is_empty());
    // A later send that fails with nothing new held is an error again.
    *lib.after_failure.lock().unwrap() = AfterFailure::Free;
    lib.fail_with(refused());
    assert_eq!(code(send(false)), "shielded.spend_refused");

    // Unreadable: may still go through.
    *lib.after_failure.lock().unwrap() = AfterFailure::Unreadable;
    lib.fail_with(rejected());
    match send(false) {
        Err(ShieldedError::Platform(PlatformError::BroadcastUnknown { artifact })) => {
            assert_eq!(artifact, "shielded transfer")
        }
        other => panic!("not broadcast_unknown: {other:?}"),
    }
}

/// A send that fails while the library still holds its signed transition,
/// armed (the write that ends the spend failed too, while reads work), is
/// pending, never an error: a later pass may send it, so the host must not
/// offer the payment again. The library keeps the transition to send. When
/// the stored transitions cannot be read the payment may still go through:
/// `platform.broadcast_unknown`.
#[test]
fn a_failed_send_the_library_still_holds_armed_is_pending() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let credits = Rules::at(version(LATEST)).unwrap().min.max(NOTE / 4);
    let failures = || {
        [
            PlatformWalletError::ShieldedStoreError("the store is busy".into()),
            PlatformWalletError::ShieldedBroadcastFailed("rejected".into()),
        ]
    };
    let send = |unshield: bool| {
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
        run(&fx, &lib, move |s, lib| async move {
            if unshield {
                pool::unshield(
                    &s,
                    wallet,
                    &*lib,
                    credits,
                    None,
                    &lease,
                    (false, crate::platform::MovePurpose::Own),
                )
                .await
            } else {
                pool::send(
                    &s,
                    wallet,
                    &*lib,
                    (&payee_text(), credits),
                    None,
                    &lease,
                    Default::default(),
                )
                .await
            }
        })
    };

    *lib.after_failure.lock().unwrap() = AfterFailure::Armed;
    for (n, (failure, unshield)) in (0u8..).zip(failures().into_iter().zip([false, true])) {
        lib.fail_with(failure);
        let out = send(unshield).expect("a spend the library still holds is not an error");
        assert_eq!(
            (out.state, out.unresolved),
            (ShieldedSpendState::Pending, Some(unresolved(n))),
            "pending, naming the transition the library holds"
        );
        assert!(
            lib.unresolved.lock().unwrap().contains(&unresolved(n)),
            "the library still holds it to send"
        );
    }
    assert!(lib.held.lock().unwrap().is_empty());

    // An older armed record cannot turn a new refusal into pending.
    let old_unresolved = lib.unresolved.lock().unwrap().clone();
    let old_reserved = lib.reserved.lock().unwrap().clone();
    let refusal = || PlatformWalletError::ShieldedDispatchRefused {
        reason: "the plan check failed".into(),
    };
    *lib.after_failure.lock().unwrap() = AfterFailure::Free;
    lib.fail_with(refusal());
    let error = send(false).expect_err("a new refusal is still an error");
    assert_eq!(error, pool::spend_error(refusal()));
    assert_eq!(lib.unresolved.lock().unwrap().clone(), old_unresolved);
    assert_eq!(lib.reserved.lock().unwrap().clone(), old_reserved);

    // The stored transitions cannot be read: may still go through.
    *lib.after_failure.lock().unwrap() = AfterFailure::StoredUnreadable;
    lib.fail_with(failures().into_iter().next().unwrap());
    match send(true) {
        Err(ShieldedError::Platform(PlatformError::BroadcastUnknown { artifact })) => {
            assert_eq!(artifact, "shielded withdraw")
        }
        other => panic!("not broadcast_unknown: {other:?}"),
    }
}

#[path = "shielded_dispatch_tests.rs"]
mod dispatch_tests;

#[path = "shield_drain_tests.rs"]
mod drain_tests;

#[path = "shield_drain_lib_tests.rs"]
mod drain_lib_tests;

#[path = "core_max_tests.rs"]
mod core_max_tests;

#[path = "shielded_paid_from_core_tests.rs"]
mod paid_from_core_tests;

#[path = "core_max_lib_tests.rs"]
pub(crate) mod core_max_lib_tests;

#[path = "coin_choice_tests.rs"]
mod coin_choice_tests;

#[path = "shielded_store_drain_tests.rs"]
mod store_drain_tests;

/// Issue 283: after a restore or a restart the scan's undated spend of a
/// round trip's notes shows as the shield and the withdrawal the Core legs
/// paid, dated by them, each naming its Core transaction. The amounts are
/// the testnet round trip's, to the credit, at Platform's fees now.
#[test]
fn history_rebuilds_a_rescanned_round_trip_from_its_core_legs() {
    let fx = Fixture::new(0);
    let (lock, added, withdrawn, unlocked) = (
        20_000_000_000,
        19_835_860_000,
        19_609_380_000,
        19_609_190_000,
    );
    let mut shielded = ShieldedNote {
        is_spent: true,
        note_data: vec![0; 115],
        ..note(1, added)
    };
    shielded.note_data[51..83].copy_from_slice(&[7; 32]);
    let mut change = ShieldedNote {
        note_data: vec![0; 115],
        ..note(2, 0)
    };
    change.note_data[51..83].copy_from_slice(&shielded.nullifier);
    let to = core_address(5).script_pubkey().to_bytes();
    let (lock_tx, unlock_tx) = (
        Txid::from_byte_array([1; 32]),
        Txid::from_byte_array([2; 32]),
    );
    let legs = CoreLegs {
        shields: vec![CoreLeg {
            txid: lock_tx,
            credits: lock,
            at: 1_796_361_900,
            script: Vec::new(),
        }],
        unlocks: vec![CoreLeg {
            txid: unlock_tx,
            credits: unlocked,
            at: 1_796_362_020,
            script: to,
        }],
    };
    let scan = ShieldedActivityEntry {
        note_cmxs: vec![shielded.cmx, change.cmx],
        spent_nullifiers: vec![shielded.nullifier],
        min_note_position: Some(1),
        ..entry(Kind::ShieldedSpend, 0, Status::Confirmed)
    };
    let history = |legs: CoreLegs| {
        let lib = Arc::new(FakeShielded {
            activity: vec![scan.clone()],
            all_notes: Mutex::new(Some(vec![shielded.clone(), change.clone()])),
            legs,
            ..FakeShielded::default()
        });
        run(&fx, &lib, |_, lib| async move {
            pool::history(&*lib, 0, 500).await.unwrap()
        })
    };
    let shown = history(legs);
    let rows: Vec<_> = (shown.iter())
        .map(|a| (a.kind, a.credits, a.created_at, a.core_txid.clone()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                ShieldedActivityKind::Withdrawal,
                withdrawn,
                Some(1_796_362_020),
                Some(unlock_tx.to_string())
            ),
            (
                ShieldedActivityKind::ShieldFromCore,
                added,
                Some(1_796_361_900),
                Some(lock_tx.to_string())
            ),
        ]
    );
    assert_eq!(shown[0].counterparty, Some(core_address(5).to_string()));
    assert_eq!(shown[0].fee_credits, Some(added - withdrawn));
    // With no leg the scan's row shows as before.
    let before = history(CoreLegs::default());
    assert_eq!(
        (before.len(), before[0].kind, before[0].core_txid.as_deref()),
        (1, ShieldedActivityKind::Spend, None)
    );
}

/// #1877: a spend waits for a pass in flight; while a confirmed move's
/// background refresh is asked for, it waits past the usual 60 s for that
/// pass instead of being refused, and without one it is still refused.
#[test]
fn a_spend_waits_out_a_moves_background_refresh_instead_of_refusing() {
    let fx = Fixture::new(0);
    let s = Arc::clone(&fx.s);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    rt.block_on(async move {
        let pass = s.platform.shielded_spends.read().await;
        let refused = pool::hold_passes(&s).await.map(drop);
        assert_eq!(refused.unwrap_err().code(), "platform.unavailable");

        let ask = s.platform.shielded_refreshes.ask();
        let started = tokio::time::Instant::now();
        let release = async {
            tokio::time::sleep(Duration::from_secs(120)).await;
            drop(pass);
        };
        let (held, ()) = tokio::join!(pool::hold_passes(&s), release);
        assert!(held.is_ok(), "the spend waited out the refresh's pass");
        assert!(started.elapsed() >= Duration::from_secs(120));
        drop(held);
        s.platform.shielded_refreshes.end(ask);
    });
}

/// #2295's rig: a real enforcing [`TrustProvider`] whose SPV verifies only
/// the quorums a test names (quorum `n` is `[n; 32]`, its key `[n; 48]`),
/// with a 20 ms poll so a parked wait polls SPV often, and its full 120 s
/// wait.
struct QuorumRig {
    trust: Arc<super::trust::TrustProvider>,
    spv: Arc<RigSpv>,
    _provenance: Arc<super::provenance::Provenance>,
    _dir: tempfile::TempDir,
}

#[derive(Default)]
struct RigSpv {
    verified: Mutex<HashSet<u8>>,
    lookups: std::sync::atomic::AtomicUsize,
    looked_up: tokio::sync::Notify,
}

impl super::trust::SpvQuorums for RigSpv {
    fn lookup(
        &self,
        _: u32,
        quorum_hash: [u8; 32],
        _: u32,
    ) -> super::trust::BoxFuture<super::trust::SpvAnswer> {
        let n = quorum_hash[0];
        let answer = if self.verified.lock().unwrap().contains(&n) {
            super::trust::SpvAnswer::Verified([n; 48])
        } else {
            super::trust::SpvAnswer::Unanswered
        };
        self.lookups.fetch_add(1, Ordering::SeqCst);
        self.looked_up.notify_waiters();
        Box::pin(async move { answer })
    }
}

impl RigSpv {
    fn verify(&self, quorum: u8) {
        self.verified.lock().unwrap().insert(quorum);
    }

    fn lookups(&self) -> usize {
        self.lookups.load(Ordering::SeqCst)
    }

    /// Until SPV has answered `n` more lookups than `from`: a wait parked
    /// for a quorum polls it again every 20 ms, and a wait that ended does
    /// not.
    async fn lookups_past(&self, from: usize, n: usize) {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let looked_up = self.looked_up.notified();
                tokio::pin!(looked_up);
                looked_up.as_mut().enable();
                if self.lookups() >= from + n {
                    return;
                }
                looked_up.await;
            }
        })
        .await
        .expect("SPV was asked again: the quorum wait went on");
    }
}

impl QuorumRig {
    fn new() -> Self {
        struct NoTrusted;
        impl super::trust::TrustedQuorums for NoTrusted {
            fn quorum_key(
                &self,
                _: u32,
                _: [u8; 32],
                _: u32,
            ) -> Result<[u8; 48], dash_sdk::error::ContextProviderError> {
                Err(dash_sdk::error::ContextProviderError::Generic(
                    "no trusted service".into(),
                ))
            }
        }
        struct Quiet;
        impl crate::EventSink for Quiet {
            fn emit(&self, _: crate::EngineEvent) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let appdb = Arc::new(dw_appdb::AppDb::open(&dir.path().join("app.sqlite")).unwrap());
        let provenance = Arc::new(super::provenance::Provenance::open(appdb));
        let trust = Arc::new(
            super::trust::TrustProvider::new(
                super::trust::TrustMode::Enforcing,
                Arc::new(NoTrusted),
                Arc::new(Quiet),
                DashNetwork::Regtest,
            )
            .with_waits(super::trust::UNKNOWN_QUORUM_WAIT, Duration::from_millis(20)),
        );
        let spv = Arc::new(RigSpv::default());
        trust.attach(Arc::clone(&spv) as _, &provenance);
        trust.note_spv_running(true);
        Self {
            trust,
            spv,
            _provenance: provenance,
            _dir: dir,
        }
    }

    /// A proof's lookup of quorum `n`, as the library's pass makes one.
    fn lookup(
        trust: &super::trust::TrustProvider,
        n: u8,
    ) -> Result<[u8; 48], dash_sdk::error::ContextProviderError> {
        // LLMQ_TEST_PLATFORM: regtest's Platform quorum type.
        trust.quorum_public_key(106, [n; 32], 1_000)
    }
}

/// Runs `probe` inside the next pass's preemptible scope at `phase`, where
/// its proofs' quorum lookups run.
fn probe_pass(
    s: &NetworkSession,
    phase: pool::PassPhase,
    probe: impl Future<Output = ()> + Send + 'static,
) {
    (s.platform.pass_probes.lock().unwrap()).push_back((phase, Box::new(move || Box::pin(probe))));
}

/// A regtest session with one bound wallet and the shielded store open, so
/// [`pool::guarded_pass`] runs the engine's whole pass.
fn pass_fixture() -> (super::topup_tests::Fixture, Arc<crate::session::Manager>) {
    ready_for_passes(super::topup_tests::fixture(true))
}

fn ready_for_passes(
    f: super::topup_tests::Fixture,
) -> (super::topup_tests::Fixture, Arc<crate::session::Manager>) {
    let manager = f.session.manager().unwrap();
    let (s, m) = (Arc::clone(&f.session), Arc::clone(&manager));
    f.engine.block_on(async move {
        m.configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        pool::coordinator(&s, &m, None).await.unwrap();
    });
    (f, manager)
}

async fn until_spends_wait(s: &NetworkSession, n: usize) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while pool::spends_waiting(s) < n {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the spend or quote waits for the passes");
}

/// The time a spend gets to take a pass's turn: a parked wait lasts 120 s.
const TAKES_THE_TURN: Duration = Duration::from_secs(30);

/// #2295: a spend that waits for a background pass parked on a quorum SPV
/// has not verified ends that wait at once (`Config`: the SDK neither
/// retries nor bans for it, and no quorum is marked failed closed) and
/// takes the lock, in either of the pass's phases. The next pass runs its
/// waits out though a spend waits (fairness), and verifies the quorum once
/// SPV does. The one after that is preemptible again: a wait it starts
/// while a spend already waits ends at once, and a verified key it looks
/// up before that is served.
#[test]
fn a_spend_takes_the_turn_of_a_background_pass_parked_in_a_quorum_wait() {
    use dash_sdk::error::ContextProviderError;
    let (f, m) = pass_fixture();
    let rig = QuorumRig::new();
    let (s, trust, spv) = (Arc::clone(&f.session), rig.trust.clone(), rig.spv.clone());
    f.engine.block_on(async move {
        // 1. Parked when the spend comes, at the orphaned anchors' read.
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let t = Arc::clone(&trust);
        probe_pass(&s, pool::PassPhase::Anchors, async move {
            let _ = looked_up.send(QuorumRig::lookup(&t, 1));
        });
        let from = spv.lookups();
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        spv.lookups_past(from, 2).await;
        let held = tokio::time::timeout(TAKES_THE_TURN, pool::hold_passes(&s))
            .await
            .expect("the spend took the parked pass's turn")
            .unwrap();
        let refused = lookup.await.unwrap();
        assert!(
            matches!(&refused, Err(ContextProviderError::Config(_))),
            "{refused:?}"
        );
        drop(held);
        assert!(pass.await.unwrap());

        // 2. Owed a full pass: its wait goes on while a spend waits, and
        //    ends verified once SPV verifies.
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let t = Arc::clone(&trust);
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let _ = looked_up.send(QuorumRig::lookup(&t, 1));
        });
        let from = spv.lookups();
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        spv.lookups_past(from, 2).await;
        let spend = tokio::spawn({
            let s = Arc::clone(&s);
            async move { pool::hold_passes(&s).await.map(drop) }
        });
        until_spends_wait(&s, 1).await;
        spv.lookups_past(spv.lookups(), 3).await;
        assert!(!spend.is_finished(), "the owed pass still runs");
        spv.verify(1);
        assert_eq!(lookup.await.unwrap().unwrap(), [1; 48]);
        tokio::time::timeout(TAKES_THE_TURN, spend)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(pass.await.unwrap());

        // 3. Preemptible again. A verified key is served while a spend
        //    waits; a wait that starts then ends at once.
        spv.verify(3);
        let (inside, in_pass) = tokio::sync::oneshot::channel();
        let (go, gone) = tokio::sync::oneshot::channel::<()>();
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let t = Arc::clone(&trust);
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let _ = inside.send(());
            let _ = gone.await;
            let verified = QuorumRig::lookup(&t, 3);
            let _ = looked_up.send((verified, QuorumRig::lookup(&t, 4)));
        });
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_pass.await.unwrap();
        let spend = tokio::spawn({
            let s = Arc::clone(&s);
            async move { pool::hold_passes(&s).await.map(drop) }
        });
        until_spends_wait(&s, 1).await;
        go.send(()).unwrap();
        let (verified, refused) = tokio::time::timeout(TAKES_THE_TURN, lookup)
            .await
            .expect("the wait that started while the spend waited ended")
            .unwrap();
        assert_eq!(verified.unwrap(), [3; 48]);
        assert!(
            matches!(&refused, Err(ContextProviderError::Config(_))),
            "{refused:?}"
        );
        tokio::time::timeout(TAKES_THE_TURN, spend)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(pass.await.unwrap());
    });
}

/// #2295: a spend never cuts a lookup that is not parked. A pass whose
/// quorums SPV has verified is served every key, also after a spend starts
/// waiting, and the spend takes the lock after that pass ends.
#[test]
fn a_waiting_spend_does_not_cut_a_pass_whose_quorums_are_verified() {
    let (f, m) = pass_fixture();
    let rig = QuorumRig::new();
    let (s, trust, spv) = (Arc::clone(&f.session), rig.trust.clone(), rig.spv.clone());
    f.engine.block_on(async move {
        spv.verify(1);
        spv.verify(2);
        let (inside, in_pass) = tokio::sync::oneshot::channel();
        let (go, gone) = tokio::sync::oneshot::channel::<()>();
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let (t, e) = (Arc::clone(&trust), Arc::clone(&ended));
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let first = QuorumRig::lookup(&t, 1);
            let _ = inside.send(());
            let _ = gone.await;
            let keys = [first, QuorumRig::lookup(&t, 1), QuorumRig::lookup(&t, 2)];
            e.store(true, Ordering::SeqCst);
            let _ = looked_up.send(keys);
        });
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_pass.await.unwrap();
        let spend = tokio::spawn({
            let (s, ended) = (Arc::clone(&s), Arc::clone(&ended));
            async move {
                let held = pool::hold_passes(&s).await.map(drop);
                (held, ended.load(Ordering::SeqCst))
            }
        });
        until_spends_wait(&s, 1).await;
        go.send(()).unwrap();
        let keys = lookup.await.unwrap();
        let keys: Vec<_> = keys.into_iter().map(Result::unwrap).collect();
        assert_eq!(keys, [[1; 48], [1; 48], [2; 48]]);
        let (held, after_the_pass) = tokio::time::timeout(TAKES_THE_TURN, spend)
            .await
            .unwrap()
            .unwrap();
        held.unwrap();
        assert!(after_the_pass, "the spend took the lock after the pass");
        assert!(pass.await.unwrap());
    });
}

/// #2295 point 4: a pass with a stored spend to redrive is never cut, so a
/// redrive's broadcast result is never cut: a spend waiting for it waits
/// out its quorum wait, which ends verified once SPV verifies.
#[test]
fn a_waiting_spend_does_not_cut_a_pass_with_a_redrive_to_send() {
    use platform_wallet::wallet::shielded::store::PendingRedrive;
    use platform_wallet::wallet::shielded::{ShieldedStore, SubwalletId};
    let (f, m) = pass_fixture();
    let rig = QuorumRig::new();
    let (s, trust, spv, wallet) = (
        Arc::clone(&f.session),
        rig.trust.clone(),
        rig.spv.clone(),
        f.wallet,
    );
    f.engine.block_on(async move {
        let coordinator = m.shielded_coordinator().await.unwrap();
        let sub = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        (coordinator.store().write().await)
            .arm_redrive(
                sub,
                PendingRedrive {
                    spend_context: None,
                    activity_id: [0xb1; 32],
                    anchor: [0xb2; 32],
                    nullifiers: vec![[0xb3; 32]],
                    st_bytes: b"a stored spend".to_vec(),
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                    anchor_height: Some(1_000),
                },
            )
            .unwrap();
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let t = Arc::clone(&trust);
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let _ = looked_up.send(QuorumRig::lookup(&t, 1));
        });
        let from = spv.lookups();
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        spv.lookups_past(from, 2).await;
        let spend = tokio::spawn({
            let s = Arc::clone(&s);
            async move { pool::hold_passes(&s).await.map(drop) }
        });
        until_spends_wait(&s, 1).await;
        spv.lookups_past(spv.lookups(), 3).await;
        assert!(!spend.is_finished(), "the redrive's pass still runs");
        spv.verify(1);
        assert_eq!(lookup.await.unwrap().unwrap(), [1; 48]);
        tokio::time::timeout(TAKES_THE_TURN, spend)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(pass.await.unwrap());
    });
}

/// A move's quote (Shielded → Dash wallet) and Max read the notes, which a
/// background pass holds through its scan, also while one of its proofs
/// waits up to 120 s for a quorum SPV has not verified. The quote takes the
/// parked pass's turn as a spend does: it answers at once, and the wait ends
/// `Config`.
#[test]
fn a_move_quote_takes_the_turn_of_a_pass_parked_in_a_quorum_wait() {
    use dash_sdk::error::ContextProviderError;
    use platform_wallet::wallet::shielded::{ShieldedStore, SubwalletId};
    const NOTE: u64 = 100_000_000_000;
    let (f, m) = pass_fixture();
    let rig = QuorumRig::new();
    let (s, trust, spv, wallet) = (
        Arc::clone(&f.session),
        rig.trust.clone(),
        rig.spv.clone(),
        f.wallet,
    );
    assert!(bound_address(&f.engine, &s, wallet).0.is_bound());
    let version = PlatformVersion::latest().protocol_version;
    *s.platform.protocol.test_fetch.lock().unwrap() = Some(Arc::new(move || Ok(version)));
    f.engine.block_on(async move {
        let coordinator = m.shielded_coordinator().await.unwrap();
        {
            let sub = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
            let mut store = coordinator.store().write().await;
            let note = ShieldedNote {
                position: 0,
                cmx: [1; 32],
                nullifier: [2; 32],
                block_height: 1,
                is_spent: false,
                value: NOTE,
                note_data: Vec::new(),
            };
            store.save_note(sub, &note).unwrap();
            store.set_last_synced_note_index(sub, 1).unwrap();
        }
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let (t, scan) = (Arc::clone(&trust), Arc::clone(&coordinator));
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let _scanning = scan.store().write().await;
            let _ = looked_up.send(QuorumRig::lookup(&t, 1));
        });
        let from = spv.lookups();
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        spv.lookups_past(from, 2).await;
        let dp = s.dashpay(wallet);
        let quote = tokio::time::timeout(
            TAKES_THE_TURN,
            dp.shielded_move_quote(super::ShieldedMoveTo::Core, NOTE / 10),
        )
        .await
        .expect("the quote took the parked pass's turn")
        .unwrap();
        assert_eq!(quote.credits, NOTE / 10);
        let refused = lookup.await.unwrap();
        assert!(
            matches!(&refused, Err(ContextProviderError::Config(_))),
            "{refused:?}"
        );
        assert!(pass.await.unwrap());
    });
}

/// The library's scan holds the note store from its start to its end, also
/// while a node it reads from does not answer (on testnet a quote waited
/// 86 s behind one). A move's quote stops a background pass's scan, as
/// upstream's stop does, and answers at once. A scan stopped before its
/// first batch owes no full pass, so the next quote stops the next stalled
/// scan too; one that had committed a batch owes one.
#[test]
fn a_move_quote_stops_a_background_scan_that_holds_the_note_store() {
    use platform_wallet::wallet::shielded::{ShieldedStore, SubwalletId};
    const NOTE: u64 = 100_000_000_000;
    let (f, m) = pass_fixture();
    let (s, wallet) = (Arc::clone(&f.session), f.wallet);
    assert!(bound_address(&f.engine, &s, wallet).0.is_bound());
    let version = PlatformVersion::latest().protocol_version;
    *s.platform.protocol.test_fetch.lock().unwrap() = Some(Arc::new(move || Ok(version)));
    f.engine.block_on(async move {
        let coordinator = m.shielded_coordinator().await.unwrap();
        {
            let sub = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
            let mut store = coordinator.store().write().await;
            let note = ShieldedNote {
                position: 0,
                cmx: [1; 32],
                nullifier: [2; 32],
                block_height: 1,
                is_spent: false,
                value: NOTE,
                note_data: Vec::new(),
            };
            store.save_note(sub, &note).unwrap();
            store.set_last_synced_note_index(sub, 1).unwrap();
        }
        let (scanning, in_scan) = tokio::sync::oneshot::channel();
        let (scan, stopped) = (Arc::clone(&coordinator), Arc::clone(&s));
        *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let _scanning = scan.store().write().await;
                let _ = scanning.send(());
                stopped.platform.scan_stopped.notified().await;
            })
        }));
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_scan.await.unwrap();
        let dp = s.dashpay(wallet);
        let quote = tokio::time::timeout(
            TAKES_THE_TURN,
            dp.shielded_move_quote(super::ShieldedMoveTo::Core, NOTE / 10),
        )
        .await
        .expect("the quote stopped the scan")
        .unwrap();
        assert_eq!(quote.credits, NOTE / 10);
        assert!(pass.await.unwrap());

        let (scanning, in_scan) = tokio::sync::oneshot::channel();
        let (scan, stopped) = (Arc::clone(&coordinator), Arc::clone(&s));
        *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let _scanning = scan.store().write().await;
                let _ = scanning.send(());
                stopped.platform.scan_stopped.notified().await;
            })
        }));
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_scan.await.unwrap();
        assert_eq!(pool::preemptible_passes(&s), 1, "a stopped scan owes none");
        let quote = tokio::time::timeout(
            TAKES_THE_TURN,
            dp.shielded_move_quote(super::ShieldedMoveTo::Core, NOTE / 10),
        )
        .await
        .expect("the next quote stopped the next scan")
        .unwrap();
        assert_eq!(quote.credits, NOTE / 10);
        assert!(pass.await.unwrap());

        let (scanning, in_scan) = tokio::sync::oneshot::channel();
        let (scan, stopped) = (Arc::clone(&coordinator), Arc::clone(&s));
        *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let _scanning = scan.store().write().await;
                stopped.hub.note_shielded_batch();
                let _ = scanning.send(());
                stopped.platform.scan_stopped.notified().await;
            })
        }));
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_scan.await.unwrap();
        let quote = tokio::time::timeout(
            TAKES_THE_TURN,
            dp.shielded_move_quote(super::ShieldedMoveTo::Core, NOTE / 10),
        )
        .await
        .expect("the quote stopped a scan that had made progress")
        .unwrap();
        assert_eq!(quote.credits, NOTE / 10);
        assert!(pass.await.unwrap());

        let (scanning, in_scan) = tokio::sync::oneshot::channel();
        let (go, gone) = tokio::sync::oneshot::channel::<()>();
        *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let _ = scanning.send(());
                let _ = gone.await;
            })
        }));
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_scan.await.unwrap();
        assert_eq!(
            pool::preemptible_passes(&s),
            0,
            "a stopped scan that had made progress owes a full pass"
        );
        go.send(()).unwrap();
        assert!(pass.await.unwrap());

        let (scanning, in_scan) = tokio::sync::oneshot::channel();
        let (go, gone) = tokio::sync::oneshot::channel::<()>();
        let (ended, how) = tokio::sync::oneshot::channel();
        let (scan, stopped) = (Arc::clone(&coordinator), Arc::clone(&s));
        *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let _scanning = scan.store().write().await;
                let _ = scanning.send(());
                let was_stopped = tokio::select! {
                    biased;
                    () = stopped.platform.scan_stopped.notified() => true,
                    _ = gone => false,
                };
                let _ = ended.send(was_stopped);
            })
        }));
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        in_scan.await.unwrap();
        assert_eq!(pool::preemptible_passes(&s), 1);
        let most = tokio::spawn({
            let dp = s.dashpay(wallet);
            async move { dp.shielded_most(super::ShieldedSpendKind::Core).await }
        });
        let waited = tokio::time::timeout(Duration::from_millis(200), async {
            while !most.is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(waited.is_err(), "Max waits for the scan");
        assert_eq!(pool::spends_waiting(&s), 0, "Max asks for no turn");
        go.send(()).unwrap();
        assert!(!how.await.unwrap(), "Max stopped no scan");
        assert!(pass.await.unwrap());
        most.await.unwrap().unwrap();
    });
}

/// How long the stand-ins' scans may read nothing, in the tests of a read
/// that waits for the note store.
const STALLS: Duration = Duration::from_millis(400);

/// [`pass_fixture`] with a note in the account, and [`STALLS`].
fn note_fixture(value: u64) -> (super::topup_tests::Fixture, Arc<crate::session::Manager>) {
    note_in(super::topup_tests::fixture(true), value)
}

fn note_in(
    f: super::topup_tests::Fixture,
    value: u64,
) -> (super::topup_tests::Fixture, Arc<crate::session::Manager>) {
    use platform_wallet::wallet::shielded::{ShieldedStore, SubwalletId};
    let (f, m) = ready_for_passes(f);
    let (s, wallet) = (Arc::clone(&f.session), f.wallet);
    assert!(bound_address(&f.engine, &s, wallet).0.is_bound());
    let version = PlatformVersion::latest().protocol_version;
    *s.platform.protocol.test_fetch.lock().unwrap() = Some(Arc::new(move || Ok(version)));
    *s.platform.scan_stalls.lock().unwrap() = Some(STALLS);
    let manager = Arc::clone(&m);
    f.engine.block_on(async move {
        let coordinator = manager.shielded_coordinator().await.unwrap();
        let sub = SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT);
        let mut store = coordinator.store().write().await;
        let note = ShieldedNote {
            position: 0,
            cmx: [1; 32],
            nullifier: [2; 32],
            block_height: 1,
            is_spent: false,
            value,
            note_data: Vec::new(),
        };
        store.save_note(sub, &note).unwrap();
        store.set_last_synced_note_index(sub, 1).unwrap();
        drop(store);
        let status = s.dashpay(wallet).shielded_status().await.unwrap();
        assert!(status.ready, "looked through before");
    });
    (f, m)
}

/// A pass whose scan holds the note store while `scan` runs, in its scope;
/// returns once the scan holds it.
async fn pass_that_holds_the_store(
    s: &Arc<NetworkSession>,
    m: &Arc<crate::session::Manager>,
    scan: impl Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<bool> {
    let coordinator = m.shielded_coordinator().await.unwrap();
    let (scanning, in_scan) = tokio::sync::oneshot::channel();
    *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            let _held = coordinator.store().write().await;
            let _ = scanning.send(());
            scan.await;
        })
    }));
    let pass = tokio::spawn({
        let (s, m) = (Arc::clone(s), Arc::clone(m));
        async move { pool::guarded_pass(&s, &m, false).await }
    });
    in_scan.await.unwrap();
    pass
}

/// A scan that is held until the pass stops it.
fn until_stopped(s: &Arc<NetworkSession>) -> impl Future<Output = ()> + Send + 'static + use<> {
    let s = Arc::clone(s);
    async move { s.platform.scan_stopped.notified().await }
}

/// The balance is read from the note store, which a pass's scan holds to its
/// end. Behind a node that does not answer, or a quorum SPV has not verified,
/// that took minutes, and every screen that waits for the balance with it. The
/// status after the cut is the one from before the scan, and says that it is
/// not up to date. A watch-only wallet, which has no Shielded account, changes
/// nothing, whether it was opened before this one or after.
#[test]
fn a_balance_read_ends_a_scan_that_reads_nothing() {
    const NOTE: u64 = 100_000_000_000;
    use super::topup_tests::{fixture_after, options};
    let watch_only = |engine: &crate::Engine, session: &Arc<NetworkSession>| {
        let options = crate::WatchOnlyOptions::default();
        (engine.block_on(session.import_watch_only(watch_only_xpub(), options))).unwrap();
    };
    for (parked_on_a_quorum, beside) in [
        (false, "nothing"),
        (true, "nothing"),
        (false, "one before"),
        (false, "one after"),
    ] {
        let dir = dw_testutil::private_tempdir();
        let f = fixture_after(dir, true, options(), |engine, session| {
            if beside == "one before" {
                watch_only(engine, session);
            }
        });
        let (f, m) = note_in(f, NOTE);
        if beside == "one after" {
            watch_only(&f.engine, &f.session);
        }
        let rig = QuorumRig::new();
        let (s, wallet, trust) = (Arc::clone(&f.session), f.wallet, Arc::clone(&rig.trust));
        f.engine.block_on(async move {
            let dp = s.dashpay(wallet);
            let before = dp.shielded_status().await.unwrap();
            assert!(!before.syncing);
            let looked = || async { dp.shielded_sync_info().await.unwrap().looked_before };
            assert_eq!(looked().await, Some(false));
            let stopped = until_stopped(&s);
            let pass = pass_that_holds_the_store(&s, &m, async move {
                if parked_on_a_quorum {
                    let waited = QuorumRig::lookup(&trust, 1);
                    assert!(waited.is_err(), "{waited:?}");
                } else {
                    stopped.await;
                }
            })
            .await;
            let status = tokio::time::timeout(TAKES_THE_TURN, dp.shielded_status())
                .await
                .expect("the balance was read")
                .unwrap();
            assert_eq!((status.ready, status.balance), (true, NOTE));
            assert_eq!(status.last_sync_at, before.last_sync_at);
            assert!(pass.await.unwrap());
            assert_eq!(
                looked().await,
                Some(false),
                "a scan that was ended is no look"
            );
            if !parked_on_a_quorum {
                let info = dp.shielded_sync_info().await.unwrap();
                let status = dp.shielded_status().await.unwrap();
                assert!(status.syncing && info.syncing, "it is not up to date");
            }
        });
    }
}

/// A scan that was stopped leaves the account behind, whether a read, a
/// payment's quote or the close stopped it, and also where it had a result by
/// then. Only a scan that ends by itself ends that, or an idle check.
#[test]
fn a_scan_that_was_stopped_never_counts_as_ended() {
    const NOTE: u64 = 100_000_000_000;
    for by in ["a read", "a quote", "the close"] {
        let (f, m) = note_fixture(NOTE);
        let (s, wallet) = (Arc::clone(&f.session), f.wallet);
        f.engine.block_on(async move {
            let dp = s.dashpay(wallet);
            let behind = || s.platform.shielded_behind.load(Ordering::SeqCst);
            assert!(!behind());
            let pass = pass_that_holds_the_store(&s, &m, until_stopped(&s)).await;
            let stops = async {
                match by {
                    "a read" => assert!(dp.shielded_status().await.unwrap().ready),
                    "a quote" => {
                        let quote = dp.shielded_move_quote(super::ShieldedMoveTo::Core, NOTE / 10);
                        assert_eq!(quote.await.unwrap().credits, NOTE / 10);
                    }
                    _ => pool::end_scans_at_close(&s),
                }
            };
            (tokio::time::timeout(TAKES_THE_TURN, stops).await).expect(by);
            pass.await.unwrap();
            assert!(behind(), "{by}");
            pool::a_pass_ends(&s, true);
            assert!(behind(), "{by}: stopped with a result");
            pool::a_pass_ends(&s, false);
            assert!(!behind(), "{by}: one that ended by itself");
        });
    }
}

/// Several reads that wait for one scan end it once, and the next scan runs to
/// its end though a read waits for it all the while and it reads nothing for
/// just as long: reads every few seconds never keep the sync from ending, nor
/// does a lock between the two. Once one has, a later scan that stalls ends for
/// a read again.
#[test]
fn reads_end_one_scan_once_and_the_next_runs_its_course() {
    const NOTE: u64 = 100_000_000_000;
    let (f, m) = note_fixture(NOTE);
    let (s, wallet) = (Arc::clone(&f.session), f.wallet);
    f.engine.block_on(async move {
        let dp = s.dashpay(wallet);
        let reads = |n: usize| {
            (0..n)
                .map(|_| {
                    let dp = s.dashpay(wallet);
                    tokio::spawn(async move { dp.shielded_status().await.unwrap().balance })
                })
                .collect::<Vec<_>>()
        };
        for _ in 0..2 {
            let pass = pass_that_holds_the_store(&s, &m, until_stopped(&s)).await;
            for read in reads(5) {
                let read = tokio::time::timeout(TAKES_THE_TURN, read).await;
                assert_eq!(read.expect("the balance was read").unwrap(), NOTE);
            }
            assert!(pass.await.unwrap());
            // A lock in between, as on the way back to the app, changes nothing.
            s.lock_vault().await.unwrap();

            let (ended, how) = tokio::sync::oneshot::channel();
            let scan = Arc::clone(&s);
            let pass = pass_that_holds_the_store(&s, &m, async move {
                let whole = tokio::select! {
                    biased;
                    () = scan.platform.scan_stopped.notified() => false,
                    () = tokio::time::sleep(STALLS * 4) => true,
                };
                let _ = ended.send(whole);
            })
            .await;
            let waiting = reads(5);
            assert!(how.await.unwrap(), "the scan after a cut was cut too");
            for read in waiting {
                assert_eq!(read.await.unwrap(), NOTE);
            }
            assert!(pass.await.unwrap());
            assert!(pool::set_cut_for_a_read(&s, false));
        }
        drop(dp);
    });
}

/// A scan that gets on is waited for, however long it takes: each batch gives
/// it its time again.
#[test]
fn a_balance_read_waits_out_a_scan_that_gets_on() {
    const NOTE: u64 = 100_000_000_000;
    let (f, m) = note_fixture(NOTE);
    let (s, wallet) = (Arc::clone(&f.session), f.wallet);
    f.engine.block_on(async move {
        let (ended, how) = tokio::sync::oneshot::channel();
        let scan = Arc::clone(&s);
        let pass = pass_that_holds_the_store(&s, &m, async move {
            let batches = async {
                for _ in 0..12 {
                    tokio::time::sleep(STALLS / 4).await;
                    scan.hub.note_shielded_batch();
                }
            };
            let whole = tokio::select! {
                biased;
                () = scan.platform.scan_stopped.notified() => false,
                () = batches => true,
            };
            let _ = ended.send(whole);
        })
        .await;
        let status = tokio::time::timeout(TAKES_THE_TURN, s.dashpay(wallet).shielded_status())
            .await
            .expect("the balance was read")
            .unwrap();
        assert!(how.await.unwrap(), "the scan was cut");
        assert_eq!((status.ready, status.balance), (true, NOTE));
        assert!(pass.await.unwrap());
    });
}

/// The journal's open record of a payment whose result is not known.
fn unknown_payment(engine: &crate::Engine, session: &Arc<NetworkSession>, wallet: crate::WalletId) {
    let payment = NewShieldedArtifact {
        source_account: 0,
        activity: [0x71; 32],
        origin: ArtifactOrigin::Dispatched,
        st_hash: Some([0x72; 32]),
        kind: Some(ArtifactKind::Transfer),
        anchor: Some([0x73; 32]),
        identity_id: None,
        selected: vec![[0x74; 32]],
        published: vec![[0x74; 32]],
    };
    engine
        .block_on(session.leases.record_shielded_artifact(wallet, payment))
        .unwrap();
}

/// A pass that may settle a payment is never cut for a read, as no close cuts
/// it: one of a payment whose result is not known, and one the user asked for.
#[test]
fn a_balance_read_waits_out_a_scan_that_may_settle_a_payment() {
    const NOTE: u64 = 100_000_000_000;
    for forced in [false, true] {
        let (f, m) = note_fixture(NOTE);
        let (s, wallet) = (Arc::clone(&f.session), f.wallet);
        if !forced {
            unknown_payment(&f.engine, &s, wallet);
        }
        f.engine.block_on(async move {
            let coordinator = m.shielded_coordinator().await.unwrap();
            let (scanning, in_scan) = tokio::sync::oneshot::channel();
            let (ended, how) = tokio::sync::oneshot::channel();
            let scan = Arc::clone(&s);
            *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
                Box::pin(async move {
                    let _held = coordinator.store().write().await;
                    let _ = scanning.send(());
                    let whole = tokio::select! {
                        biased;
                        () = scan.platform.scan_stopped.notified() => false,
                        () = tokio::time::sleep(STALLS * 4) => true,
                    };
                    let _ = ended.send(whole);
                })
            }));
            let pass = tokio::spawn({
                let (s, m) = (Arc::clone(&s), Arc::clone(&m));
                async move { pool::guarded_pass(&s, &m, forced).await }
            });
            in_scan.await.unwrap();
            let status = tokio::time::timeout(TAKES_THE_TURN, s.dashpay(wallet).shielded_status())
                .await
                .expect("the balance was read")
                .unwrap();
            assert!(how.await.unwrap(), "forced: {forced}");
            assert!(status.ready);
            assert!(pass.await.unwrap());
        });
    }
}

/// A call that runs its own scan is not kept from it by a stall: the look a
/// payment takes before it pays someone again. Its first scan meets a node that
/// does not answer; the one after it runs.
#[test]
fn a_call_goes_on_with_a_scan_of_its_own_after_one_stalled() {
    const NOTE: u64 = 100_000_000_000;
    let (f, m) = note_fixture(NOTE);
    let (s, wallet) = (Arc::clone(&f.session), f.wallet);
    f.engine.block_on(async move {
        let coordinator = m.shielded_coordinator().await.unwrap();
        let (again, second) = tokio::sync::oneshot::channel();
        let scan = Arc::clone(&s);
        *s.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let next = Arc::clone(&scan);
                *scan.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
                    Box::pin(async move {
                        let whole = tokio::select! {
                            biased;
                            () = next.platform.scan_stopped.notified() => false,
                            () = tokio::time::sleep(STALLS * 3) => true,
                        };
                        let _ = again.send(whole);
                    })
                }));
                let _held = coordinator.store().write().await;
                scan.platform.scan_stopped.notified().await;
            })
        }));
        let looks = tokio::spawn({
            let s = Arc::clone(&s);
            async move {
                pool::on_pool(&s, wallet, move |_, lib| async move {
                    let looked = lib.sync_within(Duration::from_secs(20));
                    let (_, read) = tokio::join!(looked, lib.unspent());
                    Ok(read?.len())
                })
                .await
            }
        });
        let whole = tokio::time::timeout(TAKES_THE_TURN, second)
            .await
            .expect("the call scanned again")
            .unwrap();
        assert!(whole, "its own scan was cut");
        looks.abort();
    });
}

/// #1877 with #2295: while a confirmed move's background refresh is asked
/// for, no pass is cut. A spend waiting while the refresh's pass is parked
/// in a quorum wait waits it out, as before, and quotes only after the
/// refresh's scan ended. So does a spend waiting for a periodic pass that
/// holds the library's slot when the refresh is asked for: that pass's scan
/// is the one the refresh then waits for.
#[test]
fn a_spend_still_waits_out_a_moves_refresh_parked_in_a_quorum_wait() {
    let (f, m) = pass_fixture();
    let rig = QuorumRig::new();
    let (s, trust, spv) = (Arc::clone(&f.session), rig.trust.clone(), rig.spv.clone());
    f.engine.block_on(async move {
        let ask = s.platform.shielded_refreshes.ask();
        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let (t, e) = (Arc::clone(&trust), Arc::clone(&ended));
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let key = QuorumRig::lookup(&t, 1);
            e.store(true, Ordering::SeqCst);
            let _ = looked_up.send(key);
        });
        let from = spv.lookups();
        let refresh = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::refresh_pass(s, m, |_| true).await }
        });
        spv.lookups_past(from, 2).await;
        let spend = tokio::spawn({
            let (s, ended) = (Arc::clone(&s), Arc::clone(&ended));
            async move {
                let held = pool::hold_passes(&s).await.map(drop);
                (held, ended.load(Ordering::SeqCst))
            }
        });
        until_spends_wait(&s, 1).await;
        spv.lookups_past(spv.lookups(), 3).await;
        assert!(!spend.is_finished(), "the refresh still runs");
        spv.verify(1);
        assert_eq!(lookup.await.unwrap().unwrap(), [1; 48]);
        let (held, after_the_refresh) = tokio::time::timeout(TAKES_THE_TURN, spend)
            .await
            .unwrap()
            .unwrap();
        held.unwrap();
        assert!(
            after_the_refresh,
            "the spend quoted after the refresh's scan"
        );
        refresh.await.unwrap();
        s.platform.shielded_refreshes.end(ask);

        let (looked_up, lookup) = tokio::sync::oneshot::channel();
        let t = Arc::clone(&trust);
        probe_pass(&s, pool::PassPhase::Sync, async move {
            let _ = looked_up.send(QuorumRig::lookup(&t, 2));
        });
        let from = spv.lookups();
        let pass = tokio::spawn({
            let (s, m) = (Arc::clone(&s), Arc::clone(&m));
            async move { pool::guarded_pass(&s, &m, false).await }
        });
        spv.lookups_past(from, 2).await;
        let ask = s.platform.shielded_refreshes.ask();
        let spend = tokio::spawn({
            let s = Arc::clone(&s);
            async move { pool::hold_passes(&s).await.map(drop) }
        });
        until_spends_wait(&s, 1).await;
        spv.lookups_past(spv.lookups(), 3).await;
        assert!(!spend.is_finished(), "the periodic pass still runs");
        spv.verify(2);
        assert_eq!(lookup.await.unwrap().unwrap(), [2; 48]);
        tokio::time::timeout(TAKES_THE_TURN, spend)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(pass.await.unwrap());
        s.platform.shielded_refreshes.end(ask);
    });
}
