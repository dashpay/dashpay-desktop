// The payment's result (UX-SPEC §4.7, U-03 D10): sent, outcome unknown (the engine holds the
// prepared transaction, so Try again repeats the broadcast), or not sent. Once unknown, a
// payment never becomes "not sent": a retry's failure stays unknown.

import { useEffect, useId, useRef, useState } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { CompactOnly } from "../../components/adaptive";
import { AmountText, DashButton, Icon, VisuallyHidden } from "../../components/basics";
import { DetailsPanel } from "../../components/ReviewSummary";
import { CopyValue, DetailRow } from "../../components/detail";
import type { UsedIcon } from "../../components/icons";
import { Sheet } from "../../components/sheet";
import { useUi } from "../../app/ui";
import { FiatLine, useFiat } from "../../fiat/rates";
import { useDisplay } from "../../format/display";
import { messageTable, useT } from "../../i18n";
import { broadcastFailure, paysGiftOrder, type Outcome, type Sending } from "./model";
import { ArrivalSeen } from "./ArrivalSeen";
import type { DraftApi } from "./useDraft";

const TITLE: Readonly<Record<Outcome["kind"], string>> = messageTable("pay.result.title", ["sent", "unknown", "failed"]);

const ICON: Record<Outcome["kind"], UsedIcon> = {
  sent: "txDetailSent",
  unknown: "messageWarning",
  failed: "txDetailError",
};

/** The merchant's own words, under the wallet's: marked as theirs, and a long one scrolls inside its box. */
function MerchantMemo({ memo }: { memo: string }) {
  const t = useT();
  const id = useId();
  return (
    <div className="merchant-memo" data-testid="pay-result-memo">
      <span id={id} className="detail-label">
        {t("pay.request.ack.memo")}
      </span>
      <p className="merchant-memo-text" dir="auto" role="group" aria-labelledby={id} tabIndex={0} data-testid="pay-result-memo-text">
        {memo}
      </p>
    </div>
  );
}

