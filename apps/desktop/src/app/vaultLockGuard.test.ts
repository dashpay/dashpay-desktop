// Root-level Auto-Lock and native Lock Wallet guard: stays alive above the root ErrorBoundary so
// a root render crash cannot disarm the idle timer, lose lockStatus to TanStack Query GC after
// 5 minutes, or proceed past a failed Auto-Lock.

import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ShellEvent } from "../api/generated/commands";
import type { LockOutcome, LockStatus } from "../api/generated/types";
import { closeWalletGate, confirmLockState, disposeConfirm, followLockStatus, guardWhileLocked, LOCK_ANSWER_MS, lockAsked, lockGeneration, resetWalletGate, seedLockStatus, subscribeLockEnd, walletGateClosed } from "../api/lockGate";
import type { Backend } from "../api/backend";
import { keys } from "../api/queries";
import type { AutoLockClock } from "../settings/autoLock";
import { DEFAULT_PREFS, ui } from "./ui";
import { installDeviceBridge, webDeviceInfo, device } from "./device";
import { LOCK_ON_LEAVE_SECS } from "../settings/autoLock";
import { deviceUnlockKey } from "./useDeviceUnlock";
import { startVaultLockGuard } from "./vaultLockGuard";
import { lockedBy, promptMayStart, promptWaitsForTap } from "./lockPromptWait";
import { overOwnSurface, ownSurfaceUntilReturn } from "./appPresence";
import { dropShellToast, showShellToast } from "../components/toast";
import { SecurityText } from "../settings/security";

vi.mock("../components/toast", async (original) => ({
  ...(await original<typeof import("../components/toast")>()),
  showShellToast: vi.fn(),
  dropShellToast: vi.fn(),
}));

const initialUi = ui.get();

