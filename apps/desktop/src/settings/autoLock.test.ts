// Auto lock (IOS-015, U-04 D12): armed only while an encrypted vault holds its key, restarted by
// input, and firing once.

import { describe, expect, it } from "vitest";
import { armedFor, AutoLockTimer, defaultAutoLockSecs, LOCK_ON_LEAVE_SECS, type AutoLockClock } from "./autoLock";
import { AUTO_LOCK_CHOICES, autoLockChoices } from "./security";

function clock() {
  let now = 0;
  const timers = new Map<number, { at: number; fn: () => void }>();
  let next = 1;
  const c: AutoLockClock & { advance(ms: number): void; pending(): number; setBack(ms: number): void } = {
    now: () => now,
    setTimeout: (fn, ms) => {
      timers.set(next, { at: now + ms, fn });
      return next++;
    },
    clearTimeout: (id) => void timers.delete(id as number),
    advance(ms) {
      const end = now + ms;
      for (;;) {
        const due = [...timers.entries()].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!due) break;
        timers.delete(due[0]);
        now = due[1].at;
        due[1].fn();
      }
      now = end;
    },
    pending: () => timers.size,
    setBack: (ms) => void (now -= ms),
  };
  return c;
}

describe("auto lock", () => {
  it("IOS015_armedOnlyWhileAnEncryptedVaultHoldsItsKey", () => {
    expect(armedFor("unlocked", true)).toBe(true);
    expect(armedFor("unlockedMixingOnly", true)).toBe(true);
    expect(armedFor("locked", true)).toBe(false);
    expect(armedFor("unencrypted", false)).toBe(false);
    expect(armedFor("noVault", false)).toBe(false);
    expect(armedFor(undefined, undefined)).toBe(false);
  });

  it("IOS015_locksAfterTheWaitWithoutInput", () => {
    const c = clock();
    const t = new AutoLockTimer(c);
    let locks = 0;
    t.arm(60, () => locks++);
    c.advance(59_000);
    expect(locks).toBe(0);
    c.advance(1_000);
    expect(locks).toBe(1);
    expect(t.armed).toBe(false);
    c.advance(120_000);
    expect(locks).toBe(1);
  });

  it("a wall clock set back never holds the lock off; a small NTP step does not lock", () => {
    const c = clock();
    const t = new AutoLockTimer(c);
    let locks = 0;
    t.arm(60, () => locks++);
    c.advance(30_000);
    c.setBack(2_000);
    t.activity();
    expect(locks).toBe(0);
    c.advance(10_000);
    c.setBack(86_400_000);
    // The next input, or the timer, finds the lock due.
    expect(t.expired()).toBe(true);
    t.activity();
    expect(locks).toBe(1);
  });

  it("IOS015_inputRestartsTheWait", () => {
    const c = clock();
    const t = new AutoLockTimer(c);
    let locks = 0;
    t.arm(60, () => locks++);
    c.advance(50_000);
    t.activity();
    c.advance(50_000);
    expect(locks).toBe(0);
    // Many events cost no new timers: the one timer checks the last input when it fires.
    for (let i = 0; i < 100; i++) t.activity();
    expect(c.pending()).toBe(1);
    c.advance(60_000);
    expect(locks).toBe(1);
  });

  it("IOS015_disarmingStopsIt", () => {
    const c = clock();
    const t = new AutoLockTimer(c);
    let locks = 0;
    t.arm(60, () => locks++);
    t.disarm();
    t.activity();
    c.advance(600_000);
    expect(locks).toBe(0);
    expect(c.pending()).toBe(0);
  });

  it("expireIfDue fires immediately once the idle deadline has passed even before a throttled timer callback", () => {
    let now = 0;
    const c: AutoLockClock = {
      now: () => now,
      setTimeout: () => 1, // simulates a throttled or sleep-delayed timer that has not fired yet
      clearTimeout: () => undefined,
    };
    const t = new AutoLockTimer(c);
    let locks = 0;
    t.arm(60, () => locks++);
    now = 59_999;
    expect(t.expired()).toBe(false);
    expect(t.expireIfDue()).toBe(false);
    expect(locks).toBe(0);

    now = 60_000;
    expect(t.expired()).toBe(true);
    expect(t.expireIfDue()).toBe(true);
    expect(locks).toBe(1);
    expect(t.armed).toBe(false);
    // Calling again after firing is a no-op.
    expect(t.expireIfDue()).toBe(false);
    expect(locks).toBe(1);
  });

  it("activity after an elapsed deadline locks instead of extending the timer", () => {
    let now = 0;
    const c: AutoLockClock = {
      now: () => now,
      setTimeout: () => 1,
      clearTimeout: () => undefined,
    };
    const t = new AutoLockTimer(c);
    let locks = 0;
    t.arm(60, () => locks++);
    now = 90_000;
    t.activity();
    expect(locks).toBe(1);
    expect(t.armed).toBe(false);
  });
});

describe("a phone's Auto-Lock", () => {
  it("starts at a minute on a phone and never on a computer", () => {
    expect(defaultAutoLockSecs(true)).toBe(60);
    expect(defaultAutoLockSecs(false)).toBeNull();
  });

  it("offers Immediately first and Never last on a phone; a computer's choices are as before", () => {
    const phone = autoLockChoices(true).map((c) => c.secs);
    expect(phone[0]).toBe(LOCK_ON_LEAVE_SECS);
    expect(phone.at(-1)).toBeNull();
    expect(phone).toEqual([LOCK_ON_LEAVE_SECS, 60, 300, 3600, 86_400, null]);
    expect(autoLockChoices(false)).toBe(AUTO_LOCK_CHOICES);
    expect(autoLockChoices(true)[0].label).toBe("Immediately");
  });
});
