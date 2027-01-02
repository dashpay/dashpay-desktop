// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// Settings (U-04): dw-app's display settings file, the wallets' load states, backups, the Dash
// Core imports and exports, dust protection and node information, over the fixture's `World`.
// Files are not on disk: `SettingsWorld.files` is what a typed path names, and a backup or an
// export adds its file there, so it can be inspected and read back. Not modelled: the rotation
// writing automatic backups (a scenario lists them), the contents of an export, and a sealed
// backup's crypto (the passphrase that wrapped it is kept in the clear), and the leases of a
// closed or removed wallet, which the engine revokes.

import type { AppError, AutomaticBackupFailure, BackupFileHeader, BackupSummary, CoreExportWarningName, CoreImportReport, FilePurpose, HardwareReason, ImportOptions, UiSettings, WalletFileInfo } from "../api/generated/types";
import { hasRefusedNameCharacter } from "../format/walletName";
import { defaultAutoLockSecs } from "../settings/autoLock";
import { noIdentity } from "./dashpay";
import { deviceUnlockStatus, refuseWithoutWayBack } from "./phone";
import { limitDust } from "./send";
import { fixtureTrezorAddress, type FixtureTrezor } from "./trezor";
import type { Ctx, Handlers } from "./handlers";
import { accountIdOf, emptyWallet, type FixtureGrant, type FixtureWallet, type World } from "./scenarios";
import { walletIdOf } from "./vault";
import { BASE58, FIXTURE_NOW, secs } from "./wallet";

/** dw-app's `settings.rs` defaults and bounds (a computer's; a phone's Auto-Lock is fixture/phone.ts's). */
export const DEFAULT_UI_SETTINGS: UiSettings = {
  theme: null,
  unit: "dash",
  decimalDigits: 2,
  autohideBalance: false,
  autoLockSecs: defaultAutoLockSecs(false),
  subtractFeeByDefault: false,
  retainBlockFilters: false,
  // dw-app's default is On; the fixture keeps Auto so every scenario's sidebar stays as it was,
  // and a scenario about masternodes turns it on.
  masternodesItem: "auto",
  masternodesTab: "myMasternodes",
  preReleaseNoticeDismissed: false,
  language: null,
  checkUpdatesAutomatically: false,
  updateChannel: "stable",
  giftCardsNetworks: [],
  ctxGiftCardsNetworks: [],
  bitrefillGiftCardsNetworks: [],
  // dw-app turns CardsRelay on for testnet; the fixture, testnet by default, keeps it off so every
  // scenario's sidebar stays as it was, and e2e/cardsrelay.spec.ts turns it on.
  cardsrelayGiftCardsNetworks: [],
  walletConnectNetworks: [],
  experimentalOverrides: {},
  homeShortcuts: {},
};
const MAX_AUTO_LOCK_SECS = 86_400;
const overridesOk = (map: Record<string, Record<string, boolean> | undefined> | undefined) => {
  if (!map) return true;
  const entries = Object.entries(map);
  return (
    entries.length <= 32 &&
    entries.every(
      ([net, features]) =>
        /^[a-z0-9](?:[a-z0-9-]{0,70}[a-z0-9])?$/.test(net) &&
        features !== undefined &&
        Object.keys(features).length <= 64 &&
        Object.keys(features).every((k) => /^[A-Za-z0-9]{1,64}$/.test(k)),
    )
  );
};
/** dw-app `settings.rs`: at most 8 shortcuts for each of at most 256 wallets, ids of 1–64 letters or digits. */
const shortcutsOk = (map: Record<string, string[]>) =>
  Object.keys(map).length <= 256 &&
  Object.entries(map).every(([wallet, ids]) => /^[0-9a-f]{1,64}$/.test(wallet) && ids.length <= 8 && ids.every((id) => /^[A-Za-z0-9]{1,64}$/.test(id)));
/** The language tags `settings.rs` accepts: narrower than BCP 47. A 2–3 letter language, subtags of
 * 1–8 letters or digits, and each single-character subtag followed by a longer one. */
export function isLanguageTag(tag: string): boolean {
  if (tag.length > 35) return false;
  const [lang, ...subtags] = tag.split("-");
  if (!/^[A-Za-z]{2,3}$/.test(lang)) return false;
  let openSingleton = false;
  for (const p of subtags) {
    if (!/^[A-Za-z0-9]{1,8}$/.test(p) || (p.length === 1 && openSingleton)) return false;
    openSingleton = p.length === 1;
  }
  return !openSingleton;
}
const MAX_KEEP = 10;
const MAX_DUST = 1_000_000;

/** The fixture's data root and the network's backup directory in it. */
export const FIXTURE_DATA_DIR = "/home/user/.local/share/dashwallet";
export const FIXTURE_BACKUP_DIR = `${FIXTURE_DATA_DIR}/testnet/backups`;
/** The folder `open_logs_directory` names. */
export const FIXTURE_LOGS_DIR = `${FIXTURE_DATA_DIR}/logs`;
/** Files the Wallets tab's imports can name (D19: a typed path). */
export const FIXTURE_FILES = {
  dumpwallet: "/home/user/Documents/dash-core-dumpwallet.txt",
  walletDat: "/home/user/Documents/core-sqlite-wallet.dat",
  walletDatBdb: "/home/user/Documents/core-berkeley-wallet.dat",
  walletDatBdbLocked: "/home/user/Documents/core-berkeley-locked.dat",
  /** Legacy wallet.dat files the import reads and refuses on purpose (#81 item 1). */
  walletDatTooLarge: "/home/user/Documents/core-mixing-for-years.dat",
  walletDatTwoAccounts: "/home/user/Documents/core-two-accounts.dat",
  walletDatNonHd: "/home/user/Documents/core-non-hd.dat",
  psbt: "/home/user/Documents/unsigned-payment.psbt",
  unknown: "/home/user/Documents/shopping-list.txt",
  mainnetDump: "/home/user/Documents/mainnet-dumpwallet.txt",
};
/** The passphrase of FIXTURE_FILES.walletDat (Dash Core's `encryptwallet`). */
export const CORE_WALLET_PASSPHRASE = "core-wallet-pass";

