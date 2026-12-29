import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { orderMessage } from "../../api/errorText";
import type { Bip70Failure, CtxPaymentRequest, NetworkInfo } from "../../api/generated/types";
import { useBackend, useLockStatus } from "../../api/queries";
import { WAITS_FOR_NETWORK } from "../../api/queryDefaults";
import { NotKept } from "../../app/KeptPage";
import { AmountText, DashButton, drawsGlyph } from "../../components/basics";
import { useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { ConfirmSheet } from "../pay/ConfirmSheet";
import { useEstimate, usePaySheets } from "../pay/form";
import { confirmedOf, DEFAULT_ADVANCED, failureText } from "../pay/model";
import { failureText as requestFailureText } from "../pay/paymentRequest";
import { requestSpec, useRequestDraft } from "../pay/PaymentRequestPay";
import { ResultSheet, SendingSheet } from "../pay/ResultSheet";
import { confirmSheetVisible, paymentSent, showExpiredNotice } from "./model";
import { CardMarketPrice } from "./CardMarketPrice";
import { ProviderIdentity } from "./ProviderIdentity";
import { EstimateNote } from "./EstimateNote";
import { useShieldedFunding } from "./funding";
import { OrderNextStep } from "./RedeemCard";

type Order = { id: string; expiresAt: number; status: string; txid: string | null; paymentUnknown: boolean; cents: number | null };

/** The way out of a request that did not open: fetch it again, a new price (it expired, or its
 * total is not CTX's price), or another store (CTX's request can't be paid here). */
function exitOf(failed: Bip70Failure | null, errored: boolean): "retry" | "newPrice" | "otherStore" | null {
  if (errored || failed?.kind === "fetchFailed") return "retry";
  if (failed?.kind === "expired" || failed?.kind === "invalidAmount") return "newPrice";
  return failed ? "otherStore" : null;
}

function formatRemaining(ms: number): string {
  const secs = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

/** Pays a CTX order that asks to be paid through a payment request (BIP70): dw-app fetches the
 * request from CTX's own domain only when this shows, checks its total is the order's price, and
 * pays exactly its outputs through the ordinary Pay sheets; then tells CTX. */
export function CtxRequestCheckout({
  order,
  request: quoted,
  network,
  walletId,
  inGraceWindow,
  onPaymentSent,
  merchantKey,
  onBuyAgain,
  onOtherStore,
}: {
  order: Order;
  request: CtxPaymentRequest;
  network: NetworkInfo;
  walletId: string;
  inGraceWindow: boolean;
  onPaymentSent: (txid: string) => void;
  merchantKey: string | undefined;
  onBuyAgain: (merchantKey: string) => void;
  onOtherStore?: () => void;
}) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const shown = useDisplay(network);
  const locked = useLockStatus().data?.state === "locked";
  const [paidHere, setPaidHere] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const deadlineMs = order.expiresAt * 1000;
    const initial = Date.now();
    setNow(initial);
    if (order.expiresAt <= 0 || initial >= deadlineMs) return;
    const tick = window.setInterval(() => {
      const current = Date.now();
      setNow(current);
      if (current >= deadlineMs) window.clearInterval(tick);
    }, 1000);
    return () => window.clearInterval(tick);
  }, [order.expiresAt]);
  const refresh = () => {
    void client.invalidateQueries({ queryKey: ["ctxGiftCards", walletId, "orders"] });
    void client.invalidateQueries({ queryKey: ["ctxGiftCards", walletId, "detail", order.id] });
  };
  const pending = paidHere || inGraceWindow || order.txid !== null || order.paymentUnknown;
  const remainingMs = order.expiresAt * 1000 - now;
  const expired = remainingMs <= 0;
  const payable = order.status === "unpaid" && !expired && !pending;
  const opened = useQuery({
    queryKey: ["ctxGiftCards", walletId, "request", order.id, attempt],
    queryFn: () => b.ctxGiftCardOpenRequest(walletId, order.id),
    enabled: payable && !locked,
    retry: false,
    ...WAITS_FOR_NETWORK,
    staleTime: Infinity,
    gcTime: 60_000,
  });
  const request = opened.data?.kind === "ready" ? opened.data.request : null;
  const send = useCallback((id: string, d: number, p: number) => b.ctxGiftCardRequestBroadcast(order.id, id, d, p), [b, order.id]);
  const draft = useShieldedFunding(walletId, useRequestDraft(walletId, locked, request, { send, provider: t("giftCards.ctxName") }), network, order.expiresAt, { purchase: { provider: "ctx", order: order.id, duffs: quoted.duffs } });
  const sheets = usePaySheets(`ctxRequest:${network.dirName}:${walletId}:${order.id}`, walletId, draft, () => {
    setPaidHere(true);
    refresh();
  });
  const { phase, cancel, inFlight } = sheets;
  const refused = phase.kind === "result" && phase.outcome.kind === "failed";
  useEffect(() => {
    if (refused) void client.invalidateQueries({ queryKey: ["ctxGiftCards", walletId, "account"] });
  }, [refused, client, walletId]);
  const handledSent = useRef<string | null>(null);
  useEffect(() => {
    if (phase.kind !== "result" || !paymentSent(phase.outcome)) return;
    if (handledSent.current === phase.outcome.txid) return;
    handledSent.current = phase.outcome.txid;
    setPaidHere(true);
    onPaymentSent(phase.outcome.txid);
    sheets.done(false);
    refresh();
  }, [phase, onPaymentSent, sheets]);
  useEffect(() => {
    if (phase.kind === "confirm" && !payable && !inFlight) cancel();
  }, [phase.kind, payable, inFlight, cancel]);
  const review = useRef<HTMLButtonElement>(null);
  const spec = payable && request ? requestSpec(request) : null;
  const requestExpired = request !== null && request.expiresAt !== null && now >= request.expiresAt * 1000;
  const { estimate, general, cleared, ready } = useEstimate(walletId, draft, spec, DEFAULT_ADVANCED, locked || sheets.held || !payable || requestExpired, shown, `ctxRequest:${request?.id ?? ""}`);
  const issue = general ?? (estimate.isError ? failureText(estimate.error, shown.chain, shown.amountUnit) : null);
  const failed = opened.data?.kind === "failed" ? opened.data.reason : requestExpired ? ({ kind: "expired" } as const) : null;
  const openFailure = opened.isError
    ? orderMessage(opened.error, t("giftCards.ctx.providerError"))
    : failed?.kind === "invalidAmount"
      ? t("giftCards.ctx.invoiceChanged")
      : failed?.kind === "noPaymentUrl"
        ? t("giftCards.ctx.invoiceUnreadable")
        : failed
          ? requestFailureText(failed)
          : null;
  const exit = exitOf(failed, opened.isError);

  return (
    <>
      <NotKept when={inFlight} />
      {payable && (
        <div className="gift-checkout" data-testid="ctx-request-checkout">
          <div className="gift-quote">
            <p className="gift-quote-provider"><ProviderIdentity provider="ctx" context="paymentGoesTo" /></p>
            <AmountText text={shown.exact(quoted.duffs)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />
            <p className="gift-quote-timer">{t("giftCards.quoteValidFor", { time: formatRemaining(remainingMs) })}</p>
            <p className="field-hint">{t("giftCards.ctx.beforeFee")}</p>
            <CardMarketPrice duffs={quoted.duffs} worth={order.cents === null ? null : BigInt(order.cents)} />
            {openFailure && <p className="form-problem" role="alert" data-testid="ctx-request-failed">{openFailure}</p>}
            {!openFailure && (
              <EstimateNote issue={issue} cleared={cleared} preparing={(!request || !ready) && !sheets.held ? t(request ? "giftCards.ctx.preparing" : "giftCards.ctx.requestLoading") : null} />
            )}
          </div>
          {exit === "retry" ? (
            <DashButton className="gift-cta-full" variant="tintedBlue" size="large" data-testid="ctx-request-retry" onClick={() => setAttempt((n) => n + 1)}>
              {t("pay.request.tryAgain")}
            </DashButton>
          ) : exit !== null ? (
            <OrderNextStep
              merchantKey={exit === "newPrice" ? merchantKey : undefined}
              label={t("giftCards.newPrice")}
              onBuyAgain={onBuyAgain}
              onOtherStore={onOtherStore}
              testId="ctx-new-price"
            />
          ) : (
            <DashButton ref={review} className="gift-cta-full" variant="filledBlue" size="large" disabled={!ready || !spec || !estimate.data} onClick={() => {
              if (spec && estimate.data && ready) sheets.review(confirmedOf(spec.recipient, estimate.data, spec.change, spec.more), spec);
            }}>{t("giftCards.ctx.continue")}</DashButton>
          )}
        </div>
      )}
      {pending && !inGraceWindow && order.status !== "fulfilled" && order.status !== "paid" && (
        <div className="gift-state-card">
          <p className="field-hint">{t("giftCards.ctx.sentPending", { id: order.id })}</p>
        </div>
      )}
      {showExpiredNotice(order.status === "unpaid", expired, pending, inFlight) && <p className="field-hint">{t("giftCards.expired")}</p>}
      {confirmSheetVisible(phase.kind, payable, inFlight) && phase.kind === "confirm" && (
        <ConfirmSheet confirmed={phase.confirmed} spec={phase.spec} coins={DEFAULT_ADVANCED} walletId={walletId}
          network={network} draft={draft} returnFocus={() => review.current} onCancel={sheets.cancel}
          onOutcome={sheets.outcome} onSend={sheets.begin} />
      )}
      {phase.kind === "sending" && !phase.dismissed && <SendingSheet sending={phase.sending} network={network} onClose={sheets.cancel} />}
      {phase.kind === "sending" && phase.dismissed && <p className="field-hint" role="status" data-testid="gift-payment-sending">{t("pay.confirm.sending")}</p>}
      {phase.kind === "result" && !paymentSent(phase.outcome) && (
        <ResultSheet outcome={phase.outcome} network={network} draft={draft} returnFocus={() => review.current}
          retrying={phase.retrying} onRetry={sheets.retry} onDone={(show) => {
            sheets.done(show);
            refresh();
          }} />
      )}
    </>
  );
}
