// Settings ▸ Backups (QT-106…110, QT-116): backups, the Dash Core imports and the export for
// Dash Core, without a file chooser (D19): what is written goes into the network's backup folder
// under a generated name, what is read comes from a typed path. Import a wallet file goes on by
// what the file is (D21). Passphrases and key material stay in the call that uses them.

import { hasCode, retryAfterSecs, type Backend } from "../api/backend";
import type { AppError } from "../api/generated/commands";
import { chooseFilePath, fileErrorText } from "../app/files";
import { device } from "../app/device";
import type { BackupSummary, CoreExportFormatName, CoreExportReport, CoreExportWarningName, CoreImportReport, CoreP2pkOmission, ImportOptions, KeyMaterialInput, WalletFileInfo } from "../api/generated/types";
import { LockModel } from "../onboarding/lock";
import { failureText, Model, waitText } from "../onboarding/model";
import { passphraseProblem } from "../onboarding/passphrase";
import { t } from "../i18n";
import { exactWithUnit } from "../format/amount";
import { completeBackupReminder } from "../app/backupReminder";
import { forgetCreatedWallet } from "../app/createdWallet";
import { forgetKeepFileRead, noteKeepFileRead } from "../app/keepFile";
import { vaultCredential } from "./security";
import { nameRuleBroken, optionalName } from "./wallets";

export const FilesText = {
  backedUp: (path: string) => t("settings.backups.backedUp", { path }),
  get backupPassphraseHint() {
    return t("settings.backups.files.backupPassphraseHint");
  },
  get backupUnlocked() {
    return t("settings.backups.files.backupUnlocked");
  },
  /** QT-078. */
  get psbtFile() {
    return t("settings.backups.files.psbtFile");
  },
  get unknownFile() {
    return t("settings.backups.files.unknownFile");
  },
  otherNetwork: (name: string) => t("onboarding.file.otherNetwork", { network: name }),
  get emptyBackup() {
    return t("settings.backups.files.emptyBackup");
  },
  restored: (n: number) => t("settings.backups.files.restored", { count: n }),
  /** QT-107. */
  imported: (labels: number) => t("settings.backups.files.imported", { count: labels }),
  keysNotImported: (n: number) => t("settings.backups.files.keysNotImported", { count: n }),
  labelsNotImported: (n: number) => t("settings.backups.files.labelsNotImported", { count: n }),
  scriptsNotImported: (n: number) => t("settings.backups.files.scriptsNotImported", { count: n }),
  /** QT-108. */
  get invalidSeedHex() {
    return t("settings.backups.files.invalidSeedHex");
  },
  get invalidXprv() {
    return t("settings.backups.files.invalidXprv");
  },
  get invalidDescriptors() {
    return t("settings.backups.files.invalidDescriptors");
  },
  /** QT-109. */
  exported: (keys: number, path: string) =>
    device.info.capabilities.fileManager
      ? t("settings.backups.files.exportedFile", { keys: String(keys), path })
      : t("settings.backups.files.exportedShare", { keys: String(keys) }),
  get exportWarning() {
    return t("settings.backups.files.exportWarning");
  },
  /** dashpay/dash#8692. */
  get alsoInCore() {
    return t("settings.backups.files.alsoInCore");
  },
  /** D30, D47: a lower count deletes files at each wallet's next automatic backup, not when it is saved. */
  get keepTitle() {
    return t("settings.backups.files.keepTitle");
  },
  /** Only what the engine's prune guarantees (D46): each wallet keeps its newest `keep` as they
   * are when it prunes. A backup written since the list was read counts among those, so a listed
   * one can go that the list says stays: `shown`, the count by the list, is an estimate. */
  keepDeletes: (keep: number, shown: number | null, dir?: string | null) => {
    if (!dir) {
      if (shown === null) return t("settings.backups.files.keepCountDefault", { count: keep });
      return shown === 0 ? t("settings.backups.files.keepCountDefaultShownNone", { count: keep }) : t("settings.backups.files.keepCountDefaultShown", { count: keep, shown: String(shown) });
    }
    if (shown === null) return t("settings.backups.files.keepCount", { count: keep, dir });
    return shown === 0 ? t("settings.backups.files.keepCountShownNone", { count: keep, dir }) : t("settings.backups.files.keepCountShown", { count: keep, dir, shown: String(shown) });
  },
  keepConfirm: (keep: number) => t("settings.backups.files.keepConfirm", { count: keep }),
  warnings: {
    get mnemonicNotCoreCompatible() {
      return t("settings.backups.files.warningMnemonicNotCoreCompatible");
    },
    get coinJoinAccountNotScannedByLegacyCore() {
      return t("settings.backups.files.warningCoinJoinLegacy");
    },
  } satisfies Record<CoreExportWarningName, string>,
};

