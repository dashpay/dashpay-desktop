// Tools ▸ PSBT (QT-076…080): load a PSBT from a file (D2) or a pasted base64 text (D16), or the
// one Pay's Create Unsigned made (D18); dash-qt's PSBT Operations lines and status; Sign under a
// payment grant (D17), Broadcast, Copy and Save….

import { useEffect, useId, useState } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { AddressLine } from "../../components/AddressLine";
import { openFile } from "../../app/files";
import { ui } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { LoadingState } from "../../components/history";
import { CopiedLabel, useCopy } from "../../components/copy";
import { useModel } from "../../onboarding/model";
import type { GrantModel } from "../../tools/grant";
import { PsbtModel, SESSION_BROADCASTS } from "../../tools/psbt";
import { useAcrossLock } from "../../app/acrossLock";
import { useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { Outcome, ToolCard } from "./common";
import { PasteButton } from "../../components/PasteButton";
import { useEmptied } from "../../app/emptiedField";

export function PsbtTab({ grants, walletId, network }: { grants: GrantModel; walletId: string | null; network: NetworkInfo }) {
  const t = useT();
  const compact = useCompact();
  const b = useBackend();
  // Amounts in the display unit (U-04 D4); General changes it on another route, which remounts this.
  const shown = useDisplay(network);
  // A broadcast under way or done when the vault locks keeps its PSBT and its line for the unlock
  // (app/acrossLock.ts); the session's log already stops a second broadcast of it.
  const model = useAcrossLock(`tools-psbt:${walletId}`, () => new PsbtModel(b, grants, walletId, shown, SESSION_BROADCASTS), (m) => m.step === "signing" || m.step === "broadcasting" || m.step === "broadcast");
  // A model kept across a lock was made with the page before it: a Sign from now on asks through
  // this page's passphrase sheet, the one on screen (the old one was cancelled with its page).
  model.grants = grants;
  useModel(model);
  // A broadcast by another tab changes what this one offers (D40).
  useModel(model.broadcasts);
  const [pasted, setPasted] = useState("");
  const pasteField = useEmptied<HTMLTextAreaElement>(pasted);
  const id = useId();
  const { copied, copy } = useCopy();
  // Pay's Create Unsigned leaves its PSBT here once (D18).
  useEffect(() => {
    const prefill = ui.get().psbtPrefill;
    if (!prefill) return;
    ui.set({ psbtPrefill: null });
    void model.loadUnsigned(prefill.psbt, prefill.copied);
  }, [model]);

  const load = async () => {
    try {
      const file = await openFile(b, "psbt");
      if (file) await model.loadFile(file);
    } catch (e) {
      model.fileFailed(e);
    }
  };

  const { step } = model;
  const trezor = model.analysis?.signability === "trezor" && (network.kind === "mainnet" || network.kind === "testnet");
  const busy = step === "loading" || step === "signing" || step === "broadcasting";
  // A phone has no file manager: the PSBT comes from the clipboard and leaves through the share sheet.
  const { fileManager, pasteText, pasteButton, share } = device.info.capabilities;
  const paste = (text: string | null) => {
    if (!text) return;
    setPasted(text);
    void model.loadText(text);
  };
  return (
    <div className="tool-stack" data-testid="tools-psbt">
      <ToolCard
        title={t("tools.psbt.loadTitle")}
        testId="psbt-load"
        actions={
          fileManager && (
            <DashButton variant="tintedBlue" size="small" data-testid="psbt-open-file" disabled={busy} onClick={() => void load()}>
              {t("tools.psbt.loadFromFile")}
            </DashButton>
          )
        }
      >
        <form
          className="tool-stack"
          onSubmit={(e) => {
            e.preventDefault();
            void model.loadText(pasted);
          }}
        >
          {/* A phone's group title already names the field (audit C-52). */}
          <label htmlFor={`${id}-paste`} className={compact ? "sr-only" : undefined}>
            {t("tools.psbt.pasteLabel")}
          </label>
          <textarea
            ref={pasteField}
            id={`${id}-paste`}
            className="tool-field tool-message mono"
            data-testid="psbt-paste"
            rows={3}
            spellCheck={false}
            value={pasted}
            onChange={(e) => setPasted(e.target.value)}
          />
          <div className="tool-actions">
            {!fileManager && (pasteText || pasteButton) && (
              <PasteButton className="dash-button dash-button-tintedBlue dash-button-small" data-testid="psbt-paste-button" disabled={busy} label={t("tools.psbt.paste")} onText={paste} />
            )}
            <DashButton type="submit" variant="tintedBlue" size="small" data-testid="psbt-load-text" disabled={busy || pasted.trim() === ""}>
              {t("tools.psbt.loadButton")}
            </DashButton>
          </div>
        </form>
      </ToolCard>
      <Outcome ok={false} text={model.error} testId="psbt-error" reserved />
      {step === "loading" && <LoadingState testId="psbt-loading" text={t("tools.psbt.loading")} />}
      {model.psbt && (
        <ToolCard
          title={t("tools.psbt.operationsTitle")}
          testId="psbt-operations"
          actions={
            <DashButton variant="tintedGray" size="small" data-testid="psbt-close" disabled={busy} onClick={() => model.close()}>
              {t("tools.psbt.close")}
            </DashButton>
          }
        >
          <ul className="psbt-lines" data-testid="psbt-lines">
            {compact
              ? [
                  // A phone states each address whole, never elided (it is who this transaction pays): on a
                  // line of its own when it fits, wrapping in reading order only when it cannot.
                  ...model.outputs.map((o, i) => (
                    <li key={`o${i}`}>
                      {t.rich(o.own ? "tools.psbt.sendsOwn" : "tools.psbt.sends", {
                        amount: o.amount,
                        to: o.address ? <AddressLine address={o.address} whole /> : t("tools.psbt.unknownAddress"),
                      })}
                    </li>
                  )),
                  ...model.restLines.map((line, i) => <li key={`r${i}`}>{line}</li>),
                ]
              : model.lines.map((line, i) => <li key={i}>{line}</li>)}
          </ul>
          {model.status && (
            <p className="placeholder-note" data-testid="psbt-status">
              {trezor && model.analysis?.status === "needsSignatures" ? t("tools.psbt.hardware") : model.status}
            </p>
          )}
          {model.notice && (
            <p className="placeholder-note" role="status" data-testid="psbt-notice">
              {model.notice}
            </p>
          )}
          {compact ? (
            // A phone: the one step the PSBT is at (Broadcast once it is fully signed, else Sign), then
            // Copy and Share, or Save where there are files, as a pair (audit C-52).
            <div className="tool-actions ph-footer psbt-footer">
              {model.analysis?.status === "complete" ? (
                <DashButton variant="filledBlue" size="large" data-testid="psbt-broadcast" disabled={!model.canBroadcast} onClick={() => void model.broadcast()}>
                  {step === "broadcasting" ? t("tools.psbt.broadcasting") : t("tools.psbt.broadcastButton")}
                </DashButton>
              ) : (
                <DashButton variant="filledBlue" size="large" data-testid="psbt-sign" disabled={trezor ? !model.canSignOnDevice : !model.canSign} onClick={() => void model.sign(trezor)}>
                  {trezor ? t(step === "signing" ? "onboarding.hardware.waiting" : "onboarding.hardware.sign") : t(step === "signing" ? "tools.psbt.signing" : "tools.psbt.signButton")}
                </DashButton>
              )}
              <div className="ph-footer is-pair psbt-more">
                <DashButton variant="tintedGray" size="large" data-testid="psbt-copy" disabled={busy || !model.psbt} data-copied={copied || undefined} onClick={() => void copy(model.psbt!).then((ok) => ok && model.copied())}>
                  {copied ? <CopiedLabel /> : t("tools.psbt.copyToClipboard")}
                </DashButton>
                {fileManager ? (
                  <DashButton variant="tintedGray" size="large" data-testid="psbt-save" disabled={busy || !model.psbt} onClick={() => void model.save()}>
                    {t("tools.psbt.save")}
                  </DashButton>
                ) : (
                  share && (
                    <DashButton variant="tintedGray" size="large" data-testid="psbt-share" disabled={busy || !model.psbt} onClick={() => void device.share({ text: model.psbt! })}>
                      {t("tools.psbt.share")}
                    </DashButton>
                  )
                )}
              </div>
            </div>
          ) : (
          <div className="tool-actions">
            <DashButton variant="filledBlue" size="small" data-testid="psbt-sign" disabled={trezor ? !model.canSignOnDevice : !model.canSign} onClick={() => void model.sign(trezor)}>
              {trezor ? t(step === "signing" ? "onboarding.hardware.waiting" : "onboarding.hardware.sign") : t(step === "signing" ? "tools.psbt.signing" : "tools.psbt.signButton")}
            </DashButton>
            <DashButton variant="filledBlue" size="small" data-testid="psbt-broadcast" disabled={!model.canBroadcast} onClick={() => void model.broadcast()}>
              {step === "broadcasting" ? t("tools.psbt.broadcasting") : t("tools.psbt.broadcastButton")}
            </DashButton>
            <DashButton
              variant="tintedGray"
              size="small"
              data-testid="psbt-copy"
              disabled={busy || !model.psbt}
              data-copied={copied || undefined}
              onClick={() => void copy(model.psbt!).then((ok) => ok && model.copied())}
            >
              {copied ? <CopiedLabel /> : t("tools.psbt.copyToClipboard")}
            </DashButton>
            {fileManager ? (
              <DashButton variant="tintedGray" size="small" data-testid="psbt-save" disabled={busy || !model.psbt} onClick={() => void model.save()}>
                {t("tools.psbt.save")}
              </DashButton>
            ) : (
              share && (
                <DashButton variant="tintedGray" size="small" data-testid="psbt-share" disabled={busy || !model.psbt} onClick={() => void device.share({ text: model.psbt! })}>
                  {t("tools.psbt.share")}
                </DashButton>
              )
            )}
          </div>
          )}
          <Outcome ok text={model.message} testId="psbt-message" reserved />
        </ToolCard>
      )}
    </div>
  );
}
