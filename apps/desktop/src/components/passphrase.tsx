// Passphrase inputs (QT-111, IOS-010, U-02 D12, D17, D18): the new passphrase twice with its
// strength meter, and the one-field prompt of the unlock sheet, Show Recovery Phrase and the
// onboarding unlock step. Each keeps the typed text only in its fields and clears them after
// every submit.

import { useContext, useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { passphraseStrength, STRENGTH_NAME, STRENGTHS, type Strength } from "../onboarding/passphrase";
import { useT } from "../i18n";
import { BIOMETRIC_CREDENTIAL, DEVICE_CREDENTIAL } from "../app/deviceUnlock";
import { biometricMethod, useDeviceProtected, useDeviceProtectedUnknown, useDeviceUnlock, usePinRecheck, usePinWaitUntil, useUnlockMethodName } from "../app/useDeviceUnlock";
import { isPinWallet, pinCredential, pinLengthOf } from "../app/pin";
import { device as host } from "../app/device";
import { CaptureGuard, ui } from "../app/ui";
import { DashButton } from "./basics";
import { SheetClose } from "./sheet";
import { PinPadView, useCountdown, usePinEntry, type PinBiometricKey } from "./PinPad";
import { useEmptied } from "../app/emptiedField";

/** Four bars and the strength's name. */
export function StrengthMeter({ strength }: { strength: Strength }) {
  const t = useT();
  const level = STRENGTHS.indexOf(strength);
  return (
    <div className="strength" data-strength={strength} data-testid="passphrase-strength">
      <span className="strength-bars" aria-hidden="true">
        {[1, 2, 3, 4].map((n) => (
          <span key={n} className={n <= level ? "strength-bar strength-bar-on" : "strength-bar"} />
        ))}
      </span>
      <span className="strength-name" aria-live="polite">
        {strength === "none" ? "" : t("components.passphrase.strength", { strength: STRENGTH_NAME[strength] })}
      </span>
    </div>
  );
}

/** The new passphrase and its confirmation, with the meter for the first. `onEdit` hears every
 * keystroke (to clear the last refusal); `onSubmit` gets both fields. */
export function NewPassphraseForm({
  testId,
  error,
  submitLabel,
  onEdit,
  onSubmit,
  children,
}: {
  testId: string;
  error: string | null;
  submitLabel: string;
  onEdit: () => void;
  onSubmit: (text: string, confirmation: string) => void | Promise<unknown>;
  children?: ReactNode;
}) {
  const t = useT();
  const id = useId();
  const [text, setText] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const newField = useEmptied<HTMLInputElement>(text);
  const repeatField = useEmptied<HTMLInputElement>(confirmation);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const [a, b] = [text, confirmation];
    setText("");
    setConfirmation("");
    void onSubmit(a, b);
  };
  return (
    <form className="secret-form" onSubmit={submit} data-testid={`${testId}-form`}>
      <CaptureGuard />
      <div className="form-field">
        <label htmlFor={`${id}-new`}>{t("components.passphrase.new")}</label>
        <input
          ref={newField}
          id={`${id}-new`}
          type="password"
          autoComplete="new-password"
          data-testid={`${testId}-new`}
          data-autofocus
          value={text}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `${id}-error` : undefined}
          onChange={(e) => {
            setText(e.target.value);
            onEdit();
          }}
        />
      </div>
      <StrengthMeter strength={passphraseStrength(text)} />
      <div className="form-field">
        <label htmlFor={`${id}-repeat`}>{t("components.passphrase.repeat")}</label>
        <input
          ref={repeatField}
          id={`${id}-repeat`}
          type="password"
          autoComplete="new-password"
          data-testid={`${testId}-repeat`}
          value={confirmation}
          aria-invalid={error ? true : undefined}
          onChange={(e) => {
            setConfirmation(e.target.value);
            onEdit();
          }}
        />
      </div>
      {error && (
        <p id={`${id}-error`} className="form-problem" role="alert" data-testid={`${testId}-error`}>
          {error}
        </p>
      )}
      {children}
      <DashButton type="submit" variant="filledBlue" size="large" fill data-testid={`${testId}-submit`}>
        {submitLabel}
      </DashButton>
    </form>
  );
}

