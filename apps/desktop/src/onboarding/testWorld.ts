// A fake engine for the U-02 view-model tests (the Swift `FakeWorld`, ported): records calls and
// answers as dw-vault and the engine would. Imported by tests only.

import type { Backend } from "../api/backend";
import type { AppError, ImportOptions, LockStatus, MnemonicCheck, WalletSummary } from "../api/generated/types";
import { BIP39_ENGLISH } from "./bip39English";
import { normalizePhrase, RESTORE_COUNTS, wordsOf } from "./words";

export const PHRASE = "abandon ability able about above absent absorb abstract absurd abuse access accident";
export const PHRASE_24 =
  "abandon ability able about above absent absorb abstract absurd abuse access accident account accuse achieve acid acoustic acquire across act action actor actress actual";
export const WALLET_A = "a1".repeat(32);
export const WALLET_B = "b2".repeat(32);
export const NEXT_WALLET = "c3".repeat(32);

export const appError = (code: AppError["code"], data: AppError["data"] = null, message: string = code): AppError => ({ code, message, data });

/** A deterministic [0, 1) generator (the Swift tests' LCG). */
export function seeded(seed: bigint): () => number {
  let state = seed;
  return () => {
    state = (state * 6_364_136_223_846_793_005n + 1_442_695_040_888_963_407n) & 0xffff_ffff_ffff_ffffn;
    return Number(state >> 11n) / 2 ** 53;
  };
}

export const status = (patch: Partial<LockStatus> = {}): LockStatus => ({
  state: "unlocked",
  encrypted: true,
  quickUnlockEnrolled: false,
  failedAttempts: 0,
  retryAfterSecs: null,
  walletsWithSecrets: [],
  ...patch,
});

export const summary = (walletId: string, name: string, patch: Partial<WalletSummary> = {}): WalletSummary => ({
  walletId,
  name,
  customName: name,
  dpnsUsername: null,
  watchOnly: false, trezor: false,
  hasMnemonic: true,
  account: null,
  restored: false,
  canHaveAccounts: true,
  legacyIssued: false,
  raisedLookahead: false,
  hd: true,
  birthHeight: 0,
  createdAt: null,
  balances: null,
  ...patch,
});

/** dw-vault `throttle_wait_secs`. */
export const throttleSecs = (failed: number) => (failed < 3 ? 0 : 6 ** (failed - 3) * 60);

type Api = Pick<
  Backend,
  | "lockStatus"
  | "listWallets"
  | "unlock"
  | "unlockMixingOnly"
  | "createVault"
  | "generateMnemonic"
  | "checkMnemonic"
  | "importWallet"
  | "authorize"
  | "revokeGrant"
  | "revealMnemonic"
  | "revealLostPhrase"
  | "recoverWithMnemonic"
  | "phraseBackups"
  | "checkNewPhrase"
  | "confirmPhraseBackup"
  | "dropPhraseCheck"
  | "setHomePools"
>;

export class FakeWorld implements Api {
  status: LockStatus = status({ state: "noVault", encrypted: false });
  passphrase = "right";
  /** The fake clock, in ms. */
  clock = 1_700_000_000_000;
  lastFailureAt: number | null = null;
  wallets: WalletSummary[] = [];
  /** Phrases by wallet: what `recoverWithMnemonic` and `revealMnemonic` check and return. */
  phrases = new Map<string, string>();
  checks = new Map<string, MnemonicCheck>();
  generated = PHRASE;
  generated24 = PHRASE_24;
  /** `checkMnemonic` of these phrases answers once the promise settles (a late reply). */
  held = new Map<string, Promise<void>>();

