// Lock screen (UX-SPEC §4.4, IOS-012, IOS-013, QT-111, QT-112; U-02 D8, D9): full-window overlay
// on hero blue with the white wordmark and the passphrase prompt, the iOS lockout policy
// (`LockModel`), For mixing only and Forgot passphrase. The unlock sheet (D12) asks for the full
// unlock from mixing only with the same model and copy.

import { useBackSuspended } from "../app/navigation";
import { useCompact } from "../app/layout";
import { launchReady, mark } from "../app/startup";
import { useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import { promptMayStart, promptWaitsForTap, subscribePromptWait } from "../app/lockPromptWait";
import { flushSync } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { Backend } from "../api/backend";
import type { LockOutcome, NetworkInfo } from "../api/generated/types";
import { FLOW_NAME, OUTCOME_LINE, reportsAnything, summarizeLockReport } from "../api/lockReport";
import { keys, useBackend, useLastLockReport, useLockDrain, useLockReconcile, useLockStatus, useQuickUnlockProvider } from "../api/queries";
import { device } from "../app/device";
import type { Route } from "../app/ui";
import { useShellCovered } from "../app/returnCover";
import { useStatusBarOver } from "../app/statusBar";
import { DashButton, DashLogo, EyeIcon, NetworkCapsule } from "../components/basics";
import { VectorIcon } from "../components/icons/vector";
import { QrCode, QrPlaceholder } from "../components/qr";
import { CopyValue, DetailRow } from "../components/detail";
import { PassphrasePrompt } from "../components/passphrase";
import { Sheet } from "../components/sheet";
import { useT, type Translate } from "../i18n";
import { LockModel } from "../onboarding/lock";
import { BIOMETRIC_CREDENTIAL, DEVICE_CREDENTIAL, pinLengthOf } from "../app/deviceUnlock";
import { FEW_PIN_TRIES, isPinWallet, pinCredential } from "../app/pin";
import { NewPin, PinDots, PinKeys, PinStatus, useCountdown, usePinEntry } from "../components/PinPad";
import { useBiometricKey } from "../components/passphrase";
import { biometricMethod, type UnlockMethod, unlockMethod, useDeviceProtected, useDeviceUnlock, useDeviceUnlockPending, usePinRecheck, usePinWaitUntil, useUnlockMethodName } from "../app/useDeviceUnlock";
import { failureText, useModel } from "../onboarding/model";
import { ScanToPay, scanPrompt, type ScanToPayState } from "./LockScanToPay";
import { PhoneLock } from "./lock/PhoneLock";
import { monotonicMs } from "../app/monotonic";
import { CaptureGuard, useCaptured } from "../app/ui";
import { useEmptied } from "../app/emptiedField";

const PIN_REFUSALS: ReadonlySet<string> = new Set(["app.pin_wrong", "app.pin_wait", "app.pin_destroyed"]);

/** Re-renders with `model` and clears its wait when it runs out. */
export function useLockTimer(model: LockModel) {
  useModel(model);
  const { retryAt } = model;
  useEffect(() => {
    if (retryAt === null) return;
    const t = window.setTimeout(() => model.refresh(), Math.max(0, retryAt - monotonicMs()) + 50);
    return () => window.clearTimeout(t);
  }, [model, retryAt]);
}

/** A `LockModel` that reads the vault's count and wait when it appears, and again whenever the page
 * shows again: a wait this page timed may have frozen while the phone slept, dw-app's has not. */
function useLockModel(backend: Backend): LockModel {
  const [model] = useState(() => new LockModel(backend));
  useLockTimer(model);
  useEffect(() => {
    void model.load();
    const shown = () => {
      if (document.visibilityState === "visible") void model.load();
    };
    document.addEventListener("visibilitychange", shown);
    return () => document.removeEventListener("visibilitychange", shown);
  }, [model]);
  return model;
}

/** "2 more actions, 1 more step" in the language in use. */
function omittedText(t: Translate, counts: [number, "lock.report.moreActions" | "lock.report.moreSteps" | "lock.report.moreWallets"][]): string {
  const items = counts.filter(([n]) => n > 0).map(([count, key]) => t(key, { count }));
  return t("lock.report.notListed", { items: items.join(t("common.listSeparator")) });
}

/** What the last lock did to running flows (E0-13 D3, E0-04 §16.10 C4). Hidden while a newer
 * lock drains: until its `done`, the last report is the previous lock's. */
function LockReportNotice() {
  const t = useT();
  const drain = useLockDrain().data;
  const report = useLastLockReport().data;
  if (drain)
    return (
      <section className="lock-report" data-testid="lock-drain">
        <p className="lock-report-title" role="status">
          {t("lock.report.stopping", { count: drain.inFlight })}
        </p>
      </section>
    );
  return report && reportsAnything(report) ? <LockReportBody report={report} /> : null;
}

/** Unresolved while anything listed may still be sent, or anything left out cannot be shown not
 * to be; `leases`, `dispatchStatus` and `lockStatus` settle only what the report lets them. */
function LockReportBody({ report }: { report: LockOutcome }) {
  const t = useT();
  const summary = summarizeLockReport(report);
  const reconciled = useLockReconcile(report, summary.unresolved);
  const resolved = !summary.unresolved || reconciled.data?.settled === true;
  const { flows, artifacts, wallets } = summary.omitted;
  const check = resolved
    ? null
    : summary.beyondReach
      ? t("lock.report.beyondReach")
      : reconciled.isError
        ? t("lock.report.checkFailed")
        : t("lock.report.checking");
  return (
    <section
      className="lock-report"
      data-testid="lock-report"
      data-resolved={resolved}
      data-checked-at={reconciled.data?.checkedAt}
      aria-labelledby="lock-report-title"
    >
      <p id="lock-report-title" className="lock-report-title" role="status">
        {resolved ? t("lock.report.allEnded") : t("lock.report.signedBeforeLock")}
      </p>
      {check && (
        <p className="lock-report-note" data-testid="lock-report-check">
          {check}
        </p>
      )}
      <ul className="lock-report-flows" aria-label={t("lock.report.atLockTime")}>
        {report.flows.map((f) => (
          <li key={f.lease} data-testid="lock-report-flow" data-outcome={f.outcome}>
            {t("lock.report.flowLine", { flow: FLOW_NAME[f.flow], outcome: OUTCOME_LINE[f.outcome] })}
          </li>
        ))}
      </ul>
      {!summary.complete && (
        <p className="lock-report-note" data-testid="lock-report-omitted">
          {omittedText(t, [
            [flows, "lock.report.moreActions"],
            [artifacts, "lock.report.moreSteps"],
            [wallets, "lock.report.moreWallets"],
          ])}
        </p>
      )}
    </section>
  );
}

function DeviceIcon({ provider }: { provider: string }) {
  return (
    <svg className="lock-icon" width="22" height="22" viewBox="0 0 24 24" aria-hidden="true">
      {provider === "Touch ID" ? (
        <path d="M4.5 6a9.5 9.5 0 0 1 17 5.8M2 15c.5-1.6.1-3.8.8-6M5 18c1.2-2.4.6-4.3 1-7a6.1 6.1 0 0 1 12.1.9c0 3 .5 4.2 1.5 6M8 20.5c1.3-2.5 1.4-5.6 1.4-8.4a2.7 2.7 0 0 1 5.4 0c0 3.5.6 6.1 1.8 8.4M12 12v2.2m-.2 3.1c-.1 1.6-.4 3.2-1 4.7" />
      ) : (
        <path d="M3 8V5a2 2 0 0 1 2-2h3m8 0h3a2 2 0 0 1 2 2v3m0 8v3a2 2 0 0 1-2 2h-3M8 21H5a2 2 0 0 1-2-2v-3M8.5 9v1m7-1v1M8 14a4.5 4.5 0 0 0 8 0" />
      )}
    </svg>
  );
}

/** `value`, or while `held` the value it had when `held` began. */
function useHeldWhile<T>(value: T, held: boolean): T {
  const kept = useRef(value);
  if (!held) kept.current = value;
  return held ? kept.current : value;
}

/** `opening`: the vault opened and the wallet is drawn under this screen, which stays as it was, its
 * dots full (app/unlockCover.ts). `onTrying`: an unlock here is under way; `onOpened`: it succeeded;
 * each with the `epoch` it began in. */
export function LockScreen({ network, walletId: walletRead, covered = false, opening = false, epoch = 0, onTrying, onOpened, onForgot, onStartOver }: { network: NetworkInfo; walletId: string | null; covered?: boolean; opening?: boolean; epoch?: number; onTrying?: (trying: boolean, epoch: number) => void; onOpened?: (epoch: number) => void; onForgot: () => void; onStartOver: () => void }) {
  const t = useT();
  // The wallet read under this screen while `opening` names the last wallet: the screen keeps its look.
  const walletId = useHeldWhile(walletRead, opening);
  // Auto lock while mixing (dw-engine `auto_lock_vault`): locked, and mixing goes on.
  const status = useHeldWhile(useLockStatus().data, opening);
  const enrolled = status?.quickUnlockEnrolled === true && !status.legacyQuickUnlock;
  const provider = useQuickUnlockProvider(enrolled).data;
  const mixingContinues = status?.mixingContinues === true;
  const backend = useBackend();
  const model = useLockModel(backend);
  // System back leaves the app from the lock screen; the pages it hides never take it.
  useBackSuspended(true);
  useStatusBarOver("light");
  // The first frame of the lock screen, the launch's first useful frame (startup.ts).
  useEffect(() => {
    mark("lock");
    launchReady();
  }, []);
  const [passphrase, setPassphrase] = useState("");
  const [asked, setShown] = useState(false);
  const captured = useCaptured();
  const shown = asked && !captured;
  const [mixingOnly, setMixingOnly] = useState(false);
  const [scan, setScan] = useState<ScanToPayState>("idle");
  const scanBefore = useRef<Route | null>(null);
  const scanned = scanPrompt(scan);
  const compact = useCompact();
  // Main's one-action form (#2227) is a desktop window's; a tablet's regular layout keeps the phone's controls.
  const windowLock = !compact && !device.info.mobile;
  const queryClient = useQueryClient();
  // A device-protected wallet (docs/design/MOBILE-UNLOCK.md): the phone's prompt, offered once
  // when the screen appears and again on the button; a lost key leaves only the recovery phrase.
  // Read again as the vault opens: while `opening`, the screen keeps the form it unlocked with.
  const deviceUnlock = useHeldWhile(useDeviceUnlock(), opening);
  const unlockPending = useDeviceUnlockPending() && !opening;
  // An app PIN wallet (briefs/pin-unlock.md): the pad, with its biometric offered by itself.
  const pinWallet = isPinWallet(deviceUnlock);
  const deviceLock = deviceUnlock?.protected === true && !pinWallet;
  const keyLost = deviceLock && deviceUnlock?.keyLost === true;
  const offered = useRef(false);
  // A passphrase wallet with biometric unlock on (Settings ▸ Security): Face ID or the fingerprint
  // releases the vault's own biometric key, under the same lockout and rules as a typed passphrase.
  const biometric = !deviceLock && deviceUnlock?.biometricUnlock === true && (device.info.capabilities.biometrics || deviceUnlock.biometrics);
  // The prompt the screen offers by itself: the phone's lock, or the biometric unlock.
  const promptCredential = deviceLock && !keyLost ? DEVICE_CREDENTIAL : biometric ? BIOMETRIC_CREDENTIAL : null;
  const method = useUnlockMethodName();
  // A biometric wallet shows its passphrase field once asked for ("Use passphrase instead", or the
  // prompt's own button); a passphrase wallet always does.
  const [typing, setTyping] = useState(false);
  const fieldShown = !biometric || typing;
  // The phone's prompt leads: its emblem, a greeting and the method's name, no field yet.
  const welcome = promptCredential !== null && !typing;
  // A phone never focuses a secret field by itself: it waits for the user's tap. On iOS WKWebView
  // takes no keys into a field a script focused (no input session, no keyboard), while the field
  // still reads as focused; Android follows the same rule, so neither raises a keyboard unasked.
  const keyboardWaits = device.info.mobile;
  // No attempt is taken during a wait, nor after eight failures; then Forgot passphrase is
  // the way on.
  const { blocked, disabled } = model;
  // An unlock started here is under way to the eye until its answer is told (`attempt`), and the one
  // that opened the vault while the wallet draws under this screen.
  const [attempting, setAttempting] = useState(false);
  const working = model.working || attempting || opening;
  // A window's one primary action (main #2227): Touch ID or Windows Hello while nothing is typed, else Unlock.
  const quick = enrolled && !mixingOnly && !passphrase && !blocked && !working ? provider : null;
  const action = quick ? t("settings.security.deviceUse", { provider: quick }) : t(working ? "lock.unlocking" : "lock.unlock");
  const root = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const emptied = useEmptied(passphrase, field);
  useEffect(() => {
    if (covered || working || root.current?.querySelector('[aria-modal="true"]')) return;
    if (!blocked && !keyboardWaits) field.current?.focus();
    else if (disabled) root.current?.querySelector<HTMLElement>('[data-testid="lock-forgot"]')?.focus();
  }, [blocked, covered, disabled, keyboardWaits, working]);

  /** "Use passphrase instead": the field, focused within the tap, the one focus iOS types into. */
  const typePassphrase = () => {
    flushSync(() => setTyping(true));
    field.current?.focus();
  };

  // A timed-out prompt's line is news only for a while: it goes after FLEETING_MS, at a touch of
  // the pad, or as the next attempt begins. Its words stay as hidden room (`faded`), so nothing
  // below moves, until another line takes their place.
  const [faded, setFaded] = useState<string | null>(null);
  // The words the last attempt's timeout set: only they fade, never a line a later read put there.
  const [timedOut, setTimedOut] = useState<string | null>(null);
  const fresh = timedOut !== null && model.message === timedOut && faded === null ? timedOut : null;
  const fade = () => {
    if (timedOut !== null && model.message === timedOut) setFaded(timedOut);
  };
  useEffect(() => {
    if (fresh === null) return;
    const id = window.setTimeout(() => setFaded(fresh), FLEETING_MS);
    return () => window.clearTimeout(id);
  }, [fresh]);

  /** An unlock this screen started, said to the shell as it starts and as it succeeds. */
  const attempt = async (run: () => Promise<boolean>): Promise<boolean> => {
    const began = epoch;
    setAttempting(true);
    onTrying?.(true, began);
    try {
      const ok = await run();
      if (ok) onOpened?.(began);
      return ok;
    } finally {
      onTrying?.(false, began);
      setAttempting(false);
    }
  };

  /** One attempt. */
  const unlockWith = async (secret: string): Promise<boolean> => {
    fade();
    // An attempt under way is the screen's offer: the wait ending meanwhile (the wallet opening)
    // asks nothing more. A failed attempt that was not the prompt gives the offer back.
    const offeredBefore = offered.current;
    offered.current = true;
    const ok = await attempt(() => model.unlock(secret, mixingOnly));
    if (ok) promptMayStart();
    else offered.current = offeredBefore;
    setTimedOut(model.code === TIMED_OUT ? model.message : null);
    // A new line is news: it takes the faded one's place.
    if (model.message !== null) setFaded(null);
    // A cancelled prompt is the user's choice, not a failure.
    if (ok || model.code !== CANCELLED) device.haptic(ok ? "success" : "error");
    if (!ok && secret === BIOMETRIC_CREDENTIAL) {
      // "Use passphrase" on the prompt, a lockout or a refused key: the passphrase is the way on.
      setTyping(true);
      // A refused key turns biometric unlock off: the button goes with it.
      void queryClient.invalidateQueries({ queryKey: ["deviceUnlock"] });
    }
    // A typed passphrase refused because the wallet opens with the phone's lock or a PIN: the status
    // this screen drew from was out of date, so it is read again.
    if (!ok && (model.code === "app.device_unlock_required" || model.code === "app.pin_required")) void queryClient.invalidateQueries({ queryKey: ["deviceUnlock"] });
    return ok;
  };
  // The listener below runs after later renders: it calls the latest `unlockWith`.
  const latestUnlock = useRef(unlockWith);
  latestUnlock.current = unlockWith;

  // The phone's prompt, once per appearance of the screen and only while the app is on screen, after
  // the shell's return cover has gone (never over it); never again by itself after it was cancelled
  // or failed (the button asks again), nor when a wait the screen opened with runs out, nor after a
  // lock the user asked for until they leave the app and come back.
  const shellCovered = useShellCovered();
  // After a lock the user asked for, only a tap asks (app/lockPromptWait.ts).
  const waitsForTap = useSyncExternalStore(subscribePromptWait, promptWaitsForTap);
  useEffect(() => {
    if (!promptCredential || covered || shellCovered || offered.current || waitsForTap) return;
    if (blocked) {
      offered.current = true;
      return;
    }
    const offer = () => {
      if (offered.current || document.visibilityState !== "visible") return;
      offered.current = true;
      void latestUnlock.current(promptCredential);
    };
    offer();
    document.addEventListener("visibilitychange", offer);
    return () => document.removeEventListener("visibilitychange", offer);
  }, [promptCredential, covered, shellCovered, blocked, waitsForTap]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!passphrase || model.working || blocked) return;
    // The DOM copy of the passphrase is cleared after every attempt (H-01 note in the G-01 report).
    const typed = passphrase;
    setPassphrase("");
    setShown(false);
    await unlockWith(typed);
  };

  const promptUnlock = async () => {
    if (model.working || blocked || !promptCredential) return;
    offered.current = true;
    setShown(false);
    await unlockWith(promptCredential);
  };

  // A PIN the phone dropped (`app.pin_invalidated`) while its biometric still opens the wallet:
  // the biometric sets a new PIN (dw-app `reset_pin_with_biometric`), then the new PIN opens it.
  const [newPin, setNewPin] = useState(false);
  const [newPinBusy, setNewPinBusy] = useState(false);
  const [newPinError, setNewPinError] = useState<string | null>(null);
  const canSetNewPin = model.code === "app.pin_invalidated" && deviceUnlock?.biometricUnlock === true && !!backend.resetPinWithBiometric;
  const setPinAgain = async (pin: string) => {
    setNewPinBusy(true);
    setNewPinError(null);
    try {
      await backend.resetPinWithBiometric!(pin);
      // The new PIN may have another length: read before the pad is drawn for it.
      await recheck();
      setNewPin(false);
      await unlockWith(pinCredential(pin));
    } catch (e) {
      setNewPinError(failureText(e));
    } finally {
      setNewPinBusy(false);
    }
  };

  const statusWaitAt = usePinWaitUntil();
  const { rechecking, recheck } = usePinRecheck();
  // A PIN's wait is dw-app's, as last read (each refusal and each return reads it again), counted
  // down on a clock the date never moves: never a deadline of this page's own from before a sleep.
  const pinWait = useCountdown(pinWallet ? statusWaitAt : null);
  const pinEntry = usePinEntry({
    length: pinLengthOf(deviceUnlock),
    onComplete: async (pin) => {
      const ok = await unlockWith(pinCredential(pin));
      if (ok) return true;
      // The PIN's own wait and whether it is gone are the phone's (`pinWaitSecs`, `keyLost`).
      void recheck();
      // Only the PIN's refusals shake the dots and say Wrong PIN; another failure is its own line.
      return !PIN_REFUSALS.has(model.code ?? "");
    },
    disabled: !pinWallet || covered || model.working || model.disabled || pinWait !== null || rechecking,
    active: pinWallet && !covered && !newPin,
    // A touch of the pad is the user moving on: a line that only said "try again" goes.
    onInput: fade,
  });
  // A PIN being tried, and the one that opened the vault, keeps its dots.
  const shownEntry = opening || pinEntry.busy ? { ...pinEntry, count: pinEntry.length } : pinEntry;
  const biometricKey = useBiometricKey(() => void promptUnlock());
  // A scan's answer is the news now: a Wrong PIN before it (with its count) no longer is. The last
  // few tries stay, with their words, over the scan's answer: they matter more.
  // Only when the scan's answer arrives: a wrong PIN after it is news again.
  const scannedKey = scanned?.key;
  const lastScanned = useRef(scannedKey);
  const fewLeft = () => model.message !== null && (model.pinTriesLeft === null || model.pinTriesLeft <= FEW_PIN_TRIES);
  const now = useRef({ entry: pinEntry, few: fewLeft() });
  now.current = { entry: pinEntry, few: fewLeft() };
  useEffect(() => {
    if (scannedKey === lastScanned.current) return;
    lastScanned.current = scannedKey;
    const { entry, few } = now.current;
    if (!scannedKey || !entry.refused || few) return;
    entry.reset();
    // Its count gives way too (its room kept), until the next wrong PIN says it again.
    if (model.message !== null) setFaded(model.message);
  }, [scannedKey]);

  // One Scan to pay (it keeps the page it opened Pay over): a tile in a phone's thumb zone, a button
  // beside Quick Receive in the regular layout (a tablet, a phone turned sideways). Not for a wallet
  // this screen cannot open.
  const scanToPay = walletId && !keyLost && !disabled ? <ScanToPay network={network} state={scan} setState={setScan} before={scanBefore} tile={compact} /> : null;

  // A cancelled prompt says nothing: the lock screen still showing is the answer.
  let message = model.code === CANCELLED ? null : model.message;
  if (model.code === "app.device_unlock_unsupported") {
    message = promptCredential === DEVICE_CREDENTIAL ? t("lock.device.unsupported") : null;
  }
  // A faded line: hidden, its room kept.
  const hidden = faded !== null && (message === null || message === faded);
  const line = hidden ? faded : message;
  // The phone's own prompt covers the screen while it asks: the button keeps its words and look.
  const unlockLabel = t("lock.device.unlockWith", { method });
  // Only its recovery phrase, file or keys bring back a wallet this phone lost the key to. The sheet starts
  // over where that is allowed, and says what else helps where it is not.
  const startOverDue = deviceUnlock?.startOverDue === true;
  const startOver = device.info.mobile && (startOverDue || ((deviceLock || pinWallet) && deviceUnlock?.keyLost === true)) ? onStartOver : undefined;
  // A vault left empty by a start over: there is no phrase to restore it with.
  const emptyVault = startOverDue && model.empty;
  if (compact && device.info.mobile) {
    const gone = pinWallet && (disabled || deviceUnlock?.keyLost === true);
    return (
      <PhoneLock
        root={root} covered={covered} network={network} pending={unlockPending}
        report={<LockReportNotice />} mixingContinues={mixingContinues} scanned={scanned}
        quick={walletId && !gone && !newPin && <>
          <QuickReceiveButton walletId={walletId} tile />
          {scanToPay}
        </>}
        onForgot={(pinWallet || model.canRecover || keyLost) && !emptyVault ? onForgot : undefined}
        onStartOver={startOver}
        line={line} faded={hidden}
        pin={pinWallet ? {
          entry: shownEntry, wait: pinWait, attemptsLeft: deviceUnlock?.pinAttemptsLeft, gone,
          disabled: model.working || disabled || pinWait !== null || rechecking,
          biometric: biometric ? biometricKey : null,
          reset: canSetNewPin ? () => setNewPin(true) : undefined,
          setup: newPin && <NewPin testId="lock-new-pin" busy={newPinBusy} error={newPinError} onPin={setPinAgain} />,
        } : undefined}
        unlock={{
          deviceLock, keyLost, biometric, fieldShown, blocked, working,
          glyph: <MethodGlyph method={deviceLock ? unlockMethod(deviceUnlock) : biometricMethod()} />,
          label: deviceLock ? unlockLabel : biometricLabel(t), promptUnlock, typePassphrase,
          field: emptied, passphrase, setPassphrase, shown, setShown, submit,
          mixing: (
            <label className="check-row lock-check">
              <input type="checkbox" data-testid="lock-mixing-only" checked={mixingOnly} disabled={blocked || (deviceLock ? keyLost : model.working)} onChange={(e) => setMixingOnly(e.target.checked)} />
              {t("lock.mixingOnly")}
            </label>
          ),
        }}
      />
    );
  }
  // A phone draws nothing to type into until it knows which wallet this is: never a field, then a pad.
  if (device.info.mobile && unlockPending)
    return (
      <div ref={root} className="lock-screen" role="dialog" aria-modal="true" aria-label={t("lock.title")} data-testid="lock-screen" aria-busy="true" inert={covered}>
        <div className="lock-column">
          <DashLogo className="lock-logo" />
        </div>
      </div>
    );
  if (pinWallet) {
    // After the last attempt the PIN and biometric are gone: only the recovery phrase opens it.
    const gone = model.disabled || deviceUnlock?.keyLost === true;
    // A wrong PIN says so, and a wait counts down; either with the attempts left once few remain.
    // `.pin-status` keeps one line's room by itself.
    const lineError = hidden ? null : message;
    return (
      <div ref={root} className="lock-screen" role="dialog" aria-modal="true" aria-labelledby="lock-title" data-testid="lock-screen" data-unlock="pin" inert={covered}>
        <div className="pin-lock">
          <div className="pin-lock-hero">
            <div className="pin-lock-brand">
              <DashLogo className="lock-logo" />
              <NetworkCapsule network={network} />
            </div>
            {newPin ? (
              <div className="pin-lock-entry" data-testid="lock-new-pin-step">
                <h1 id="lock-title" className="sr-only">
                  {t("lock.pin.setNew")}
                </h1>
                <NewPin testId="lock-new-pin" busy={newPinBusy} error={newPinError} onPin={setPinAgain} />
              </div>
            ) : gone ? (
              <div className="pin-lock-gone">
                <h1 id="lock-title" className="sr-only">
                  {t("lock.title")}
                </h1>
                {!emptyVault && (
                  <DashButton variant="filledWhiteBlue" size="large" fill data-testid="lock-forgot" onClick={onForgot}>
                    {t("lock.device.restore")}
                  </DashButton>
                )}
                {startOver && (
                  <button type="button" className="pin-lock-link" data-testid="lock-start-over" onClick={startOver}>
                    {t(emptyVault ? "onboarding.startOver.title" : "onboarding.startOver.open")}
                  </button>
                )}
              </div>
            ) : (
              <div className="pin-lock-entry">
                <h1 id="lock-title" className="pin-title">
                  {t("lock.pin.enter")}
                </h1>
                <PinDots entry={shownEntry} testId="lock-pin" />
                <div className="pin-lock-below">
                  {pinWait === null && lineError === null && !pinEntry.refused && scanned ? (
                    <p className="pin-status" aria-live="polite" data-testid={scanned.testId}>
                      {t(scanned.key)}
                    </p>
                  ) : (
                    <PinStatus testId="lock-error" status={lineError} attemptsLeft={deviceUnlock?.pinAttemptsLeft} waitSecs={pinWait} wrong={pinEntry.refused} refusal={pinEntry.shake} />
                  )}
                  {canSetNewPin && (
                    <button type="button" className="pin-lock-link" data-testid="lock-set-new-pin" onClick={() => setNewPin(true)}>
                      {t("lock.pin.setNew")}
                    </button>
                  )}
                  <button type="button" className="pin-lock-link" data-testid="lock-forgot" onClick={onForgot}>
                    {t("lock.pin.forgot")}
                  </button>
                  {mixingContinues && (
                    <p className="pin-lock-note" role="status" data-testid="lock-mixing-continues">
                      {t("lock.mixingContinues")}
                    </p>
                  )}
                </div>
              </div>
            )}
            <LockReportNotice />
            {!gone && !newPin && walletId && (
              <div className="pin-lock-quick" data-testid="lock-quick">
                <QuickReceiveButton walletId={walletId} tile />
                {walletId && !keyLost ? <ScanToPay network={network} state={scan} setState={setScan} before={scanBefore} tile /> : null}
              </div>
            )}
          </div>
          {!gone && !newPin && (
            <div className="pin-lock-pad">
              <PinKeys entry={shownEntry} disabled={model.working || model.disabled || pinWait !== null || rechecking} biometric={biometric ? biometricKey : null} testId="lock-pin" />
            </div>
          )}
        </div>
      </div>
    );
  }
  return (
    <div
      ref={root}
      className="lock-screen"
      role="dialog"
      aria-modal="true"
      aria-labelledby="lock-title"
      data-testid="lock-screen"
      data-unlock={deviceLock ? "device" : biometric ? "biometric" : "passphrase"}
      data-window={windowLock || undefined}
      inert={covered}
    >
      {windowLock && (
        <div className="lock-header">
          <DashLogo className="lock-logo" />
          <NetworkCapsule network={network} />
          {walletId && <QuickReceiveButton walletId={walletId} />}
        </div>
      )}
      <div className="lock-column" data-testid="lock-column">
        {!windowLock ? (
          <>
            <DashLogo className="lock-logo" />
            <NetworkCapsule network={network} />
          </>
        ) : (
          <div className="lock-emblem" aria-hidden="true">
            <svg className="lock-icon" width="36" height="36" viewBox="0 0 24 24">
              <rect x="4.5" y="10" width="15" height="11" rx="3" />
              <path d="M7.5 10V7a4.5 4.5 0 0 1 9 0v3M12 14.5v2" />
            </svg>
          </div>
        )}
        {welcome && (
          <span className="compact-only lock-hero" aria-hidden="true">
            <MethodGlyph method={unlockMethod(deviceUnlock)} />
          </span>
        )}
        <h1 id="lock-title" className="lock-title">
          {welcome ? t("lock.device.welcome") : t("lock.title")}
        </h1>
        {/* A window says how to unlock to assistive tech only (main #2227); a phone, and a scan's answer, aloud. */}
        {(!windowLock || scanned) && (
          <p className="lock-prompt" aria-live="polite" data-testid={scanned?.testId} data-generic={scanned ? undefined : ""}>
            {scanned ? t(scanned.key) : welcome ? t("lock.device.screenWith", { method }) : deviceLock ? t("lock.device.screen") : t("lock.prompt")}
          </p>
        )}
        {mixingContinues && (
          <p className="lock-prompt" role="status" data-testid="lock-mixing-continues">
            {t("lock.mixingContinues")}
          </p>
        )}
        {deviceLock ? (
          <div className="lock-form" data-testid="lock-form" data-device-lock>
            <label className="check-row lock-check">
              <input type="checkbox" data-testid="lock-mixing-only" checked={mixingOnly} disabled={blocked || keyLost} onChange={(e) => setMixingOnly(e.target.checked)} />
              {t("lock.mixingOnly")}
            </label>
            <p id="lock-error" className="lock-error" role="alert" data-testid="lock-error" data-faded={(!keyLost && hidden) || undefined}>
              {keyLost ? t("lock.device.keyLost") : line}
            </p>
            {!keyLost && (
              <DashButton variant="filledWhiteBlue" size="large" fill disabled={blocked} aria-busy={working || undefined} data-testid="lock-device" onClick={() => void promptUnlock()}>
                {compact && <VectorIcon name="lock" size={22} />}
                {unlockLabel}
              </DashButton>
            )}
          </div>
        ) : (
        <form className="lock-form" onSubmit={submit} data-testid="lock-form" data-typing={fieldShown || undefined}>
          {windowLock && <span id="lock-hint" className="sr-only">{t("lock.prompt")}</span>}
          {fieldShown && (
            <>
              <CaptureGuard />
              <input
                ref={emptied}
                className="lock-field"
                data-testid="lock-field"
                type="password"
                aria-label={t("lock.passphrase")}
                placeholder={t("lock.passphrase")}
                autoComplete="current-password"
                enterKeyHint="go"
                autoFocus={!keyboardWaits}
                value={passphrase}
                disabled={blocked || working}
                aria-invalid={model.message !== null && !hidden}
                aria-describedby={model.message && !hidden ? "lock-error" : windowLock ? "lock-hint" : undefined}
                onChange={(e) => setPassphrase(e.target.value)}
                {...(shown ? { type: "text", autoCapitalize: "none", autoCorrect: "off", spellCheck: false } : {})}
              />
              <button
                type="button"
                className="compact-only lock-reveal"
                data-testid="lock-reveal"
                aria-pressed={shown}
                aria-label={shown ? t("lock.hidePassphrase") : t("lock.showPassphrase")}
                disabled={blocked}
                onClick={() => setShown((v) => !v)}
              >
                <EyeIcon hidden={shown} />
              </button>
            </>
          )}
          {!windowLock ? (
            <>
            <label className="check-row lock-check">
              <input type="checkbox" data-testid="lock-mixing-only" checked={mixingOnly} disabled={blocked || model.working} onChange={(e) => setMixingOnly(e.target.checked)} />
              {t("lock.mixingOnly")}
            </label>
            <p id="lock-error" className="lock-error" role="alert" data-testid="lock-error" data-faded={hidden || undefined}>
              {line}
            </p>
            {fieldShown && (
              <DashButton
                type="submit"
                variant={biometric ? "tintedWhite" : "filledWhiteBlue"}
                size="large"
                fill
                disabled={model.working || passphrase.length === 0 || blocked}
                data-testid="lock-submit"
              >
                {working ? t("lock.unlocking") : t("lock.unlock")}
              </DashButton>
            )}
            {biometric && (
              <DashButton
                variant={typing ? "tintedWhite" : "filledWhiteBlue"}
                size="large"
                fill
                disabled={model.working || blocked}
                data-testid="lock-biometric"
                onClick={() => void promptUnlock()}
              >
                {compact && <BiometricGlyph />}
                {biometricLabel(t)}
              </DashButton>
            )}
            {biometric && !typing && (
              <DashButton variant="tintedWhite" data-testid="lock-use-passphrase" onClick={typePassphrase}>
                {t("lock.device.usePassphrase")}
              </DashButton>
            )}
            </>
          ) : (
            <>
              <DashButton
                type={quick ? "button" : "submit"}
                className="lock-action"
                variant="filledWhiteBlue"
                size="large"
                fill
                disabled={blocked || working || (!quick && !passphrase)}
                data-testid={quick ? "lock-device" : "lock-submit"}
                onClick={quick ? () => void attempt(() => model.device(() => backend.quickUnlock())) : undefined}
              >
                {quick && <DeviceIcon provider={quick} />}
                {action}
              </DashButton>
              <div className="lock-options">
                <label className="check-row lock-check">
                  <input type="checkbox" data-testid="lock-mixing-only" checked={mixingOnly} disabled={blocked || working} onChange={(e) => setMixingOnly(e.target.checked)} />
                  {t("lock.mixingOnly")}
                </label>
                {model.canRecover && (
                  <button type="button" className="lock-forgot" data-testid="lock-forgot" onClick={onForgot}>
                    {t("lock.forgot")}
                  </button>
                )}
              </div>
              <p id="lock-error" className="lock-error" role="alert" data-testid="lock-error" data-faded={hidden || undefined}>
                {line}
              </p>
            </>
          )}
        </form>
        )}
        {!windowLock ? (
          <div className="lock-links">
            {(model.canRecover || keyLost) && (
              <DashButton variant="tintedWhite" data-testid="lock-forgot" onClick={onForgot}>
                {deviceLock ? t("lock.device.restore") : t("lock.forgot")}
              </DashButton>
            )}
            {startOver && (
              <DashButton variant="tintedWhite" data-testid="lock-start-over" onClick={startOver}>
                {t("onboarding.startOver.open")}
              </DashButton>
            )}
            {!compact && walletId && <QuickReceiveButton walletId={walletId} />}
            {!compact && scanToPay}
          </div>
        ) : (
          scanToPay && <div className="lock-links">{scanToPay}</div>
        )}
        <LockReportNotice />
        {/* A phone's thumb zone: receive, or scan a payment that waits for the unlock. */}
        <div className="compact-only lock-quick" data-testid="lock-quick">
          {walletId && <QuickReceiveButton walletId={walletId} tile />}
          {compact && scanToPay}
        </div>
      </div>
    </div>
  );
}

