// Root-level Auto-Lock and native Lock Wallet controller. Started outside the React tree
// (above the root ErrorBoundary, alongside bridgeEvents) so a render crash in App or Shell never
// disarms the idle deadline or removes the native Lock Wallet menu/shortcut handler.
//
// Also keeps `keys.lockStatus` observed with `gcTime: Infinity` (plus a local shadow) so TanStack
// Query cannot evict it after 5 minutes while the root fallback is mounted, requires a confirmed
// lock after expiry before recovery proceeds, and surfaces localized lock failures without raw
// backend payloads.

import { QueryObserver, type QueryClient } from "@tanstack/react-query";
import { createContext, useContext } from "react";
import type { Backend } from "../api/backend";
import type { DeviceUnlockStatus, LockStatus } from "../api/generated/types";
import { closeWalletGate, lockCount, lockGeneration, lockUnanswered, lockUnconfirmed, subscribeLocked, subscribeWalletGate, walletGateClosed, whenUnlocked } from "../api/lockGate";
import { keys, readMoneyAgain } from "../api/queries";
import { inTauri } from "../api/tauri";
import { dropShellToast, showShellToast } from "../components/toast";
import { t } from "../i18n";
import { ACTIVITY_EVENTS, armedFor, AutoLockTimer, AWAKE_LOCK_MIN_SECS, LOCK_ON_LEAVE_SECS, type AutoLockClock } from "../settings/autoLock";
import { SecurityText } from "../settings/security";
import { shortcutFor } from "./shellBridge";
import { ui } from "./ui";
import { device } from "./device";
import { watchAppPresence } from "./appPresence";
import { deviceUnlockKey } from "./useDeviceUnlock";
import { lockedBy, promptMayStart } from "./lockPromptWait";
import { appBack, appLeft } from "../components/sheetExit";

export interface VaultLockGuard {
  /** Locks the vault if encrypted and unlocked; returns whether the vault is confirmed locked (or no lock was needed). */
  lockNow: (source?: "manual" | "auto") => Promise<boolean>;
  /** Called when the root ErrorBoundary catches a crash: pauses idle extension and locks immediately if the idle deadline has already passed. */
  onRootCrash: () => void;
  /** Called before Try again: requires a confirmed lock if Auto-Lock expired, returning `false` if locking failed so recovery does not proceed. */
  beforeRecover: () => Promise<boolean>;
  /** Called before Reload window: if the vault is unlocked (or a lock is overdue/unconfirmed), locks it first and waits for success, returning `false` on failure so the window does not reload. */
  beforeReload: () => Promise<boolean>;
  /** Called once the root fallback resets back to App. */
  onRecover: () => void;
  /** Subscribes to `lockError` updates so the root fallback can surface lock failures without `ToastHost`. */
  subscribe: (listener: () => void) => () => void;
  /** Latest localized lock failure message while recovering/crashed, or `null`. */
  readonly lockError: string | null;
  /** Whether the auto-lock timer is currently armed. */
  readonly armed: boolean;
  /** Tears down observers, subscriptions, listeners and timers. */
  dispose: () => void;
}

export const VaultLockContext = createContext<VaultLockGuard | null>(null);
export const useVaultLockGuard = () => useContext(VaultLockContext);

export interface VaultLockGuardOptions {
  clock?: AutoLockClock;
  /** Event target for activity & browser shortcut listeners (defaults to `window` when present; `null` disables DOM listeners). */
  target?: EventTarget | null;
  /** Whether to bind the browser `Ctrl/Cmd+L` shortcut (defaults to `!inTauri()`). */
  bindBrowserShortcut?: boolean;
  /** The page whose hiding is a phone's leaving the app, which its Auto-Lock counts from (defaults to `document`; `null`: none). */
  page?: Pick<Document, "addEventListener" | "removeEventListener" | "visibilityState"> | null;
  /** A phone app's shell keeps Auto-Lock's clock from the start (defaults to a phone in Tauri): the
   * page's own timers, which freeze while the app is away, never lock it. */
  shellKeepsClock?: boolean;
}

const DEFAULT_CLOCK: AutoLockClock = {
  now: () => Date.now(),
  setTimeout: (fn, ms) => globalThis.setTimeout(fn, ms),
  clearTimeout: (id) => globalThis.clearTimeout(id as ReturnType<typeof setTimeout>),
};

