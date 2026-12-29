// The lock screen (IOS-012, IOS-013, QT-111, QT-112): the Swift `LockViewModel`, ported (U-02 D8).
// The vault throttles by itself (dw-vault `throttle_wait_secs`: 6^(n−3) minutes from the third
// failure) and stores the failure count in its file; the policy adds the count of attempts left
// and the cut-off at eight, after which only Forgot passphrase is offered. Every prompt that
// checks the vault passphrase (the lock screen, the unlock sheet, the onboarding unlock step,
// Show Recovery Phrase) goes through `LockModel.attempt`, as every one counts a failure (D12).

import type { Backend } from "../api/backend";
import { hasCode, isAppError, pinAttemptsLeft, retryAfterSecs } from "../api/backend";
import type { LockStateName, LockStatus } from "../api/generated/types";
import { t } from "../i18n";
import { isPinCredential, wrongPinText } from "../app/pin";
import { failureText, Model, tryAgainIn } from "./model";
import { monotonicMs } from "../app/monotonic";

export type LockVerdict = { kind: "allowed" } | { kind: "wait"; secs: number } | { kind: "disabled" };

export const LockoutPolicy = {
  freeAttempts: 3,
  disabledAfter: 8,
  /** Three failures are free; after `n ≥ 3` the next attempt waits `6^(n−3)` minutes; at
   * eight passphrase entry stops. */
  verdict(failures: number): LockVerdict {
    if (failures >= this.disabledAfter) return { kind: "disabled" };
    if (failures < this.freeAttempts) return { kind: "allowed" };
    return { kind: "wait", secs: this.waitSecs(failures) };
  },
  /** The wait after `failures ≥ 3`, as dw-vault's. */
  waitSecs(failures: number): number {
    return 60 * 6 ** (failures - this.freeAttempts);
  },
  attemptsRemaining(failures: number): number {
    return Math.max(0, this.disabledAfter - failures);
  },
};

export const LockText = {
  get title() {
    return t("lock.title");
  },
  get prompt() {
    return t("lock.prompt");
  },
  get disabled() {
    return t("lock.disabled");
  },
  attemptsRemaining: (count: number) => t("lock.attemptsRemaining", { count }),
};

type Api = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly">;

export class LockModel extends Model {
  lockState: LockStateName | null = null;
  failedAttempts = 0;
  /** When the next attempt is accepted (ms since the epoch); `null` when it is now. */
  retryAt: number | null = null;
  /** Eight failures: only Forgot passphrase is offered. */
  disabled = false;
  #pinGone = false;
  message: string | null = null;
  /** The tries left a wrong PIN's `message` says, while it says them; `null` otherwise. */
  get pinTriesLeft(): number | null {
    return this.message !== null && this.message === this.#pinLine ? this.#pinLeft : null;
  }
  #pinLine: string | null = null;
  #pinLeft: number | null = null;
  /** The engine's code for the last refused attempt (a cancelled phone prompt reads differently). */
  code: string | null = null;
  /** The last attempt was an app PIN: its refusals read as the pad's (no sentence, a countdown). */
  pin = false;
  working = false;
  /** The vault holds secrets of at least one wallet, so Forgot passphrase can recover it. */
  canRecover = false;
  /** The vault was read and holds no wallet's secrets. */
  empty = false;
  /** Bumped by every read and by each attempt's start and end: a read answered after a later
   * one started, or across an attempt, is stale. */
  #seq = 0;

  constructor(
    private readonly api: Api,
    private readonly now: () => number = monotonicMs,
  ) {
    super();
  }

  /** Seconds until the next attempt; `null` when it is accepted now. */
  get retryAfterSecs(): number | null {
    if (this.retryAt === null) return null;
    const left = Math.ceil((this.retryAt - this.now()) / 1000);
    return left > 0 ? left : null;
  }

  /** No passphrase is taken now: disabled, or waiting. */
  get blocked(): boolean {
    return this.disabled || this.retryAt !== null;
  }

  get locked(): boolean {
    return this.lockState === "locked" || this.lockState === "unlockedMixingOnly";
  }

