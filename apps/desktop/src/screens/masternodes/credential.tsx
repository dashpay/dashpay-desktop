// The vote and create sheets' passphrase (D12, D14): Pay's confirm-sheet rules (U-03 D3–D4) for
// a governance or spend grant. The prompt follows the lock and "Require authentication for every
// payment" (a failed read counts as on); a vote always asks on an encrypted vault, as the signing
// window covers payments only; a vault that asks anyway shows the field; a wrong passphrase says
// so and holds the button for the vault's wait. A PIN wallet's PIN is the confirmation's own step: the
// sheet's primary opens it, its pad takes the sheet's place, and the last digit authorises.

import { useLiveError, type LiveError } from "../../app/useLiveError";
import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { hasCode, isAppError } from "../../api/backend";
import type { AuthGrant, CredentialSpec, DeviceUnlockStatus, GrantPurposeSpec, LockStatus } from "../../api/generated/types";
import { keys, useBackend, useLockStatus, usePaymentAuthentication, useQuickUnlockPolicy } from "../../api/queries";
import { BIOMETRIC_CREDENTIAL, DEVICE_CREDENTIAL } from "../../app/deviceUnlock";
import { device as host } from "../../app/device";
import { isPinCredential, isPinWallet, pinCredential, pinLengthOf, type PinLength } from "../../app/pin";
import { useCompact } from "../../app/layout";
import { deviceUnlockKey, saysKeyLost, useDeviceProtection, useDeviceUnlockQuery, usePinRecheck, usePinWaitUntil } from "../../app/useDeviceUnlock";
import { useT } from "../../i18n";
import { authRefusal, credentialPrompt, foundKeyLost } from "../pay/model";
import { failureText } from "../../onboarding/model";
import { DeviceConfirmNote, PinGone, useBiometricKey } from "../../components/passphrase";
import { PinnedFoot } from "../../components/pinnedFoot";
import { PinPadView, PinStatus, usePinEntry } from "../../components/PinPad";
import { monotonicMs } from "../../app/monotonic";
import { useArmed } from "../../components/arm";
import { DashButton } from "../../components/basics";
import { lineForGrant, NO_PLACE, NO_STEP_LINE, PinStepLine, reviewAtAction, SheetStep, sheetPlace, stepInPlace, type SheetPlace, type StepLine } from "../../components/sheet";
import { NO_SUMMARY, PinStepSummary, reviewHolds, summaryText, useNoteUnnamed, useReviewHeld, type StepSummary } from "../../components/stepSummary";
import { useBackHandler } from "../../app/navigation";
import { CaptureGuard } from "../../app/ui";
import { useEmptied } from "../../app/emptiedField";

/** What the PIN step answers `authorize` with. `verdict(false)`: the PIN was refused (the dots shake). */
export type StepAnswer = { kind: "pin"; marker: string; verdict: (ok: boolean) => void } | { kind: "biometric" } | null;

export interface Credential {
  /** The policy and the vault's wait are read: the confirming button may act. */
  ready: boolean;
  prompt: "passphrase" | "none";
  /** The wallet is device-protected: the phone's prompt stands for the passphrase, no field. */
  device: boolean;
  /** A PIN wallet (briefs/pin-unlock.md): its biometric confirms first where the purpose allows it;
   * the PIN is asked in the PIN step, which the confirming press opens. */
  pin: boolean;
  pinBiometric: boolean;
  /** The PIN step is open: `authorize` waits on its pad. */
  stepOpen: boolean;
  /** The step's last answer is being checked: nothing on the step takes a press. */
  answering: boolean;
  /** The step's answer: the PIN's marker with the call that reports how it went, the biometric, or
   * `null` (Back, or the step gone). */
  answerStep: (answer: StepAnswer) => void;
  /** The last attempt took the PIN: only the recovery phrase opens the wallet now. */
  pinGone: boolean;
  /** A refused PIN's status is being read again: the pad waits for it. */
  rechecking: boolean;
  passphrase: string;
  setPassphrase: (p: string) => void;
  error: string | null;
  setError: (e: LiveError) => void;
  waitSecs: number;
  /** The PIN's attempts left from the first wrong one, before the last one destroys it (the phone's). */
  attemptsLeft: number | null;
  /** Digits the wallet's PIN has. */
  pinLength: PinLength;
  /** A grant for `purpose`, or `null` after a refusal it showed (the field asks again) or Back from
   * the PIN step. Throws what is not the vault's credential refusal. A call made while an earlier one
   * runs never settles (one press, one grant). */
  authorize: (purpose: GrantPurposeSpec) => Promise<AuthGrant | null>;
  /** `authorize` for several grants from one credential check (one PIN, one passphrase), in the
   * order of `purposes`: all of them, or `null`. */
  authorizeSet: (purposes: readonly GrantPurposeSpec[]) => Promise<AuthGrant[] | null>;
  /** A `CredentialField` that can draw the PIN step: the first one mounted draws it. */
  claimStep: (field: StepField) => () => void;
  ownsStep: (field: StepField) => boolean;
  /** The sheet as the running `authorize` was called, read by the field that draws the step. */
  stepBefore: () => BeforeStep;
  /** The step that shows says whether its sheet still says what it named; a grant issued once it no
   * longer does is revoked, never returned (as a money sheet's is): the user is back on the sheet. */
  holdStep: (holds: (() => boolean) | null) => void;
}

