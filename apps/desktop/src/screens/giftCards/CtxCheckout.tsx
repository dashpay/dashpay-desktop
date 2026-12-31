import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import type { CardsRelayNetwork, GiftInvoice, NetworkInfo } from "../../api/generated/types";
import { useLockStatus } from "../../api/queries";
import { AmountText, DashButton, drawsGlyph } from "../../components/basics";
import { useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { ConfirmSheet } from "../pay/ConfirmSheet";
import { draftSpec, useEstimate, usePaySheets } from "../pay/form";
import { confirmedOf, DEFAULT_ADVANCED, failureText } from "../pay/model";
import { ResultSheet, SendingSheet } from "../pay/ResultSheet";
import { useDraft } from "../pay/useDraft";
import { confirmSheetVisible, invoiceRecipient, paymentSent, QUERY_ROOT, showExpiredNotice } from "./model";
import { CardMarketPrice } from "./CardMarketPrice";
import { ProviderIdentity, useProviderName } from "./ProviderIdentity";
import { NotKept } from "../../app/KeptPage";
import { EstimateNote } from "./EstimateNote";
import { useShieldedFunding } from "./funding";
import { useShieldedInvoice } from "./shieldedInvoice";

function formatRemaining(ms: number): string {
  const secs = Math.max(0, Math.ceil(ms / 1000));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

/** The order fields a checkout reads, shared by CTX and CardsRelay orders. */
type CheckoutOrder = { id: string; expiresAt: number; status: string; txid: string | null; cents: number | null; currency?: string; network?: CardsRelayNetwork };

/** Pays a CTX or CardsRelay order's invoice through the ordinary Pay sheets. */
export function CtxCheckout({
  provider = "ctx",
  details,
  invoice,
  network,
  walletId,
  inGraceWindow,
  onPaymentSent,
}: {
  provider?: "ctx" | "cardsrelay";
  details: { order: CheckoutOrder };
  invoice: GiftInvoice;
  network: NetworkInfo;
  walletId: string;
  inGraceWindow: boolean;
  onPaymentSent: (txid: string) => void;
}) {
  const { order } = details;
  const t = useT();
  const providerName = useProviderName();
  const client = useQueryClient();
  const shown = useDisplay(network);
  const locked = useLockStatus().data?.state === "locked";
  const funded = useShieldedFunding(walletId, useDraft(walletId, locked, order.id, provider), network, order.expiresAt, { purchase: { provider, order: order.id, duffs: invoice.duffs } });
  const shielded = order.network === "shielded";
  const direct = useShieldedInvoice(walletId, order.id, invoice, network, shielded);
  const draft = shielded ? direct : funded;
  const root = QUERY_ROOT[provider];
  const [paidHere, setPaidHere] = useState(false);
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
    void client.invalidateQueries({ queryKey: [root, walletId, "orders"] });
    void client.invalidateQueries({ queryKey: [root, walletId, "detail", order.id] });
  };
  const sheets = usePaySheets(`${provider}GiftCard:${network.dirName}:${walletId}:${order.id}`, walletId, draft, () => {
    setPaidHere(true);
    refresh();
  });
  const { phase } = sheets;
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
  const review = useRef<HTMLButtonElement>(null);
  const backToReview = () => review.current;
  const pending = paidHere || inGraceWindow || order.txid !== null;
  const remainingMs = order.expiresAt * 1000 - now;
  const expired = remainingMs <= 0;
  const payable = order.status === "unpaid" && !expired && !pending;
  const { cancel, inFlight } = sheets;
  useEffect(() => {
    if (phase.kind === "confirm" && !payable && !inFlight) cancel();
  }, [phase.kind, payable, inFlight, cancel]);
  const spec = payable ? draftSpec(invoiceRecipient(invoice, providerName(provider), t(`giftCards.${provider}.orderNote`, { id: order.id })), null, DEFAULT_ADVANCED) : null;
  const { estimate, general, cleared, ready } = useEstimate(walletId, draft, spec, DEFAULT_ADVANCED, locked || sheets.held, shown, order.id);
  const issue = general ?? (estimate.isError ? failureText(estimate.error, shown.chain, shown.amountUnit) : null);

  return (
    <>
      <NotKept when={sheets.inFlight} />
      {payable && (
        <div className="gift-checkout">
          <div className="gift-quote">
            <p className="gift-quote-provider"><ProviderIdentity provider={provider} context="paymentGoesTo" /></p>
            <AmountText text={shown.exact(invoice.duffs)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />
            <p className="gift-quote-timer">{t("giftCards.quoteValidFor", { time: formatRemaining(remainingMs) })}</p>
            <p className="field-hint">{t(`giftCards.${provider}.beforeFee`)}</p>
            <CardMarketPrice duffs={invoice.duffs} worth={order.cents === null ? null : BigInt(order.cents)} currency={order.currency} />
            <EstimateNote issue={issue} cleared={cleared} preparing={!ready && !sheets.held ? t(`giftCards.${provider}.preparing`) : null} />
          </div>
          <DashButton ref={review} className="gift-cta-full" variant="filledBlue" size="large" disabled={!ready} onClick={() => {
            if (spec && estimate.data && ready) sheets.review(confirmedOf(spec.recipient, estimate.data, spec.change), spec);
          }}>{t(`giftCards.${provider}.continue`)}</DashButton>
        </div>
      )}
      {pending && !inGraceWindow && order.status !== "fulfilled" && order.status !== "paid" && (
        <div className="gift-state-card">
          <p className="field-hint">{t(`giftCards.${provider}.sentPending`, { id: order.id })}</p>
        </div>
      )}
      {showExpiredNotice(order.status === "unpaid", expired, pending, inFlight) && <p className="field-hint">{t("giftCards.expired")}</p>}
      {confirmSheetVisible(phase.kind, payable, inFlight) && phase.kind === "confirm" && (
        <ConfirmSheet confirmed={phase.confirmed} spec={phase.spec} coins={DEFAULT_ADVANCED} walletId={walletId}
          network={network} draft={draft} returnFocus={backToReview} onCancel={sheets.cancel}
          onOutcome={sheets.outcome} onSend={sheets.begin} />
      )}
      {phase.kind === "sending" && !phase.dismissed && <SendingSheet sending={phase.sending} network={network} onClose={sheets.cancel} />}
      {phase.kind === "sending" && phase.dismissed && <p className="field-hint" role="status" data-testid="gift-payment-sending">{t("pay.confirm.sending")}</p>}
      {phase.kind === "result" && !paymentSent(phase.outcome) && (
        <ResultSheet outcome={phase.outcome} network={network} draft={draft} returnFocus={backToReview}
          retrying={phase.retrying} onRetry={sheets.retry} onDone={(show) => {
            sheets.done(show);
            refresh();
          }} />
      )}
    </>
  );
}