/** A file a path names: what `inspect_wallet_file` detects, and what reading it gives. */
export interface FixtureFile {
  info: WalletFileInfo;
  /** A backup's or an encrypted wallet.dat's passphrase. */
  passphrase?: string;
  /** A backup's wallets and their phrases (`null`: watch-only). */
  wallets?: { walletId: string; name: string; phrase: string | null; hasMnemonic?: boolean }[];
  automatic?: boolean;
  /** A wallet.dat read and refused on purpose: inspecting it fails with this code. */
  refusal?: "compat.not_flushed" | "compat.too_many_plain_keys" | "compat.wallet_too_large" | "compat.extra_hd_account" | "compat.no_hd_chain";
  /** What a Dash Core import reports for it. */
  report?: Pick<CoreImportReport, "labelsImported" | "labelsNotImported" | "keysNotImported" | "scriptsNotImported"> & Partial<Pick<CoreImportReport, "p2pkOmission">>;
}

export interface SettingsWorld {
  trezorPairedAt?: number;
  /** A Model One that asks the computer for its PIN or passphrase (trezor.ts). */
  trezor?: FixtureTrezor;
  /** The path of the account the Trezor just confirmed, and of each one added. */
  trezorPairedPath?: string;
  trezorPaths?: Record<string, string | null>;
  /** `open_backup_directory` calls the fixture took (it opens nothing). */
  foldersOpened?: number;
  /** No automatic backup has created the backup folder yet (a pruned last backup leaves it). */
  backupFolderMissing?: boolean;
  /** `open_backup_directory` finds the folder but no file manager opens it. */
  folderOpenFails?: boolean;
  /** What a phone's share sheet did with a backup or Core export (`shared`). Unset: as the platform
   * answers when the user shares (iOS `true`, Android `null`, a computer `null`). */
  shareOutcome?: boolean | null;
  /** Paths of backups another vault wrote. */
  foreign?: string[];
  /** The backup folder can't be read. */
  backupsUnread?: boolean;
  /** `<data root>/settings.json` (U-04 D2). */
  ui: UiSettings;
  /** Registered wallets `unload_wallet` closed: still in `World.wallets`, but every
   * wallet-scoped command answers `wallet_not_found` for them (`isClosed`). */
  closed: string[];
  /** Why the next `unload_wallet` is refused (DEC-1046, E1 r2): a shielded payment is still being
   * confirmed, or a wallet is still opening. `null`: it closes. */
  unloadRefusal: "unresolved" | "opening" | null;
  /** Why the next `remove_wallet` is refused (Q86 Q-PURGE C2): its `shieldedHold` reason, or
   * `keysRemoved` for the last check's refusal, with none, after the seed was deleted. `null`: it
   * removes. */
  removeRefusal: "inFlight" | "carriedOver" | "keysRemoved" | null;
  /** Wallets left out of the load-on-startup list. */
  notAtStartup: string[];
  backups: BackupSummary[];
  /** Wallets whose latest automatic backup failed (`automatic_backup_failures`). */
  backupFailures: AutomaticBackupFailure[];
  keep: number;
  /** Spend unconfirmed change (QT-065). */
  spendUnconfirmedChange: boolean;
  /** Dust protection in duffs; null: off (QT-075). */
  dust: number | null;
  files: Record<string, FixtureFile>;
  /** Wallets whose phrase Dash Core cannot rebuild (`core_mnemonic_compatibility`). */
  coreIncompatible: string[];
}

const dumpInfo = (mainnet: boolean): WalletFileInfo => ({
  kind: "dumpWallet",
  network: mainnet ? { kind: "mainnet", dirName: "mainnet", unitName: "DASH" } : { kind: "testnet", dirName: "testnet", unitName: "tDASH" },
  hasMnemonic: true,
  hasHdSeed: true,
  hasXprv: false,
  looseKeyCount: 2,
  scriptCount: 0,
  labelCount: 3,
});

