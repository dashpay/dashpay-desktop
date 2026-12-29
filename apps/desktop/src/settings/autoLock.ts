// Auto lock (IOS-015, U-04 D12): on a computer after the chosen time without keyboard, pointer or
// wheel input in the window; on a phone after that long away from the app, never in front
// (app/appPresence.ts). The vault locks as the Lock button locks it, except that mixing goes on while a
// wallet mixes (dw-engine `auto_lock_vault`). Armed only while an encrypted vault holds its key
// (E0-04 §4.8: armed only while the key is held); a
// screen showing a flow's progress is not activity, so it does not hold the lock off.

import type { LockStateName } from "../api/generated/types";

/** "Immediately", a phone's choice: the wallet locks as soon as the app leaves the screen (the
 * native shell one second into the background, docs/design/MOBILE-UNLOCK.md; the renderer when the
 * page is hidden), and never after a second without a tap in front. */
export const LOCK_ON_LEAVE_SECS = 1;

/** The Auto-Lock a fresh install starts with: a minute on a phone, as the official Dash wallets
 * do; never on a computer. dw-app's `UiSettings::default()` (settings.rs) is the same per build. */
export const defaultAutoLockSecs = (mobile: boolean): number | null => (mobile ? 60 : null);

/** While a phone's screen is kept on for a long catch-up, it never sleeps, so nothing leaves the
 * app when its user does: without a touch for the Auto-Lock time, and at least this long, it locks. */
export const AWAKE_LOCK_MIN_SECS = 60;

/** A wall clock this far behind the last input was set back (an NTP step is smaller): the lock is due. */
export const CLOCK_BACK_MS = 5_000;

/** The input that counts as activity. */
export const ACTIVITY_EVENTS = ["keydown", "pointerdown", "pointermove", "wheel"] as const;

export interface AutoLockClock {
  now(): number;
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(id: unknown): void;
}

const SYSTEM: AutoLockClock = {
  now: () => Date.now(),
  setTimeout: (fn, ms) => globalThis.setTimeout(fn, ms),
  clearTimeout: (id) => globalThis.clearTimeout(id as ReturnType<typeof setTimeout>),
};

/** Whether auto lock runs for a vault in `state` (encrypted, its key held). */
export const armedFor = (state: LockStateName | undefined, encrypted: boolean | undefined) =>
  encrypted === true && (state === "unlocked" || state === "unlockedMixingOnly");

/** The timer itself: `arm` with the wait and the lock call, `activity` on input, `disarm` when the
 * vault locks or the setting goes to Never. The timer checks the last input when it fires rather
 * than restarting on every event, so a moving pointer costs no timer churn. */
export class AutoLockTimer {
  #secs: number | null = null;
  #onExpire: (() => void) | null = null;
  #last = 0;
  #timer: unknown = null;

  constructor(private readonly clock: AutoLockClock = SYSTEM) {}

  get armed(): boolean {
    return this.#secs !== null;
  }

  /** Whether the armed timer's idle deadline has already passed (`now >= last + secs * 1000`), or
   * the wall clock was set back past the last input (`CLOCK_BACK_MS`): a clock set back never
   * holds the lock off. */
  expired(): boolean {
    return this.#secs !== null && this.#left(this.clock.now()) <= 0;
  }

  /** Milliseconds before the lock at `now`; none once the clock went back past the last input. */
  #left(now: number): number {
    if (now < this.#last - CLOCK_BACK_MS) return 0;
    return this.#last + (this.#secs ?? 0) * 1000 - now;
  }

  /** Fires immediately if armed and the idle deadline has already passed; returns whether it fired. */
  expireIfDue(): boolean {
    if (!this.expired()) return false;
    const expire = this.#onExpire;
    this.disarm();
    expire?.();
    return true;
  }

  arm(secs: number, onExpire: () => void) {
    this.disarm();
    this.#secs = secs;
    this.#onExpire = onExpire;
    this.#last = this.clock.now();
    this.#schedule(secs * 1000);
  }

  disarm() {
    if (this.#timer !== null) this.clock.clearTimeout(this.#timer);
    this.#timer = null;
    this.#secs = null;
    this.#onExpire = null;
  }

  activity() {
    if (this.#secs === null) return;
    if (this.expireIfDue()) return;
    this.#last = this.clock.now();
  }

  #schedule(ms: number) {
    this.#timer = this.clock.setTimeout(() => this.#fire(), ms);
  }

  #fire() {
    this.#timer = null;
    if (this.#secs === null) return;
    const left = this.#left(this.clock.now());
    if (left > 0) return this.#schedule(left);
    const expire = this.#onExpire;
    this.disarm();
    expire?.();
  }
}
