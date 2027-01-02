// Show Recovery Phrase (IOS-003, IOS-108, U-02 D13): Wallet ▸ Show Recovery Phrase…. The phrase
// is in the view model only while the sheet shows it; closing the sheet drops it.

import { useEffect, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { keys, useBackend, useWallets } from "../api/queries";
import { useSecretScreen } from "../app/ui";
import { useDeviceUnlock } from "../app/useDeviceUnlock";
import { DashButton } from "../components/basics";
import { PassphrasePrompt } from "../components/passphrase";
import { PhraseCopy, PhraseGrid, ProtectionPending, VerifyWords, WalletChoiceList } from "../components/phrase";
import { showToast } from "../components/toast";
import { device } from "../app/device";
import { Sheet } from "../components/sheet";
import { WalletName, walletNamePart } from "../components/walletName";
import { useModel } from "../onboarding/model";
import { useT } from "../i18n";
import { RecoveryPhraseModel, RecoveryText } from "../onboarding/recovery";
import { useLockTimer } from "./LockScreen";
import { useCompact } from "../app/layout";
import { needsItsKeys } from "../settings/wallets";

/** A step of a sheet that keeps one height (the rule for stepped sheets): its content, laid out in the
 * room of the taller step `ghost` draws, unseen and out of reach. Without a ghost, the content alone. */
function StepHeight({ ghost, children }: { ghost: ReactNode; children: ReactNode }) {
  if (!ghost) return <>{children}</>;
  return (
    <div className="sheet-step-stack">
      <div className="sheet-step">{children}</div>
      <div className="sheet-step-ghost" aria-hidden="true" inert>
        {ghost}
      </div>
    </div>
  );
}

function OfWallet({ name }: { name: string }) {
  return (
    <p className="recovery-of" data-testid="recovery-of">
      <WalletName name={name} />
    </p>
  );
}

/** Under the sentence over the words, where they alone don't bring all of the wallet back. */
function KeepKeys() {
  return (
    <p className="recovery-keys" data-testid="recovery-keys">
      {useT()("lock.pin.keepKeys")}
    </p>
  );
}

/** The words step's frame with no word in it: the height the PIN step keeps, so Done's step does not
 * grow the sheet. Twelve places, the phrase's usual length. */
function WordsGhost({ backup, name, keepsKeys }: { backup: boolean; name?: string; keepsKeys: boolean }) {
  const t = useT();
  return (
    <>
      {name && <OfWallet name={name} />}
      <p className="sheet-text">{RecoveryText.writeDown}</p>
      {keepsKeys && <KeepKeys />}
      <PhraseGrid words={Array.from({ length: 12 }, () => "\u00a0")} testId="recovery-words-ghost" />
      <DashButton variant="filledBlue" size="large" fill tabIndex={-1}>
        {backup ? t("onboarding.continue") : t("onboarding.done")}
      </DashButton>
    </>
  );
}

/** `backup`: Home's or Security's "Back up your wallet": the phrase, then its check. `named`: not the
 * phrase of the wallet shown, so its name stands over the words too. */
export function RecoveryPhraseSheet({ walletId, backup = false, named = false, onClose }: { walletId: string | null; backup?: boolean; named?: boolean; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const newPinDue = useDeviceUnlock()?.newPinDue === true;
  const client = useQueryClient();
  // dw-app recorded the backup: Home's row, Security's entry and the new PIN's sheet read it again, also
  // when this sheet closed meanwhile.
  const [model] = useState(() => new RecoveryPhraseModel(backend, { backup, recorded: () => client.invalidateQueries({ queryKey: keys.phraseBackups }) }));
  useModel(model);
  useLockTimer(model.lock);
  useEffect(() => {
    void model.load(walletId, newPinDue);
    return () => model.dispose();
  }, [model, walletId, newPinDue]);
  // The whole sheet: nothing shows until the window is kept out of screen captures (D15, D27).
  const protection = useSecretScreen();
  const chosen = model.wallets.find((w) => w.walletId === model.walletId);
  const name = chosen?.name;
  const ofAccounts = chosen?.accounts;
  const keepsKeys = useWallets().data?.some((w) => w.walletId === model.walletId && needsItsKeys(w)) === true;
  const verified = model.step === "verified";
  const compact = useCompact();
  useEffect(() => {
    if (!verified) return;
    device.haptic("success");
    if (model.unsaved) return;
    showToast(t("onboarding.recovery.backedUp"));
    onClose();
  }, [verified, model, onClose, t]);
  return (
    <Sheet title={RecoveryText.title} width="medium" testId="recovery-phrase" focusKey={`${model.step} ${protection}`} onClose={onClose}>
      {protection !== "on" && protection !== "unavailable" ? (
        <ProtectionPending protection={protection} />
      ) : (
        <>
          {(model.step === "loading" || model.step === "working") && (
            <p className="sheet-text" role="status">
              {model.step === "loading" ? t("onboarding.loading") : t("onboarding.recovery.checking")}
            </p>
          )}
          {model.step === "unavailable" && <p className="sheet-text">{RecoveryText.noPhrase}</p>}
          {model.step === "failed" && (
            <p className="form-problem" role="alert" data-testid="recovery-error">
              {model.error}
            </p>
          )}
          {model.step === "wallet" && (
            <>
              <p className="sheet-text">{t("onboarding.recovery.whichWallet")}</p>
              <WalletChoiceList wallets={model.wallets} testId="recovery-wallet" onChoose={(id) => model.choose(id)} />
            </>
          )}
          {model.step === "confirm" && (
            <StepHeight ghost={compact ? <WordsGhost backup={model.backup} name={named ? name : undefined} keepsKeys={keepsKeys} /> : null}>
              {name && (named || model.wallets.length > 1) && <OfWallet name={name} />}
              {ofAccounts && (
                <p className="sheet-text" data-testid="recovery-accounts">
                  {t.rich("accounts.phrase", { wallet: walletNamePart(ofAccounts) })}
                </p>
              )}
              <p className="sheet-warning" role="note">
                {RecoveryText.warning}
              </p>
              {model.encrypted && !model.byPhone ? (
                <PassphrasePrompt
                  testId="recovery-passphrase"
                  pinOnly
                  error={model.lock.message ?? model.error}
                  busy={model.lock.working}
                  disabled={model.lock.blocked}
                  submitLabel={t("onboarding.recovery.show")}
                  onSubmit={(p) => model.reveal(p)}
                />
              ) : (
                <>
                  {model.error && (
                    <p className="form-problem" role="alert" data-testid="recovery-error">
                      {model.error}
                    </p>
                  )}
                  <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="recovery-reveal" onClick={() => void model.reveal("")}>
                    {t("onboarding.recovery.show")}
                  </DashButton>
                </>
              )}
            </StepHeight>
          )}
          {model.step === "shown" && (
            <>
              {named && name && <OfWallet name={name} />}
              <p className="sheet-text">{RecoveryText.writeDown}</p>
              {keepsKeys && <KeepKeys />}
              <PhraseGrid words={model.words} testId="recovery-words" />
              <PhraseCopy words={model.words} />
              {model.hasBip39 && (
                <p className="sheet-warning" data-testid="recovery-bip39">
                  {t("onboarding.recovery.bip39")}
                </p>
              )}
              {model.backup ? (
                <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="recovery-continue" onClick={() => model.confirmWrittenDown()}>
                  {t("onboarding.continue")}
                </DashButton>
              ) : (
                <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="recovery-done" onClick={onClose}>
                  {t("onboarding.done")}
                </DashButton>
              )}
            </>
          )}
          {model.step === "verifyPhrase" && (
            <>
              <p className="sheet-text">{t("onboarding.verify.text")}</p>
              <VerifyWords check={model} />
              <DashButton variant="tintedGray" size="large" fill data-testid="recovery-show-again" onClick={() => model.showAgain()}>
                {t("onboarding.back")}
              </DashButton>
            </>
          )}
          {verified && model.unsaved && (
            <>
              <p className="sheet-text" role="status" data-testid="recovery-unsaved">
                {t("onboarding.recovery.unsaved")}
              </p>
              <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="recovery-done" onClick={onClose}>
                {t("onboarding.done")}
              </DashButton>
            </>
          )}
        </>
      )}
    </Sheet>
  );
}