/** What the sheet was as the grant was asked for, read before the step is drawn into it: its height
 * (the step keeps it), its title, its total as it read at the press (`lineAsPressed`), what it said
 * it approves (`summary`), and what it must keep saying while the step shows (`held`). */
export type BeforeStep = { place: SheetPlace; line: StepLine; title: string; summary: StepSummary; held: { summary: StepSummary; total: string; mark?: HTMLElement | null } };
const NOTHING_BEFORE: BeforeStep = { place: NO_PLACE, line: NO_STEP_LINE, title: "", summary: NO_SUMMARY, held: { summary: NO_SUMMARY, total: "" } };
/** A field that can draw the step, and reads its sheet as the grant is asked for. */
export type StepField = { read: () => BeforeStep };

const authorizationMethod = (status: DeviceUnlockStatus | null | undefined) =>
  isPinWallet(status) ? "pin" : status?.protected === true ? "device" : "passphrase";

/** `windowAmount`: what the grant would charge the signing window, in duffs, or `null` for a grant
 * the window never issues (a vote or a masternode operation), which always asks on an encrypted vault. `active` false (a held
 * sheet that can sign nothing): no lock or policy read, and never ready. */
export function useCredential(walletId: string, ask: string, windowAmount: number | bigint | null, active = true): Credential {
  const b = useBackend();
  const client = useQueryClient();
  // A phone that has not said yet whether the wallet is device-protected draws no field.
  const { isProtected: device, pending: devicePending } = useDeviceProtection(active);
  // The status as last read: a change of its query's key (the lock, the wallets with secrets) starts
  // that query empty, and a moment without a read is not "no PIN wallet" (a step being typed in stays).
  const unlock = useDeviceUnlockQuery(active);
  const lastStatus = useRef<DeviceUnlockStatus | null | undefined>(undefined);
  if (unlock.data !== undefined) lastStatus.current = unlock.data;
  const status = lastStatus.current ?? null;
  const method = authorizationMethod(status);
  const pin = method === "pin";
  // A grant the window never issues (a vote, a masternode operation) takes the PIN itself (tools/grant.ts PIN_ONLY).
  const pinBiometric = windowAmount !== null && pin && status?.biometricUnlock === true && (host.info.capabilities.biometrics || status.biometrics);
  const [padAsked, setPadAsked] = useState(false);
  const [pinLost, setPinLost] = useState(false);
  // A new PIN is due on a wallet the phone's lock opened too: nothing is asked before it is set.
  const newPinDue = status?.newPinDue === true;
  const pinGone = newPinDue || (pin && (pinLost || status?.keyLost === true));
  // A PIN's wait is the phone's (`pinWaitSecs`): the pad counts it down before the next try.
  const pinWaitUntil = usePinWaitUntil(active);
  const { rechecking, recheck } = usePinRecheck();
  const lock = useLockStatus(active);
  const policy = usePaymentAuthentication(active);
  const quick = useQuickUnlockPolicy(active && policy.data === false);
  const [askAnyway, setAskAnyway] = useState(false);
  const [draft, setDraft] = useState({ method, passphrase: "", revision: 0 });
  const input = draft.method === method ? draft : { method, passphrase: "", revision: draft.revision + 1 };
  // React retries this render before committing the method and its empty draft together.
  if (input !== draft) setDraft(input);
  const { passphrase, revision } = input;
  const setPassphrase = useCallback((value: string) => {
    setDraft((current) =>
      current.method === "passphrase" && current.passphrase !== value
        ? { ...current, passphrase: value, revision: current.revision + 1 }
        : current,
    );
  }, []);
  const committedRevision = useRef<number | null>(null);
  useLayoutEffect(() => {
    committedRevision.current = active ? revision : null;
    return () => void (committedRevision.current = null);
  }, [active, revision]);
  const [error, setError] = useLiveError();
  const [retryAt, setRetryAt] = useState<number | null>(null);
  const [waitKnown, setWaitKnown] = useState(false);
  const [, tick] = useState(0);
  // The PIN step: `authorize` waits on `pending` while it is open.
  const [stepOpen, setStepOpen] = useState(false);
  const [answering, setAnswering] = useState(false);
  const pending = useRef<((answer: StepAnswer) => void) | null>(null);
  // The step was left (the sheet held or gone) while an answer was checked: its grant goes unused.
  const left = useRef(false);
  const answerStep = useCallback((answer: StepAnswer) => {
    const resolve = pending.current;
    pending.current = null;
    if (answer === null) {
      left.current = true;
      setStepOpen(false);
    } else if (resolve) setAnswering(true);
    // A PIN the step took when nothing waits for it: the pad lets it go.
    else if (answer.kind === "pin") answer.verdict(true);
    resolve?.(answer);
  }, []);
  const fields = useRef<StepField[]>([]);
  const before = useRef<BeforeStep>(NOTHING_BEFORE);
  const stepBefore = useCallback(() => before.current, []);
  const stepHolds = useRef<(() => boolean) | null>(null);
  const holdStep = useCallback((holds: (() => boolean) | null) => void (stepHolds.current = holds), []);

  // One `authorize` at a time: a second press before the first one's answer does nothing.
  const running = useRef(false);
  const claimStep = useCallback((field: StepField) => {
    fields.current = [...fields.current, field];
    return () => {
      fields.current = fields.current.filter((f) => f !== field);
    };
  }, []);
  const ownsStep = useCallback((field: StepField) => fields.current[0] === field, []);
  // Gone with the sheet: a press waiting on the step ends as Back would end it.
  useEffect(() => () => answerStep(null), [answerStep]);
  // No longer a PIN wallet (a refusal said the wallet unlocks with the phone's lock, and its status read
  // so): a press waiting on the step ends with nothing, and no PIN is asked again. Only a status that
  // was read says so.
  // Nor while a new PIN is due: the step's pad takes the one that is gone.
  useEffect(() => {
    if (newPinDue || (lastStatus.current !== undefined && !pin)) answerStep(null);
  }, [newPinDue, pin, answerStep]);
  useEffect(() => {
    if (retryAt === null) return;
    const t = window.setInterval(() => (monotonicMs() >= retryAt ? setRetryAt(null) : tick((n) => n + 1)), 250);
    return () => window.clearInterval(t);
  }, [retryAt]);
  // A wait left by earlier attempts holds the button from the start (Pay's rule).
  useEffect(() => {
    if (!active) {
      // Held again: what was typed, refused or waited on goes, and the wait is read afresh on return.
      setWaitKnown(false);
      setPassphrase("");
      setError(null);
      setRetryAt(null);
      setAskAnyway(false);
      setPadAsked(false);
      answerStep(null);
      return;
    }
    let live = true;
    b.lockStatus().then(
      ({ retryAfterSecs: secs }) => {
        if (!live) return;
        if (secs) setRetryAt((at) => at ?? monotonicMs() + secs * 1000);
        setWaitKnown(true);
      },
      () => live && setWaitKnown(true),
    );
    return () => {
      live = false;
    };
  }, [b, active, answerStep, setPassphrase]);
  const windowNeeded = policy.data === false;
  const cover =
    quick.isSuccess && windowAmount !== null
      ? { open: quick.data.signingWindowOpen, limitDuffs: quick.data.signingWindowRemainingDuffs ?? 0, amount: windowAmount }
      : null;
  const prompt = askAnyway ? "passphrase" : credentialPrompt(lock.data, policy.isSuccess ? policy.data : undefined, windowNeeded ? cover : null);
  const reportedWait = useRef(false);
  useEffect(() => {
    if (pin && active && pinWaitUntil !== null) {
      reportedWait.current = true;
      setRetryAt(pinWaitUntil);
    } else if (reportedWait.current) {
      reportedWait.current = false;
      setRetryAt(null);
    }
  }, [pin, active, pinWaitUntil]);
  const waitSecs = retryAt === null ? 0 : Math.max(1, Math.ceil((retryAt - monotonicMs()) / 1000));

  /** The PIN step's next answer; `null` at once when no field can draw the step. */
  /** The method as last read: the cache now, or where its key has no read yet, the last read status. */
  const cachedMethod = () => {
    const now = client.getQueryData<DeviceUnlockStatus | null>(deviceUnlockKey(client.getQueryData<LockStatus>(keys.lockStatus)));
    return authorizationMethod(now === undefined ? lastStatus.current : now);
  };

  const askStep = () =>
    new Promise<StepAnswer>((resolve) => {
      if (fields.current.length === 0) return resolve(null);
      pending.current?.(null);
      pending.current = resolve;
      setAnswering(false);
      setStepOpen(true);
    });

  /** One grant by `authorize`, several by `authorizeSet`: one credential check either way. */
  const issue = async (purposes: readonly GrantPurposeSpec[], credential: CredentialSpec): Promise<AuthGrant[]> =>
    purposes.length === 1 ? [await b.authorize(purposes[0], walletId, credential)] : b.authorizeSet([...purposes], walletId, credential);
  const revokeAll = (grants: readonly AuthGrant[]) => grants.forEach((grant) => void b.revokeGrant(grant.id).catch(() => null));

  const authorizeWithPin = async (purposes: readonly GrantPurposeSpec[]): Promise<AuthGrant[] | null> => {
    // The sheet as it is asked for: the step shows this total whatever the hidden sheet shows later.
    const read = fields.current[0]?.read();
    before.current = read ? { ...read, line: lineForGrant(read.line, purposes) } : NOTHING_BEFORE;
    left.current = false;
    try {
      return await authorizeWithPinOnce(purposes);
    } finally {
      setAnswering(false);
    }
  };

  /** Nothing was authorised: the sheet stays, and its credential says what opens the wallet now. */
  const keyIsLost = async (e: unknown) => {
    const now = await recheck();
    setAskAnyway(true);
    if (!saysKeyLost(now)) setError(failureText(e));
    return null;
  };

  const authorizeWithPinOnce = async (purposes: readonly GrantPurposeSpec[]): Promise<AuthGrant[] | null> => {
    setError(null);
    let asking = prompt === "passphrase";
    // The biometric first where the purpose takes it and the pad was not asked for; else the step.
    let secret: string | null = !asking ? "" : padAsked || !pinBiometric ? null : BIOMETRIC_CREDENTIAL;
    let verdict: ((ok: boolean) => void) | null = null;
    for (;;) {
      if (secret === null) {
        const answer = await askStep();
        if (answer === null) {
          // Back: the choice again, without a refusal it no longer stands under.
          setError(null);
          return null;
        }
        if (answer.kind === "biometric") {
          secret = BIOMETRIC_CREDENTIAL;
          verdict = null;
        } else {
          secret = answer.marker;
          verdict = answer.verdict;
        }
      }
      // The method changed while the step was up: nothing is sent under it.
      if (cachedMethod() !== "pin") {
        verdict?.(true);
        left.current = true;
        setStepOpen(false);
        return null;
      }
      const credential: CredentialSpec = asking ? { kind: "passphrase", passphrase: secret } : { kind: "unencrypted" };
      const typed = isPinCredential(secret);
      secret = null;
      try {
        const grants = await issue(purposes, credential);
        verdict?.(true);
        // The sheet said something else while the answer was checked: nothing is sent under it.
        if (stepHolds.current && !stepHolds.current()) left.current = true;
        setStepOpen(false);
        if (left.current) {
          revokeAll(grants);
          return null;
        }
        return grants;
      } catch (e) {
        const refusal = isAppError(e) ? authRefusal(e) : { kind: "other" as const };
        if (foundKeyLost(e)) {
          verdict?.(true);
          setStepOpen(false);
          return keyIsLost(e);
        }
        if (hasCode(e, "app.pin_destroyed")) {
          verdict?.(true);
          setStepOpen(false);
          setPinLost(true);
          void recheck();
          return null;
        }
        if (refusal.kind === "other") {
          verdict?.(true);
          setStepOpen(false);
          throw e;
        }
        // A cancelled or failed biometric, a wrong PIN, or a vault that asks anyway: the step's pad
        // takes it from here. A wrong PIN may have started a wait: the phone's `pinWaitSecs`, read again.
        void recheck();
        asking = true;
        setAskAnyway(true);
        setPadAsked(true);
        setError(refusal.kind === "wrongPassphrase" && typed ? refusal.text || null : null);
        if (refusal.kind === "wrongPassphrase" && refusal.waitSecs > 0) {
          reportedWait.current = false;
          setRetryAt(monotonicMs() + refusal.waitSecs * 1000);
        }
        verdict?.(!typed);
        verdict = null;
        // Left while it was checked: no step again on a sheet that is held or gone.
        if (left.current) return null;
      }
    }
  };

  const authorizeSet = (purposes: readonly GrantPurposeSpec[]): Promise<AuthGrant[] | null> => {
    // A second press while the first one runs does nothing: its call never settles, so it neither
    // authorises nor ends the first press's hold on its sheet.
    if (running.current) return new Promise<never>(() => undefined);
    // A press can wait for a fresh transaction preview while the authorization method changes.
    if (purposes.length === 0 || committedRevision.current !== revision || cachedMethod() !== method) return Promise.resolve(null);
    return authorizeOnce(purposes);
  };
  const authorize = async (purpose: GrantPurposeSpec): Promise<AuthGrant | null> => (await authorizeSet([purpose]))?.[0] ?? null;

  const authorizeOnce = async (purposes: readonly GrantPurposeSpec[]): Promise<AuthGrant[] | null> => {
    running.current = true;
    try {
      return await (pin ? authorizeWithPin(purposes) : authorizeWithPassphrase(purposes));
    } finally {
      running.current = false;
    }
  };

  const authorizeWithPassphrase = async (purposes: readonly GrantPurposeSpec[]): Promise<AuthGrant[] | null> => {
    if (prompt === "passphrase" && !device && passphrase === "") {
      setError(ask);
      return null;
    }
    const secret = device ? DEVICE_CREDENTIAL : passphrase;
    const credential: CredentialSpec = prompt === "passphrase" ? { kind: "passphrase", passphrase: secret } : { kind: "unencrypted" };
    setPassphrase("");
    setError(null);
    try {
      return await issue(purposes, credential);
    } catch (e) {
      // The wallet unlocks with the phone's lock after all: the status is read again.
      if (hasCode(e, "app.device_unlock_required")) void recheck();
      if (foundKeyLost(e)) return keyIsLost(e);
      const refusal = isAppError(e) ? authRefusal(e) : { kind: "other" as const };
      if (refusal.kind === "needsPassphrase") {
        setAskAnyway(true);
        setError(device ? null : ask);
        return null;
      }
      if (refusal.kind === "wrongPassphrase") {
        setError(refusal.text);
        if (refusal.waitSecs > 0) setRetryAt(monotonicMs() + refusal.waitSecs * 1000);
        return null;
      }
      throw e;
    }
  };

  return {
    ready: active && !devicePending && !(pinGone && (pin || prompt === "passphrase")) && !policy.isPending && (!windowNeeded || quick.isSuccess || quick.isError) && waitKnown && retryAt === null,
    prompt,
    device,
    pin,
    pinBiometric,
    stepOpen,
    answering,
    answerStep,
    pinGone,
    rechecking,
    passphrase,
    setPassphrase,
    error,
    setError,
    waitSecs,
    attemptsLeft: status?.pinAttemptsLeft ?? null,
    pinLength: pinLengthOf(status),
    authorize,
    authorizeSet,
    claimStep,
    ownsStep,
    stepBefore,
    holdStep,
  };
}

