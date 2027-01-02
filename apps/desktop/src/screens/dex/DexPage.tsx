import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { errorMessage } from "../../api/errorText";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type RefObject } from "react";
import { hasCode, type Backend } from "../../api/backend";
import type { DexAddressRole, DexAsset, DexOrder, DexQuote, NetworkInfo, OutPoint, WalletSummary } from "../../api/generated/types";
import { lockGeneration } from "../../api/lockGate";
import { BackendContext, keys, useBackend, useDexAssets, useKeyless, useLockStatus, usePaymentPending, usePlainSpendable, useSellEstimate } from "../../api/queries";
import { closeSendDraft } from "../../api/send";
import { openActivity, ui, useUi, type DexPrefill } from "../../app/ui";
import { useDebounced } from "../../app/useDebounced";
import { useBackHandler } from "../../app/navigation";
import { ActionBar } from "../../components/ActionBar";
import { CopyIconButton } from "../../components/copy";
import { ActionOnPhone, FoldOnPhone } from "../../components/adaptive";
import { AddressLine } from "../../components/AddressLine";
import { useCompact } from "../../app/layout";
import { AmountInput } from "../../components/AmountInput";
import { DashButton, Icon } from "../../components/basics";
import { DetailRow } from "../../components/detail";
import { LoadingState } from "../../components/history";
import { VectorIcon } from "../../components/icons/vector";
import { QrCode, QrPlaceholder } from "../../components/qr";
import { focusIsLost } from "../../components/sheet";
import { useDismiss } from "../../components/sheetPopover";
import { showToast } from "../../components/toast";
import { chainUsesMemo, validateDexAddress } from "../../dex/address";
import { dashStringToDuffs, dexAmountProblem, normalizeDecimalInput, receiveInput } from "../../dex/amount";
import { AssetIcon } from "../../dex/AssetIcon";
import { ACTIVE_STATUSES, buyDepositStatus, buyRefreshOffered, quoteLive, sellUnconfirmed } from "../../dex/expiry";
import { orderShown, resolveCatalogAsset } from "../../dex/link";
import { SwapAmounts } from "../../dex/SwapAmounts";
import { quoteSellMax, sellLimitText, sellMaxError } from "../../dex/max";
import { acknowledgeSell, modeAfterResult, pinReviewed, SellDeposit, sellDepositPending, sellKey, sentOrder, subscribeSellDeposits, SWAP_DRAFT_CLOSED, unsettledSell, withSent, type ReviewedSell, type SellMode } from "../../dex/sell";
import { amountAfterAssetChange, assetContract, defaultBuyAsset, isCanonicalAsset, pickerRows, sameAssetId } from "../../dex/picker";
import { buildDepositUri } from "../../dex/uri";
import { percentLess, worthInDuffs } from "../../dex/value";
import { ENTRY_TEXT } from "../../fiat/entryText";
import { overpays, useMarketPrice, ValueNote } from "../../fiat/market";
import { useFiat, useRates } from "../../fiat/rates";
import { duffsToMinor, formatMinor } from "../../format/fiat";
import { display, useDisplay } from "../../format/display";
import { pendingShortfall } from "../../format/spendable";
import { useCoreHeld } from "../../payments/coreGap";
import { t as tNow, useT, type Translate } from "../../i18n";
import { Page } from "../Routes";
import { ConfirmSheet } from "../pay/ConfirmSheet";
import { ExternalAmountFields, useDenominationSwitch, useExternalUnits, useShownPricing } from "../pay/ExternalAmountFields";
import { buildExternalPricing, duffsToUnitInput, fiatAmountToDuffs, formatExternalSecondary, type ExternalUnit } from "../pay/externalAmount";
import { draftSpec, FormField, useEstimate, useMaxOrigin, usePaySheets } from "../pay/form";
import { FromStep } from "../pay/PayFromBalance";
import { sourceLabel } from "../pay/fromBalance";
import { fundsRefusal, fundsRows, tileSays, useChosenFunds, usePayFunds, type FundsChoice } from "../pay/payFunds";
import { confirmedOf, DEFAULT_ADVANCED, failureText } from "../pay/model";
import { ResultSheet, SendingSheet } from "../pay/ResultSheet";
import type { DraftSpec } from "../pay/useDraft";
import { serviceAgreed, useServiceAgreed } from "../../services/agreed";
import { SwapServicesSheet } from "../services/ServicesSheet";
import "./dex.css";

type Mode =
  | { kind: "portal" }
  | { kind: "sell"; step: "amount" | "destination" | "review" }
  | { kind: "buy"; step: "amount" | "refund" | "deposit" }
  | SellMode;

const ACTIVE_ORDER_POLL_MS = 5_000;
const POLL_INTERVAL_MS = 30_000;

/** Why a swap's status could not be read. The deposit was sent already: a company's refusal is never about its details. */
const statusFailure = (t: Translate, e: unknown) => (hasCode(e, "invalid_argument") ? t("errors.swap.statusUnread") : errorMessage(e, t("errors.swap.statusUnread")));

export function dryDexAddress(address: string, localError: string | null, refusedAddress: string | null): string | null {
  const trimmed = address.trim();
  return localError === null && trimmed !== "" && trimmed !== refusedAddress ? trimmed : null;
}

export function addressRefusal(error: unknown, role: DexAddressRole, address: string) {
  if (!hasCode(error, "invalid_argument") || error.data?.kind !== "dexAddressRefused" || error.data.role !== role) return null;
  return { address, error, permanent: error.data.permanent };
}

function amountProblemText(t: Translate, text: string, symbol: string, decimals: number): string | null {
  switch (dexAmountProblem(text, decimals)) {
    case null:
      return null;
    case "notNumber":
      return t("dex.amount.notNumber");
    case "comma":
      return t("dex.amount.comma");
    case "tooManyDecimals":
      return t("dex.amount.tooManyDecimals", { symbol, count: decimals });
    case "notPositive":
      return t("dex.amount.notPositive");
  }
}

function duffsToDashString(duffs: number): string {
  const whole = Math.floor(duffs / 100_000_000);
  const frac = String(duffs % 100_000_000).padStart(8, "0").replace(/0+$/, "");
  return frac ? `${whole}.${frac}` : String(whole);
}

function fmtUsd(price: number): string {
  if (!Number.isFinite(price) || price <= 0) return "—";
  if (price >= 1000) return `$${Math.round(price).toLocaleString("en-US")}`;
  if (price >= 1) return `$${price.toFixed(2)}`;
  return `$${price.toFixed(4)}`;
}

function fmtDuration(seconds: number | null): string {
  if (!seconds || seconds <= 0) return "—";
  if (seconds < 60) return tNow("dex.time.seconds", { count: seconds });
  const mins = Math.max(1, Math.round(seconds / 60));
  return tNow("dex.time.minutes", { count: mins });
}