// ---------------------------------------------------------------------------- file names (D19)

const pad = (n: number) => String(n).padStart(2, "0");

/** The longest stem: with the time and the longest suffix, well inside the backend's 200-byte name. */
const MAX_STEM = 64;

/** Letters, digits, `-` and `_`; anything else becomes `-`. At most `MAX_STEM` characters (one
 * character can normalize to several letters). "wallet" when nothing is left. */
export function fileStem(name: string): string {
  const stem = name
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .replace(/[^A-Za-z0-9_-]+/g, "-")
    .replace(/^-+/, "")
    .slice(0, MAX_STEM)
    .replace(/-+$/, "");
  return stem || "wallet";
}

export const SUFFIX = { backup: ".dwbackup", dumpWallet: "-dumpwallet.txt", importDescriptorsJson: "-descriptors.json", walletDat: "-wallet.dat" } as const;

/** `<name>-YYYY-MM-DD-HH-MM-SS<suffix>` in local time. */
export function fileName(walletName: string, at: Date, kind: keyof typeof SUFFIX): string {
  const time = `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}-${pad(at.getHours())}-${pad(at.getMinutes())}-${pad(at.getSeconds())}`;
  return `${fileStem(walletName)}-${time}${SUFFIX[kind]}`;
}

/** `dir` and `file` with the directory's own separator (a Windows folder has `\`). */
export function inDirectory(dir: string, file: string): string {
  const sep = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  return dir.endsWith(sep) ? dir + file : dir + sep + file;
}

// ------------------------------------------------------------------------------- back up (QT-110)

type BackupApi = Pick<Backend, "backupWallet" | "shareBackup">;

/** Back up a wallet: on an encrypted vault the file takes its passphrase, on an unencrypted one a
 * passphrase chosen here, typed twice. */
export class BackupModel extends Model {
  working = false;
  error: string | null = null;
  done: BackupSummary | null = null;
  /** Goes up with each file written, whatever the share sheet did with it, and with each that turned out to be
   * gone: the list was read before that. */
  listStale = 0;
  /** What is being saved brings the wallet back outside the app. */
  #recovers = false;

  constructor(
    private readonly api: BackupApi,
    private readonly now: () => Date,
  ) {
    super();
  }

  #named = 0;
  /** The time in the next file's name, which tells seconds only: another try within one gets the next. */
  #nameTime(): Date {
    this.#named = Math.max(this.now().getTime(), this.#named + 1000);
    return new Date(this.#named);
  }

  edited() {
    this.error = null;
    this.changed();
  }

  /** A phone's share sheet could not tell whether the backup was saved: every way out but iOS's Save to Files. */
  get unsure(): boolean {
    return this.done?.shared === null && device.info.mobile;
  }

  /** The user did not save it: the sheet offers it again, and the reminder stays. */
  again() {
    this.done = null;
    this.changed();
  }

  /** The user says the backup left the phone: the backup reminder is done. */
  savedIt() {
    if (this.done) this.#outside(this.done.walletId);
  }

  /** `passphrase` and `confirmation` are `null` on an encrypted vault. */
  async backup(walletId: string, name: string, passphrase: string | null, confirmation: string | null) {
    if (this.working) return;
    if (passphrase !== null) {
      const problem = passphraseProblem(passphrase, confirmation ?? "");
      if (problem) return this.#fail(problem);
    }
    await this.#hand(async () => {
      const written = await this.api.backupWallet(walletId, fileName(name, this.#nameTime(), "backup"), passphrase);
      this.listStale++;
      this.#recovers = true;
      return written;
    });
  }

