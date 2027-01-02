// Forgot passphrase (IOS-014, U-02 D11): the Swift `SecurityViewModel` flow, ported. A recovery
// phrase that derives one of the vault's wallets replaces the vault with one encrypted by a new
// passphrase; every other wallet with secrets becomes watch-only, which the user is told first.

import type { Backend } from "../api/backend";
import { hasCode, isAppError } from "../api/backend";
import type { DeviceUnlockStatus } from "../api/generated/types";
import { DEVICE_CREDENTIAL, isPinCredential, pinCredential } from "../app/deviceUnlock";
import { t } from "../i18n";
import { show } from "../i18n/core";
import { failureText, listed, Model, type WalletChoice } from "./model";
import { passphraseProblem } from "./passphrase";
import { PhraseEntry } from "./phraseEntry";

export type ForgotStep =
  /** Nothing to recover: the vault holds no wallet's secrets. */
  | "unavailable"
  | "loading"
  /** Which wallet's phrase the user has (several wallets with secrets). */
  | "wallet"
  /** The other wallets lose their keys. */
  | "consequences"
  | "phrase"
  | "newPassphrase"
  | "working"
  | "done"
  | "failed";

export const ForgotText = {
  get prompt() {
    return t("onboarding.forgot.prompt");
  },
  get reset() {
    return t("onboarding.forgot.reset");
  },
  consequences: (names: string[]) =>
    t("onboarding.forgot.consequences", { names: listedNames(names), count: names.length }),
  walletsWithoutSecrets: (names: string[]) => t("onboarding.forgot.walletsWithoutSecrets", { names: listedNames(names) }),
};

/** Whether a passphrase the user typed opens the vault a reset replaces, so its copy can still be opened:
 * a PIN's or the phone's lock's secret goes with the reset. `unlock`: the phone's answer before the reset,
 * `null` until it came. */
export const opensWithTyped = (unlock: Pick<DeviceUnlockStatus, "pin" | "protected"> | null, mobile: boolean): boolean =>
  !mobile || (unlock !== null && !unlock.pin && !unlock.protected);

/** The names joined, each isolated on its own when it needs it, so a bidi control in one cannot
 * reorder the names after it. */
const listedNames = (names: string[]) => listed(names.map((n) => show(n, { locale: undefined, isolate: t.language.dir === "rtl" })));

/** `listWallets`: the wallets' ids and names, all a locked window may read of them, and the accounts whose keys a
 * wallet's phrase keeps too. */
type Api = Pick<Backend, "lockStatus" | "checkMnemonic" | "recoverWithMnemonic"> &
  Partial<Pick<Backend, "setPinBiometric">> & { listWallets(): Promise<{ walletId: string; name: string; accounts?: string[] }[]> };

/** A wallet's name, or its id's first digits when the window has no summary for it. */
const nameOf = (walletId: string, names: Map<string, string>) => names.get(walletId) ?? t("onboarding.forgot.unnamedWallet", { id: walletId.slice(0, 8) });

export class ForgotPassphraseModel extends Model {
  step: ForgotStep = "loading";
  wallets: WalletChoice[] = [];
  walletId: string | null = null;
  readonly entry: PhraseEntry;
  error: string | null = null;
  /** Names of the wallets left watch-only by the recovery. */
  walletsWithoutSecrets: string[] = [];
  /** The replaced vault is kept, as after every reset, and nothing said so yet. */
  oldVaultStays = false;
  #bip39 = "";
  #names = new Map<string, string>();

  constructor(private readonly api: Api) {
    super();
    this.entry = new PhraseEntry(api.checkMnemonic);
  }

  /** The other wallets with secrets: they become watch-only. */
  get others(): string[] {
    return this.wallets.filter((w) => w.walletId !== this.walletId).map((w) => w.name);
  }

