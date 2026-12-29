// Forgot passphrase (IOS-014, U-02 D11): a sheet over the lock screen, or over Settings. The recovery
// unlocks the vault, so the sheet stays over the shell to say what happened; closing it drops the phrase,
// and so does a lock of the open wallet.

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { subscribeWalletGate, walletGateClosed, walletNamesForRecovery } from "../api/lockGate";
import { useBackend } from "../api/queries";
import { useSecretScreen } from "../app/ui";
import { credentialChanged, useDeviceUnlock, usePinOfferDecided } from "../app/useDeviceUnlock";
import { device } from "../app/device";
import { NewPin } from "../components/PinPad";
import { DashButton } from "../components/basics";
import { NewPassphraseForm } from "../components/passphrase";
import { Bip39Field, PhraseInput, ProtectionPending, WalletChoiceList } from "../components/phrase";
import { Sheet } from "../components/sheet";
import { useT } from "../i18n";
import { ForgotPassphraseModel, ForgotText, opensWithTyped } from "../onboarding/forgot";
import { useModel } from "../onboarding/model";

export function ForgotPassphraseSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  // The locked window's one wallet read: their names, through `walletNamesForRecovery`.
  const [model] = useState(
    () =>
      new ForgotPassphraseModel({
        lockStatus: () => backend.lockStatus(),
        checkMnemonic: (phrase) => backend.checkMnemonic(phrase),
        recoverWithMnemonic: (...args) => backend.recoverWithMnemonic(...args),
        listWallets: () => walletNamesForRecovery(backend),
        setPinBiometric: backend.setPinBiometric && ((pin, on) => backend.setPinBiometric!(pin, on)),
      }),
  );
  useModel(model);
  useEffect(() => {
    void model.load();
    return () => model.dispose();
  }, [model]);
  // Opened in the open wallet, it goes with the lock, and what was typed with it. A reset under way stays, and so does what
  // it came to: the phrase and the new credential are gone from the sheet by then.
  useEffect(
    () =>
      subscribeWalletGate(() => {
        const resetting = model.step === "working" || model.step === "done" || model.step === "failed";
        if (walletGateClosed() && !resetting) onClose();
      }),
    [model, onClose],
  );
  const [phrase, setPhrase] = useState("");
  const [bip39, setBip39] = useState("");
  // A new PIN or a passphrase, decided once for the sheet from the engine's answer: a status read
  // again later (the reset unlocks the vault) never turns a reset into the other kind half way, and
  // a phone shows nothing until it knows (a passphrase if it never answers), as onboarding's step waits.
  const decided = usePinOfferDecided();
  // A phone that has not answered in time resets to a passphrase, for good.
  const pinSupported = decided === true;
  const [usePassphrase, setUsePassphrase] = useState(false);
  const pinFlow = pinSupported && !usePassphrase;
  const client = useQueryClient();
  const done = model.step === "done";
  useEffect(() => {
    if (done) credentialChanged(client);
  }, [client, done]);
  // The fields go once the phrase and the new credential are behind: Back from the new PIN or
  // passphrase finds the phrase as typed. The model drops its copy after the reset or a refusal.
  const entering = model.step === "phrase" || model.step === "newPassphrase";
  useEffect(() => {
    if (entering) return;
    setPhrase("");
    setBip39("");
  }, [entering]);
  // The whole sheet: no step shows until the window is kept out of screen captures (D15, D27).
  const protection = useSecretScreen();
  if (decided === null) return null;
  return (
    <Sheet
      title={pinFlow ? t("onboarding.forgot.titlePin") : t("onboarding.forgot.title")}
      width="medium"
      testId="forgot-passphrase"
      focusKey={`${model.step} ${protection}`}
      // The reset unlocks the vault and may leave wallets watch-only: Done must say so.
      closable={model.step !== "working"}
      onClose={onClose}
    >
      {protection === "on" || protection === "unavailable" ? (
        <>
          <ForgotStep model={model} phrase={phrase} setPhrase={setPhrase} bip39={bip39} setBip39={setBip39} pinSupported={pinSupported} usePassphrase={usePassphrase} setUsePassphrase={setUsePassphrase} onClose={onClose} />
        </>
      ) : (
        <ProtectionPending protection={protection} />
      )}
    </Sheet>
  );
}