  /** "Save a copy" of a backup in the app's list. `restored`: the wallet was just restored from it, so the user knows
   * the passphrase, unless this phone's own key opened an earlier one's file. */
  async share(backup: BackupSummary, restored = false) {
    if (this.working) return;
    await this.#hand(
      async () => {
        const { shared, opensWith } = await this.api.shareBackup(backup.path);
        this.#recovers = opensWith === "today" || (restored && opensWith === "own");
        return { ...backup, shared };
      },
      (e) => {
        if (!hasCode(e, "invalid_argument")) return failureText(e);
        this.listStale++;
        return t("settings.backups.listedGone");
      },
    );
  }

  /** A backup is outside the app: neither the reminder nor "keep the file" has anything left to ask. Not with one
   * that takes an earlier passphrase, or none. */
  #outside(walletId: string) {
    if (!this.#recovers) return;
    completeBackupReminder(walletId, Math.floor(this.now().getTime() / 1000));
    noteKeepFileRead([walletId]);
  }

  /** `write` leaves a backup in the app and, on a phone, hands it to the share sheet. */
  async #hand(write: () => Promise<BackupSummary>, said: (e: unknown) => string = failureText) {
    this.working = true;
    this.error = null;
    this.done = null;
    this.changed();
    try {
      const written = await write();
      const { shared, walletId } = written;
      // The only copy is the one inside the app, which goes with the phone.
      if (shared === false) this.error = t("settings.backups.backupNotSaved");
      else this.done = written;
      if (shared === true || (shared === null && !device.info.mobile)) this.#outside(walletId);
    } catch (e) {
      this.error = said(e);
    }
    this.working = false;
    this.changed();
  }

  #fail(message: string) {
    this.error = message;
    this.changed();
  }
}

// ---------------------------------------------------------------------- import a wallet file (D21)

export type ImportStep = "path" | "confirming" | "inspecting" | "details" | "working" | "done";

/** What a detected file asks for before its import, or why it cannot be imported. */
export interface ImportPlan {
  kind: WalletFileInfo["kind"];
  /** Why this file stops here (a PSBT, unknown, another network). */
  refusal: string | null;
  /** The passphrase field's label, when the file needs one. */
  passphrase: string | null;
  /** The import takes a wallet name (a restore keeps the backup's names). */
  named: boolean;
  /** One line about the file. */
  summary: string;
}

export function importPlan(info: WalletFileInfo, network: string): ImportPlan {
  const base = { kind: info.kind, refusal: null, passphrase: null, named: false };
  const other = (n: { dirName: string } | null) => (n !== null && n.dirName !== network ? FilesText.otherNetwork(n.dirName) : null);
  // A dumpwallet's keys tell only mainnet from the test networks (dw-engine compat.rs `check_key_network`):
  // the engine reports every test-family file as testnet, which regtest and devnet import too.
  const otherFamily = (n: { dirName: string } | null) => (n !== null && (n.dirName === "mainnet") !== (network === "mainnet") ? FilesText.otherNetwork(n.dirName) : null);
  switch (info.kind) {
    case "dwBackup":
      return {
        ...base,
        refusal:
          info.network === null
            ? FilesText.otherNetwork(t("settings.backups.files.unknownNetwork"))
            : (other(info.network) ?? (info.walletCount === 0 ? FilesText.emptyBackup : null)),
        passphrase: t("settings.backups.files.backupPassphrase"),
        summary: t("settings.backups.files.summaryBackup", { count: info.walletCount }),
      };
    case "dumpWallet":
      return { ...base, refusal: otherFamily(info.network), named: true, summary: t("settings.backups.files.summaryDumpWallet") };
    case "walletDatSqlite":
    case "walletDatBdb": {
      const encrypted = info.kind === "walletDatSqlite" ? info.encrypted : info.encrypted === true;
      return {
        ...base,
        passphrase: encrypted ? t("settings.backups.files.walletDatPassphrase") : null,
        named: true,
        summary: encrypted ? t("settings.backups.files.summaryWalletDatEncrypted") : t("settings.backups.files.summaryWalletDat"),
      };
    }
    case "psbt":
      return { ...base, refusal: FilesText.psbtFile, summary: t("settings.backups.files.summaryPsbt") };
    case "unknown":
      return { ...base, refusal: FilesText.unknownFile, summary: t("settings.backups.files.summaryUnknown") };
  }
}

/** What Dash Core does with an exported wallet that is used here too. It goes on making its addresses, except from a
 * dumpwallet file: it takes only the listed keys, not the phrase and seed above them. */
export const coreExportNote = (format: CoreExportFormatName): string => t(format === "dumpWallet" ? "settings.backups.files.onlyTheseKeys" : "settings.backups.files.alsoInCore");

export const isCoreFile = (kind: WalletFileInfo["kind"]): boolean => kind === "dumpWallet" || kind === "walletDatSqlite" || kind === "walletDatBdb";

