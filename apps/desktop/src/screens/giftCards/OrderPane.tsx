import { useQuery, useQueryClient } from "@tanstack/react-query";
import { orderMessage } from "../../api/errorText";
import { useBackHandler } from "../../app/navigation";
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { BitrefillOrder, CardsRelayCard, CardsRelayOrder, CardsRelayOrderDetails, CtxOrder, GiftCardSecret, GiftOrder, GiftOrderDetails, NetworkInfo } from "../../api/generated/types";
import { keys, useBackend } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { CopyValue, DetailRow } from "../../components/detail";
import { LoadingState } from "../../components/history";
import { useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { ProviderIdentity, WorksIn } from "./ProviderIdentity";
import { expiryText, OrderDetails, OrderNextStep, RedeemCard, type RedeemCardProps } from "./RedeemCard";
import { BitrefillCheckout } from "./BitrefillCheckout";
import { Checkout } from "./Checkout";
import { CtxCheckout } from "./CtxCheckout";
import { CtxRequestCheckout } from "./CtxRequestCheckout";
import { GiftBarcode } from "./GiftBarcode";
import { InsufficientNote } from "./InsufficientNote";
import { MerchantLogo } from "./MerchantLogo";
import { MovedNote } from "./MovedNote";
import {
  bitrefillPlaceholder,
  cardsMoney,
  cardsrelayPlaceholder,
  cleanOrderMerchantName,
  ctxPlaceholder,
  deleteOffered,
  findMerchantForOrder,
  merchantToBuyAgain,
  FULFILLMENT_GRACE_MS,
  fulfillmentProgressPercent,
  merchantInitials,
  piggyPlaceholder,
  quotedShortfall,
  type ProviderId,
  type UnifiedMerchant,
} from "./model";

/** Timestamps of payments broadcast in this session, so the 30s fulfillment bar survives tab switches. */
const recentSends = new Map<string, number>();


function useFulfillmentGrace(sendKey: string, isFinished: boolean) {
  const [sentAt, setSentAt] = useState<number | null>(() => recentSends.get(sendKey) ?? null);
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    setSentAt(recentSends.get(sendKey) ?? null);
    setNow(Date.now());
  }, [sendKey]);

  useEffect(() => {
    if (!isFinished) return;
    recentSends.delete(sendKey);
    setSentAt(null);
  }, [sendKey, isFinished]);

  useEffect(() => {
    if (sentAt === null || isFinished) return;
    const deadline = sentAt + FULFILLMENT_GRACE_MS;
    const initial = Date.now();
    setNow(initial);
    if (initial >= deadline) return;
    const tick = window.setInterval(() => {
      const current = Date.now();
      setNow(current);
      if (current >= deadline) window.clearInterval(tick);
    }, 100);
    return () => window.clearInterval(tick);
  }, [sentAt, isFinished]);

  const markSent = useCallback(() => {
    const at = Date.now();
    recentSends.set(sendKey, at);
    setSentAt(at);
    setNow(at);
  }, [sendKey]);

  const elapsedMs = sentAt !== null ? Math.max(0, now - sentAt) : 0;
  const inGraceWindow = sentAt !== null && !isFinished && elapsedMs < FULFILLMENT_GRACE_MS;
  const hadRecentSend = sentAt !== null && !isFinished && elapsedMs >= FULFILLMENT_GRACE_MS;
  const progressPercent = inGraceWindow ? fulfillmentProgressPercent(elapsedMs) : 0;

  return { inGraceWindow, hadRecentSend, elapsedMs, progressPercent, markSent };
}

function useExpiryClock(expiresAt: number | null | undefined): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const initial = Date.now();
    setNow(initial);
    if (!expiresAt || expiresAt <= 0) return;
    const remaining = expiresAt * 1000 - initial;
    if (remaining <= 0) return;
    const timer = window.setTimeout(() => setNow(Date.now()), remaining + 50);
    return () => window.clearTimeout(timer);
  }, [expiresAt]);
  return now;
}

function FulfillmentProgress({ elapsedMs, progressPercent }: { elapsedMs: number; progressPercent: number }) {
  const t = useT();
  const titleId = useId();
  const pct = Math.min(100, Math.max(0, progressPercent));
  const pastInitial = elapsedMs >= 7_000;
  return (
    <div className="gift-fulfilling-card" role="status" data-testid="gift-fulfilling">
      <div className="gift-fulfilling-head">
        <span id={titleId} className="gift-fulfilling-title">
          {t(pastInitial ? "giftCards.issuingStillWaiting" : "giftCards.issuingTitle")}
        </span>
      </div>
      <div
        className="gift-progress-track"
        role="progressbar"
        aria-labelledby={titleId}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(pct)}
        data-testid="gift-fulfilling-bar"
      >
        <div className="gift-progress-fill" style={{ width: `${pct.toFixed(1)}%` }} />
      </div>
      <p className="field-hint">
        {t(pastInitial ? "giftCards.issuingChecking" : "giftCards.issuingHint")}
      </p>
    </div>
  );
}

type StatusTone = "ready" | "processing" | "pending" | "danger" | "muted";

function OrderHeader({
  provider,
  walletId,
  networkDir,
  piggySignedIn,
  piggyCatalogReady,
  merchant,
  title,
  cents,
  cards = 1,
  currency = "USD",
  country,
  statusLabel,
  statusTone,
  onClose,
}: {
  provider: ProviderId;
  walletId: string;
  networkDir: string;
  piggySignedIn: boolean;
  piggyCatalogReady: boolean;
  merchant: UnifiedMerchant | null;
  title: string;
  /** What the order's cards are worth together. */
  cents: number | null;
  /** How many cards of one value the order is for. */
  cards?: number;
  currency?: string;
  /** Where the card works, when the order says. */
  country: string | null;
  statusLabel: string | null;
  statusTone: StatusTone;
  onClose: () => void;
}) {
  const t = useT();
  // On a phone the order covers the list as a page of its own: back returns to it.
  useBackHandler(true, onClose, { page: true });
  return (
    <div className="gift-voucher-hero">
      <div className="gift-detail-head">
        {merchant ? (
          <MerchantLogo
            walletId={walletId}
            networkDir={networkDir}
            merchant={merchant}
            piggySignedIn={piggySignedIn}
            piggyCatalogReady={piggyCatalogReady}
            large
          />
        ) : (
          <span className="gift-logo-tile is-large is-fallback" aria-hidden="true">
            {merchantInitials(title)}
          </span>
        )}
        <div className="gift-detail-title-group">
          <h2>{title}</h2>
          {cents !== null && (
            <span className="gift-voucher-price" data-testid="gift-order-amount">
              {cardsMoney(cards, cents / cards, currency)}
            </span>
          )}
          <span className="gift-provider-list">
            <ProviderIdentity provider={provider} context="soldBy" />
            <WorksIn country={country} />
          </span>
          {statusLabel && (
            <span className={`gift-status-badge is-${statusTone}`} role="status">
              <span className="gift-status-badge-dot" aria-hidden="true" />
              {statusLabel}
            </span>
          )}
        </div>
        <button
          type="button"
          className="gift-icon-close"
          onClick={onClose}
          aria-label={t("giftCards.closeDetail")}
        >
          ✕
        </button>
      </div>
    </div>
  );
}

function VoucherCard(props: RedeemCardProps) {
  return <RedeemCard {...props} />;
}

