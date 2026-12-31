//! A Shielded payment the app sent before it ended is in Activity after the
//! restart, and settles on Platform's proof alone. A child process sends one
//! payment by each route through the engine's dispatch hook, then quits or is
//! killed, with the send unanswered or just proved; this process relaunches
//! over what it left. The library keeps its rows in memory and drops its
//! record of a spend it proved, and the relaunch's scan finds every payment
//! in one batch, which it reads as one spend under an id of none of them.

use platform_wallet::wallet::shielded::{
    DispatchedNote, ShieldedDispatch, ShieldedDispatchKind, ShieldedDispatchPayload, ShieldedNote,
    ShieldedOutgoingNote, compute_activity_id, derive_activity_from_scan_data,
};

use super::super::platform_addresses::{PlatformActivityState, TopUpIntent};
use super::super::shielded::{
    ShieldedActivity, ShieldedActivityKind as ShieldedActivityKindShown,
    ShieldedActivityStatus as Shown, ShieldedDirection as ShownDirection,
};
use super::super::shielded_tests::{core_address, payee, signed_spend};
use super::*;

const ROOT: &str = "DW_QUIT_ROUTES_ROOT";
const CUT: &str = "DW_QUIT_ROUTES_CUT";

const VALUE: u64 = 10_000_000_000;
const FEE: u64 = 20_000_000;
const HEIGHT: u64 = 9;
const PAYOUT: &str = "sh-quit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// To someone else's shielded address, with a memo.
    Send,
    /// To the wallet's Platform address, for an identity top-up.
    Platform,
    /// To a Dash address.
    Core,
    /// To a contact's Dash address.
    Contact,
}

const ROUTES: [Route; 4] = [Route::Send, Route::Platform, Route::Core, Route::Contact];

impl Route {
    fn n(self) -> u8 {
        self as u8 + 1
    }

    fn kind(self) -> ShieldedDispatchKind {
        match self {
            Self::Send => ShieldedDispatchKind::Transfer,
            Self::Platform => ShieldedDispatchKind::Unshield,
            Self::Core | Self::Contact => ShieldedDispatchKind::Withdraw,
        }
    }

    /// What `signed_spend` signs for the routes out of the pool, less the fee.
    fn amount(self) -> u64 {
        100_000_000 + u64::from(self.n()) - FEE
    }

    fn spent(self) -> [u8; 32] {
        [0x10 + self.n(); 32]
    }

    fn padding(self) -> [u8; 32] {
        [0xe0 + self.n(); 32]
    }

    fn change(self) -> [u8; 32] {
        [0x40 + self.n(); 32]
    }

    /// The nullifier of the action that made the change: for some routes the
    /// spent note's, by which the scan links the two, for the others the
    /// padding's, by which no note of the wallet's does.
    fn change_rho(self) -> [u8; 32] {
        match self {
            Self::Platform | Self::Contact => self.spent(),
            Self::Send | Self::Core => self.padding(),
        }
    }

    /// The commitment of the note a [`Route::Send`] pays.
    fn sent(self) -> Option<[u8; 32]> {
        (self == Self::Send).then_some([0x60; 32])
    }

    fn outputs(self) -> Vec<[u8; 32]> {
        std::iter::once(self.change()).chain(self.sent()).collect()
    }

    fn id(self) -> [u8; 32] {
        compute_activity_id(&self.outputs())
    }

    fn counterparty(self) -> Vec<u8> {
        match self {
            Self::Send => payee().to_raw_bytes().to_vec(),
            Self::Platform => own_platform().to_bytes(),
            Self::Core | Self::Contact => {
                let mut script = vec![0x76, 0xa9, 0x14];
                script.extend([self.n(); 20]);
                script.extend([0x88, 0xac]);
                script
            }
        }
    }

    fn row(self, status: ShieldedActivityStatus) -> ShieldedActivityEntry {
        ShieldedActivityEntry {
            id: self.id(),
            kind: match self {
                Self::Send => ShieldedActivityKind::Sent,
                Self::Platform => ShieldedActivityKind::Unshield,
                Self::Core | Self::Contact => ShieldedActivityKind::Withdrawal,
            },
            direction: ShieldedDirection::Out,
            amount: self.amount(),
            fee: Some(FEE),
            counterparty: Some(self.counterparty()),
            memo: self.sent().map(|_| {
                let mut memo = b"rent".to_vec();
                memo.resize(36, 0);
                memo
            }),
            block_height: None,
            status,
            created_at_ms: 1_797_000_000_000 + u64::from(self.n()) * 1_000,
            min_note_position: None,
            note_cmxs: self.outputs(),
            spent_nullifiers: vec![self.spent()],
        }
    }