/** Whether to say how a wallet.dat has to be copied: a computer reads it where it is and refuses one that Dash
 * Core has not finished writing, a phone gets the file alone. */
export const saysHowToCopy = (kind: WalletFileInfo["kind"]): boolean => !device.info.capabilities.fileManager && (kind === "walletDatSqlite" || kind === "walletDatBdb");

/** What an import or a restore did, as the sheet reports it. */
export interface ImportDone {
  walletIds: string[];
  lines: string[];
  /** A Dash Core import's report: what it left out. */
  report: CoreImportReport | null;
}

export function p2pkOmissionLine(omission: CoreP2pkOmission, network: string): string {
  return omission.kind === "amount"
    ? t("settings.backups.files.p2pkAmount", { amount: exactWithUnit("DASH", omission.duffs, network === "mainnet" ? "main" : "test") })
    : t("settings.backups.files.p2pkUnknownAmount");
}

export function importLines(report: CoreImportReport, network = "mainnet"): string[] {
  const lines = [FilesText.imported(report.labelsImported)];
  if (report.labelsNotImported > 0) lines.push(FilesText.labelsNotImported(report.labelsNotImported));
  if (report.keysNotImported > 0) lines.push(FilesText.keysNotImported(report.keysNotImported));
  if (report.scriptsNotImported > 0) lines.push(FilesText.scriptsNotImported(report.scriptsNotImported));
  if (report.p2pkOmission) lines.push(p2pkOmissionLine(report.p2pkOmission, network));
  return lines;
}

export type ImportApi = Pick<Backend, "inspectWalletFile" | "restoreBackup" | "importDumpWallet" | "importWalletDat"> &
  Partial<Pick<Backend, "chooseFilePath" | "forgetPickedFile" | "walletLoadStates" | "loadWallet">>;

const options = (name: string | null): ImportOptions => ({ name, birthHeight: null, coreCompat: false, lookahead: null });

/** The wallet a refusal names. */
const errorWallet = (e: unknown): string | null => {
  const data = (e as AppError | null)?.data;
  return data?.kind === "wallet" ? data.walletId : null;
};

const importFailureText = (e: unknown): string =>
  // A limit of the backup's own: the wallet still unlocks.
  hasCode(e, "vault.throttled") ? t("settings.backups.backupThrottled", { wait: waitText(retryAfterSecs(e)) }) :
  hasCode(e, "invalid_argument") ? t("settings.backups.chooseFileRequired") : failureText(e);

export class ImportFileModel extends Model {
  step: ImportStep = "path";
  path = "";
  #chosenPath: string | null = null;
  plan: ImportPlan | null = null;
  /** What `inspect` detected. */
  info: WalletFileInfo | null = null;
  error: string | null = null;
  /** The last run's refusal as the engine gave it (its code), `null` after a success. */
  failure: unknown = null;
  done: ImportDone | null = null;

  constructor(
    private readonly api: ImportApi,
    private readonly network: string,
  ) {
    super();
  }

  /** Bumped whenever the selection is dropped (Back, reset): a reply for an older one is ignored. */
  generation = 0;

  /** Records a path returned by the native open dialog so `inspect` keeps it verbatim (including any trailing space). */
  noteChosen(path: string) {
    this.fromApp = false;
    if (path !== this.#chosenPath) this.#forget();
    this.#chosenPath = path;
  }

  /** The file is one of the backups inside the app, not one the user has. */
  fromApp = false;

  #failureText(e: unknown): string {
    return this.fromApp && hasCode(e, "invalid_argument") ? t("settings.backups.listedGone") : importFailureText(e);
  }

  /** Opens a backup from the app's own list (`backups`). */
  inspectListed(path: string): Promise<string | null> {
    this.noteChosen(path);
    this.fromApp = true;
    return this.inspect(path);
  }

  isChosen(path: string): boolean {
    return this.#chosenPath !== null && path === this.#chosenPath;
  }

  /** A new path is being chosen: the last one's problem no longer applies. */
  clearError() {
    if (this.step !== "path" || this.error === null) return;
    this.error = null;
    this.changed();
  }

