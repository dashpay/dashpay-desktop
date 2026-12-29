// Create and restore (IOS-002, IOS-004, IOS-007, IOS-010, QT-102…105, QT-111): the Swift
// `OnboardingViewModel`, ported, in U-02's order (D2): create asks for the vault passphrase
// before the phrase and adds the wallet at the last correct chip; restore asks for it last.
// Nothing is stored before the wallet is added, and the phrase is dropped once it is.

import { DEVICE_CREDENTIAL } from "../app/deviceUnlock";
import { isPinCredential, pinCredential } from "../app/pin";
import type { Backend } from "../api/backend";
import { hasCode } from "../api/backend";
import { dismissBackupReminder } from "../app/backupReminder";
import { noteBip39Restore } from "../app/bip39Restore";
import { forgetCreatedWallet, noteCreatedWallet } from "../app/createdWallet";
import type { CoreP2pkOmission, LockStateName, NetworkInfo, PhraseCheck, TrezorAccount } from "../api/generated/types";
import { t } from "../i18n";
import { normalizeShortYear } from "../components/date";
import { ImportFileModel, p2pkOmissionLine, type ImportApi } from "../settings/files";
import { AnswerNotKept, downloadFailureText, LARGE_DOWNLOAD, type Download } from "../app/downloadAnswer";
import { birthHeightFor, checkpointTime, scanDownload } from "./birthHeight";
import { LockModel } from "./lock";
import { failureText, Model } from "./model";
import { passphraseProblem } from "./passphrase";
import { drawChallenge, systemRandom, type VerifyChip } from "./phraseCheck";
import { PhraseEntry } from "./phraseEntry";
import { accountPath, MAX_ACCOUNT, parseAccount, parsePath, type TrezorNetwork } from "./trezorPath";
import { CREATE_COUNTS, wordsOf, type CreateCount } from "./words";

export type OnboardingStep =
  | "welcome"
  | "hardware"
  /** The vault passphrase for a network without a vault (QT-111, IOS-010); a phone's app PIN. */
  | "choosePassphrase"
  /** A phone's PIN is set: "Use Face ID?" (briefs/pin-unlock.md). */
  | "biometricOffer"
  /** The vault is locked or unlocked for mixing only: its passphrase comes first (D3). */
  | "unlockVault"
  /** A phone's new wallet: "Back up now", or "Later" straight to Home (backed up from there). */
  | "backupOffer"
  /** The new phrase is on screen (IOS-003). */
  | "showPhrase"
  /** Word chips (IOS-004). */
  | "verifyPhrase"
  | "restorePhrase"
  /** A backup or Dash Core wallet file: its path, then what it needs (U-04 D21's import). */
  | "restoreFile"
  | "working"
  | "done"
  | "failed";

export type OnboardingFlow = "create" | "restore" | "file" | "hardware";

type DeviceApi = Pick<Backend, "trezorAccount" | "importTrezorAccount">;

export type { VerifyChip } from "./phraseCheck";

/** Where a restore's scan starts: genesis, a creation date's estimate, or a block height. */
export type ScanStart = "genesis" | "date" | "height";

export interface RestoreOptions {
  /** `null`: the engine's default, its tip, right for a new wallet only. */
  birthHeight: number | null;
  coreCompat: boolean;
}

export const OnboardingText = {
  get birthDateInFuture() {
    return t("onboarding.options.birthDateInFuture");
  },
  get birthDateMissing() {
    return t("onboarding.options.birthDateMissing");
  },
  get birthDateBeforeGenesis() {
    return t("onboarding.options.birthDateBeforeGenesis");
  },
};

type Api = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly" | "createVault" | "generateMnemonic" | "checkMnemonic" | "importWallet"> &
  Partial<Pick<Backend, "setPinBiometric" | "checkNewPhrase" | "confirmPhraseBackup" | "dropPhraseCheck" | "setHomePools" | "answerWifi" | "wifiImportEnded">>;

/** A number in [0, 1) from the system's CSPRNG. */

/** Vault states that need the passphrase before a wallet can be added. */
const NEEDS_UNLOCK: ReadonlySet<LockStateName> = new Set(["locked", "unlockedMixingOnly"]);

export class OnboardingModel extends Model {
  step: OnboardingStep = "welcome";
  flow: OnboardingFlow | null = null;
  vaultState: LockStateName | null = null;
  /** An engine call is running: the screen's actions wait, and a second submit is ignored. */
  busy = false;

  // Create.
  wordCount: CreateCount = 12;
  /** Bumped each time a new create phrase is generated; lets the screen reset its local state. */
  phraseGeneration = 0;
  /** Error from regenerating the phrase when changing 12 ↔ 24 words on `showPhrase`. */
  wordCountError: string | null = null;
  /** Display only: filled while the phrase step shows, cleared when it ends. */
  phraseWords: string[] = [];
  /** Phrase positions (0-based) to confirm, ascending. */
  verifyChallenge: number[] = [];
  verifyChips: VerifyChip[] = [];
  /** The words picked so far, in the challenge's order. */
  verifiedWords: string[] = [];
  verifyMistake = false;
  /** Wrong chips so far: each one is announced again. */
  verifyMistakes = 0;