function OrderMeta({ orderId, children }: { orderId: string; children?: ReactNode }) {
  return <OrderDetails orderId={orderId}>{children}</OrderDetails>;
}

function OrderFooter({
  refreshable = true,
  refreshing,
  onRefresh,
  canDelete,
  requiresConfirm,
  paidWarning,
  codesHere = false,
  fallbackError,
  onDelete,
}: {
  refreshable?: boolean;
  refreshing: boolean;
  onRefresh: () => void;
  canDelete: boolean;
  requiresConfirm: () => boolean;
  paidWarning: boolean;
  /** Codes of several cards are here, which go with the order. */
  codesHere?: boolean;
  fallbackError: string;
  onDelete: () => Promise<void>;
}) {
  const t = useT();
  const [confirming, setConfirming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  useEffect(() => {
    if (!canDelete) setConfirming(false);
  }, [canDelete]);

  const performDelete = async () => {
    setDeleting(true);
    setDeleteError(null);
    try {
      await onDelete();
    } catch (e: unknown) {
      setDeleteError(orderMessage(e, fallbackError));
      setDeleting(false);
    }
  };

  return (
    <div className="gift-detail-footer">
      {deleteError && <p className="form-problem" role="alert">{deleteError}</p>}
      {confirming && canDelete ? (
        <div className="gift-delete-confirm" data-testid="gift-order-delete-confirm-box">
          <p className="field-hint">
            {t(codesHere ? "giftCards.deleteCodesWarning" : paidWarning ? "giftCards.deletePaidWarning" : "giftCards.deleteConfirmHint")}
          </p>
          <div className="gift-actions">
            <DashButton
              variant="plainRed"
              size="small"
              disabled={deleting}
              data-testid="gift-order-delete-confirm"
              onClick={() => void performDelete()}
            >
              {deleting ? t("giftCards.deletingOrder") : t("giftCards.confirmDeleteOrder")}
            </DashButton>
            <DashButton
              variant="tintedGray"
              size="small"
              disabled={deleting}
              data-testid="gift-order-delete-cancel"
              onClick={() => {
                setConfirming(false);
                setDeleteError(null);
              }}
            >
              {t("giftCards.cancelDeleteOrder")}
            </DashButton>
          </div>
        </div>
      ) : (
        <div className="gift-actions gift-actions-spread">
          {refreshable && (
            <DashButton variant="tintedGray" size="small" disabled={refreshing || deleting} onClick={onRefresh}>
              {t("giftCards.refresh")}
            </DashButton>
          )}
          {canDelete && (
            <DashButton
              variant="plainRed"
              size="small"
              disabled={deleting}
              data-testid="gift-order-delete"
              onClick={() => {
                if (requiresConfirm()) {
                  setDeleteError(null);
                  setConfirming(true);
                } else {
                  void performDelete();
                }
              }}
            >
              {deleting ? t("giftCards.deletingOrder") : t("giftCards.deleteOrder")}
            </DashButton>
          )}
        </div>
      )}
    </div>
  );
}

export interface OrderPaneProps {
  walletId: string;
  provider: ProviderId;
  orderId: string;
  preview?: { merchantName: string; cents: number | null; currency?: string };
  initialPiggyOrder?: GiftOrder;
  initialCtxOrder?: CtxOrder;
  initialBitrefillOrder?: BitrefillOrder;
  initialCardsRelayOrder?: CardsRelayOrder;
  network: NetworkInfo;
  merchants: readonly UnifiedMerchant[];
  piggySignedIn: boolean;
  piggyCatalogReady: boolean;
  onClose: () => void;
  onBuyAgain: (merchantKey: string) => void;
  /** Stores, to choose another merchant, when the catalog no longer has this order's. */
  onOtherStore?: () => void;
}

export function OrderPane(props: OrderPaneProps) {
  if (props.provider === "ctx") {
    return <CtxOrderPane {...props} />;
  }
  if (props.provider === "bitrefill") {
    return <BitrefillOrderPane {...props} />;
  }
  if (props.provider === "cardsrelay") {
    return <CardsRelayOrderPane {...props} />;
  }
  return <PiggyOrderPane {...props} />;
}

const isThere = (c: GiftCardSecret) => Boolean(c.code?.trim() || c.pin?.trim() || c.claimHost || c.barcode || c.extras.length > 0);

/** Whether cards of an order for several are still to come: PiggyCards can send them one after another, and call the
 * order complete before the last. */
const cardsToCome = ({ status, order, cards }: GiftOrderDetails) =>
  order.quantity > 1 && status !== "cancelled" && (status === "complete" || cards.some(isThere)) && cards.filter(isThere).length < order.quantity;

/** How long the pane looks often for cards still to come. */
const LOOKS_OFTEN_MS = 5 * 60_000;

function PiggyOrderPane({
  walletId,
  orderId,
  preview,
  initialPiggyOrder,
  network,
  merchants,
  piggySignedIn,
  piggyCatalogReady,
  onClose,
  onBuyAgain,
  onOtherStore,
}: OrderPaneProps) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const sendKey = `piggy:${orderId}`;
  const toComeSince = useRef<number | null>(null);
  const info = useQuery({
    queryKey: ["giftCards", walletId, "detail", orderId],
    queryFn: () => b.giftCardDetails(walletId, orderId),
    placeholderData: initialPiggyOrder ? piggyPlaceholder(initialPiggyOrder) : undefined,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchInterval: ({ state }) => {
      const data = state.data;
      const sentAt = recentSends.get(sendKey);
      const inGrace = sentAt !== undefined && Date.now() - sentAt < FULFILLMENT_GRACE_MS;
      if (data && cardsToCome(data)) {
        toComeSince.current ??= Date.now();
        return Date.now() - toComeSince.current < LOOKS_OFTEN_MS ? 10_000 : 60_000;
      }
      if (data && (data.status === "complete" || data.status === "cancelled")) return false;
      const nonTerminalPaid =
        sentAt !== undefined ||
        (data !== undefined &&
          (data.status === "processing" ||
            (data.status === "awaitingPayment" &&
              (data.order.txid !== null || (!data.invoiceVerifiable && data.order.expiresAt * 1000 > Date.now())))));
      const quoteOpen = ((data?.order ?? initialPiggyOrder)?.expiresAt ?? 0) * 1000 > Date.now();
      if (state.status === "error") return nonTerminalPaid ? 10_000 : quoteOpen ? 5000 : false;
      if (!data) return false;
      if (inGrace) return 2000;
      return nonTerminalPaid ? 5000 : false;
    },
  });
  const details = info.data;
  const orderShort = info.isError ? quotedShortfall(info.error) : null;
  const isFinished = details !== undefined && (details.status === "complete" || details.status === "cancelled");
  const { inGraceWindow, hadRecentSend, elapsedMs, progressPercent, markSent } = useFulfillmentGrace(sendKey, isFinished);

  useEffect(() => {
    if (!details || info.isPlaceholderData) return;
    client.setQueryData<GiftOrder[]>(["giftCards", walletId, "orders"], (prev) =>
      prev?.map((o) =>
        o.id === details.order.id && (o.txid !== details.order.txid || o.expiresAt !== details.order.expiresAt)
          ? { ...o, txid: details.order.txid, expiresAt: details.order.expiresAt }
          : o,
      ),
    );
  }, [client, walletId, details, info.isPlaceholderData]);

  const there = (details?.cards ?? []).map((card, index) => ({ card, index })).filter(({ card }) => isThere(card));
  const cardCount = Math.max(details?.order.quantity ?? 1, there.length);
  const toCome = details !== undefined && cardsToCome(details);
  const cutShort = details?.status === "cancelled" && there.length > 0 && there.length < details.order.quantity;

  const [claimError, setClaimError] = useState<string | null>(null);
  const openClaim = (card: number, host: string) => {
    setClaimError(null);
    void b.giftCardOpenClaim(walletId, orderId, card, host)
      .catch((e: unknown) => setClaimError(orderMessage(e, t("giftCards.providerError"))));
  };
  const paidWarning =
    inGraceWindow ||
    hadRecentSend ||
    there.length > 0 ||
    (details !== undefined &&
      (details.order.txid !== null || details.status === "processing" || details.status === "complete"));
  const canDelete = deleteOffered(
    inGraceWindow || hadRecentSend || (details !== undefined && (details.order.txid !== null || details.order.paymentUnknown)),
    isFinished && !toCome,
  );
  const isSafeOneClick = () =>
    !inGraceWindow &&
    !hadRecentSend &&
    !info.isPlaceholderData &&
    details !== undefined &&
    details.order.txid === null &&
    there.length === 0 &&
    (details.status === "cancelled" ||
      (details.status === "awaitingPayment" && Date.now() >= details.order.expiresAt * 1000));
  const deleteOrder = async () => {
    await b.giftCardDeleteOrder(walletId, orderId);
    recentSends.delete(sendKey);
    client.setQueryData<GiftOrder[]>(
      ["giftCards", walletId, "orders"],
      (prev) => prev?.filter((o) => o.id !== orderId),
    );
    void client.invalidateQueries({ queryKey: ["giftCards", walletId, "orders"] });
    client.removeQueries({ queryKey: ["giftCards", walletId, "detail", orderId] });
    onClose();
  };

  const displayRawName = details ? details.order.name : preview?.merchantName ?? "";
  const title = displayRawName ? cleanOrderMerchantName(displayRawName) : t("giftCards.order");
  const cents = details ? details.order.cents : preview?.cents ?? null;
  const matchedMerchant = displayRawName ? findMerchantForOrder(displayRawName, merchants) : null;
  const buyAgainMerchant = displayRawName ? merchantToBuyAgain(displayRawName, "USD", merchants) : null;
  const expiryNow = useExpiryClock(details?.order.expiresAt);
  const isExpiredUnpaid =
    !inGraceWindow &&
    !hadRecentSend &&
    details !== undefined &&
    details.status === "awaitingPayment" &&
    details.order.txid === null &&
    expiryNow >= details.order.expiresAt * 1000;
  const statusLabel = inGraceWindow
    ? t("giftCards.issuingStatus")
    : details
      ? isExpiredUnpaid
        ? t("giftCards.expiredStatus")
        : t(`giftCards.status.${toCome ? "processing" : details.status}`)
      : null;
  const statusTone: StatusTone = inGraceWindow
    ? "processing"
    : !details
      ? "muted"
      : details.status === "complete" && !toCome
        ? "ready"
        : details.status === "processing" || toCome
          ? "processing"
          : details.status === "cancelled"
            ? "danger"
            : isExpiredUnpaid
              ? "muted"
              : "pending";

  // Refresh while the card is on its way; once it is there (or cancelled), Delete waits in Details.
  const footer = (
    <OrderFooter
      refreshable={!isFinished || toCome}
      refreshing={info.isFetching}
      onRefresh={() => void info.refetch()}
      canDelete={canDelete}
      requiresConfirm={() => !isSafeOneClick()}
      paidWarning={paidWarning}
      codesHere={cardCount > 1 && there.length > 0}
      fallbackError={t("giftCards.providerError")}
      onDelete={deleteOrder}
    />
  );
  return (
    <aside className="gift-detail-pane" aria-label={t("giftCards.order")} data-testid="gift-order-pane">
      <OrderHeader
        provider="piggy"
        walletId={walletId}
        networkDir={network.dirName}
        piggySignedIn={piggySignedIn}
        piggyCatalogReady={piggyCatalogReady}
        merchant={matchedMerchant}
        title={title}
        cents={cents}
        cards={details?.order.quantity}
        country="US"
        statusLabel={statusLabel}
        statusTone={statusTone}
        onClose={onClose}
      />

      {((info.isPending && !details) || info.isPlaceholderData) && (
        <LoadingState testId="gift-order-loading" text={t("giftCards.loadingOrder")} />
      )}
      {orderShort && <InsufficientNote short={orderShort} network={network} order />}
      {info.isError && !orderShort && (
        <p className="form-problem" role="alert">{orderMessage(info.error, t("giftCards.providerError"))}</p>
      )}

      {details && (
        <>
          {inGraceWindow && <FulfillmentProgress elapsedMs={elapsedMs} progressPercent={progressPercent} />}
          {details.order.invoice && (details.invoiceVerifiable || details.order.txid !== null || hadRecentSend) && (
            <Checkout
              details={details}
              invoice={details.order.invoice}
              network={network}
              walletId={walletId}
              inGraceWindow={inGraceWindow}
              onPaymentSent={markSent}
            />
          )}
          {!inGraceWindow &&
            !info.isPlaceholderData &&
            details.status === "awaitingPayment" &&
            details.order.invoice !== null &&
            !details.invoiceVerifiable &&
            details.order.txid === null &&
            !hadRecentSend &&
            !isExpiredUnpaid && (
              <div className="gift-state-card" role="status" data-testid="gift-invoice-unverifiable">
                <p className="field-hint">{t("giftCards.invoicePending")}</p>
              </div>
            )}
          {!inGraceWindow && details.status === "processing" && there.length === 0 && (
            <div className="gift-state-card is-inline" role="status">
              <span className="spinner" aria-hidden="true" />
              <p className="field-hint">
                {t(hadRecentSend ? "giftCards.processingDelayed" : "giftCards.processingHint")}
              </p>
            </div>
          )}
          {!inGraceWindow &&
            details.status === "awaitingPayment" &&
            details.order.invoice === null &&
            details.order.txid === null &&
            !hadRecentSend && (
            <div className="gift-state-card">
              <p className="field-hint">
                {t(isExpiredUnpaid ? "giftCards.expired" : "giftCards.invoicePending")}
              </p>
              {isExpiredUnpaid && <OrderNextStep merchantKey={buyAgainMerchant?.key} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />}
            </div>
          )}
          {(isExpiredUnpaid || isSafeOneClick()) && <MovedNote walletId={walletId} provider="piggy" order={orderId} />}
          {!inGraceWindow && details.order.invoice !== null && isExpiredUnpaid && (
            <OrderNextStep merchantKey={buyAgainMerchant?.key} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
          )}
          {there.map(({ card, index }, i) => {
            const voucher = (
              <VoucherCard
                key={index}
                code={card.code}
                codeLabel={t("giftCards.claimCode")}
                pin={card.pin}
                pinLabel={t("giftCards.pin")}
                claimHost={card.claimHost}
                onOpenClaim={card.claimHost ? () => openClaim(index, card.claimHost!) : undefined}
                barcode={card.barcode}
                extras={card.extras}
              />
            );
            return cardCount === 1 ? voucher : (
              <div key={index} className="gift-voucher-card" data-testid={`gift-card-${i}`}>
                <span className="gift-code-label">{t("giftCards.cardsrelay.cardOf", { n: i + 1, count: cardCount })}</span>
                {voucher}
              </div>
            );
          })}
          {toCome && (
            <div className="gift-state-card is-inline" role="status" data-testid="gift-cards-to-come">
              <span className="spinner" aria-hidden="true" />
              <p className="field-hint">{t("giftCards.cardsToCome", { ready: there.length, count: details.order.quantity })}</p>
            </div>
          )}
          {cutShort && (
            <div className="gift-state-card" role="status" data-testid="gift-cards-cut-short">
              <p className="field-hint">{t("giftCards.cardsCutShort", { ready: there.length, count: details.order.quantity, id: details.order.id })}</p>
            </div>
          )}
          {details.status === "complete" && (there.length === 0 || toCome) && (
            <div className="gift-state-card">
              <p className="field-hint">{details.order.quantity > 1 ? t("giftCards.cardsLate", { id: details.order.id }) : t("giftCards.noCodes")}</p>
            </div>
          )}
          {claimError && <p className="form-problem" role="alert">{claimError}</p>}
          <OrderMeta orderId={details.order.id}>{isFinished && !toCome && footer}</OrderMeta>
        </>
      )}

      {(!isFinished || toCome) && footer}
    </aside>
  );
}