  /** Reads the vault's count and wait, so a restart keeps both. */
  async load() {
    const seq = ++this.#seq;
    try {
      const status = await this.api.lockStatus();
      if (seq === this.#seq) this.#apply(status);
      else {
        // An attempt answered meanwhile: its count and wait are newer, but not what the vault
        // holds, which no attempt reports (D29).
        this.lockState ??= status.state;
        this.canRecover = status.encrypted && status.walletsWithSecrets.length > 0;
        this.empty = status.encrypted && !this.canRecover;
        // The attempt judged its count without `canRecover`: with it, eight failures may be the
        // cut-off rather than a wait (review r2-Sol minor 1).
        if (!this.disabled && this.#verdict(this.failedAttempts).kind === "disabled") {
          this.disabled = true;
          this.retryAt = null;
          this.message = LockText.disabled;
        }
        this.changed();
      }
    } catch (e) {
      if (seq !== this.#seq) return;
      this.message = failureText(e);
      this.changed();
    }
  }

  /** Clears a wait that has run out; the screen calls it on a timer. */
  refresh() {
    if (this.retryAt === null || this.retryAfterSecs !== null) return;
    this.retryAt = null;
    if (!this.disabled) this.message = null;
    this.changed();
  }

  /** Unlocks fully, or for mixing only. Refused while waiting or disabled; `true` on success. */
  unlock(passphrase: string, mixingOnly: boolean): Promise<boolean> {
    return this.attempt(passphrase, (p) => (mixingOnly ? this.api.unlockMixingOnly(p) : this.api.unlock(p)));
  }

  async device(check: () => Promise<LockStatus | void>): Promise<boolean> {
    this.refresh();
    if (this.working || this.blocked) return false;
    this.working = true;
    this.#seq++;
    this.message = null;
    this.changed();
    try {
      const status = await check();
      if (status) this.#apply(status);
      return true;
    } catch (error) {
      if (hasCode(error, "vault.passphrase_stale")) this.message = t("settings.security.deviceStale");
      else if (hasCode(error, "vault.quick_unlock_unavailable")) this.message = t("settings.security.deviceFailed");
      else this.message = failureText(error);
      return false;
    } finally {
      this.working = false;
      this.#seq++;
      this.changed();
    }
  }

  /** One check of the vault passphrase by `check` (which throws the engine's error when it is
   * wrong), under the policy: refused while waiting or disabled, a failure counted and worded as
   * on the lock screen. `check` may return the vault's new status. `true` on success. */
  async attempt(passphrase: string, check: (passphrase: string) => Promise<LockStatus | null | void>): Promise<boolean> {
    if (this.working) return false;
    this.refresh();
    this.code = null;
    if (this.disabled) return this.#say(LockText.disabled);
    const wait = this.retryAfterSecs;
    if (wait !== null) return this.#say(tryAgainIn(wait));
    if (!passphrase) return this.#say(t("lock.passphraseRequired"));
    this.working = true;
    this.code = null;
    this.pin = isPinCredential(passphrase);
    this.#seq++;
    this.changed();
    try {
      const status = await check(passphrase);
      this.message = null;
      if (status) this.#apply(status);
      else {
        // A good passphrase resets the vault's count.
        this.failedAttempts = 0;
        this.retryAt = null;
      }
      return true;
    } catch (e) {
      this.code = isAppError(e) ? e.code : null;
      if (hasCode(e, "vault.wrong_passphrase")) {
        const failures = e.data?.kind === "wrongPassphrase" ? e.data.failedAttempts : this.failedAttempts + 1;
        this.#failed(failures, retryAfterSecs(e));
      } else if (hasCode(e, "vault.throttled")) {
        this.#wait(retryAfterSecs(e));
        this.message = this.pin ? null : tryAgainIn(retryAfterSecs(e));
      } else if (hasCode(e, "app.pin_wrong")) {
        // The dots shake; the line says Wrong PIN, and for the last three what the last try does (docs/design/MOBILE-UNLOCK.md "App PIN").
        const left = pinAttemptsLeft(e);
        this.message = left === null ? null : wrongPinText(t, left);
        this.#pinLine = this.message;
        this.#pinLeft = left;
      } else if (hasCode(e, "app.pin_wait")) {
        this.#wait(retryAfterSecs(e));
        this.message = null;
      } else if (hasCode(e, "app.pin_destroyed")) {
        // The PIN and its biometric are gone: only the recovery phrase opens the wallet now, and a
        // later read of the vault (its own count says nothing of the PIN) does not undo that.
        this.#pinGone = true;
        this.disabled = true;
        this.retryAt = null;
        this.message = null;
      } else if (hasCode(e, "app.pin_biometric_changed") || hasCode(e, "app.pin_biometric_unavailable")) {
        this.message = null;
      } else if (hasCode(e, "app.device_unlock_cancelled")) {
        // The user chose not to answer the phone's prompt ("Use passphrase", Cancel): nothing to say.
        // A prompt that timed out (the app closed it, unanswered) is said; the lock screen fades it.
        this.message = null;
      } else {
        this.message = failureText(e);
      }
      return false;
    } finally {
      this.working = false;
      this.#seq++;
      this.changed();
    }
  }

  #apply(status: LockStatus) {
    this.lockState = status.state;
    this.failedAttempts = status.failedAttempts;
    this.canRecover = status.encrypted && status.walletsWithSecrets.length > 0;
    this.empty = status.encrypted && !this.canRecover;
    this.disabled = this.#pinGone || this.#verdict(this.failedAttempts).kind === "disabled";
    // The vault's wait counts from its last failure, so it is the one to trust here.
    const waited = this.retryAt !== null;
    this.#wait(status.retryAfterSecs ?? 0);
    if (this.disabled) this.message = LockText.disabled;
    else if (this.retryAt !== null) this.message = tryAgainIn(this.retryAfterSecs ?? 0);
    // A wait the vault no longer has goes with its words, as `refresh` does when one runs out.
    else if (waited) this.message = null;
    this.changed();
  }

  #failed(failures: number, vaultWait: number) {
    this.failedAttempts = failures;
    const verdict = this.#verdict(failures);
    this.disabled = verdict.kind === "disabled";
    if (this.disabled) {
      this.retryAt = null;
      this.message = LockText.disabled;
      return;
    }
    const wait = Math.max(verdict.kind === "wait" ? verdict.secs : 0, vaultWait);
    this.#wait(wait);
    this.message =
      wait > 0
        ? `${t("lock.wrongPassphrase")} ${tryAgainIn(wait)}`
        : `${t("lock.wrongPassphrase")} ${LockText.attemptsRemaining(LockoutPolicy.attemptsRemaining(failures))}`;
  }

  /** The policy's verdict, except that a vault with nothing to recover keeps waiting past the
   * cut-off: Forgot passphrase cannot help it, and it would never take a passphrase again. */
  #verdict(failures: number): LockVerdict {
    const verdict = LockoutPolicy.verdict(failures);
    return verdict.kind === "disabled" && !this.canRecover ? { kind: "wait", secs: LockoutPolicy.waitSecs(failures) } : verdict;
  }

  #wait(secs: number) {
    this.retryAt = secs > 0 ? this.now() + secs * 1000 : null;
  }

  #say(message: string): false {
    this.message = message;
    this.changed();
    return false;
  }
}