  async inspect(path: string): Promise<string | null> {
    if (this.step !== "path") return null;
    const generation = this.generation;
    const fromDialog = this.isChosen(path);
    const p = fromDialog ? path : path.trim();
    if (!p) {
      this.#fail(t("settings.backups.enterFilePath"));
      return null;
    }
    this.path = p;
    this.error = null;
    this.#go("inspecting");
    try {
      const info = await this.api.inspectWalletFile(p);
      if (generation !== this.generation) return null;
      this.info = info;
      this.plan = importPlan(info, this.network);
      this.#go("details");
      return p;
    } catch (e) {
      if (generation !== this.generation) return null;
      if (!fromDialog && hasCode(e, "invalid_argument") && this.api.chooseFilePath) {
        this.#go("confirming");
        let confirmed: string | null;
        try {
          confirmed = await chooseFilePath({ chooseFilePath: this.api.chooseFilePath }, "walletFile", false, p);
        } catch (dialogErr) {
          if (generation !== this.generation) return null;
          this.error = fileErrorText(dialogErr);
          this.#go("path");
          return null;
        }
        if (generation !== this.generation) return null;
        if (confirmed === null) {
          this.error = t("settings.backups.confirmCancelled");
          this.#go("path");
          return null;
        }
        this.#chosenPath = confirmed;
        this.path = confirmed;
        this.#go("inspecting");
        try {
          const info = await this.api.inspectWalletFile(confirmed);
          if (generation !== this.generation) return null;
          this.info = info;
          this.plan = importPlan(info, this.network);
          this.#go("details");
          return confirmed;
        } catch (inspectErr) {
          if (generation !== this.generation) return null;
          this.error = this.#failureText(inspectErr);
          this.#go("path");
          return confirmed;
        }
      }
      this.error = this.#failureText(e);
      this.#go("path");
      return null;
    }
  }

  back() {
    this.generation++;
    this.plan = null;
    this.info = null;
    this.error = null;
    this.#go("path");
  }

  /** Why `run` would refuse these inputs before reading the file, or `null`. */
  problem(passphrase: string | null, nameText: string): string | null {
    const plan = this.plan;
    if (!plan || plan.refusal) return plan?.refusal ?? null;
    if (plan.passphrase && !passphrase) return t(plan.kind === "dwBackup" ? "settings.backups.enterBackupPassphrase" : "settings.backups.enterWalletDatPassphrase");
    if (plan.named && optionalName(nameText) === undefined) return nameRuleBroken(nameText);
    return null;
  }

  /** A field changed: the last refusal no longer applies. */
  edited() {
    if (this.error === null) return;
    this.error = null;
    this.changed();
  }

  /** Shows a refusal found before `run` (onboarding checks first, then makes the vault). */
  refuse(message: string) {
    this.#fail(message);
  }

  /** A phone's copy of the chosen file goes, as it may hold keys: imported, or given up. */
  #forget() {
    if (this.#chosenPath === null || this.step === "working") return;
    void this.api.forgetPickedFile?.(this.#chosenPath).catch(() => undefined);
    this.#chosenPath = null;
  }

  /** Back to an empty path, as when the sheet opens. */
  reset() {
    this.#forget();
    this.generation++;
    this.path = "";
    this.plan = null;
    this.info = null;
    this.error = null;
    this.failure = null;
    this.done = null;
    this.#go("path");
  }

  /** Imports the inspected file; `passphrase` when the plan asks for one, else `null`. */
  async run(passphrase: string | null, nameText: string) {
    const plan = this.plan;
    if (this.step !== "details" || !plan || plan.refusal) return;
    const problem = this.problem(passphrase, nameText);
    if (problem) return this.#fail(problem);
    const name = plan.named ? (optionalName(nameText) ?? null) : null;
    this.error = null;
    this.failure = null;
    const { generation } = this;
    const chosen = this.#chosenPath;
    this.#go("working");
    try {
      if (plan.kind === "dwBackup") {
        const ids = await this.#restore(passphrase);
        this.done = { walletIds: ids, lines: [FilesText.restored(ids.length)], report: null };
      } else {
        const report =
          plan.kind === "dumpWallet"
            ? await this.api.importDumpWallet(this.path, options(name))
            : await this.api.importWalletDat(this.path, plan.passphrase ? passphrase : null, options(name));
        this.done = { walletIds: [report.walletId], lines: importLines(report, this.network), report };
      }
      this.done.walletIds.forEach(forgetCreatedWallet);
      this.done.walletIds.forEach(forgetKeepFileRead);
      this.#go("done");
      this.#forget();
    } catch (e) {
      // Given up while it ran: nobody tries this file again.
      if (generation !== this.generation) {
        if (this.#chosenPath === chosen) this.#forget();
        return;
      }
      this.failure = e;
      this.error = this.#failureText(e);
      this.#go("details");
    }
  }

  async #restore(passphrase: string | null): Promise<string[]> {
    try {
      return await this.api.restoreBackup(this.path, passphrase);
    } catch (e) {
      // A closed wallet without its keys here takes them from a backup once it is open.
      if (!hasCode(e, "backup.already_exists") || !this.api.walletLoadStates || !this.api.loadWallet) throw e;
      const id = this.info?.kind === "dwBackup" ? errorWallet(e) : null;
      const closed = (await this.api.walletLoadStates()).find((w) => w.walletId === id && w.watchOnly && !w.loaded);
      if (!closed) throw e;
      await this.api.loadWallet(closed.walletId);
      return this.api.restoreBackup(this.path, passphrase);
    }
  }

  #go(step: ImportStep) {
    this.step = step;
    this.changed();
  }