  generateCalls: number[] = [];
  creates: (string | null)[] = [];
  imports: { mnemonic: string; bip39Passphrase: string | null; options: ImportOptions }[] = [];
  importErrors: AppError[] = [];
  createErrors: AppError[] = [];
  /** Holds `generateMnemonic` until it settles (a screen closing mid-call, a double click). */
  generateGate: Promise<void> | null = null;
  generateErrors: AppError[] = [];
  /** Hold `importWallet` and `lockStatus` until they settle; `lockStatus` answers with the state
   * when it was called. */
  importGate: Promise<void> | null = null;
  statusGate: Promise<void> | null = null;
  unlockCalls: { passphrase: string; mixingOnly: boolean }[] = [];
  unlockErrors: AppError[] = [];
  recoveries: { walletId: string; mnemonic: string; bip39Passphrase: string; newPassphrase: string }[] = [];
  recoverErrors: AppError[] = [];
  authorizations: { kind: string; walletId: string | null; credential: string }[] = [];
  revoked: string[] = [];
  revealErrors: AppError[] = [];
  /** `revealLostPhrase` calls: the phone's lock asked. */
  phonePrompts: string[] = [];
  /** The backup record can't be written. */
  recordFull = false;
  /** Holds `revealMnemonic` until it settles (a sheet closing mid-reveal). */
  revealGate: Promise<void> | null = null;
  /** dw-app's backup record by wallet (src/phrase_backup.rs), the generated phrases (true once
   * checked) and the checks handed out. */
  backups = new Map<string, "verified" | "pending">();
  generatedPhrases = new Map<string, boolean>();
  phraseTickets = new Map<string, { phrase: string; positions: number[]; walletId: string | null }>();

