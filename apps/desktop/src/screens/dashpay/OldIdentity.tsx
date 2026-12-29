// "Have a private key for an old identity?": moves a username here from an identity this wallet
// doesn't hold (#2095). The key is asked for, used to look up the identity's usernames and to sign
// the move, and dropped when the sheet goes back or closes. It is never stored.

import { useEffect, useId, useRef, useState, type FormEvent, type RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useBackend, useWallets } from "../../api/queries";
import { useStillOpen } from "../../app/stillOpen";
import { CaptureGuard } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { CopyValue, DetailRow } from "../../components/detail";
import { Sheet } from "../../components/sheet";
import { checkErrorText, mayHaveMoved, moveErrorText, readMovedNames, refusalText, type FoundOldIdentity } from "../../dashpay/oldIdentity";
import { PROFILE_COPY } from "../../dashpay/profile";
import { useT } from "../../i18n";
import { useEmptied } from "../../app/emptiedField";

const P = "dashpay.oldIdentity";

/** Nothing for a wallet without its keys: it couldn't manage a username that moved here. */
export function OldIdentityOffer({ walletId, buttonRef, onOpen }: { walletId: string; buttonRef: RefObject<HTMLButtonElement | null>; onOpen: () => void }) {
  const t = useT();
  const wallet = useWallets().data?.find((w) => w.walletId === walletId);
  if (wallet?.watchOnly) return null;
  return (
    <div className="old-identity-offer" data-testid="old-identity-offer">
      <div className="old-identity-offer-text">
        <strong>{t(`${P}.offer.title`)}</strong>
        <span className="field-hint">{t(`${P}.offer.text`)}</span>
      </div>
      <DashButton variant="tintedBlue" size="small" data-testid="old-identity-open" aria-haspopup="dialog" ref={buttonRef} onClick={onOpen}>
        {t(`${P}.offer.action`)}
      </DashButton>
    </div>
  );
}