  #fail(message: string) {
    this.error = message;
    this.changed();
  }
}

// --------------------------------------------------------------------------- import keys (QT-108)

export type KeyKind = KeyMaterialInput["kind"];

export const KEY_KINDS: { kind: KeyKind; readonly label: string }[] = [
  { kind: "hdSeed", get label() { return t("settings.backups.keyKinds.hdSeed"); } },
  { kind: "descriptors", get label() { return t("settings.backups.keyKinds.descriptors"); } },
];

/** The material, or why it is not one; checked before it reaches the engine. */
export function keyMaterial(kind: KeyKind, text: string): KeyMaterialInput | string {
  const t = text.trim();
  switch (kind) {
    case "hdSeed":
      return /^[0-9a-fA-F]{128}$/.test(t) ? { kind, seedHex: t } : FilesText.invalidSeedHex;
    case "xprv":
      return /^[tx]prv[1-9A-HJ-NP-Za-km-z]+$/.test(t) ? { kind, xprv: t } : FilesText.invalidXprv;
    case "descriptors":
      try {
        JSON.parse(t);
        return { kind, json: t };
      } catch {
        return FilesText.invalidDescriptors;
      }
  }
}

export class ImportKeysModel extends Model {
  working = false;
  error: string | null = null;
  done: ImportDone | null = null;

  constructor(private readonly api: Pick<Backend, "importKeyMaterial">) {
    super();
  }

  /** Why `run` would refuse these inputs, or `null`. */
  problem(kind: KeyKind, text: string, nameText: string): string | null {
    const material = keyMaterial(kind, text);
    if (typeof material === "string") return material;
    return optionalName(nameText) === undefined ? nameRuleBroken(nameText) : null;
  }

  /** Shows a refusal found before `run`. */
  refuse(message: string) {
    this.#fail(message);
  }

  async run(kind: KeyKind, text: string, nameText: string) {
    if (this.working) return;
    const material = keyMaterial(kind, text);
    if (typeof material === "string") return this.#fail(material);
    const name = optionalName(nameText);
    if (name === undefined) return this.#fail(nameRuleBroken(nameText));
    this.working = true;
    this.error = null;
    this.changed();
    try {
      const report = await this.api.importKeyMaterial(material, options(name));
      this.done = { walletIds: [report.walletId], lines: importLines(report), report };
      forgetCreatedWallet(report.walletId);
      forgetKeepFileRead(report.walletId);
    } catch (e) {
      this.error = failureText(e);
    }
    this.working = false;
    this.changed();
  }

  #fail(message: string) {
    this.error = message;
    this.changed();
  }
}

// ------------------------------------------------------------- backups to keep (QT-110, D30)

/** Whether choosing `keep` asks first. Off makes no backup, so it deletes none (D47). Any count
 * lower than `current` asks, whatever the list shows: the engine writes automatic backups in the
 * background without telling the renderer, so a list that shows nothing to delete may be out of date
 * (D42). From Off, the backups kept while it was off are pruned at each wallet's next automatic
 * backup, which counts among those kept: any count asks unless `backups`, the list where it is known,
 * leaves room for that one in every wallet. `current` is `null` where it could not be read again: it
 * may be Off or higher, so any count asks. */
export function keepAsks(current: number | null, keep: number, backups: BackupSummary[] | undefined): boolean {
  if (keep === 0) return false;
  return current === null || keep < current || (current === 0 && deletedByKeep(backups, keep - 1) !== 0);
}