function CtxOrderPane({
  walletId,
  orderId,
  preview,
  initialCtxOrder,
  network,
  merchants,
  piggySignedIn,
  piggyCatalogReady,
  onClose,
  onBuyAgain,
  onOtherStore,
}: OrderPaneProps) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const sendKey = `ctx:${orderId}`;
  const info = useQuery({
    queryKey: ["ctxGiftCards", walletId, "detail", orderId],
    queryFn: () => b.ctxGiftCardDetails(walletId, orderId),
    placeholderData: initialCtxOrder ? ctxPlaceholder(initialCtxOrder) : undefined,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchInterval: ({ state }) => {
      const data = state.data;
      const sentAt = recentSends.get(sendKey);
      const inGrace = sentAt !== undefined && Date.now() - sentAt < FULFILLMENT_GRACE_MS;
      if (data?.finished) return false;
      const nonTerminalPaid =
        sentAt !== undefined || (data !== undefined && (data.order.status === "paid" || data.order.txid !== null));
      if (state.status === "error") return nonTerminalPaid ? 10_000 : false;
      if (!data) return false;
      if (inGrace) return 2000;
      return nonTerminalPaid ? 5000 : false;
    },
  });
  const details = info.data;
  const isFinished = details !== undefined && details.finished;
  const { inGraceWindow, hadRecentSend, elapsedMs, progressPercent, markSent } = useFulfillmentGrace(sendKey, isFinished);

  useEffect(() => {
    if (!details || info.isPlaceholderData) return;
    client.setQueryData<CtxOrder[]>(["ctxGiftCards", walletId, "orders"], (prev) =>
      prev?.map((o) =>
        o.id === details.order.id && (o.status !== details.order.status || o.txid !== details.order.txid)
          ? { ...o, status: details.order.status, txid: details.order.txid }
          : o,
      ),
    );
  }, [client, walletId, details, info.isPlaceholderData]);

  const [claimError, setClaimError] = useState<string | null>(null);
  const openClaim = (host: string) => {
    setClaimError(null);
    void b.ctxGiftCardOpenClaim(walletId, orderId, host)
      .catch((e: unknown) => setClaimError(orderMessage(e, t("giftCards.ctx.providerError"))));
  };
  const paidWarning =
    inGraceWindow ||
    hadRecentSend ||
    (details !== undefined &&
      (details.order.txid !== null || details.order.status === "paid" || details.order.status === "fulfilled"));
  // Finished with money sent: deletable once CTX fulfilled or refunded it (a refund reads as an
  // unknown status), never once it rejected or expired it.
  const settled = isFinished && details !== undefined && (details.order.status === "fulfilled" || details.order.status === "unknown");
  const canDelete = deleteOffered(
    inGraceWindow || hadRecentSend || (details !== undefined && (details.order.txid !== null || details.order.paymentUnknown)),
    isFinished && ((details?.order.txid == null && !details?.order.paymentUnknown) || settled),
  );
  const isSafeOneClick = () =>
    !inGraceWindow &&
    !hadRecentSend &&
    !info.isPlaceholderData &&
    details !== undefined &&
    details.order.txid === null &&
    (details.order.status === "rejected" ||
      (details.order.status === "unpaid" && Date.now() >= details.order.expiresAt * 1000));
  const deleteOrder = async () => {
    await b.ctxGiftCardDeleteOrder(walletId, orderId);
    recentSends.delete(sendKey);
    client.setQueryData<CtxOrder[]>(
      ["ctxGiftCards", walletId, "orders"],
      (prev) => prev?.filter((o) => o.id !== orderId),
    );
    void client.invalidateQueries({ queryKey: ["ctxGiftCards", walletId, "orders"] });
    client.removeQueries({ queryKey: ["ctxGiftCards", walletId, "detail", orderId] });
    onClose();
  };

  const displayRawName = details ? details.order.merchantName || preview?.merchantName || details.order.id : preview?.merchantName ?? "";
  const title = displayRawName ? cleanOrderMerchantName(displayRawName) : t("giftCards.order");
  const cents = details ? details.order.cents : preview?.cents ?? null;
  const matchedMerchant = displayRawName ? findMerchantForOrder(displayRawName, merchants) : null;
  const buyAgainMerchant = displayRawName ? merchantToBuyAgain(displayRawName, "USD", merchants) : null;
  const expiryNow = useExpiryClock(details?.order.expiresAt);
  const isExpiredUnpaid =
    !inGraceWindow &&
    !hadRecentSend &&
    details !== undefined &&
    details.order.status === "unpaid" &&
    details.order.txid === null &&
    !details.order.paymentUnknown &&
    expiryNow >= details.order.expiresAt * 1000;
  const paymentSent =
    details !== undefined &&
    (details.order.txid !== null || details.order.paymentUnknown) &&
    details.order.status !== "paid" &&
    !settled;
  const statusLabel = inGraceWindow
    ? t("giftCards.issuingStatus")
    : details
      ? isExpiredUnpaid
        ? t("giftCards.expiredStatus")
        : paymentSent
          ? t("giftCards.status.paymentSubmitted")
          : t(`giftCards.ctx.status.${details.order.status}`)
      : null;
  const statusTone: StatusTone = inGraceWindow
    ? "processing"
    : !details
      ? "muted"
      : details.order.status === "fulfilled"
        ? "ready"
        : details.order.status === "paid" || paymentSent
          ? "processing"
          : details.order.status === "rejected"
            ? "danger"
            : isExpiredUnpaid
              ? "muted"
              : "pending";

  // Refresh while the card is on its way; once it is there (or cancelled), Delete waits in Details.
  const footer = (
    <OrderFooter
      refreshable={!isFinished}
      refreshing={info.isFetching}
      onRefresh={() => void info.refetch()}
      canDelete={canDelete}
      requiresConfirm={() => !isSafeOneClick()}
      paidWarning={paidWarning}
      fallbackError={t("giftCards.ctx.providerError")}
      onDelete={deleteOrder}
    />
  );
  return (
    <aside className="gift-detail-pane" aria-label={t("giftCards.order")} data-testid="gift-order-pane">
      <OrderHeader
        provider="ctx"
        walletId={walletId}
        networkDir={network.dirName}
        piggySignedIn={piggySignedIn}
        piggyCatalogReady={piggyCatalogReady}
        merchant={matchedMerchant}
        title={title}
        cents={cents}
        country="US"
        statusLabel={statusLabel}
        statusTone={statusTone}
        onClose={onClose}
      />

      {((info.isPending && !details) || info.isPlaceholderData) && (
        <LoadingState testId="ctx-order-loading" text={t("giftCards.ctx.loadingOrder")} />
      )}
      {info.isError && <p className="form-problem" role="alert">{orderMessage(info.error, t("giftCards.ctx.providerError"))}</p>}

      {details && (
        <>
          {inGraceWindow && <FulfillmentProgress elapsedMs={elapsedMs} progressPercent={progressPercent} />}
          {details.order.request && !details.order.invoice && !details.paymentUnacknowledged && (details.invoiceVerifiable || details.order.txid !== null || details.order.paymentUnknown || hadRecentSend) && (
            <CtxRequestCheckout
              order={details.order}
              request={details.order.request}
              network={network}
              walletId={walletId}
              inGraceWindow={inGraceWindow}
              onPaymentSent={markSent}
              merchantKey={buyAgainMerchant?.key}
              onBuyAgain={onBuyAgain}
              onOtherStore={onOtherStore}
            />
          )}
          {details.paymentUnacknowledged && details.order.txid !== null && (
            <div className="gift-state-card" role="status" data-testid="ctx-payment-untold">
              <p className="field-hint">{t("giftCards.ctx.untold")}</p>
              <dl className="detail-list">
                <DetailRow label={t("giftCards.ctx.untoldOrder")}>
                  <CopyValue value={details.order.id} action={t("giftCards.ctx.copyOrder")} mono />
                </DetailRow>
                <DetailRow label={t("giftCards.ctx.untoldTx")}>
                  <CopyValue value={details.order.txid} action={t("pay.result.copyTxid")} mono truncate />
                </DetailRow>
              </dl>
            </div>
          )}
          {details.order.invoice && (details.invoiceVerifiable || details.order.txid !== null || hadRecentSend) && (
            <CtxCheckout
              details={details}
              invoice={details.order.invoice}
              network={network}
              walletId={walletId}
              inGraceWindow={inGraceWindow}
              onPaymentSent={markSent}
            />
          )}
          {!inGraceWindow &&
            !info.isPlaceholderData &&
            details.order.status === "unpaid" &&
            !details.invoiceVerifiable &&
            details.order.txid === null &&
            !details.order.paymentUnknown &&
            !hadRecentSend &&
            !isExpiredUnpaid && (
              <div className="gift-state-card" role="status" data-testid="ctx-invoice-unverifiable">
                <p className="field-hint">
                  {details.invoiceProblem === "changed"
                    ? t("giftCards.ctx.invoiceChanged")
                    : details.invoiceProblem === "unreadable"
                      ? t("giftCards.ctx.invoiceUnreadable")
                      : details.invoiceProblem === "noInvoice"
                        ? t("giftCards.ctx.invoiceMissing")
                        : t("giftCards.ctx.invoicePending")}
                </p>
                {details.invoiceProblem !== null && (
                <OrderNextStep
                  merchantKey={details.invoiceProblem === "unreadable" ? undefined : buyAgainMerchant?.key}
                  label={t("giftCards.newPrice")}
                  onBuyAgain={onBuyAgain}
                  onOtherStore={onOtherStore}
                  testId="ctx-new-price"
                />
                )}
              </div>
            )}
          {!inGraceWindow && details.order.status === "paid" && (
            <div className="gift-state-card is-inline" role="status">
              <span className="spinner" aria-hidden="true" />
              <p className="field-hint">
                {t(hadRecentSend ? "giftCards.processingDelayed" : "giftCards.processingHint")}
              </p>
            </div>
          )}
          {!inGraceWindow &&
            details.order.status === "unpaid" &&
            details.order.invoice === null &&
            details.order.request === null &&
            details.order.txid === null &&
            !hadRecentSend &&
            isExpiredUnpaid && (
            <div className="gift-state-card">
              <p className="field-hint">{t("giftCards.expired")}</p>
              <OrderNextStep merchantKey={buyAgainMerchant?.key} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
            </div>
          )}
          {(isExpiredUnpaid || isSafeOneClick()) && <MovedNote walletId={walletId} provider="ctx" order={orderId} />}
          {!inGraceWindow && (details.order.invoice !== null || details.order.request !== null) && isExpiredUnpaid && (
            <OrderNextStep merchantKey={buyAgainMerchant?.key} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
          )}
          {details.order.status === "fulfilled" &&
            (details.cardNumber || details.cardPin || details.redeemUrl || details.barcode || details.extras.length > 0 ? (
              <VoucherCard
                code={details.cardNumber}
                codeLabel={t("giftCards.ctx.cardNumber")}
                pin={details.cardPin}
                pinLabel={t("giftCards.ctx.cardPin")}
                claimHost={details.redeemUrl}
                onOpenClaim={details.redeemUrl ? () => openClaim(details.redeemUrl!) : undefined}
                barcode={details.barcode}
                extras={details.extras}
              />
            ) : (
              <div className="gift-state-card">
                <p className="field-hint">{t("giftCards.ctx.noCodes")}</p>
              </div>
            ))}
          {claimError && <p className="form-problem" role="alert">{claimError}</p>}
          <OrderMeta orderId={details.order.id}>{isFinished && footer}</OrderMeta>
        </>
      )}

      {!isFinished && footer}
    </aside>
  );
}