    fn payload(self, wallet: WalletId) -> ShieldedDispatchPayload {
        let published = vec![self.spent(), self.padding()];
        let anchor = [0xa0; 32];
        let st_bytes = signed_spend(self.n(), &self.kind(), anchor, &published);
        let note = funding(self);
        ShieldedDispatchPayload {
            token_spend: None,
            kind: self.kind(),
            wallet_id: wallet.0,
            account_index: dw_vault::SHIELDED_ACCOUNT,
            activity_id: self.id(),
            st_hash: Sha256::digest(&st_bytes).into(),
            st_bytes,
            anchor,
            selected_notes: vec![DispatchedNote {
                nullifier: note.nullifier,
                cmx: note.cmx,
                value: note.value,
                position: note.position,
            }],
            published_nullifiers: published,
        }
    }
}

fn own_platform() -> dpp::address_funds::PlatformAddress {
    dpp::address_funds::PlatformAddress::P2pkh([0x51; 20])
}

/// The note `route` spends.
fn funding(route: Route) -> ShieldedNote {
    ShieldedNote {
        position: u64::from(route.n()),
        cmx: [0x20 + route.n(); 32],
        nullifier: route.spent(),
        block_height: 1,
        is_spent: false,
        value: VALUE,
        note_data: vec![0; 115],
    }
}

fn change(route: Route) -> ShieldedNote {
    let mut note_data = vec![0; 115];
    note_data[51..83].copy_from_slice(&route.change_rho());
    ShieldedNote {
        position: 20 + u64::from(route.n()),
        cmx: route.change(),
        nullifier: [0x80 + route.n(); 32],
        block_height: HEIGHT,
        is_spent: false,
        value: VALUE - route.amount() - FEE,
        note_data,
    }
}

async fn coordinator(
    s: &Arc<NetworkSession>,
) -> Arc<platform_wallet::wallet::shielded::NetworkShieldedCoordinator> {
    pool::coordinator(s, &s.manager().unwrap(), None)
        .await
        .unwrap()
}

/// What the scan finds of the payments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Landed {
    /// Neither their outputs nor the notes they took spent.
    Unspent,
    /// The notes they took spent, not their outputs.
    Nowhere,
    /// In one batch, which reads as one spend.
    Together,
    /// Each in its own batch, which reads as that payment, under its id.
    Alone,
}

/// The library's scan, which finds the funding notes and, where they
/// `landed`, every payment's outputs, then its reading of them: the library's
/// `derive_activity_from_scan_data` over the store, as its pass applies it
/// (`coordinator.rs`, `derive_activity_into_changeset`).
async fn scan(s: &Arc<NetworkSession>, wallet: WalletId, landed: Landed) {
    let coordinator = coordinator(s).await;
    let mut store = coordinator.store().write().await;
    let id = subwallet(wallet);
    let own = vec![0x99; 43];
    for route in ROUTES {
        store.save_note(id, &funding(route)).unwrap();
        let block_height = match landed {
            Landed::Unspent | Landed::Nowhere => continue,
            Landed::Together => HEIGHT,
            Landed::Alone => HEIGHT + u64::from(route.n()),
        };
        let change = ShieldedNote {
            block_height,
            ..change(route)
        };
        store.save_note(id, &change).unwrap();
        let ours = (change.cmx, own.clone(), change.value);
        let sent = (route.sent()).map(|cmx| (cmx, route.counterparty(), route.amount()));
        let memo = route.row(ShieldedActivityStatus::Pending).memo;
        for (cmx, recipient, value) in std::iter::once(ours).chain(sent) {
            let note = ShieldedOutgoingNote {
                cmx,
                recipient,
                value,
                memo: memo.clone().unwrap_or_else(|| vec![0; 36]),
                block_height,
            };
            store.record_outgoing_note(id, &note).unwrap();
        }
    }
    let spent = match landed {
        Landed::Unspent => Vec::new(),
        _ => ROUTES.map(Route::spent).to_vec(),
    };
    for nullifier in &spent {
        store.mark_spent(id, nullifier).unwrap();
    }
    store.set_last_synced_note_index(id, 40).unwrap();
    let rows = store.get_activity(id, 0, usize::MAX).unwrap();
    let existing = (rows.iter())
        .flat_map(|e| e.note_cmxs.iter().map(|c| (*c, e.id)))
        .collect();
    let derived = derive_activity_from_scan_data(
        &platform_wallet::wallet::shielded::activity::ScanDeriveInput {
            received_memos: Default::default(),
            notes: store.get_all_notes(id).unwrap(),
            outgoing: store.get_outgoing_notes(id).unwrap(),
            own_addresses: vec![own],
        },
        &existing,
    );
    for entry in derived.new_entries {
        store.save_activity(id, &entry).unwrap();
    }
    for (entry, height) in derived.confirmations {
        let row = store.get_activity_by_entry_id(id, &entry).unwrap().unwrap();
        if row.status == ShieldedActivityStatus::Pending {
            let confirmed = ShieldedActivityEntry {
                status: ShieldedActivityStatus::Confirmed,
                block_height: Some(height),
                ..row
            };
            store.save_activity(id, &confirmed).unwrap();
        }
    }
    drop(store);
    // As the persister's tap flags them in the journal.
    (s.leases)
        .note_spent_nullifiers_off_thread(wallet, spent)
        .await;
}

