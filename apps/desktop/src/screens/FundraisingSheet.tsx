// A public fundraiser page (another site) shows what its address received. It needs a Shielded address
// of its own, not the one the wallet's change goes to, and the Shielded balance's incoming viewing key.
// The key shows every payment the balance receives, so the steps are: which wallet (a used one's past
// becomes public too), what the key shows, the passphrase, then both values. The key comes behind a
// single-use `revealSecret` grant, as the recovery phrase does, and is dropped on lock and on close.

import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { hasCode, isAppError } from "../api/backend";
import type { NetworkInfo, ShieldedViewingKey } from "../api/generated/types";
import { SHIELDED_CODES } from "../api/pending";
import { platformHoldText } from "../api/platformHold";
import { keys, SHIELDED_SCAN_POLL_MS, useBackend, useLockStatus, useShieldedSyncInfo } from "../api/queries";
import { ui, useSecretScreen } from "../app/ui";
import { DashButton } from "../components/basics";
import { CopyDashButton } from "../components/copy";
import { VectorIcon, type VectorName } from "../components/icons/vector";
import { PassphrasePrompt } from "../components/passphrase";
import { ProtectionPending } from "../components/phrase";
import { Sheet } from "../components/sheet";
import { useT } from "../i18n";
import { GrantRevealModel } from "../onboarding/grantReveal";
import { failureText, useModel } from "../onboarding/model";
import { shieldedErrorText } from "../shielded/flow";
import { useLockTimer } from "./LockScreen";
import { useFormats } from "./ShieldedSheet";

const P = "receive.fundraising";

/** A reveal's failure: the engine's grant and seed refusals read as the vault's. */
export function viewingKeyErrorText(e: unknown): string {
  if (isAppError(e) && e.code === "platform.grant_invalid") return failureText({ ...e, code: "vault.grant_invalid" });
  if (isAppError(e) && e.code === "platform.signer_unavailable") return failureText({ ...e, code: "vault.locked" });
  return failureText(e);
}

const TERMS = [
  ["receives", "eye"],
  ["spends", "send"],
  ["addresses", "person"],
  ["private", "security"],
  ["forever", "warning"],
] as const satisfies readonly (readonly [string, VectorName])[];

type Step = "wallet" | "terms" | "reveal";