/** Starts Auto-Lock and native Lock Wallet handling outside the replaceable React view tree. */
export function startVaultLockGuard(
  backend: Pick<Backend, "lock" | "autoLock" | "onShellEvent" | "shellSync">,
  client: QueryClient,
  options: VaultLockGuardOptions = {},
): VaultLockGuard {
  const clock = options.clock ?? DEFAULT_CLOCK;
  const timer = new AutoLockTimer(clock);
  const target = options.target === undefined ? (typeof window !== "undefined" ? window : null) : options.target;
  const bindBrowserShortcut = options.bindBrowserShortcut ?? !inTauri();
  const pageEvents = options.page === undefined ? (typeof document !== "undefined" ? document : null) : options.page;

  // Keep `keys.lockStatus` alive indefinitely even when App/Shell unmount on a root crash so
  // TanStack Query's 5-minute default `gcTime` cannot evict it and disarm longer Auto-Lock timers.
  client.setQueryDefaults(keys.lockStatus, { gcTime: Infinity });
  // So does what says that a new PIN is due (`newPinMayBeDue`).
  client.setQueryDefaults(keys.deviceUnlock, { gcTime: Infinity });
  const lockObserver = new QueryObserver<LockStatus>(client, {
    queryKey: keys.lockStatus,
    enabled: false,
    gcTime: Infinity,
  });
  let knownStatus: LockStatus | undefined = client.getQueryData<LockStatus>(keys.lockStatus);
  let prevGateClosed = walletGateClosed();

  let armedSecs: number | null = null;
  /** A phone is away from the app: its Auto-Lock runs from the leaving, not from the last tap. */
  let away = false;
  /** A phone's shell keeps the screen on for a long catch-up, and the user is in front of it. */
  let awake = false;
  let inFront = true;
  let crashed = false;
  let lockExpired = false;
  let lockError: string | null = null;
  let disposed = false;
  let pendingLock: Promise<boolean> | null = null;
  /** Forgets the lock under way, as the guard goes. */
  let stopPending: (() => void) | null = null;
  /** How often the wallet has opened: a lock's answer from before the last time is an old one. */
  let opened = 0;

  const listeners = new Set<() => void>();
  const notify = () => {
    for (const l of listeners) l();
  };
  const setLockError = (next: string | null) => {
    if (lockError === next) return;
    lockError = next;
    notify();
  };
  const reportLockFailure = () => {
    const msg = t("app.errorBoundary.lockFailed");
    setLockError(msg);
    showShellToast(msg);
  };

  const currentStatus = (): LockStatus | undefined => {
    const cached = client.getQueryData<LockStatus>(keys.lockStatus);
    if (cached !== undefined) knownStatus = cached;
    return cached ?? knownStatus;
  };

  const canLock = (): boolean => {
    const status = currentStatus();
    return status?.encrypted === true && status.state !== "locked" && !walletGateClosed();
  };

  const canAutoLock = (): boolean => {
    const status = currentStatus();
    return armedFor(status?.state, status?.encrypted) && !walletGateClosed();
  };

  /** The phone lost this open wallet's key and asks for a new PIN: once locked, only its phrase opens it.
   * It may have, until its state was read. */
  const newPinMayBeDue = () => {
    const unlock = client.getQueryData<DeviceUnlockStatus | null>(deviceUnlockKey(currentStatus()));
    return unlock === undefined || unlock?.newPinDue === true;
  };

  /** The wallet has locked, whoever locked it: no Auto-Lock is due, and none has failed. */
  const onLocked = () => {
    lockExpired = false;
    setLockError(null);
    if (knownStatus && knownStatus.state !== "locked") {
      knownStatus = { ...knownStatus, state: "locked" };
    }
  };
  const unsubLocked = subscribeLocked(onLocked);

  /** Locks once for every caller until the lock has ended: the wallet is known to have locked, or the call answered or
   * failed. An answer that comes after the wallet locked changes nothing any more. */
  const executeLock = (source: "manual" | "auto"): Promise<boolean> => {
    if (disposed) return Promise.resolve(true);
    if (pendingLock !== null) return pendingLock;
    setLockError(null);
    const since = lockGeneration();
    // Before the lock, so the lock screen it brings never starts the prompt first.
    lockedBy(source === "auto" ? "auto" : "manual");
    const openedBefore = opened;
    let over = false;
    const run = new Promise<boolean>((tell) => {
      const end = (locked: boolean) => {
        over = true;
        stop();
        stopPending = null;
        pendingLock = null;
        // If auto-lock failed after expiry, do not re-arm a fresh countdown on top of an already-expired deadline.
        if (!lockExpired) syncAutoLock();
        tell(locked);
      };
      const locked = () => {
        onLocked();
        if (crashed) {
          void backend.shellSync({ discreet: ui.get().discreet, canLock: false, secretShown: false }).catch(() => undefined);
        }
        end(true);
      };
      const stop = subscribeLocked(locked);
      stopPending = () => end(true);
      (source === "auto" ? backend.autoLock() : backend.lock()).then(
        (outcome) => {
          if (disposed) return;
          if (!over) closeWalletGate(client, since);
          if (!over) locked();
          if (source === "auto" && openedBefore === opened) {
            showShellToast(outcome.status.mixingContinues ? SecurityText.lockedMixingContinues : SecurityText.lockedAutomatically);
          }
        },
        (e: unknown) => {
          if (over) return;
          const failed = () => {
            reportLockFailure();
            // Still open: a later lock the shell makes by itself asks as before.
            if (!walletGateClosed()) promptMayStart();
          };
          if (!lockUnanswered(e)) failed();
          else {
            const before = lockCount();
            void whenUnlocked().then(() => !disposed && lockCount() === before && failed());
          }
          end(false);
        },
      );
    });
    if (!over) pendingLock = run;
    return run;
  };

  const syncAutoLock = () => {
    if (disposed) return;
    const status = currentStatus();
    // Clear an expired Auto-Lock when the vault has no passphrase or reports an authoritative
    // `locked` state; provisional `locked` writes during event-overflow confirmation
    // (`lockUnconfirmed`) must never clear it.
    if (status !== undefined && (status.encrypted === false || (status.state === "locked" && !lockUnconfirmed()))) {
      lockExpired = false;
      setLockError(null);
    }
    if (!canAutoLock()) {
      if (armedSecs !== null) {
        armedSecs = null;
        timer.disarm();
      }
      return;
    }
    // A phone counts only the time away from the app, as the official Dash wallets do: in front it
    // never locks on its own, whatever the tapping. The leaving arms it (`onLeave`). Except while
    // its screen is kept on: then no sleep ever takes the user away. Not while a new PIN is due.
    if (device.info.mobile) {
      const secs = ui.get().prefs.autoLockSecs;
      const changed = secs !== armedSecs;
      armedSecs = secs;
      if (away) return;
      if (!awake || !inFront || secs === null || lockExpired || newPinMayBeDue()) timer.disarm();
      else if (changed || !timer.armed) timer.arm(Math.max(secs, AWAKE_LOCK_MIN_SECS), expire);
      return;
    }
    // Never arm a fresh countdown while an overdue lock is still required.
    if (lockExpired) {
      if (armedSecs !== null) {
        armedSecs = null;
        timer.disarm();
      }
      return;
    }
    const nextSecs = ui.get().prefs.autoLockSecs;
    if (nextSecs === armedSecs) return;
    armedSecs = nextSecs;
    if (nextSecs === null) {
      timer.disarm();
    } else {
      timer.arm(nextSecs, expire);
    }
  };

  const lockNow = async (source: "manual" | "auto" = "manual"): Promise<boolean> => {
    if (disposed) return true;
    if (source === "manual" && !canLock()) return true;
    // Locked already, whatever an old call still has to answer.
    if (walletGateClosed() && !lockUnconfirmed()) return true;
    return executeLock(source);
  };

  const onActivity = () => {
    if (disposed || !timer.armed) return;
    if (timer.expireIfDue()) return;
    // While the root fallback is shown, moving the pointer or clicking Copy details must not
    // extend the idle deadline recorded before the crash.
    if (!crashed) timer.activity();
  };

  const expire = () => {
    armedSecs = null;
    lockExpired = true;
    void executeLock("auto");
  };

  // A phone left the app: "Immediately" locks now; another time locks once that long has passed
  // away, here while the page's timers still run, else on return (and the native shell's own).
  const onLeave = () => {
    if (disposed) return;
    // Back in the app after leaving it, the lock screen asks by itself again.
    promptMayStart();
    if (!device.info.mobile || armedSecs === null || !canAutoLock()) return;
    if (armedSecs === LOCK_ON_LEAVE_SECS) return expire();
    away = true;
    timer.arm(armedSecs, expire);
  };

  const onReturn = () => {
    const counted = away;
    away = false;
    if (disposed || (counted && timer.expireIfDue())) return;
    if (counted) timer.disarm();
    // A window that was hidden, or a page in a browser: as the shell's `front` below.
    if (!walletGateClosed()) readMoneyAgain(client);
  };

  // The shell keeps the clock from here (its `presence`): a deadline started here goes.
  const onShellClock = () => {
    if (!away) return;
    away = false;
    timer.disarm();
  };

  const onKey = (e: Event) => {
    if (disposed) return;
    const ke = e as KeyboardEvent;
    const command = shortcutFor(ke);
    if (command?.kind !== "lock") return;
    ke.preventDefault();
    if (!ui.get().switching) void lockNow("manual");
  };

  const unsubObserver = lockObserver.subscribe(() => syncAutoLock());
  const unsubCache = client.getQueryCache().subscribe((e) => {
    if (e.query.queryKey[0] === keys.deviceUnlock[0]) return syncAutoLock();
    if (e.query.queryKey[0] !== keys.lockStatus[0]) return;
    const cached = client.getQueryData<LockStatus>(keys.lockStatus);
    if (cached !== undefined) knownStatus = cached;
    syncAutoLock();
  });
  const unsubUi = ui.subscribe(syncAutoLock);
  const unsubGate = subscribeWalletGate(() => {
    const nowClosed = walletGateClosed();
    if (!prevGateClosed && nowClosed) {
      if (!lockUnconfirmed()) dropShellToast(t("app.errorBoundary.lockFailed"));
      if (client.getQueryData<LockStatus>(keys.lockStatus) === undefined && knownStatus && knownStatus.state !== "locked") {
        knownStatus = { ...knownStatus, state: "locked" };
      }
    }
    // Open again, by whatever path (the lock screen, a reset with the phrase): the wait is over.
    if (prevGateClosed && !nowClosed) {
      opened++;
      promptMayStart();
    }
    prevGateClosed = nowClosed;
    syncAutoLock();
  });

  const unlistenShell = backend.onShellEvent((event) => {
    if (disposed) return;
    if (event.kind === "syncWait") void client.invalidateQueries({ queryKey: keys.syncWait });
    if (event.kind === "awake") awake = event.on;
    if (event.kind === "presence") inFront = event.state === "front";
    if (event.kind === "awake" || event.kind === "presence") syncAutoLock();
    // A phone app's shell says when the user left it (the page's own `onLeave` never comes there).
    if (event.kind === "presence" && event.state === "away") {
      promptMayStart();
      // What is leaving on screen goes too, as when the page itself is hidden (components/sheetExit.ts): once
      // every listener has heard the event, so the return cover has marked the app covered before it renders.
      queueMicrotask(appLeft);
    }
    // Queued as the "away" is, so an "away" and a "front" in one task end in that order.
    if (event.kind === "presence" && event.state === "front") queueMicrotask(appBack);
    // Back from another app: what is shown of the wallet's money was read before, so it is read again.
    if (event.kind === "presence" && event.state === "front" && event.awayMs != null && !walletGateClosed()) readMoneyAgain(client);
    if (event.kind === "command" && event.command.kind === "lock" && !ui.get().switching) {
      void lockNow("manual");
    }
  });

  const shellKeepsClock = options.shellKeepsClock ?? (inTauri() && device.info.mobile);
  const stopPresence = watchAppPresence(pageEvents, target, { onLeave, onReturn, onShellClock }, (listener) => backend.onShellEvent(listener), shellKeepsClock);
  if (target) {
    for (const ev of ACTIVITY_EVENTS) target.addEventListener(ev, onActivity, { capture: true, passive: true });
    if (bindBrowserShortcut) target.addEventListener("keydown", onKey);
  }

  syncAutoLock();

  return {
    lockNow,
    onRootCrash: () => {
      crashed = true;
      if (!lockExpired) setLockError(null);
      timer.expireIfDue();
    },
    beforeRecover: async (): Promise<boolean> => {
      timer.expireIfDue();
      if (pendingLock !== null) {
        const ok = await pendingLock;
        if (!ok) return false;
      }
      if (lockExpired) {
        const ok = await executeLock("auto");
        if (!ok) return false;
      }
      return true;
    },
    beforeReload: async (): Promise<boolean> => {
      if (pendingLock !== null) {
        const ok = await pendingLock;
        if (!ok) return false;
      }
      const status = currentStatus();
      const needsLock = lockExpired || (status?.encrypted === true && (status.state !== "locked" || lockUnconfirmed()));
      if (needsLock) {
        return executeLock("manual");
      }
      return true;
    },
    onRecover: () => {
      crashed = false;
      setLockError(null);
      syncAutoLock();
    },
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    get lockError() {
      return lockError;
    },
    get armed() {
      return timer.armed;
    },
    dispose: () => {
      if (disposed) return;
      disposed = true;
      stopPending?.();
      timer.disarm();
      armedSecs = null;
      lockExpired = false;
      listeners.clear();
      unsubObserver();
      unsubCache();
      unsubUi();
      unsubGate();
      unsubLocked();
      void unlistenShell.then((f) => f(), () => undefined);
      stopPresence();
      if (target) {
        for (const ev of ACTIVITY_EVENTS) target.removeEventListener(ev, onActivity, { capture: true });
        if (bindBrowserShortcut) target.removeEventListener("keydown", onKey);
      }
    },
  };
}