export function newSettingsWorld(): SettingsWorld {
  return {
    ui: { ...DEFAULT_UI_SETTINGS },
    closed: [],
    unloadRefusal: null,
    removeRefusal: null,
    notAtStartup: [],
    backups: [],
    backupFailures: [],
    keep: 5,
    spendUnconfirmedChange: true,
    dust: 100,
    coreIncompatible: [],
    files: {
      [FIXTURE_FILES.dumpwallet]: { info: dumpInfo(false), report: { labelsImported: 3, labelsNotImported: 0, keysNotImported: 2, scriptsNotImported: 0 } },
      [FIXTURE_FILES.mainnetDump]: { info: dumpInfo(true) },
      [FIXTURE_FILES.walletDat]: {
        info: { kind: "walletDatSqlite", encrypted: true, hasMnemonic: true },
        passphrase: CORE_WALLET_PASSPHRASE,
        report: { labelsImported: 1, labelsNotImported: 0, keysNotImported: 0, scriptsNotImported: 1 },
      },
      [FIXTURE_FILES.walletDatBdb]: { info: { kind: "walletDatBdb", encrypted: false } },
      [FIXTURE_FILES.walletDatBdbLocked]: {
        info: { kind: "walletDatBdb", encrypted: true },
        passphrase: CORE_WALLET_PASSPHRASE,
      },
      [FIXTURE_FILES.walletDatTooLarge]: { info: { kind: "walletDatBdb", encrypted: true }, refusal: "compat.wallet_too_large" },
      [FIXTURE_FILES.walletDatTwoAccounts]: { info: { kind: "walletDatBdb", encrypted: false }, refusal: "compat.extra_hd_account" },
      [FIXTURE_FILES.walletDatNonHd]: { info: { kind: "walletDatBdb", encrypted: false }, refusal: "compat.no_hd_chain" },
      [FIXTURE_FILES.psbt]: { info: { kind: "psbt" } },
      [FIXTURE_FILES.unknown]: { info: { kind: "unknown" } },
    },
  };
}

/** The backup a first run restores from (onboarding's Restore from a file). */
export const FIXTURE_RESTORE_BACKUP = "/home/user/Documents/Main and Savings.dwbackup";
export const FIXTURE_RESTORE_BACKUP_PASSPHRASE = "backup-pass";

/** A manual backup of `wallets` at FIXTURE_RESTORE_BACKUP. */
export function withRestoreBackup(s: SettingsWorld, wallets: NonNullable<FixtureFile["wallets"]>): SettingsWorld {
  s.files[FIXTURE_RESTORE_BACKUP] = backupFile(wallets, FIXTURE_RESTORE_BACKUP_PASSPHRASE, secs(FIXTURE_NOW) - 30 * 86_400, false);
  return s;
}

/** A share sheet's answer as dw-app reports it (`SettingsWorld.shareOutcome`). */
function sharedAnswer(world: World): boolean | null {
  if (world.settings.shareOutcome !== undefined) return world.settings.shareOutcome;
  return world.phone?.os === "ios" ? true : null;
}

/** Two automatic backups of the first wallet, newest first (Backups tab). */
export function withAutomaticBackups(s: SettingsWorld, walletId: string, phrase: string, passphrase: string): SettingsWorld {
  for (const [i, minutes] of [0, 1440].entries()) {
    const createdAt = secs(FIXTURE_NOW) - 3600 - minutes * 60;
    const path = `${FIXTURE_BACKUP_DIR}/Main-auto-${i + 1}.dwbackup`;
    s.backups.push({ path, walletId, createdAt, sizeBytes: 3_187 + i, automatic: true, shared: null });
    s.files[path] = backupFile([{ walletId, name: "Main", phrase }], passphrase, createdAt, true);
  }
  return s;
}

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });
/** The engine's refusal of every way to add a wallet but its recovery phrase while RESTORED is set (Q107 C1). */
export const restoreOnly = () => fail("restore_only", "the wallet data is a restore not yet synced; reconnect a hardware wallet or restore a software wallet from its recovery phrase");

function backupFile(wallets: NonNullable<FixtureFile["wallets"]>, passphrase: string, createdAt: number, automatic: boolean): FixtureFile {
  return {
    info: { kind: "dwBackup", network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, walletCount: wallets.length, createdAt, formatVersion: 1 },
    passphrase,
    wallets,
    automatic,
  };
}

/** 1-64 characters after trimming, no control characters, as `import_*` checks a name. */
function checkName(name: string | null): string | null {
  if (name === null) return null;
  const t = name.trim();
  const chars = [...t].length; // code points, as dw-app counts them
  if (chars < 1 || chars > 64 || hasRefusedNameCharacter(t)) throw fail("invalid_argument", "a wallet name is 1 to 64 characters");
  return t;
}

/** First unused `"Wallet N"` among wallets other than `walletId`, matching `dw-engine::clear_default_name`. */
function clearDefaultName(world: World, walletId: string): string {
  const used = new Set(world.wallets.filter((x) => x.summary.walletId !== walletId).map((x) => x.summary.name));
  for (let n = 1; ; n++) {
    const candidate = `Wallet ${n}`;
    if (!used.has(candidate)) return candidate;
  }
}

/** A key the engine would derive: base58 digits drawn from `seed` (not a real key). */
function fakeKey(prefix: string, seed: string): string {
  let h = 0x2f6b9d1;
  return (
    prefix +
    Array.from({ length: 107 }, (_, i) => {
      h = Math.imul(h ^ seed.charCodeAt(i % seed.length), 0x01000193) >>> 0;
      return BASE58[h % 58];
    }).join("")
  );
}

const FIRST_TREZOR_PATH = "m/44'/1'/0'";
export const fixtureTrezorXpub = (path = FIRST_TREZOR_PATH) => fakeKey("tpub", path === FIRST_TREZOR_PATH ? "device" : `device ${path}`);

export interface SettingsDeps {
  wallet(w: World, walletId: string): FixtureWallet;
  /** An unused grant of the wallet, of one of `kinds`, its key usable. */
  grant(w: World, id: string, walletId: string, kinds: ("wipe" | "revealSecret")[]): FixtureGrant | null;
  useGrant(w: World, id: string): void;
  dpnsOf(w: World, walletId: string): string | null;
}