function fmtCountdown(expiresAt: number | null, nowSec: number): string | null {
  if (!expiresAt) return null;
  const diff = expiresAt - nowSec;
  if (diff <= 0) return null;
  const m = Math.floor(diff / 60);
  const s = diff % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

/** False once the quote's expiry passes; re-renders at that moment. */
function useQuoteLive(expiresAt: number | null | undefined): boolean {
  const [now, setNow] = useState(() => Date.now());
  const live = quoteLive(expiresAt, now);
  useEffect(() => {
    if (!live || expiresAt == null) return;
    const ms = expiresAt * 1000 - Date.now();
    if (ms <= 0) {
      setNow(Date.now());
      return;
    }
    const id = window.setTimeout(() => setNow(Date.now()), Math.min(ms + 50, 2_147_483_647));
    return () => window.clearTimeout(id);
  }, [expiresAt, live]);
  return live;
}

/** Custom DraftApi for Dash DEX Sell swaps using `dexPrepareSellDraft` (supports optional Maya OP_RETURN memo):
 * the deposit of the reviewed quote, broadcast once at most. */
function useDexSellDraft(walletId: string, locked: boolean, reviewed: ReviewedSell | null, onSent: (txid: string) => void) {
  const b = useBackend();
  const client = useQueryClient();
  const onSentRef = useRef(onSent);
  onSentRef.current = onSent;
  const lockedNow = useRef(locked);
  lockedNow.current = locked;
  const attempt = useMemo(() => {
    if (!reviewed) return null;
    return {
      deposit: new SellDeposit(b, walletId, reviewed, (txid) => {
        // A list read while it was being sent still has it waiting, whatever page shows it next.
        const queryKey = keys.dexOrders(walletId);
        void client.cancelQueries({ queryKey });
        client.setQueryData<DexOrder[]>(queryKey, (kept) => withSent(kept, txid));
        void client.invalidateQueries({ queryKey });
        onSentRef.current(txid);
      }),
      broadcasts: new Set<Promise<unknown>>(),
      txids: new Map<number, string>(),
      attempted: new Set<number>(),
      dismissed: false,
      retired: false,
      grantGeneration: null as number | null,
      /** Another wallet was shown since authorization began (even if this one is shown again). */
      walletSwitched: false,
      unwatch: null as (() => void) | null,
    };
  }, [b, client, walletId, reviewed]);
  const expiresAt = reviewed?.expiresAt ?? null;

  const close = useCallback(async () => {
    if (!attempt) return;
    const pending = attempt.deposit.retire();
    if (!pending) return;
    const handle = await pending.catch(() => null);
    if (handle === null) return;
    const running = [...attempt.broadcasts];
    await Promise.allSettled(running);
    try {
      const { warning } = await closeSendDraft(handle, running.length > 0);
      if (warning) showToast(warning);
    } catch {
      // Handle dropped on network switch.
    }
  }, [attempt]);

  useLayoutEffect(() => {
    if (!attempt) return;
    attempt.retired = false;
    attempt.deposit.activate();
    return () => {
      attempt.retired = true;
      if (attempt.dismissed) return;
      void close();
      attempt.unwatch?.();
      attempt.unwatch = null;
      if (attempt.broadcasts.size === 0) attempt.deposit.finishPayment();
    };
  }, [attempt, close]);

  const finishPayment = useCallback(() => {
    if (!attempt) return;
    if (attempt.dismissed && attempt.retired) void close();
    attempt.dismissed = false;
    attempt.grantGeneration = null;
    attempt.unwatch?.();
    attempt.unwatch = null;
    attempt.walletSwitched = false;
    attempt.deposit.finishPayment();
  }, [attempt, close]);

  const lockedForPayment = useCallback(() => lockedNow.current || !!attempt?.walletSwitched ||
    (attempt?.grantGeneration != null && attempt.grantGeneration !== lockGeneration()), [attempt]);

  const withDraft = useCallback(<T,>(job: (draft: number) => Promise<T>): Promise<T> => {
    if (!attempt) return Promise.reject(SWAP_DRAFT_CLOSED);
    return attempt.deposit.withDraft(
      (r) => b.dexPrepareSellDraft(walletId, r.depositAddress, r.amountDuffs, r.memo, r.expiresAt),
      lockedForPayment,
      job,
    );
  }, [b, walletId, attempt, lockedForPayment]);

  const estimate = useCallback(
    (_spec: DraftSpec) => withDraft((handle) => b.draftEstimate(handle)),
    [b, withDraft],
  );

  const prepare = useCallback(
    (_spec: DraftSpec, grantId: string) =>
      withDraft(async (d) => {
        if (!quoteLive(expiresAt, Date.now())) {
          throw { code: "send.cancelled", message: "This swap quote has expired.", data: null };
        }
        const prepared = await b.draftPrepare(d, grantId);
        attempt?.txids.set(prepared.handle, prepared.summary.txid);
        return { draft: d, prepared };
      }),
    [b, withDraft, expiresAt, attempt],
  );

  const open = useCallback((_spec: DraftSpec) => withDraft((d) => Promise.resolve(d)), [withDraft]);

  const createUnsigned = useCallback(async () => {
    throw { code: "invalid_argument", message: "Unsigned PSBT is not supported for DEX swaps.", data: null };
  }, []);

  const broadcast = useCallback(
    (d: number, prepared: number) => {
      if (!attempt?.deposit.active || lockedForPayment()) return Promise.reject(SWAP_DRAFT_CLOSED);
      const retry = attempt.attempted.has(prepared);
      attempt.attempted.add(prepared);
      const p = attempt.deposit.broadcast(d, prepared, attempt.txids.get(prepared) ?? "", retry);
      attempt.broadcasts.add(p);
      void p.finally(() => attempt.broadcasts.delete(p)).catch(() => undefined);
      return p;
    },
    [attempt, lockedForPayment],
  );

  const abandon = useCallback(
    async (d: number, prepared: number) => {
      await b.draftAbandon(d, prepared);
    },
    [b],
  );

  const spendOnly = useCallback(
    (coins: OutPoint[] | null) => withDraft(async (d) => void (await b.draftSetSource(d, coins ? { kind: "outpoints", outpoints: coins } : { kind: "any" }))),
    [b, withDraft],
  );

  return useMemo(() => ({
    dexSwap: true,
    dexExpiresAt: expiresAt,
    estimate,
    open,
    prepare,
    createUnsigned,
    broadcast,
    abandon,
    close,
    spendOnly,
    beginPayment: () => {
      if (!attempt?.deposit.beginPayment()) return false;
      attempt.grantGeneration = lockGeneration();
      attempt.walletSwitched = false;
      attempt.unwatch?.();
      attempt.unwatch = ui.subscribe(() => {
        const shown = ui.get().walletId;
        if (shown !== null && shown !== walletId) attempt.walletSwitched = true;
      });
      return true;
    },
    ended: () => !attempt?.deposit.active || lockedForPayment(),
    dismissPayment: () => { if (attempt) attempt.dismissed = true; },
    finishPayment,
  }), [expiresAt, estimate, open, prepare, createUnsigned, broadcast, abandon, close, spendOnly, attempt, finishPayment, lockedForPayment, walletId]);
}

/** The deposit of the reviewed quote, with the memo it carries. */
export function sellSpec({ depositAddress, amountDuffs, memo }: Pick<ReviewedSell, "depositAddress" | "amountDuffs" | "memo">): DraftSpec | null {
  const spec = draftSpec({ address: depositAddress, amount: amountDuffs, subtractFeeFromAmount: false, label: "Dash DEX", message: null }, null, DEFAULT_ADVANCED);
  return spec && (memo ? { ...spec, memo } : spec);
}

const sayNotOpened = () => showToast(tNow("activity.detail.explorerFailed"));

/** An address or transaction id: one line on a phone (AddressLine), as typed on a computer. */
function DexAddress({ value, testId }: { value: string | null | undefined; testId?: string }) {
  const compact = useCompact();
  if (!value) return <span className="dex-mono" data-testid={testId} />;
  return compact ? <AddressLine address={value} testId={testId} /> : <span className="dex-mono" data-testid={testId}>{value}</span>;
}

/** Runs `then` once the user agreed to the swap services: at once, or from the sheet that asks. */
type Ask = (then: () => void) => void;

export function DexPage({ wallet, network }: { wallet: WalletSummary; network: NetworkInfo }) {
  const [asking, setAsking] = useState<{ then: () => void } | null>(null);
  const ask: Ask = (then) => (serviceAgreed("swap") ? then() : setAsking({ then }));
  return (
    <Page route="swap">
      {network.kind === "mainnet" ? <DexMainnet wallet={wallet} network={network} ask={ask} /> : <DexPreview wallet={wallet} network={network} ask={ask} />}
      {asking && (
        <SwapServicesSheet
          onAgreed={() => {
            setAsking(null);
            asking.then();
          }}
          onClose={() => setAsking(null)}
        />
      )}
    </Page>
  );
}

/** Swaps run on mainnet only (dw-app refuses every other network). Elsewhere the same screens run
 * on a preview: the assets and live prices, dry quotes for example addresses, no orders; the last
 * step of each swap is shown and disabled. */
function DexPreview({ wallet, network, ask }: { wallet: WalletSummary; network: NetworkInfo; ask: Ask }) {
  const b = useBackend();
  const preview = useMemo(() => previewBackend(b), [b]);
  return (
    <BackendContext.Provider value={preview}>
      <DexMainnet wallet={wallet} network={network} ask={ask} preview />
    </BackendContext.Provider>
  );
}

function previewBackend(b: Backend): Backend {
  const refused = () => Promise.reject(new Error("Swaps run on mainnet."));
  const overrides: Partial<Backend> = {
    dexAssets: () => b.dexPreviewAssets(),
    dexQuote: (_walletId, request) => b.dexPreviewQuote({ ...request, dry: true }),
    dexSellMax: () => Promise.resolve(null),
    dexOrders: () => Promise.resolve([]),
    dexRefreshOrder: refused,
    dexPrepareSellDraft: refused,
    dexSellBroadcast: refused,
  };
  return new Proxy(b, { get: (target, key, receiver) => (Object.hasOwn(overrides, key) ? overrides[key as keyof Backend] : Reflect.get(target, key, receiver)) });
}

function DexMainnet({ wallet, network, ask, preview = false }: { wallet: WalletSummary; network: NetworkInfo; ask: Ask; preview?: boolean }) {
  const compact = useCompact();
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const { walletId } = wallet;
  const amounts = useDisplay(network);
  const amountMask = useUi((s) => s.discreet) ? amounts.masked() : null;
  const dexPrefill = useUi((s) => s.dexPrefill);
  const dexOrderId = useUi((s) => s.dexOrderId);

  const [mode, setMode] = useState<Mode>(() => (dexOrderId ? { kind: "order", orderId: dexOrderId } : { kind: "portal" }));
  const unsettled = useSyncExternalStore(subscribeSellDeposits, () => unsettledSell(walletId));
  const depositPending = useSyncExternalStore(subscribeSellDeposits, () => sellDepositPending(walletId));
  // Swap left while a deposit is being sent opens on the swap list when shown again, never on the
  // Review that sent it (App.tsx keeps the page while it is hidden).
  useLayoutEffect(() => () => {
    if (sellDepositPending(walletId)) setMode({ kind: "portal" });
  }, [walletId]);
  // The list re-reads when a deposit settles: its page may have gone meanwhile.
  useEffect(() => {
    void client.invalidateQueries({ queryKey: keys.dexOrders(walletId) });
  }, [client, walletId, unsettled]);
  const [sellAssetId, setSellAssetId] = useState("BTC.BTC");
  const [sellAmount, setSellAmount] = useState("");
  const [sellAddress, setSellAddress] = useState("");
  const [prefillBanner, setPrefillBanner] = useState<DexPrefill | null>(null);
  // Each hand-off from Pay starts Sell over: a kept Review must not pay the quote it pinned before.
  const [handoffs, setHandoffs] = useState(0);

  /** `null`: the default, chosen once the assets are read, then kept. */
  const [chosenBuyAsset, setBuyAssetId] = useState<string | null>(null);
  const [buyAmount, setBuyAmount] = useState("");
  const [buyRefund, setBuyRefund] = useState("");
  const [buyActiveOrderId, setBuyActiveOrderId] = useState<string | null>(null);

  // Until the user agrees, nothing is read from the swap services: starting a swap asks, and a saved
  // swap's status is read again only when Refresh asks.
  const agreed = useServiceAgreed("swap");
  const catalog = useDexAssets(walletId);

  const ordersQuery = useQuery({
    queryKey: keys.dexOrders(walletId),
    queryFn: () => b.dexOrders(walletId),
    staleTime: 15_000,
    retry: false,
  });

  const assets = catalog.data?.assets ?? [];
  const nearError = catalog.data?.nearError ?? null;
  const defaultBuy = useMemo(() => defaultBuyAsset(assets)?.id ?? null, [assets]);
  const buyAssetId = chosenBuyAsset ?? defaultBuy ?? "BTC.BTC";
  useEffect(() => {
    if (mode.kind === "buy" && chosenBuyAsset === null && defaultBuy !== null) setBuyAssetId(defaultBuy);
  }, [mode.kind, chosenBuyAsset, defaultBuy]);
  const buyableCount = useMemo(() => assets.filter((a) => a.supportsBuy).length, [assets]);
  const orders = ordersQuery.data ?? [];
  const keyless = useKeyless(walletId);
  const sealed = keyless && (ordersQuery.isError || orders.length > 0);

  useEffect(() => {
    if (!dexPrefill) return;
    if (catalog.isLoading) return;
    // A deposit that may have gone is read first: a handoff while one is unread is dropped, not
    // kept for later (or for another wallet).
    if (depositPending || unsettled || mode.kind === "sent") {
      ui.set({ dexPrefill: null });
      showToast(t("dex.sell.handoffDropped"));
      return;
    }
    const matched = resolveCatalogAsset(assets, dexPrefill.assetId, dexPrefill);
    setSellAssetId(matched?.id ?? dexPrefill.assetId);
    setSellAmount(dexPrefill.externalAmount ?? duffsToDashString(dexPrefill.dashDuffs));
    setSellAddress(dexPrefill.address);
    setPrefillBanner(dexPrefill);
    setHandoffs((n) => n + 1);
    setMode({ kind: "sell", step: matched && !matched.halted && matched.supportsSell ? "review" : "amount" });
    ui.set({ dexPrefill: null });
  }, [dexPrefill, catalog.isLoading, assets, mode.kind, depositPending, unsettled, t]);

  // Open a specific swap order directly when deep-linked from Transaction details.
  useEffect(() => {
    if (!dexOrderId) return;
    setMode({ kind: "order", orderId: dexOrderId });
    ui.set({ dexOrderId: null });
  }, [dexOrderId]);

  // Live 5-second status polling for the currently watched active swap order,
  // plus 30-second background polling for any other active swap orders while on Swap.
  // Also keep polling recent Buy orders completed heuristically (no provider outboundTxHash yet)
  // so NEAR's authoritative payout hash or refund status reconciles automatically.
  const needsProviderPoll = useCallback(
    (o: DexOrder) =>
      ACTIVE_STATUSES.has(o.status) ||
      (o.direction === "buy" &&
        o.provider === "near" &&
        o.status === "completed" &&
        !o.outboundTxHash &&
        Math.floor(Date.now() / 1000) - o.createdAt < 86_400),
    [],
  );

  const watchedActiveOrderId = useMemo(() => {
    if (mode.kind === "order") {
      const o = orders.find((x) => x.id === mode.orderId);
      return o && needsProviderPoll(o) ? o.id : null;
    }
    if (mode.kind === "buy" && mode.step === "deposit" && buyActiveOrderId) {
      const o = orders.find((x) => x.id === buyActiveOrderId);
      return o && needsProviderPoll(o) ? o.id : null;
    }
    return null;
  }, [mode, orders, buyActiveOrderId, needsProviderPoll]);

  const inFlightOrders = useRef(new Set<string>());
  const [refreshOks, setRefreshOks] = useState<Record<string, number>>({});
  const refreshSingleOrder = useCallback(
    async (orderId: string) => {
      if (!serviceAgreed("swap") || inFlightOrders.current.has(orderId)) return;
      inFlightOrders.current.add(orderId);
      try {
        await b.dexRefreshOrder(walletId, orderId);
        setRefreshOks((prev) => ({ ...prev, [orderId]: (prev[orderId] ?? 0) + 1 }));
        await client.invalidateQueries({ queryKey: keys.dexOrders(walletId) });
      } finally {
        inFlightOrders.current.delete(orderId);
      }
    },
    [b, client, walletId],
  );

  const refreshWatchedRef = useRef<() => Promise<void>>(async () => {});
  refreshWatchedRef.current = async () => {
    if (!watchedActiveOrderId) return;
    try {
      await refreshSingleOrder(watchedActiveOrderId);
    } catch {
      // Next tick retries quietly; user can also click Refresh status.
    }
  };

  useEffect(() => {
    if (!watchedActiveOrderId) return;
    const id = window.setInterval(() => {
      void refreshWatchedRef.current();
    }, ACTIVE_ORDER_POLL_MS);
    return () => window.clearInterval(id);
  }, [watchedActiveOrderId]);

  const otherActiveIds = useMemo(
    () => orders.filter((o) => needsProviderPoll(o) && o.id !== watchedActiveOrderId).map((o) => o.id),
    [orders, watchedActiveOrderId, needsProviderPoll],
  );
  const otherActiveIdsKey = otherActiveIds.join(",");
  const bgInFlight = useRef(false);
  const refreshActiveOrders = useCallback(async () => {
    if (otherActiveIds.length === 0 || bgInFlight.current) return;
    bgInFlight.current = true;
    try {
      await Promise.allSettled(otherActiveIds.map((id) => refreshSingleOrder(id)));
    } finally {
      bgInFlight.current = false;
    }
  }, [otherActiveIds, refreshSingleOrder]);
  const refreshActiveRef = useRef(refreshActiveOrders);
  refreshActiveRef.current = refreshActiveOrders;

  useEffect(() => {
    if (!otherActiveIdsKey) return;
    const id = window.setInterval(() => {
      void refreshActiveRef.current();
    }, POLL_INTERVAL_MS);
    return () => window.clearInterval(id);
  }, [otherActiveIdsKey]);

  if (mode.kind === "order") {
    const order = orders.find((o) => o.id === mode.orderId);
    const asset = order ? resolveCatalogAsset(assets, order.assetId, order) : null;
    return (
      <OrderDetailView
        key={mode.orderId}
        walletId={walletId}
        order={order ?? null}
        amountMask={amountMask}
        loading={ordersQuery.isFetching}
        asset={asset}
        onRefreshOrder={agreed ? refreshSingleOrder : async (id) => ask(() => void refreshSingleOrder(id).catch(() => undefined))}
        refreshOk={refreshOks[mode.orderId] ?? 0}
        onBack={() => setMode({ kind: "portal" })}
      />
    );
  }

  if (mode.kind === "sell") {
    return (
      <SellFlow
        key={handoffs}
        wallet={wallet}
        network={network}
        preview={preview}
        assets={assets}
        catalogPending={catalog.isLoading}
        nearError={nearError}
        onRetryCatalog={() => void catalog.refetch()}
        step={mode.step}
        setStep={(step) => setMode({ kind: "sell", step })}
        assetId={sellAssetId}
        setAssetId={setSellAssetId}
        amountText={sellAmount}
        setAmountText={setSellAmount}
        destAddress={sellAddress}
        setDestAddress={setSellAddress}
        prefillBanner={prefillBanner}
        onBackToPortal={() => {
          setPrefillBanner(null);
          setMode({ kind: "portal" });
        }}
        onLeave={(next) => {
          setPrefillBanner(null);
          void client.invalidateQueries({ queryKey: keys.dexOrders(walletId) });
          setMode(next);
        }}
      />
    );
  }

  if (mode.kind === "sent") {
    return (
      <SentUnknownView
        txid={mode.txid}
        onBack={() => {
          acknowledgeSell(walletId, mode.txid);
          setMode({ kind: "portal" });
        }}
      />
    );
  }

  // The portal is the way into every new swap: an unread deposit that may have gone stands in its place.
  if (mode.kind === "portal" && unsettled) {
    return (
      <SentUnknownView
        key={unsettled.txid}
        txid={unsettled.txid}
        inFlight={unsettled.inFlight}
        onBack={() => acknowledgeSell(walletId, unsettled.txid)}
      />
    );
  }

  if (mode.kind === "buy") {
    const activeOrder = buyActiveOrderId ? orders.find((o) => o.id === buyActiveOrderId) ?? null : null;
    return (
      <BuyFlow
        walletId={walletId}
        amountMask={amountMask}
        preview={preview}
        assets={assets}
        catalogPending={catalog.isLoading}
        onRetryCatalog={() => void catalog.refetch()}
        step={mode.step}
        setStep={(step) => setMode({ kind: "buy", step })}
        assetId={buyAssetId}
        setAssetId={setBuyAssetId}
        amountText={buyAmount}
        setAmountText={setBuyAmount}
        refundAddress={buyRefund}
        setRefundAddress={setBuyRefund}
        activeOrder={activeOrder}
        onOrderCreated={(orderId) => {
          setBuyActiveOrderId(orderId);
          void client.invalidateQueries({ queryKey: keys.dexOrders(walletId) });
          setMode({ kind: "buy", step: "deposit" });
        }}
        onRefreshOrder={refreshSingleOrder}
        refreshOk={buyActiveOrderId ? refreshOks[buyActiveOrderId] ?? 0 : 0}
        onBackToPortal={() => {
          setBuyActiveOrderId(null);
          setMode({ kind: "portal" });
        }}
      />
    );
  }

  // Portal view
  const startBuy = () => {
    setBuyAssetId(null);
    setBuyAmount("");
    setBuyRefund("");
    setBuyActiveOrderId(null);
    setMode({ kind: "buy", step: "amount" });
  };
  const startSell = () => {
    setPrefillBanner(null);
    setSellAmount("");
    setSellAddress("");
    setMode({ kind: "sell", step: "amount" });
  };

  return (
    <div className="dex-stack" data-testid="dex-portal">
      {agreed && catalog.isPending && <LoadingState testId="dex-loading" text={t("dex.portal.loading")} />}

      {catalog.isError && (
        <section className="card-l1 dex-panel">
          <p className="form-problem" role="alert">{errorMessage(catalog.error, t("dex.sell.quoteError"))}</p>
          <div className="dex-actions-end">
            <DashButton variant="tintedBlue" onClick={() => void catalog.refetch()}>{t("dex.portal.retry")}</DashButton>
          </div>
        </section>
      )}

      {nearError && (
        <div className="dex-banner dex-banner-warn" role="alert" data-testid="dex-near-warning">
          <span>{t("dex.portal.nearUnavailable")}</span>
          <DashButton variant="tintedBlue" size="small" disabled={catalog.isFetching} onClick={() => void catalog.refetch()}>
            {t("dex.portal.retry")}
          </DashButton>
        </div>
      )}

      {compact ? (
        // A phone: the two ways as two rows of one group, no title repeating its button.
        <ul className="ph-group dex-portal-rows" role="list" data-testid="dex-portal-rows">
          <li>
            <ActionOnPhone variant="tintedBlue" icon="buyDash" tone="blue" data-testid="dex-start-buy" disabled={keyless || (agreed && buyableCount === 0)} onClick={() => ask(startBuy)}>
              {t("dex.portal.buyAction")}
            </ActionOnPhone>
          </li>
          <li>
            <ActionOnPhone variant="tintedBlue" icon="send" tone="blue" data-testid="dex-start-sell" disabled={depositPending || (agreed && assets.length === 0)} value={depositPending ? t("pay.confirm.sending") : undefined} onClick={() => ask(startSell)}>
              {t("dex.portal.sellAction")}
            </ActionOnPhone>
          </li>
        </ul>
      ) : (
        <div className="dex-portal-grid">
          <section className="card-l1 dex-portal-card" data-testid="dex-buy-card">
            <div className="dex-portal-copy">
              <h2>{t("dex.portal.buyTitle")}</h2>
            </div>
            <DashButton variant="filledBlue" fill data-testid="dex-start-buy" disabled={keyless || (agreed && buyableCount === 0)} onClick={() => ask(startBuy)}>
              {t("dex.portal.buyAction")}
            </DashButton>
          </section>

          <section className="card-l1 dex-portal-card" data-testid="dex-sell-card">
            <div className="dex-portal-copy">
              <h2>{t("dex.portal.sellTitle")}</h2>
            </div>
            <DashButton
              variant="tintedBlue"
              fill
              data-testid="dex-start-sell"
              disabled={depositPending || (agreed && assets.length === 0)}
              why={depositPending ? t("pay.confirm.sending") : undefined}
              onClick={() => ask(startSell)}
            >
              {t("dex.portal.sellAction")}
            </DashButton>
          </section>
        </div>
      )}

      {/* The wallet's keys sealed them: the read fails only where there are some, and those read before it lost them
          can't be opened. A swap to Dash is saved under those keys too: Buy waits for them. */}
      {keyless && (
        <p className="field-hint" role="status" data-testid="dex-orders-sealed">
          {t(sealed ? "dex.portal.keysFirst" : "home.keysFirst")}
        </p>
      )}
      {/* Nothing until there is a swap: the list is the page's last block, so it moves nothing. */}
      {orders.length > 0 && !sealed && (
        <section className="card-l1 dex-panel" data-testid="dex-orders">
          <div className="dex-panel-head">
            <h2>{t("dex.portal.activeSwaps")}</h2>
            <DashButton variant="tintedGray" size="small" onClick={() => ask(() => void refreshActiveOrders())}>
              {t("dex.portal.refreshAll")}
            </DashButton>
          </div>
          <ul className="dex-orders-list">
            {orders.map((order) => (
              <li key={order.id}>
                <button
                  type="button"
                  className="dex-order-row"
                  data-testid={`dex-order-${order.id}`}
                  onClick={() => setMode({ kind: "order", orderId: order.id })}
                >
                  <AssetIcon symbol={order.symbol} chain={order.chain} size={36} />
                  <span className="dex-order-main">
                    <span className="dex-order-title">
                      <SwapAmounts order={orderShown(order, amountMask)} />
                    </span>
                    <span className="dex-order-sub">
                      {sellUnconfirmed(order) ? t("dex.sent.unknownTitle") : `${order.provider === "near" ? t("dex.route.near") : t("dex.route.maya")} · ${order.chain}`}
                    </span>
                  </span>
                  {order.direction === "buy" ? (
                    <OrderStatusPill status={buyDepositStatus(order.status, order.expiresAt, Math.floor(Date.now() / 1000))} />
                  ) : order.status !== "awaitingDeposit" && <OrderStatusPill status={order.status} />}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** The coin as one row. In a window it opens the list under itself and a pick collapses it to the coin and moves on
 * to the amount (`next`); a phone opens the list in a sheet. */
function AssetPicker({
  label,
  assets,
  selectedId,
  onSelect,
  next,
  buyOnly = false,
}: {
  label: string;
  assets: DexAsset[];
  selectedId: string;
  onSelect: (id: string) => void;
  next: RefObject<HTMLInputElement | null>;
  buyOnly?: boolean;
}) {
  const t = useT();
  const compact = useCompact();
  const labelId = useId();
  const valueId = useId();
  const root = useRef<HTMLDivElement>(null);
  const row = useRef<HTMLButtonElement>(null);
  const picked = useRef(false);
  const wasOpen = useRef(false);
  const [open, setOpen] = useState(false);
  const eligible = useMemo(() => assets.filter((a) => !buyOnly || a.supportsBuy), [assets, buyOnly]);
  const selected = useMemo(() => eligible.find((a) => sameAssetId(a.id, selectedId)) ?? null, [eligible, selectedId]);
  useDismiss(open, setOpen, root, row);
  useLayoutEffect(() => {
    if (wasOpen.current && !open) {
      if (picked.current && next.current) next.current.focus();
      else if (focusIsLost()) row.current?.focus();
    }
    wasOpen.current = open;
    picked.current = false;
  }, [open, next]);

  if (compact) {
    return (
      <div className="dex-picker-wrap">
        <FoldOnPhone
          title={label}
          testId="dex-asset-fold"
          value={
            selected && (
              <span className="dex-fold-asset">
                <AssetIcon symbol={selected.symbol} chain={selected.chain} size={24} showNetwork={false} />
                <span>{selected.symbol} · {selected.chainName}</span>
              </span>
            )
          }
        >
          {(close) => (
            <AssetList
              label={label}
              assets={eligible}
              selectedId={selectedId}
              buyOnly={buyOnly}
              onPick={(id) => {
                onSelect(id);
                close();
              }}
            />
          )}
        </FoldOnPhone>
      </div>
    );
  }

  return (
    <div className="dex-picker-wrap" ref={root}>
      <span id={labelId} className="dex-field-label">{label}</span>
      <div className="dex-picker-entry">
        {open ? (
          <AssetList
            dropdown
            label={label}
            assets={eligible}
            selectedId={selectedId}
            buyOnly={buyOnly}
            onPick={(id) => {
              picked.current = true;
              onSelect(id);
              setOpen(false);
            }}
          />
        ) : (
          <button
            ref={row}
            type="button"
            className={`dex-asset-select${selected ? " is-picked" : ""}`}
            data-testid="dex-asset-fold"
            aria-haspopup="listbox"
            aria-expanded={false}
            aria-labelledby={`${labelId} ${valueId}`}
            disabled={eligible.length === 0}
            onClick={() => setOpen(true)}
          >
            {selected ? (
              <span id={valueId} className="dex-asset-select-value" data-testid="dex-selected-asset">
                <AssetIcon symbol={selected.symbol} chain={selected.chain} size={24} />
                <span className="dex-asset-sym">{selected.symbol}</span>
                <span className="dex-asset-chain">{selected.chainName}</span>
                {!isCanonicalAsset(selected) && <UnverifiedTag />}
                {selected.halted && <span className="dex-route-tag is-halted">{t("dex.route.halted")}</span>}
              </span>
            ) : (
              <span id={valueId} className="dex-asset-select-value is-placeholder">{t("dex.picker.choose")}</span>
            )}
            <VectorIcon name="chevronDown" size={20} />
          </button>
        )}
      </div>
    </div>
  );
}

/** The search field and the coins it finds: in a phone's sheet as they are, `dropdown` as a field with its list
 * floating under it, moved through with the arrow keys. */
export function AssetList({
  label,
  assets,
  selectedId,
  onPick,
  buyOnly = false,
  dropdown = false,
}: {
  label: string;
  assets: DexAsset[];
  selectedId: string;
  onPick: (id: string) => void;
  buyOnly?: boolean;
  dropdown?: boolean;
}) {
  const t = useT();
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const [search, setSearch] = useState("");
  const [showAll, setShowAll] = useState(false);
  const [active, setActive] = useState<string | null>(null);
  const { rows, hidden } = useMemo(() => pickerRows(assets, { search, showAll, selectedId }), [assets, search, showAll, selectedId]);
  const optionId = (assetId: string) => `${id}-option-${assetId}`;
  const activeRow = rows.find((a) => a.id === active && !a.halted);
  useLayoutEffect(() => {
    if (dropdown) field.current?.focus();
  }, [dropdown]);

  const onKey = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    const open = rows.filter((a) => !a.halted);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (open.length === 0) return;
      const at = activeRow ? open.indexOf(activeRow) : -1;
      const to = e.key === "ArrowDown" ? Math.min(at + 1, open.length - 1) : at < 0 ? open.length - 1 : Math.max(at - 1, 0);
      setActive(open[to].id);
      document.getElementById(optionId(open[to].id))?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      const pick = activeRow ?? (open.length === 1 && isCanonicalAsset(open[0]) ? open[0] : null);
      if (pick) onPick(pick.id);
    }
  };

  const searchInput = (
    <input
      ref={field}
      type="search"
      aria-label={t("dex.sell.searchAssets")}
      placeholder={t("dex.sell.searchAssets")}
      value={search}
      onChange={(e) => {
        setSearch(e.target.value);
        setActive(null);
      }}
      {...(dropdown && {
        role: "combobox",
        autoComplete: "off",
        spellCheck: false,
        "aria-autocomplete": "list",
        "aria-expanded": rows.length > 0,
        "aria-controls": rows.length > 0 ? `${id}-options` : undefined,
        "aria-activedescendant": activeRow ? optionId(activeRow.id) : undefined,
        onKeyDown: onKey,
      })}
    />
  );
  const list = (
    <>
      {rows.length === 0 ? (
        <p role="status" className="field-hint dex-asset-none">{t("dex.sell.noAssets")}</p>
      ) : (
        <ul id={`${id}-options`} className="dex-asset-list" role="listbox" aria-label={label}>
          {rows.map((a) => {
            const isSelected = sameAssetId(a.id, selectedId);
            const canonical = isCanonicalAsset(a);
            const contract = canonical ? null : assetContract(a.id);
            return (
              <li key={a.id}>
                <button
                  type="button"
                  role="option"
                  id={optionId(a.id)}
                  tabIndex={dropdown ? -1 : undefined}
                  aria-selected={isSelected}
                  disabled={a.halted}
                  className={`dex-asset-btn${isSelected ? " is-selected" : ""}${activeRow === a ? " is-active" : ""}`}
                  data-testid={`dex-asset-${a.id}`}
                  data-canonical={canonical}
                  onClick={() => onPick(a.id)}
                >
                  <AssetIcon symbol={a.symbol} chain={a.chain} size={36} />
                  <span className="dex-asset-meta">
                    <span className="dex-asset-sym-row">
                      <span className="dex-asset-sym">{a.symbol}</span>
                      <span className="dex-asset-chain">{a.chainName}</span>
                      {!canonical && <UnverifiedTag />}
                    </span>
                    {contract && <span className="dex-asset-contract dex-mono">{shortContract(contract)}</span>}
                  </span>
                  <span className="dex-asset-right">
                    <span>{fmtUsd(a.priceUsd)}</span>
                    {a.halted && <span className="dex-route-tag is-halted">{t("dex.route.halted")}</span>}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {(hidden > 0 || showAll || buyOnly) && (
        <div className="dex-picker-foot">
          {(hidden > 0 || showAll) && (
            <DashButton variant="tintedBlue" size="small" data-testid="dex-picker-show-all" aria-pressed={showAll} onClick={() => setShowAll((v) => !v)}>
              {showAll ? t("dex.picker.hideUnpriced") : t("dex.picker.showUnpriced", { count: hidden })}
            </DashButton>
          )}
          {buyOnly && <p className="field-hint">{t("dex.buy.mayaExcludedNote")}</p>}
        </div>
      )}
    </>
  );

  if (dropdown) {
    return (
      <>
        <label className="dex-asset-search">
          <Icon id="searchMagnifyingGlass" size={16} className="search-icon" />
          {searchInput}
        </label>
        {/* A press on a coin or the foot keeps focus in the field. */}
        <div className="dex-asset-popover" data-testid="dex-asset-popover" onMouseDown={(e) => e.preventDefault()}>{list}</div>
      </>
    );
  }
  return (
    <>
      <label className="search-field">
        <Icon id="searchMagnifyingGlass" size={16} className="search-icon" />
        {searchInput}
      </label>
      {list}
    </>
  );
}

function nextStepText(t: Translate, assets: DexAsset[], asset: DexAsset | null, amount: string): string | null {
  if (!asset) return assets.length > 0 ? t("dex.picker.choose") : null;
  return amount.trim() ? null : t("dex.amount.enter");
}

function UnverifiedTag() {
  const t = useT();
  return (
    <span className="dex-route-tag is-unverified" data-testid="dex-asset-unverified" title={t("dex.picker.unverifiedHint")}>
      {t("dex.picker.unverified")}
    </span>
  );
}

/** On the steps that commit funds: names a non-canonical token's full contract. */
function UnverifiedNotice({ asset }: { asset: Pick<DexAsset, "id" | "chain" | "symbol"> }) {
  const t = useT();
  if (isCanonicalAsset(asset)) return null;
  return (
    <div className="dex-banner dex-banner-warn" role="note" data-testid="dex-unverified-notice">
      <span>
        <UnverifiedTag /> {t("dex.picker.unverifiedContract", { contract: assetContract(asset.id) ?? asset.id })}
      </span>
    </div>
  );
}

/** On the steps that name the destination, for a chain whose exchanges need a tag or memo. */
function NoMemoNotice({ chain, id, suppressed }: { chain: string; id?: string; suppressed?: boolean }) {
  const t = useT();
  if (!chainUsesMemo(chain)) return null;
  return <div id={id} style={suppressed ? { visibility: "hidden" } : undefined} className="dex-banner dex-banner-warn" role="note" data-testid="dex-no-memo">{t("dex.address.noMemo")}</div>;
}

/** What a Sell sends and what arrives, in the user's currency at the wallet's own DASH price. */
function useSwapValue(quote: DexQuote | null) {
  const { locale } = useBackend();
  const usd = useMarketPrice("USD");
  const chosen = useRates().data?.settings.currency ?? "USD";
  const own = useMarketPrice(chosen);
  const sent = quote && dashStringToDuffs(quote.fromAmount);
  const received = quote && worthInDuffs(quote.expectedToAmount, quote.assetPriceUsd, usd);
  if (!usd || !sent || !received) return null;
  const [price, currency] = own ? [own, chosen] : [usd, "USD"];
  const text = (duffs: number) => formatMinor(duffsToMinor(duffs, price, currency) ?? 0n, currency, locale);
  return { sent: text(sent), received: text(received), percent: percentLess(sent, received), over: overpays(BigInt(sent), BigInt(received)) };
}

function shortContract(contract: string): string {
  return contract.length > 14 ? `${contract.slice(0, 8)}…${contract.slice(-4)}` : contract;
}

export function SellFlow({
  wallet,
  network,
  assets,
  catalogPending,
  nearError,
  onRetryCatalog,
  step,
  setStep,
  assetId,
  setAssetId,
  amountText,
  setAmountText,
  destAddress,
  setDestAddress,
  prefillBanner,
  onBackToPortal,
  onLeave,
  preview = false,
}: {
  wallet: WalletSummary;
  network: NetworkInfo;
  /** Swaps don't run on this network: Review shows a dry quote and cannot send. */
  preview?: boolean;
  assets: DexAsset[];
  catalogPending: boolean;
  nearError: string | null;
  onRetryCatalog: () => void;
  step: "amount" | "destination" | "review";
  setStep: (s: "amount" | "destination" | "review") => void;
  assetId: string;
  setAssetId: (id: string) => void;
  amountText: string;
  setAmountText: (v: string) => void;
  destAddress: string;
  setDestAddress: (v: string) => void;
  prefillBanner: DexPrefill | null;
  onBackToPortal: () => void;
  /** The deposit was sent, or may have been: the flow leaves Review for `mode`. */
  onLeave: (mode: SellMode) => void;
}) {
  const t = useT();
  const b = useBackend();
  const shown = useDisplay(network);
  const dash = display({ unit: "dash", decimalDigits: 8 }, network);
  const { walletId } = wallet;
  const locked = useLockStatus().data?.state === "locked";
  const client = useQueryClient();
  const spendable = usePlainSpendable(walletId).data;
  const [choice, setChoice] = useState<FundsChoice>(prefillBanner?.funds ?? "auto");
  // Send's, while CoinJoin holds the Dash wallet to a budget: the two balances never pay together.
  const joined = prefillBanner?.maxBudget == null;
  const funds = usePayFunds(walletId, choice, spendable, !wallet.watchOnly, joined);
  const pending = usePaymentPending(walletId).confirming;
  const coreHeld = useCoreHeld(walletId);
  const [unit, setUnit] = useState<ExternalUnit>(prefillBanner?.externalAmount ? "asset" : "dash");
  const exactOutput = unit === "asset";
  const switcher = useDenominationSwitch();
  const { setFromMax, mask } = useMaxOrigin(dash, prefillBanner?.fromMax ?? prefillBanner?.max);
  const [maxInput, setMaxInput] = useState(prefillBanner?.max ? { text: amountText, budget: prefillBanner.maxBudget ?? null } : null);

  const asset = useMemo(() => resolveCatalogAsset(assets, assetId), [assets, assetId]);
  const discreet = useUi((state) => state.discreet);
  const balanceFormat = discreet ? shown.masked : shown.withUnit;
  const [fiatInput, setFiatInput] = useState({ text: null as string | null, currency: "USD" });
  // A field in fiat keeps its currency, with or without a price: never another unit under what is typed there.
  const pricing = buildExternalPricing({ fiat: useFiat(), catalog: useDexAssets(walletId).data, asset, assetSymbol: asset?.symbol ?? "", discreet, held: unit === "fiat" ? fiatInput.currency : null });
  const { fiatPrice } = pricing;
  const shownPricing = useShownPricing(pricing);
  // A DASH amount only shown in it needs no price. Past the amount's step it is the DASH it was converted to there.
  const unpriced = step === "amount" && unit === "fiat" && !fiatPrice && (fiatInput.text !== null || dashStringToDuffs(amountText) === null);
  const typedFiat = step === "amount" && unit === "fiat" && fiatPrice && fiatInput.text !== null
    ? fiatAmountToDuffs(fiatInput.text, fiatPrice, fiatInput.currency) : null;
  const converted = typedFiat === null ? (unpriced && fiatInput.text !== null ? "" : null) : typedFiat.kind === "ok" ? duffsToDashString(typedFiat.duffs) : "";
  useLayoutEffect(() => {
    if (converted !== null && converted !== amountText) setAmountText(converted);
  }, [converted, amountText, setAmountText]);
  const assetReady = !!asset?.nearAssetId && !asset.halted;
  // Typed and parsed in DASH to the duff (`dash`); the captions under the field in the short form.
  const decimalDigits = useUi((s) => s.prefs.decimalDigits);
  const caption = useMemo(() => display({ unit: "dash", decimalDigits }, network), [decimalDigits, network]);
  const units = useExternalUnits({ unit, shown: dash, caption, pricing, assetReady, available: funds.available, pending, held: funds.choice === "shielded" ? 0 : (coreHeld ?? 0), discreet, catalogPending, isMainnet: true });
  /** A balance as From shows it: nothing while balances are hidden. */
  const held = (balance: number) => (discreet ? null : shown.briefWithUnit(balance));
  const duffs = exactOutput ? null : dashStringToDuffs(amountText);
  const debouncedAmount = useDebounced(amountText.trim(), 350);
  const isMaxInput = !exactOutput && maxInput?.text === amountText;
  const fiatText = fiatInput.text ?? (unit !== "fiat" || duffs === null ? "" : duffsToUnitInput(duffs, "fiat", dash, shownPricing, isMaxInput ? "floor" : "round"));
  if (unit === "fiat" && fiatPrice && duffs !== null && fiatInput.text === null && !fiatText) setUnit("dash");
  const amountForQuote = isMaxInput ? amountText : debouncedAmount;
  const addrError = asset ? validateDexAddress(asset.chain, destAddress) : null;
  const destination = destAddress.trim();

  const fiatError = unpriced ? t("pay.external.priceUnavailable", { unit: fiatInput.currency })
    : typedFiat?.kind === "invalid" ? ENTRY_TEXT.invalid(fiatInput.currency)
    : typedFiat?.kind === "tooSmall" ? t("pay.external.amountTooSmall")
    : typedFiat?.kind === "tooLarge" ? ENTRY_TEXT.tooLarge
    : typedFiat?.kind === "zero" ? t("dex.amount.notPositive") : null;
  const amountFormatProblem = unit === "fiat" ? fiatError
    : exactOutput && !assetReady ? t("dex.sell.inputOnly")
    : exactOutput && asset ? amountProblemText(t, amountText, asset.symbol, asset.decimals)
    : amountProblemText(t, amountText, "DASH", 8);
  const balanceProblem = (deposit: number | null) =>
    deposit !== null && funds.short(deposit) ? fundsRefusal(funds, deposit, pending, balanceFormat).text ?? t("dex.sell.exceedsBalance") : null;
  const shortfall = balanceProblem(duffs);

  const normalizedDebouncedSell = normalizeDecimalInput(amountForQuote);
  const normalizedSellAmount = useMemo(() => normalizeDecimalInput(amountText), [amountText]);
  const validAmount = !!asset && !asset.halted && (exactOutput || duffs !== null) && normalizedSellAmount !== null && amountFormatProblem === null;
  const [refusedDestination, setRefusedDestination] = useState<ReturnType<typeof addressRefusal>>(null);
  const refusal = refusedDestination?.address === destination ? refusedDestination : null;
  const destinationError = addrError ?? (refusal && errorMessage(refusal.error, t("dex.sell.quoteError")));
  const dryAddress = dryDexAddress(destination, addrError, refusedDestination?.address ?? null);
  const destinationNeeded = !!asset && !asset.exampleAddress && !dryAddress;
  const dryAmount = validAmount && !destinationNeeded && normalizedDebouncedSell === normalizedSellAmount ? normalizedSellAmount : null;

  const dryQuote = useSellEstimate(walletId, asset?.id, step === "amount" ? dryAmount : null, dryAddress, exactOutput);
  useEffect(() => {
    if (!dryAddress || !dryQuote.isError) return;
    const refused = addressRefusal(dryQuote.error, "destination", dryAddress);
    if (refused) setRefusedDestination(refused);
  }, [dryAddress, dryQuote.error, dryQuote.isError]);
  const dryQuoting = validAmount && !destinationNeeded && (dryAmount === null || dryQuote.isFetching);
  const dryEstimate = destinationNeeded || dryQuote.isFetching || dryQuote.isError ? undefined : dryQuote.data;
  const estimatedDuffs = exactOutput ? dashStringToDuffs(dryEstimate?.fromAmount ?? "") : duffs;
  const amountProblem = amountFormatProblem ?? (!exactOutput && amountText.trim() && duffs === null
    ? t("dex.sell.exceedsBalance") : balanceProblem(estimatedDuffs));

  // Only opening Review or pressing Refresh asks for a live quote.
  const sellVisitId = useId();
  const nextStepId = useId();
  const amountInput = useRef<HTMLInputElement>(null);
  const entered = unit === "fiat" ? fiatText : amountText;
  const inputOnly = asset && !asset.nearAssetId ? t("dex.sell.inputOnly") : null;
  const nextStep = inputOnly && !entered.trim() ? inputOnly : nextStepText(t, assets, asset, entered);
  const noMemoId = useId();
  const tagError = addrError === t("dex.address.noMemo");
  const [quoteNonce, setQuoteNonce] = useState(0);
  const reviewIdentity = `${sellVisitId}:${quoteNonce}`;
  const [reviewed, setReviewed] = useState<ReviewedSell | null>(null);
  const [sent, setSent] = useState<string | null>(null);
  const sentRef = useRef<string | null>(null);
  const goStep = (next: "amount" | "destination" | "review") => {
    setReviewed(null);
    if (next === "review") setQuoteNonce((n) => n + 1);
    setStep(next);
  };
  const liveQuote = useQuery({
    queryKey: ["dex", walletId, "sell-live", asset?.id, normalizedSellAmount, destination, exactOutput, reviewIdentity],
    queryFn: () => isMaxInput && shortfall === null
      ? quoteSellMax(b, walletId, asset!, destination, duffs, maxInput.budget, funds.maxFrom)
      : b.dexQuote(walletId, {
        direction: "sell",
        assetId: asset!.id,
        amount: normalizedSellAmount!,
        exactOutput,
        address: destination,
        dry: false,
      }),
    enabled: step === "review" && validAmount && addrError === null && !wallet.watchOnly,
    retry: false,
    staleTime: "static",
    gcTime: 0,
  });
  useEffect(() => {
    if (step !== "review") return;
    if (liveQuote.isSuccess && liveQuote.data) setRefusedDestination(null);
    if (liveQuote.isError) {
      const refused = addressRefusal(liveQuote.error, "destination", destination);
      if (refused) setRefusedDestination(refused);
    }
  }, [step, destination, liveQuote.error, liveQuote.isError, liveQuote.data, liveQuote.isSuccess]);

  const pinned = useMemo(
    () => (step === "review" ? pinReviewed(reviewed, liveQuote.data, asset, destination) : null),
    [step, reviewed, liveQuote.data, asset, destination],
  );
  useEffect(() => {
    if (pinned && pinned !== reviewed) setReviewed(pinned);
  }, [pinned, reviewed]);
  const quote: DexQuote | null = preview ? (liveQuote.data ?? null) : (pinned?.quote ?? null);
  const value = useSwapValue(quote);
  const requested = prefillBanner?.externalAmount && resolveCatalogAsset(assets, prefillBanner.assetId, prefillBanner) === asset
    ? prefillBanner.externalAmount : null;

  const onDepositSent = useCallback((txid: string) => {
    sentRef.current = txid;
    setSent(txid);
  }, []);
  const draft = useChosenFunds(walletId, useDexSellDraft(walletId, locked, pinned, onDepositSent), network, pinned?.expiresAt ?? 0, t("dex.sell.fundedMoved"), funds.choice, joined);
  const quoteIsLive = useQuoteLive(quote?.expiresAt);

  const sheets = usePaySheets(`dexSell:${walletId}:${pinned ? sellKey(pinned) : "none"}:${reviewIdentity}`, walletId, draft, () => {
    // Wait for ResultSheet dismissal (`onDone`) or the direct move to the order before leaving SellFlow.
  }, null, "visit");
  const { phase } = sheets;
  const closePayment = () => {
    if (sheets.cancel()) draft.dismissPayment();
  };
  const confirmBtn = useRef<HTMLButtonElement>(null);

  // Go straight from a sent deposit to its order, without an intermediate "Sent" sheet to close.
  useLayoutEffect(() => {
    if (phase.kind === "result" && phase.outcome.kind === "sent" && sent) {
      sheets.done(false);
      onLeave(sentOrder(sent));
    }
  }, [phase, sheets, sent, onLeave]);

  const spec = useMemo(() => (pinned && !wallet.watchOnly ? sellSpec(pinned) : null), [pinned, wallet.watchOnly]);

  const { estimate, general, ready } = useEstimate(
    walletId,
    draft,
    spec,
    DEFAULT_ADVANCED,
    locked || sheets.held || !pinned || sent !== null,
    shown,
    `dex:${reviewIdentity}:${funds.choice}:${funds.comes}:${pinned ? sellKey(pinned) : ""}`,
  );

  const reviewShortfall = exactOutput ? balanceProblem(pinned?.amountDuffs ?? null) : shortfall;
  const txProblem = general ?? (estimate.isError ? failureText(estimate.error, shown.chain, shown.amountUnit) : ready ? null : reviewShortfall);
  const noMax = funds.waiting && funds.choice !== "core" ? t("errors.stillSyncing") : pendingShortfall(1, 0, pending, balanceFormat) ?? t("common.noSpendable");
  const reviewQuoteProblem = amountFormatProblem ?? shortfall ?? (liveQuote.isError
    ? isMaxInput ? sellMaxError(liveQuote.error, shown.withUnit) : sellLimitText(liveQuote.error, shown.withUnit) ?? errorMessage(liveQuote.error, t("dex.sell.quoteError"))
    : liveQuote.isSuccess ? (liveQuote.data === null ? noMax : t("dex.sell.quoteError")) : null);
  const max = useMutation({
    mutationFn: (selected: DexAsset) => quoteSellMax(b, walletId, selected, dryAddress, null, null, funds.maxFrom),
  });
  useEffect(() => {
    if (!dryAddress || !max.isError) return;
    const refused = addressRefusal(max.error, "destination", dryAddress);
    if (refused) setRefusedDestination(refused);
  }, [dryAddress, max.error, max.isError]);
  const { reset: resetMaxResult } = max;
  const maxRequest = useRef(0);
  useLayoutEffect(() => () => {
    maxRequest.current += 1;
  }, [walletId, assetId, step, spendable]);
  useLayoutEffect(() => {
    resetMaxResult();
  }, [resetMaxResult, spendable, step]);
  const resetMax = () => {
    maxRequest.current += 1;
    resetMaxResult();
  };
  // A phone's back steps back through the flow, then to the swap portal; never while a payment is held.
  useBackHandler(true, () => {
    if (sheets.held || sent !== null) return;
    if (step === "review") goStep("destination");
    else if (step === "destination") goStep("amount");
    else {
      resetMax();
      onBackToPortal();
    }
  }, { page: true });
  const maxProblem = max.isError
    ? sellMaxError(max.error, shown.withUnit)
    : max.isSuccess && max.data === null ? noMax : null;

  const selectAsset = (id: string) => {
    resetMax();
    if (!sameAssetId(asset?.id ?? assetId, id)) {
      setRefusedDestination(null);
      switcher.reset();
      setMaxInput(null);
      if (exactOutput) {
        setUnit("dash");
        setFromMax(false);
        setAmountText("");
      }
    }
    setAssetId(id);
  };

  const editAmount = (text: string) => {
    resetMax();
    switcher.reset();
    setMaxInput(null);
    setFromMax(false);
    if (unit === "fiat") setFiatInput({ text, currency: pricing.fiatCurrency });
    else setAmountText(text);
  };

  const selectUnit = (next: ExternalUnit) => {
    if (next === unit) return;
    resetMax();
    setUnit(next);
    if (next === "asset") {
      const target = receiveInput(dryEstimate?.expectedToAmount ?? "", pricing.assetDecimals);
      const receive = switcher.toAsset(duffs === null ? null : { duffs, mode: isMaxInput ? "floor" : "round" }, target);
      if (!receive) setFromMax(false);
      setAmountText(receive);
      return;
    }
    const spend = exactOutput ? switcher.toSpend(normalizedSellAmount ?? "") : null;
    const nextDuffs = spend?.duffs ?? estimatedDuffs;
    const deposit = nextDuffs === null ? "" : duffsToDashString(nextDuffs);
    if (next === "fiat") setFiatInput({ text: null, currency: pricing.fiatCurrency });
    if (!deposit) setFromMax(false);
    setAmountText(deposit);
  };

  const fillMax = () => {
    if (!asset) return;
    const request = ++maxRequest.current;
    max.mutate(asset, {
      onSuccess: (quote) => {
        if (request !== maxRequest.current || !quote) return;
        const amount = normalizeDecimalInput(quote.fromAmount);
        if (!amount) return;
        client.setQueryData(keys.sellEstimate(walletId, asset.id, amount, dryAddress, false), quote);
        switcher.reset();
        setUnit("dash");
        setMaxInput({ text: amount, budget: null });
        setFromMax(true);
        setAmountText(amount);
      },
    });
  };

  return (
    <div className="dex-stack" data-testid="dex-sell-flow">
      <div className="dex-panel-head">
        <div className="dex-steps" aria-label={t("dex.sell.title")}>
          <span className={`dex-step ${step === "amount" ? "is-active" : "is-done"}`}>1. {t("dex.sell.stepAmount")}</span>
          <span className={`dex-step ${step === "destination" ? "is-active" : step === "review" ? "is-done" : ""}`}>2. {t("dex.sell.stepDestination")}</span>
          <span className={`dex-step ${step === "review" ? "is-active" : ""}`}>3. {t("dex.sell.stepReview")}</span>
        </div>
        <DashButton variant="tintedGray" size="small" disabled={sheets.held} onClick={() => {
          resetMax();
          onBackToPortal();
        }}>{t("dex.sell.backToPortal")}</DashButton>
      </div>

      {prefillBanner && (
        <div className="dex-banner dex-banner-info" data-testid="dex-prefill-banner">
          {prefillBanner.externalAmount ? t("dex.sell.requestedAmount", { amount: discreet && prefillBanner.fromMax ? dash.masked() : prefillBanner.externalAmount, symbol: prefillBanner.symbol }) : t("dex.sell.prefilledBanner", {
            amount: discreet && prefillBanner.fromMax ? dash.masked() : duffsToDashString(prefillBanner.dashDuffs),
            asset: asset?.name ?? prefillBanner.symbol,
          })}
        </div>
      )}

      {nearError && (
        <div className="dex-banner dex-banner-warn" role="alert">
          <span>{t("dex.portal.nearUnavailable")}</span>
          <DashButton variant="tintedBlue" size="small" onClick={onRetryCatalog}>{t("dex.portal.retry")}</DashButton>
        </div>
      )}

      {wallet.watchOnly && (
        <p className="form-problem" role="alert">{t("dex.sell.watchOnly")}</p>
      )}

      {catalogPending && <LoadingState testId="dex-sell-loading" text={t("dex.portal.loading")} />}

      {step === "amount" && !catalogPending && (
        <>
          <section className="card-l1 dex-panel" data-testid="dex-sell-step1">
            <h2>{t("dex.sell.title")}</h2>
            <AssetPicker
              label={t("dex.sell.selectAsset")}
              assets={assets}
              selectedId={asset?.id ?? assetId}
              onSelect={selectAsset}
              next={amountInput}
            />

            <div className="dex-amount-part">
              <ExternalAmountFields
                prefix="dex-sell"
                inputRef={amountInput}
                amountRow
                shown={dash}
                maxPending={max.isPending}
                amount={{
                  ...units,
                  mask: entered ? mask : undefined,
                  value: entered,
                  shownError: tileSays(funds, amountProblem) ? null : amountProblem,
                  maxError: maxProblem,
                  secondary: formatExternalSecondary(estimatedDuffs, unit, caption, { ...pricing, assetPriceUsd: null }, b.locale),
                  maxDisabled: preview || !asset || asset.halted || locked || wallet.watchOnly || max.isPending || destinationNeeded,
                  onChange: editAmount,
                  onMax: fillMax,
                  selectUnit,
                }}
              />
            </div>

            {funds.offered && (
              <FromStep
                rows={fundsRows(funds, { label: sourceLabel("core"), balance: funds.own === undefined ? null : held(funds.own), reason: null }, held, estimatedDuffs)}
                source={funds.choice}
                onChange={(next) => {
                  resetMax();
                  // Max was the last choice's: the amount stays, as one typed.
                  setMaxInput(null);
                  setChoice(next);
                }}
              />
            )}

            <div
              className={`dex-quote-box${dryQuoting ? " is-loading" : ""}${!dryEstimate && !dryQuote.isError ? " is-empty" : ""}`}
              data-testid={dryEstimate ? "dex-sell-dry-quote" : "dex-sell-quote-slot"}
            >
              <span className="field-hint">{exactOutput ? t("dex.sell.estimatedDeposit") : t("dex.sell.youReceive")}</span>
              {dryQuote.isError ? (
                <div className="dex-quote-error">
                  <p className="form-problem" role="alert">{sellLimitText(dryQuote.error, shown.withUnit) ?? errorMessage(dryQuote.error, t("dex.sell.quoteError"))}</p>
                  <DashButton variant="tintedBlue" size="small" disabled={dryQuote.isFetching} onClick={() => void dryQuote.refetch()}>
                    {t("dex.portal.retry")}
                  </DashButton>
                </div>
              ) : dryEstimate && asset ? (
                <>
                  <span className="dex-quote-big">≈ {mask ?? (exactOutput ? dryEstimate.fromAmount : dryEstimate.expectedToAmount)} {exactOutput ? "DASH" : asset.symbol}</span>
                  <span className="field-hint">
                    {dryEstimate.provider === "near" ? t("dex.route.near") : t("dex.route.maya")} · {fmtDuration(dryEstimate.estimatedSeconds)}
                  </span>
                </>
              ) : (
                <>
                  <span className="dex-quote-big is-placeholder">— {exactOutput ? "DASH" : asset?.symbol ?? ""}</span>
                  <span id={nextStepId} className="field-hint" role="status">
                    {dryQuoting ? t("dex.sell.quoting") : nextStep ?? (destinationNeeded ? t("errors.swap.destinationNeeded") : inputOnly)}
                  </span>
                </>
              )}
            </div>

            <ActionBar className="dex-actions">
              <DashButton variant="tintedGray" onClick={onBackToPortal}>{t("dex.sell.back")}</DashButton>
              <DashButton
                variant="filledBlue"
                data-testid="dex-sell-next-dest"
                disabled={!validAmount || (!destinationNeeded && estimatedDuffs === null) || amountProblem !== null || max.isPending || dryQuote.isError || wallet.watchOnly}
                why={nextStep}
                whyId={nextStepId}
                onClick={() => goStep("destination")}
              >
                {t("dex.sell.continueToAddress")}
              </DashButton>
            </ActionBar>
          </section>
        </>
      )}

      {step === "destination" && asset && (
        <section className="card-l1 dex-panel">
          <h2>{t("dex.sell.stepDestination")}</h2>
          <FormField
            label={t("dex.sell.destinationLabel", { chain: asset.chainName })}
            hint={t("dex.sell.destinationHint")}
            error={destAddress.trim() ? destinationError : null}
          >
            {(p) => (
              <input
                {...p}
                aria-describedby={chainUsesMemo(asset.chain) && !tagError ? `${p["aria-describedby"]} ${noMemoId}` : p["aria-describedby"]}
                className="verbatim"
                data-testid="dex-sell-address"
                spellCheck={false}
                autoComplete="off"
                placeholder={t("dex.sell.destinationPlaceholder", { chain: asset.chainName })}
                value={destAddress}
                onChange={(e) => {
                  setDestAddress(e.target.value);
                  setRefusedDestination(null);
                  resetMax();
                }}
              />
            )}
          </FormField>
          <NoMemoNotice chain={asset.chain} id={noMemoId} suppressed={tagError} />

          <ActionBar className="dex-actions">
            <DashButton variant="tintedGray" onClick={() => goStep("amount")}>{t("dex.sell.back")}</DashButton>
            <DashButton
              variant="filledBlue"
              data-testid="dex-sell-next-review"
              disabled={addrError !== null || refusal?.permanent || wallet.watchOnly}
              onClick={() => goStep("review")}
            >
              {t("dex.sell.continueToReview")}
            </DashButton>
          </ActionBar>
        </section>
      )}

      {step === "review" && asset && (
        <section className="card-l1 dex-panel" data-testid="dex-sell-review">
          <div className="dex-panel-head">
            <div className="dex-progress-head-left">
              <AssetIcon symbol={asset.symbol} chain={asset.chain} size={32} />
              <h2>{t("dex.sell.stepReview")}</h2>
            </div>
            <DashButton variant="tintedGray" size="small" disabled={liveQuote.isFetching || sheets.held || sent !== null} onClick={() => goStep("review")}>
              {t("dex.sell.refreshQuote")}
            </DashButton>
          </div>
          <UnverifiedNotice asset={asset} />
          <NoMemoNotice chain={asset.chain} />

          {!quote && (reviewQuoteProblem
            ? <p className="form-problem" role="alert">{reviewQuoteProblem}</p>
            : liveQuote.isFetching && <LoadingState testId="dex-sell-quoting" text={t("dex.sell.quoting")} />)}

          {quote && (
            <>
              <div className="dex-quote-box">
                <span className="field-hint">{t("dex.sell.youSend")} → {exactOutput ? t("dex.sell.recipientReceives", { symbol: asset.symbol }) : t("dex.sell.youReceive")}</span>
                <span className="dex-quote-big" data-testid="dex-sell-summary-line">
                  {quote.fromAmount} DASH → {exactOutput ? "" : "≈ "}{quote.expectedToAmount} {asset.symbol}
                </span>
              </div>
              <ValueNote over={value?.over ?? false} testId="dex-sell-value-note">
                {!value ? t("dex.sell.valueUnknown") : value.percent === 0 ? t("dex.sell.valueSame") : t("dex.sell.valueLess", { percent: value.percent })}
              </ValueNote>

              <div className="dex-detail-rows">
                {value && <DetailRow label={t("dex.sell.valueSent")} testId="dex-sell-value-sent">{value.sent}</DetailRow>}
                {value && <DetailRow label={t("dex.sell.valueReceived")} testId="dex-sell-value-received">≈ {value.received}</DetailRow>}
                {requested && (
                  <DetailRow label={t("dex.sell.requestedFromPay")}>
                    <span data-testid="dex-sell-requested-from-pay">{requested} {asset.symbol}</span>
                  </DetailRow>
                )}
                {!preview && funds.offered && estimate.data && (
                  <DetailRow label={t("pay.contact.from.title")} testId="dex-sell-from">{draft.paidFrom(estimate.data)}</DetailRow>
                )}
                <DetailRow label={t("dex.sell.provider")}>
                  {quote.provider === "near" ? t("dex.route.near") : t("dex.route.maya")}
                </DetailRow>
                {quote.minToAmount && (
                  <DetailRow label={t("dex.sell.minReceive")}>{quote.minToAmount} {asset.symbol}</DetailRow>
                )}
                <DetailRow label={t("dex.sell.estimatedTime")}>{fmtDuration(quote.estimatedSeconds)}</DetailRow>
                <DetailRow label={t("dex.order.destination")}>
                  <DexAddress value={preview ? destination : pinned?.toAddress} testId="dex-sell-dest-shown" />
                </DetailRow>
                {!preview && (
                  <DetailRow label={t("dex.sell.depositAddress")}>
                    <DexAddress value={pinned?.depositAddress} testId="dex-sell-deposit-shown" />
                  </DetailRow>
                )}
                {pinned?.memo && (
                  <DetailRow label={t("dex.sell.depositMemo")}>
                    <span className="dex-mono">{pinned.memo}</span>
                  </DetailRow>
                )}
                {quote.feeSummary && <DetailRow label={t("dex.sell.swapFee")} testId="dex-sell-swap-fee">{quote.feeSummary}</DetailRow>}
                {!preview && (
                  <DetailRow label={t("dex.sell.networkFee")}>
                    {txProblem ? "—" : estimate.data ? shown.withUnit(estimate.data.fee) : t("dex.sell.preparing")}
                  </DetailRow>
                )}
              </div>

              {requested && Number(quote.minToAmount ?? quote.expectedToAmount) < Number(requested) && (
                <div className="dex-banner dex-banner-warn" role="status" data-testid="dex-sell-requested-shortfall">
                  {t("dex.sell.requestedShortfall", { requested, symbol: asset.symbol })}
                </div>
              )}
              {exactOutput && <div className="dex-banner dex-banner-info">{t("dex.sell.fixedReceive")}</div>}

              {txProblem && !preview && <p className="form-problem" role="alert">{txProblem}</p>}
              {!quoteIsLive && (
                <p className="form-problem" role="alert" data-testid="dex-sell-quote-expired">{t("dex.sell.quoteExpired")}</p>
              )}
            </>
          )}

          {preview && <p className="field-hint dex-preview-note" data-testid="dex-preview-note">{t("dex.previewNote")}</p>}
          <ActionBar className="dex-actions">
            <div className="dex-actions-end">
              <DashButton variant="tintedGray" disabled={sheets.held || sent !== null} onClick={() => goStep("destination")}>{t("dex.sell.back")}</DashButton>
              <DashButton variant="tintedBlue" disabled={sheets.held || sent !== null} onClick={() => goStep("amount")}>{t("dex.sell.stepAmount")}</DashButton>
            </div>
            <DashButton
              ref={confirmBtn}
              variant="filledBlue"
              data-testid="dex-sell-confirm"
              disabled={preview || !quote || !quoteIsLive || !spec || !ready || txProblem !== null || !estimate.data || wallet.watchOnly || sent !== null}
              onClick={() => {
                if (!spec || !estimate.data || !quote || sentRef.current || !quoteLive(quote.expiresAt, Date.now())) return;
                const confirmed = {
                  ...confirmedOf(spec.recipient, estimate.data, spec.change),
                  hasSwapMemo: quote.requiresMemo,
                };
                sheets.review(confirmed, spec);
              }}
            >
              {t("dex.sell.confirmAndSend")}
            </DashButton>
          </ActionBar>
        </section>
      )}

      {phase.kind === "confirm" && (
        <ConfirmSheet
          confirmed={phase.confirmed}
          spec={phase.spec}
          coins={DEFAULT_ADVANCED}
          walletId={walletId}
          network={network}
          draft={draft}
          returnFocus={() => confirmBtn.current}
          onCancel={closePayment}
          onOutcome={sheets.outcome}
          onSend={(sending) => {
            if (!draft.beginPayment()) return null;
            const attempt = sheets.begin(sending);
            if (attempt) return { ...attempt, finish: draft.finishPayment };
            draft.finishPayment();
            return null;
          }}
        />
      )}
      {phase.kind === "sending" && !phase.dismissed && <SendingSheet sending={phase.sending} network={network} onClose={closePayment} />}
      {phase.kind === "result" && !(phase.outcome.kind === "sent" && sent) && (
        <ResultSheet
          outcome={phase.outcome}
          network={network}
          draft={draft}
          returnFocus={() => confirmBtn.current}
          retrying={phase.retrying}
          onRetry={sheets.retry}
          onDone={(show) => {
            const next = modeAfterResult(sentRef.current, phase.outcome);
            sheets.done(show);
            if (next) onLeave(next);
          }}
        />
      )}
    </div>
  );
}

export function BuyFlow({
  walletId,
  amountMask,
  assets,
  catalogPending,
  onRetryCatalog,
  step,
  setStep,
  assetId,
  setAssetId,
  amountText,
  setAmountText,
  refundAddress,
  setRefundAddress,
  activeOrder,
  onOrderCreated,
  onRefreshOrder,
  refreshOk,
  onBackToPortal,
  preview = false,
}: {
  walletId: string;
  /** What stands in for each amount while balances are hidden; `null` while they show. */
  amountMask: string | null;
  /** Swaps don't run on this network: the deposit address is never asked for. */
  preview?: boolean;
  assets: DexAsset[];
  catalogPending: boolean;
  onRetryCatalog: () => void;
  step: "amount" | "refund" | "deposit";
  setStep: (s: "amount" | "refund" | "deposit") => void;
  assetId: string;
  setAssetId: (id: string) => void;
  amountText: string;
  setAmountText: (v: string) => void;
  refundAddress: string;
  setRefundAddress: (v: string) => void;
  activeOrder: DexOrder | null;
  onOrderCreated: (orderId: string) => void;
  onRefreshOrder: (orderId: string) => Promise<void>;
  refreshOk: number;
  onBackToPortal: () => void;
}) {
  const t = useT();
  const b = useBackend();
  const amountId = useId();
  const compact = useCompact();
  const buyAssets = useMemo(() => assets.filter((a) => a.supportsBuy), [assets]);
  const asset = useMemo(() => resolveCatalogAsset(buyAssets, assetId), [buyAssets, assetId]);
  // The amount waits out typing together with its token, so a new token never quotes an amount typed for the old one.
  const assetKey = `${asset?.id ?? ""}\n`;
  const debouncedEntry = useDebounced(assetKey + amountText.trim(), 350);
  const debouncedAmount = debouncedEntry.startsWith(assetKey) ? debouncedEntry.slice(assetKey.length) : "";
  const normalizedDebouncedBuy = useMemo(() => normalizeDecimalInput(debouncedAmount), [debouncedAmount]);
  const normalizedBuyAmount = useMemo(() => normalizeDecimalInput(amountText), [amountText]);
  const amountProblem = asset ? amountProblemText(t, amountText, asset.symbol, asset.decimals) : null;
  const debouncedProblem = asset ? dexAmountProblem(debouncedAmount, asset.decimals) : null;
  const validAmount = normalizedBuyAmount !== null && amountProblem === null;
  const refundError = asset ? validateDexAddress(asset.chain, refundAddress) : null;
  const [refusedRefund, setRefusedRefund] = useState<ReturnType<typeof addressRefusal>>(null);
  const refusal = refusedRefund?.address === refundAddress.trim() ? refusedRefund : null;
  const refundFieldError = refundError ?? (refusal && errorMessage(refusal.error, t("dex.sell.quoteError")));
  const refundBlocked = refundError !== null || refusal?.permanent;
  const dryRefundAddress = dryDexAddress(refundAddress, refundError, refusedRefund?.address ?? null);
  const refundNeeded = !!asset && !asset.exampleAddress && !dryRefundAddress;
  const nextStepId = useId();
  const amountInput = useRef<HTMLInputElement>(null);
  const nextStep = nextStepText(t, buyAssets, asset, amountText);

  const [creating, setCreating] = useState(false);
  useBackHandler(true, () => {
    if (creating) return;
    if (step === "refund") setStep("amount");
    else onBackToPortal();
  }, { page: true });
  const [createError, setCreateError] = useState<string | null>(null);
  const [refreshFailure, setRefreshFailure] = useState<{ text: string; refreshOk: number } | null>(null);
  const [createdQuote, setCreatedQuote] = useState<DexQuote | null>(null);

  const dryQuote = useQuery({
    queryKey: ["dex", walletId, "buy-dry", asset?.id, normalizedDebouncedBuy, dryRefundAddress],
    queryFn: () =>
      b.dexQuote(walletId, {
        direction: "buy",
        assetId: asset!.id,
        amount: normalizedDebouncedBuy!,
        address: dryRefundAddress,
        dry: true,
      }),
    enabled: step === "amount" && !!asset && !refundNeeded && normalizedDebouncedBuy !== null && debouncedProblem === null && amountProblem === null,
    placeholderData: (prev, prevQuery) =>
      prevQuery?.queryKey[1] === walletId && prevQuery?.queryKey[3] === asset?.id && normalizedDebouncedBuy !== null && amountProblem === null ? prev : undefined,
    retry: false,
    staleTime: 15_000,
  });
  useEffect(() => {
    if (step !== "amount" || !dryRefundAddress || !dryQuote.isError) return;
    const refused = addressRefusal(dryQuote.error, "refund", dryRefundAddress);
    if (refused) setRefusedRefund(refused);
  }, [step, dryQuote.error, dryQuote.isError, dryRefundAddress]);

  // An emptied or unreadable amount shows no estimate, not one cached for an earlier amount.
  const buyEstimate = !refundNeeded && normalizedBuyAmount !== null ? dryQuote.data : undefined;
  const buyEstimateError = !refundNeeded && normalizedBuyAmount !== null && dryQuote.isError;

  const selectAsset = (id: string) => {
    if (!sameAssetId(asset?.id ?? assetId, id)) setRefusedRefund(null);
    setCreateError(null);
    setAmountText(amountAfterAssetChange("buy", asset?.id ?? assetId, id, amountText));
    setAssetId(id);
  };

  const handleCreateOrder = async () => {
    if (!asset || refundBlocked || !normalizedBuyAmount || amountProblem) return;
    setCreating(true);
    setCreateError(null);
    try {
      const q = await b.dexQuote(walletId, {
        direction: "buy",
        assetId: asset.id,
        amount: normalizedBuyAmount,
        address: refundAddress.trim(),
        dry: false,
      });
      setRefusedRefund(null);
      setCreatedQuote(q);
      if (q.orderId) onOrderCreated(q.orderId);
      else setStep("deposit");
    } catch (e) {
      const refused = addressRefusal(e, "refund", refundAddress.trim());
      if (refused) setRefusedRefund(refused);
      else setCreateError(errorMessage(e, t("dex.sell.quoteError")));
    } finally {
      setCreating(false);
    }
  };

  const depositCompleted = activeOrder?.status === "completed";

  const buyInput = (
    <AmountInput
      id={amountId}
      className="dex-input"
      data-testid="dex-buy-amount"
      inputRef={amountInput}
      unit={compact ? asset?.symbol : undefined}
      placeholder="0.00"
      aria-invalid={!!amountProblem}
      value={amountText}
      onValue={setAmountText}
    />
  );
  return (
    <div className="dex-stack" data-testid="dex-buy-flow">
      <div className="dex-panel-head">
        <div className="dex-steps" aria-label={t("dex.buy.title")}>
          <span className={`dex-step ${step === "amount" ? "is-active" : "is-done"}`}>1. {t("dex.buy.stepAmount")}</span>
          <span className={`dex-step ${step === "refund" ? "is-active" : step === "deposit" ? "is-done" : ""}`}>2. {t("dex.buy.stepRefund")}</span>
          <span className={`dex-step ${step === "deposit" ? (depositCompleted ? "is-done" : "is-active") : ""}`}>3. {t("dex.buy.stepDeposit")}</span>
        </div>
        <DashButton variant="tintedGray" size="small" onClick={onBackToPortal}>{t("dex.sell.backToPortal")}</DashButton>
      </div>

      {catalogPending && <LoadingState testId="dex-buy-loading" text={t("dex.portal.loading")} />}

      {step === "amount" && !catalogPending && buyAssets.length === 0 && (
        <section className="card-l1 dex-panel" data-testid="dex-buy-unavailable">
          <h2>{t("dex.buy.title")}</h2>
          <p className="form-problem" role="alert">{t("dex.buy.unavailable")}</p>
          <div className="dex-actions">
            <DashButton variant="tintedGray" onClick={onBackToPortal}>{t("dex.sell.back")}</DashButton>
            <DashButton variant="filledBlue" onClick={onRetryCatalog}>{t("dex.portal.retry")}</DashButton>
          </div>
        </section>
      )}

      {step === "amount" && !catalogPending && buyAssets.length > 0 && (
        <>
          <section className="card-l1 dex-panel" data-testid="dex-buy-step1">
            <h2>{t("dex.buy.title")}</h2>
            <AssetPicker
              label={t("dex.buy.selectAsset")}
              assets={assets}
              selectedId={asset?.id ?? assetId}
              onSelect={selectAsset}
              next={amountInput}
              buyOnly
            />

            {asset && (
              <div className="dex-field-block dex-amount-part">
                <label className="dex-field-label" htmlFor={amountId}>{t("dex.buy.youPay", { symbol: asset.symbol })}</label>
                {/* A phone draws the app's one amount row: the amount in its track, its two sides and the
                    line under it held empty (no Max: the wallet holds none of what pays). */}
                {compact ? (
                  <div className="ph-amount-row dex-buy-row">
                    <span className="ph-amount-track">{buyInput}</span>
                    <span className="ph-amount-sub" aria-hidden="true" />
                  </div>
                ) : (
                  buyInput
                )}
                <div className="dex-field-feedback">
                  {amountProblem && <p className="field-error" role="alert">{amountProblem}</p>}
                </div>
              </div>
            )}

            <div
              className={`dex-quote-box${dryQuote.isFetching ? " is-loading" : ""}${!buyEstimate && !buyEstimateError ? " is-empty" : ""}`}
              data-testid={buyEstimate ? "dex-buy-dry-quote" : "dex-buy-quote-slot"}
            >
              <span className="field-hint">{t("dex.buy.youReceive")}</span>
              {buyEstimateError ? (
                <div className="dex-quote-error">
                  <p className="form-problem" role="alert">{errorMessage(dryQuote.error, t("dex.sell.quoteError"))}</p>
                  <DashButton variant="tintedBlue" size="small" disabled={dryQuote.isFetching} onClick={() => void dryQuote.refetch()}>
                    {t("dex.portal.retry")}
                  </DashButton>
                </div>
              ) : buyEstimate ? (
                <>
                  <span className="dex-quote-big">≈ {buyEstimate.expectedToAmount} DASH</span>
                  <span className="field-hint">
                    {dryQuote.isFetching
                      ? t("dex.sell.quoting")
                      : `${t("dex.route.near")} · ${fmtDuration(buyEstimate.estimatedSeconds)}`}
                  </span>
                </>
              ) : (
                <>
                  <span className="dex-quote-big is-placeholder">— DASH</span>
                  <span id={nextStepId} className="field-hint" role="status">
                    {dryQuote.isFetching ? t("dex.sell.quoting") : nextStep ?? (refundNeeded ? t("errors.swap.refundNeeded") : null)}
                  </span>
                </>
              )}
            </div>

            <ActionBar className="dex-actions">
              <DashButton variant="tintedGray" onClick={onBackToPortal}>{t("dex.sell.back")}</DashButton>
              <DashButton
                variant="filledBlue"
                data-testid="dex-buy-next-refund"
                disabled={!asset || !validAmount || buyEstimateError}
                why={nextStep}
                whyId={nextStepId}
                onClick={() => setStep("refund")}
              >
                {t("dex.buy.continueToRefund")}
              </DashButton>
            </ActionBar>
          </section>
        </>
      )}

      {step === "refund" && asset && (
        <section className="card-l1 dex-panel">
          <h2>{t("dex.buy.stepRefund")}</h2>
          <UnverifiedNotice asset={asset} />
          <FormField
            label={t("dex.buy.refundLabel", { chain: asset.chainName })}
            error={refundAddress.trim() ? refundFieldError : null}
          >
            {(p) => (
              <input
                {...p}
                className="verbatim"
                data-testid="dex-buy-refund"
                disabled={creating}
                spellCheck={false}
                autoComplete="off"
                placeholder={t("dex.buy.refundPlaceholder", { chain: asset.chainName })}
                value={refundAddress}
                onChange={(e) => {
                  setRefundAddress(e.target.value);
                  setRefusedRefund(null);
                  setCreateError(null);
                }}
              />
            )}
          </FormField>

          <div className="dex-banner dex-banner-warn">{t("dex.buy.refundWarning")}</div>
          {createError && <p className="form-problem" role="alert">{createError}</p>}
          {preview && <p className="field-hint dex-preview-note" data-testid="dex-preview-note">{t("dex.previewNote")}</p>}

          <ActionBar className="dex-actions">
            <DashButton variant="tintedGray" disabled={creating} onClick={() => setStep("amount")}>{t("dex.sell.back")}</DashButton>
            <DashButton
              variant="filledBlue"
              data-testid="dex-buy-create-order"
              disabled={preview || creating || refundBlocked}
              onClick={() => void handleCreateOrder()}
            >
              {creating ? t("dex.buy.creatingOrder") : t("dex.buy.createOrder")}
            </DashButton>
          </ActionBar>
        </section>
      )}

      {step === "deposit" && asset && (
        <BuyProgressCard
          walletId={walletId}
          amountMask={amountMask}
          asset={asset}
          order={activeOrder}
          fallbackDepositAddress={createdQuote?.depositAddress ?? ""}
          fallbackDepositMemo={createdQuote?.depositMemo ?? null}
          fallbackFromAmount={createdQuote?.fromAmount ?? amountText.trim()}
          fallbackExpectedDash={createdQuote?.expectedToAmount ?? "0"}
          fallbackExpiresAt={createdQuote?.expiresAt ?? null}
          onRefresh={async () => {
            if (!activeOrder) return;
            setRefreshFailure(null);
            try {
              await onRefreshOrder(activeOrder.id);
            } catch (e) {
              setRefreshFailure({ text: statusFailure(t, e), refreshOk });
            }
          }}
          refreshError={refreshFailure?.refreshOk === refreshOk ? refreshFailure.text : null}
          onBack={onBackToPortal}
        />
      )}
    </div>
  );
}

function BuyProgressCard({
  walletId,
  amountMask,
  asset,
  order,
  fallbackDepositAddress,
  fallbackDepositMemo,
  fallbackFromAmount,
  fallbackExpectedDash,
  fallbackExpiresAt,
  onRefresh,
  onBack,
  refreshError,
  assetKnown = true,
}: {
  walletId: string;
  amountMask: string | null;
  asset: Pick<DexAsset, "id" | "symbol" | "chain" | "chainName" | "decimals">;
  order: DexOrder | null;
  fallbackDepositAddress: string;
  fallbackDepositMemo: string | null;
  fallbackFromAmount: string;
  fallbackExpectedDash: string;
  fallbackExpiresAt: number | null;
  onRefresh: () => Promise<void>;
  onBack: () => void;
  refreshError?: string | null;
  assetKnown?: boolean;
}) {
  const t = useT();
  const b = useBackend();
  const depositAddress = order?.depositAddress ?? fallbackDepositAddress;
  const depositMemo = order?.depositMemo ?? fallbackDepositMemo;
  const expiresAt = order?.expiresAt ?? fallbackExpiresAt;
  const orderStatus = order?.status ?? "awaitingDeposit";

  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));
  const status = buyDepositStatus(orderStatus, expiresAt, nowSec);
  const [refreshing, setRefreshing] = useState(false);
  useEffect(() => {
    if (status !== "awaitingDeposit") return;
    const id = window.setInterval(() => setNowSec(Math.floor(Date.now() / 1000)), 1_000);
    return () => window.clearInterval(id);
  }, [status]);

  const countdown = status === "awaitingDeposit" ? fmtCountdown(expiresAt, nowSec) : null;
  const isAwaiting = status === "awaitingDeposit";
  // With balances hidden too, a deposit still to be made says how much to send.
  const depositAmount = order?.fromAmount ?? fallbackFromAmount;
  const fromAmount = isAwaiting ? depositAmount : amountMask ?? depositAmount;
  const receivedDash = amountMask ?? order?.actualToAmount ?? order?.expectedToAmount ?? fallbackExpectedDash;
  const isSwapping = status === "pending" || status === "swapping";
  const isCompleted = status === "completed";
  const isProblem = status === "incomplete" || status === "expired" || status === "refunded" || status === "failed";
  // Less than the quoted amount arrived: that amount was never sent, and no Dash comes.
  const isShort = status === "incomplete" || (status === "refunded" && order?.refundReason === SHORT_DEPOSIT);

  const depositUri = useMemo(
    () => (assetKnown ? buildDepositUri(asset, depositAddress, depositAmount, depositMemo) : depositAddress),
    [assetKnown, asset, depositAddress, depositAmount, depositMemo],
  );
  const qr = useQuery({
    queryKey: ["dex", walletId, "qr", depositUri],
    queryFn: () => b.qrMatrix(depositUri),
    enabled: isAwaiting && assetKnown && depositUri.length > 0,
    staleTime: Infinity,
  });

  const title = isCompleted
    ? t("dex.buy.completedTitle")
    : isSwapping
      ? t("dex.buy.swappingTitle", { amount: fromAmount, symbol: asset.symbol })
      : isProblem
        ? `${t("dex.order.directionBuy")} · ${asset.symbol}`
        : t("dex.buy.depositTitle", { amount: fromAmount, symbol: asset.symbol, chain: asset.chainName });

  const subtitle = isCompleted
    ? t("dex.buy.completedSubtitle", { amount: receivedDash })
    : isSwapping
      ? t("dex.buy.swappingSubtitle")
      : isAwaiting
        ? null
        : status === "expired"
          ? t("dex.buy.expired")
          : status === "incomplete"
            ? t("dex.buy.shortRefund")
            : refundNote(t, order);

  const stage1State = isAwaiting ? "is-active" : status === "expired" || status === "incomplete" ? "is-stopped" : "is-done";
  const stage2State = isSwapping
    ? "is-active is-pulsing"
    : isCompleted
      ? "is-done"
      : status === "failed"
        ? "is-failed"
        : status === "refunded"
          ? "is-stopped"
          : "";
  const stage3State = isCompleted ? "is-done" : "";

  const panelTestId = isAwaiting ? "dex-buy-deposit" : isSwapping ? "dex-buy-swapping" : "dex-order-detail";

  return (
    <section className="card-l1 dex-panel" data-testid={panelTestId} data-status={status}>
      <div className="dex-panel-head">
        <div className="dex-progress-head-left">
          <AssetIcon symbol={asset.symbol} chain={asset.chain} size={36} />
          <h2>{title}</h2>
        </div>
        <div className="dex-progress-head-right">
          {isAwaiting && countdown && (
            <span className="dex-expiry-chip">{t("dex.buy.expiresIn", { time: countdown })}</span>
          )}
          <span className={`dex-status-pill dex-status-${status}`} role={isProblem && !subtitle ? "status" : undefined}>{t(`dex.order.status.${status}`)}</span>
        </div>
      </div>
      {isAwaiting && <UnverifiedNotice asset={asset} />}

      <div className="dex-progress-track" role="list" aria-label={t("dex.buy.title")} data-testid="dex-buy-progress">
        <span className={`dex-progress-node ${stage1State}`} role="listitem">
          <span className="dex-progress-dot" aria-hidden="true">{stage1State === "is-done" ? "✓" : "1"}</span>
          <span>{t("dex.buy.stageDeposit")}</span>
        </span>
        <span className={`dex-progress-line${stage1State === "is-done" ? " is-filled" : ""}`} aria-hidden="true" />
        <span className={`dex-progress-node ${stage2State}`} role="listitem">
          <span className="dex-progress-dot" aria-hidden="true">{stage2State === "is-done" ? "✓" : "2"}</span>
          <span>{t("dex.buy.stageSwapping")}</span>
        </span>
        <span className={`dex-progress-line${isCompleted ? " is-filled" : ""}`} aria-hidden="true" />
        <span className={`dex-progress-node ${stage3State}`} role="listitem">
          <span className="dex-progress-dot" aria-hidden="true">{isCompleted ? "✓" : "3"}</span>
          <span>{t("dex.buy.stageDone")}</span>
        </span>
      </div>

      {subtitle && <p className="field-hint" role={isProblem ? "status" : undefined} data-testid={isCompleted ? "dex-buy-completed" : undefined}>{subtitle}</p>}

      {refreshError && <p className="form-problem" role="alert">{refreshError}</p>}
      {isAwaiting && (
        <div className="dex-banner dex-banner-warn" data-testid="dex-buy-exact">{t("dex.buy.exactAmount", { amount: fromAmount, symbol: asset.symbol })}</div>
      )}
      {isAwaiting && depositMemo && (
        <div className="dex-banner dex-banner-warn">{t("dex.buy.memoWarning")}</div>
      )}

      {/* Where a swap stopped has no picture: the pill and the line above say it. */}
      <div className={isProblem ? undefined : "dex-qr-layout"}>
        {isAwaiting ? (
          assetKnown ? (
            <div className="dex-qr-col">
              <div className="dex-qr-frame">
                {qr.data ? (
                  <QrCode matrix={qr.data} size={200} label={depositUri} testId="dex-buy-qr" />
                ) : (
                  <QrPlaceholder size={200} label={depositUri} />
                )}
              </div>
              {depositUri !== depositAddress && <CopyIconButton text={depositUri} label={t("dex.buy.copyUri")} testId="dex-buy-copy-uri" />}
            </div>
          ) : null
        ) : isSwapping ? (
          <div className="dex-stage-visual is-swapping" role="status">
            <div className="dex-swap-pair">
              <AssetIcon symbol={asset.symbol} chain={asset.chain} size={40} />
              <span className="dex-swap-arrow" aria-hidden="true">→</span>
              <AssetIcon symbol="DASH" chain="DASH" size={40} showNetwork={false} />
            </div>
            <span className="dex-stage-caption">{t("dex.buy.swappingBadge")}</span>
            <span className="field-hint">≈ {receivedDash} DASH</span>
          </div>
        ) : isCompleted ? (
          <div className="dex-stage-visual is-completed" role="status">
            <span className="dex-stage-check" aria-hidden="true">✓</span>
            <span className="dex-stage-caption">{t("dex.order.received")}</span>
            <span className="dex-stage-amount">{receivedDash} DASH</span>
          </div>
        ) : null}

        <div className="dex-detail-rows">
          {isAwaiting ? (
            <>
              <DetailRow label={t("dex.buy.youReceive")}>≈ {receivedDash} DASH</DetailRow>
              <DetailRow label={t("dex.order.deposit")}>
                <span className="dex-copyable">
                  <DexAddress value={depositAddress} testId="dex-buy-deposit-addr" />
                  <CopyIconButton text={depositAddress} label={t("dex.buy.copyAddress")} />
                </span>
              </DetailRow>
              {depositMemo && (
                <DetailRow label={t("dex.order.memo")}>
                  <span className="dex-copyable">
                    <span className="dex-mono">{depositMemo}</span>
                    <CopyIconButton text={depositMemo} label={t("dex.buy.copyMemo")} />
                  </span>
                </DetailRow>
              )}
              {order && (
                <DetailRow label={t("dex.buy.receivingAddress")}>
                  <DexAddress value={order.toAddress} />
                </DetailRow>
              )}
            </>
          ) : (
            <>
              {!(isShort && status === "refunded") && (
                <DetailRow label={status === "expired" || isShort ? t("dex.buy.youPay", { symbol: asset.symbol }) : t("dex.order.sent")}>
                  {fromAmount} {asset.symbol}
                </DetailRow>
              )}
              {!isShort && (
                <DetailRow label={isCompleted ? t("dex.order.received") : t("dex.order.expected")}>
                  {isCompleted ? `${receivedDash} DASH` : `≈ ${receivedDash} DASH`}
                </DetailRow>
              )}
              <DetailRow label={t("dex.order.provider")}>
                {t("dex.route.near")}
              </DetailRow>
              {order && (
                <DetailRow label={t("dex.buy.receivingAddress")}>
                  <DexAddress value={order.toAddress} />
                </DetailRow>
              )}
              {depositAddress && status !== "expired" && status !== "incomplete" && (
                <DetailRow label={t("dex.order.deposit")}>
                  <DexAddress value={depositAddress} />
                </DetailRow>
              )}
              {order?.refundAddress && (
                <DetailRow label={t("dex.order.refund")}>
                  <DexAddress value={order.refundAddress} />
                </DetailRow>
              )}
              {order?.dashTxid && (
                <DetailRow label={t("dex.order.dashTx")}>
                  <DexAddress value={order.dashTxid} />
                </DetailRow>
              )}
              {order?.outboundTxHash && (
                <DetailRow label={t("dex.order.outboundTx")}>
                  <DexAddress value={order.outboundTxHash} />
                </DetailRow>
              )}
              {order?.refundReason && !isProblem && (
                <DetailRow label={t("dex.order.refundReason")}>{refundNote(t, order)}</DetailRow>
              )}
            </>
          )}
        </div>
      </div>

      <div className="dex-actions">
        <DashButton variant="tintedGray" onClick={onBack}>{t("dex.order.close")}</DashButton>
        <div className="dex-actions-end">
          {order?.explorerUrl && (
            <DashButton variant="plainBlue" size="small" onClick={() => void b.dexOpenExplorer(order.explorerUrl!).catch(sayNotOpened)}>
              {t("dex.order.openExplorer")}
            </DashButton>
          )}
          {buyRefreshOffered(orderStatus, status) && (
            <DashButton
              variant="tintedBlue"
              size="small"
              disabled={refreshing || !order}
              onClick={async () => {
                setRefreshing(true);
                try {
                  await onRefresh();
                } finally {
                  setRefreshing(false);
                }
              }}
            >
              {t("dex.order.refresh")}
            </DashButton>
          )}
        </div>
      </div>
    </section>
  );
}

/** NEAR Intents' reason for refunding a deposit that was too small. */
const SHORT_DEPOSIT = "PARTIAL_DEPOSIT";

/** Why a swap was refunded, as its provider says it; a short deposit in words. */
function refundNote(t: Translate, order: DexOrder | null): string | null {
  return order?.refundReason === SHORT_DEPOSIT ? t("dex.order.status.incomplete") : order?.refundReason ?? null;
}

function OrderStatusPill({ status }: { status: DexOrder["status"] }) {
  const t = useT();
  return <span className={`dex-status-pill dex-status-${status}`}>{t(`dex.order.status.${status}`)}</span>;
}

/** A swap whose deposit may have been sent: it says so and offers no second payment. */
function SentUnknownView({ txid, inFlight = false, onBack }: { txid: string; inFlight?: boolean; onBack: () => void }) {
  const t = useT();
  return (
    <section className="card-l1 dex-panel" data-testid="dex-sell-sent-unknown">
      <div className="dex-panel-head">
        <h2>{t("dex.sent.unknownTitle")}</h2>
      </div>
      <div className="dex-banner dex-banner-warn" role="alert">{t("dex.sent.unknown")}</div>
      <div className="dex-detail-rows">
        <DetailRow label={t("dex.order.dashTx")}>
          <DexAddress value={txid} testId="dex-sell-sent-txid" />
        </DetailRow>
      </div>
      {inFlight && (
        <p className="field-hint" role="status" data-testid="dex-sell-sent-in-flight">{t("dex.sent.stillSending")}</p>
      )}
      <div className="dex-actions">
        <DashButton variant="tintedGray" data-testid="dex-sell-sent-back" disabled={inFlight} onClick={onBack}>{t("dex.sent.back")}</DashButton>
        <DashButton variant="tintedBlue" size="small" onClick={() => openActivity({ detail: txid })}>
          {t("dex.sent.showTransaction")}
        </DashButton>
      </div>
    </section>
  );
}

function OrderDetailView({
  walletId,
  order,
  amountMask,
  loading = false,
  asset,
  onRefreshOrder,
  refreshOk,
  onBack,
}: {
  walletId: string;
  order: DexOrder | null;
  amountMask: string | null;
  loading?: boolean;
  asset: DexAsset | null;
  onRefreshOrder: (orderId: string) => Promise<void>;
  refreshOk: number;
  onBack: () => void;
}) {
  const t = useT();
  const [refreshing, setRefreshing] = useState(false);
  const [refreshFailure, setRefreshFailure] = useState<{ text: string; refreshOk: number } | null>(null);
  const error = refreshFailure?.refreshOk === refreshOk ? refreshFailure.text : null;
  useBackHandler(true, onBack, { page: true });

  if (!order) {
    return (
      <section className="card-l1 dex-panel">
        {loading ? <LoadingState testId="dex-order-loading" text={t("dex.portal.loading")} /> : <p className="field-hint">{t("dex.portal.noOrders")}</p>}
        <DashButton variant="tintedGray" onClick={onBack}>{t("dex.order.close")}</DashButton>
      </section>
    );
  }

  const refresh = async () => {
    setRefreshing(true);
    setRefreshFailure(null);
    try {
      await onRefreshOrder(order.id);
    } catch (e) {
      setRefreshFailure({ text: statusFailure(t, e), refreshOk });
    } finally {
      setRefreshing(false);
    }
  };

  if (order.direction === "buy") {
    const buyAsset = asset ?? {
      id: order.assetId,
      symbol: order.symbol,
      chain: order.chain,
      chainName: order.chain,
      decimals: 8,
    };
    return (
      <BuyProgressCard
        walletId={walletId}
        amountMask={amountMask}
        asset={buyAsset}
        assetKnown={Boolean(asset && asset.supportsBuy && asset.nearAssetId !== null)}
        order={order}
        fallbackDepositAddress={order.depositAddress}
        fallbackDepositMemo={order.depositMemo}
        fallbackFromAmount={order.fromAmount}
        fallbackExpectedDash={order.expectedToAmount}
        fallbackExpiresAt={order.expiresAt}
        onRefresh={refresh}
        onBack={onBack}
        refreshError={error}
      />
    );
  }

  const sellAsset = asset ?? {
    id: order.assetId,
    symbol: order.symbol,
    chain: order.chain,
    chainName: order.chain,
    decimals: 8,
  };

  return (
    <SellProgressCard
      order={orderShown(order, amountMask)}
      asset={sellAsset}
      refreshing={refreshing}
      refreshError={error}
      onRefresh={refresh}
      onBack={onBack}
    />
  );
}

function SellProgressCard({
  order,
  asset,
  refreshing,
  refreshError,
  onRefresh,
  onBack,
}: {
  order: DexOrder;
  asset: Pick<DexAsset, "id" | "symbol" | "chain" | "chainName" | "decimals">;
  refreshing: boolean;
  refreshError: string | null;
  onRefresh: () => Promise<void>;
  onBack: () => void;
}) {
  const t = useT();
  const b = useBackend();
  const { status } = order;
  const toAmount = order.actualToAmount ?? order.expectedToAmount;
  const providerName = order.provider === "near" ? t("dex.route.near") : t("dex.route.maya");

  const isAwaiting = status === "awaitingDeposit";
  const unconfirmed = sellUnconfirmed(order);
  const isPending = status === "pending";
  const isSwapping = status === "swapping";
  const isActive = isPending || isSwapping;
  const isCompleted = status === "completed";
  const isProblem = status === "incomplete" || status === "expired" || status === "refunded" || status === "failed";

  const title = isCompleted
    ? t("dex.sell.completedTitle")
    : isAwaiting
    ? t("dex.sent.unknownTitle")
    : isActive
      ? t("dex.sell.swappingTitle", { amount: order.fromAmount, symbol: order.symbol })
      : `${t("dex.order.directionSell")} · ${order.symbol}`;

  const subtitle = isCompleted
    ? t("dex.sell.completedSubtitle", { amount: toAmount, symbol: order.symbol, chain: asset.chainName })
    : isSwapping
      ? t("dex.sell.swappingSubtitle", { symbol: order.symbol, chain: asset.chainName })
      : unconfirmed
      ? t("dex.sent.unknown")
      : isActive
        ? null
        : status === "incomplete"
          ? t("dex.sell.shortRefund")
          : refundNote(t, order) ?? t(`dex.order.status.${status}`);

  const stage1State = isAwaiting ? "is-active" : status === "expired" || status === "incomplete" ? "is-stopped" : "is-done";
  const stage2State = isPending || isSwapping
    ? "is-active is-pulsing"
    : isCompleted
      ? "is-done"
      : status === "failed"
        ? "is-failed"
        : status === "refunded"
          ? "is-stopped"
          : "";
  const stage3State = isCompleted ? "is-done" : "";

  return (
    <section className="card-l1 dex-panel" data-testid="dex-order-detail" data-status={status}>
      <div className="dex-panel-head">
        <div className="dex-progress-head-left">
          <AssetIcon symbol={order.symbol} chain={order.chain} size={36} />
          <h2>{title}</h2>
        </div>
        {!isAwaiting && <span className={`dex-status-pill dex-status-${status}`}>{t(`dex.order.status.${status}`)}</span>}
      </div>

      <div className="dex-progress-track" role="list" aria-label={t("dex.sell.title")} data-testid="dex-sell-progress">
        <span className={`dex-progress-node ${stage1State}`} role="listitem">
          <span className="dex-progress-dot" aria-hidden="true">{stage1State === "is-done" ? "✓" : "1"}</span>
          <span>{t("dex.sell.stageSent")}</span>
        </span>
        <span className={`dex-progress-line${stage1State === "is-done" ? " is-filled" : ""}`} aria-hidden="true" />
        <span className={`dex-progress-node ${stage2State}`} role="listitem">
          <span className="dex-progress-dot" aria-hidden="true">{stage2State === "is-done" ? "✓" : "2"}</span>
          <span>{t("dex.sell.stageSwapping")}</span>
        </span>
        <span className={`dex-progress-line${isCompleted ? " is-filled" : ""}`} aria-hidden="true" />
        <span className={`dex-progress-node ${stage3State}`} role="listitem">
          <span className="dex-progress-dot" aria-hidden="true">{isCompleted ? "✓" : "3"}</span>
          <span>{t("dex.sell.stageDone")}</span>
        </span>
      </div>

      {subtitle && <p className="field-hint" role={isAwaiting ? "status" : undefined} data-testid={isCompleted ? "dex-sell-completed" : undefined}>{subtitle}</p>}

      {refreshError && <p className="form-problem" role="alert">{refreshError}</p>}

      <div className={isAwaiting ? undefined : "dex-qr-layout"}>
        {isAwaiting ? null : isActive ? (
          <div className="dex-stage-visual is-swapping" role="status">
            <div className="dex-swap-pair">
              <AssetIcon symbol="DASH" chain="DASH" size={40} showNetwork={false} />
              <span className="dex-swap-arrow" aria-hidden="true">→</span>
              <AssetIcon symbol={order.symbol} chain={order.chain} size={40} />
            </div>
            <span className="dex-stage-caption">
              {isSwapping ? t("dex.sell.swappingBadge", { symbol: order.symbol }) : t("dex.sell.pendingBadge")}
            </span>
            <span className="field-hint">≈ {toAmount} {order.symbol}</span>
          </div>
        ) : isCompleted ? (
          <div className="dex-stage-visual is-completed" role="status">
            <span className="dex-stage-check" aria-hidden="true">✓</span>
            <span className="dex-stage-caption">{t("dex.sell.delivered")}</span>
            <span className="dex-stage-amount">{toAmount} {order.symbol}</span>
          </div>
        ) : (
          <div className={`dex-stage-visual ${status === "failed" ? "is-failed" : "is-warn"}`} role="status">
            <span className="dex-stage-alert" aria-hidden="true">!</span>
            <span className="dex-stage-caption">{t(`dex.order.status.${isProblem ? status : "failed"}`)}</span>
          </div>
        )}

        <div className="dex-detail-rows">
          <DetailRow label={unconfirmed ? t("dex.sell.youSend") : t("dex.order.sent")}>
            {order.fromAmount} DASH
          </DetailRow>
          <DetailRow label={isCompleted ? t("dex.sell.delivered") : t("dex.order.expected")}>
            {isCompleted ? `${toAmount} ${order.symbol}` : `≈ ${toAmount} ${order.symbol}`}
          </DetailRow>
          <DetailRow label={t("dex.order.provider")}>
            {providerName}
          </DetailRow>
          <DetailRow label={t("dex.order.destination")}>
            <DexAddress value={order.toAddress} />
          </DetailRow>
          {order.refundAddress && (
            <DetailRow label={t("dex.order.refund")}>
              <DexAddress value={order.refundAddress} />
            </DetailRow>
          )}
          <DetailRow label={t("dex.order.deposit")}>
            <DexAddress value={order.depositAddress} />
          </DetailRow>
          {order.depositMemo && (
            <DetailRow label={t("dex.order.memo")}>
              <span className="dex-mono">{order.depositMemo}</span>
            </DetailRow>
          )}
          {order.dashTxid && (
            <DetailRow label={t("dex.order.dashTx")}>
              <DexAddress value={order.dashTxid} />
            </DetailRow>
          )}
          {order.outboundTxHash && (
            <DetailRow label={t("dex.order.outboundTx")}>
              <DexAddress value={order.outboundTxHash} />
            </DetailRow>
          )}
          {order.refundReason && (
            <DetailRow label={t("dex.order.refundReason")}>{refundNote(t, order)}</DetailRow>
          )}
        </div>
      </div>

      <div className="dex-actions">
        <DashButton variant="tintedGray" onClick={onBack}>{t("dex.order.close")}</DashButton>
        <div className="dex-actions-end">
          {order.explorerUrl && (
            <DashButton variant="plainBlue" size="small" onClick={() => void b.dexOpenExplorer(order.explorerUrl!).catch(sayNotOpened)}>
              {t("dex.order.openExplorer")}
            </DashButton>
          )}
          {ACTIVE_STATUSES.has(status) && (
            <DashButton
              variant="tintedBlue"
              size="small"
              data-testid="dex-order-refresh"
              disabled={refreshing}
              onClick={() => void onRefresh()}
            >
              {t("dex.order.refresh")}
            </DashButton>
          )}
        </div>
      </div>
    </section>
  );
}