function BitrefillOrderPane({
  walletId,
  orderId,
  preview,
  initialBitrefillOrder,
  network,
  merchants,
  piggySignedIn,
  piggyCatalogReady,
  onClose,
  onBuyAgain,
  onOtherStore,
}: OrderPaneProps) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const sendKey = `bitrefill:${orderId}`;
  const info = useQuery({
    queryKey: ["bitrefillGiftCards", walletId, "detail", orderId],
    queryFn: () => b.bitrefillGiftCardDetails(walletId, orderId),
    placeholderData: initialBitrefillOrder ? bitrefillPlaceholder(initialBitrefillOrder) : undefined,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchInterval: ({ state }) => {
      const data = state.data;
      const sentAt = recentSends.get(sendKey);
      const inGrace = sentAt !== undefined && Date.now() - sentAt < FULFILLMENT_GRACE_MS;
      if (data?.finished) return false;
      const nonTerminalPaid =
        sentAt !== undefined ||
        (data !== undefined && (data.order.status === "processing" || data.order.txid !== null));
      if (state.status === "error") return nonTerminalPaid ? 10_000 : false;
      if (!data) return false;
      if (inGrace) return 2000;
      return nonTerminalPaid ? 10_000 : false;
    },
  });
  const details = info.data;
  const isFinished = details !== undefined && details.finished;
  const { inGraceWindow, hadRecentSend, elapsedMs, progressPercent, markSent } = useFulfillmentGrace(sendKey, isFinished);

  useEffect(() => {
    if (!details || info.isPlaceholderData) return;
    client.setQueryData<BitrefillOrder[]>(["bitrefillGiftCards", walletId, "orders"], (prev) =>
      prev?.map((o) =>
        o.id === details.order.id && (o.status !== details.order.status || o.txid !== details.order.txid)
          ? { ...o, status: details.order.status, txid: details.order.txid }
          : o,
      ),
    );
  }, [client, walletId, details, info.isPlaceholderData]);

  const [claimError, setClaimError] = useState<string | null>(null);
  const openClaim = (cardIndex: number, host: string) => {
    setClaimError(null);
    void b.bitrefillGiftCardOpenClaim(walletId, orderId, cardIndex, host)
      .catch((e: unknown) => setClaimError(orderMessage(e, t("giftCards.bitrefill.providerError"))));
  };
  const paidWarning =
    inGraceWindow ||
    hadRecentSend ||
    (details !== undefined &&
      (details.order.txid !== null || details.order.status === "processing" || details.order.status === "complete"));
  const canDelete =
    !info.isPlaceholderData &&
    (details?.order.createdAt ?? 0) > 0 &&
    deleteOffered(
      inGraceWindow || hadRecentSend || (details !== undefined && (details.order.txid !== null || details.order.paymentUnknown)),
      isFinished,
    );
  const isSafeOneClick = () =>
    !inGraceWindow &&
    !hadRecentSend &&
    !info.isPlaceholderData &&
    details !== undefined &&
    details.order.txid === null &&
    (details.order.status === "failed" ||
      (details.order.status === "unpaid" &&
        (details.order.invoice === null || Date.now() >= details.order.expiresAt * 1000)));
  const deleteOrder = async () => {
    await b.bitrefillGiftCardDeleteOrder(walletId, orderId);
    recentSends.delete(sendKey);
    client.setQueryData<BitrefillOrder[]>(
      ["bitrefillGiftCards", walletId, "orders"],
      (prev) => prev?.filter((o) => o.id !== orderId),
    );
    void client.invalidateQueries({ queryKey: ["bitrefillGiftCards", walletId, "orders"] });
    client.removeQueries({ queryKey: ["bitrefillGiftCards", walletId, "detail", orderId] });
    onClose();
  };

  const displayRawName = details ? details.order.merchantName || preview?.merchantName || details.order.id : preview?.merchantName ?? "";
  const exactMerchant = details?.order.merchantId
    ? merchants.find((m) => m.bitrefill?.id === details.order.merchantId) ?? null
    : null;
  const title = exactMerchant?.name ?? (displayRawName ? cleanOrderMerchantName(displayRawName) : t("giftCards.order"));
  const cents = details ? details.order.faceMinor : preview?.cents ?? null;
  const currency = details?.order.currency || preview?.currency || "USD";
  const buyAgainKey = exactMerchant?.currency === currency ? exactMerchant.key : undefined;
  const expiryNow = useExpiryClock(details?.order.expiresAt);
  const isExpiredUnpaid =
    !inGraceWindow &&
    !hadRecentSend &&
    details !== undefined &&
    details.order.status === "unpaid" &&
    details.order.txid === null &&
    (details.order.invoice === null || expiryNow >= details.order.expiresAt * 1000);
  const statusLabel = inGraceWindow
    ? t("giftCards.issuingStatus")
    : details
      ? isExpiredUnpaid
        ? t("giftCards.expiredStatus")
        : t(`giftCards.bitrefill.status.${details.order.status}`)
      : null;
  const statusTone: StatusTone = inGraceWindow
    ? "processing"
    : !details
      ? "muted"
      : details.order.status === "complete"
        ? "ready"
        : details.order.status === "processing"
          ? "processing"
          : details.order.status === "failed"
            ? "danger"
            : isExpiredUnpaid
              ? "muted"
              : "pending";

  // Refresh while the card is on its way; once it is there (or cancelled), Delete waits in Details.
  const footer = (
    <OrderFooter
      refreshable={!isFinished}
      refreshing={info.isFetching}
      onRefresh={() => void info.refetch()}
      canDelete={canDelete}
      requiresConfirm={() => !isSafeOneClick()}
      paidWarning={paidWarning}
      fallbackError={t("giftCards.bitrefill.providerError")}
      onDelete={deleteOrder}
    />
  );
  return (
    <aside className="gift-detail-pane" aria-label={t("giftCards.order")} data-testid="gift-order-pane">
      <OrderHeader
        provider="bitrefill"
        walletId={walletId}
        networkDir={network.dirName}
        piggySignedIn={piggySignedIn}
        piggyCatalogReady={piggyCatalogReady}
        merchant={exactMerchant}
        title={title}
        cents={cents}
        currency={currency}
        country={details?.order.country ?? null}
        statusLabel={statusLabel}
        statusTone={statusTone}
        onClose={onClose}
      />

      {((info.isPending && !details) || info.isPlaceholderData) && (
        <LoadingState testId="bitrefill-order-loading" text={t("giftCards.bitrefill.loadingOrder")} />
      )}
      {info.isError && (
        <p className="form-problem" role="alert">{orderMessage(info.error, t("giftCards.bitrefill.providerError"))}</p>
      )}

      {details && (
        <>
          {inGraceWindow && <FulfillmentProgress elapsedMs={elapsedMs} progressPercent={progressPercent} />}
          {details.order.invoice && (details.invoiceVerifiable || details.order.txid !== null || hadRecentSend) && (
            <BitrefillCheckout
              details={details}
              invoice={details.order.invoice}
              network={network}
              walletId={walletId}
              inGraceWindow={inGraceWindow}
              onPaymentSent={markSent}
            />
          )}
          {!inGraceWindow &&
            !info.isPlaceholderData &&
            details.order.status === "unpaid" &&
            !details.invoiceVerifiable &&
            details.order.txid === null &&
            !hadRecentSend &&
            !isExpiredUnpaid && (
              <div className="gift-state-card" role="status" data-testid="bitrefill-invoice-unverifiable">
                <p className="field-hint">{t("giftCards.bitrefill.invoicePending")}</p>
                <OrderNextStep merchantKey={buyAgainKey} label={t("giftCards.newPrice")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
              </div>
            )}
          {!inGraceWindow && details.order.status === "processing" && (
            <div className="gift-state-card is-inline" role="status">
              <span className="spinner" aria-hidden="true" />
              <p className="field-hint">
                {t(hadRecentSend ? "giftCards.processingDelayed" : "giftCards.processingHint")}
              </p>
            </div>
          )}
          {!inGraceWindow &&
            details.order.status === "unpaid" &&
            details.order.invoice === null &&
            details.order.txid === null &&
            !hadRecentSend &&
            isExpiredUnpaid && (
            <div className="gift-state-card">
              <p className="field-hint">{t("giftCards.expired")}</p>
              <OrderNextStep merchantKey={buyAgainKey} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
            </div>
          )}
          {(isExpiredUnpaid || isSafeOneClick()) && <MovedNote walletId={walletId} provider="bitrefill" order={orderId} />}
          {!inGraceWindow && details.order.invoice !== null && isExpiredUnpaid && (
            <OrderNextStep merchantKey={buyAgainKey} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
          )}
          {details.order.status === "complete" &&
            (details.cards.some((c) => c.code || c.pin || c.claimHost || c.instructions || c.barcode || c.expires || c.extras.length > 0) ? (
              details.cards.map((card, i) => (
                <div key={`${orderId}-${i}`} className="gift-bitrefill-card">
                  <VoucherCard
                    code={card.code}
                    codeLabel={t("giftCards.claimCode")}
                    pin={card.pin}
                    pinLabel={t("giftCards.pin")}
                    claimHost={card.claimHost}
                    onOpenClaim={card.claimHost ? () => openClaim(i, card.claimHost!) : undefined}
                    barcode={card.barcode}
                    extras={card.expires ? [{ label: t("giftCards.expires"), value: expiryText(card.expires) }, ...card.extras] : card.extras}
                    instructions={card.instructions}
                    links={card.links}
                  />
                </div>
              ))
            ) : (
              <div className="gift-state-card">
                <p className="field-hint">{t("giftCards.bitrefill.noCodes")}</p>
              </div>
            ))}
          {claimError && <p className="form-problem" role="alert">{claimError}</p>}
          <OrderMeta orderId={details.order.id}>{isFinished && footer}</OrderMeta>
        </>
      )}

      {!isFinished && footer}
    </aside>
  );
}