export function settingsHandlers({ wallet, grant, useGrant, dpnsOf }: SettingsDeps): Handlers {
  const network = (w: World) => w.launch.network.dirName;
  /** No data key: what the vault answers a call that needs it. */
  const needKey = (w: World) => {
    if (w.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (w.lock.state === "locked") throw fail("vault.locked", "vault locked");
    if (w.lock.state === "unlockedMixingOnly") throw fail("vault.mixing_only", "vault unlocked for mixing only");
  };
  /** Registers a wallet an import or a restore made, its secrets in the vault. */
  const register = (ctx: Ctx, walletId: string, name: string | null, phrase: string | null, trezor = false, hasMnemonic = true) => {
    const { world } = ctx;
    if (world.wallets.some((x) => x.summary.walletId === walletId)) throw fail("wallet_already_exists", "wallet already exists");
    const w = emptyWallet(walletId, name ?? `Wallet ${world.wallets.length + 1}`, name);
    if (phrase === null) {
      w.summary = { ...w.summary, watchOnly: true, trezor, hasMnemonic: false, canHaveAccounts: false };
      const account = noIdentity();
      account.status = { kind: "noIdentity", reason: "watchOnly" };
      account.startup = { ...account.startup, startup: "notRun", readOnly: true, finishedAt: null };
      (world.dashpayOf ??= {})[walletId] = account;
    } else {
      w.summary = { ...w.summary, hasMnemonic };
      world.phrases[walletId] = phrase;
      world.lock = { ...world.lock, walletsWithSecrets: [...new Set([...world.lock.walletsWithSecrets, walletId])].sort() };
    }
    world.wallets.push(w);
    ctx.emit({ kind: "walletCreated", network: network(world), walletId });
    return walletId;
  };
  const unchosenPathError = () => fail("invalid_argument", "path must be chosen through the file dialog");
  const isChosen = (w: World, path: string, allowed: readonly FilePurpose[]) =>
    w.tools.files.chosen.some((c) => c.path === path && allowed.includes(c.purpose));
  const recordListedBackup = (w: World, path: string) => {
    if (!w.tools.files.listedBackups.includes(path)) w.tools.files.listedBackups.push(path);
  };
  const requireChosenOrListedBackup = (w: World, path: string) => {
    if (!path) throw unchosenPathError();
    if (isChosen(w, path, ["walletFile", "walletBackup"])) return;
    if (w.tools.files.listedBackups.includes(path) && w.settings.files[path] && path.startsWith(`${FIXTURE_BACKUP_DIR}/`)) {
      const name = path.slice(FIXTURE_BACKUP_DIR.length + 1);
      try {
        if (backupDestination(name) === path) return;
      } catch {
        // Fall through to refusal.
      }
    }
    throw unchosenPathError();
  };
  const requireChosenWalletFile = (w: World, path: string) => {
    if (!path || !isChosen(w, path, ["walletFile"])) throw unchosenPathError();
  };
  const file = (w: World, path: string, code: AppError["code"]) => {
    const f = w.settings.files[path];
    if (!f) throw fail(code, `${path}: no such file`);
    return f;
  };
  /** A Dash Core import of `path`: the wallet it registers, with a phrase only the fixture knows. */
  const coreImport = (ctx: Ctx, path: string, options: ImportOptions, f: FixtureFile | null): CoreImportReport => {
    needKey(ctx.world);
    const name = checkName(options.name);
    const walletId = register(ctx, walletIdOf(`core-import ${path}`), name, `core import of ${path}`, false, !!f && (!("hasMnemonic" in f.info) || f.info.hasMnemonic));
    return { walletId, labelsImported: 0, labelsNotImported: 0, keysNotImported: 0, scriptsNotImported: 0, p2pkOmission: null, ...f?.report, coreCompatSeed: true };
  };
  const warnings = (w: World, walletId: string): CoreExportWarningName[] =>
    w.settings.coreIncompatible.includes(walletId) ? ["mnemonicNotCoreCompatible"] : [];

  return {
    ui_settings: (_, { world }) => world.settings.ui,
    set_ui_settings: ({ settings }, { world }) => {
      if (settings.decimalDigits < 2 || settings.decimalDigits > 8) throw fail("invalid_argument", "decimal digits must be 2 to 8");
      if (settings.autoLockSecs !== null && (settings.autoLockSecs < 1 || settings.autoLockSecs > MAX_AUTO_LOCK_SECS))
        throw fail("invalid_argument", "auto lock must be 1 s to 24 hours");
      if (settings.language !== null && !isLanguageTag(settings.language)) throw fail("invalid_argument", "language must be a BCP 47 tag");
      if (!overridesOk(settings.experimentalOverrides)) throw fail("invalid_argument", "experimental overrides must use valid network and feature keys");
      if (!shortcutsOk(settings.homeShortcuts)) throw fail("invalid_argument", "home shortcuts must be at most 8 known ids per wallet");
      world.settings.ui = {
        ...settings,
        walletConnectNetworks: settings.walletConnectNetworks.filter((n) => n === "mainnet" || n === "testnet"),
      };
      return world.settings.ui;
    },

    // Wallets (QT-101, IOS-110)
    wallet_load_states: (_, { world }) =>
      world.wallets.map(({ summary: s }) => {
        const loaded = !world.settings.closed.includes(s.walletId);
        return {
          walletId: s.walletId,
          name: s.name,
          customName: s.customName,
          dpnsUsername: loaded ? dpnsOf(world, s.walletId) : null,
          loaded,
          loadOnStartup: !world.settings.notAtStartup.includes(s.walletId),
          watchOnly: s.watchOnly,
          trezor: s.trezor,
          trezorPath: s.trezor ? (s.walletId in (world.settings.trezorPaths ?? {}) ? world.settings.trezorPaths![s.walletId] : FIRST_TREZOR_PATH) : null,
          account: s.account,
        };
      }),
    load_wallet: ({ walletId }, ctx) => {
      const s = ctx.world.settings;
      if (!ctx.world.wallets.some((x) => x.summary.walletId === walletId)) throw fail("wallet_not_found", `wallet not found: ${walletId}`);
      if (s.closed.includes(walletId)) {
        s.closed = s.closed.filter((id) => id !== walletId);
        ctx.emit({ kind: "walletLoadChanged", network: network(ctx.world), walletId, loaded: true });
      }
      return null;
    },
    unload_wallet: ({ walletId }, ctx) => {
      const s = ctx.world.settings;
      if (s.closed.includes(walletId)) return null;
      wallet(ctx.world, walletId);
      if (s.unloadRefusal === "unresolved") throw fail("shielded_spend_unresolved", "a shielded spend of this wallet is not resolved yet");
      if (s.unloadRefusal === "opening") throw fail("wallet", "a wallet is still opening; close the network once it is open");
      s.closed = [...s.closed, walletId];
      ctx.emit({ kind: "walletLoadChanged", network: network(ctx.world), walletId, loaded: false });
      return null;
    },
    set_load_on_startup: ({ walletId, loadOnStartup }, { world }) => {
      if (!world.wallets.some((x) => x.summary.walletId === walletId)) throw fail("wallet_not_found", `wallet not found: ${walletId}`);
      const rest = world.settings.notAtStartup.filter((id) => id !== walletId);
      const notAtStartup = loadOnStartup ? rest : [...rest, walletId];
      if (world.wallets.every((x) => notAtStartup.includes(x.summary.walletId))) throw fail("last_startup_wallet", "at least one wallet opens at start");
      world.settings.notAtStartup = notAtStartup;
      return null;
    },
    rename_wallet: ({ walletId, name }, { world }) => {
      const w = wallet(world, walletId);
      if (name.trim() === "") {
        w.summary = { ...w.summary, name: clearDefaultName(world, walletId), customName: null };
        return null;
      }
      const valid = checkName(name)!;
      w.summary = { ...w.summary, name: valid, customName: valid };
      return null;
    },
    add_account: ({ walletId, name }, ctx) => {
      const { world } = ctx;
      const of = wallet(world, walletId).summary;
      needKey(world);
      if (of.account || !of.hasMnemonic || of.watchOnly) throw fail("no_accounts", "this wallet cannot have accounts");
      const custom = name === null ? null : checkName(name);
      const numbers = new Map(world.wallets.filter((w) => w.summary.account?.walletId === walletId).map((w) => [w.summary.account!.index, w]));
      let index = 1;
      while (numbers.has(index)) index++;
      const used = [...numbers].filter(([, w]) => w.rows.length > 0).map(([i]) => i);
      if (index > Math.max(0, ...used) + 3) throw fail("empty_accounts", "the wallet's last accounts are still empty");
      const added = emptyWallet(accountIdOf(walletId, index), custom ?? `Account ${index + 1}`, custom);
      added.summary = { ...added.summary, canHaveAccounts: false, account: { walletId, index, walletName: of.customName ?? of.name } };
      world.wallets.push(added);
      world.lock = { ...world.lock, walletsWithSecrets: [...world.lock.walletsWithSecrets, added.summary.walletId].sort() };
      ctx.emit({ kind: "walletCreated", network: network(world), walletId: added.summary.walletId });
      return added.summary.walletId;
    },
    remove_wallet: ({ walletId, grantId, accounts: named }, ctx) => {
      const { world } = ctx;
      wallet(world, walletId);
      const accounts = world.wallets.map((x) => x.summary).filter((s) => s.account?.walletId === walletId);
      const closed = accounts.find((s) => world.settings.closed.includes(s.walletId));
      if (accounts.map((s) => s.walletId).sort().join() !== [...named].sort().join()) throw fail("accounts_changed", "the wallet's accounts are not the ones that were named");
      if (closed) throw fail("account_closed", `account ${closed.walletId} is closed`);
      if (!grant(world, grantId, walletId, ["wipe"])) throw fail("vault.grant_invalid", "grant invalid");
      const held = world.settings.removeRefusal;
      if (held === "keysRemoved") {
        useGrant(world, grantId);
        delete world.phrases[walletId];
        world.lock = { ...world.lock, walletsWithSecrets: world.lock.walletsWithSecrets.filter((id) => id !== walletId) };
        throw fail("shielded_spend_unresolved", "a shielded payment is still being confirmed");
      }
      if (held) throw fail("shielded_spend_unresolved", "a shielded payment from this wallet may still be going through", { kind: "shieldedHold", reason: held });
      useGrant(world, grantId);
      const gone = new Set([walletId, ...accounts.map((s) => s.walletId)]);
      world.wallets = world.wallets.filter((x) => !gone.has(x.summary.walletId));
      delete world.phrases[walletId];
      if (world.phraseBackups) delete world.phraseBackups[walletId];
      world.lock = { ...world.lock, walletsWithSecrets: world.lock.walletsWithSecrets.filter((id) => !gone.has(id)) };
      world.settings.closed = world.settings.closed.filter((id) => id !== walletId);
      world.settings.notAtStartup = world.settings.notAtStartup.filter((id) => id !== walletId);
      // As the engine: the only wallet on the startup list hands it to the first open one.
      const left = world.wallets.map((x) => x.summary.walletId);
      if (left.length > 0 && left.every((id) => world.settings.notAtStartup.includes(id))) {
        const next = left.find((id) => !world.settings.closed.includes(id)) ?? left[0];
        world.settings.notAtStartup = world.settings.notAtStartup.filter((id) => id !== next);
      }
      ctx.emit({ kind: "walletRemoved", network: network(world), walletId });
      return null;
    },
    trezor_account: ({ path }, { world }) => {
      const at = path ?? FIRST_TREZOR_PATH;
      const refuse = (reason: HardwareReason) => fail("hardware", reason, { kind: "hardware", reason });
      if (!/^m(\/\d{1,10}'?){1,6}$/.test(at) || at.split("/").some((step) => parseInt(step, 10) >= 2 ** 31)) throw refuse("invalidPath");
      const standard = /^m\/44'\/1'\/(\d+)'$/.exec(at);
      const prompts = world.settings.trezor?.prompts === true;
      if (!standard || Number(standard[1]) > 100) {
        if (!prompts) throw refuse("forbiddenPath");
      } else if (prompts) throw refuse("safety");
      world.settings.trezorPairedAt = Date.now();
      world.settings.trezorPairedPath = at;
      return { xpub: fixtureTrezorXpub(at), firstAddress: fixtureTrezorAddress() };
    },
    import_trezor_account: ({ xpub }, ctx) => {
      const paired = ctx.world.settings.trezorPairedAt;
      delete ctx.world.settings.trezorPairedAt;
      if (paired === undefined || Date.now() - paired >= 600_000) throw fail("hardware", "pairing expired", { kind: "hardware", reason: "pairingExpired" });
      const path = ctx.world.settings.trezorPairedPath ?? FIRST_TREZOR_PATH;
      if (xpub !== fixtureTrezorXpub(path)) throw fail("hardware", "wrong account", { kind: "hardware", reason: "mismatch" });
      const id = walletIdOf(`xpub ${xpub}`);
      const existing = ctx.world.wallets.find((w) => w.summary.walletId === id);
      // As the engine: a watch-only wallet of a later account is not paired in place.
      const inPlace = existing?.summary.trezor || path.endsWith("/0'");
      if (existing?.summary.watchOnly && inPlace && !ctx.world.settings.closed.includes(id)) existing.summary.trezor = true;
      else register(ctx, id, null, null, true);
      (ctx.world.settings.trezorPaths ??= {})[id] = path;
      return id;
    },
    import_watch_only: ({ xpub, options }, ctx) => {
      if (ctx.world.restored) throw restoreOnly();
      const x = xpub.trim();
      if (!/^tpub[1-9A-HJ-NP-Za-km-z]{100,}$/.test(x)) throw fail("invalid_xpub", "not a testnet account xpub");
      if (options.lookahead !== null && (options.lookahead < 1 || options.lookahead > 1000)) throw fail("invalid_argument", "lookahead must be 1 to 1000");
      return register(ctx, walletIdOf(`xpub ${x}`), checkName(options.name), null);
    },
    account_xpub: ({ walletId, account }, { world }) => {
      wallet(world, walletId);
      return { account, derivationPath: (account === 0 && world.settings.trezorPaths?.[walletId]) || `m/44'/1'/${account}'`, xpub: fakeKey("tpub", `${walletId}/${account}`) };
    },

    // Backups (QT-110, QT-116)
    backup_wallet: ({ walletId, fileName, backupPassphrase }, { world }) => {
      const destPath = backupDestination(fileName);
      const w = wallet(world, walletId);
      if (w.summary.watchOnly) throw fail("not_implemented", "a watch-only wallet has nothing to back up");
      let passphrase: string;
      if (world.lock.encrypted) {
        if (backupPassphrase !== null) throw fail("invalid_argument", "an encrypted vault's backup uses its passphrase");
        if (world.lock.state !== "unlocked") throw fail("backup.vault_locked", "the vault is locked");
        passphrase = world.passphrase;
      } else {
        if (backupPassphrase === null) throw fail("backup.passphrase_required", "an unencrypted vault's backup needs a passphrase");
        if (backupPassphrase === "") throw fail("invalid_argument", "the backup passphrase is empty");
        passphrase = backupPassphrase;
      }
      if (world.settings.files[destPath]) throw fail("backup.destination_unwritable", `${destPath} exists`);
      const createdAt = secs(FIXTURE_NOW);
      world.settings.files[destPath] = backupFile([{ walletId, name: w.summary.name, phrase: world.phrases[walletId] ?? null }], passphrase, createdAt, false);
      recordListedBackup(world, destPath);
      world.settings.backups.push({ path: destPath, walletId, createdAt, sizeBytes: 3_204, automatic: false, shared: null });
      return { path: destPath, walletId, createdAt, sizeBytes: 3_204, automatic: false, shared: sharedAnswer(world) };
    },
    restore_backup: ({ path, passphrase }, ctx) => {
      const { world } = ctx;
      if (world.restored) throw restoreOnly();
      requireChosenOrListedBackup(world, path);
      refuseWithoutWayBack(world);
      const f = file(world, path, "io");
      if (f.info.kind !== "dwBackup" || !f.wallets) throw fail("backup.corrupt", "not a backup");
      if (f.info.network?.dirName !== network(world)) throw fail("backup.network_mismatch", "a backup of another network");
      needKey(world);
      if (passphrase === null) throw fail("backup.passphrase_required", "the backup needs its passphrase");
      if (passphrase !== f.passphrase) throw fail("backup.wrong_passphrase", "wrong backup passphrase");
      // An open wallet without its keys here takes them.
      const holds = (id: string) => world.wallets.some(({ summary: s }) => s.walletId === id && (!s.watchOnly || world.settings.closed.includes(id)));
      const known = f.wallets.find((b) => holds(b.walletId));
      if (known) throw fail("backup.already_exists", "the wallet already exists", { kind: "wallet", walletId: known.walletId });
      return f.wallets.map((b) => {
        const open = world.wallets.find((w) => w.summary.walletId === b.walletId);
        if (!open) return register(ctx, b.walletId, b.name, b.phrase, false, b.hasMnemonic);
        open.summary = { ...open.summary, watchOnly: false, hasMnemonic: b.hasMnemonic !== false };
        ctx.emit({ kind: "walletCreated", network: network(world), walletId: b.walletId });
        return b.walletId;
      });
    },
    automatic_backups: ({ walletId }, { world }) => {
      const listed = world.settings.backups
        .filter((b) => b.automatic && (walletId === null || b.walletId === walletId))
        .toSorted((a, b) => b.createdAt - a.createdAt);
      for (const b of listed) recordListedBackup(world, b.path);
      return listed;
    },
    backups: (_, { world }) => {
      if (world.settings.backupsUnread) throw fail("io", "fixture: the backup folder can't be read");
      const listed = world.settings.backups.toSorted((a, b) => b.createdAt - a.createdAt);
      for (const b of listed) recordListedBackup(world, b.path);
      return listed;
    },
    share_backup: ({ path }, { world }) => {
      if (world.lock.state !== "unlocked") throw fail("vault.locked", "the vault is locked");
      const there = world.settings.backups.some((b) => b.path === path);
      if (!there || !world.tools.files.listedBackups.includes(path)) throw fail("invalid_argument", "path must be chosen through the file dialog");
      const { passphrase } = world.settings.files[path] ?? world;
      const pin = deviceUnlockStatus(world).protected;
      return { shared: sharedAnswer(world), opensWith: pin || world.settings.foreign?.includes(path) ? "own" : passphrase === world.passphrase ? "today" : "earlier" };
    },
    automatic_backup_failures: (_, { world }) =>
      world.settings.backupFailures.filter((f) => world.wallets.some((w) => w.summary.walletId === f.walletId)),
    backup_directory: () => FIXTURE_BACKUP_DIR,
    open_backup_directory: (_, { world }) => {
      if (world.settings.backupFolderMissing) throw fail("app.backup_folder_missing", "fixture: the backup folder is missing");
      if (world.settings.folderOpenFails) throw fail("app.folder_open", "fixture: the file manager did not open");
      world.settings.foldersOpened = (world.settings.foldersOpened ?? 0) + 1;
      return null;
    },
    backup_policy: (_, { world }) => ({ keep: world.settings.keep, directory: FIXTURE_BACKUP_DIR }),
    set_backup_policy: ({ keep }, { world }) => {
      if (!Number.isInteger(keep) || keep < 0 || keep > MAX_KEEP) throw fail("invalid_argument", "keep 0 to 10 backups");
      const s = world.settings;
      s.keep = keep;
      if (keep === 0) s.backupFailures = [];
      // Deletes nothing: the engine prunes a wallet at its next automatic backup (D47).
      return { keep, directory: FIXTURE_BACKUP_DIR };
    },
    read_backup_header: ({ path }, { world }) => {
      requireChosenOrListedBackup(world, path);
      const f = file(world, path, "io");
      if (f.info.kind !== "dwBackup" || !f.wallets) throw fail("backup.corrupt", "not a backup");
      const header: BackupFileHeader = {
        format: "dwbackup",
        formatVersion: f.info.formatVersion,
        network: f.info.network?.dirName ?? "unknown",
        createdAt: f.info.createdAt,
        walletIds: f.wallets.map((b) => b.walletId),
        automatic: f.automatic ?? false,
        appVersion: world.launch.appVersion,
      };
      return header;
    },

    // Dash Core imports and exports (QT-106 to QT-109)
    inspect_wallet_file: ({ path }, { world }) => {
      requireChosenOrListedBackup(world, path);
      const f = file(world, path, "compat.file_unreadable");
      if (f.refusal) throw fail(f.refusal, "fixture: refused on purpose");
      return f.info;
    },
    import_dump_wallet: ({ path, options }, ctx) => {
      if (ctx.world.restored) throw restoreOnly();
      refuseWithoutWayBack(ctx.world);
      requireChosenWalletFile(ctx.world, path);
      const f = file(ctx.world, path, "compat.file_unreadable");
      if (f.info.kind !== "dumpWallet") throw fail("compat.unsupported_format", "not a dumpwallet file");
      if (f.info.network && f.info.network.dirName !== network(ctx.world))
        throw fail("compat.network_mismatch", "keys of another network", { kind: "keysNetwork", mainnet: f.info.network.kind === "mainnet" });
      if (!f.info.hasMnemonic && !f.info.hasHdSeed && !f.info.hasXprv) throw fail("compat.no_hd_chain", "no HD chain");
      return coreImport(ctx, path, options, f);
    },
    import_wallet_dat: ({ path, walletPassphrase, options }, ctx) => {
      if (ctx.world.restored) throw restoreOnly();
      refuseWithoutWayBack(ctx.world);
      requireChosenWalletFile(ctx.world, path);
      const f = file(ctx.world, path, "compat.file_unreadable");
      if (f.info.kind !== "walletDatSqlite" && f.info.kind !== "walletDatBdb") throw fail("compat.unsupported_format", "not a wallet.dat");
      if (f.refusal) throw fail(f.refusal, "fixture: refused on purpose");
      const encrypted = f.info.kind === "walletDatSqlite" ? f.info.encrypted : f.info.encrypted === true;
      if (encrypted) {
        if (walletPassphrase === null) throw fail("compat.passphrase_required", "the wallet.dat is encrypted");
        if (walletPassphrase !== f.passphrase) throw fail("compat.wrong_passphrase", "wrong wallet.dat passphrase");
      }
      return coreImport(ctx, path, options, f);
    },
    import_key_material: ({ material, options }, ctx) => {
      if (ctx.world.restored) throw restoreOnly();
      refuseWithoutWayBack(ctx.world);
      const ok =
        material.kind === "hdSeed"
          ? /^([0-9a-f]{2}){16,64}$/i.test(material.seedHex.trim())
          : material.kind === "xprv"
            ? /^tprv[1-9A-HJ-NP-Za-km-z]{100,}$/.test(material.xprv.trim())
            : (() => {
                try {
                  const v: unknown = JSON.parse(material.json);
                  return Array.isArray(v) || (typeof v === "object" && v !== null && Array.isArray((v as { descriptors?: unknown }).descriptors));
                } catch {
                  return false;
                }
              })();
      if (!ok) throw fail("compat.invalid_key_material", `the ${material.kind} does not parse`);
      const seed = material.kind === "hdSeed" ? material.seedHex : material.kind === "xprv" ? material.xprv : material.json;
      return coreImport(ctx, `${material.kind} ${seed.trim().toLowerCase()}`, options, null);
    },
    core_mnemonic_compatibility: ({ walletId }, { world }) => {
      const w = wallet(world, walletId);
      if (w.summary.watchOnly) throw fail("compat.watch_only", "a watch-only wallet has no phrase");
      needKey(world);
      const found = warnings(world, walletId);
      return { coreCompatible: found.length === 0, warnings: found };
    },
    export_for_core: ({ walletId, format, fileName, grantId }, { world }) => {
      const destPath = backupDestination(fileName);
      const w = wallet(world, walletId);
      if (w.summary.watchOnly) throw fail("compat.watch_only", "a watch-only wallet has no keys to export");
      if (world.settings.files[destPath]) throw fail("compat.destination_unwritable", `${destPath} exists`);
      if (!grant(world, grantId, walletId, ["revealSecret"])) throw fail("vault.grant_invalid", "grant invalid");
      useGrant(world, grantId);
      world.settings.files[destPath] = format === "dumpWallet"
        ? { info: dumpInfo(false) }
        : format === "walletDat"
          ? { info: { kind: "walletDatSqlite", encrypted: false, hasMnemonic: true } }
          : { info: { kind: "unknown" } };
      return { path: destPath, format, keyCount: 62, warnings: warnings(world, walletId), shared: sharedAnswer(world) };
    },

    // Options (QT-065, QT-075, QT-138)
    spend_unconfirmed_change: (_, { world }) => world.settings.spendUnconfirmedChange,
    set_spend_unconfirmed_change: ({ on }: { on: boolean }, { world }) => {
      world.settings.spendUnconfirmedChange = on;
      return null;
    },
    dust_protection: (_, { world }) => world.settings.dust,
    set_dust_protection: ({ threshold }, { world }) => {
      if (threshold !== null && (!Number.isInteger(threshold) || threshold < 1 || threshold > MAX_DUST))
        throw fail("invalid_argument", "the dust threshold must be 1 to 1,000,000 duffs");
      world.settings.dust = threshold;
      limitDust(world);
      return null;
    },
  };
}

/** A closed wallet answers `wallet_not_found` to every wallet-scoped call (QT-101). */
export const isClosed = (w: World, walletId: string) => w.settings.closed.includes(walletId);

/** Rust's `char::is_whitespace` (Unicode White_Space): `str::trim` strips these, and only these. */
const EDGE_SPACE = /^[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]|[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]$/;

/** Resolves a bare file name inside `FIXTURE_BACKUP_DIR`, matching dw-app's `backup_destination`
 * (a UTF-8 byte limit, Rust's whitespace and Unicode control characters). */
function backupDestination(fileName: string): string {
  if (
    fileName.length === 0 ||
    new TextEncoder().encode(fileName).length > 200 ||
    EDGE_SPACE.test(fileName) ||
    fileName.startsWith(".") ||
    fileName.endsWith(".") ||
    /[/\\:]/.test(fileName) ||
    /[\u0000-\u001f\u007f-\u009f]/.test(fileName)
  ) {
    throw fail("invalid_argument", "fileName must be a bare file name without path separators");
  }
  return `${FIXTURE_BACKUP_DIR}/${fileName}`;
}