/** The PIN step: the sheet's body and actions give way to the pad, which the press that opened it
 * cannot also press (it arms first). The last digit authorises; Back, system back and Escape return
 * to the sheet, dropping what was typed. Closing the sheet is allowed while no PIN is being checked. */
function PinStep({ c, testId, before }: { c: Credential; testId: string; before: BeforeStep }) {
  const { place } = before;
  useNoteUnnamed(before.summary, `masternode@${testId}`, true);
  // A step that names nothing is drawn in the sheet's body, under its review, which stays on screen.
  const named = before.summary.head !== "";
  const t = useT();
  const armed = useArmed();
  const step = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const disabled = !armed || c.waitSecs > 0 || c.rechecking || c.answering;
  const entry = usePinEntry({
    length: c.pinLength,
    disabled,
    onComplete: (pin) => new Promise<boolean>((verdict) => c.answerStep({ kind: "pin", marker: pinCredential(pin), verdict })),
  });
  const key = useBiometricKey(() => !c.answering && c.answerStep({ kind: "biometric" }));
  // While an answer is checked the step holds: no Back, no close, no second answer.
  const holding = entry.busy || c.answering;
  const back = () => {
    if (holding) return;
    c.answerStep(null);
    requestAnimationFrame(() => {
      if (opener.current?.isConnected) opener.current.focus();
    });
  };
  useBackHandler(true, back);
  // What the step says is what the sheet said at the press: a sheet that says something else
  // meanwhile takes the step's place back.
  const [panel, setPanel] = useState<HTMLElement | null>(null);
  useReviewHeld(named ? panel : null, panel ? before.held : null, back, holding);
  const { holdStep } = c;
  useEffect(() => {
    if (!named || !panel) return;
    holdStep(() => reviewHolds(panel, before.held));
    return () => holdStep(null);
  }, [holdStep, named, panel, before.held]);
  const sheetStep = useContext(SheetStep);
  useEffect(() => {
    sheetStep?.(!holding);
  }, [sheetStep, holding]);
  useEffect(() => () => sheetStep?.(false), [sheetStep]);
  // Leaving the step (the sheet closed, the field gone) ends a press still waiting on it; StrictMode's
  // extra unmount and mount in development is not leaving.
  const live = useRef(false);
  const { answerStep } = c;
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      queueMicrotask(() => !live.current && answerStep(null));
    };
  }, [answerStep]);
  useLayoutEffect(() => {
    const panel = step.current?.closest<HTMLElement>(".sheet");
    setPanel(panel ?? null);
    const active = document.activeElement;
    opener.current = active instanceof HTMLElement && panel?.contains(active) ? active : null;
    step.current?.focus({ preventScroll: true });
  }, []);
  // On a phone the step takes the sheet's place, which keeps at least the height it had (the step
  // never pulls its top edge down) and Back finds the choice scrolled where it was. In a window it is
  // drawn under the choice, as main's pad was, brought into view whole. Either way it is the same
  // step when the layout changes: what was typed stays.
  const compact = useCompact();
  useLayoutEffect(() => {
    const panel = step.current?.closest<HTMLElement>(".sheet");
    if (!compact) {
      // Again in the next frame: from a phone, after the undo of its place has scrolled the choice back.
      const show = () => step.current?.scrollIntoView({ block: "nearest" });
      show();
      const frame = requestAnimationFrame(show);
      return () => cancelAnimationFrame(frame);
    }
    return panel && named ? stepInPlace(panel, "pinStep", true, place) : undefined;
  }, [compact, named, place]);
  return (
    <div
      ref={step}
      className="cred-step"
      data-testid={`${testId}-pin-step`}
      role="group"
      tabIndex={-1}
      aria-label={[before.title, summaryText(before.summary), before.line.text].filter(Boolean).join(", ") || t("lock.pin.enter")}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.stopPropagation();
        back();
      }}
    >
      <PinStepSummary summary={before.summary} testId={`${testId}-pin-summary`} />
      <PinStepLine line={before.line} testId={`${testId}-pin-line`} />
      <div className="cred-step-pad">
        <PinPadView
          title={t("lock.pin.enter")}
          testId={`${testId}-pin`}
          entry={entry}
          disabled={disabled}
          biometric={c.pinBiometric ? key : null}
          status={c.error}
          attemptsLeft={c.attemptsLeft}
          waitSecs={c.waitSecs > 0 ? c.waitSecs : null}
          verifying
        />
      </div>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid={`${testId}-pin-back`} disabled={holding} onClick={back}>
          {t("shell.mobile.back")}
        </DashButton>
      </div>
    </div>
  );
}