  // The vault passphrase.
  passphraseError: string | null = null;
  /** The unlock step's count, wait and copy: the lock screen's policy (D12). */
  readonly lock: LockModel;

  // Restore.
  readonly entry: PhraseEntry;
  /** The scan start and the date (`YYYY-MM-DD`) or height typed for it, kept while the flow
   * goes back and forth (review r1 #8). */
  scanStart: ScanStart = "genesis";
  scanDate = "";
  scanHeight = "";
  birthDateError: string | null = null;
  birthDateValid = false;
  options: RestoreOptions = { birthHeight: null, coreCompat: false };
  /** The user said a phrase that passes only Dash Core's weak checksum came from Dash Core. */
  coreConfirmed = false;
  #coreCompatChosen = false;
  /** The restore waits for an answer: its download, in bytes at most, may cost the user on this connection. */
  download: number | null = null;
  #downloadAnswer: Download | null = null;

  /** A phone: a new wallet's backup can wait ("Later"), and a restore's biometric is the system
   * prompt itself, not a question first (it was just typed in full). */
  phone = false;
  /** A new vault is protected by a passphrase (Advanced) rather than the phone's PIN: no "Use Face ID?" step. */
  passphraseRoute = false;

  setPassphraseRoute(on: boolean) {
    if (this.passphraseRoute === on) return;
    this.passphraseRoute = on;
    this.changed();
  }

  walletId: string | null = null;
  /** The wallet just made was imported with a BIP39 passphrase (the ready step says it's needed). */
  withBip39Passphrase = false;
  /** The wallets the file restored (a backup can hold several). */
  restoredIds: string[] = [];
  /** What a Dash Core file's import left out: keys outside its HD wallet, and scripts. */
  restoredSkipped: { keys: number; scripts: number } | null = null;
  private restoredP2pk: CoreP2pkOmission | null = null;

  get restoredP2pkLine(): string | null {
    return this.restoredP2pk ? p2pkOmissionLine(this.restoredP2pk, this.network) : null;
  }
  failure: string | null = null;

  /** Restore from a file: `null` when the app gave no file commands. */
  readonly file: ImportFileModel | null;
  readonly device?: DeviceApi;
  account: TrezorAccount | null = null;
  /** The Trezor account to add: a Dash account by number, or a custom path. */
  trezorBy: "account" | "path" = "account";
  trezorAccountText = "1";
  trezorPathText = "";
  trezorProblem: string | null = null;

  #phrase: string | null = null;
  /** dw-app's check for the new phrase: the positions asked, and the ticket that records the answer
   * (src/phrase_backup.rs). Without it the wallet is added as not backed up. */
  #check: PhraseCheck | null = null;
  #bip39: string | null = null;
  #vaultPassphrase: string | null = null;
  #skipEncryption = false;
  /** The new PIN wallet also opens with the phone's biometric (the offer was taken). */
  #enrollBiometric = false;
  /** "Later": the new wallet is made without its phrase shown, and is marked not backed up. */
  #backupLater = false;
  /** The file's passphrase and the wallet name typed for it, kept from Restore until the vault exists. */
  #fileInputs: { passphrase: string | null; name: string } | null = null;
  /** What a successful unlock goes on with. */
  #afterUnlock: "create" | "restore" | "file" | "finish" = "create";
  /** Bumped when the screen goes away: a reply to a call made before is dropped. Not a flag:
   * StrictMode disposes and mounts the same model again. */
  #epoch = 0;
  /** `#epoch` when the running call started (calls run one at a time: `#exclusive`). */
  #callEpoch = 0;
  readonly #random: () => number;
  readonly #now: () => Date;
  /** Whether the connection may charge for data; absent where nobody can say. */
  readonly #metered: (() => Promise<boolean | null>) | undefined;

  constructor(
    private readonly api: Api,
    private readonly network: NetworkInfo["kind"],
    opts: { random?: () => number; now?: () => Date; files?: { api: ImportApi; network: string }; device?: DeviceApi; metered?: () => Promise<boolean | null> } = {},
  ) {
    super();
    this.entry = new PhraseEntry(api.checkMnemonic);
    if (network === "mainnet" || network === "testnet") this.device = opts.device;
    this.file = opts.files ? new ImportFileModel(opts.files.api, opts.files.network) : null;
    this.file?.subscribe(() => this.changed());
    this.lock = new LockModel(api);
    this.#random = opts.random ?? systemRandom;
    this.#now = opts.now ?? (() => new Date());
    this.#metered = opts.metered;
  }

  get verifiedCount(): number {
    return this.verifiedWords.length;
  }

  get isVerified(): boolean {
    return this.verifyChallenge.length > 0 && this.verifiedCount === this.verifyChallenge.length;
  }