  async load() {
    try {
      const [status, summaries] = await Promise.all([this.api.lockStatus(), this.api.listWallets()]);
      this.#names = new Map(summaries.map((s) => [s.walletId, s.name]));
      const order = summaries.map((s) => s.walletId);
      const rank = (id: string) => (order.includes(id) ? order.indexOf(id) : order.length);
      const kept = new Set(summaries.flatMap((s) => s.accounts ?? []));
      this.wallets = status.walletsWithSecrets
        .filter((id) => !kept.has(id))
        .toSorted((a, b) => rank(a) - rank(b))
        .map((walletId) => ({ walletId, name: nameOf(walletId, this.#names) }));
    } catch (e) {
      return this.#fail(failureText(e));
    }
    if (this.wallets.length === 0) this.#go("unavailable");
    else if (this.wallets.length === 1) this.chooseWallet(this.wallets[0].walletId);
    else this.#go("wallet");
  }

  chooseWallet(walletId: string) {
    if (!this.wallets.some((w) => w.walletId === walletId)) return;
    this.walletId = walletId;
    this.#go(this.others.length > 0 ? "consequences" : "phrase");
  }

  acceptConsequences() {
    if (this.step === "consequences") this.#go("phrase");
  }

  async updatePhrase(text: string) {
    this.error = null;
    await this.entry.update(text, () => this.changed());
  }

  setBip39Passphrase(text: string) {
    this.#bip39 = text;
  }

  continuePhrase() {
    if (this.step !== "phrase" || !this.entry.valid) return;
    this.#go("newPassphrase");
  }

  /** The passphrase fields changed: the last refusal no longer applies. */
  passphraseEdited() {
    this.error = null;
    this.changed();
  }

  /** Replaces the vault with one encrypted by `passphrase`. The phrase is dropped whatever the
   * outcome; a mismatch returns to the phrase step. */
  async submitNewPassphrase(passphrase: string, confirmation: string) {
    const phrase = this.entry.phrase;
    if (this.step !== "newPassphrase" || !phrase || !this.walletId) return;
    const problem = passphraseProblem(passphrase, confirmation);
    if (problem) {
      this.error = problem;
      this.changed();
      return;
    }
    await this.#recover(phrase, this.walletId, passphrase);
  }

  /** On a phone with a screen lock: the new vault is protected by the phone's lock
   * (docs/design/MOBILE-UNLOCK.md), after its prompt. */
  async useDeviceLock() {
    const phrase = this.entry.phrase;
    if (this.step !== "newPassphrase" || !phrase || !this.walletId) return;
    await this.#recover(phrase, this.walletId, DEVICE_CREDENTIAL);
  }

  /** On a phone whose build makes PIN wallets: the restored wallet opens with a new app PIN (set
   * twice by the screen), and with the phone's biometric when `biometric` (its prompt shows). */
  async usePin(pin: string, biometric: boolean) {
    const phrase = this.entry.phrase;
    if (this.step !== "newPassphrase" || !phrase || !this.walletId) return;
    await this.#recover(phrase, this.walletId, pinCredential(pin), biometric);
  }

  async #recover(phrase: string, walletId: string, passphrase: string, biometric = false) {
    this.error = null;
    this.#go("working");
    try {
      const result = await this.api.recoverWithMnemonic(walletId, phrase, this.#bip39, passphrase);
      // The phrase was just typed in full: dw-app records the wallet as backed up.
      // Turned down or failed, the PIN alone opens it; Security turns the biometric on later.
      if (biometric && isPinCredential(passphrase)) await this.api.setPinBiometric?.(passphrase, true).catch(() => undefined);
      this.#dropSecrets();
      this.walletsWithoutSecrets = result.walletsWithoutSecrets.map((id) => nameOf(id, this.#names));
      this.oldVaultStays = this.others.length === 0;
      this.#go("done");
    } catch (e) {
      this.#dropSecrets();
      // A mismatch, or a phone prompt that was closed or refused: back to the phrase, which went.
      // A recovery that needs a restart first fails here: a retry before it would be refused too.
      if (hasCode(e, "vault.recovery_mismatch") || (isAppError(e) && e.code.startsWith("app.device_unlock_") && e.code !== "app.device_unlock_restart")) {
        this.error = failureText(e);
        this.#go("phrase");
      } else this.#fail(failureText(e));
    }
  }

  back() {
    this.error = null;
    switch (this.step) {
      case "consequences":
        this.#go("wallet");
        return;
      case "phrase":
        this.#dropSecrets();
        if (this.others.length > 0) this.#go("consequences");
        else if (this.wallets.length > 1) this.#go("wallet");
        return;
      case "newPassphrase":
        // Back to the phrase as typed: only a refused reset or leaving the phrase drops it.
        this.#go("phrase");
        return;
      case "failed":
        if (this.walletId) this.#go("phrase");
        else {
          this.#go("loading");
          void this.load();
        }
        return;
      default:
    }
  }

  /** Drops every secret (the flow closed). */
  dispose() {
    this.#dropSecrets();
  }

  #dropSecrets() {
    this.entry.clear();
    this.#bip39 = "";
  }

  #fail(message: string) {
    this.error = message;
    this.#go("failed");
  }

  #go(step: ForgotStep) {
    this.step = step;
    this.changed();
  }
}
