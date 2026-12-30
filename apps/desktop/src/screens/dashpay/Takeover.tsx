// "Already have a username?": brings an identity made in another app into a wallet that has none, in one step. The
// identity's Master key is asked for, used to look the identity up and to sign the one change that hands it to this
// wallet's keys, and dropped when the sheet goes back or closes. It is never stored.

import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { NetworkInfo } from "../../api/generated/types";
import { creditsToDuffsUp } from "../../api/pending";
import { useBackend } from "../../api/queries";
import { currentPage } from "../../app/currentPage";
import { useEmptied } from "../../app/emptiedField";
import { CaptureGuard, navigate } from "../../app/ui";
import { useKeysFirst } from "../../app/useKeysFirst";
import { useOneCall } from "../../app/useOneCall";
import { DashButton } from "../../components/basics";
import { CopyValue, DetailRow } from "../../components/detail";
import { Sheet } from "../../components/sheet";
import { summaryMark } from "../../components/stepSummary";
import { checkErrorText, mayHaveMoved, moveErrorText, readMovedNames } from "../../dashpay/oldIdentity";
import { PROFILE_COPY } from "../../dashpay/profile";
import { takeoverRefusalText, type FoundIdentity } from "../../dashpay/takeover";
import { t as say, useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { GrantModel } from "../../tools/grant";
import { useFormats } from "../ShieldedSheet";
import { GrantSheet } from "../tools/common";

const P = "dashpay.takeover";
const at = (names: string[]) => names.map((n) => `@${n}`).join(", ");

export function TakeoverSheet({ walletId, network, returnFocus, onClose }: { walletId: string; network: NetworkInfo; returnFocus: () => HTMLElement | null; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const queries = useQueryClient();
  const id = useId();
  const [model] = useState(() => new GrantModel(b));
  const grants = useModel(model);
  useEffect(() => () => grants.cancel(), [grants]);
  const fmt = useFormats(network, "exact", true);
  const keysFirst = useKeysFirst(walletId);
  const { busy, problem, setProblem, run } = useOneCall();
  const [key, setKey] = useState("");
  const keyField = useEmptied<HTMLInputElement>(key);
  const [found, setFound] = useState<FoundIdentity | null>(null);
  /** The usernames that came along; `null` until the identity is here. */
  const [here, setHere] = useState<string[] | null>(null);
  /** A try that `mayHaveMoved` it: a later refusal doesn't say that nothing moved. */
  const unsure = useRef(false);

  const arrived = (identity: string, names: string[]) => {
    void readMovedNames(b, queries, walletId, identity);
    return () => {
      setHere(names);
      setKey("");
    };
  };
  const find = (e: FormEvent) => {
    e.preventDefault();
    if (key.trim() === "") return;
    void run(async () => {
      const check = await b.takeoverCheck(walletId, key.trim());
      if (check.kind === "ready") return () => setFound(check);
      if (check.kind === "alreadyHere") return arrived(check.identity, []);
      return () => setProblem({ text: () => takeoverRefusalText(check.kind) });
    }, (e) => () => checkErrorText(e));
  };
  const bring = (from: FoundIdentity) =>
    void run(async () => {
      const done = await grants.withGrant({ kind: "platformOp", maxDuffs: 0, maxCredits: from.maxFee }, walletId, (g) => b.takeOverIdentity(walletId, from.identity, key.trim(), g.id));
      return done ? arrived(from.identity, from.names) : () => undefined;
    }, (e) => {
      const earlier = unsure.current;
      if (mayHaveMoved(e)) unsure.current = true;
      return () => moveErrorText(e, earlier, say(`${P}.problem.failed`));
    });
  const back = () => {
    setKey("");
    setFound(null);
    setProblem(null);
  };
  const line = (
    <p className="form-problem" role="alert" id={`${id}-problem`} data-testid="takeover-problem">
      {problem?.text()}
    </p>
  );

  // The button that opened the sheet is gone once the wallet has an identity.
  const backTo = () => {
    const opener = returnFocus();
    if (opener) return opener;
    const heading = currentPage()?.querySelector<HTMLElement>("h1") ?? null;
    if (heading && !heading.hasAttribute("tabindex")) heading.tabIndex = -1;
    return heading;
  };
  const step = here !== null ? "done" : found ? "review" : "key";
  return (
    <>
      <Sheet title={t(step === "done" ? `${P}.done.title` : `${P}.title`)} width="small" testId="takeover-sheet" focusKey={step} grants={grants} closable={!busy || step === "key"} returnFocus={backTo} onClose={onClose}>
        {here ? (
          <div className="form-stack" data-testid="takeover-done">
            <p className="sheet-text verbatim" role="status">
              {here.length > 0 ? t.rich(`${P}.done.names`, { names: <bdi dir="ltr">{at(here)}</bdi> }) : t(`${P}.done.identity`)}
            </p>
            <p className="field-hint takeover-note">{t(`${P}.done.phrase`)}</p>
            <div className="sheet-actions">
              <DashButton variant="tintedGray" size="large" data-testid="takeover-finish" onClick={onClose}>
                {t("dashpay.identityOnly.done")}
              </DashButton>
              <DashButton
                variant="filledBlue"
                size="large"
                data-testid="takeover-profile"
                data-result-action
                onClick={() => {
                  onClose();
                  navigate("profile");
                }}
              >
                {t("dashpay.identityOnly.profile")}
              </DashButton>
            </div>
          </div>
        ) : found ? (
          <form
            className="form-stack"
            onSubmit={(e) => {
              e.preventDefault();
              bring(found);
            }}
          >
            <dl className="detail-list card-l1" {...summaryMark(t("components.pinStep.takeOver"), found.names.length > 0 ? at(found.names) : found.identity)}>
              {found.names.length > 0 && (
                <DetailRow label={t("settings.identities.detail.usernames")} testId="takeover-names">
                  <bdi className="verbatim" dir="ltr">{at(found.names)}</bdi>
                </DetailRow>
              )}
              <DetailRow label={t("settings.identities.detail.identity")} testId="takeover-identity">
                <CopyValue value={found.identity} action={PROFILE_COPY.copyIdentityId} mono truncate line />
              </DetailRow>
              <DetailRow label={t("tokens.detail.balance")} testId="takeover-balance">
                {fmt.credits(found.balance)}
              </DetailRow>
              <DetailRow label={t("transfer.review.networkFeeAtMost")} testId="takeover-fee">
                {fmt.duffs(creditsToDuffsUp(found.maxFee))}
              </DetailRow>
            </dl>
            <p className="sheet-text takeover-note">{t(`${P}.review.text`)}</p>
            {found.hasContacts && (
              <p className="sheet-text takeover-note" data-testid="takeover-contacts">
                {t(`${P}.review.contacts`)}
              </p>
            )}
            {line}
            <div className="sheet-actions">
              <DashButton variant="tintedGray" size="large" type="button" data-testid="takeover-back" disabled={busy} onClick={back}>
                {t("marketplace.back")}
              </DashButton>
              <DashButton variant="filledBlue" size="large" type="submit" data-testid="takeover-confirm" data-autofocus arm disabled={busy || keysFirst !== null} why={keysFirst} aria-describedby={`${id}-problem`}>
                {busy && <span className="spinner" aria-hidden="true" />}
                {t(busy ? `${P}.review.moving` : `${P}.review.confirm`)}
              </DashButton>
            </div>
          </form>
        ) : (
          <form className="form-stack" onSubmit={find}>
            <p className="sheet-text takeover-note">{t(`${P}.key.text`)}</p>
            <div className="form-field">
              <CaptureGuard />
              <label htmlFor={`${id}-key`}>{t(`${P}.key.field`)}</label>
              <input
                ref={keyField}
                id={`${id}-key`}
                className="mono"
                type="password"
                data-testid="takeover-key"
                data-autofocus
                value={key}
                autoComplete="off"
                spellCheck={false}
                aria-invalid={problem !== null || undefined}
                aria-describedby={`${id}-hint ${id}-problem`}
                onChange={(e) => {
                  if (busy) return;
                  setKey(e.target.value);
                  setProblem(null);
                }}
              />
              <span className="field-hint" id={`${id}-hint`}>
                {t(`${P}.key.hint`)}
              </span>
            </div>
            {line}
            <div className="sheet-actions">
              <DashButton variant="tintedGray" size="large" type="button" data-dismiss onClick={onClose}>
                {t("common.cancel")}
              </DashButton>
              <DashButton variant="filledBlue" size="large" type="submit" data-testid="takeover-find" disabled={busy || key.trim() === ""}>
                {busy && <span className="spinner" aria-hidden="true" />}
                {t(busy ? `${P}.key.finding` : `${P}.key.find`)}
              </DashButton>
            </div>
          </form>
        )}
      </Sheet>
      <GrantSheet grants={grants} />
    </>
  );
}
