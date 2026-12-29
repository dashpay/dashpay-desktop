import { cloneElement, useEffect, useId, useRef, useState, type InputHTMLAttributes, type ReactElement } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { ShieldedSpendQuote, TokenBalance, TokenInfo } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { device } from "../../app/device";
import { useBackHandler } from "../../app/navigation";
import { useCompact } from "../../app/layout";
import { ChoiceOnPhone } from "../../components/adaptive";
import { AddressLine } from "../../components/AddressLine";
import { AmountInput, useKeypad } from "../../components/AmountInput";
import { DashButton } from "../../components/basics";
import { PasteButton } from "../../components/PasteButton";
import { pasteGuard } from "./pasteGuard";
import { DetailRow } from "../../components/detail";
import { Sheet } from "../../components/sheet";
import { sendErrorText, sendMayHaveGone, sendProblem, tokenKeys, tokenName, tokenUnits, typedTokens, type SendSource } from "../../dashpay/tokens";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { GrantModel, namedElsewhere } from "../../tools/grant";
import { GrantSheet } from "../tools/common";
import type { TokenShow } from "./TokensCard";

const IDENTITY_FEE_CAP = "300000000";

/** A transfer as Review shows it: what is sent, to whom, from where. */
interface Transfer {
  source: SendSource;
  /** The identity an Identity transfer is sent from; `null` for a Shielded one. */
  identity: string | null;
  recipient: string;
  /** In the token's smallest unit, as sent. */
  raw: string;
  /** As typed, as Review shows it. */
  amount: string;
  note: string | null;
}

const PROBLEM_COPY = {
  invalidAmount: "tokens.detail.sendSheet.invalidAmount",
  tooLarge: "tokens.detail.sendSheet.tooLarge",
  insufficient: "tokens.detail.sendSheet.insufficient",
  invalidRecipient: "tokens.detail.sendSheet.invalidRecipient",
  ownIdentity: "tokens.detail.sendSheet.ownIdentity",
  longNote: "tokens.detail.sendSheet.longNote",
  unavailableSource: "tokens.detail.sendSheet.unavailableSource",
} as const;