  #issue(phrase: string, walletId: string | null) {
    const count = phrase.split(" ").length;
    const positions = [1, 4, 7, 10].map((p) => Math.floor((p * count) / 12));
    const ticket = `check-${this.phraseTickets.size + 1}`;
    this.phraseTickets.set(ticket, { phrase, positions, walletId });
    return { ticket, positions };
  }

  phraseBackups = async () => [...this.backups].map(([walletId, state]) => ({ walletId, state }));

  checkNewPhrase = async (phrase: string) => {
    if (!this.generatedPhrases.has(phrase)) throw appError("invalid_argument");
    return this.#issue(phrase, null);
  };

  dropPhraseCheck = async (ticket: string) => {
    this.phraseTickets.delete(ticket);
    return null;
  };

  confirmPhraseBackup = async (ticket: string, words: string[]) => {
    const check = this.phraseTickets.get(ticket);
    this.phraseTickets.delete(ticket);
    if (!check) throw appError("invalid_argument");
    const all = check.phrase.split(" ");
    if (words.length !== check.positions.length || check.positions.some((p, i) => all[p] !== words[i])) throw appError("invalid_argument");
    if (check.walletId) this.backups.set(check.walletId, "verified");
    else this.generatedPhrases.set(check.phrase, true);
    return !this.recordFull;
  };

  now = () => this.clock;

  lockStatus = async () => {
    const wait = this.lastFailureAt === null ? 0 : this.lastFailureAt + throttleSecs(this.status.failedAttempts) * 1000 - this.clock;
    const answer = { ...this.status, retryAfterSecs: wait > 0 ? Math.ceil(wait / 1000) : null };
    await this.statusGate;
    return answer;
  };

  listWallets = async () => this.wallets;

  /** dw-vault `check_passphrase`: every passphrase check counts a failure, whatever asked. */
  #check(passphrase: string) {
    if (passphrase !== this.passphrase) {
      const failedAttempts = this.status.failedAttempts + 1;
      this.status = { ...this.status, failedAttempts };
      this.lastFailureAt = this.clock;
      const wait = throttleSecs(failedAttempts);
      throw appError("vault.wrong_passphrase", { kind: "wrongPassphrase", failedAttempts, retryAfterSecs: wait || null });
    }
    this.status = { ...this.status, failedAttempts: 0 };
    this.lastFailureAt = null;
  }

  #unlock(passphrase: string, mixingOnly: boolean): LockStatus {
    this.unlockCalls.push({ passphrase, mixingOnly });
    const scripted = this.unlockErrors.shift();
    if (scripted) throw scripted;
    this.#check(passphrase);
    this.status = { ...this.status, state: mixingOnly ? "unlockedMixingOnly" : "unlocked" };
    return this.status;
  }

  unlock = async (passphrase: string) => this.#unlock(passphrase, false);
  unlockMixingOnly = async (passphrase: string) => this.#unlock(passphrase, true);

  createVault = async (passphrase: string | null) => {
    this.creates.push(passphrase);
    const scripted = this.createErrors.shift();
    if (scripted) throw scripted;
    this.status = status({ state: passphrase === null ? "noKeys" : "unlocked", encrypted: passphrase !== null });
    return this.status;
  };

  generateMnemonic = async (wordCount: number) => {
    this.generateCalls.push(wordCount);
    await this.generateGate;
    const scripted = this.generateErrors.shift();
    if (scripted) throw scripted;
    const phrase = wordCount === 24 ? this.generated24 : this.generated;
    this.generatedPhrases.set(phrase, false);
    return phrase;
  };

  checkMnemonic = async (phrase: string): Promise<MnemonicCheck> => {
    await this.held.get(phrase);
    const scripted = this.checks.get(phrase);
    if (scripted) return scripted;
    const words = wordsOf(normalizePhrase(phrase));
    const unknownWordIndices = words.flatMap((w, i) => (BIP39_ENGLISH.includes(w) ? [] : [i]));
    const known = unknownWordIndices.length === 0;
    return {
      wordCount: words.length,
      unknownWordIndices,
      language: known ? "english" : null,
      checksum: known && RESTORE_COUNTS.has(words.length) ? "valid" : "invalid",
    };
  };

  /** What `setHomePools` kept, in order. */
  homePools: { walletId: string; pools: { shielded: number | null; platform: number | null } }[] = [];
  setHomePools = async (walletId: string, pools: { shielded: number | null; platform: number | null }) => {
    this.homePools.push({ walletId, pools });
    return null;
  };

  importWallet = async (mnemonic: string, bip39Passphrase: string | null, options: ImportOptions) => {
    this.imports.push({ mnemonic, bip39Passphrase, options });
    await this.importGate;
    const scripted = this.importErrors.shift();
    if (scripted) throw scripted;
    if (this.status.state === "locked" || this.status.state === "noVault") throw appError(this.status.state === "locked" ? "vault.locked" : "vault.no_vault");
    this.status = { ...this.status, walletsWithSecrets: [...this.status.walletsWithSecrets, NEXT_WALLET].sort() };
    const checked = this.generatedPhrases.get(mnemonic);
    this.generatedPhrases.delete(mnemonic);
    this.backups.set(NEXT_WALLET, checked === false ? "pending" : "verified");
    return NEXT_WALLET;
  };

  authorize: Api["authorize"] = async (purpose, walletId, credential) => {
    this.authorizations.push({ kind: purpose.kind, walletId, credential: credential.kind });
    if (credential.kind === "passphrase") this.#check(credential.passphrase);
    return { id: `grant-${this.authorizations.length}`, purpose, walletId, expiresAt: 0, singleUse: true };
  };

  revokeGrant = async (grantId: string) => {
    this.revoked.push(grantId);
    return null;
  };

  revealMnemonic = async (walletId: string) => {
    await this.revealGate;
    const scripted = this.revealErrors.shift();
    if (scripted) throw scripted;
    const phrase = this.phrases.get(walletId);
    if (!phrase) throw appError("vault.no_secret");
    return { phrase, bip39Passphrase: "", check: this.#issue(phrase, walletId) };
  };

  revealLostPhrase = async (walletId: string) => {
    this.phonePrompts.push(walletId);
    return this.revealMnemonic(walletId);
  };

  recoverWithMnemonic = async (walletId: string, mnemonic: string, bip39Passphrase: string, newPassphrase: string) => {
    this.recoveries.push({ walletId, mnemonic, bip39Passphrase, newPassphrase });
    const scripted = this.recoverErrors.shift();
    if (scripted) throw scripted;
    if (this.phrases.get(walletId) !== mnemonic) throw appError("vault.recovery_mismatch");
    this.backups.set(walletId, "verified");
    const walletsWithoutSecrets = this.status.walletsWithSecrets.filter((w) => w !== walletId);
    this.status = status({ walletsWithSecrets: [walletId] });
    this.passphrase = newPassphrase;
    return { status: this.status, walletsWithoutSecrets };
  };
}

/** Lets pending promise callbacks run. */
export const settle = () => new Promise((r) => setTimeout(r, 0));