/** How many of `backups` (newest first, as `automaticBackups` lists them) `keep` deletes: each
 * wallet's next automatic backup keeps its newest `keep`. `null`: no list. */
export function deletedByKeep(backups: BackupSummary[] | undefined, keep: number): number | null {
  if (!backups) return null;
  const seen = new Map<string, number>();
  let deleted = 0;
  for (const b of backups) {
    const n = (seen.get(b.walletId) ?? 0) + 1;
    seen.set(b.walletId, n);
    if (n > keep) deleted++;
  }
  return deleted;
}

// ------------------------------------------------------------------- export for Dash Core (QT-109)

type ExportApi = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly" | "coreMnemonicCompatibility" | "authorize" | "exportForCore" | "revokeGrant">;

/** The wallet's compatibility first (its warnings show before the passphrase), then a
 * `revealSecret` grant and the export into the backup folder. */
export class ExportModel extends Model {
  step: "loading" | "confirm" | "working" | "done" = "loading";
  encrypted = true;
  warnings: CoreExportWarningName[] = [];
  /** The chosen one, and while it is written and after a lock in between, the file's. */
  format: CoreExportFormatName = "dumpWallet";
  error: string | null = null;
  done: CoreExportReport | null = null;
  readonly lock: LockModel;

  constructor(
    private readonly api: ExportApi,
    private readonly now: () => Date,
    readonly walletId: string,
    private readonly name: string,
  ) {
    super();
    this.lock = new LockModel(api);
  }

  get message(): string | null {
    return this.error ?? this.lock.message;
  }

  async load() {
    try {
      this.encrypted = (await this.api.lockStatus()).encrypted;
      if (this.encrypted) await this.lock.load();
      this.warnings = (await this.api.coreMnemonicCompatibility(this.walletId)).warnings;
    } catch (e) {
      // A locked vault cannot check the phrase: the export still asks for the passphrase.
      if (!hasCode(e, "vault.locked") && !hasCode(e, "vault.mixing_only")) this.error = failureText(e);
    }
    this.step = "confirm";
    this.changed();
  }

  /** The passphrase is being checked or the file written: the sheet stays open (D31). */
  get busy(): boolean {
    return this.#authorizing || this.lock.working || this.step === "working";
  }

  #authorizing = false;
  // Not a flag: StrictMode cancels and mounts the same model again (D37).
  #epoch = 0;

  /** The sheet is gone: an authorization still running writes nothing. */
  cancel() {
    this.#epoch++;
  }

  choose(format: CoreExportFormatName) {
    if (this.busy) return;
    this.format = format;
    this.changed();
  }

  async export(passphrase: string) {
    if (this.step !== "confirm" || this.busy) return;
    const { format } = this;
    let grant: string | null = null;
    const authorize = async (p: string) => {
      grant = (await this.api.authorize({ kind: "revealSecret" }, this.walletId, vaultCredential(this.encrypted, p))).id;
    };
    this.error = null;
    const epoch = this.#epoch;
    this.#authorizing = true;
    this.changed();
    let ok: boolean;
    try {
      ok = this.encrypted
        ? await this.lock.attempt(passphrase, authorize)
        : await authorize("").then(
            () => true,
            (e) => {
              this.error = failureText(e);
              return false;
            },
          );
    } finally {
      this.#authorizing = false;
    }
    if (!ok || !grant) return this.changed();
    // The sheet went away while the passphrase was checked: no key is written (D31).
    if (epoch !== this.#epoch) return void this.api.revokeGrant(grant).catch(() => {});
    this.step = "working";
    this.changed();
    try {
      const done = await this.api.exportForCore(this.walletId, format, fileName(this.name, this.now(), format), grant);
      if (done.shared === false) this.step = "confirm";
      else {
        this.done = done;
        this.step = "done";
      }
    } catch (e) {
      this.api.revokeGrant(grant).catch(() => {});
      this.error = failureText(e);
      this.step = "confirm";
    }
    this.changed();
  }
}

/** Show Folder's refusal: no folder yet, the folder not opening, or anything else. */
export function folderErrorText(e: unknown): string {
  if (hasCode(e, "app.backup_folder_missing")) return t("settings.backups.noFolderYet");
  if (hasCode(e, "app.folder_open")) return t("settings.backups.showFolderFailed");
  return failureText(e);
}