function ForgotStep({
  model,
  phrase,
  setPhrase,
  bip39,
  setBip39,
  pinSupported,
  usePassphrase,
  setUsePassphrase,
  onClose,
}: {
  model: ForgotPassphraseModel;
  phrase: string;
  setPhrase: (text: string) => void;
  bip39: string;
  setBip39: (text: string) => void;
  /** A phone whose build makes PIN wallets: the reset sets a new PIN, a passphrase under Advanced. */
  pinSupported: boolean;
  usePassphrase: boolean;
  setUsePassphrase: (use: boolean) => void;
  onClose: () => void;
}) {
  const t = useT();
  // A phone with a screen lock may protect the restored wallet with it (docs/design/MOBILE-UNLOCK.md).
  const unlock = useDeviceUnlock();
  const phoneLock = unlock?.available === true;
  const biometrics = unlock?.biometrics === true || device.info.capabilities.biometrics;
  const pinFlow = pinSupported && !usePassphrase;
  // As the phone said before the reset: after it, the answer is of the new vault.
  const before = useRef(unlock);
  if (model.step !== "working" && model.step !== "done") before.current = unlock ?? before.current;
  const oldVaultOpens = opensWithTyped(before.current, device.info.mobile);
  switch (model.step) {
    case "loading":
    case "working":
      return (
        <p className="sheet-text" role="status">
          {model.step === "loading" ? t("onboarding.loading") : pinFlow ? t("onboarding.forgot.resettingPin") : t("onboarding.forgot.resetting")}
        </p>
      );
    case "unavailable":
      return <p className="sheet-text">{t("onboarding.forgot.unavailable")}</p>;
    case "wallet":
      return (
        <>
          <p className="sheet-text">{t("onboarding.forgot.whichWallet")}</p>
          <WalletChoiceList wallets={model.wallets} testId="forgot-wallet" onChoose={(id) => model.chooseWallet(id)} />
        </>
      );
    case "consequences":
      return (
        <>
          <p className="sheet-warning" role="note" data-testid="forgot-consequences">
            {ForgotText.consequences(model.others)}
          </p>
          {oldVaultOpens && (
            <p className="field-hint" data-testid="forgot-keeps-old">
              {t("onboarding.forgot.keepsOldVault", { count: model.others.length })}
            </p>
          )}
          <div className="sheet-actions">
            <DashButton variant="tintedGray" data-testid="forgot-back" onClick={() => model.back()}>
              {t("onboarding.back")}
            </DashButton>
            <DashButton variant="filledBlue" data-autofocus data-testid="forgot-accept" onClick={() => model.acceptConsequences()}>
              {t("onboarding.continue")}
            </DashButton>
          </div>
        </>
      );
    case "phrase":
      return (
        <>
          <p className="sheet-text">{ForgotText.prompt}</p>
          {model.error && (
            <p className="form-problem" role="alert" data-testid="forgot-error">
              {model.error}
            </p>
          )}
          <PhraseInput
            testId="forgot-phrase"
            entry={model.entry}
            text={phrase}
            onChange={(text) => {
              setPhrase(text);
              void model.updatePhrase(text);
            }}
          />
          <Bip39Field
            testId="forgot-bip39"
            value={bip39}
            onChange={(text) => {
              setBip39(text);
              model.setBip39Passphrase(text);
            }}
          />
          <div className="sheet-actions">
            {model.wallets.length > 1 && (
              <DashButton variant="tintedGray" data-testid="forgot-back" onClick={() => model.back()}>
                {t("onboarding.back")}
              </DashButton>
            )}
            <DashButton variant="filledBlue" disabled={!model.entry.valid} data-testid="forgot-continue" onClick={() => model.continuePhrase()}>
              {t("onboarding.continue")}
            </DashButton>
          </div>
        </>
      );
    case "newPassphrase":
      // A phone whose build makes PIN wallets restores to a new PIN, a passphrase under Advanced.
      if (pinSupported && !usePassphrase)
        return (
          <>
            <NewPin testId="forgot-pin" error={model.error} onPin={(pin) => model.usePin(pin, biometrics)} onPassphrase={() => setUsePassphrase(true)} />
            <DashButton variant="tintedGray" data-testid="forgot-back" onClick={() => model.back()}>
              {t("onboarding.back")}
            </DashButton>
          </>
        );
      return (
        <>
          {phoneLock && !pinSupported && (
            <>
              <DashButton variant="filledBlue" size="large" fill data-testid="forgot-device-lock" onClick={() => void model.useDeviceLock()}>
                {t("onboarding.device.use")}
              </DashButton>
              <p className="sheet-text">{t("onboarding.device.orPassphrase")}</p>
            </>
          )}
          <NewPassphraseForm
            testId="forgot-new"
            error={model.error}
            submitLabel={t("onboarding.forgot.submit")}
            onEdit={() => model.passphraseEdited()}
            onSubmit={(text, confirmation) => model.submitNewPassphrase(text, confirmation)}
          />
          <DashButton variant="tintedGray" data-testid="forgot-back" onClick={() => model.back()}>
            {t("onboarding.back")}
          </DashButton>
        </>
      );
    case "done":
      return (
        <>
          <p className="sheet-text" role="status" data-testid="forgot-done">
            {pinFlow ? t("onboarding.forgot.resetPin") : ForgotText.reset}
          </p>
          {model.walletsWithoutSecrets.length > 0 && (
            <p className="sheet-warning" data-testid="forgot-watch-only">
              {ForgotText.walletsWithoutSecrets(model.walletsWithoutSecrets)}
            </p>
          )}
          {model.oldVaultStays && oldVaultOpens && (
            <p className="field-hint" data-testid="forgot-old-stays">
              {t("onboarding.forgot.oldVaultStays")}
            </p>
          )}
          <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="forgot-close" onClick={onClose}>
            {t("onboarding.done")}
          </DashButton>
        </>
      );
    case "failed":
      return (
        <>
          <p className="form-problem" role="alert" data-testid="forgot-error">
            {model.error}
          </p>
          <DashButton variant="filledBlue" data-autofocus data-testid="forgot-retry" onClick={() => model.back()}>
            {t("onboarding.back")}
          </DashButton>
        </>
      );
  }
}
