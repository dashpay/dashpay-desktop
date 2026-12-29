// Settings ▸ Security on a phone (briefs/pin-unlock.md): Change PIN (the current PIN, never the
// biometric, then the new one twice, of either length, or a passphrase), and under Advanced the moves
// between a PIN and a passphrase, and from a wallet the phone's lock protects to a PIN. The current
// credential is checked first (a `changeCredential` grant, revoked at once) under the vault's lockout,
// then kept in a ref until the new one is set, and dropped with the sheet.

import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { hasCode } from "../../api/backend";
import { useBackend } from "../../api/queries";
import { DEVICE_CREDENTIAL, pinOf } from "../../app/deviceUnlock";
import { isPinCredential, PIN_LENGTH, pinCredential, pinLengthOf, type PinLength } from "../../app/pin";
import { device } from "../../app/device";
import { credentialChanged, useDeviceUnlock, usePinRecheck, usePinWaitUntil } from "../../app/useDeviceUnlock";
import { ChangeUnclear, NewPassphraseForm, PassphrasePrompt, PinGone } from "../../components/passphrase";
import { PinChoices } from "../../components/PinChoices";
import { PinAsked, PinPadView, useCountdown, usePinEntry } from "../../components/PinPad";
import { Sheet } from "../../components/sheet";
import { useT } from "../../i18n";
import { LockModel } from "../../onboarding/lock";
import { failureText, useModel } from "../../onboarding/model";
import { passphraseProblem } from "../../onboarding/passphrase";
import { useLockTimer } from "../LockScreen";

export type PinChange = "change" | "toPassphrase" | "fromPassphrase" | "fromDevice";

type Step = "currentPin" | "currentPassphrase" | "newPin" | "confirmPin" | "newPassphrase" | "unclear";

const FIRST: Record<PinChange, Step> = { change: "currentPin", toPassphrase: "currentPin", fromPassphrase: "currentPassphrase", fromDevice: "newPin" };