function CardsRelayVoucher({ card, index, count, onOpenClaim }: {
  card: CardsRelayCard;
  index: number;
  count: number;
  onOpenClaim: (index: number, host: string) => void;
}) {
  const t = useT();
  const barcodeLabel = t("giftCards.cardsrelay.barcode");
  return (
    <div className="gift-voucher-card" data-testid={`cardsrelay-card-${index}`}>
      {count > 1 && <span className="gift-code-label">{t("giftCards.cardsrelay.cardOf", { n: index + 1, count })}</span>}
      <VoucherCard
        code={card.number}
        codeLabel={t("giftCards.cardsrelay.cardNumber")}
        pin={card.pin}
        pinLabel={t("giftCards.cardsrelay.cardPin")}
        claimHost={card.redeemHost}
        onOpenClaim={card.redeemHost ? () => onOpenClaim(index, card.redeemHost!) : undefined}
      >
        {card.redeemChallenge && (
          <div className="gift-pin-block" data-testid="gift-copy-challenge">
            <span className="gift-code-label">{t("giftCards.cardsrelay.redeemCode")}</span>
            <CopyValue value={card.redeemChallenge} label={t("giftCards.cardsrelay.redeemCode")} mono secret />
          </div>
        )}
        {card.barcodeValue && (
          <div className="gift-barcode-block">
            <span className="gift-code-label">{barcodeLabel}</span>
            <GiftBarcode value={card.barcodeValue} format={card.barcodeFormat} label={barcodeLabel} />
            <span className="gift-barcode-value" data-testid="gift-barcode-value">{card.barcodeValue}</span>
          </div>
        )}
      </VoucherCard>
    </div>
  );
}