function fakeClock(start = 0) {
  let now = start;
  const timers = new Map<number, { at: number; fn: () => void }>();
  let next = 1;
  return {
    now: () => now,
    setTimeout: (fn: () => void, ms: number) => {
      timers.set(next, { at: now + ms, fn });
      return next++;
    },
    clearTimeout: (id: unknown) => {
      timers.delete(id as number);
    },
    /** Advances virtual clock and fires due timers in order. */
    advance(ms: number) {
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
    /** Jumps clock forward without firing timers (simulates OS sleep or throttled timer callback). */
    jumpWithoutFiring(ms: number) {
      now += ms;
    },
  } satisfies AutoLockClock & { advance(ms: number): void; jumpWithoutFiring(ms: number): void };
}

function fakeTarget() {
  const listeners = new Map<string, Set<(e: Event) => void>>();
  return {
    addEventListener(type: string, fn: EventListenerOrEventListenerObject) {
      const cb = typeof fn === "function" ? fn : (e: Event) => fn.handleEvent(e);
      (listeners.get(type) ?? listeners.set(type, new Set()).get(type)!).add(cb);
    },
    removeEventListener(type: string, fn: EventListenerOrEventListenerObject) {
      if (typeof fn === "function") listeners.get(type)?.delete(fn);
    },
    dispatchEvent(e: Event) {
      for (const cb of listeners.get(e.type) ?? []) cb(e);
      return true;
    },
    emit(type: string, extra: Record<string, unknown> = {}) {
      const ev = { type, preventDefault: vi.fn(), ...extra } as unknown as Event;
      this.dispatchEvent(ev);
      return ev;
    },
  };
}

/** A page the test hides and shows (`document.visibilityState`). */
function fakePage() {
  const target = fakeTarget();
  let state: DocumentVisibilityState = "visible";
  return {
    addEventListener: target.addEventListener.bind(target),
    removeEventListener: target.removeEventListener.bind(target),
    get visibilityState() {
      return state;
    },
    set(next: DocumentVisibilityState) {
      state = next;
      target.emit("visibilitychange");
    },
  };
}

function unlockedStatus(): LockStatus {
  return { state: "unlocked", encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };
}

function lockedStatus(): LockStatus {
  return { ...unlockedStatus(), state: "locked" };
}

function unencryptedStatus(): LockStatus {
  return { state: "unlocked", encrypted: false, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };
}

function lockOutcome(): LockOutcome {
  return {
    status: { ...unlockedStatus(), state: "locked" },
    flows: [],
    flowsOmitted: 0,
    walletsWithSecretsOmitted: 0,
  };
}

/** The phone's unlock state was read, and asks for no new PIN. */
const noNewPinDue = (client: QueryClient) => client.setQueryData(deviceUnlockKey(client.getQueryData<LockStatus>(keys.lockStatus)), {});

function setup(
  options: {
    autoLockSecs?: number | null;
    lockImpl?: () => Promise<LockOutcome>;
    autoLockImpl?: () => Promise<LockOutcome>;
    clockStart?: number;
    seedStatus?: boolean;
    gateClosed?: boolean;
    followGate?: boolean;
    gcTime?: number;
    page?: ReturnType<typeof fakePage>;
    shellKeepsClock?: boolean;
  } = {},
) {
  const client = new QueryClient(options.gcTime !== undefined ? { defaultOptions: { queries: { gcTime: options.gcTime } } } : undefined);
  resetWalletGate(options.gateClosed ?? false);
  const unfollow = options.followGate ? followLockStatus(client) : () => undefined;
  if (options.seedStatus !== false) {
    client.setQueryData(keys.lockStatus, unlockedStatus());
  }
  ui.set({ ...initialUi, prefs: { ...DEFAULT_PREFS, autoLockSecs: options.autoLockSecs === undefined ? 60 : options.autoLockSecs } });

  const shellListeners = new Set<(event: ShellEvent) => void>();
  const lock = vi.fn(() => (options.lockImpl ? options.lockImpl() : Promise.resolve(lockOutcome())));
  // An auto lock counts as a lock too: the tests below count every lock the guard makes.
  const autoLock = vi.fn(() => {
    const counted = lock();
    return options.autoLockImpl ? options.autoLockImpl() : counted;
  });
  const shellSync = vi.fn(() => Promise.resolve(null));
  const backend = {
    lock,
    autoLock,
    shellSync,
    onShellEvent: vi.fn(async (listener: (event: ShellEvent) => void) => {
      shellListeners.add(listener);
      return () => {
        shellListeners.delete(listener);
      };
    }),
  };
  const clock = fakeClock(options.clockStart ?? 0);
  const target = fakeTarget();
  const guard = startVaultLockGuard(backend, client, { clock, target, bindBrowserShortcut: true, page: options.page ?? null, shellKeepsClock: options.shellKeepsClock });
  const dispose = guard.dispose;
  guard.dispose = () => {
    dispose();
    unfollow();
  };
  return {
    client,
    backend,
    clock,
    target,
    guard,
    emitShell: (event: ShellEvent) => shellListeners.forEach((l) => l(event)),
  };
}

afterEach(() => {
  ui.set(initialUi);
  disposeConfirm();
  resetWalletGate(false);
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const flushMicrotasks = async () => {
  for (let i = 0; i < 6; i += 1) await Promise.resolve();
};

describe("VaultLockGuard", () => {
  it("auto-locks with autoLock, says when mixing continues, and locks manually with lock", async () => {
    const mixing = setup({
      autoLockSecs: 60,
      autoLockImpl: () => Promise.resolve({ ...lockOutcome(), status: { ...lockedStatus(), mixingContinues: true } }),
    });
    mixing.clock.advance(60_000);
    await flushMicrotasks();
    expect(mixing.backend.autoLock).toHaveBeenCalledTimes(1);
    expect(showShellToast).toHaveBeenCalledWith(SecurityText.lockedMixingContinues);
    mixing.guard.dispose();

    vi.mocked(showShellToast).mockClear();
    const plain = setup({ autoLockSecs: 60 });
    plain.clock.advance(60_000);
    await flushMicrotasks();
    expect(plain.backend.autoLock).toHaveBeenCalledTimes(1);
    expect(showShellToast).toHaveBeenCalledWith(SecurityText.lockedAutomatically);
    plain.guard.dispose();

    const manual = setup({ autoLockSecs: null });
    await manual.guard.lockNow("manual");
    expect(manual.backend.lock).toHaveBeenCalledTimes(1);
    expect(manual.backend.autoLock).not.toHaveBeenCalled();
    manual.guard.dispose();
  });

  it("a failed autoLock alone reports the lock failure and blocks recovery", async () => {
    const { clock, guard } = setup({ autoLockSecs: 60, autoLockImpl: () => Promise.reject(new Error("raw backend secret")) });
    guard.onRootCrash();
    clock.advance(60_000);
    await flushMicrotasks();
    expect(guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");
    expect(await guard.beforeRecover()).toBe(false);
    expect(walletGateClosed()).toBe(false);
    guard.dispose();
  });

  it("Reload with the state unread asks for a lock that ends, and once the wallet reads open every lock reaches the engine", async () => {
    vi.useFakeTimers();
    let asked = 0;
    const engine = guardWhileLocked({ lock: () => (asked++, new Promise(() => undefined)) } as unknown as Backend);
    const { client, guard } = setup({ autoLockSecs: null, followGate: true, lockImpl: () => engine.lock() });
    let state: LockStatus | null = null;
    confirmLockState(client, async () => state ?? Promise.reject(new Error("unreadable")));
    guard.onRootCrash();
    const reload = guard.beforeReload();
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS);
    expect(await reload).toBe(false);
    state = unlockedStatus();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(walletGateClosed()).toBe(false);
    expect(asked).toBe(1);
    void guard.lockNow("manual");
    await vi.advanceTimersByTimeAsync(1);
    expect(asked).toBe(2);
    guard.dispose();
  });

  it("an expired Auto-Lock without an answer is no longer due once the wallet is known to have locked, and the next countdown runs", async () => {
    vi.useFakeTimers();
    const engine = guardWhileLocked({ autoLock: () => new Promise(() => undefined) } as unknown as Backend);
    const { client, clock, guard } = setup({ autoLockSecs: 60, followGate: true, autoLockImpl: () => engine.autoLock() });
    clock.advance(60_000);
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS);
    expect(guard.armed).toBe(false);
    confirmLockState(client, () => Promise.reject(new Error("unreadable")));
    closeWalletGate(client, undefined, true);
    seedLockStatus(client, unlockedStatus(), lockGeneration());
    expect(walletGateClosed()).toBe(false);
    expect(guard.armed).toBe(true);
    guard.dispose();
  });

  it("the message that a lock failed goes with the next lock, not while the status is only read again", async () => {
    let fail = true;
    const { client, guard } = setup({ autoLockSecs: null, followGate: true, lockImpl: () => (fail ? Promise.reject(new Error("no")) : Promise.resolve(lockOutcome())) });
    vi.mocked(dropShellToast).mockClear();
    await guard.lockNow("manual");
    expect(guard.lockError).not.toBeNull();
    seedLockStatus(client, unlockedStatus(), lockGeneration());
    confirmLockState(client, async () => unlockedStatus());
    await flushMicrotasks();
    expect(walletGateClosed()).toBe(false);
    expect(dropShellToast).not.toHaveBeenCalled();
    fail = false;
    await guard.lockNow("manual");
    expect(walletGateClosed()).toBe(true);
    expect(dropShellToast).toHaveBeenCalledWith("Could not lock the wallet. Try locking again before continuing.");
    guard.dispose();
  });

  describe.each(["manual", "auto"] as const)("a lock the engine has confirmed (%s)", (source) => {
    const message = "Could not lock the wallet. Try locking again before continuing.";
    /** A guard whose locks answer by hand; `asked` is every one that reached the engine. */
    const byHand = () => {
      const asked: { answer: (mixingContinues?: boolean) => void; fail: () => void }[] = [];
      const ask = () =>
        new Promise<LockOutcome>((settle, fail) =>
          asked.push({ answer: (mixingContinues = false) => settle({ ...lockOutcome(), status: { ...lockedStatus(), mixingContinues } }), fail: () => fail(new Error("no")) }),
        );
      const engine = guardWhileLocked({ lock: ask, autoLock: ask } as unknown as Backend);
      const all = setup({ autoLockSecs: null, followGate: true, lockImpl: () => new Promise(() => undefined) });
      all.backend.lock.mockImplementation(() => engine.lock());
      all.backend.autoLock.mockImplementation(() => engine.autoLock());
      vi.mocked(showShellToast).mockClear();
      const said = () => vi.mocked(showShellToast).mock.calls.map(([text]) => text);
      const confirmed = () => closeWalletGate(all.client, undefined, true);
      const unlock = () => seedLockStatus(all.client, unlockedStatus(), lockGeneration());
      return { ...all, asked, said, confirmed, unlock };
    };

    it("is heard without its answer, and the next lock reaches the engine", async () => {
      const g = byHand();
      const heard = g.guard.lockNow(source);
      await flushMicrotasks();
      g.confirmed();
      expect(await heard).toBe(true);
      for (const next of ["manual", "auto"] as const) {
        g.unlock();
        expect(walletGateClosed()).toBe(false);
        const before = g.asked.length;
        const again = g.guard.lockNow(next);
        await flushMicrotasks();
        expect(g.asked).toHaveLength(before + 1);
        g.confirmed();
        expect(await again).toBe(true);
      }
      expect(g.guard.lockError).toBeNull();
      g.guard.dispose();
    });

    it("answers after the unlock: nothing is said, the wallet stays open, and the lock asked for since is not over", async () => {
      const g = byHand();
      void g.guard.lockNow(source);
      await flushMicrotasks();
      g.confirmed();
      g.unlock();
      let over = false;
      const next = g.guard.lockNow("manual").then((ok) => ((over = true), ok));
      await flushMicrotasks();
      g.asked[0].answer();
      await flushMicrotasks();
      expect([over, walletGateClosed(), lockAsked(), g.said()]).toEqual([false, false, true, []]);
      g.asked[1].answer();
      expect(await next).toBe(true);
      expect(walletGateClosed()).toBe(true);
      g.guard.dispose();
    });

    it("answers late with an error: locking is not said to have failed, before the unlock or after it", async () => {
      for (const unlockFirst of [false, true]) {
        const g = byHand();
        const heard = g.guard.lockNow(source);
        await flushMicrotasks();
        g.confirmed();
        if (unlockFirst) g.unlock();
        g.asked[0].fail();
        await flushMicrotasks();
        expect(await heard).toBe(true);
        expect(g.said()).not.toContain(message);
        expect(g.guard.lockError).toBeNull();
        expect(walletGateClosed()).toBe(!unlockFirst);
        g.guard.dispose();
      }
    });

    it("is asked for once by two presses, also when the engine has confirmed it and not answered", async () => {
      const g = byHand();
      const first = g.guard.lockNow(source);
      const second = g.guard.lockNow("manual");
      await flushMicrotasks();
      g.confirmed();
      expect([await first, await second]).toEqual([true, true]);
      expect([await g.guard.lockNow("manual"), await g.guard.lockNow("auto")]).toEqual([true, true]);
      expect(g.asked).toHaveLength(1);
      g.guard.dispose();
    });

    it("is not under way after the unlock: every way to lock reaches the engine", async () => {
      const ways: [string, (g: ReturnType<typeof byHand>) => unknown][] = [
        ["the button", (g) => g.guard.lockNow("manual")],
        ["the menu", (g) => g.emitShell({ kind: "command", command: { kind: "lock" } })],
        ["the shortcut", (g) => g.target.emit("keydown", { key: "l", ctrlKey: true, metaKey: false, altKey: false, shiftKey: false })],
        ["Auto-Lock", (g) => (ui.set({ prefs: { ...ui.get().prefs, autoLockSecs: 60 } }), g.clock.advance(60_000))],
        ["Try again after a crash", (g) => (ui.set({ prefs: { ...ui.get().prefs, autoLockSecs: 60 } }), g.guard.onRootCrash(), g.clock.jumpWithoutFiring(60_000), g.guard.beforeRecover())],
        ["Reload after a crash", (g) => (g.guard.onRootCrash(), g.guard.beforeReload())],
      ];
      for (const [name, lock] of ways) {
        const g = byHand();
        void g.guard.lockNow(source);
        await flushMicrotasks();
        g.confirmed();
        g.unlock();
        void lock(g);
        await flushMicrotasks();
        expect(g.asked, name).toHaveLength(2);
        g.guard.dispose();
      }
    });

    it("answers after the unlock, or fails: an expired Auto-Lock stays due, its countdown and the prompt stay as they are", async () => {
      for (const late of ["answer", "fail"] as const) {
        const g = byHand();
        ui.set({ prefs: { ...ui.get().prefs, autoLockSecs: 60 } });
        void g.guard.lockNow(source);
        await flushMicrotasks();
        g.confirmed();
        g.unlock();
        // The countdown of the open wallet runs on, not from the start.
        g.clock.advance(50_000);
        lockedBy("manual");
        expect(promptWaitsForTap()).toBe(true);
        g.asked[0][late]();
        await flushMicrotasks();
        expect([promptWaitsForTap(), g.guard.armed, g.said()], late).toEqual([true, true, []]);
        expect(g.client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("unlocked");
        g.clock.advance(10_000);
        await flushMicrotasks();
        expect(g.asked, late).toHaveLength(2);
        // Expired, and that lock fails: still due, whatever comes of the first.
        g.asked[1].fail();
        await flushMicrotasks();
        expect(g.guard.lockError, late).toBe(message);
        expect(g.guard.armed, late).toBe(false);
        void g.guard.beforeRecover();
        await flushMicrotasks();
        expect(g.asked, late).toHaveLength(3);
        promptMayStart();
        g.guard.dispose();
      }
    });

    it("answers after the unlock, or fails: the guard still knows the wallet as open, also without the cached status", async () => {
      for (const late of ["answer", "fail"] as const) {
        const g = byHand();
        void g.guard.lockNow(source);
        await flushMicrotasks();
        g.confirmed();
        g.unlock();
        g.asked[0][late]();
        await flushMicrotasks();
        g.client.removeQueries({ queryKey: keys.lockStatus });
        void g.guard.lockNow("manual");
        await flushMicrotasks();
        expect(g.asked, late).toHaveLength(2);
        g.guard.dispose();
      }
    });

    it("answers while an expired Auto-Lock is due: it does not make up for it, and no recovery or reload goes on because of it", async () => {
      for (const go of ["beforeRecover", "beforeReload"] as const) {
        const g = byHand();
        ui.set({ prefs: { ...ui.get().prefs, autoLockSecs: 60 } });
        void g.guard.lockNow(source);
        await flushMicrotasks();
        g.confirmed();
        g.unlock();
        g.clock.advance(60_000);
        await flushMicrotasks();
        expect(g.asked).toHaveLength(2);
        let went: boolean | null = null;
        void g.guard[go]().then((ok) => (went = ok));
        g.asked[0].answer();
        await flushMicrotasks();
        expect([went, g.guard.armed], go).toEqual([null, false]);
        g.asked[1].fail();
        await flushMicrotasks();
        expect(went, go).toBe(false);
        void g.guard[go]();
        await flushMicrotasks();
        expect(g.asked, go).toHaveLength(3);
        g.guard.dispose();
      }
    });

    it("still says what its answer brings while the wallet is locked", async () => {
      const g = byHand();
      void g.guard.lockNow(source);
      await flushMicrotasks();
      g.confirmed();
      expect(g.said()).toEqual([]);
      g.asked[0].answer(true);
      await flushMicrotasks();
      expect(g.said()).toEqual(source === "auto" ? [SecurityText.lockedMixingContinues] : []);
      g.guard.dispose();
    });
  });

  it("a lock that does not answer is said to have failed only once the status says the wallet is open", async () => {
    vi.useFakeTimers();
    for (const [state, error] of [["unlocked", "Could not lock the wallet. Try locking again before continuing."], ["locked", null]] as const) {
      const silent = guardWhileLocked({ lock: () => new Promise(() => undefined) } as unknown as Backend);
      const { client, guard } = setup({ autoLockSecs: null, lockImpl: () => silent.lock() });
      vi.mocked(showShellToast).mockClear();
      const stop = subscribeLockEnd((how) => how === "unknown" && confirmLockState(client, async () => ({ ...unlockedStatus(), state })));
      const done = guard.lockNow("manual");
      await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS);
      expect(await done).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(walletGateClosed()).toBe(state === "locked");
      if (state === "locked") {
        seedLockStatus(client, unlockedStatus(), lockGeneration());
        const unfollow = followLockStatus(client);
        await vi.advanceTimersByTimeAsync(1);
        expect(walletGateClosed()).toBe(false);
        unfollow();
      }
      expect(vi.mocked(showShellToast).mock.calls.map(([text]) => text)).toEqual(error === null ? [] : [error]);
      expect(guard.lockError).toBe(error);
      stop();
      guard.dispose();
    }
  });

  it("keeps Auto-Lock armed across a root crash and locks when idle time expires", async () => {
    const { backend, clock, target, guard, client } = setup({ autoLockSecs: 60 });
    expect(guard.armed).toBe(true);

    // User interacts at 10s; deadline moves to 70s.
    clock.advance(10_000);
    target.emit("pointerdown");

    // Root crash at 20s: timer stays armed and pointer/key activity on the fallback must NOT extend the 70s deadline.
    clock.advance(10_000);
    guard.onRootCrash();
    expect(guard.armed).toBe(true);
    clock.advance(30_000); // t = 50s
    target.emit("pointerdown");
    target.emit("keydown", { key: "Tab" });

    // At 69s still unlocked; at 70s (original deadline) Auto-Lock fires and closes the gate.
    clock.advance(19_000);
    expect(backend.lock).not.toHaveBeenCalled();
    clock.advance(1_000);
    await Promise.resolve();
    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("locked");
    expect(backend.shellSync).toHaveBeenCalledWith({ discreet: false, canLock: false, secretShown: false });
    guard.dispose();
  });

  it("keeps lockStatus observed past TanStack Query's 5-minute GC window and survives forced cache removal", async () => {
    vi.useFakeTimers();
    const { backend, clock, guard, client } = setup({ autoLockSecs: 900, gcTime: 300_000 });
    guard.onRootCrash();

    // Advance real/fake JS timers past TanStack Query's 5-minute GC window with zero React observers mounted.
    await vi.advanceTimersByTimeAsync(400_000);
    expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("unlocked");
    expect(guard.armed).toBe(true);

    // Even if cache entries are forcibly removed, the guard's shadow status keeps long Auto-Lock armed.
    client.removeQueries({ queryKey: keys.lockStatus });
    expect(guard.armed).toBe(true);
    clock.advance(899_000);
    expect(backend.lock).not.toHaveBeenCalled();
    clock.advance(1_000);
    await Promise.resolve();
    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(walletGateClosed()).toBe(true);
    guard.dispose();

    // Native Lock Wallet also keeps working past 5-minute GC eviction even with Auto-Lock off.
    const manual = setup({ autoLockSecs: null, gcTime: 300_000 });
    manual.guard.onRootCrash();
    await vi.advanceTimersByTimeAsync(400_000);
    manual.client.removeQueries({ queryKey: keys.lockStatus });
    manual.emitShell({ kind: "command", command: { kind: "lock" } });
    await Promise.resolve();
    expect(manual.backend.lock).toHaveBeenCalledTimes(1);
    expect(walletGateClosed()).toBe(true);
    manual.guard.dispose();
  });

  it("locks immediately on root crash if the idle deadline has already passed", async () => {
    const { backend, clock, guard } = setup({ autoLockSecs: 60 });

    // Clock jumps past 60s without timer callback firing (sleep/throttling), then root crashes.
    clock.jumpWithoutFiring(75_000);
    guard.onRootCrash();
    await Promise.resolve();

    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(walletGateClosed()).toBe(true);
    guard.dispose();
  });

  it("keeps the native Lock Wallet menu event working during a root crash", async () => {
    const { backend, emitShell, guard, client } = setup({ autoLockSecs: null });
    guard.onRootCrash();

    emitShell({ kind: "command", command: { kind: "lock" } });
    await Promise.resolve();

    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("locked");
    guard.dispose();
  });

  it("blocks recovery and surfaces localized lockError when locking fails after expiry, even across a provisional event-overflow locked status", async () => {
    let shouldFail = true;
    const { backend, clock, guard, client } = setup({
      autoLockSecs: 60,
      followGate: true,
      lockImpl: () => (shouldFail ? Promise.reject(new Error("secret backend detail /Users/alice")) : Promise.resolve(lockOutcome())),
    });
    const notifications = vi.fn();
    const unsub = guard.subscribe(notifications);
    guard.onRootCrash();

    clock.advance(60_000);
    await flushMicrotasks();

    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");
    expect(guard.lockError).not.toContain("secret backend detail");
    expect(guard.armed).toBe(false);
    expect(notifications).toHaveBeenCalled();

    // Simulate event-queue overflow (`confirmLockState` writes provisional `locked` then reads `unlocked`).
    // Must NOT clear the expired Auto-Lock or re-arm a fresh countdown.
    confirmLockState(client, async () => unlockedStatus());
    await flushMicrotasks();
    expect(guard.armed).toBe(false);
    expect(walletGateClosed()).toBe(false);

    // Recovery remains blocked while lock keeps failing.
    expect(await guard.beforeRecover()).toBe(false);
    expect(backend.lock).toHaveBeenCalledTimes(2);
    expect(guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");

    // Once lock succeeds, recovery is allowed and the vault is locked.
    shouldFail = false;
    expect(await guard.beforeRecover()).toBe(true);
    expect(backend.lock).toHaveBeenCalledTimes(3);
    expect(walletGateClosed()).toBe(true);
    expect(guard.lockError).toBeNull();
    unsub();
    guard.dispose();
  });

  it("clears expired Auto-Lock on an authoritative locked -> unlocked transition so unlock re-arms the countdown", async () => {
    const { backend, clock, guard, client } = setup({
      autoLockSecs: 60,
      followGate: true,
      lockImpl: () => Promise.reject(new Error("transient lock error")),
    });

    // Auto-Lock expires and fails: lockExpired is set and Auto-Lock is disarmed.
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(guard.armed).toBe(false);
    expect(guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");

    // Authoritative external lock (for example Console walletlock -> vaultLockState locked) followed by unlock.
    closeWalletGate(client);
    seedLockStatus(client, lockedStatus(), lockGeneration());
    await flushMicrotasks();
    expect(walletGateClosed()).toBe(true);
    expect(guard.lockError).toBeNull();

    seedLockStatus(client, unlockedStatus(), lockGeneration());
    await flushMicrotasks();
    expect(walletGateClosed()).toBe(false);
    expect(guard.armed).toBe(true);

    // The newly armed countdown fires after 60s on the next idle period.
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.lock).toHaveBeenCalledTimes(2);
    guard.dispose();
  });

  it("clears expired Auto-Lock when event-overflow confirmation confirms the vault actually locked", async () => {
    const { clock, guard, client } = setup({
      autoLockSecs: 60,
      followGate: true,
      lockImpl: () => Promise.reject(new Error("transient lock error")),
    });

    clock.advance(60_000);
    await flushMicrotasks();
    expect(guard.armed).toBe(false);

    // Overflow confirms the vault really did lock, then the user unlocks: Auto-Lock re-arms.
    confirmLockState(client, async () => lockedStatus());
    await flushMicrotasks();
    expect(walletGateClosed()).toBe(true);
    expect(guard.lockError).toBeNull();

    seedLockStatus(client, unlockedStatus(), lockGeneration());
    await flushMicrotasks();
    expect(walletGateClosed()).toBe(false);
    expect(guard.armed).toBe(true);
    guard.dispose();
  });

  it("beforeReload locks an unlocked encrypted wallet before allowing reload and waits for lock to succeed", async () => {
    let resolveLock!: (v: LockOutcome) => void;
    const { backend, clock, guard } = setup({
      autoLockSecs: 60,
      lockImpl: () =>
        new Promise<LockOutcome>((resolve) => {
          resolveLock = resolve;
        }),
    });

    // Click Reload window 59s into a 60s idle period (not expired yet): must still lock first and wait.
    clock.advance(59_000);
    guard.onRootCrash();
    let settled = false;
    const reloading = guard.beforeReload().then((ok) => {
      settled = true;
      return ok;
    });
    await flushMicrotasks();
    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(settled).toBe(false);

    resolveLock(lockOutcome());
    expect(await reloading).toBe(true);
    expect(walletGateClosed()).toBe(true);
    guard.dispose();

    // Even with Auto-Lock disabled (`null`), an unlocked encrypted wallet still locks before reload.
    const noTimer = setup({ autoLockSecs: null });
    expect(await noTimer.guard.beforeReload()).toBe(true);
    expect(noTimer.backend.lock).toHaveBeenCalledTimes(1);
    expect(walletGateClosed()).toBe(true);
    noTimer.guard.dispose();
  });

  it("beforeReload blocks reload with localized lockError on failure and skips lock when already locked or unencrypted", async () => {
    const failing = setup({
      autoLockSecs: 60,
      lockImpl: () => Promise.reject(new Error("raw backend secret /tmp/vault")),
    });
    expect(await failing.guard.beforeReload()).toBe(false);
    expect(failing.backend.lock).toHaveBeenCalledTimes(1);
    expect(failing.guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");
    expect(failing.guard.lockError).not.toContain("raw backend secret");
    failing.guard.dispose();

    // Already authoritatively locked: no extra lock call needed.
    const alreadyLocked = setup({ autoLockSecs: 60, seedStatus: false, gateClosed: true });
    alreadyLocked.client.setQueryData(keys.lockStatus, lockedStatus());
    expect(await alreadyLocked.guard.beforeReload()).toBe(true);
    expect(alreadyLocked.backend.lock).not.toHaveBeenCalled();
    alreadyLocked.guard.dispose();

    // Unencrypted wallet: no lock call needed.
    const plain = setup({ autoLockSecs: 60, seedStatus: false });
    plain.client.setQueryData(keys.lockStatus, unencryptedStatus());
    expect(await plain.guard.beforeReload()).toBe(true);
    expect(plain.backend.lock).not.toHaveBeenCalled();
    plain.guard.dispose();

    // Provisional overflow (`lockUnconfirmed` while confirming): still locks before reload.
    const overflow = setup({ autoLockSecs: 60, followGate: true });
    confirmLockState(overflow.client, () => new Promise<LockStatus>(() => undefined));
    expect(await overflow.guard.beforeReload()).toBe(true);
    expect(overflow.backend.lock).toHaveBeenCalledTimes(1);
    disposeConfirm();
    overflow.guard.dispose();
  });

  it("waits for an in-flight lock during beforeRecover before allowing recovery", async () => {
    let resolveLock!: (v: LockOutcome) => void;
    const { backend, clock, guard } = setup({
      autoLockSecs: 60,
      lockImpl: () =>
        new Promise<LockOutcome>((resolve) => {
          resolveLock = resolve;
        }),
    });

    guard.onRootCrash();
    clock.jumpWithoutFiring(70_000);

    let settled = false;
    const recovering = guard.beforeRecover().then((ok) => {
      settled = true;
      return ok;
    });
    await flushMicrotasks();
    expect(backend.lock).toHaveBeenCalledTimes(1);
    expect(settled).toBe(false);

    resolveLock(lockOutcome());
    expect(await recovering).toBe(true);
    expect(walletGateClosed()).toBe(true);
    guard.dispose();
  });

  it("a root crash after a failed manual lock does not show the old lock failure, but keeps an overdue Auto-Lock failure", async () => {
    const manual = setup({ autoLockSecs: 600, lockImpl: () => Promise.reject(new Error("refused")) });
    expect(await manual.guard.lockNow("manual")).toBe(false);
    expect(manual.guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");
    manual.guard.onRootCrash();
    expect(manual.guard.lockError).toBeNull();
    manual.guard.dispose();

    const overdue = setup({ autoLockSecs: 60, lockImpl: () => Promise.reject(new Error("refused")) });
    overdue.clock.advance(60_000);
    await flushMicrotasks();
    expect(overdue.guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");
    overdue.guard.onRootCrash();
    expect(overdue.guard.lockError).toBe("Could not lock the wallet. Try locking again before continuing.");
    overdue.guard.dispose();
  });
});

describe("after a lock the user asked for, the lock screen waits for a tap", () => {
  const desktop = device.info;
  afterEach(() => {
    installDeviceBridge({ info: desktop });
    promptMayStart();
  });

  it("a manual lock waits from before the engine answers", async () => {
    let answer: (outcome: LockOutcome) => void = () => undefined;
    const { guard } = setup({ autoLockSecs: null, lockImpl: () => new Promise((resolve) => (answer = resolve)) });
    const locking = guard.lockNow("manual");
    expect(promptWaitsForTap()).toBe(true);
    answer(lockOutcome());
    expect(await locking).toBe(true);
    expect(promptWaitsForTap()).toBe(true);
    guard.dispose();
  });

  it("the shell's lock command is the user's too", async () => {
    const { guard, emitShell } = setup({ autoLockSecs: null });
    emitShell({ kind: "command", command: { kind: "lock" } } as ShellEvent);
    await flushMicrotasks();
    expect(promptWaitsForTap()).toBe(true);
    guard.dispose();
  });

  it("an automatic lock asks by itself, whatever came before", async () => {
    lockedBy("manual");
    const { guard, clock, backend } = setup({ autoLockSecs: 60 });
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    expect(promptWaitsForTap()).toBe(false);
    guard.dispose();
  });

  it("leaving the app asks again on return: the shell's away (not a cover), or the page hidden", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=ios") });
    const shell = setup({ autoLockSecs: null, page: fakePage() });
    await shell.guard.lockNow("manual");
    shell.emitShell({ kind: "presence", state: "covered" } as ShellEvent);
    expect(promptWaitsForTap()).toBe(true);
    shell.emitShell({ kind: "presence", state: "away" } as ShellEvent);
    expect(promptWaitsForTap()).toBe(false);
    shell.guard.dispose();

    const page = fakePage();
    const browser = setup({ autoLockSecs: null, page });
    await browser.guard.lockNow("manual");
    expect(promptWaitsForTap()).toBe(true);
    page.set("hidden");
    await flushMicrotasks();
    expect(promptWaitsForTap()).toBe(false);
    browser.guard.dispose();
  });

  it("the wallet opening by any path ends the wait, and a lock that failed leaves none", async () => {
    const opened = setup({ autoLockSecs: null, followGate: true });
    await opened.guard.lockNow("manual");
    expect(walletGateClosed()).toBe(true);
    expect(promptWaitsForTap()).toBe(true);
    seedLockStatus(opened.client, unlockedStatus(), lockGeneration());
    await flushMicrotasks();
    expect(walletGateClosed()).toBe(false);
    expect(promptWaitsForTap()).toBe(false);
    opened.guard.dispose();

    const refused = setup({ autoLockSecs: null, lockImpl: () => Promise.reject(new Error("refused")) });
    expect(await refused.guard.lockNow("manual")).toBe(false);
    expect(promptWaitsForTap()).toBe(false);
    refused.guard.dispose();
  });
});

describe("a phone's Immediately", () => {
  const desktop = device.info;
  afterEach(() => installDeviceBridge({ info: desktop }));

  it("locks when the page is hidden, never after an idle second in front", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=ios") });
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: LOCK_ON_LEAVE_SECS, page });
    clock.advance(10_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    page.set("hidden");
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });

  it("a computer with one second saved keeps its idle timer and ignores hiding", async () => {
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: LOCK_ON_LEAVE_SECS, page });
    page.set("hidden");
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    clock.advance(1_000);
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });
});

describe("a phone counts the time away from the app", () => {
  const desktop = device.info;
  afterEach(() => installDeviceBridge({ info: desktop }));
  const phone = () => installDeviceBridge({ info: webDeviceInfo("", "?device=ios") });

  it("never locks in front, however long without a tap", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: 60, page });
    clock.advance(30 * 60_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    expect(guard.armed).toBe(false);
    guard.dispose();
  });

  it("a short leave does not lock; a leave as long as the setting does, at its end", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: 60, page });
    page.set("hidden");
    clock.advance(30_000);
    page.set("visible");
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    clock.advance(10 * 60_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    page.set("hidden");
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });

  it("a leave whose timer could not run locks on return", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: 300, page });
    page.set("hidden");
    clock.jumpWithoutFiring(301_000);
    page.set("visible");
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });

  it("the share sheet, a scanner or a picker of ours is not leaving", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: 60, page });
    let close!: () => void;
    const sheet = overOwnSurface(() => new Promise<void>((r) => (close = r)));
    page.set("hidden");
    clock.advance(5 * 60_000);
    page.set("visible");
    close();
    await sheet;
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    ownSurfaceUntilReturn();
    page.set("hidden");
    clock.advance(5 * 60_000);
    page.set("visible");
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    // Back in front, the next leave counts again.
    page.set("hidden");
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });

  it("reads the wallet's money again once the user is back from another app, never behind a cover or a lock", async () => {
    const { guard, client, emitShell } = setup({ shellKeepsClock: true });
    await flushMicrotasks();
    const money = [keys.balance("w"), keys.utxos("w"), keys.shieldedStatus("w"), keys.platformAddresses("w"), keys.shieldedQuote("w", "{}"), keys.platformFundQuote("w", { kind: "duffs", duffs: 1 }), keys.platformMoveQuote("w")];
    const others = [keys.feePolicy, keys.shieldedHistory("w"), keys.homePools("w")];
    const stale = () => [...money, ...others].map((k) => client.getQueryState(k)?.isInvalidated);
    const fresh = () => [...money, ...others].forEach((k) => client.setQueryData(k as never, {} as never));
    fresh();
    emitShell({ kind: "presence", state: "covered" } as ShellEvent);
    emitShell({ kind: "presence", state: "front" } as ShellEvent);
    expect(stale()).toEqual([...money, ...others].map(() => false));
    emitShell({ kind: "presence", state: "away" } as ShellEvent);
    emitShell({ kind: "presence", state: "front", awayMs: 4_000 });
    expect(stale()).toEqual([...money.map(() => true), ...others.map(() => false)]);
    fresh();
    closeWalletGate(client);
    fresh();
    emitShell({ kind: "presence", state: "front", awayMs: 4_000 });
    expect(stale()).toEqual([...money, ...others].map(() => false));
    guard.dispose();
  });

  it("reads it again once a hidden window or page is back in sight, never behind a lock", async () => {
    const page = fakePage();
    const { guard, client } = setup({ page });
    await flushMicrotasks();
    const money = [keys.balance("w"), keys.shieldedStatus("w"), keys.platformAddresses("w")];
    const stale = () => money.map((k) => client.getQueryState(k)?.isInvalidated);
    const fresh = () => money.forEach((k) => client.setQueryData(k as never, {} as never));
    fresh();
    page.set("hidden");
    expect(stale()).toEqual([false, false, false]);
    page.set("visible");
    expect(stale()).toEqual([true, true, true]);
    closeWalletGate(client);
    fresh();
    page.set("hidden");
    page.set("visible");
    expect(stale()).toEqual([false, false, false]);
    guard.dispose();
  });

  it("where the shell sends presence, it keeps the clock: the renderer's deadline goes and none starts again", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard, emitShell } = setup({ autoLockSecs: 60, page });
    await flushMicrotasks();
    page.set("hidden");
    emitShell({ kind: "presence", state: "away" });
    clock.advance(5 * 60_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    page.set("visible");
    emitShell({ kind: "presence", state: "front", awayMs: 300_000 });
    page.set("hidden");
    clock.advance(5 * 60_000);
    page.set("visible");
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    guard.dispose();
  });

  it("in a phone app the shell's clock is the only one: a page timer frozen away never locks on wake", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: 60, page, shellKeepsClock: true });
    // An in-app browser over the app hides the page before any presence arrives; its timers
    // freeze, then the page wakes far past the setting.
    page.set("hidden");
    clock.jumpWithoutFiring(10 * 60_000);
    page.set("visible");
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    expect(guard.armed).toBe(false);
    // Nor does a wall clock set back or forward decide anything here.
    page.set("hidden");
    clock.advance(24 * 3600_000);
    page.set("visible");
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    guard.dispose();
  });

  it("while the shell keeps the screen on, no touch for the Auto-Lock time locks, a minute at least", async () => {
    phone();
    const { clock, backend, client, guard, emitShell, target } = setup({ autoLockSecs: 1, page: fakePage(), shellKeepsClock: true });
    await flushMicrotasks();
    emitShell({ kind: "awake", on: true });
    noNewPinDue(client);
    clock.advance(50_000);
    target.dispatchEvent(new Event("pointerdown"));
    clock.advance(59_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    // Under a system surface, or away, the shell's clock counts instead; back in front it starts anew.
    emitShell({ kind: "presence", state: "covered" });
    clock.advance(5 * 60_000);
    emitShell({ kind: "presence", state: "front" });
    clock.advance(59_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    clock.advance(1_000);
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });

  it("once the screen may sleep again, or with Never, nothing locks in front", async () => {
    phone();
    for (const [autoLockSecs, on] of [[60, false], [null, true]] as const) {
      const { clock, backend, client, guard, emitShell } = setup({ autoLockSecs, page: fakePage(), shellKeepsClock: true });
      await flushMicrotasks();
      noNewPinDue(client);
      emitShell({ kind: "awake", on: true });
      emitShell({ kind: "awake", on });
      clock.advance(3600_000);
      await flushMicrotasks();
      expect(backend.autoLock).not.toHaveBeenCalled();
      guard.dispose();
    }
  });

  it("a wallet whose lost key waits for a new PIN is not locked in front, until it has one", async () => {
    phone();
    const { clock, backend, client, guard, emitShell } = setup({ autoLockSecs: 60, page: fakePage(), shellKeepsClock: true });
    await flushMicrotasks();
    emitShell({ kind: "awake", on: true });
    const key = deviceUnlockKey(client.getQueryData<LockStatus>(keys.lockStatus));
    expect(client.getQueryDefaults(key).gcTime, "kept while no screen reads it").toBe(Infinity);
    // Not known yet: it may.
    clock.advance(3600_000);
    client.setQueryData(key, {});
    clock.advance(30_000);
    client.setQueryData(key, { newPinDue: true });
    clock.advance(3600_000);
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    client.setQueryData(key, {});
    clock.advance(60_000);
    await flushMicrotasks();
    expect(backend.autoLock).toHaveBeenCalledTimes(1);
    guard.dispose();
  });

  it("Never stays never, in front and away", async () => {
    phone();
    const page = fakePage();
    const { clock, backend, guard } = setup({ autoLockSecs: null, page });
    page.set("hidden");
    clock.advance(24 * 3600_000);
    page.set("visible");
    await flushMicrotasks();
    expect(backend.autoLock).not.toHaveBeenCalled();
    guard.dispose();
  });
});