/** What a credential prompt's submit says back: `false` refused (a PIN pad shakes), `true` taken. */
type CredentialSubmit = (credential: string) => void | boolean | Promise<unknown>;

/** The phone's biometric as the pad's key and the confirm button name it. */
export function useBiometricKey(onPress: () => void): PinBiometricKey {
  const t = useT();
  const method = biometricMethod();
  return { label: t(`lock.method.${method}`), kind: method === "faceId" || method === "face" ? "face" : "fingerprint", onPress };
}

/** The last attempt failed: the PIN is gone, and only the recovery phrase opens the wallet now. Where
 * the phone lost the key of the open wallet and its phrase was never backed up, a new PIN keeps it: set
 * over the sheet this is in, whose prompt then takes it. `closes`: that sheet goes, as it would have
 * changed what is lost. */
export function PinGone({ testId, closes = false }: { testId: string; closes?: boolean }) {
  const t = useT();
  const closeSheet = useContext(SheetClose);
  const newPinDue = useDeviceUnlock()?.newPinDue === true;
  return (
    <div className="secret-form" data-testid={`${testId}-form`} data-pin>
      <p className="form-problem" role="alert" data-testid={`${testId}-gone`}>
        {t(newPinDue ? "lock.pin.lostFirst" : "onboarding.failure.app.pin_destroyed")}
      </p>
      <DashButton
        variant="filledBlue"
        size="large"
        fill
        data-testid={`${testId}-${newPinDue ? "new-pin" : "restore"}`}
        onClick={() => {
          // The sheet it is in closes first: the next opens over the app, not over a dead prompt.
          // The new PIN's own sheet is under this one already where the phrase was asked from it.
          if (!newPinDue || closes || ui.get().dialog === "lostPin") closeSheet?.();
          ui.set(newPinDue ? { dialog: "lostPin" } : { forgotPassphrase: true });
        }}
      >
        {t(newPinDue ? "lock.pin.setNew" : "lock.device.restore")}
      </DashButton>
    </div>
  );
}

/** A change of what opens the wallet may or may not be in force (`vault.change_unclear`): what to keep stays
 * said until the sheet is closed, where a form would drop it at the next key. */
export function ChangeUnclear({ testId, text }: { testId: string; text: string }) {
  const t = useT();
  const closeSheet = useContext(SheetClose);
  const id = useId();
  return (
    <div className="secret-form" data-testid={`${testId}-unclear`}>
      <p className="sheet-text" role="alert" id={id}>
        {text}
      </p>
      <DashButton variant="filledBlue" size="large" fill data-testid={`${testId}-unclear-close`} data-result-action aria-describedby={id} onClick={() => closeSheet?.()}>
        {t("components.sheet.close")}
      </DashButton>
    </div>
  );
}

/** A PIN wallet's credential (briefs/pin-unlock.md): its biometric when it is on and `pinOnly` is
 * not set, with the pad once the prompt is cancelled or fails; else the pad. A wait is a countdown
 * and the pad stays put; the digits never leave the pad but as the credential marker. */