export function FundraisingSheet({ walletId, network, onClose }: { walletId: string; network: NetworkInfo; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const fmt = useFormats(network);
  const [step, setStep] = useState<Step>("wallet");
  const [model] = useState(() => new GrantRevealModel<ShieldedViewingKey>(backend, walletId, (grant) => backend.revealShieldedViewingKey(walletId, grant), viewingKeyErrorText));
  useModel(model);
  useLockTimer(model.lock);
  useEffect(() => {
    void model.load();
    return () => model.dispose();
  }, [model]);
  const lock = useLockStatus();
  const locked = lock.data?.state === "locked" || lock.data?.state === "unlockedMixingOnly";
  useEffect(() => {
    if (!locked) return;
    model.hide();
    setStep("wallet");
  }, [locked, model]);
  // A wallet just made has no Shielded account yet, and until a scan has completed the count is unknown.
  const read = useQuery({
    queryKey: keys.shieldedFundraising(walletId),
    queryFn: () => backend.shieldedFundraising(walletId),
    retry: false,
    refetchInterval: (q) => (q.state.data?.receivedNotes == null ? SHIELDED_SCAN_POLL_MS : false),
  });
  const scanFailed = useShieldedSyncInfo(walletId).data?.lastPassFailed === true;
  const protection = useSecretScreen(step === "reveal");
  const guarded = protection === "on" || protection === "unavailable";
  const key = model.step === "shown" ? model.secret : null;
  const working = model.lock.working || model.step === "working";
  const back = () => {
    model.hide();
    setStep("terms");
  };

  // Not every Linux desktop lets the app keep its window out of a recording.
  const screenWarning = protection === "unavailable" && (
    <p className="field-hint" data-testid="fundraising-screen-warning">
      {t("masternodes.keys.screenWarning")}
    </p>
  );
  const address = read.data?.address;
  const failed = read.isError && !address && !hasCode(read.error, SHIELDED_CODES.notSynced);
  const title = t(step === "terms" ? `${P}.terms.title` : `${P}.title`);
  return (
    <Sheet title={title} width="medium" testId="fundraising" focusKey={`${step} ${protection} ${key ? "shown" : ""}`} onClose={onClose}>
      {step === "wallet" ? (
        <WalletStep
          received={read.data?.receivedNotes ?? null}
          scanFailed={scanFailed}
          problem={failed ? (platformHoldText(read.error, false) ?? shieldedErrorText(read.error, fmt.credits, fmt.duffs)) : null}
          ready={!!address}
          onNext={() => setStep("terms")}
        />
      ) : step === "terms" ? (
        <>
          <ul className="fundraising-terms" data-testid="fundraising-terms">
            {TERMS.map(([term, icon]) => (
              <li key={term}>
                <VectorIcon name={icon} size={20} />
                <span>
                  <strong>{t(`${P}.terms.${term}`)}</strong>
                  <span>{t(`${P}.terms.${term}Text`)}</span>
                </span>
              </li>
            ))}
          </ul>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" data-testid="fundraising-back" onClick={() => setStep("wallet")}>
              {t("onboarding.back")}
            </DashButton>
            <DashButton variant="filledBlue" data-autofocus data-testid="fundraising-continue" onClick={() => setStep("reveal")}>
              {t("onboarding.continue")}
            </DashButton>
          </div>
        </>
      ) : !guarded ? (
        <ProtectionPending protection={protection} onCancel={back} failedText={t(`${P}.protectionFailed`)} />
      ) : key && address ? (
        <Ready address={address} viewingKey={key.key} onDone={onClose} />
      ) : (
        <>
          {model.step === "failed" ? (
            <p className="form-problem" role="alert" data-testid="fundraising-key-error">
              {model.error}
            </p>
          ) : model.encrypted ? (
            <>
              <p className="sheet-text">{t(`${P}.confirm`)}</p>
              {screenWarning}
              <PassphrasePrompt testId="fundraising-passphrase" pinOnly error={model.lock.message ?? model.error} busy={working} disabled={model.lock.blocked} submitLabel={t(`${P}.show`)} onSubmit={(p) => model.reveal(p)} />
            </>
          ) : (
            <>
              {model.error && (
                <p className="form-problem" role="alert" data-testid="fundraising-key-error">
                  {model.error}
                </p>
              )}
              {screenWarning}
              <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="fundraising-reveal" disabled={working} onClick={() => void model.reveal("")}>
                {t(working ? `${P}.showing` : `${P}.show`)}
              </DashButton>
            </>
          )}
          <DashButton variant="tintedGray" size="large" fill data-testid="fundraising-back" onClick={back}>
            {t("onboarding.back")}
          </DashButton>
        </>
      )}
    </Sheet>
  );
}

/** `received`: the notes the key would show today, change included; `null` while the wallet still checks. */
function WalletStep({ received, scanFailed, problem, ready, onNext }: { received: number | null; scanFailed: boolean; problem: string | null; ready: boolean; onNext: () => void }) {
  const t = useT();
  const state = received === null ? (scanFailed ? "unchecked" : "checking") : received === 0 ? "unused" : "used";
  const unused = state === "unused";
  const says = { checking: t(`${P}.checking`), unchecked: t(`${P}.unchecked`), unused: t(`${P}.unused`), used: t(`${P}.used`, { count: received ?? 0 }) };
  return (
    <>
      <p className="sheet-text">{t(`${P}.intro`)}</p>
      {problem ? (
        <p className="form-problem" role="alert" data-testid="fundraising-error">
          {problem}
        </p>
      ) : (
        // The longest answer keeps its room, so the buttons stay where they are when it comes.
        <div className="fundraising-stack">
          <p className={state === "used" ? "sheet-warning" : "fundraising-note"} role="status" data-testid="fundraising-wallet" data-state={state}>
            {says[state]}
          </p>
          <p className="sheet-warning fundraising-sizer" aria-hidden="true">
            {t(`${P}.used`, { count: 999 })}
          </p>
          <p className="fundraising-note fundraising-sizer" aria-hidden="true">
            {says.unchecked}
          </p>
          <p className="fundraising-note fundraising-sizer" aria-hidden="true">
            {says.checking}
          </p>
        </div>
      )}
      <div className="sheet-actions">
        <DashButton variant={unused ? "filledBlue" : "tintedGray"} data-testid="fundraising-use-wallet" disabled={!ready} why={problem ?? t(`${P}.loading`)} onClick={onNext}>
          {t(`${P}.useThis`)}
        </DashButton>
        <DashButton
          variant={unused ? "tintedGray" : "filledBlue"}
          data-testid="fundraising-create-wallet"
          onClick={() => ui.set({ fundraiser: "adding", onboarding: true })}
        >
          {t(`${P}.createWallet`)}
        </DashButton>
      </div>
    </>
  );
}

function Ready({ address, viewingKey, onDone }: { address: string; viewingKey: string; onDone: () => void }) {
  const t = useT();
  return (
    <>
      <p className="sheet-text">{t(`${P}.ready`)}</p>
      <section className="fundraising-value card-l1">
        <h3>{t(`${P}.address`)}</h3>
        <p className="mono" translate="no" data-testid="fundraising-address">
          {address}
        </p>
        <CopyDashButton variant="tintedBlue" size="small" data-autofocus data-testid="fundraising-copy-address" text={address}>
          {t(`${P}.copyAddress`)}
        </CopyDashButton>
      </section>
      <section className="fundraising-value card-l1">
        <h3>{t(`${P}.key`)}</h3>
        <p className="mono" translate="no" data-testid="fundraising-key-value">
          {viewingKey}
        </p>
        <CopyDashButton variant="tintedBlue" size="small" secret data-testid="fundraising-copy-key" text={viewingKey}>
          {t(`${P}.copyKey`)}
        </CopyDashButton>
      </section>
      <p className="field-hint">{t(`${P}.again`)}</p>
      <DashButton variant="filledBlue" size="large" fill data-testid="fundraising-done" onClick={onDone}>
        {t("onboarding.done")}
      </DashButton>
    </>
  );
}