export function OldIdentitySheet({ walletId, identity, returnFocus, onClose }: { walletId: string; identity: string; returnFocus: () => HTMLElement | null; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const queries = useQueryClient();
  const id = useId();
  const open = useStillOpen();
  const [key, setKey] = useState("");
  const keyField = useEmptied<HTMLInputElement>(key);
  const [found, setFound] = useState<FoundOldIdentity | null>(null);
  const [name, setName] = useState<string | null>(null);
  const [moved, setMoved] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const running = useRef(false);
  /** A move failed: it may still have landed, so the names are read once more as the sheet goes. */
  const unanswered = useRef(false);
  /** The names a move of which `mayHaveMoved`. */
  const unsure = useRef(new Set<string>());
  /** What went wrong, worded as it is shown: a change of language changes it too. */
  const [problem, setProblem] = useState<{ text: () => string } | null>(null);

  /** Runs one call at a time. What it answers shows as the sheet stops being busy, in one render, so
   * the next step's controls can take focus. */
  const run = async (act: () => Promise<() => void>, say: (e: unknown) => () => string) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setProblem(null);
    const show = await act().catch((e: unknown) => {
      const text = say(e);
      return () => setProblem({ text });
    });
    running.current = false;
    if (!open.current) return;
    show();
    setBusy(false);
  };
  const choose = (next: FoundOldIdentity) => {
    setFound(next);
    setName(next.names.length === 1 ? next.names[0] : null);
  };
  const find = (e: FormEvent) => {
    e.preventDefault();
    if (key.trim() === "") return;
    void run(async () => {
      const check = await b.oldIdentityCheck(walletId, identity, key.trim());
      return () => (check.kind === "ready" ? choose(check) : setProblem({ text: () => refusalText(check) }));
    }, (e) => () => checkErrorText(e));
  };
  const readNames = () => void readMovedNames(b, queries, walletId, identity);
  useEffect(() => () => {
    if (unanswered.current) void readMovedNames(b, queries, walletId, identity);
  }, [b, queries, walletId, identity]);
  const move = (from: string, label: string) =>
    void run(async () => {
      await b.oldIdentityTransfer(walletId, identity, from, label, key.trim());
      readNames();
      return () => {
        setMoved(label);
        if (found?.names.length === 1) setKey("");
      };
    }, (e) => {
      unanswered.current = true;
      const earlier = unsure.current.has(label);
      if (mayHaveMoved(e)) unsure.current.add(label);
      if (!open.current) readNames();
      return () => moveErrorText(e, earlier);
    });
  const back = () => {
    setKey("");
    setFound(null);
    setProblem(null);
  };
  const line = (
    <p className="form-problem" role="alert" id={`${id}-problem`} data-testid="old-identity-problem">
      {problem?.text()}
    </p>
  );

  const left = found?.names.filter((n) => n !== moved) ?? [];
  const step = moved !== null ? "done" : found ? "choose" : "key";
  return (
    <Sheet title={t(step === "done" ? `${P}.done.title` : `${P}.title`)} width="small" testId="old-identity-sheet" focusKey={step} closable={!busy || step === "key"} returnFocus={returnFocus} onClose={onClose}>
      {step === "done" ? (
        <div className="form-stack" data-testid="old-identity-done">
          <p className="sheet-text verbatim" role="status">
            {t.rich(`${P}.done.text`, { username: <bdi dir="ltr">{`@${moved}`}</bdi> })}
          </p>
          <p className="field-hint old-identity-note">{t(`${P}.done.contacts`)}</p>
          <div className="sheet-actions">
            {left.length > 0 && (
              <DashButton
                variant="tintedBlue"
                size="large"
                data-testid="old-identity-another"
                onClick={() => {
                  choose({ ...found!, names: left });
                  setMoved(null);
                }}
              >
                {t(`${P}.done.another`)}
              </DashButton>
            )}
            <DashButton variant="filledBlue" size="large" data-testid="old-identity-finish" data-result-action onClick={onClose}>
              {t(`${P}.done.done`)}
            </DashButton>
          </div>
        </div>
      ) : found ? (
        <form
          className="form-stack"
          onSubmit={(e) => {
            e.preventDefault();
            if (name !== null) move(found.identity, name);
          }}
        >
          {found.names.length > 1 && (
            <fieldset className="topup-choices old-identity-names" aria-labelledby={`${id}-names`} disabled={busy}>
              <span className="field-hint" id={`${id}-names`}>
                {t(`${P}.choose.title`)}
              </span>
              {found.names.map((label, i) => (
                <label key={label} className="topup-choice" data-testid="old-identity-name" data-name={label}>
                  <input type="radio" name={`${id}-name`} checked={name === label} data-autofocus={i === 0 || undefined} onChange={() => { setName(label); setProblem(null); }} />
                  <bdi className="topup-choice-amount verbatim" dir="ltr">{`@${label}`}</bdi>
                </label>
              ))}
            </fieldset>
          )}
          <dl className="detail-list card-l1">
            {found.names.length === 1 && (
              <DetailRow label={t(`${P}.choose.name`)} testId="old-identity-only-name">
                <bdi className="verbatim" dir="ltr">{`@${found.names[0]}`}</bdi>
              </DetailRow>
            )}
            <DetailRow label={t(`${P}.choose.from`)} testId="old-identity-from">
              <CopyValue value={found.identity} action={PROFILE_COPY.copyIdentityId} mono truncate line />
            </DetailRow>
            <DetailRow label={t(`${P}.choose.to`)} testId="old-identity-to">
              <CopyValue value={identity} action={PROFILE_COPY.copyIdentityId} mono truncate line />
            </DetailRow>
          </dl>
          <p className="sheet-text old-identity-note">{t(`${P}.only`)}</p>
          <p className="field-hint old-identity-note">{t(`${P}.choose.fee`)}</p>
          {line}
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" type="button" data-testid="old-identity-back" disabled={busy} onClick={back}>
              {t("marketplace.back")}
            </DashButton>
            <DashButton variant="filledBlue" size="large" type="submit" data-testid="old-identity-move" arm data-autofocus={found.names.length === 1 || undefined} disabled={busy || name === null} aria-describedby={`${id}-problem`}>
              {busy && <span className="spinner" aria-hidden="true" />}
              {t(busy ? `${P}.choose.moving` : `${P}.choose.confirm`)}
            </DashButton>
          </div>
        </form>
      ) : (
        <form className="form-stack" onSubmit={find}>
          <p className="sheet-text old-identity-note">{t(`${P}.key.text`)}</p>
          <p className="sheet-text old-identity-note">{t(`${P}.only`)}</p>
          <div className="form-field">
            <CaptureGuard />
            <label htmlFor={`${id}-key`}>{t(`${P}.key.field`)}</label>
            <input
              ref={keyField}
              id={`${id}-key`}
              className="mono"
              type="password"
              data-testid="old-identity-key"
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
            <DashButton variant="filledBlue" size="large" type="submit" data-testid="old-identity-find" disabled={busy || key.trim() === ""}>
              {busy && <span className="spinner" aria-hidden="true" />}
              {t(busy ? `${P}.key.finding` : `${P}.key.find`)}
            </DashButton>
          </div>
        </form>
      )}
    </Sheet>
  );
}