export function PinPrompt({
  testId,
  error,
  busy = false,
  disabled = false,
  pinOnly = false,
  biometricLabel,
  askAtOnce = false,
  onSubmit,
}: {
  testId: string;
  error: string | null;
  busy?: boolean;
  disabled?: boolean;
  /** The operation needs the PIN itself (the recovery phrase, wipe, keys, a new PIN or biometric). */
  pinOnly?: boolean;
  /** The biometric button's words ("Confirm with Face ID", "Send with Face ID"). */
  biometricLabel?: string;
  /** The tap that brought this prompt was the confirmation: the biometric asks at once, and its
   * cancel leaves the pad. */
  askAtOnce?: boolean;
  onSubmit: CredentialSubmit;
}) {
  const t = useT();
  const status = useDeviceUnlock();
  const bio = !pinOnly && status?.biometricUnlock === true && (host.info.capabilities.biometrics || status.biometrics);
  const [padShown, setPadShown] = useState(!bio);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => void (mounted.current = false);
  }, []);
  // The PIN's wait, and whether it is gone, are the phone's (`pinWaitSecs`, `keyLost`).
  const { rechecking, recheck } = usePinRecheck();
  const settle = () => void recheck();
  /** `true` when the prompt is gone (the credential was taken), checked once React has drawn. */
  const taken = async (result: unknown) => {
    if (typeof result === "boolean") return result;
    await new Promise((r) => window.setTimeout(r, 30));
    return !mounted.current;
  };
  const submitPin = async (pin: string) => {
    const result = await onSubmit(pinCredential(pin));
    settle();
    return taken(result);
  };
  const submitBiometric = async () => {
    if (busy || disabled) return;
    const result = await onSubmit(BIOMETRIC_CREDENTIAL);
    if (!(await taken(result)) && mounted.current) setPadShown(true);
  };
  const key = useBiometricKey(() => void submitBiometric());
  const asked = useRef(false);
  useEffect(() => {
    if (!askAtOnce || !bio || asked.current || busy || disabled) return;
    asked.current = true;
    void submitBiometric();
    // Once, when the prompt can first take it.
  }, [askAtOnce, bio, busy, disabled]);
  const countdown = useCountdown(usePinWaitUntil());
  const entry = usePinEntry({ length: pinLengthOf(status), onComplete: submitPin, disabled: disabled || busy || countdown !== null || rechecking, active: padShown });
  if (status?.keyLost || status?.newPinDue) return <PinGone testId={testId} />;
  if (!padShown)
    return (
      <div className="secret-form" data-testid={`${testId}-form`} data-pin>
        <p className="form-problem" role="alert" data-testid={`${testId}-error`}>
          {error}
        </p>
        <DashButton variant="filledBlue" size="large" fill disabled={busy || disabled} data-testid={`${testId}-biometric`} data-autofocus={!disabled || undefined} onClick={() => void submitBiometric()}>
          {busy ? t("components.passphrase.checking") : (biometricLabel ?? t("lock.device.confirmWith", { method: key.label }))}
        </DashButton>
      </div>
    );
  return (
    <div className="secret-form" data-testid={`${testId}-form`} data-pin>
      <PinPadView
        title={t("lock.pin.enter")}
        testId={`${testId}-pin`}
        entry={entry}
        disabled={disabled || busy || countdown !== null || rechecking}
        biometric={bio ? key : null}
        status={error}
        attemptsLeft={status?.pinAttemptsLeft}
        waitSecs={countdown}
        verifying
      />
    </div>
  );
}

/** One passphrase field and its submit button. `disabled`: no attempt is accepted now (a wait).
 * On a device-protected wallet (docs/design/MOBILE-UNLOCK.md) a button instead, which submits the
 * device marker: the engine then shows the phone's own prompt. On a PIN wallet, `PinPrompt`. */