const CANCELLED = "app.device_unlock_cancelled";
const TIMED_OUT = "app.device_unlock_timeout";
/** How long a timed-out prompt's line stays said. */
const FLEETING_MS = 6_000;

/** The lock screen's emblem for how the phone opens the wallet. */
export function MethodGlyph({ method }: { method: UnlockMethod }) {
  if (method === "faceId" || method === "face")
    return (
      <svg viewBox="0 0 48 48" className="lock-hero-glyph">
        <path d="M6 16V10a4 4 0 0 1 4-4h6M32 6h6a4 4 0 0 1 4 4v6M42 32v6a4 4 0 0 1-4 4h-6M16 42h-6a4 4 0 0 1-4-4v-6" />
        <path d="M17 18v3M31 18v3M24 18v8h-2M18 32c3 2.5 9 2.5 12 0" />
      </svg>
    );
  if (method === "fingerprint" || method === "touchId" || method === "biometrics")
    return (
      <svg viewBox="0 0 48 48" className="lock-hero-glyph">
        <path d="M12 14a16 16 0 0 1 24 0M9 24a15 15 0 0 1 30 0v3M15 38a24 24 0 0 0 2-9v-5a7 7 0 0 1 14 0v4M24 24v5a20 20 0 0 1-4 12M31 33a30 30 0 0 1-2 8M39 32a26 26 0 0 1-1 5" />
      </svg>
    );
  return (
    <svg viewBox="0 0 48 48" className="lock-hero-glyph">
      <rect x="11" y="21" width="26" height="19" rx="4" />
      <path d="M16 21v-5a8 8 0 0 1 16 0v5M24 29v4" />
    </svg>
  );
}