export function ResultSheet({
  outcome,
  network,
  draft,
  returnFocus,
  retrying,
  allowRetry = true,
  to = null,
  onRetry,
  onDone,
  onReview,
  away = false,
  walletId,
}: {
  /** Who was paid, as the review named them (the phone's sent state says it under the amount). */
  to?: string | null;
  outcome: Outcome;
  /** Whose payment it is, where an earlier one can be in its way. */
  walletId?: string;
  network: NetworkInfo;
  /** Repeats an unknown payment's broadcast; `null` where it is never tried again. */
  draft: Pick<DraftApi, "broadcast" | "sentNote" | "giftOrder" | "giftOrderId"> | null;
  returnFocus: () => HTMLElement | null;
  /** A Try again is running, perhaps from before a lock. */
  retrying: boolean;
  allowRetry?: boolean;
  /** Starts a Try again: where its outcome goes, or `null` when there is none to run. */
  onRetry: () => ((o: Outcome) => void) | null;
  /** `show`: open the transaction in Activity. */
  onDone: (show: boolean) => void;
  /** Opens the review again with a new estimate, for a payment that changed before it was signed. */
  onReview?: () => void;
  /** Its page is gone: there is no payment to go back to. */
  away?: boolean;
}) {
  const t = useT();
  const [running, setRunning] = useState(false);
  const busy = running || retrying;
  const canRetry = outcome.kind === "unknown" && outcome.retry && allowRetry;
  // Finished retries, for a harness that must not miss a fast one's busy state (DP3-06 Sol r1 #1).
  const [tries, setTries] = useState(0);
  const shown = useDisplay(network);
  const unit = shown.name;
  const fiat = useFiat();
  const compact = useCompact();
  const discreet = useUi((s) => s.discreet);
  const waits = outcome.kind !== "failed" && outcome.waits === true;
  const succeeded = outcome.kind === "sent" && !waits;
  useEffect(() => device.haptic(succeeded ? "success" : outcome.kind === "failed" ? "error" : "warning"), [outcome.kind, succeeded]);

  const retryButton = useRef<HTMLButtonElement>(null);
  const retry = async () => {
    if (!canRetry || busy || !draft) return;
    const settle = onRetry();
    if (!settle) return;
    if (retryButton.current === document.activeElement) retryButton.current?.closest<HTMLElement>('[role="dialog"]')?.focus();
    setRunning(true);
    const { txid: held, draft: d, prepared, amount, fee, note, waits: w } = outcome;
    try {
      const { txid } = await draft.broadcast(d, prepared);
      settle({ kind: "sent", txid, amount, fee, note, waits: w, ...draft.sentNote?.(prepared) });
    } catch (e) {
      settle(broadcastFailure(e, shown.chain, { txid: held, draft: d, prepared, amount, fee, note, waits: w }, false, shown.amountUnit, false, paysGiftOrder(draft)));
    } finally {
      setRunning(false);
      setTries((n) => n + 1);
    }
  };
  // The button was disabled while the retry ran: focus goes back to it, or to Close, unless the
  // user moved it meanwhile.
  const closeButton = useRef<HTMLButtonElement>(null);
  const heldAt = useRef<Element | null>(null);
  useEffect(() => {
    if (busy) {
      heldAt.current ??= document.activeElement;
      return;
    }
    const held = heldAt.current;
    heldAt.current = null;
    if (outcome.kind !== "unknown") return;
    const a = document.activeElement;
    if (a !== held && a !== document.body && a !== closeButton.current?.closest('[role="dialog"]')) return;
    (canRetry ? retryButton : closeButton).current?.focus();
  }, [busy, canRetry, outcome]);

  const facts = outcome.kind !== "failed" && (
    <dl className="detail-list card-l1" data-testid="pay-result-facts">
      <DetailRow label={t("pay.result.networkFee")}>
        <AmountText text={shown.exact(outcome.fee)} unitName={unit} glyph={false} />
      </DetailRow>
      {outcome.txid && (
        <DetailRow label={t("pay.result.txid")} testId="pay-result-txid">
          <CopyValue value={outcome.txid} action={t("pay.result.copyTxid")} mono truncate />
        </DetailRow>
      )}
    </dl>
  );
  return (
    <Sheet title={TITLE[outcome.kind]} width="small" testId="pay-result" takesPlaceOf={["pay-confirm", "pay-sending"]} returnFocus={returnFocus} onClose={() => !busy && onDone(false)}>
      <div className={`result result-${outcome.kind}`} data-testid={`pay-result-${outcome.kind}`} data-retries={tries} data-result-success={outcome.kind === "sent" || undefined}>
        {/* One mark size for every outcome on a phone, the sent ring's (B-28). */}
        <Icon id={ICON[outcome.kind]} size={compact ? 64 : 50} />
        {succeeded && <SuccessMark />}
        {outcome.kind === "failed" ? (
          <p className="result-text" role="alert" data-testid="pay-result-text">
            {outcome.review && !onReview ? `${outcome.text} ${t("pay.result.changedHint")}` : outcome.text}
            {outcome.earlier && walletId && <ArrivalSeen walletId={walletId} txid={outcome.earlier.arrived} />}
          </p>
        ) : (
          <>
            <AmountText className="result-amount" text={shown.exact(outcome.amount)} unitName={unit} glyphFactor={0.8} />
            <CompactOnly>
              <FiatLine fiat={fiat} duffs={outcome.amount} hidden={discreet} className="result-fiat" testId="pay-result-fiat" />
            </CompactOnly>
            {to && (
              <CompactOnly>
                <p className="result-to" data-testid="pay-result-to">
                  {t.rich("pay.result.to", { name: <span className="result-to-name verbatim">{to}</span> })}
                </p>
              </CompactOnly>
            )}
            {waits && (
              <p className="result-text" data-testid="pay-result-waits">
                {t("pay.result.waits")}
              </p>
            )}
            {outcome.kind === "unknown" && (
              <p className="result-text" role="alert" data-testid="pay-result-text">
                {t("pay.result.unknownText", { text: outcome.text })}
              </p>
            )}
          </>
        )}
      </div>
      {/* A phone's sent state is the mark, the amount and who: the fee and txid are under View details. */}
      {outcome.kind === "sent" ? (
        compact ? (
          <>
            {outcome.note && <p className="result-text" data-testid="pay-result-note">{outcome.note}</p>}
            {outcome.memo && <MerchantMemo memo={outcome.memo} />}
          </>
        ) : <DetailsPanel testId="pay-result-details" summary={t("transfer.outcome.details")}>
          {facts}
          <div className="transfer-outcome-details">
            {outcome.note && <p data-testid="pay-result-note">{outcome.note}</p>}
            {outcome.memo && <MerchantMemo memo={outcome.memo} />}
            <DashButton variant="tintedBlue" size="medium" data-testid="pay-result-show" onClick={() => onDone(true)}>
              {t("pay.result.show")}
            </DashButton>
          </div>
        </DetailsPanel>
      ) : outcome.kind === "failed" && outcome.error ? (
        <ErrorDetails error={outcome.error} />
      ) : compact && facts ? <div className="result-facts review-rows">{facts}</div> : facts}
      {/* A phone's actions stay while a retry runs: Try again says it is sending, in its place (B-03);
          its sent actions are in reading order, View details over Done (D-60). The window keeps its
          status line in place of the actions. */}
      <div className={outcome.kind === "sent" && compact ? "sheet-actions is-reading-order" : "sheet-actions"} style={busy && !compact ? { display: "none" } : undefined}>
        {outcome.kind === "sent" && (
          <>
            <CompactOnly>
              <DashButton variant="tintedBlue" size="large" data-testid="pay-result-view" onClick={() => onDone(true)}>
                {t("pay.result.view")}
              </DashButton>
            </CompactOnly>
            <DashButton variant="filledBlue" size="large" data-testid="pay-result-close" data-result-action onClick={() => onDone(false)}>
              {t("transfer.outcome.done")}
            </DashButton>
          </>
        )}
        {outcome.kind === "unknown" && (
          <>
            <DashButton ref={closeButton} variant="tintedGray" size="large" data-testid="pay-result-close" data-autofocus={!canRetry || undefined} disabled={busy} onClick={() => onDone(false)}>
              {t("pay.result.close")}
            </DashButton>
            {(canRetry || busy) && (
              <DashButton ref={retryButton} variant="filledBlue" size="large" data-testid="pay-result-retry" data-autofocus busy={busy} disabled={busy} onClick={() => void retry()}>
                {busy ? t("pay.result.sending") : t("pay.result.retry")}
              </DashButton>
            )}
          </>
        )}
        {outcome.kind === "failed" &&
          (outcome.review && onReview ? (
            <DashButton variant="filledBlue" size="large" data-testid="pay-result-review" data-autofocus onClick={() => { onDone(false); onReview(); }}>
              {t("pay.result.reviewAgain")}
            </DashButton>
          ) : (
            <DashButton variant="filledBlue" size="large" data-testid="pay-result-back" data-autofocus onClick={() => onDone(false)}>
              {away ? t("pay.result.close") : t("pay.result.back")}
            </DashButton>
          ))}
      </div>
      {compact ? <VisuallyHidden><span role="status">{busy ? t("pay.result.sendingText") : ""}</span></VisuallyHidden> : busy && <p role="status" className="sheet-text">{t("pay.result.sendingText")}</p>}
    </Sheet>
  );
}