/** Whether the credential is a passphrase typed into the sheet. */
export const typesPassphrase = (c: Credential) => c.prompt === "passphrase" && !c.device && !c.pin;

/** The end of a masternode sheet, from its `CredentialField` to its actions: in view in a window of any height
 * (`PinnedFoot`). Only with a passphrase to type: without that stop, the action would stand ready beside a review whose
 * warnings are still scrolled away. `asks`: the sheet draws its `CredentialField` now. */
export function CredentialFoot({ c, asks = true, children }: { c: Credential; asks?: boolean; children: ReactNode }) {
  return (
    <PinnedFoot opens="top" wanted={asks && typesPassphrase(c)}>
      {children}
    </PinnedFoot>
  );
}

/** The passphrase field (when asked), the refusal and the wait. On a PIN wallet the sheet shows the
 * refusal, a wait and a lost PIN here; the pad itself is the PIN step, drawn in the sheet's credential
 * place over its body while `authorize` waits on it. */
export function CredentialField({ c, busy, testId, className }: { c: Credential; busy: boolean; testId: string; className?: string }) {
  const t = useT();
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const emptied = useEmptied(c.passphrase, field);
  const anchor = useRef<HTMLDivElement>(null);
  // Read as `authorize` is called, before the step is drawn into the sheet.
  const [self] = useState<StepField>(() => ({
    // The sheet as the action that asked found it (a press of its Vote, Pay, Register, Sign), never
    // a later tap: what it approves, its total and its place.
    read: () => {
      const sheet = anchor.current?.closest<HTMLElement>(".sheet") ?? null;
      const review = reviewAtAction(sheet);
      return {
        place: review?.place ?? sheetPlace(sheet),
        line: review?.line ?? NO_STEP_LINE,
        title: sheet?.querySelector(".sheet-title")?.textContent?.trim() ?? "",
        summary: review?.summary ?? NO_SUMMARY,
        held: { summary: review?.summary ?? NO_SUMMARY, total: review?.line.text ?? "", mark: review?.mark ?? null },
      };
    },
  }));
  const { claimStep } = c;
  useLayoutEffect(() => claimStep(self), [claimStep, self]);
  // Where the step draws: the sheet's credential place (`null`: here); unknown until the step opens.
  const [slot, setSlot] = useState<HTMLElement | null | undefined>(undefined);
  useLayoutEffect(() => {
    setSlot(c.stepOpen ? (anchor.current?.closest(".sheet-body")?.querySelector<HTMLElement>(":scope > .sheet-credential") ?? null) : undefined);
  }, [c.stepOpen]);
  const hasError = !!c.error;
  useEffect(() => {
    if (!busy && hasError) field.current?.focus();
  }, [busy, hasError]);
  if (c.pin) {
    const step = c.stepOpen && slot !== undefined && c.ownsStep(self) ? <PinStep c={c} testId={testId} before={c.stepBefore()} /> : null;
    // Only a step that names what it approves takes the sheet's place; else it stays here, in the body.
    const place = c.stepBefore().summary.head ? slot : null;
    return (
      <div ref={anchor} className={className ? `mg-credential ${className}` : "mg-credential"} data-pin>
        {c.pinGone ? (
          <PinGone testId={`${testId}-pin`} />
        ) : (
          <>
            <p className="form-problem" role="alert" data-testid={`${testId}-error`}>
              {c.stepOpen ? null : c.error}
            </p>
            {c.waitSecs > 0 && !c.stepOpen && <PinStatus testId={`${testId}-wait`} attemptsLeft={c.attemptsLeft} waitSecs={c.waitSecs} />}
          </>
        )}
        {step && (place ? createPortal(step, place) : step)}
      </div>
    );
  }
  return (
    <div className={className ? `mg-credential ${className}` : "mg-credential"}>
      {c.prompt === "passphrase" && c.device && (c.pinGone ? <PinGone testId={`${testId}-pin`} /> : <DeviceConfirmNote testId={`${testId}-device`} />)}
      {c.prompt === "passphrase" && !c.device && (
        <div className="form-field">
          <CaptureGuard />
          <label htmlFor={id}>{t("masternodes.governance.credential.passphrase")}</label>
          <input
            ref={emptied}
            id={id}
            type="password"
            data-testid={`${testId}-passphrase`}
            autoComplete="current-password"
            value={c.passphrase}
            aria-invalid={!!c.error}
            aria-describedby={[c.error && `${id}-error`, c.waitSecs > 0 && `${id}-wait`].filter(Boolean).join(" ") || undefined}
            disabled={busy}
            onChange={(e) => c.setPassphrase(e.target.value)}
          />
        </div>
      )}
      <p id={`${id}-error`} className="form-problem" role="alert" data-testid={`${testId}-error`}>
        {c.error}
      </p>
      {c.waitSecs > 0 && (
        <p id={`${id}-wait`} className="form-problem" data-testid={`${testId}-wait`}>
          {t(c.error ? "masternodes.governance.credential.waitAfterError" : "masternodes.governance.credential.wait", { secs: String(c.waitSecs) })}
        </p>
      )}
    </div>
  );
}