  async setWordCount(count: number): Promise<void> {
    if (!CREATE_COUNTS.includes(count as CreateCount)) return;
    const next = count as CreateCount;
    if (next === this.wordCount) return;
    if (this.step === "showPhrase" && this.flow === "create") {
      await this.#exclusive(async () => {
        if (this.step !== "showPhrase" || this.flow !== "create" || next === this.wordCount) return;
        this.wordCountError = null;
        let phrase: string;
        try {
          phrase = await this.api.generateMnemonic(next);
        } catch (e) {
          if (!this.#stale) this.wordCountError = failureText(e);
          return;
        }
        if (this.#stale) return;
        const check = (await this.api.checkNewPhrase?.(phrase).catch(() => null)) ?? null;
        if (this.#stale) {
          if (check) void this.api.dropPhraseCheck?.(check.ticket).catch(() => null);
          return;
        }
        const prevCheck = this.#check;
        this.wordCount = next;
        this.#phrase = phrase;
        this.#check = check;
        this.phraseGeneration++;
        this.phraseWords = wordsOf(phrase);
        this.#resetVerify();
        if (prevCheck) void this.api.dropPhraseCheck?.(prevCheck.ticket).catch(() => null);
      });
      return;
    }
    if (this.busy || this.flow !== null) return;
    this.wordCount = next;
    this.changed();
  }

  startHardware() {
    if (!this.device || this.busy || this.step !== "welcome") return;
    this.#clear();
    this.flow = "hardware";
    this.#go("hardware");
  }

  setTrezorAccount(change: Partial<Pick<OnboardingModel, "trezorBy" | "trezorAccountText" | "trezorPathText">>) {
    if (this.busy) return;
    Object.assign(this, change);
    this.trezorProblem = null;
    this.failure = null;
    this.changed();
  }

  get firstTrezorPath(): string {
    return accountPath(this.network as TrezorNetwork, 1);
  }

  /** Where the account chosen is on the device; `null` when what is typed names none. */
  get trezorPath(): string | null {
    if (this.trezorBy === "path") return parsePath(this.trezorPathText);
    const account = parseAccount(this.trezorAccountText);
    return account === null ? null : accountPath(this.network as TrezorNetwork, account);
  }