export function TokenSendSheet({ walletId, identity, row, token, show, stale = false, onSendActive, onClose }: { walletId: string; identity: string | null; row: TokenBalance; token: TokenInfo; show: TokenShow; stale?: boolean; onSendActive?: (active: boolean) => void; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const compact = useCompact();
  const keypad = useKeypad();
  const client = useQueryClient();
  const [source, setSource] = useState<SendSource>(token.hasShieldedPool || !identity ? "shielded" : "identity");
  const [recipient, setRecipient] = useState("");
  const [pasted, setPasted] = useState(false);
  const [amount, setAmount] = useState("");
  const [note, setNote] = useState("");
  // What Review shows, the quote is for and Confirm sends: fixed when Review opens.
  const [review, setReview] = useState<Transfer | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [quote, setQuote] = useState<{ for: Transfer; quote: ShieldedSpendQuote } | null>(null);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const [outcome, setOutcome] = useState<"done" | "pending" | null>(null);
  const [grants] = useState(() => new GrantModel(b));
  useModel(grants);
  useEffect(() => () => grants.cancel(), [grants]);
  const to = recipient.trim();
  const withNote = source === "identity" && token.keepsTransferHistory;
  const problem = sendProblem({ source, recipient: to, amount, note: withNote ? note : "", token, row, identity });
  const raw = tokenUnits(amount, token.decimals);
  const name = tokenName(token);
  const sources: { value: SendSource; label: string }[] = [
    ...(token.hasShieldedPool ? [{ value: "shielded" as const, label: t("tokens.detail.sendSheet.shielded") }] : []),
    ...(identity ? [{ value: "identity" as const, label: t("tokens.detail.sendSheet.identity") }] : []),
  ];
  const recipientSet = to !== "" && problem !== "unavailableSource" && problem !== "invalidRecipient" && problem !== "ownIdentity";

  const quoteRun = useRef(0);
  const fetchQuote = async (transfer: Transfer) => {
    const run = ++quoteRun.current;
    setQuote(null);
    try {
      const next = await b.shieldedTokenQuote(walletId, token.tokenId, transfer.raw, transfer.recipient);
      if (run === quoteRun.current) setQuote({ for: transfer, quote: next });
    } catch (e) {
      if (run === quoteRun.current) setError(sendErrorText(e, "quote"));
    }
  };

  const startReview = () => {
    if (problem !== null || raw === null) return;
    const transfer: Transfer = { source, identity: source === "identity" ? identity : null, recipient: to, raw, amount: typedTokens(amount) ?? amount, note: withNote && note ? note : null };
    setError(null);
    setReview(transfer);
    if (transfer.source === "shielded") void fetchQuote(transfer);
  };

  const quoted = review !== null && quote?.for === review ? quote.quote : null;

  const submit = async () => {
    const transfer = review;
    if (inFlight.current || transfer === null || stale) return;
    // What Review shows is checked again as it is sent, and a Shielded send goes only under the quote
    // taken for exactly it.
    const sender = transfer.source === "identity" ? identity : null;
    const now = sender === transfer.identity ? sendProblem({ source: transfer.source, recipient: transfer.recipient, amount: transfer.amount, note: transfer.note ?? "", token, row, identity }) : "unavailableSource";
    if (now !== null || tokenUnits(transfer.amount, token.decimals) !== transfer.raw) {
      setError(t(PROBLEM_COPY[now ?? "invalidAmount"]));
      return;
    }
    if (transfer.source === "shielded" && quote?.for !== transfer) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    onSendActive?.(true);
    let keepMounted = false;
    try {
      const maxCredits = transfer.source === "shielded" ? quote!.quote.totalCredits : IDENTITY_FEE_CAP;
      // Its review is not the grant's host: the request carries what Review showed, for its PIN step.
      const said = { head: t("components.pinStep.action.send", { amount: `${transfer.amount} ${tokenName(token)}` }), tail: t("components.pinStep.tail.send", { who: transfer.recipient }) };
      const result = await grants.withGrant(
        { kind: "platformOp", maxDuffs: 0, maxCredits, handsOver: true },
        walletId,
        (g) => b.tokenTransfer(walletId, transfer.identity, token.tokenId, transfer.raw, transfer.recipient, transfer.source, transfer.note, g.id),
        grants.epoch,
        undefined,
        namedElsewhere(said),
      );
      if (result) {
        keepMounted = true;
        setOutcome(result.value.state);
        await client.invalidateQueries({ queryKey: tokenKeys.all(walletId) });
      }
    } catch (e) {
      keepMounted = true;
      if (sendMayHaveGone(e)) {
        setOutcome("pending");
        await client.invalidateQueries({ queryKey: tokenKeys.all(walletId) });
        return;
      }
      setError(sendErrorText(e, "send"));
      if (transfer.source === "shielded") void fetchQuote(transfer);
    } finally {
      inFlight.current = false;
      setBusy(false);
      if (!keepMounted) onSendActive?.(false);
    }
  };

  if (outcome) {
    return (
      <Sheet title={t("tokens.detail.sendSheet.title", { name })} width="small" testId="token-send-sheet" onClose={onClose}>
        <p className="form-ok" role="status" data-testid="token-send-success" data-state={outcome}>
          {outcome === "pending" ? t("tokens.detail.sendSheet.pendingText", { name }) : t("tokens.detail.sendSheet.successText", { name })}
        </p>
        <div className="sheet-actions">
          <DashButton variant="filledBlue" size="large" onClick={onClose}>
            {t("tokens.detail.sendSheet.close")}
          </DashButton>
        </div>
      </Sheet>
    );
  }

  return (
    <>
      <Sheet title={review ? t("tokens.detail.sendSheet.reviewTitle") : t("tokens.detail.sendSheet.title", { name })} width="small" testId="token-send-sheet" closable={!busy && !grants.lock.working} onClose={onClose}>
        {review ? (
          <TokenSendReview
            token={token}
            source={review.source}
            identity={review.identity}
            recipient={review.recipient}
            amount={review.amount}
            note={review.note}
            quote={quoted}
            error={error}
            busy={busy}
            stale={stale}
            locked={grants.lock.working}
            show={show}
            onBack={() => {
              quoteRun.current++;
              setQuote(null);
              setError(null);
              setReview(null);
              onSendActive?.(false);
            }}
            onConfirm={() => void submit()}
          />
        ) : (
          <form
            className="tokens-add-form"
            onSubmit={(e) => {
              e.preventDefault();
              startReview();
            }}
          >
            {compact ? (
              <div className="ph-group token-send-source">
                <ChoiceOnPhone title={t("tokens.detail.sendSheet.source")} choices={sources} current={source} onPick={setSource} disabled={sources.length < 2} testId="token-send-source">
                  {null}
                </ChoiceOnPhone>
              </div>
            ) : (
              <fieldset className="topup-choices">
                <legend>{t("tokens.detail.sendSheet.source")}</legend>
                <label className="topup-choice">
                  <input type="radio" name="token-send-source" checked={source === "shielded"} onChange={() => setSource("shielded")} disabled={!token.hasShieldedPool} />
                  {t("tokens.detail.sendSheet.shielded")}
                </label>
                <label className="topup-choice">
                  <input type="radio" name="token-send-source" checked={source === "identity"} onChange={() => setSource("identity")} disabled={!identity} />
                  {t("tokens.detail.sendSheet.identity")}
                </label>
              </fieldset>
            )}
            <TokenField
              label={t("tokens.detail.sendSheet.recipient")}
              shown={recipient}
              paste={(text) => {
                if (!text) return;
                setRecipient(text);
                setPasted(true);
              }}
              pasteTestId="token-send-paste"
            >
              <input
                className="mono"
                data-testid="token-send-recipient"
                spellCheck={false}
                autoComplete="off"
                placeholder={source === "identity" ? t("tokens.detail.sendSheet.identityPlaceholder") : t("tokens.detail.sendSheet.shieldedPlaceholder")}
                value={recipient}
                onChange={(e) => {
                  setRecipient(e.target.value);
                  setPasted(false);
                }}
              />
            </TokenField>
            {keypad ? (
              <div className="ph-amount-row token-send-amount">
                <label className="form-field ph-amount-track">
                  {t("tokens.detail.sendSheet.amount")}
                  <AmountInput data-testid="token-send-amount" autoComplete="off" placeholder="0" dock={pasted && recipientSet && amount === ""} value={amount} onValue={setAmount} />
                </label>
                <p className="ph-amount-sub" data-testid="token-send-unit">
                  <bdi>{name}</bdi>
                </p>
              </div>
            ) : (
              <label className="form-field">
                {t("tokens.detail.sendSheet.amount")}
                <AmountInput data-testid="token-send-amount" value={amount} onValue={setAmount} />
              </label>
            )}
            {withNote && (
              <label className="form-field">
                {t("tokens.detail.sendSheet.note")}
                <input value={note} onChange={(e) => setNote(e.target.value)} />
              </label>
            )}
            {source === "identity" && <p className="field-hint">{t("tokens.detail.sendSheet.public")}</p>}
            <p className="form-problem token-send-problem" role="alert" data-testid="token-send-problem">
              {(recipient || amount) && problem ? t(PROBLEM_COPY[problem]) : ""}
            </p>
            <div className="sheet-actions">
              <DashButton variant="tintedGray" type="button" data-dismiss onClick={onClose}>
                {t("tokens.detail.sendSheet.cancel")}
              </DashButton>
              <DashButton variant="filledBlue" type="submit" data-testid="token-send-review" disabled={problem !== null}>
                {t("tokens.detail.sendSheet.review")}
              </DashButton>
            </div>
          </form>
        )}
      </Sheet>
      <GrantSheet grants={grants} />
    </>
  );
}

export function TokenSendReview({ token, source, identity = null, recipient, amount, note, quote, error, busy, stale = false, locked = false, show, onBack, onConfirm }: {
  token: TokenInfo;
  source: SendSource;
  identity?: string | null;
  recipient: string;
  amount: string;
  note: string | null;
  quote: ShieldedSpendQuote | null;
  error: string | null;
  busy: boolean;
  stale?: boolean;
  locked?: boolean;
  show: TokenShow;
  onBack: () => void;
  onConfirm: () => void;
}) {
  const t = useT();
  // On a phone, the header Back arrow and system Back return from Review to the filled form,
  // matching the step's Back button instead of closing Send and discarding what was typed.
  useBackHandler(true, () => {
    if (!busy && !locked) onBack();
  });
  const waiting = source === "shielded" && quote === null;
  return (
    <div className="token-review" data-testid="token-send-review-step">
      <dl className="detail-list">
        <DetailRow label={t("tokens.detail.sendSheet.source")} testId="token-send-source-review">
          {source === "shielded" ? t("tokens.detail.sendSheet.shielded") : t("tokens.detail.sendSheet.identity")}
        </DetailRow>
        {source === "identity" && identity && (
          <DetailRow label={t("tokens.detail.sendSheet.identity")} testId="token-send-identity-review">
            <span className="mono">{identity}</span>
          </DetailRow>
        )}
        <DetailRow label={t("tokens.detail.sendSheet.amount")} testId="token-send-amount-review">
          <bdi dir="ltr">{amount}</bdi> {tokenName(token)}
        </DetailRow>
        <DetailRow label={t("tokens.detail.sendSheet.recipient")} testId="token-send-recipient-review">
          <span className="mono">{recipient}</span>
        </DetailRow>
        {note && <DetailRow label={t("tokens.detail.sendSheet.note")}>{note}</DetailRow>}
        {source === "shielded" ? (
          <DetailRow label={t("tokens.detail.sendSheet.fee")} testId="token-send-fee">
            <bdi dir="ltr">{quote ? show.credits(quote.feeCredits) : t("tokens.detail.sendSheet.checking")}</bdi>
          </DetailRow>
        ) : (
          <DetailRow label={t("tokens.detail.sendSheet.maxFee")} testId="token-send-fee">
            <bdi dir="ltr">{show.credits(IDENTITY_FEE_CAP)}</bdi>
          </DetailRow>
        )}
      </dl>
      <p className="form-problem token-send-problem" role="alert" data-testid="token-send-error">
        {error ?? ""}
      </p>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" type="button" disabled={busy} onClick={onBack}>
          {t("tokens.detail.sendSheet.back")}
        </DashButton>
        <DashButton variant="filledBlue" type="button" data-testid="token-send-confirm" disabled={busy || waiting || stale} onClick={onConfirm}>
          {busy ? t("tokens.detail.sendSheet.sending") : t("tokens.detail.sendSheet.confirm")}
        </DashButton>
      </div>
    </div>
  );
}

/** A field and its label. On a phone the label is read out, not shown (the field's placeholder says
 * what it takes), and where the clipboard can be read Paste sits at the field's end. */
export function TokenField({ label, shown, paste, pasteTestId, children }: { label: string; shown: string; paste: (text: string | null) => void; pasteTestId: string; children: ReactElement<InputHTMLAttributes<HTMLInputElement>> }) {
  const t = useT();
  const id = useId();
  const [editing, setEditing] = useState(false);
  const [guard] = useState(pasteGuard);
  const control = useRef<HTMLDivElement>(null);
  // A submit is the field's value taken as it is: a Paste still out is as stale as after a hand edit.
  useEffect(() => {
    const form = control.current?.closest("form");
    form?.addEventListener("submit", guard.edit);
    return () => form?.removeEventListener("submit", guard.edit);
  }, [guard]);
  if (!useCompact()) {
    return (
      <label className="form-field">
        {label}
        {children}
      </label>
    );
  }
  return (
    <div className="form-field tokens-field">
      <label className="sr-only" htmlFor={id}>
        {label}
      </label>
      <div ref={control} className="pay-recipient-control tokens-field-control" onFocus={() => setEditing(true)} onBlur={() => setEditing(false)} onInput={guard.edit}>
        {cloneElement(children, { id })}
        {!editing && shown.trim() !== "" && (
          <span className="tokens-field-shown" aria-hidden="true">
            <AddressLine address={shown.trim()} mono />
          </span>
        )}
        {(device.info.capabilities.pasteText || device.info.capabilities.pasteButton) && (
          <span className="pay-recipient-tools">
            <PasteButton
              className="pay-recipient-tool"
              data-testid={pasteTestId}
              label={t("components.scanner.paste")}
              onMouseDown={(e) => e.preventDefault()}
              onPress={guard.start}
              onText={(text) => guard.accept() && paste(text)}
            />
          </span>
        )}
      </div>
    </div>
  );
}