function RefundNote({ details, network }: { details: CardsRelayOrderDetails; network: NetworkInfo }) {
  const t = useT();
  const shown = useDisplay(network);
  const { order, refund, partialRefund } = details;
  const reason = order.status === "rejected" ? order.reason : null;
  const sent = partialRefund ?? refund;
  return (
    <>
      {reason && (
        <div className="gift-state-card" role="status" data-testid="cardsrelay-reason">
          <p className="field-hint">{t(`giftCards.cardsrelay.reason.${reason === "other" ? "declined" : reason}`)}</p>
        </div>
      )}
      {partialRefund && (
        <div className="gift-state-card" role="status" data-testid="cardsrelay-partial-refund">
          <p className="field-hint">
            {t(partialRefund.sent ? "giftCards.cardsrelay.partialSent" : "giftCards.cardsrelay.partialPending", { count: partialRefund.cards ?? 1 })}
          </p>
        </div>
      )}
      {sent?.sent && (sent.txid || (sent.duffs !== null && sent.address)) && (
        <div className="gift-state-card" data-testid="cardsrelay-refund-sent">
          {sent.duffs !== null && sent.address && (
            <p className="field-hint">{t("giftCards.cardsrelay.refundSent", { amount: shown.withUnit(sent.duffs), address: sent.address })}</p>
          )}
          {sent.txid && <CopyValue value={sent.txid} label={t("giftCards.cardsrelay.refundTxLabel")} mono />}
        </div>
      )}
    </>
  );
}

