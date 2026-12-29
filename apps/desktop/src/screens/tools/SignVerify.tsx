// Tools ▸ Sign/Verify (QT-099, QT-100): dash-qt's two tabs as two cards. Sign takes an address
// (typed, or chosen from the receiving addresses, QT-097), the message, then a `signMessage`
// grant (D15); Verify shows the engine's outcome in dash-qt's words. Any edit clears the result it
// would contradict (D38).

import { useCallback, useId, useState, type ReactNode } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { useBackend, useWallets } from "../../api/queries";
import { device as platform } from "../../app/device";
import { useCompact } from "../../app/layout";
import { useKeysFirst } from "../../app/useKeysFirst";
import { DashButton } from "../../components/basics";
import { CopyDashButton } from "../../components/copy";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import type { GrantModel } from "../../tools/grant";
import { SignVerifyModel } from "../../tools/signVerify";
import { AddressBookPicker } from "./AddressBook";
import { Outcome, ToolCard } from "./common";

function Field({ label, children }: { label: string; children: (id: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="form-field">
      <label htmlFor={id}>{label}</label>
      {children(id)}
    </div>
  );
}

export function SignVerifyTab({ grants, walletId, network }: { grants: GrantModel; walletId: string; network: NetworkInfo }) {
  const t = useT();
  const compact = useCompact();
  const b = useBackend();
  const wallet = useWallets().data?.find((row) => row.walletId === walletId);
  // A phone opens no Trezor.
  const device = !platform.info.mobile && wallet?.watchOnly === true && (network.kind === "mainnet" || network.kind === "testnet");
  const keysFirst = useKeysFirst(walletId);
  const [model] = useState(() => new SignVerifyModel(b, grants, walletId, network.dirName));
  useModel(model);
  const [signAddress, setSignAddress] = useState("");
  const [signMessage, setSignMessage] = useState("");
  const [verifyAddress, setVerifyAddress] = useState("");
  const [verifyMessage, setVerifyMessage] = useState("");
  const [signature, setSignature] = useState("");
  const [picking, setPicking] = useState<"receive" | "send" | null>(null);
  const chosen = useCallback(
    (address: string) => {
      if (picking === "receive") {
        setSignAddress(address);
        model.clearSign();
      } else if (picking === "send") {
        setVerifyAddress(address);
        model.clearVerify();
      }
      setPicking(null);
    },
    [model, picking],
  );
  const verified = model.verifyResult;

  return (
    <div className="tool-stack" data-testid="tools-signVerify">
      <ToolCard title={t("tools.signVerify.signTitle")} testId="sign-card">
        <p className="placeholder-note">{t("tools.signVerify.signIntro")}</p>
        <form
          className="tool-stack"
          onSubmit={(e) => {
            e.preventDefault();
            if (wallet) void model.sign(signAddress, signMessage, device);
          }}
        >
          <Field label={t("tools.signVerify.address")}>
            {(id) => (
              <span className="sign-address-row">
                <input
                  id={id}
                  className="tool-field mono"
                  data-testid="sign-address"
                  value={signAddress}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={t("tools.signVerify.signAddressPlaceholder")}
                  onChange={(e) => {
                    setSignAddress(e.target.value);
                    model.clearSign();
                  }}
                />
                <DashButton variant="tintedGray" size="small" data-testid="sign-choose" onClick={() => setPicking("receive")}>
                  {t("tools.signVerify.choose")}
                </DashButton>
              </span>
            )}
          </Field>
          <Field label={t("tools.signVerify.message")}>
            {(id) => (
              <textarea
                id={id}
                className="tool-field tool-message"
                data-testid="sign-message"
                value={signMessage}
                rows={4}
                placeholder={t("tools.signVerify.signMessagePlaceholder")}
                onChange={(e) => {
                  setSignMessage(e.target.value);
                  model.clearSign();
                }}
              />
            )}
          </Field>
          <div className="tool-actions ph-footer">
            <DashButton type="submit" variant="filledBlue" size={compact ? "large" : "small"} data-testid="sign-sign" disabled={!wallet || model.signing || signAddress.trim() === "" || (device ? !signMessage : keysFirst !== null)} why={device ? null : keysFirst}>
              {device ? t(model.signing ? "onboarding.hardware.waiting" : "onboarding.hardware.sign") : t(model.signing ? "tools.signVerify.signing" : "tools.signVerify.signButton")}
            </DashButton>
            <DashButton
              variant="tintedGray"
              size={compact ? "large" : "small"}
              data-testid="sign-clear"
              onClick={() => {
                setSignAddress("");
                setSignMessage("");
                model.clearSign();
              }}
            >
              {t("tools.signVerify.clearAll")}
            </DashButton>
          </div>
          <Outcome ok={model.signResult?.ok ?? true} text={model.signResult?.text ?? null} testId="sign-result" polite reserved />
          {model.signature && (
            <Field label={t("tools.signVerify.signature")}>
              {(id) => (
                <span className="tool-inline-form">
                  <input id={id} className="tool-field mono" data-testid="sign-signature" value={model.signature} readOnly />
                  <CopyDashButton variant="tintedGray" size="small" data-testid="sign-copy" text={model.signature}>
                    {t("tools.signVerify.copy")}
                  </CopyDashButton>
                </span>
              )}
            </Field>
          )}
        </form>
      </ToolCard>
      <ToolCard title={t("tools.signVerify.verifyTitle")} testId="verify-card">
        <p className="placeholder-note">{t("tools.signVerify.verifyIntro")}</p>
        <form
          className="tool-stack"
          onSubmit={(e) => {
            e.preventDefault();
            void model.verify(verifyAddress, signature, verifyMessage);
          }}
        >
          <Field label={t("tools.signVerify.address")}>
            {(id) => (
              <span className="sign-address-row verify-address-row">
                <input
                  id={id}
                  className="tool-field mono"
                  data-testid="verify-address"
                  value={verifyAddress}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={t("tools.signVerify.verifyAddressPlaceholder")}
                  onChange={(e) => {
                    setVerifyAddress(e.target.value);
                    model.clearVerify();
                  }}
                />
                <DashButton variant="tintedGray" size={compact ? "large" : "small"} data-testid="verify-choose" onClick={() => setPicking("send")}>
                  {t("tools.signVerify.choose")}
                </DashButton>
              </span>
            )}
          </Field>
          <Field label={t("tools.signVerify.message")}>
            {(id) => (
              <textarea
                id={id}
                className="tool-field tool-message"
                data-testid="verify-message"
                value={verifyMessage}
                rows={4}
                onChange={(e) => {
                  setVerifyMessage(e.target.value);
                  model.clearVerify();
                }}
              />
            )}
          </Field>
          <Field label={t("tools.signVerify.signature")}>
            {(id) => (
              <input
                id={id}
                className="tool-field mono"
                data-testid="verify-signature"
                value={signature}
                autoComplete="off"
                spellCheck={false}
                onChange={(e) => {
                  setSignature(e.target.value);
                  model.clearVerify();
                }}
              />
            )}
          </Field>
          <div className="tool-actions ph-footer">
            <DashButton type="submit" variant="filledBlue" size={compact ? "large" : "small"} data-testid="verify-verify" disabled={verifyAddress.trim() === "" || signature.trim() === ""}>
              {t("tools.signVerify.verifyButton")}
            </DashButton>
            <DashButton
              variant="tintedGray"
              size={compact ? "large" : "small"}
              data-testid="verify-clear"
              onClick={() => {
                setVerifyAddress("");
                setVerifyMessage("");
                setSignature("");
                model.clearVerify();
              }}
            >
              {t("tools.signVerify.clearAll")}
            </DashButton>
          </div>
          <Outcome ok={!verified || model.verified} text={verified?.text ?? null} testId="verify-result" polite reserved />
        </form>
      </ToolCard>
      {picking && (
        <AddressBookPicker
          walletId={walletId}
          network={network}
          purpose={picking}
          title={picking === "send" ? t("tools.addressBook.sending") : undefined}
          onChoose={chosen}
          onClose={() => setPicking(null)}
        />
      )}
    </div>
  );
}