/** The biometric as a label, capitalised ("Face ID", "Fingerprint"). */
export function biometricTitle(t: Translate): string {
  return t(`lock.methodTitle.${biometricMethod()}`);
}

/** The biometric button's name: the OS's own name for the feature it uses. */
export function biometricLabel(t: Translate): string {
  const { os, biometricKind } = device.info;
  if (os === "ios") return biometricKind === "fingerprint" ? t("lock.biometric.touchId") : t("lock.biometric.faceId");
  return biometricKind === "face" ? t("lock.biometric.face") : biometricKind === "fingerprint" ? t("lock.biometric.fingerprint") : t("lock.biometric.generic");
}

function BiometricGlyph() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" className="lock-biometric-glyph">
      <path d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2" />
      <path d="M9 9.5v1M15 9.5v1M12 9.5v3.5h-1M9.5 16c1.4 1 3.6 1 5 0" />
    </svg>
  );
}

/** Quick Receive: a text button in a window, a tile in a phone's thumb zone (`tile`). */
function QuickReceiveButton({ walletId, tile = false }: { walletId: string; tile?: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      {tile ? (
        <button type="button" className="lock-tile" data-testid="lock-receive" onClick={() => setOpen(true)}>
          <VectorIcon name="receive" size={28} />
          <span>{t("lock.quickReceive.button")}</span>
        </button>
      ) : (
        <DashButton variant="tintedWhite" className="lock-receive" data-testid="lock-quick-receive" onClick={() => setOpen(true)}>
          <svg className="lock-icon" width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M3 3h6v6H3zM3 15h6v6H3zM15 3h6v6h-6zM14 14h3v3h-3zM21 14v3m-7 4h3m4 0h.01" />
          </svg>
          {t("lock.quickReceive.button")}
        </DashButton>
      )}
      {open && <QuickReceiveSheet walletId={walletId} onClose={() => setOpen(false)} />}
    </>
  );
}

