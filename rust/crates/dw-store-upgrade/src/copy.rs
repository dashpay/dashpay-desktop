//! MG's store-upgrade copy, verbatim, as a model the screen renders.
//! `{folder}` is the network directory the screen names; "upgrade-backups"
//! is the literal folder name (M3-UX (e)).
//!
//! The restore flow's screens (mg-store-upgrade-restore-copy.md, sha256
//! 9f743aa8…35c0, with its Revision applied) are [`ScreenCopy`]s, chosen by
//! [`restore_screen_for`]. Keys MG has not written yet are listed in
//! [`PENDING_MG`] or start with [`PLACEHOLDER`].
//!
//! The refusal at open (`storeUpgrade.refused.*`, MG's final cantOpen
//! family, sha256 8c2c34db…0da2, with its Q107 C1 damaged-store keys,
//! sha256 e74ef931…0049, wayOut v2) is title + "{intro}: {detail} {unchanged}
//! {wayOut}". The detail follows the refusal's cause; the way out follows
//! the file's proved state, never the cause alone, and an unproved state
//! never offers the earlier version. "{unchanged}" says DashPay Desktop changed
//! nothing only for a file proved unchanged by this start, says it had
//! started upgrading only for one proved changed, and otherwise only asks to
//! keep the folder (`storeUpgrade.refused.keep`).

use std::path::Path;

use crate::error::StoreUpgradeError;
use crate::reconcile::UpgradeNotice;
use crate::restore::IncompleteCause;
use crate::snapshot::{STORE_FILES, SnapshotState, UPGRADE_BACKUPS_DIR};

/// One button: its catalog key and label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub key: &'static str,
    pub label: &'static str,
    pub destructive: bool,
    pub default_focus: bool,
}

const fn button(key: &'static str, label: &'static str) -> Button {
    Button {
        key,
        label,
        destructive: false,
        default_focus: false,
    }
}

/// One catalog string: its key and English text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub key: &'static str,
    pub text: &'static str,
}

const fn line(key: &'static str, text: &'static str) -> Line {
    Line { key, text }
}

/// `settings.about.links.issuesHint`, shown under every "Report a problem".
pub const ISSUES_HINT: Line = line(
    "settings.about.links.issuesHint",
    "Reports are public. Never include your recovery phrase, passphrase or private keys, and never send them to anyone who asks.",
);

const REFUSED_TITLE: Line = line(
    "storeUpgrade.refused.title",
    "DashPay Desktop can't open this wallet data safely",
);
const REFUSED_INTRO: Line = line(
    "storeUpgrade.refused.intro",
    "This version of DashPay Desktop can't safely open the wallet data in {folder}",
);
const REFUSED_UNCHANGED: Line = line(
    "storeUpgrade.refused.unchanged",
    "DashPay Desktop didn't change anything in it. Keep {folder} as it is: it may hold the only record of recent payments, and support may need it.",
);
const CHANGED_BY_UPGRADE: Line = line(
    "storeUpgrade.refused.changedByUpgrade",
    "DashPay Desktop had already started upgrading it. Keep {folder} as it is: it may hold the only record of recent payments, and support may need it.",
);
const REFUSED_KEEP: Line = line(
    "storeUpgrade.refused.keep",
    "Keep {folder} as it is: it may hold the only record of recent payments, and support may need it.",
);

const QUIT: Button = button("storeUpgrade.refused.quit", "Quit");
const REPORT: Button = button("storeUpgrade.refused.report", "Report a problem");
const RESTORE: Button = button("storeUpgrade.refused.restore", "Restore earlier data");
const RECOVER: Button = button(
    "storeUpgrade.refused.recover",
    "Set up from recovery phrase",
);

/// The screen "Restore earlier data" opens: the R3 confirm, the only way to
/// a restore (MG (D)).
pub const RESTORE_BUTTON_OPENS: &str = "storeUpgrade.restore.confirm";

/// Why the store was refused: picks `storeUpgrade.refused.detail.*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefusedCause {
    /// [`StoreUpgradeError::ForkStoreUnsupported`].
    ForkUnsupported,
    /// [`StoreUpgradeError::ForkStoreShapeMismatch`].
    ShapeMismatch,
    /// [`StoreUpgradeError::UpgradeRehearsalFailed`].
    RehearsalFailed,
    /// [`StoreUpgradeError::PreHistoryFork`].
    DevBuild,
    /// [`StoreUpgradeError::SchemaTooNew`].
    TooNew,
    /// [`StoreUpgradeError::SchemaHistoryMismatch`].
    HistoryMismatch,
    /// [`StoreUpgradeError::RetiredPoolWithoutAdopter`].
    ContactsTable,
    /// [`StoreUpgradeError::P9aBroken`]: this build's own check failed. It
    /// refuses every file, migrated or not, and may be a passing fault such
    /// as a full disk (Q98 98-3): only a file proved not yet upgraded may go
    /// back to the earlier version.
    SelfCheck,
    /// [`StoreUpgradeError::SnapshotSourceDamaged`]: a store SQLite can't
    /// read whole, refused before any upgrade step wrote anything.
    Damaged,
    /// Every other error that leaves the files unchanged and is not retried.
    Unexpected,
}