/// The library's record of `route`'s spend, saved before the hook is asked.
fn record_of(route: Route, payload: &ShieldedDispatchPayload) -> PendingRedrive {
    PendingRedrive {
        spend_context: None,
        activity_id: payload.activity_id,
        anchor: payload.anchor,
        nullifiers: vec![route.spent()],
        st_bytes: payload.st_bytes.clone(),
        attempts: 0,
        identity_nonce_finalized: false,
        identity_user_abandoned: false,
        anchor_height: Some(ANCHOR_HEIGHT),
    }
}

/// Sends one payment by each route as the library does: its row and its
/// record saved, then the hook asked. With `proved`, Platform's proof came
/// too (operations.rs, the success arm): the row confirmed, then its note
/// marked spent, which drops the record.
async fn send_all(s: &Arc<NetworkSession>, wallet: WalletId, proved: bool) {
    let coordinator = coordinator(s).await;
    let id = subwallet(wallet);
    let hook = pool::EngineDispatch::new(s, &coordinator);
    for route in ROUTES {
        let payload = route.payload(wallet);
        {
            let mut store = coordinator.store().write().await;
            store.save_note(id, &funding(route)).unwrap();
            store
                .save_activity(id, &route.row(ShieldedActivityStatus::Pending))
                .unwrap();
            reserve_and_record(&mut *store, id, record_of(route, &payload));
        }
        let _arm = match route {
            Route::Platform => {
                let intent = pool::UnshieldIntent {
                    to: own_platform(),
                    credits: route.amount(),
                    total: route.amount() + FEE,
                    top_up: Some(top_up()),
                    record: None,
                };
                (s.platform.unshield_intents.lock().unwrap()).insert(wallet, intent);
                None
            }
            Route::Contact => {
                let pair = ([0x71; 32].into(), [0x72; 32].into());
                let row = dw_appdb::DpContactPayoutRow {
                    reference: PAYOUT.into(),
                    identity: super::super::registration_flow::b58(&pair.0),
                    contact: super::super::registration_flow::b58(&pair.1),
                    source: "shielded".into(),
                    st_hash: None,
                    address: core_address(9).to_string(),
                    credits: route.amount(),
                    expected_duffs: 1,
                    note: None,
                    state: "pending".into(),
                    since: crate::events::unix_now(),
                };
                s.record_payout(wallet, pair, row).await.unwrap();
                Some(s.arm_payout(wallet, PAYOUT))
            }
            _ => None,
        };
        hook.dispatch(payload)
            .await
            .unwrap_or_else(|e| panic!("{route:?}: {}", e.reason));
        if proved {
            let mut store = coordinator.store().write().await;
            store
                .save_activity(id, &route.row(ShieldedActivityStatus::Confirmed))
                .unwrap();
            store.mark_spent(id, &route.spent()).unwrap();
        }
    }
}

fn top_up() -> TopUpIntent {
    TopUpIntent {
        identity: "an identity".into(),
        credits: 50_000_000,
    }
}

#[test]
#[ignore = "the child process of the tests below"]
fn sends_then_ends_child() {
    let Some(root) = std::env::var_os(ROOT) else {
        return;
    };
    let cut = std::env::var(CUT).unwrap();
    let engine = engine_at(Path::new(&root));
    let (session, wallet) = first_launch(&engine);
    std::fs::write(Path::new(&root).join("wallet"), wallet.to_string()).unwrap();
    let (s, proved) = (Arc::clone(&session), cut.contains("proved"));
    engine.block_on(async move { send_all(&s, wallet, proved).await });
    if cut.contains("quit") {
        engine.block_on(engine.shutdown()).unwrap();
    }
    std::process::exit(0);
}

struct Relaunched {
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    dir: tempfile::TempDir,
}

/// No row kept as the payments were sent, as an earlier build left them.
fn no_kept_rows(db: &rusqlite::Connection) {
    let gone = db
        .execute(
            "DELETE FROM settings_kv WHERE key LIKE 'shielded.history_row.%'",
            [],
        )
        .unwrap();
    assert_eq!(gone, ROUTES.len());
}

impl Relaunched {
    fn after(cut: &str) -> Self {
        Self::after_with(cut, |_| {})
    }