/** `onClose` hears what the wallet opens with now, or `null` when nothing changed. */
export function PinChangeSheet({ mode, onClose }: { mode: PinChange; onClose: (set: "pin" | "passphrase" | null) => void }) {
  const t = useT();
  const b = useBackend();
  const queryClient = useQueryClient();
  const [lock] = useState(() => new LockModel(b));
  useModel(lock);
  useLockTimer(lock);
  useEffect(() => void lock.load(), [lock]);
  const unlock = useDeviceUnlock();
  const gone = unlock?.keyLost === true || lock.disabled;
  // The old credential no longer changes anything, at any step: the lost key's own sheet sets the new PIN.
  const lost = unlock?.newPinDue === true;
  // The PIN's wait as the phone reports it, before this sheet's first attempt.
  const pinWaitUntil = usePinWaitUntil();
  const { rechecking, recheck } = usePinRecheck();
  const reportedWait = mode !== "fromPassphrase" && mode !== "fromDevice" ? pinWaitUntil : null;
  const wait = useCountdown(lock.retryAt ?? reportedWait);
  const [step, setStep] = useState<Step>(FIRST[mode]);
  const waiting = step === "currentPin" && wait !== null;
  const [problem, setProblem] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  /** The checked current credential, and the new PIN's first entry: refs, dropped with the sheet. */
  const old = useRef<string | null>(mode === "fromDevice" ? DEVICE_CREDENTIAL : null);
  const first = useRef<string | null>(null);
  /** Mismatched confirmations in a row: the second starts over from New PIN. */
  const misses = useRef(0);
  useEffect(
    () => () => {
      old.current = null;
      first.current = null;
    },
    [],
  );

  /** Checks the current credential under the lockout, without changing anything. `forPassphrase`: a
   * PIN, for a change to a passphrase, refused here if that change would be. */
  const check = (credential: string, forPassphrase = mode === "toPassphrase") =>
    lock.attempt(credential, async (c) => {
      const grant = await b.authorize(
        { kind: "changeCredential" },
        null,
        forPassphrase ? { kind: "pin", pin: pinOf(c), forPassphrase: true } : { kind: "passphrase", passphrase: c },
      );
      b.revokeGrant(grant.id).catch(() => undefined);
    });

  const apply = async (next: string): Promise<boolean> => {
    if (old.current === null) return false;
    setWorking(true);
    setProblem(null);
    try {
      await b.changePassphrase(old.current, next);
      old.current = null;
      device.haptic("success");
      credentialChanged(queryClient);
      onClose(isPinCredential(next) ? "pin" : "passphrase");
      return true;
    } catch (e) {
      setProblem(failureText(e));
      if (hasCode(e, "vault.change_unclear")) {
        old.current = null;
        // The wallet may ask for the new one from here on.
        credentialChanged(queryClient);
        setStep("unclear");
        return true;
      }
      void recheck();
      return false;
    } finally {
      setWorking(false);
    }
  };

  // A changed PIN keeps its length unless another is chosen.
  const currentLength = pinLengthOf(unlock);
  const [chosen, setChosen] = useState<PinLength | null>(null);
  const newLength = chosen ?? (mode === "change" ? currentLength : PIN_LENGTH);
  /** Another length starts over from the new PIN's first entry. */
  const choose = (length: PinLength) => {
    first.current = null;
    setProblem(null);
    setChosen(length);
    setStep("newPin");
  };
  /** A passphrase after all: nothing of the new PIN goes with it. */
  const choosePassphrase = async () => {
    first.current = null;
    setProblem(null);
    const refused = mode === "change" && old.current !== null && !(await check(old.current, true));
    // Said as this step's own line: it goes once a new PIN is typed.
    if (refused) {
      setProblem(lock.message);
      void recheck();
    }
    setStep(refused ? "newPin" : "newPassphrase");
  };
  const padStep = step === "currentPin" || step === "newPin" || step === "confirmPin";
  const entry = usePinEntry({
    length: step === "currentPin" ? currentLength : newLength,
    active: padStep,
    disabled: working || lock.working || lock.blocked || waiting || rechecking,
    onComplete: async (pin) => {
      setProblem(null);
      if (step === "currentPin") {
        const credential = pinCredential(pin);
        if (!(await check(credential))) {
          // A wrong PIN may have started a wait: the phone's `pinWaitSecs`, read again.
          void recheck();
          return false;
        }
        old.current = credential;
        setStep(mode === "toPassphrase" ? "newPassphrase" : "newPin");
        return true;
      }
      if (step === "newPin") {
        first.current = pin;
        misses.current = 0;
        setStep("confirmPin");
        return true;
      }
      if (pin !== first.current) {
        setProblem(t("lock.pin.mismatch"));
        if (++misses.current >= 2) {
          first.current = null;
          setStep("newPin");
        }
        return false;
      }
      first.current = null;
      // A refused change asks for the new PIN again from its first entry.
      if (await apply(pinCredential(pin))) return true;
      setStep("newPin");
      return false;
    },
  });

  const title = mode === "toPassphrase" || step === "newPassphrase" ? t("settings.security.pin.usePassphrase") : mode === "change" ? t("settings.security.pin.change") : t("settings.security.pin.set");
  const padTitle = step === "currentPin" ? t("lock.pin.current") : step === "newPin" ? (mode === "change" ? t("lock.pin.new") : t("lock.pin.set")) : t("lock.pin.confirm");
  return (
    <Sheet title={title} width="small" testId="settings-pin-sheet" focusKey={step} closable={!working && !lock.working} onClose={() => onClose(null)}>
      {lost || (gone && step === "currentPin") ? (
        <PinGone testId="settings-pin" closes />
      ) : step === "unclear" ? (
        <ChangeUnclear testId="settings-pin" text={problem ?? ""} />
      ) : step === "currentPassphrase" ? (
        <>
        <p className="field-hint" data-testid="settings-pin-keeps">
          {t("settings.security.pin.setKeepsBackups")}
        </p>
        <PassphrasePrompt
          testId="settings-pin-current"
          error={lock.message}
          busy={lock.working}
          disabled={lock.blocked}
          submitLabel={t("settings.security.pin.next")}
          onSubmit={async (p) => {
            const ok = await check(p);
            if (ok) {
              old.current = p;
              setStep("newPin");
            }
            return ok;
          }}
        />
        </>
      ) : step === "newPassphrase" ? (
        <NewPassphraseForm
          testId="settings-pin-passphrase"
          error={problem}
          submitLabel={t("settings.security.pin.usePassphrase")}
          onEdit={() => setProblem(null)}
          onSubmit={(text, confirmation) => {
            const refused = passphraseProblem(text, confirmation);
            if (refused) return setProblem(refused);
            void apply(text);
          }}
        />
      ) : (
        <>
          <PinAsked>{padTitle}</PinAsked>
          <PinPadView
            key={step}
            asks
            // The sheet's title already says "Set a PIN": the pad does not say it again.
            title={padTitle === title ? undefined : padTitle}
            testId="settings-pin"
            entry={entry}
            disabled={working || lock.working || lock.blocked || waiting || rechecking}
            status={problem ?? (step === "currentPin" ? lock.message : null)}
            attemptsLeft={step === "currentPin" ? unlock?.pinAttemptsLeft : null}
            waitSecs={step === "currentPin" ? wait : null}
            verifying={step === "currentPin"}
          />
          {mode !== "toPassphrase" && (
            <PinChoices
              testId="settings-pin"
              length={newLength}
              hidden={step === "currentPin"}
              disabled={working || lock.working}
              onLength={choose}
              onPassphrase={mode === "fromPassphrase" ? undefined : () => void choosePassphrase()}
            />
          )}
        </>
      )}
    </Sheet>
  );
}