impl RefusedCause {
    pub const ALL: [Self; 10] = [
        Self::ForkUnsupported,
        Self::ShapeMismatch,
        Self::RehearsalFailed,
        Self::DevBuild,
        Self::TooNew,
        Self::HistoryMismatch,
        Self::ContactsTable,
        Self::SelfCheck,
        Self::Damaged,
        Self::Unexpected,
    ];

    /// The cause the refusal screen shows for `e`, or `None` when `e` gets
    /// no refusal screen: a retryable fault (the store held by another
    /// process, the snapshot not written, an SQLite or I/O error), a pending
    /// restore or any restore error (the restore screens own them,
    /// [`restore_screen_for`]), or an error after which the files may have
    /// changed.
    pub fn of(e: &StoreUpgradeError) -> Option<Self> {
        use StoreUpgradeError as E;
        if !e.file_unchanged() {
            return None;
        }
        Some(match e {
            E::ForkStoreUnsupported { .. } => Self::ForkUnsupported,
            E::ForkStoreShapeMismatch { .. } => Self::ShapeMismatch,
            E::UpgradeRehearsalFailed { .. } => Self::RehearsalFailed,
            E::PreHistoryFork => Self::DevBuild,
            E::SchemaTooNew { .. } => Self::TooNew,
            E::SchemaHistoryMismatch { .. } => Self::HistoryMismatch,
            E::RetiredPoolWithoutAdopter { .. } => Self::ContactsTable,
            E::P9aBroken { .. } => Self::SelfCheck,
            E::SnapshotSourceDamaged { .. } => Self::Damaged,
            E::StoreHeld { .. }
            | E::SnapshotFailed { .. }
            | E::Sqlite { .. }
            | E::Io { .. }
            | E::RestorePending { .. }
            | E::RestoreRefused { .. }
            | E::RestoreNoSpace { .. }
            | E::RestoreIncomplete { .. }
            | E::RestoreAfterOpen => return None,
            E::WalletFileUnsupported { .. }
            | E::UpgradeCopyUnwritable { .. }
            | E::NonStrictOpen { .. }
            | E::OpenConfigUnsupported { .. }
            | E::ProbeNotRun
            | E::SnapshotInvalid { .. }
            | E::PersisterOpen { .. } => Self::Unexpected,
            #[cfg(test)]
            E::InjectedFault(_) => Self::Unexpected,
        })
    }

    pub fn detail(self) -> Line {
        match self {
            Self::ForkUnsupported => line(
                "storeUpgrade.refused.detail.forkUnsupported",
                "it was written by a version of DashPay Desktop that this one can't upgrade from.",
            ),
            Self::ShapeMismatch => line(
                "storeUpgrade.refused.detail.shapeMismatch",
                "its layout doesn't match the version it says it is, so another program or a test build may have changed it.",
            ),
            Self::RehearsalFailed => line(
                "storeUpgrade.refused.detail.rehearsalFailed",
                "a trial upgrade on a copy of it failed, so DashPay Desktop left the real data as it was.",
            ),
            Self::DevBuild => line(
                "storeUpgrade.refused.detail.devBuild",
                "it was written by a development build of DashPay Desktop.",
            ),
            Self::TooNew => line(
                "storeUpgrade.refused.detail.tooNew",
                "it was written by a newer version of DashPay Desktop.",
            ),
            Self::HistoryMismatch => line(
                "storeUpgrade.refused.detail.historyMismatch",
                "its upgrade history doesn't match any released version of DashPay Desktop, so this version can't tell what it contains.",
            ),
            Self::ContactsTable => line(
                "storeUpgrade.refused.detail.contactsTable",
                "it holds contact data that this version can't read yet.",
            ),
            Self::SelfCheck => line(
                "storeUpgrade.refused.detail.selfCheck",
                "a check DashPay Desktop runs on itself before it opens any wallet data didn't pass.",
            ),
            Self::Damaged => line(
                "storeUpgrade.refused.detail.damaged",
                "it can't be read as wallet data, so it may be damaged.",
            ),
            Self::Unexpected => line(
                "storeUpgrade.refused.detail.unexpected",
                "it's in a state this version doesn't expect.",
            ),
        }
    }
}

/// The before-upgrade backup, as the engine proved it: only a verified
/// snapshot is a backup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupState {
    /// A completed snapshot whose files all match their sizes and sha256,
    /// of this wallet's data before the upgrade.
    Verified,
    /// A completed snapshot that fails verification or is of other data,
    /// and no verified one of this wallet's.
    Unverified,
    /// No completed snapshot.
    None,
}