    /// Relaunches over what the child ended by `cut` left, its app.sqlite
    /// changed by `edit` first.
    fn after_with(cut: &str, edit: impl FnOnce(&rusqlite::Connection)) -> Self {
        let dir = dw_testutil::private_tempdir();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "platform::shielded_close_tests::quit_tests::sends_then_ends_child",
                "--exact",
                "--ignored",
                "--test-threads=1",
            ])
            .env(ROOT, dir.path())
            .env(CUT, cut)
            .output()
            .unwrap();
        assert!(
            child.status.success() && dir.path().join("wallet").exists(),
            "{cut}: {}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        let app = Self::open(dir);
        edit(&rusqlite::Connection::open(app.session.data_dir().join("app.sqlite")).unwrap());
        app
    }

    /// The app over `dir`, still locked, its viewing key bound from disk.
    fn open(dir: tempfile::TempDir) -> Self {
        let wallet: WalletId = (std::fs::read_to_string(dir.path().join("wallet")).unwrap())
            .parse()
            .unwrap();
        let engine = engine_at(dir.path());
        let session = open(&engine);
        Self {
            engine,
            session,
            wallet,
            dir,
        }
    }

    fn unlock(&self) {
        (self.engine)
            .block_on((self.session).vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
            .unwrap();
    }

    fn bound(self) -> Self {
        assert!(bind(&self.engine, &self.session, self.wallet));
        self
    }

    fn unlocked(self) -> Self {
        self.unlock();
        self.bound()
    }

    /// Quits and starts again.
    fn again(self) -> Self {
        let Self {
            engine,
            session,
            dir,
            ..
        } = self;
        engine.block_on(engine.shutdown()).unwrap();
        drop((session, engine));
        Self::open(dir)
    }

    fn history(&self) -> Vec<ShieldedActivity> {
        let dp = self.session.dashpay(self.wallet);
        self.engine.block_on(dp.shielded_history(0, 50)).unwrap()
    }

    fn row(&self, route: Route) -> ShieldedActivity {
        let id = hex::encode(route.id());
        let mut rows: Vec<_> = (self.history().into_iter())
            .filter(|r| r.id == id)
            .collect();
        assert_eq!(rows.len(), 1, "{route:?}");
        rows.remove(0)
    }

    /// The scan, then the engine's pass over it.
    fn pass(&self, landed: Landed) {
        let (s, wallet) = (Arc::clone(&self.session), self.wallet);
        self.engine.block_on(async move {
            // The library's own pass is offline here, so its scan runs where
            // its pass would: after the rows are kept, before they settle.
            let coordinator = coordinator(&s).await;
            assert!(pool::keep_spend_rows(&s, &coordinator, wallet).await);
            scan(&s, wallet, landed).await;
            let m = s.manager().unwrap();
            assert!(pool::guarded_pass(&s, &m, true).await);
        });
    }

    /// A periodic pass while Platform's note count is the tree's: whether it
    /// ran, not skipped as one that would find nothing.
    fn poll(&self) -> bool {
        let (s, m) = (Arc::clone(&self.session), self.session.manager().unwrap());
        let now = crate::events::unix_now();
        let appdb = s.live().unwrap().appdb;
        pool::write_rest_clock(&appdb, self.wallet, &[], (now, now), true).unwrap();
        // The library's pass is offline here, and a failed one runs again.
        s.hub.forget_shielded_failures();
        *s.platform.notes_count.lock().unwrap() = Some(Some(0));
        let runs = || (self.session.platform.passes_run).load(std::sync::atomic::Ordering::SeqCst);
        let before = runs();
        assert!((self.engine).block_on(pool::periodic_pass(s, m, |_| true)));
        runs() > before
    }

    /// How many payments are kept in app.sqlite as gone through.
    fn kept_confirmed(&self) -> usize {
        let path = self.session.data_dir().join("app.sqlite");
        (rusqlite::Connection::open(path).unwrap())
            .query_row(
                "SELECT count(*) FROM settings_kv WHERE key LIKE 'shielded.history_row.%' \
                 AND json_extract(value, '$.direction') = 1 \
                 AND json_extract(value, '$.status') = 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap() as usize
    }

    fn settled(&self, route: Route) -> ArtifactStatus {
        (self.engine)
            .block_on(
                self.session
                    .leases
                    .shielded_artifact(self.wallet, route.id()),
            )
            .unwrap()
            .unwrap()
            .status
    }

    fn move_state(&self) -> (PlatformActivityState, Option<TopUpIntent>) {
        let dp = self.session.dashpay(self.wallet);
        let rows = self.engine.block_on(dp.platform_activity()).unwrap();
        let id = format!("from-shielded-{}", hex::encode(Route::Platform.id()));
        let row = rows.into_iter().find(|r| r.id == id).unwrap();
        (row.state, row.top_up)
    }

    fn payout_state(&self) -> String {
        let wallet = self.wallet.to_string();
        let rows = (self.engine)
            .block_on(
                self.session
                    .appdb_op(move |db| db.dp_contact_payouts(&wallet)),
            )
            .unwrap();
        rows.into_iter()
            .find(|r| r.reference == PAYOUT)
            .unwrap()
            .state
    }

    fn assert_no_other(&self, when: &str) {
        let out = |r: &&ShieldedActivity| r.direction != ShownDirection::In;
        assert_eq!(
            self.history().iter().filter(out).count(),
            ROUTES.len(),
            "{when}: no other payment"
        );
    }

    fn assert_rows(&self, cut: &str, status: Shown) {
        for route in ROUTES {
            let row = self.row(route);
            let want = route.row(ShieldedActivityStatus::Pending);
            assert_eq!(
                (row.status, row.credits, row.fee_credits, row.created_at),
                (
                    status,
                    want.amount,
                    want.fee,
                    Some(want.created_at_ms / 1000)
                ),
                "{cut}: {route:?}"
            );
            assert!(row.counterparty.is_some(), "{cut}: {route:?}");
            assert_eq!(
                row.memo.as_deref(),
                want.memo.map(|_| "rent"),
                "{cut}: {route:?}"
            );
        }
        self.assert_no_other(cut);
    }
}

/// Quit or killed, with the send unanswered or just proved, on every route:
/// the payment is in Activity from the first read after the restart, pending,
/// with its recipient, amount, fee, memo and time, and reads sent once a scan
/// finds its outputs. The move to Platform, the contact's payout and the
/// journal (which holds back tips and token transfers) settle with it.
#[test]
fn every_payment_sent_before_the_app_ended_is_in_activity_and_settles() {
    for cut in ["proved quit", "proved kill", "sent quit", "sent kill"] {
        let app = Relaunched::after(cut).unlocked();
        app.assert_rows(cut, Shown::Pending);
        assert_eq!(
            app.move_state(),
            (PlatformActivityState::Pending, Some(top_up())),
            "{cut}"
        );
        assert_eq!(app.payout_state(), "pending", "{cut}");

        app.pass(Landed::Together);
        // Before anything reads Activity: another quit now loses nothing.
        assert_eq!(app.kept_confirmed(), ROUTES.len(), "{cut}");
        app.assert_rows(cut, Shown::Confirmed);
        for route in ROUTES {
            assert_eq!(
                app.settled(route),
                ArtifactStatus::Executed,
                "{cut}: {route:?}"
            );
        }
        assert_eq!(
            app.move_state(),
            (PlatformActivityState::Done, Some(top_up())),
            "{cut}"
        );
        assert_eq!(app.payout_state(), "sent", "{cut}");
        assert!(
            !app.engine
                .block_on(pool::journal_pending(&app.session, app.wallet))
                .unwrap(),
            "{cut}: nothing holds a tip back"
        );
    }
}

/// After a restart the balance is worth waiting for until a pass has looked.
/// Then the notes of a payment open at the close stay out of it, and what of
/// them comes back counts as still to come; also after another restart, and
/// where Platform's proof was the last the app read. Once a scan finds the
/// change it is the balance, and nothing more is to come.
#[test]
fn the_change_of_a_payment_open_at_the_close_is_still_to_come() {
    let change: u64 = ROUTES.iter().map(|r| change(*r).value).sum();
    let holds = |app: &Relaunched| {
        let dp = app.session.dashpay(app.wallet);
        let status = app.engine.block_on(dp.shielded_status()).unwrap();
        (status.ready, status.balance, status.unseen)
    };
    for cut in ["sent quit", "sent kill", "proved quit", "proved kill"] {
        let mut app = Relaunched::after(cut).unlocked();
        let starts = |app: &Relaunched| {
            let dp = app.session.dashpay(app.wallet);
            assert!(!holds(app).0, "{cut}: not looked yet");
            let info = app.engine.block_on(dp.shielded_sync_info()).unwrap();
            assert_eq!((info.established, info.used), (false, Some(true)), "{cut}");
        };
        let landings = match cut.starts_with("sent") {
            true => &[Landed::Unspent, Landed::Nowhere][..],
            false => &[Landed::Nowhere][..],
        };
        for landed in landings {
            starts(&app);
            app.pass(*landed);
            assert_eq!(holds(&app), (true, 0, Some(change)), "{cut}: {landed:?}");
            app = app.again().unlocked();
        }
        starts(&app);
        app.pass(Landed::Together);
        assert_eq!(holds(&app), (true, change, Some(0)), "{cut}");
    }
}

/// #3242: Platform proved the payments before the app ended, and the next
/// whole scan settles them: a close does not cut it.
#[test]
fn a_close_waits_for_the_scan_that_settles_a_proved_payment() {
    let app = Relaunched::after("proved quit").unlocked();
    scan_cut_tests::a_close_waits_for_the_scan(&app.engine, &app.session, "a proved payment");
}

/// Its notes read spent prove nothing of a payment (another device may have
/// spent them): without its outputs it stays pending, never sent or failed.
#[test]
fn a_payment_whose_notes_only_read_spent_stays_pending() {
    let app = Relaunched::after("proved quit").unlocked();
    app.pass(Landed::Nowhere);
    app.assert_rows("notes spent", Shown::Pending);
    for route in ROUTES {
        assert_eq!(app.settled(route), ArtifactStatus::Registered, "{route:?}");
    }
    assert_eq!(app.move_state().0, PlatformActivityState::Pending);
    assert_eq!(app.payout_state(), "pending");
}

impl Relaunched {
    /// Every payment, from no kept row: its amount, fee and time, and whom it
    /// paid where a record of the engine's or the scan says.
    fn assert_known(&self, when: &str, status: Shown) {
        self.assert_told(when, status, &[Route::Platform, Route::Contact]);
    }

    /// [`Self::assert_known`], where a record says whom each of `named` paid.
    fn assert_told(&self, when: &str, status: Shown, named: &[Route]) {
        for route in ROUTES {
            let row = self.row(route);
            assert_eq!(
                (row.status, row.credits, row.fee_credits),
                (status, route.amount(), Some(FEE)),
                "{when}: {route:?}"
            );
            assert!(row.created_at.is_some(), "{when}: {route:?}");
            let found = status == Shown::Confirmed;
            let told = named.contains(&route) || route == Route::Send && found;
            assert_eq!(row.counterparty.is_some(), told, "{when}: {route:?}");
            // A withdrawal of no known address reads as a move to the wallet.
            assert_eq!(
                row.kind == ShieldedActivityKindShown::Withdrawal,
                told && matches!(route, Route::Core | Route::Contact),
                "{when}: {route:?}"
            );
            let memo = (route == Route::Send && found).then_some("rent");
            assert_eq!(row.memo.as_deref(), memo, "{when}: {route:?}");
        }
        self.assert_no_other(when);
    }
}

/// A spend with no kept row (an earlier build kept none) shows what is known
/// of it, however often the app starts before a scan, and settles on its
/// scanned outputs, whether the scan found it with others or alone. It is
/// kept from then on.
#[test]
fn a_payment_with_no_kept_row_shows_what_is_known_and_settles() {
    for landed in [Landed::Together, Landed::Alone] {
        let app = Relaunched::after_with("proved quit", no_kept_rows).unlocked();
        app.assert_known("first", Shown::Pending);
        let app = app.again().unlocked();
        app.assert_known("second", Shown::Pending);
        app.pass(landed);
        assert_eq!(app.kept_confirmed(), ROUTES.len(), "{landed:?}");
        app.assert_known("scanned", Shown::Confirmed);
        for route in ROUTES {
            assert_eq!(app.settled(route), ArtifactStatus::Executed, "{route:?}");
        }
        let app = app.again().unlocked();
        app.assert_known("after", Shown::Confirmed);
    }
}

/// While the library still holds an unanswered spend with no kept row, the
/// transition it saved names the Dash address paid. It is kept before the
/// scan that ends that record, also where nothing reads Activity until then.
#[test]
fn a_payment_the_library_still_holds_is_named_by_its_transition() {
    for landed in [Landed::Together, Landed::Alone] {
        let app = Relaunched::after_with("sent quit", no_kept_rows).unlocked();
        app.pass(landed);
        let named = [Route::Platform, Route::Core, Route::Contact];
        app.assert_told("held", Shown::Confirmed, &named);
    }
}

/// Details an earlier build staged unsealed, after a newer one had sealed the
/// others and marked that done: no unlock seals them. They wait for one all
/// the same, and the spend settles with them.
#[test]
fn a_payment_whose_details_were_never_sealed_settles_once_unlocked() {
    let app = Relaunched::after_with("proved quit", no_kept_rows).bound();
    let db = app.session.live().unwrap().appdb;
    let migrated = super::super::shielded_metadata::MIGRATED;
    (db.set_setting_durable(dw_appdb::GLOBAL_SCOPE, migrated, Some("1"))).unwrap();
    let scope = dw_appdb::local_scope(&app.wallet.to_string());
    for route in ROUTES {
        let key = pool::dispatch_activity_key(route.payload(app.wallet).st_hash);
        assert!(db.setting(&scope, &key).unwrap().is_some(), "{route:?}");
        let details = format!(r#"{{"amount":{},"fee":{FEE}}}"#, route.amount());
        (db.set_setting_durable(&scope, &key, Some(&details))).unwrap();
    }
    app.pass(Landed::Together);
    for route in ROUTES {
        assert_eq!(app.settled(route), ArtifactStatus::Registered, "{route:?}");
    }
    app.unlock();
    app.pass(Landed::Together);
    app.assert_known("unlocked", Shown::Confirmed);
    for route in ROUTES {
        assert_eq!(app.settled(route), ArtifactStatus::Executed, "{route:?}");
    }
}

/// The amount of a spend with no kept row is sealed until the unlock: a scan
/// before then settles nothing, and the next one after it does.
#[test]
fn a_scan_while_locked_keeps_the_amount_of_a_payment_with_no_kept_row() {
    for landed in [Landed::Together, Landed::Alone] {
        let app = Relaunched::after_with("proved quit", no_kept_rows).bound();
        app.pass(landed);
        for route in ROUTES {
            assert_eq!(app.settled(route), ArtifactStatus::Registered, "{route:?}");
        }
        app.unlock();
        app.history();
        assert!(app.poll(), "{landed:?}: they wait on a pass");
        app.assert_known("unlocked", Shown::Confirmed);
        for route in ROUTES {
            assert_eq!(app.settled(route), ArtifactStatus::Executed, "{route:?}");
        }
        assert!(!app.poll(), "{landed:?}: nothing waits any more");
    }
}

/// The unlock can come between a pass's rebuild of the rows, with no amount,
/// and its settlement.
#[test]
fn an_unlock_during_a_pass_keeps_the_amount_of_a_payment_with_no_kept_row() {
    for landed in [Landed::Together, Landed::Alone] {
        let app = Relaunched::after_with("proved quit", no_kept_rows).bound();
        let (s, wallet) = (Arc::clone(&app.session), app.wallet);
        let found = app.engine.block_on(async move {
            let coordinator = coordinator(&s).await;
            assert!(pool::keep_spend_rows(&s, &coordinator, wallet).await);
            scan(&s, wallet, landed).await;
            coordinator
        });
        app.unlock();
        (app.engine).block_on(pool::settle_outcomes(&app.session, &found, wallet));
        for route in ROUTES {
            assert_eq!(app.settled(route), ArtifactStatus::Executed, "{route:?}");
        }
        app.assert_known("raced", Shown::Confirmed);
    }
}

/// Whom a payment with no kept row paid is looked for until it can be read,
/// also where the history was read meanwhile and kept a row without it.
#[test]
fn a_recipient_that_could_not_be_read_is_not_lost() {
    let rename = |db: &rusqlite::Connection, from: &str, to: &str| {
        db.execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
            .unwrap();
    };
    let app = Relaunched::after_with("proved quit", |db| {
        no_kept_rows(db);
        rename(db, "dp_contact_payout", "hidden");
    })
    .unlocked();
    assert_eq!(app.row(Route::Contact).counterparty, None);
    app.pass(Landed::Together);
    assert_eq!(app.settled(Route::Contact), ArtifactStatus::Registered);
    let db = rusqlite::Connection::open(app.session.data_dir().join("app.sqlite")).unwrap();
    rename(&db, "hidden", "dp_contact_payout");
    app.pass(Landed::Together);
    app.assert_known("read again", Shown::Confirmed);
    assert_eq!(app.settled(Route::Contact), ArtifactStatus::Executed);
}

/// Details sealed under a passphrase since forgotten never open: the amount
/// is then what the notes tell, the fee within it where they cannot say.
#[test]
fn a_payment_whose_details_never_open_settles_with_the_amount_its_notes_tell() {
    for landed in [Landed::Together, Landed::Alone] {
        let app = Relaunched::after_with("proved quit", |db| {
            no_kept_rows(db);
            let changed = db.execute(
                "UPDATE settings_kv SET value = 'v1:00' \
                 WHERE key LIKE 'shielded_dispatch_activity/%'",
                [],
            );
            assert_eq!(changed.unwrap(), ROUTES.len());
        })
        .unlocked();
        app.pass(landed);
        for route in ROUTES {
            assert_eq!(app.settled(route), ArtifactStatus::Executed, "{route:?}");
            let row = app.row(route);
            let want = match route {
                Route::Send => (Shown::Confirmed, route.amount(), Some(FEE)),
                _ => (Shown::Confirmed, route.amount() + FEE, None),
            };
            assert_eq!(
                (row.status, row.credits, row.fee_credits),
                want,
                "{landed:?}: {route:?}"
            );
            assert_eq!(row.direction, ShownDirection::Out, "{landed:?}: {route:?}");
        }
        app.assert_no_other("never opens");
    }
}

/// A scan that ran before the row was rebuilt (its journal read failed, say)
/// has read the outputs as a spend of its own already: the row still settles
/// by them, and that spend is not shown beside it.
#[test]
fn a_payment_rebuilt_after_a_scan_settles() {
    let app = Relaunched::after("proved quit");
    let journal = (app.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    let set = |status: &str| {
        let changed = rusqlite::Connection::open(&journal)
            .unwrap()
            .execute("UPDATE shielded_artifact SET status = ?1", [status])
            .unwrap();
        assert_eq!(changed, ROUTES.len());
    };
    set("archived");
    let app = app.unlocked();
    let (s, wallet) = (Arc::clone(&app.session), app.wallet);
    app.engine.block_on(async move {
        scan(&s, wallet, Landed::Together).await;
        let coordinator = coordinator(&s).await;
        let store = coordinator.store().read().await;
        for route in ROUTES {
            let row = store.get_activity_by_entry_id(subwallet(wallet), &route.id());
            assert_eq!(row.unwrap(), None, "{route:?}");
        }
    });
    set("registered");
    app.assert_rows("rebuilt late", Shown::Pending);
    assert!(app.poll(), "a pass still settles them");
    app.assert_rows("settled late", Shown::Confirmed);
}

/// Proved never to go through (its anchor pruned, its notes unspent), the
/// payment reads failed, and nothing counts it as on its way.
#[test]
fn a_payment_proved_never_to_go_through_reads_failed() {
    let app = Relaunched::after("proved quit").unlocked();
    app.pass(Landed::Unspent);
    app.assert_rows("open", Shown::Pending);
    let pending = || {
        let dp = app.session.dashpay(app.wallet);
        let status = app.engine.block_on(dp.shielded_status()).unwrap();
        assert!(status.ready);
        status.pending
    };
    assert_ne!(pending(), 0);
    let (s, wallet) = (Arc::clone(&app.session), app.wallet);
    app.engine.block_on(async move {
        for route in ROUTES {
            let settled = (s.leases)
                .settle_shielded_artifact(
                    wallet,
                    route.payload(wallet).st_hash,
                    ArtifactStatus::NotExecuted,
                    Some(("not_executed", Some("pruned"))),
                    false,
                )
                .await;
            assert_eq!(settled, Ok(dw_appdb::dispatch::ArtifactSettled::Settled));
        }
    });
    app.assert_rows("never", Shown::Failed);
    assert_eq!(pending(), 0);
    assert_eq!(app.move_state().0, PlatformActivityState::Failed);
}

/// A spend whose Activity row cannot be saved is refused before it is sent.
#[test]
fn a_spend_whose_row_is_not_saved_is_not_sent() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    rusqlite::Connection::open(session.data_dir().join("app.sqlite"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_row BEFORE INSERT ON settings_kv \
             WHEN NEW.key LIKE 'shielded.history_row.%' \
             BEGIN SELECT RAISE(FAIL, 'injected'); END;",
        )
        .unwrap();
    let s = Arc::clone(&session);
    let refused = engine.block_on(async move {
        let coordinator = coordinator(&s).await;
        let route = Route::Send;
        let payload = route.payload(wallet);
        {
            let mut store = coordinator.store().write().await;
            let id = subwallet(wallet);
            store.save_note(id, &funding(route)).unwrap();
            (store.save_activity(id, &route.row(ShieldedActivityStatus::Pending))).unwrap();
            let record = record_of(route, &payload);
            reserve_and_record(&mut *store, id, record);
        }
        let hook = pool::EngineDispatch::new(&s, &coordinator);
        hook.dispatch(payload).await.unwrap_err().reason
    });
    assert!(
        refused.contains("the spend's Activity row was not kept"),
        "{refused}"
    );
    let artifact = engine.block_on(session.leases.shielded_artifact(wallet, Route::Send.id()));
    assert_eq!(artifact, Ok(None));
}

/// Whatever became of its row, the journal tells the note a payment from the
/// Shielded balance sent, so it is never taken for the one that a payment
/// from the Dash wallet sent (`shield_used.rs`).
#[test]
fn a_payments_note_is_known_by_the_journal_alone() {
    for landed in [Landed::Together, Landed::Alone] {
        let app = Relaunched::after_with("proved quit", no_kept_rows).unlocked();
        let (s, wallet) = (Arc::clone(&app.session), app.wallet);
        let known = || {
            let s = Arc::clone(&s);
            app.engine.block_on(async move {
                let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
                pool::ShieldedLib::known_history(&lib).await.unwrap().1
            })
        };
        assert!(known().is_empty(), "{landed:?}: nothing scanned yet");
        (app.engine).block_on(scan(&app.session, wallet, landed));
        let outputs: std::collections::HashSet<_> =
            ROUTES.iter().flat_map(|r| r.outputs()).collect();
        let known = known();
        let notes: std::collections::HashSet<_> = known
            .iter()
            .flat_map(|(_, (cmxs, _))| cmxs.clone())
            .collect();
        assert_eq!(notes, outputs, "{landed:?}");
        // Each of them by what it sent, also where several came at once.
        let mut sends: Vec<_> = (known.into_iter())
            .filter_map(|(id, (_, note))| note.map(|n| (id, n.recipient, n.value)))
            .collect();
        sends.sort_unstable();
        let mut sent: Vec<_> = (ROUTES.iter().filter(|r| r.sent().is_some()))
            .map(|r| (r.id(), r.counterparty(), r.amount()))
            .collect();
        sent.sort_unstable();
        assert!(!sent.is_empty());
        assert_eq!(sends, sent, "{landed:?}");
    }
}

/// While a scan holds the notes, a payment reads what it can of them and goes
/// on to its funding.
#[test]
fn a_payment_funds_beside_a_scan_that_holds_the_notes() {
    let app = Relaunched::after_with("proved quit", no_kept_rows).unlocked();
    let (s, wallet) = (Arc::clone(&app.session), app.wallet);
    app.engine.block_on(async move {
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let c = coordinator(&s).await;
        let checked = &s.platform.shielded_checked_at;
        checked.store(1, std::sync::atomic::Ordering::Release);
        let state = pool::ShieldedLib::sync_state(&lib);
        assert!(state.last_sync_at.is_some() && !state.last_pass_failed && !state.syncing);
        let _scan = c.store().write().await;
        let to = payee().to_raw_bytes();
        let before = super::super::shield_used::sent_before(&lib, &to);
        let before = tokio::time::timeout(std::time::Duration::from_secs(20), before).await;
        assert_eq!(before.expect("waits for the scan"), None);
    });
}