function QuickReceiveSheet({ walletId, onClose }: { walletId: string; onClose: () => void }) {
  const t = useT();
  const compact = useCompact();
  const b = useBackend();
  const address = useQuery({ queryKey: keys.receiveAddress(walletId), queryFn: () => b.currentReceiveAddress(walletId) });
  const uri = useQuery({
    queryKey: ["quickReceiveUri", walletId, address.data?.address ?? ""],
    queryFn: () => b.buildPaymentUri(address.data!.address, null, null, null, null),
    enabled: address.data !== undefined,
  });
  const qr = useQuery({ queryKey: ["quickReceiveQr", uri.data ?? ""], queryFn: () => b.qrMatrix(uri.data!), enabled: !!uri.data });
  const sharing = useRef(false);
  const share = (address: string) => {
    if (sharing.current) return;
    sharing.current = true;
    void device.share({ title: t("lock.quickReceive.title"), text: uri.data ?? address }).finally(() => (sharing.current = false));
  };
  return (
    <Sheet title={t("lock.quickReceive.title")} width="small" testId="quick-receive" onClose={onClose}>
      <div className="receive-qr">
        {qr.data ? <QrCode matrix={qr.data} size={220} label={t("lock.quickReceive.addressLabel")} testId="quick-receive-qr" /> : <QrPlaceholder size={220} label={t("lock.quickReceive.loadingQr")} testId="quick-receive-loading" showLabel />}
      </div>
      {address.data ? (
        <DetailRow label={t("lock.quickReceive.address")} testId="quick-receive-address">
          <CopyValue value={address.data.address} action={t("lock.quickReceive.copyAddress")} truncate={!compact && !device.info.mobile} line />
        </DetailRow>
      ) : address.isError ? (
        <p role="alert">{t("lock.quickReceive.failed")}</p>
      ) : (
        <p role="status">{t("lock.quickReceive.loadingAddress")}</p>
      )}
      {/* A phone's sheet closes by its × and a drag: no second close. Its Share passes on what the QR says, and only
          that, to the device's share sheet, one at a time; the wallet stays locked behind it. It is there from the
          sheet's first frame, so the address arriving moves nothing more than it does without it. */}
      {compact && device.info.capabilities.share && (
        <DashButton variant="tintedBlue" size="medium" className="quick-receive-share" data-testid="quick-receive-share" disabled={!address.data} onClick={() => address.data && share(address.data.address)}>
          {t("receive.share")}
        </DashButton>
      )}
      {!compact && (
        <div className="sheet-actions">
          <DashButton variant="filledWhiteBlue" size="large" onClick={onClose} data-testid="quick-receive-done">
            {t("lock.quickReceive.done")}
          </DashButton>
        </div>
      )}
    </Sheet>
  );
}

/** The full unlock from mixing only (UX-SPEC §4.4 `UnlockSheet`, U-02 D12). */
export function UnlockSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  const model = useLockModel(useBackend());
  const deviceLock = useDeviceProtected();
  const pin = isPinWallet(useDeviceUnlock());
  const method = useUnlockMethodName();
  return (
    <Sheet title={t("lock.title")} width="small" testId="unlock-sheet" onClose={onClose}>
      {!pin && <p className="sheet-text">{deviceLock ? t("lock.device.screenWith", { method }) : t("lock.prompt")}</p>}
      <PassphrasePrompt
        testId="unlock-sheet"
        error={model.message}
        busy={model.working}
        disabled={model.blocked}
        submitLabel={t("lock.unlock")}
        onSubmit={async (p) => {
          if (await model.unlock(p, false)) onClose();
        }}
      />
    </Sheet>
  );
}