/** The phone's sent mark: a ring and a check drawn in, still where motion is reduced. */
function SuccessMark() {
  return (
    <svg className="success-mark" viewBox="0 0 56 56" width="56" height="56" aria-hidden="true" data-testid="pay-result-mark">
      <circle className="success-mark-ring" cx="28" cy="28" r="26" />
      <path className="success-mark-check" d="M17 29.5l7.5 7.5L39.5 21" pathLength={1} />
    </svg>
  );
}

/** A payment whose broadcast is still running when its form comes back (after an unlock): held up
 * until the result replaces it, so nothing behind it looks unsent. */
export function SendingSheet({ sending, network, onClose }: { sending: Sending; network: NetworkInfo; onClose: () => void }) {
  const t = useT();
  const shown = useDisplay(network);
  return (
    <Sheet title={t("pay.result.sendingTitle")} width="small" testId="pay-sending" takesPlaceOf="pay-confirm" onClose={onClose}>
      <div className="result" role="status">
        <span className="spinner" aria-hidden="true" />
        <AmountText className="result-amount" text={shown.exact(sending.amount)} unitName={shown.name} glyphFactor={0.8} />
        <p className="result-text">{t("pay.result.sendingText")}</p>
      </div>
    </Sheet>
  );
}

/** A refusal's code, opened in place under the sentence that says what happened, which it never covers. */
function ErrorDetails({ error }: { error: string }) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  return (
    <div className="disclosure card-l1 result-error-details" data-testid="pay-result-error">
      <button type="button" className="disclosure-toggle" aria-expanded={open} aria-controls={`${id}-panel`} data-testid="pay-result-error-toggle" onClick={() => setOpen(!open)}>
        {t("transfer.outcome.details")}
      </button>
      {open && (
        <div id={`${id}-panel`} className="review-rows" data-testid="pay-result-error-panel">
          <dl className="detail-list result-error">
            <DetailRow label={t("pay.result.errorCode")} testId="pay-result-error-code">
              <CopyValue value={error} action={t("pay.result.copyError")} mono ltr />
            </DetailRow>
          </dl>
        </div>
      )}
    </div>
  );
}
