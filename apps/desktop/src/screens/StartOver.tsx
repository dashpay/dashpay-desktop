// Start over (docs/design/MOBILE-UNLOCK.md, "No recovery phrase"): a sheet over the lock screen of a
// phone that lost a wallet's key. An empty vault under a new PIN takes the old one's place, which
// opens the app, so the sheet stays over the shell to say what to add. dw-app decides whether it may
// be, and asks the phone's own lock. Where it may not, the sheet only says what brings the wallet back.

import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { EarlierBackup } from "../api/generated/types";
import { useBackend, useLockStatus } from "../api/queries";
import { device } from "../app/device";
import { ui } from "../app/ui";
import { credentialChanged, useDeviceUnlock } from "../app/useDeviceUnlock";
import { DashButton } from "../components/basics";
import { NewPin } from "../components/PinPad";
import { Sheet } from "../components/sheet";
import { useT } from "../i18n";
import { failureText } from "../onboarding/model";

export function StartOverSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const queryClient = useQueryClient();
  const unlock = useDeviceUnlock();
  const [step, setStep] = useState<"what" | "pin" | "done">("what");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const phoneLock = unlock?.available === true;
  // Only what never changes on this phone may send its owner to do it by hand: any other reason may pass,
  // and so may a status not read yet, or one that can't say now whether the key is lost.
  const due = unlock?.startOverDue === true;
  const byHand = step === "what" && unlock != null && (due ? unlock.available === false && unlock.reason === "osTooOld" : unlock.keyLost);
  // The locked app says only whether one is there; once the app is open, that is no longer asked.
  const [backup, setBackup] = useState<EarlierBackup | undefined>();
  const earlier = step === "what" ? unlock?.earlierBackup : backup;
  // The wallet may lock again before the last step is answered: adding one waits for the PIN.
  const lock = useLockStatus().data;
  const open = lock?.state === "unlocked";
  const start = async (pin: string) => {
    setBusy(true);
    setError(null);
    try {
      await backend.startOver!(pin);
      device.haptic("success");
      credentialChanged(queryClient);
      setStep("done");
      return true;
    } catch (e) {
      setError(failureText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  return (
    <Sheet title={t(byHand ? "onboarding.startOver.open" : "onboarding.startOver.title")} width="medium" testId="start-over" focusKey={`${step} ${busy}`} closable={!busy} onClose={onClose}>
      {byHand && (
        <>
          <p className="sheet-text">{t("onboarding.startOver.needs")}</p>
          {earlier && (
            <p className="sheet-text" data-testid="start-over-backup">
              {t(earlier === "here" ? "onboarding.startOver.backupByHand" : "onboarding.startOver.backupUnknown")}
            </p>
          )}
          {/* A vault that holds no wallet's keys takes no phrase. */}
          {lock?.walletsWithSecrets.length !== 0 && <p className="sheet-text">{t("onboarding.startOver.byPhrase")}</p>}
          <p className="sheet-text">{t("onboarding.startOver.how")}</p>
          <p className="sheet-warning" role="note">
            {t("onboarding.startOver.removes")}
          </p>
          <DashButton variant="filledBlue" size="large" fill data-testid="start-over-close" onClick={onClose}>
            {t("components.sheet.close")}
          </DashButton>
        </>
      )}
      {step === "what" && !byHand && (
        <>
          <p className="sheet-text">{t("onboarding.startOver.lead")}</p>
          <ul className="sheet-text start-over-facts" data-testid="start-over-facts">
            <li>{t("onboarding.startOver.safe")}</li>
            <li>{t(earlier ? "onboarding.startOver.keysOrBackup" : "onboarding.startOver.keys")}</li>
            {earlier && <li data-testid="start-over-backup">{t(earlier === "here" ? "onboarding.startOver.backupHere" : "onboarding.startOver.backupUnknown")}</li>}
            <li>{t("onboarding.startOver.gone")}</li>
            <li>{t("onboarding.startOver.kept")}</li>
          </ul>
          {!(phoneLock && due) && (
            <p className="sheet-warning" role="note" data-testid="start-over-lock-first">
              {t(unlock?.reason === "noSecureLockScreen" ? "onboarding.startOver.lockFirst" : "onboarding.startOver.notNow")}
            </p>
          )}
          <DashButton variant="filledBlue" size="large" fill disabled={!(phoneLock && due)} data-testid="start-over-continue" onClick={() => {
            setBackup(unlock?.earlierBackup);
            setStep("pin");
          }}>
            {t("onboarding.continue")}
          </DashButton>
        </>
      )}
      {/* The new vault is in place at once, but the answer waits for a sync under way: minutes on a poor connection. */}
      {step === "pin" && busy && (
        <p className="sheet-text" role="status" data-testid="start-over-working">
          {t("onboarding.startOver.working")}
        </p>
      )}
      {step === "pin" && (
        // Kept while it works: after a refusal the pad is the one it was, a 4-digit one too.
        <div className="start-over-pad" hidden={busy}>
          <NewPin testId="start-over-pin" title={t("lock.pin.new")} error={error} busy={busy} onPin={start} />
        </div>
      )}
      {step === "done" && (
        <>
          <p className="sheet-text" role="status" data-testid="start-over-done">
            {t("onboarding.startOver.done")}
          </p>
          {earlier && (
            <p className="sheet-text" data-testid="start-over-done-backup">
              {t("onboarding.startOver.doneBackup")}
            </p>
          )}
          <div className="sheet-actions">
            <DashButton variant="tintedGray" data-testid="start-over-later" onClick={onClose}>
              {t("onboarding.startOver.later")}
            </DashButton>
            <DashButton
              variant="filledBlue"
              data-autofocus
              disabled={!open}
              data-testid="start-over-add"
              onClick={() => {
                onClose();
                ui.set({ onboarding: true });
              }}
            >
              {t("onboarding.startOver.add")}
            </DashButton>
          </div>
        </>
      )}
    </Sheet>
  );
}