export function PassphrasePrompt({
  testId,
  error,
  busy = false,
  disabled = false,
  pinOnly = false,
  submitLabel,
  askAtOnce = false,
  onSubmit,
}: {
  testId: string;
  error: string | null;
  busy?: boolean;
  disabled?: boolean;
  /** On a PIN wallet the operation needs the PIN itself, not the biometric. */
  pinOnly?: boolean;
  submitLabel: string;
  /** The tap that brought this prompt was the confirmation: a PIN wallet's biometric, or the
   * phone's lock, asks at once ([`PinPrompt`]). */
  askAtOnce?: boolean;
  onSubmit: CredentialSubmit;
}) {
  const t = useT();
  const id = useId();
  const [text, setText] = useState("");
  const emptied = useEmptied<HTMLInputElement>(text);
  const device = useDeviceProtected();
  const unknown = useDeviceProtectedUnknown();
  const unlock = useDeviceUnlock();
  const pin = isPinWallet(unlock);
  const newPinDue = unlock?.newPinDue === true;
  // What an attempt said of the lost key goes with it: the new PIN's pad does not say it again.
  const said = useRef<string | null>(null);
  if (newPinDue) said.current = error;
  else if (error !== said.current) said.current = null;
  const problem = said.current === null ? error : null;
  const [, answered] = useState(0);
  /** What the next attempt says shows, also in the same words. */
  const attempt: CredentialSubmit = async (credential) => {
    const result = await onSubmit(credential);
    if (said.current !== null) {
      said.current = null;
      answered((n) => n + 1);
    }
    return result;
  };
  const { recheck } = usePinRecheck();
  /** Asks the phone's lock; whether the phone still has the wallet's key is read again after it. */
  const submitDevice = async () => {
    await attempt(DEVICE_CREDENTIAL);
    void recheck();
  };
  const method = useUnlockMethodName();
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (busy || disabled || !text) return;
    const passphrase = text;
    setText("");
    void attempt(passphrase);
  };
  const asked = useRef(false);
  useEffect(() => {
    if (!askAtOnce || unknown || pin || newPinDue || !device || asked.current || busy || disabled) return;
    asked.current = true;
    void submitDevice();
    // Once, when the phone's lock is known to be this wallet's.
  }, [askAtOnce, unknown, pin, newPinDue, device, busy, disabled]);
  if (unknown) return <div className="secret-form" data-testid={`${testId}-form`} aria-busy="true" />;
  if (pin) return <PinPrompt testId={testId} error={problem} busy={busy} disabled={disabled} pinOnly={pinOnly} askAtOnce={askAtOnce} onSubmit={attempt} />;
  if (newPinDue) return <PinGone testId={testId} />;
  if (device)
    return (
      <div className="secret-form" data-testid={`${testId}-form`} data-device-lock>
        <p id={`${id}-error`} className="form-problem" role="alert" data-testid={`${testId}-error`}>
          {problem}
        </p>
        <DashButton
          variant="filledBlue"
          size="large"
          fill
          disabled={busy || disabled}
          data-testid={`${testId}-device`}
          data-autofocus={!disabled || undefined}
          onClick={() => void submitDevice()}
        >
          {busy ? t("components.passphrase.checking") : t("lock.device.confirmWith", { method })}
        </DashButton>
      </div>
    );
  return (
    <form className="secret-form" onSubmit={submit} data-testid={`${testId}-form`}>
      <CaptureGuard />
      <div className="form-field">
        <label htmlFor={id}>{t("components.passphrase.passphrase")}</label>
        <input
          ref={emptied}
          id={id}
          type="password"
          autoComplete="current-password"
          data-testid={`${testId}-field`}
          // A disabled field cannot take focus: the sheet's first enabled control does. A phone's field
          // waits for a tap (iOS takes no keys into a field a script focused).
          data-autofocus={(!disabled && !host.info.mobile) || undefined}
          value={text}
          disabled={disabled}
          aria-invalid={problem ? true : undefined}
          aria-describedby={problem ? `${id}-error` : undefined}
          onChange={(e) => setText(e.target.value)}
        />
      </div>
      <p id={`${id}-error`} className="form-problem" role="alert" data-testid={`${testId}-error`}>
        {problem}
      </p>
      <DashButton
        type="submit"
        variant="filledBlue"
        size="large"
        fill
        disabled={busy || disabled || !text}
        data-testid={`${testId}-submit`}
      >
        {busy ? t("components.passphrase.checking") : submitLabel}
      </DashButton>
    </form>
  );
}

/** A device-protected wallet's stand-in for the passphrase field (docs/design/MOBILE-UNLOCK.md):
 * one line naming the phone's prompt that the confirming button raises. */
export function DeviceConfirmNote({ testId }: { testId: string }) {
  const t = useT();
  const method = useUnlockMethodName();
  return (
    <p className="form-hint device-confirm-note" data-testid={testId}>
      {t("lock.device.confirmNote", { method })}
    </p>
  );
}