  async connectHardware() {
    const device = this.device;
    if (!device || this.step !== "hardware" || this.busy) return;
    const path = this.trezorPath;
    if (path === null) {
      this.trezorProblem = t(this.trezorBy === "path" ? "onboarding.hardware.errors.invalidPath" : "onboarding.hardware.accounts.numberProblem", { max: MAX_ACCOUNT });
      this.changed();
      return;
    }
    await this.#exclusive(async () => {
      this.failure = null;
      try {
        const account = await device.trezorAccount(path);
        if (this.#stale) return;
        this.account = account;
      } catch (error) {
        this.account = null;
        if (!this.#stale) this.failure = failureText(error);
        return;
      }
      if (!(await this.#readVault())) return;
      if (this.#needsUnlock()) await this.#askUnlock("finish");
      else await this.#finish();
    });
  }

  // Create

  /** Starts a new wallet: the passphrase or the unlock first when the vault needs one, then a
   * fresh phrase. Nothing is stored yet. */
  startCreate(): Promise<void> {
    return this.#exclusive(async () => {
      this.#clear();
      this.flow = "create";
      // A new wallet has no history: `null` lets the engine start at its tip (review H-5).
      this.options = { birthHeight: null, coreCompat: false };
      if (!(await this.#readVault())) return;
      if (this.vaultState === "noVault") this.#go("choosePassphrase");
      else if (this.#needsUnlock()) await this.#askUnlock("create");
      else await this.#generate();
    });
  }

  /** "Back up now": the phrase, then its check. */
  backUpNow() {
    if (this.step !== "backupOffer" || this.busy) return;
    this.#backupLater = false;
    this.#showPhrase();
  }

  /** "Later": the wallet is made now, its phrase unseen; Home and Security ask for the backup. */
  async backUpLater() {
    if (this.step !== "backupOffer" || this.busy || !this.#phrase) return;
    this.#backupLater = true;
    await this.#exclusive(() => this.#finish());
  }

  /** The user wrote the phrase down: hide it and draw the verify challenge (D4). */
  confirmWrittenDown() {
    if (this.step !== "showPhrase" || this.busy || !this.#phrase) return;
    this.wordCountError = null;
    const { challenge, chips } = drawChallenge(wordsOf(this.#phrase), this.#random, this.#check?.positions);
    this.verifyChallenge = challenge;
    this.verifyChips = chips;
    this.verifiedWords = [];
    this.verifyMistake = false;
    this.phraseWords = [];
    this.#go("verifyPhrase");
  }

  /** Whether `word` is the phrase's word at `index` (0-based). */
  verify(word: string, index: number): boolean {
    const words = this.#phrase ? wordsOf(this.#phrase) : [];
    return index >= 0 && index < words.length && words[index] === word;
  }

  /** Picks a chip for the next position. A wrong one marks the step and does not advance; the
   * last right one adds the wallet. */
  async select(chipId: number) {
    if (this.step !== "verifyPhrase" || this.isVerified || this.busy) return;
    const chip = this.verifyChips.find((c) => c.id === chipId && !c.used);
    if (!chip) return;
    if (this.verify(chip.word, this.verifyChallenge[this.verifiedCount])) {
      this.verifyChips = this.verifyChips.map((c) => (c === chip ? { ...c, used: true } : c));
      this.verifiedWords = [...this.verifiedWords, chip.word];
      this.verifyMistake = false;
      this.changed();
      if (this.isVerified) await this.#exclusive(() => this.#confirmCheck().then(() => this.#finish()));
    } else {
      this.verifyMistake = true;
      this.verifyMistakes++;
      this.changed();
    }
  }

  // The vault passphrase

  /** The passphrase fields changed: the last refusal no longer applies. */
  passphraseEdited() {
    this.passphraseError = null;
    this.changed();
  }

  /** Takes the new vault's passphrase; `false` with `passphraseError` when it is refused. */
  async submitPassphrase(text: string, confirmation: string): Promise<boolean> {
    if (this.step !== "choosePassphrase" || this.busy) return false;
    const problem = passphraseProblem(text, confirmation);
    if (problem) {
      this.passphraseError = problem;
      this.changed();
      return false;
    }
    this.#vaultPassphrase = text;
    this.#skipEncryption = false;
    await this.#exclusive(() => this.#afterPassphrase());
    return true;
  }

  /** A phone's app PIN, entered twice by the screen (briefs/pin-unlock.md): the vault's passphrase
   * is its credential marker. `offerBiometric`: the phone has one, so "Use Face ID?" comes next. */
  async choosePin(pin: string, offerBiometric: boolean) {
    if (this.step !== "choosePassphrase" || this.busy) return;
    this.#vaultPassphrase = pinCredential(pin);
    this.#skipEncryption = false;
    this.#enrollBiometric = false;
    this.passphraseError = null;
    if (offerBiometric) return this.#go("biometricOffer");
    await this.#exclusive(() => this.#afterPassphrase());
  }

  /** This phone's lock instead (docs/design/MOBILE-UNLOCK.md), where the build makes no PIN wallet
   * yet: the vault's passphrase is a random secret the phone keeps behind its own prompt. */
  async chooseDeviceLock() {
    if (this.step !== "choosePassphrase" || this.busy) return;
    this.#vaultPassphrase = DEVICE_CREDENTIAL;
    this.#skipEncryption = false;
    await this.#exclusive(() => this.#afterPassphrase());
  }

  /** The answer to "Use Face ID?": the wallet is made with it (or without), then the flow goes on. */
  async answerBiometric(use: boolean) {
    if (this.step !== "biometricOffer" || this.busy) return;
    this.#enrollBiometric = use;
    await this.#exclusive(() => this.#afterPassphrase());
  }

  /** No passphrase: the vault's key goes to the OS secret store (D17). */
  async skipEncryption() {
    if (this.step !== "choosePassphrase" || this.busy) return;
    this.#vaultPassphrase = null;
    this.#skipEncryption = true;
    await this.#exclusive(() => this.#afterPassphrase());
  }

  /** Unlocks the existing vault fully under the lock screen's policy, then goes on. A wrong
   * passphrase stays here, with `lock.message`. */
  async unlockVault(passphrase: string) {
    if (this.step !== "unlockVault") return;
    await this.#exclusive(async () => {
      if (!(await this.lock.unlock(passphrase, false)) || this.#stale) return;
      this.vaultState = this.lock.lockState;
      if (this.#afterUnlock === "create") await this.#generate();
      else if (this.#afterUnlock === "restore") this.#go("restorePhrase");
      else if (this.#afterUnlock === "file") this.#go("restoreFile");
      else await this.#finish();
    });
  }

  // Restore

  startRestore(): Promise<void> {
    return this.#exclusive(async () => {
      this.#clear();
      this.flow = "restore";
      // Scan from genesis by default (review H-5); no lookahead: the engine's default.
      this.options = { birthHeight: 0, coreCompat: false };
      this.coreConfirmed = false;
      this.#coreCompatChosen = false;
      this.scanStart = "genesis";
      this.scanDate = "";
      this.scanHeight = "";
      this.birthDateError = null;
      this.birthDateValid = false;
      if (!(await this.#readVault())) return;
      if (this.#needsUnlock()) await this.#askUnlock("restore");
      else this.#go("restorePhrase");
    });
  }

  // Restore from a file

  /** A `.dwbackup`, or a Dash Core wallet.dat or dumpwallet file, instead of a phrase. */
  startFileRestore(): Promise<void> {
    return this.#exclusive(async () => {
      if (!this.file) return;
      this.#clear();
      this.flow = "file";
      if (!(await this.#readVault())) return;
      if (this.#needsUnlock()) await this.#askUnlock("file");
      else this.#go("restoreFile");
    });
  }

  /** Restores the inspected file: checks the inputs, then asks for the new vault's passphrase
   * when there is no vault (last, as a phrase restore does), then imports. */
  async restoreFromFile(passphrase: string | null, nameText: string) {
    const file = this.file;
    if (this.step !== "restoreFile" || this.busy || !file || file.step !== "details") return;
    if (file.plan?.passphrase && !passphrase) return file.refuse(t("onboarding.file.passphraseMissing"));
    const problem = file.problem(passphrase, nameText);
    if (problem) return file.refuse(problem);
    this.#fileInputs = { passphrase, name: nameText };
    // The file does not say from where its wallets are scanned: at most from the first block.
    if (await this.#asksDownload(0)) return;
    await this.#finishRestoreFile();
  }

  async #finishRestoreFile() {
    if (this.vaultState === "noVault") this.#go("choosePassphrase");
    else await this.#exclusive(() => this.#finish());
  }

  /** Checks the typed phrase (D7). */
  async updateRestoreText(text: string) {
    await this.entry.update(text, () => {
      this.coreConfirmed = false;
      this.options = { ...this.options, coreCompat: this.#coreCompatChosen || this.entry.coreOnly };
      this.changed();
    });
  }

  /** A phrase that passes only Dash Core's weak checksum is usually a typo: Continue waits until
   * the user says it came from Dash Core. */
  setCoreConfirmed(on: boolean) {
    this.coreConfirmed = on;
    this.changed();
  }

  get canContinueRestore(): boolean {
    return this.entry.valid && (!this.entry.coreOnly || this.coreConfirmed) && this.birthDateError === null && (this.scanStart !== "date" || this.birthDateValid);
  }

  /** Whether Advanced holds a choice; a phone asks the wallet's date on the phrase's own screen. */
  get customRestoreOptions(): boolean {
    return !!this.#bip39 || this.#coreCompatChosen || this.scanStart === "height" || (this.scanStart === "date" && !this.phone);
  }

  /** The BIP39 passphrase ("25th word"); empty means none. */
  get bip39Passphrase(): string {
    return this.#bip39 ?? "";
  }

  setBip39Passphrase(text: string) {
    this.#bip39 = text || null;
    this.changed();
  }

  /** Dash Core compatibility (QT-104); stays on for a phrase that passes only Core's checksum. */
  setCoreCompatible(on: boolean) {
    this.#coreCompatChosen = on;
    this.options = { ...this.options, coreCompat: on || this.entry.coreOnly };
    this.changed();
  }

  setScanStart(start: ScanStart) {
    this.scanStart = start;
    if (start === "genesis") this.setBirthHeight(null);
    else if (start === "date") this.setScanDate(this.scanDate);
    else this.setScanHeight(this.scanHeight);
  }

  /** The date field's text (`YYYY-MM-DD`), read as a local date, so today is never in the
   * future (an input's `valueAsDate` is UTC midnight). A field left empty, or a day the month
   * does not have, is refused: it would scan from the first block without saying so. A year that
   * starts with 0 may still be being typed: its refusal says why only once the field is `left`. */
  setScanDate(text: string, left = false) {
    this.scanDate = text;
    const validate = left || !text.startsWith("0");
    const ymd = /^(\d{4})-(\d{2})-(\d{2})$/.exec(normalizeShortYear(text));
    const date = ymd ? new Date(Number(ymd[1]), Number(ymd[2]) - 1, Number(ymd[3])) : null;
    if (date && date.getMonth() === Number(ymd![2]) - 1 && date.getDate() === Number(ymd![3])) this.setBirthDate(date, validate);
    else {
      this.options = { ...this.options, birthHeight: 0 };
      this.birthDateValid = false;
      this.birthDateError = validate ? OnboardingText.birthDateMissing : null;
      this.changed();
    }
  }

  /** The date field was left. A date that is not the scan's start (cleared, or a height chosen since) stays unused. */
  leftScanDate() {
    if (this.scanStart === "date") this.setScanDate(this.scanDate, true);
  }

  /** The height field's text; anything but a whole, non-negative number scans from genesis
   * (D7): `1234.7` is not rounded to a height the user did not type (Sol r1 minor 1). */
  setScanHeight(text: string) {
    this.scanHeight = text;
    this.setBirthHeight(Number(text));
  }

  /** Scan start from the wallet's creation date; `null` scans from genesis. */
  setBirthDate(date: Date | null, validate = true) {
    this.birthDateError = null;
    this.birthDateValid = false;
    if (!date || Number.isNaN(date.getTime())) this.options = { ...this.options, birthHeight: 0 };
    else if (date > this.#now()) {
      this.options = { ...this.options, birthHeight: 0 };
      if (validate) this.birthDateError = OnboardingText.birthDateInFuture;
    } else {
      const genesisTime = checkpointTime(0, this.network);
      const genesis = genesisTime === null ? null : new Date(genesisTime * 1000);
      const genesisDay = genesis && new Date(genesis.getFullYear(), genesis.getMonth(), genesis.getDate());
      if (genesisDay && date < genesisDay) {
        this.options = { ...this.options, birthHeight: 0 };
        if (validate) this.birthDateError = OnboardingText.birthDateBeforeGenesis;
      } else {
        this.birthDateValid = true;
        this.options = { ...this.options, birthHeight: birthHeightFor(date, this.network) };
      }
    }
    this.changed();
  }

  /** Scan start as a block height; `null` (or anything but a whole number) scans from genesis:
   * NaN would cross IPC as `null`, which starts at the tip. */
  setBirthHeight(height: number | null) {
    this.birthDateError = null;
    this.birthDateValid = true;
    const valid = height !== null && Number.isSafeInteger(height) && height >= 0;
    this.options = { ...this.options, birthHeight: valid ? height : 0 };
    this.changed();
  }

  async finishRestore() {
    if (this.step !== "restorePhrase" || !this.canContinueRestore || this.busy) return;
    if (await this.#asksDownload(this.options.birthHeight ?? 0)) return;
    if (this.vaultState === "noVault") this.#go("choosePassphrase");
    else await this.#exclusive(() => this.#finish());
  }

  /** Asks once, before a large download over a connection that may charge for data. Without a
   * connection it waits for Wi-Fi unasked: the next one may charge, and Home offers the start. */
  async #asksDownload(fromHeight: number): Promise<boolean> {
    const bytes = scanDownload(fromHeight, this.network, this.#now());
    // An answer given for more blocks does not hold a small download back.
    if (bytes < LARGE_DOWNLOAD) this.#downloadAnswer = null;
    if (this.#downloadAnswer !== null || bytes < LARGE_DOWNLOAD || !this.#metered) return false;
    await this.#exclusive(async () => {
      const metered = await this.#metered!();
      if (this.#stale) return;
      if (metered === null) this.#downloadAnswer = "wait";
      else if (metered) this.download = bytes;
    });
    return this.download !== null;
  }

  /** The answer: download now, or once the phone is on Wi-Fi. The restore goes on either way. */
  async answerDownload(answer: Download) {
    this.download = null;
    this.#downloadAnswer = answer;
    this.changed();
    if (this.flow === "file") await this.#finishRestoreFile();
    else await this.finishRestore();
  }

  /** Back to the restore's screen, nothing answered. */
  dismissDownload() {
    this.download = null;
    this.changed();
  }

  /** Whether a large restore nobody was asked about would use a connection that may charge by now: Wi-Fi may go
   * while the PIN is chosen. It then waits unasked, and Home offers the start. */
  async #chargesByNow(): Promise<boolean> {
    if ((this.flow !== "restore" && this.flow !== "file") || !this.#metered) return false;
    const from = this.flow === "file" ? 0 : (this.options.birthHeight ?? 0);
    return scanDownload(from, this.network, this.#now()) >= LARGE_DOWNLOAD && (await this.#metered()) !== false;
  }

  /** Keeps the answer before the import begins: a download it holds back must not start on its own after a
   * restart. Its number, for `#importEnded`; `null` without an answer. */
  async #keepAnswer(): Promise<number | null> {
    if (!this.api.answerWifi) return null;
    const answer = this.#downloadAnswer ?? ((await this.#chargesByNow()) ? "wait" : null);
    if (answer === null) return null;
    try {
      return await this.api.answerWifi(answer === "wait" ? "wait" : "downloadNow", true);
    } catch {
      // Asked again on the next try.
      this.#downloadAnswer = null;
      throw new AnswerNotKept();
    }
  }

  /** A failed import takes its answer back: the one before it, for another wallet, holds again. */
  #importEnded(answer: number | null, failed: boolean) {
    if (answer !== null) void this.api.wifiImportEnded?.(answer, failed).catch(() => null);
  }

  /** Returns to the previous screen; from a failure, to where the user can try again. Not while
   * an engine call runs: its reply would land in a flow the user left (review r2 #1). */
  back() {
    if (this.busy) return;
    switch (this.step) {
      case "hardware":
      case "showPhrase":
        this.wordCountError = null;
        if (this.phone && this.flow === "create") {
          this.phraseWords = [];
          this.#go("backupOffer");
        }
        else this.cancel();
        return;
      case "backupOffer":
      case "restorePhrase":
        this.cancel();
        return;
      case "verifyPhrase":
        this.#showPhrase();
        return;
      case "restoreFile":
        if (this.file?.step === "details") this.file.back();
        else this.cancel();
        return;
      case "biometricOffer":
        this.#dropVaultChoice();
        this.#go("choosePassphrase");
        return;
      case "choosePassphrase":
        if (this.flow === "restore") this.#go("restorePhrase");
        else if (this.flow === "file") {
          this.#fileInputs = null;
          this.#go("restoreFile");
        } else this.cancel();
        return;
      case "unlockVault":
        if (this.flow === "hardware") return this.cancel();
        if (this.#afterUnlock === "finish" && this.flow === "file") {
          this.#fileInputs = null;
          this.#go("restoreFile");
        }
        else if (this.#afterUnlock === "finish" && this.flow === "restore") this.#go("restorePhrase");
        else if (this.#afterUnlock === "finish") this.#backToPhrase();
        else this.cancel();
        return;
      case "failed":
        if (!this.#activePhrase) this.cancel();
        else if (this.flow === "restore") this.#go("restorePhrase");
        else this.#backToPhrase();
        return;
      default:
    }
  }

  /** Drops everything and returns to Welcome; not while an engine call runs. */
  cancel() {
    if (this.busy) return;
    this.#clear();
    this.wordCount = 12;
    this.flow = null;
    this.#go("welcome");
  }

  /** Whether a vault passphrase (or the choice to go without one) is still kept: only between
   * Choose passphrase and creating the vault (for tests). */
  get keepsVaultChoice(): boolean {
    return this.#vaultPassphrase !== null || this.#skipEncryption;
  }

  /** Drops every secret (the screen went away); replies still in flight are dropped too. */
  dispose() {
    this.#epoch++;
    this.#clear();
  }

  // Private

  /** Runs `op` unless another engine call is running (a double click, a second Enter). */
  async #exclusive(op: () => Promise<void>) {
    if (this.busy) return;
    this.busy = true;
    this.#callEpoch = this.#epoch;
    this.changed();
    try {
      await op();
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  /** Creates the vault when there is none, adds the wallet, and drops every secret. A refused
   * vault passphrase (or a missing OS store) returns to Choose passphrase with the phrase and its
   * verification kept, so another passphrase can be tried (review r1 #6). A vault is created
   * without a passphrase only when the user chose that. */
  async #finish() {
    const phrase = this.#activePhrase;
    const ready = this.flow === "file" ? this.#fileInputs : this.flow === "hardware" ? this.account : phrase;
    if (!ready || this.step === "working") return;
    if (this.vaultState === "noVault" && !this.#vaultPassphrase && !this.#skipEncryption) return this.#go("choosePassphrase");
    this.#go("working");
    // A restore's biometric is asked once the wallet is added, over Done: a prompt the phone never
    // shows, or that times out, holds nothing up, and the PIN opens the wallet meanwhile.
    let enrollWith: string | null = null;
    if (this.vaultState === "noVault") {
      const credential = this.#skipEncryption ? null : this.#vaultPassphrase;
      const enroll = this.#enrollBiometric && isPinCredential(credential);
      try {
        const status = await this.api.createVault(credential);
        if (this.#stale) return;
        this.vaultState = status.state;
        if (enroll) enrollWith = credential;
      } catch (e) {
        if (this.#stale) return;
        this.passphraseError = failureText(e);
        this.#go("choosePassphrase");
        return;
      } finally {
        this.#dropVaultChoice();
      }
    }
    if (this.flow === "file") {
      await this.#finishFile();
      // As below: the PIN's vault is made, whatever the import did.
      if (enrollWith && !this.#stale) void this.#enroll(enrollWith);
      return;
    }
    const withBip39 = this.flow === "restore" && !!this.#bip39;
    let answer: number | null = null;
    try {
      answer = await this.#keepAnswer();
      const id = this.flow === "hardware"
        ? await this.device!.importTrezorAccount(this.account!.xpub)
        : await this.api.importWallet(phrase!, this.#bip39, {
            name: null,
            birthHeight: this.options.birthHeight,
            coreCompat: this.options.coreCompat,
            lookahead: null,
          });
      this.#importEnded(answer, false);
      answer = null;
      if (withBip39) noteBip39Restore(id);
      // A phrase typed in to restore is a phrase the user holds: Home asks for no backup of it.
      if (this.flow === "restore") dismissBackupReminder(id, Math.floor(this.#now().getTime() / 1000));
      // A wallet made here has no Shielded, Platform, or DashPay identity yet: Home counts pools as
      // zero and goes straight to "Join DashPay" from its first frame. A restore or an import of the
      // same seed gets the same id and looks its identity up, as any restore does.
      if (this.flow === "create") {
        noteCreatedWallet(id);
        await this.api.setHomePools?.(id, { shielded: 0, platform: 0 }).catch(() => null);
      } else forgetCreatedWallet(id);
      if (this.#stale) return;
      const withBip39Passphrase = this.#bip39 !== null;
      this.#clear();
      this.wordCount = 12;
      this.walletId = id;
      this.withBip39Passphrase = withBip39Passphrase;
      this.#go("done");
      if (enrollWith) void this.#enroll(enrollWith);
    } catch (e) {
      this.#importEnded(answer, true);
      if (this.#stale) return;
      // The vault is made with its PIN: the Face ID asked for goes with it, whatever the import did.
      if (enrollWith) void this.#enroll(enrollWith);
      if (hasCode(e, "vault.locked") || hasCode(e, "vault.mixing_only")) {
        this.vaultState = "locked";
        await this.#askUnlock("finish");
      } else {
        this.failure = this.flow === "hardware" && hasCode(e, "wallet_already_exists") ? t("onboarding.hardware.errors.alreadyAdded") : downloadFailureText(e);
        this.#go("failed");
      }
    }
  }

  /** Turns on the new PIN wallet's biometric (the phone's prompt shows now). A refusal, a cancel or
   * a timeout leaves it off: the wallet opens with the PIN, and Security turns it on later. Never
   * asked again by itself. */
  async #enroll(credential: string) {
    try {
      await this.api.setPinBiometric?.(credential, true);
    } catch {
      // Cancelled or refused: the PIN alone.
    }
  }

  /** The vault exists and is unlocked: imports the file. A refusal goes back to the file's
   * details with its sentence; a locked vault asks for the unlock and comes back here. */
  async #finishFile() {
    const file = this.file;
    const inputs = this.#fileInputs;
    if (!file || !inputs) return;
    this.#go("working");
    let answer: number | null;
    try {
      answer = await this.#keepAnswer();
    } catch {
      if (this.#stale) return;
      this.#fileInputs = null;
      file.refuse(t("onboarding.download.notKept"));
      return this.#go("restoreFile");
    }
    await file.run(inputs.passphrase, inputs.name);
    this.#importEnded(answer, !file.done?.walletIds.length);
    if (this.#stale) return;
    if (file.step === "done" && file.done && file.done.walletIds.length > 0) {
      const { walletIds: ids, report } = file.done;
      this.#clear();
      this.walletId = ids[0];
      this.restoredIds = ids;
      this.restoredP2pk = report?.p2pkOmission ?? null;
      this.restoredSkipped = report && (report.keysNotImported > 0 || report.scriptsNotImported > 0) ? { keys: report.keysNotImported, scripts: report.scriptsNotImported } : null;
      this.#go("done");
    } else if (file.step === "done") {
      // A backup that held no wallet: nothing to open. Back to the file, the vault kept.
      this.#fileInputs = null;
      file.back();
      file.refuse(t("onboarding.file.emptyBackup"));
      this.#go("restoreFile");
    } else if (hasCode(file.failure, "vault.locked") || hasCode(file.failure, "vault.mixing_only") || hasCode(file.failure, "backup.vault_locked")) {
      this.vaultState = "locked";
      await this.#askUnlock("finish");
    } else {
      this.#fileInputs = null;
      this.#go("restoreFile");
    }
  }

  /** The screen went away since the running call started: its replies are dropped. Only
   * meaningful inside `#exclusive`, which records the epoch a call starts in. */
  get #stale(): boolean {
    return this.#callEpoch !== this.#epoch;
  }

  get #activePhrase(): string | null {
    return this.flow === "restore" ? this.entry.phrase : this.#phrase;
  }

  async #generate() {
    try {
      const phrase = await this.api.generateMnemonic(this.wordCount);
      if (this.#stale) return;
      const check = (await this.api.checkNewPhrase?.(phrase).catch(() => null)) ?? null;
      if (this.#stale) {
        if (check) void this.api.dropPhraseCheck?.(check.ticket).catch(() => null);
        return;
      }
      if (this.#check) void this.api.dropPhraseCheck?.(this.#check.ticket).catch(() => null);
      this.#phrase = phrase;
      this.#check = check;
      this.phraseGeneration++;
    } catch (e) {
      if (this.#stale) return;
      // Nothing will use the vault passphrase now (review r1-Sol minor 2).
      this.#dropVaultChoice();
      this.failure = failureText(e);
      this.#go("failed");
      return;
    }
    this.#toPhrase();
  }

  /** The check answered: dw-app records the phrase as checked, and the wallet as backed up when it
   * is added. A refusal (an expired check) leaves it to be backed up later; nothing stops here. */
  async #confirmCheck() {
    const check = this.#check;
    this.#check = null;
    if (!check || check.positions.length !== this.verifiedWords.length) return;
    await this.api.confirmPhraseBackup?.(check.ticket, this.verifiedWords).catch(() => null);
  }

  /** The new phrase's first step: on a phone the backup offer, else the phrase itself. */
  #toPhrase() {
    if (this.phone && this.flow === "create") this.#go("backupOffer");
    else this.#showPhrase();
  }

  #showPhrase() {
    if (!this.#phrase) return;
    this.failure = null;
    this.wordCountError = null;
    this.phraseWords = wordsOf(this.#phrase);
    this.#resetVerify();
    this.#go("showPhrase");
  }

  async #afterPassphrase() {
    this.passphraseError = null;
    // A create flow comes back here verified when the vault refused its passphrase.
    if (this.flow === "create" && !this.isVerified && !this.#backupLater) await this.#generate();
    else if (this.flow === "file" && !this.#fileInputs) this.#go("restoreFile");
    else await this.#finish();
  }

  async #readVault(): Promise<boolean> {
    try {
      const status = await this.api.lockStatus();
      if (this.#stale) return false;
      this.vaultState = status.state;
      return true;
    } catch (e) {
      if (this.#stale) return false;
      this.failure = failureText(e);
      this.#go("failed");
      return false;
    }
  }

  #needsUnlock(): boolean {
    return this.vaultState !== null && NEEDS_UNLOCK.has(this.vaultState);
  }

  /** The unlock step, with the vault's count and wait read first (D3, D12). */
  async #askUnlock(next: "create" | "restore" | "file" | "finish") {
    this.#afterUnlock = next;
    this.lock.message = null;
    this.#go("unlockVault");
    await this.lock.load();
  }

  #resetVerify() {
    this.verifyChips = [];
    this.verifyChallenge = [];
    this.verifiedWords = [];
    this.verifyMistake = false;
  }

  #go(step: OnboardingStep) {
    this.step = step;
    this.changed();
  }

  #dropVaultChoice() {
    this.#vaultPassphrase = null;
    this.#skipEncryption = false;
    this.#enrollBiometric = false;
  }

  /** Back to the phrase from after it: the offer again when "Later" was taken. */
  #backToPhrase() {
    if (this.#backupLater) {
      this.#backupLater = false;
      this.#go("backupOffer");
    } else this.#showPhrase();
  }

  #clear() {
    this.passphraseRoute = false;
    this.#backupLater = false;
    this.account = null;
    this.trezorBy = "account";
    this.trezorAccountText = "1";
    this.trezorPathText = "";
    this.trezorProblem = null;
    this.#fileInputs = null;
    this.restoredIds = [];
    this.restoredSkipped = null;
    this.restoredP2pk = null;
    this.download = null;
    this.#downloadAnswer = null;
    this.file?.reset();
    this.#phrase = null;
    // The check goes from dw-app's memory too, unanswered.
    if (this.#check) void this.api.dropPhraseCheck?.(this.#check.ticket).catch(() => null);
    this.#check = null;
    this.#bip39 = null;
    this.#dropVaultChoice();
    this.phraseWords = [];
    this.#resetVerify();
    this.entry.clear();
    this.wordCountError = null;
    this.failure = null;
    this.walletId = null;
    this.withBip39Passphrase = false;
  }
}