impl From<&SnapshotState> for BackupState {
    fn from(s: &SnapshotState) -> Self {
        match s {
            SnapshotState::Verified(_) => Self::Verified,
            SnapshotState::Unverified { .. } => Self::Unverified,
            SnapshotState::None => Self::None,
        }
    }
}

/// What the engine proved about the refused file. `None` in a field means
/// not proved, which never offers the earlier version (MG (A)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProvedState {
    /// A new build migrated it (refinery's `MAX(version)` past V018) or
    /// part-upgraded it, so no earlier version opens it ([`migrated`]).
    pub migrated: Option<bool>,
    pub backup: Option<BackupState>,
    /// `Some(true)`: this start changed nothing and the file is not
    /// part-upgraded, the only case the screen says DashPay Desktop didn't
    /// change anything. `Some(false)`: this start upgraded the files or an
    /// earlier one part-upgraded it. `None`: not proved either way, or a
    /// restore this start put the file back.
    pub unchanged: Option<bool>,
}

impl ProvedState {
    /// The state of `network_dir` for a refusal this start, read without
    /// writing. `wrote` is whether this start changed its files: a restore
    /// finished ([`crate::Prepared::restored`]) or
    /// [`crate::reconcile_fork_store`] returned `Pending` or `Retired`.
    /// "Unchanged" is about this start alone, and the way out goes by the
    /// file as read, never by the restored mark. A file this start wrote and
    /// left not upgraded was put back by a restore: neither "didn't change
    /// anything" nor "had already started upgrading" holds, so `unchanged`
    /// is `None` (`storeUpgrade.refused.keep`).
    pub fn read(network_dir: &Path, wrote: bool) -> Self {
        let upgrade = upgrade(network_dir);
        Self {
            migrated: upgrade.map(|u| u != Upgrade::NotStarted),
            backup: crate::snapshot::snapshot_state(network_dir)
                .ok()
                .and_then(|s| match s {
                    SnapshotState::Verified(info) => crate::snapshot::of_live(network_dir, &info)
                        .map(|of| {
                            if of {
                                BackupState::Verified
                            } else {
                                BackupState::Unverified
                            }
                        }),
                    s => Some(BackupState::from(&s)),
                }),
            unchanged: match (upgrade, wrote) {
                (Some(Upgrade::NotStarted), true) => None,
                (Some(Upgrade::Part), _) | (Some(Upgrade::Done) | None, true) => Some(false),
                (Some(Upgrade::NotStarted | Upgrade::Done), false) => Some(true),
                (None, false) => None,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Upgrade {
    NotStarted,
    Part,
    Done,
}

/// Whether `network_dir`'s `wallet.sqlite` was changed past what a fork
/// build opens, read with `immutable=1`: migrated past the last version a
/// fork build wrote (refinery `MAX(version)` > 18), or part-upgraded (fork
/// history present and R1's drop of `contacts.external_account_reference`
/// committed; every published fork version set adds that column, and no
/// released build opens the file without it). `None` when that can't be
/// proved: no file, no refinery history or `contacts`, a read error, or an
/// unchanged-looking file with a non-empty `-wal` or `-journal` the
/// immutable read can't see.
pub fn migrated(network_dir: &Path) -> Option<bool> {
    upgrade(network_dir).map(|u| u != Upgrade::NotStarted)
}

fn upgrade(network_dir: &Path) -> Option<Upgrade> {
    let path = network_dir.join(STORE_FILES[0]);
    if !path.is_file() {
        return None;
    }
    let conn = crate::sql::open_immutable(&path).ok()?;
    if !crate::sql::has_table(&conn, "refinery_schema_history").ok()? {
        return None;
    }
    let max: i64 = conn
        .query_row(
            "SELECT MAX(version) FROM refinery_schema_history",
            [],
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()??;
    if max > crate::fork::FORK_REFINERY_MAX {
        return Some(Upgrade::Done);
    }
    if crate::sql::has_table(&conn, crate::fork::FORK_HISTORY).ok()? {
        if !crate::sql::has_table(&conn, crate::fork::CONTACTS).ok()? {
            return None;
        }
        if !crate::sql::has_column(&conn, crate::fork::CONTACTS, crate::fork::EXTERNAL_REF).ok()? {
            return Some(Upgrade::Part);
        }
    }
    let logged = ["-wal", "-journal"].iter().any(|suffix| {
        std::fs::metadata(network_dir.join(format!("{}{suffix}", STORE_FILES[0])))
            .is_ok_and(|m| m.len() > 0)
    });
    (!logged).then_some(Upgrade::NotStarted)
}

/// The way out the screen offers: `storeUpgrade.refused.wayOut.*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WayOut {
    /// Not migrated: the earlier version opens it.
    Previous,
    /// [`RefusedCause::TooNew`] only.
    Newer,
    /// Migrated, backup verified.
    Restore,
    /// Migrated, backup unverified.
    Unverified,
    /// Not proved migrated, and nothing better proved.
    Support,
    /// Migrated, no backup or the backup not proved.
    SupportMigrated,
    /// [`RefusedCause::SelfCheck`], the file migrated or not proved either
    /// way: never the earlier version.
    SelfCheck,
    /// [`RefusedCause::SelfCheck`], the file proved not yet upgraded.
    SelfCheckNotMigrated,
    /// [`RefusedCause::Damaged`] only, whatever the proved state: set the
    /// wallet up again from its recovery phrase, or report a problem.
    Damaged,
}

impl WayOut {
    pub const ALL: [Self; 9] = [
        Self::Previous,
        Self::Newer,
        Self::Restore,
        Self::Unverified,
        Self::Support,
        Self::SupportMigrated,
        Self::SelfCheck,
        Self::SelfCheckNotMigrated,
        Self::Damaged,
    ];

    /// MG's cause → allowed ways out, by the proved state.
    pub fn for_cause(cause: RefusedCause, state: ProvedState) -> Self {
        use RefusedCause as C;
        let by_state = || match (state.migrated, state.backup) {
            (Some(true), Some(BackupState::Verified)) => Self::Restore,
            (Some(true), Some(BackupState::Unverified)) => Self::Unverified,
            (Some(true), _) => Self::SupportMigrated,
            _ => Self::Support,
        };
        match cause {
            C::TooNew => Self::Newer,
            C::Damaged => Self::Damaged,
            C::SelfCheck if state.migrated == Some(false) => Self::SelfCheckNotMigrated,
            C::SelfCheck => Self::SelfCheck,
            C::ForkUnsupported | C::RehearsalFailed => match state.migrated {
                Some(false) => Self::Previous,
                Some(true) => Self::SupportMigrated,
                None => Self::Support,
            },
            C::ContactsTable if state.migrated == Some(false) => Self::Previous,
            C::ContactsTable
            | C::ShapeMismatch
            | C::DevBuild
            | C::HistoryMismatch
            | C::Unexpected => by_state(),
        }
    }

    pub fn line(self) -> Line {
        match self {
            Self::Previous => line(
                "storeUpgrade.refused.wayOut.previous",
                "Close this version and keep using, or reinstall, the version of DashPay Desktop you used before. If you do, don't send anything until it has finished syncing. An earlier version may offer coins this version is holding back, and a payment that uses them can fail.",
            ),
            Self::Newer => line(
                "storeUpgrade.refused.wayOut.newer",
                "Install that version of DashPay Desktop, or a later one, to open it. Don't open it with an earlier version.",
            ),
            Self::Restore => line(
                "storeUpgrade.refused.wayOut.restore",
                "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. To go back to your wallet data from before the upgrade, choose Restore earlier data. Otherwise, choose Report a problem.",
            ),
            Self::Unverified => line(
                "storeUpgrade.refused.wayOut.unverified",
                "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. A backup from before the upgrade exists, but it doesn't check out, so DashPay Desktop won't restore from it. Choose Report a problem.",
            ),
            Self::Support => line(
                "storeUpgrade.refused.wayOut.support",
                "Choose Report a problem.",
            ),
            Self::SupportMigrated => line(
                "storeUpgrade.refused.wayOut.supportMigrated",
                "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. Choose Report a problem.",
            ),
            Self::SelfCheck => line(
                "storeUpgrade.refused.wayOut.selfCheck",
                "Quit DashPay Desktop and open it again. If you see this again, free up some disk space and try once more. If it still happens, install the latest version of DashPay Desktop. Until then, don't open this wallet data with an earlier version.",
            ),
            Self::SelfCheckNotMigrated => line(
                "storeUpgrade.refused.wayOut.selfCheckNotMigrated",
                "Quit DashPay Desktop and open it again. If you see this again, free up some disk space and try once more. If it still happens, install the latest version of DashPay Desktop, or keep using the version you used before. If you do, don't send anything until it has finished syncing. An earlier version may offer coins this version is holding back, and a payment that uses them can fail.",
            ),
            Self::Damaged => line(
                "storeUpgrade.refused.wayOut.damaged",
                "Choose Set up from recovery phrase to start again in a new data folder. After restart, choose Use a hardware wallet to reconnect your device. Never type your device’s recovery words here. Restore software wallets with their own recovery phrases. DashPay Desktop leaves {folder} as it is and doesn't delete anything. Balances, history, Shielded funds, identities, usernames and DashPay contacts are rebuilt from the network. Imported keys, watch-only wallets and masternode keys aren't, so add them again. Other things saved only in this wallet data, such as labels and your address book, aren't brought across, but they stay in {folder}. If a payment, a governance proposal, a username or identity registration, an identity balance top-up or a masternode transaction was in progress, or a software wallet’s recovery phrase is missing, choose Report a problem first.",
            ),
        }
    }

    /// Restore earlier data (only with [`Self::Restore`]), Set up from
    /// recovery phrase (only with [`Self::Damaged`]), Report a problem
    /// (except with [`Self::Previous`] and [`Self::Newer`]), Quit always.
    fn buttons(self) -> Vec<Button> {
        let mut out = Vec::new();
        match self {
            Self::Restore => out.push(RESTORE),
            Self::Damaged => out.push(RECOVER),
            _ => {}
        }
        if self.reports() {
            out.push(REPORT);
        }
        out.push(QUIT);
        out
    }

    fn reports(self) -> bool {
        !matches!(self, Self::Previous | Self::Newer)
    }
}

/// [`RefusedCause::detail`] where nobody can tell which version wrote the data.
const MAYBE_NEWER: Line = line(
    "storeUpgrade.refused.detail.maybeNewer",
    "it may have been written by a newer version of DashPay Desktop.",
);

/// Leads from the newer version's way out to the damaged file's.
const START_AGAIN: Line = line(
    "storeUpgrade.refused.startAgain",
    "If the newer version can't open it either, set DashPay Desktop up again as follows.",
);

/// The refusal screen: what it shows and the keys it shows it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedScreen {
    pub cause: RefusedCause,
    pub way_out: WayOut,
    pub title: Line,
    pub intro: Line,
    pub detail: Line,
    /// `storeUpgrade.refused.unchanged`, `changedByUpgrade` or `keep`, by
    /// [`ProvedState::unchanged`].
    pub unchanged: Line,
    pub way_out_line: Line,
    /// A second way out, where the first may lead nowhere: [`START_AGAIN`], and its line.
    pub other_way_out: Vec<Line>,
    pub buttons: Vec<Button>,
    /// [`ISSUES_HINT`], under the buttons with Report a problem.
    pub hint: Option<Line>,
}

impl RefusedScreen {
    pub fn new(cause: RefusedCause, state: ProvedState) -> Self {
        let way_out = WayOut::for_cause(cause, state);
        Self {
            cause,
            way_out,
            title: REFUSED_TITLE,
            intro: REFUSED_INTRO,
            detail: cause.detail(),
            unchanged: match state.unchanged {
                Some(true) => REFUSED_UNCHANGED,
                Some(false) => CHANGED_BY_UPGRADE,
                None => REFUSED_KEEP,
            },
            way_out_line: way_out.line(),
            other_way_out: Vec::new(),
            buttons: way_out.buttons(),
            hint: way_out.reports().then_some(ISSUES_HINT),
        }
    }

    /// Adds Set up from recovery phrase, after Restore earlier data if present.
    pub fn offer_recover(&mut self) {
        if !self.offers_recover() {
            let at = (self.buttons.iter().position(|b| *b == RESTORE)).map_or(0, |i| i + 1);
            self.buttons.insert(at, RECOVER);
        }
    }

    /// The ways out of a damaged file beside the screen's own: nobody can tell
    /// which version opens this data, and there may be none.
    pub fn offer_to_start_over(&mut self) {
        self.detail = MAYBE_NEWER;
        self.other_way_out = vec![START_AGAIN, WayOut::Damaged.line()];
        self.buttons = WayOut::Damaged.buttons();
        self.hint = Some(ISSUES_HINT);
    }

    pub fn offers_recover(&self) -> bool {
        self.buttons.contains(&RECOVER)
    }

    pub fn offer_recover_after_wallet_removal(&mut self) {
        self.way_out_line = line(
            "storeUpgrade.refused.wayOut.retired",
            "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. DashPay Desktop retired the backup from before the upgrade as part of removing a wallet. Choose Set up from recovery phrase to start again in a new data folder. After restart, choose Use a hardware wallet to reconnect your device. Never type your device’s recovery words here. Restore software wallets with their own recovery phrases. DashPay Desktop leaves {folder} as it is. Payment holds, in-progress operations, imported keys and other local records stay in that folder. If a payment, a governance proposal, a username or identity registration, an identity balance top-up or a masternode transaction was in progress, or a software wallet’s recovery phrase is missing, choose Report a problem first.",
        );
        self.offer_recover();
    }

    /// Its lines in their order: intro, detail, unchanged, and each way out.
    pub fn lines(&self) -> Vec<Line> {
        let lines = [self.intro, self.detail, self.unchanged, self.way_out_line];
        lines.iter().chain(&self.other_way_out).copied().collect()
    }

    /// "{intro}: {detail} {unchanged} {wayOut}" with `{folder}` filled in. A second way out is
    /// a paragraph of its own.
    pub fn text(&self, folder: &str) -> String {
        let mut text = format!("{}:", self.intro.text);
        for line in &self.lines()[1..] {
            text += if *line == START_AGAIN { "\n\n" } else { " " };
            text += line.text;
        }
        text.replace("{folder}", folder)
    }

    /// Title, text, buttons, hint: what the screen shows.
    pub fn render(&self, folder: &str) -> String {
        let mut out = format!("{}\n\n{}\n", self.title.text, self.text(folder));
        for b in &self.buttons {
            out += &format!("[{}]", b.label);
        }
        if let Some(hint) = self.hint {
            out += &format!("\n{}", hint.text);
        }
        out
    }
}

/// The refusal screen for an error from this crate, if it has one
/// ([`RefusedCause::of`]), its way out chosen by `state`. The caller proves
/// `state`, normally with [`ProvedState::read`].
pub fn screen_for(e: &StoreUpgradeError, state: ProvedState) -> Option<RefusedScreen> {
    Some(RefusedScreen::new(RefusedCause::of(e)?, state))
}

/// The notice the engine shows once, after the wallet opened and loaded,
/// for the start that upgraded it without a before-upgrade copy it can
/// restore ([`crate::Outcome::notice`]). It blocks nothing, and dismissing
/// it changes nothing on disk.
pub fn notice_line(notice: UpgradeNotice) -> Line {
    match notice {
        UpgradeNotice::SnapshotDamaged => line(
            "storeUpgrade.notice.snapshotDamaged",
            "DashPay Desktop upgraded your wallet data. The copy it saved from before the upgrade doesn't check out, so DashPay Desktop won't offer to restore it. Your wallet opened as usual. Don't delete anything in upgrade-backups: support may need it.",
        ),
        UpgradeNotice::SnapshotOther => line(
            "storeUpgrade.notice.snapshotOther",
            "DashPay Desktop upgraded your wallet data. The copy in upgrade-backups from before the upgrade doesn't match this wallet, so DashPay Desktop won't offer to restore it. Your wallet opened as usual. Don't delete anything in upgrade-backups: support may need it.",
        ),
    }
}

/// Catalog keys whose text is a best guess until MG writes the final.
pub const PENDING_MG: &[&str] = &[];

const RETRY_NO_SPACE_TITLE: &str = "DashPay Desktop couldn't finish upgrading your wallet data";
const RETRY_NO_SPACE_TEXT: &str = "The disk is full, or DashPay Desktop couldn't write to it. Free up some space, then quit DashPay Desktop and open it again. Until then, don't open this wallet data with an earlier version.";

/// `storeUpgrade.retry.noSpace.*` for a start that stopped on the machine
/// (the disk full or not writable, an I/O fault) and is retried at the next
/// start; `None` for every other error. Never the earlier version: the file
/// may be part-upgraded. A retry that ends in a refusal shows that
/// refusal's screen.
pub fn retry_copy_for(e: &StoreUpgradeError) -> Option<ScreenCopy> {
    use platform_wallet_storage::WalletStorageError as W;
    use rusqlite::ErrorCode::{CannotOpen, DiskFull, SystemIoFailure};
    let write_fault = |err: &(dyn std::error::Error + 'static)| {
        std::iter::successors(Some(err), |e| e.source())
            .take_while(|e| {
                !e.downcast_ref::<W>()
                    .is_some_and(crate::precheck::decode_defect)
            })
            .any(|e| {
                e.downcast_ref::<std::io::Error>()
                    .is_some_and(crate::precheck::machine_io)
                    || e.downcast_ref::<rusqlite::Error>().is_some_and(|s| {
                        matches!(
                            s.sqlite_error_code(),
                            Some(DiskFull | SystemIoFailure | CannotOpen)
                        )
                    })
                    || e.downcast_ref::<W>()
                        .is_some_and(|s| matches!(s, W::AutoBackupDirUnwritable { .. }))
            })
    };
    let retried = match e {
        StoreUpgradeError::Io { .. } | StoreUpgradeError::SnapshotFailed { .. } => true,
        StoreUpgradeError::Sqlite { source, .. } => write_fault(source),
        StoreUpgradeError::PersisterOpen { source, .. } => write_fault(source.as_ref()),
        _ => false,
    };
    retried.then(|| ScreenCopy {
        hint: Some((ISSUES_HINT.key, ISSUES_HINT.text)),
        ..screen(
            ("storeUpgrade.retry.noSpace.title", RETRY_NO_SPACE_TITLE),
            ("storeUpgrade.retry.noSpace.text", RETRY_NO_SPACE_TEXT),
            vec![REPORT, QUIT],
        )
    })
}

/// A screen's copy with its catalog keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenCopy {
    pub title_key: &'static str,
    pub title: &'static str,
    pub text_key: &'static str,
    pub text: &'static str,
    pub buttons: Vec<Button>,
    /// A line under the buttons: key and text.
    pub hint: Option<(&'static str, &'static str)>,
}

impl ScreenCopy {
    /// Title, text with `{folder}` filled in, buttons, hint: what the screen
    /// shows.
    pub fn render(&self, folder: &str) -> String {
        let mut out = format!(
            "{}\n\n{}\n",
            self.title,
            self.text.replace("{folder}", folder)
        );
        for b in &self.buttons {
            out += &format!("[{}]", b.label);
        }
        if let Some((_, hint)) = self.hint {
            out += &format!("\n{}", hint.replace("{folder}", folder));
        }
        out
    }
}

fn screen(
    title: (&'static str, &'static str),
    text: (&'static str, &'static str),
    buttons: Vec<Button>,
) -> ScreenCopy {
    ScreenCopy {
        title_key: title.0,
        title: title.1,
        text_key: text.0,
        text: text.1,
        buttons,
        hint: None,
    }
}

/// Marks copy that MG has not written yet; a test lists every use.
pub const PLACEHOLDER: &str = "[MG placeholder] ";

const CONFIRM_TITLE: &str = "Restore wallet data from before the upgrade?";
const CONFIRM_TEXT: &str = "DashPay Desktop restarts and puts back the wallet data it saved before the upgrade, so the wallet won't show anything recorded since then. Until the wallet has finished syncing, coins and Shielded notes you've already spent may show as unspent. The wallet data recorded since the upgrade is kept in the upgrade-backups folder inside {folder}. Don't delete it: it may hold the only record of a recent payment.

This version of DashPay Desktop pauses sending until syncing finishes. An earlier version doesn't. If you open the wallet with one, don't send anything until it has finished syncing. An earlier version may offer coins this version is holding back, and a payment that uses them can fail.

If DashPay Desktop closes before the restore finishes, start this version again before you open an earlier one.";

const RESTORE_REFUSED_TITLE: &str = "The earlier wallet data couldn't be restored";
const RESTORE_REFUSED_TEXT: &str = "DashPay Desktop couldn't use the wallet data it saved before the upgrade, so nothing was changed. The wallet is using the same data as before you chose to restore.";

const INCOMPLETE_TITLE: &str = "DashPay Desktop couldn't finish restoring your wallet data";
const INCOMPLETE_TEXT: &str = "DashPay Desktop stopped partway through putting back the wallet data it saved before the upgrade, so it hasn't opened the wallet data in {folder}. The data saved before the upgrade and the data it was replacing are both still in the upgrade-backups folder inside {folder}: don't delete anything there. Make sure the disk has free space and that DashPay Desktop can write to {folder}, then restart DashPay Desktop to finish. Don't open an earlier version of DashPay Desktop until this one has finished. If it still can't finish, choose Report a problem.";

const NO_SPACE_TITLE: &str = "Not enough disk space to restore";
const NO_SPACE_TEXT: &str = "DashPay Desktop needs more free disk space to restore your wallet data from before the upgrade, so nothing was changed. Free up space on the disk that holds {folder}, then choose to restore again.";

const NOT_STARTED_TITLE: &str = "DashPay Desktop couldn't start restoring your wallet data";
const NOT_STARTED_TEXT: &str = "DashPay Desktop couldn't start putting back the wallet data it saved before the upgrade, so nothing was changed: your wallet data is as it was before you chose to restore. Check that DashPay Desktop can read and write {folder} and that no other program is using it, then restart DashPay Desktop to try again. To keep your current wallet data instead, choose Cancel restore. If it still can't start, choose Report a problem.";

/// `storeUpgrade.restore.confirm.*` (MG FINAL with R3 (1) and (ii)): every
/// path to a restore goes through it.
pub fn restore_confirm() -> ScreenCopy {
    screen(
        ("storeUpgrade.restore.confirm.title", CONFIRM_TITLE),
        ("storeUpgrade.restore.confirm.text", CONFIRM_TEXT),
        vec![
            Button {
                destructive: true,
                ..button(
                    "storeUpgrade.restore.confirm.confirm",
                    "Restart and restore",
                )
            },
            Button {
                default_focus: true,
                ..button("storeUpgrade.restore.confirm.cancel", "Cancel")
            },
        ],
    )
}

/// `storeUpgrade.restore.refused.*`, the same for every cause (MG (n)).
pub fn restore_refused(_cause: crate::restore::RefusalCause) -> ScreenCopy {
    screen(
        ("storeUpgrade.restore.refused.title", RESTORE_REFUSED_TITLE),
        ("storeUpgrade.restore.refused.text", RESTORE_REFUSED_TEXT),
        vec![button("storeUpgrade.restore.refused.ok", "OK")],
    )
}

/// `storeUpgrade.restore.incomplete.*`, the same for every cause; the cause
/// stays in the error for the report (MG (q)).
pub fn restore_incomplete(_cause: IncompleteCause) -> ScreenCopy {
    ScreenCopy {
        hint: Some((ISSUES_HINT.key, ISSUES_HINT.text)),
        ..screen(
            ("storeUpgrade.restore.incomplete.title", INCOMPLETE_TITLE),
            ("storeUpgrade.restore.incomplete.text", INCOMPLETE_TEXT),
            vec![
                button("storeUpgrade.restore.incomplete.restart", "Restart"),
                button("storeUpgrade.restore.incomplete.report", "Report a problem"),
                button("storeUpgrade.restore.incomplete.quit", "Quit"),
            ],
        )
    }
}

/// `storeUpgrade.restore.noSpace.*`. The size the copies need travels in
/// [`StoreUpgradeError::RestoreNoSpace`]; MG adds `{size}` on request (MG (u)).
pub fn restore_no_space() -> ScreenCopy {
    screen(
        ("storeUpgrade.restore.noSpace.title", NO_SPACE_TITLE),
        ("storeUpgrade.restore.noSpace.text", NO_SPACE_TEXT),
        vec![button("storeUpgrade.restore.noSpace.ok", "OK")],
    )
}

/// `storeUpgrade.restore.notStarted.*`: a fault before the journal other
/// than disk space; nothing changed and the request is kept (design §7).
/// MG's final (mg-r3-v2-notstarted-and-support.md, sha256 0b7e55bd…924b).
pub fn restore_not_started(_cause: IncompleteCause) -> ScreenCopy {
    ScreenCopy {
        hint: Some((ISSUES_HINT.key, ISSUES_HINT.text)),
        ..screen(
            ("storeUpgrade.restore.notStarted.title", NOT_STARTED_TITLE),
            ("storeUpgrade.restore.notStarted.text", NOT_STARTED_TEXT),
            vec![
                button("storeUpgrade.restore.notStarted.restart", "Restart"),
                button("storeUpgrade.restore.notStarted.cancel", "Cancel restore"),
                button("storeUpgrade.restore.notStarted.report", "Report a problem"),
                button("storeUpgrade.restore.notStarted.quit", "Quit"),
            ],
        )
    }
}

/// The restore flow's screen for an error from this crate, if it has one.
/// Every error has at most one of this and [`screen_for`].
pub fn restore_screen_for(e: &StoreUpgradeError) -> Option<ScreenCopy> {
    Some(match e {
        StoreUpgradeError::RestoreRefused { cause } => restore_refused(*cause),
        StoreUpgradeError::RestoreNoSpace { .. } => restore_no_space(),
        StoreUpgradeError::RestoreIncomplete {
            cause: IncompleteCause::S4OtherLineage | IncompleteCause::S4OldBuildWrote,
            ..
        } => restore_foreign::screen(),
        StoreUpgradeError::RestoreIncomplete {
            cause,
            journal_written: true,
            ..
        } => restore_incomplete(*cause),
        StoreUpgradeError::RestoreIncomplete { cause, .. } => restore_not_started(*cause),
        _ => return None,
    })
}

/// Every restore screen this module renders, for catalog checks.
pub fn all_screens() -> Vec<ScreenCopy> {
    use crate::restore::RefusalCause;
    let mut v = vec![
        restore_confirm(),
        restore_refused(RefusalCause::MissingBackup),
        restore_incomplete(IncompleteCause::Other),
        restore_no_space(),
        restore_not_started(IncompleteCause::Other),
        restore_foreign::screen(),
    ];
    v.dedup();
    v
}

/// `storeUpgrade.restore.foreign.*` (MG, Q93 / Q92 v2.1 copy): the live
/// wallet fails the restore's lineage test. Copy data for the restore flow;
/// besides Keep the screen has Report a problem (with [`ISSUES_HINT`]) and
/// Quit, and Keep is not the default focus.
pub mod restore_foreign {
    use super::{Button, Line, ScreenCopy, button};

    pub const TITLE: Line = super::line(
        "storeUpgrade.restore.foreign.title",
        "These wallet files don't match the restore",
    );
    pub const TEXT: Line = super::line(
        "storeUpgrade.restore.foreign.text",
        "DashPay Desktop was restoring your wallet data from before the upgrade, but the wallet files now in {folder} don't match that data, so it stopped without changing them. Another version of DashPay Desktop or another program may have replaced them.",
    );
    pub const KEEP: Line = super::line(
        "storeUpgrade.restore.foreign.keep",
        "Keep the current files",
    );
    pub const KEEP_MEANING: Line = super::line(
        "storeUpgrade.restore.foreign.keepMeaning",
        "This stops the restore and opens the files in {folder} as they are now. Nothing is deleted: the wallet data saved before the upgrade, and the copy taken when the restore started, stay in the upgrade-backups folder.",
    );
    pub const QUIT: Line = super::line("storeUpgrade.restore.foreign.quit", "Quit");

    /// The screen: Keep (runs [`crate::keep_current_files`]), Report a
    /// problem, and Quit. Its hint is [`KEEP_MEANING`].
    pub fn screen() -> ScreenCopy {
        let b = |l: Line| -> Button { button(l.key, l.text) };
        ScreenCopy {
            title_key: TITLE.key,
            title: TITLE.text,
            text_key: TEXT.key,
            text: TEXT.text,
            buttons: vec![
                b(KEEP),
                button("settings.about.links.issues", "Report a problem"),
                b(QUIT),
            ],
            hint: Some((KEEP_MEANING.key, KEEP_MEANING.text)),
        }
    }
}

/// The folder name the copy names: the one the snapshot is written under.
pub const COPY_FOLDER_NAME: &str = UPGRADE_BACKUPS_DIR;