function CardsRelayOrderPane({
  walletId,
  orderId,
  preview,
  initialCardsRelayOrder,
  network,
  merchants,
  piggySignedIn,
  piggyCatalogReady,
  onClose,
  onBuyAgain,
  onOtherStore,
}: OrderPaneProps) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const sendKey = `cardsrelay:${orderId}`;
  const info = useQuery({
    queryKey: ["cardsrelayGiftCards", walletId, "detail", orderId],
    queryFn: () => b.cardsrelayGiftCardDetails(walletId, orderId),
    placeholderData: initialCardsRelayOrder ? cardsrelayPlaceholder(initialCardsRelayOrder) : undefined,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchInterval: ({ state }) => {
      const data = state.data;
      const sentAt = recentSends.get(sendKey);
      const inGrace = sentAt !== undefined && Date.now() - sentAt < FULFILLMENT_GRACE_MS;
      if (data?.finished) return false;
      const owed =
        sentAt !== undefined || (data !== undefined && (data.order.status === "paid" || data.order.txid !== null));
      if (state.status === "error") return owed ? 10_000 : false;
      if (!data) return false;
      if (inGrace) return 2000;
      if (data.order.status === "rejected") return owed ? 30_000 : false;
      return owed ? 5000 : false;
    },
  });
  const details = info.data;
  const isFinished = details !== undefined && details.finished;
  const { inGraceWindow, hadRecentSend, elapsedMs, progressPercent, markSent } = useFulfillmentGrace(sendKey, isFinished);

  useEffect(() => {
    if (!details || info.isPlaceholderData) return;
    client.setQueryData<CardsRelayOrder[]>(["cardsrelayGiftCards", walletId, "orders"], (prev) =>
      prev?.map((o) =>
        o.id === details.order.id
          && (o.status !== details.order.status || o.reason !== details.order.reason || o.txid !== details.order.txid)
          ? { ...o, status: details.order.status, reason: details.order.reason, txid: details.order.txid }
          : o,
      ),
    );
  }, [client, walletId, details, info.isPlaceholderData]);

  const [claimError, setClaimError] = useState<string | null>(null);
  const openClaim = (card: number, host: string) => {
    setClaimError(null);
    void b.cardsrelayGiftCardOpenClaim(walletId, orderId, card, host)
      .catch((e: unknown) => setClaimError(orderMessage(e, t("giftCards.cardsrelay.providerError"))));
  };
  const paidWarning =
    inGraceWindow ||
    hadRecentSend ||
    (details !== undefined &&
      (details.order.txid !== null || details.order.status === "paid" || details.order.status === "fulfilled"));
  const canDelete =
    !info.isFetching &&
    !info.isError &&
    deleteOffered(
      inGraceWindow || hadRecentSend || (details !== undefined && (details.order.txid !== null || details.order.paymentUnknown)),
      isFinished,
    );
  const isSafeOneClick = () =>
    !inGraceWindow &&
    !hadRecentSend &&
    !info.isPlaceholderData &&
    details !== undefined &&
    details.order.txid === null &&
    (details.order.status === "rejected" ||
      (details.order.status === "unpaid" && Date.now() >= details.order.expiresAt * 1000));
  const deleteOrder = async () => {
    try {
      await b.cardsrelayGiftCardDeleteOrder(walletId, orderId);
    } catch (e) {
      await client.invalidateQueries({ queryKey: ["cardsrelayGiftCards", walletId] });
      throw e;
    }
    recentSends.delete(sendKey);
    client.setQueryData<CardsRelayOrder[]>(
      ["cardsrelayGiftCards", walletId, "orders"],
      (prev) => prev?.filter((o) => o.id !== orderId),
    );
    void client.invalidateQueries({ queryKey: ["cardsrelayGiftCards", walletId, "orders"] });
    client.removeQueries({ queryKey: ["cardsrelayGiftCards", walletId, "detail", orderId] });
    onClose();
  };

  const displayRawName = details ? details.order.merchantName || preview?.merchantName || details.order.id : preview?.merchantName ?? "";
  const title = displayRawName ? cleanOrderMerchantName(displayRawName) : t("giftCards.order");
  const cents = details ? details.order.cents : preview?.cents ?? null;
  const merchantId = details?.order.merchantId;
  const inCurrency = merchants.filter((m) => m.currency === (details?.order.currency ?? preview?.currency));
  const listedMerchant = inCurrency.find((m) => m.cardsrelayOffers.some((o) => o.id === merchantId));
  const matchedMerchant = listedMerchant ?? (displayRawName ? findMerchantForOrder(displayRawName, inCurrency) : null);
  const buyAgainMerchant =
    listedMerchant ?? (displayRawName && details ? merchantToBuyAgain(displayRawName, details.order.currency, merchants) : null);
  const delayed = matchedMerchant?.cardsrelayOffers.some((o) => o.delayed) ?? false;
  const expiryNow = useExpiryClock(details?.order.expiresAt);
  const isExpiredUnpaid =
    !inGraceWindow &&
    !hadRecentSend &&
    details !== undefined &&
    details.order.status === "unpaid" &&
    details.order.txid === null &&
    expiryNow >= details.order.expiresAt * 1000;
  const reason = details?.order.status === "rejected" ? details.order.reason : null;
  const refunding = reason === "refundPending" || reason === "underpaid";
  const statusLabel = inGraceWindow
    ? t("giftCards.issuingStatus")
    : details
      ? isExpiredUnpaid
        ? t("giftCards.expiredStatus")
        : reason === "refunded"
          ? t("giftCards.status.refunded")
          : refunding
            ? t("giftCards.status.refunding")
            : t(`giftCards.cardsrelay.status.${details.order.status}`)
      : null;
  const statusTone: StatusTone = inGraceWindow
    ? "processing"
    : !details
      ? "muted"
      : details.order.status === "fulfilled"
        ? "ready"
        : details.order.status === "paid"
          ? "processing"
          : reason === "refunded"
            ? "muted"
            : refunding
              ? "pending"
              : details.order.status === "rejected"
                ? "danger"
                : isExpiredUnpaid
                  ? "muted"
                  : "pending";

  return (
    <aside className="gift-detail-pane" aria-label={t("giftCards.order")} data-testid="gift-order-pane">
      <OrderHeader
        provider="cardsrelay"
        walletId={walletId}
        networkDir={network.dirName}
        piggySignedIn={piggySignedIn}
        piggyCatalogReady={piggyCatalogReady}
        merchant={matchedMerchant}
        title={title}
        cents={cents}
        currency={details?.order.currency ?? preview?.currency}
        country={details?.order.country ?? null}
        statusLabel={statusLabel}
        statusTone={statusTone}
        onClose={onClose}
      />

      {((info.isPending && !details) || info.isPlaceholderData) && (
        <LoadingState testId="cardsrelay-order-loading" text={t("giftCards.cardsrelay.loadingOrder")} />
      )}
      {info.isError && <p className="form-problem" role="alert">{orderMessage(info.error, t("giftCards.cardsrelay.providerError"))}</p>}

      {details && (
        <>
          {inGraceWindow && <FulfillmentProgress elapsedMs={elapsedMs} progressPercent={progressPercent} />}
          {details.order.invoice && (details.invoiceVerifiable || details.order.txid !== null || hadRecentSend) && (
            <CtxCheckout
              provider="cardsrelay"
              details={details}
              invoice={details.order.invoice}
              network={network}
              walletId={walletId}
              inGraceWindow={inGraceWindow}
              onPaymentSent={markSent}
            />
          )}
          {!inGraceWindow &&
            !info.isPlaceholderData &&
            details.order.status === "unpaid" &&
            !details.invoiceVerifiable &&
            details.order.txid === null &&
            !hadRecentSend &&
            !isExpiredUnpaid && (
              <div className="gift-state-card" role="status" data-testid="cardsrelay-invoice-unverifiable">
                <p className="field-hint">{t(details.priceChanged ? "giftCards.cardsrelay.invoiceChanged" : "giftCards.cardsrelay.invoicePending")}</p>
                {details.priceChanged && (
                  <OrderNextStep
                    merchantKey={buyAgainMerchant?.key}
                    label={t("giftCards.newPrice")}
                    onBuyAgain={onBuyAgain}
                    onOtherStore={onOtherStore}
                    testId="cardsrelay-new-price"
                  />
                )}
              </div>
            )}
          {details.order.status === "unpaid" && delayed && !isExpiredUnpaid && (
            <p className="field-hint">{t("giftCards.cardsrelay.delayed")}</p>
          )}
          {!inGraceWindow && details.order.status === "paid" && (
            <div className="gift-state-card is-inline" role="status" data-testid="cardsrelay-issuing">
              <span className="spinner" aria-hidden="true" />
              <p className="field-hint">{t("giftCards.cardsrelay.issuing")}</p>
            </div>
          )}
          {!inGraceWindow &&
            details.order.status === "unpaid" &&
            details.order.invoice === null &&
            details.order.txid === null &&
            !hadRecentSend &&
            isExpiredUnpaid && (
            <div className="gift-state-card">
              <p className="field-hint">{t("giftCards.expired")}</p>
              <OrderNextStep merchantKey={buyAgainMerchant?.key} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
            </div>
          )}
          {(isExpiredUnpaid || isSafeOneClick()) && <MovedNote walletId={walletId} provider="cardsrelay" order={orderId} />}
          {!inGraceWindow && details.order.invoice !== null && isExpiredUnpaid && (
            <OrderNextStep merchantKey={buyAgainMerchant?.key} label={t("giftCards.buyAgain")} onBuyAgain={onBuyAgain} onOtherStore={onOtherStore} />
          )}
          {details.cards.map((card, index) => (
            <CardsRelayVoucher key={index} card={card} index={index} count={details.cards.length} onOpenClaim={openClaim} />
          ))}
          <RefundNote details={details} network={network} />
          {claimError && <p className="form-problem" role="alert">{claimError}</p>}
          <OrderMeta orderId={details.order.id} />
          {details.order.refundAddress && details.order.status !== "fulfilled" && (
            <p className="field-hint" data-testid="cardsrelay-refund-address">
              {t(details.order.network === "shielded" ? "giftCards.cardsrelay.refundToLessFee" : "giftCards.cardsrelay.refundTo", { address: details.order.refundAddress })}
            </p>
          )}
        </>
      )}

      <OrderFooter
        refreshing={info.isFetching}
        onRefresh={() => {
          void info.refetch();
          void client.invalidateQueries({ queryKey: [...keys.coinsAll(walletId), "estimate"] });
        }}
        canDelete={canDelete}
        requiresConfirm={() => !isSafeOneClick()}
        paidWarning={paidWarning}
        fallbackError={t("giftCards.cardsrelay.providerError")}
        onDelete={deleteOrder}
      />
    </aside>
  );
}
