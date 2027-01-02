// Gift cards inside Spend & buy. There is no catalog of their own: the providers' merchants join
// the Stores list (`useGiftCatalog`), a merchant's card starts a purchase (`GiftBuyPane`), and My
// gift cards (`MyGiftCards`) holds the cards bought and the providers' accounts.

import { companyMessage, orderMessage } from "../../api/errorText";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { BitrefillOrder, CardsRelayOrder, CtxOrder, GiftOrder, NetworkInfo, WalletSummary } from "../../api/generated/types";
import { useBackend, useKeyless } from "../../api/queries";
import { WAITS_FOR_NETWORK } from "../../api/queryDefaults";
import { ui, useUi } from "../../app/ui";
import { GiftServicesSheet } from "../services/ServicesSheet";
import { openGiftCardSettings, useAgreedSellers, useGiftSellers } from "./sellers";
import { giftFavoritesKey } from "../../app/walletLocalState";
import { useCompact } from "../../app/layout";
import { ActionOnPhone } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { EmptyState, LoadingState } from "../../components/history";
import { Sheet } from "../../components/sheet";
import { monogramTone } from "../../explore/model";
import { useT } from "../../i18n";
import { BitrefillAccountPanel, CardsRelayAccountPanel, CtxAccountPanel, PiggyAccountPanel } from "./AccountForms";
import { migrateGiftFavorites } from "./favorites";
import { MerchantLogo } from "./MerchantLogo";
import { CARDSRELAY_NETWORKS, cardsrelayIn, combineOrders, findMerchantForOrder, forgetSignedOutOrders, formatMoney, merchantInitials, mergeMerchants, QUERY_ROOT, type ProviderId, type UnifiedMerchant, type UnifiedOrder } from "./model";
import { OrderPane } from "./OrderPane";
import { ProviderIdentity, useProviderName } from "./ProviderIdentity";
import { PurchasePane } from "./PurchasePane";
import { kickCtxPaymentRetry } from "./useCtxPaymentRetry";
import { askedCard, type AskedSeller } from "./askedCard";
import "./giftCards.css";

type ActiveOrder = {
  provider: ProviderId;
  id: string;
  preview?: { merchantName: string; cents: number | null; currency?: string };
  initialPiggyOrder?: GiftOrder;
  initialCtxOrder?: CtxOrder;
  initialBitrefillOrder?: BitrefillOrder;
  initialCardsRelayOrder?: CardsRelayOrder;
};


// ------------------------------------------------------------------ country

export { setGiftCountry, useGiftCountry } from "./country";
import { useGiftCountry } from "./country";

// ------------------------------------------------------------------ the catalog

/** The providers on for this network, their accounts, their merchants merged into one list,
 * and the cards bought. React Query shares each read between the screens that ask for it. */
export function useGiftCatalog(wallet: WalletSummary, network: NetworkInfo) {
  const t = useT();
  const b = useBackend();
  const { walletId } = wallet;
  const where = useGiftCountry();
  const keyless = useKeyless(walletId);
  // A seller that is on is still not contacted until the user agreed to it.
  const agreed = useAgreedSellers();
  const piggyOn = useUi((s) => s.prefs.giftCardsNetworks.includes(network.dirName)) && network.kind === "mainnet";
  const ctxOn = useUi((s) => s.prefs.ctxGiftCardsNetworks.includes(network.dirName));
  const bitrefillOn = useUi((s) => s.prefs.bitrefillGiftCardsNetworks.includes(network.dirName)) && network.kind === "mainnet";
  const cardsrelayOn = useUi((s) => s.prefs.cardsrelayGiftCardsNetworks.includes(network.dirName)) && CARDSRELAY_NETWORKS.includes(network.kind);
  const piggySupported = agreed.piggy && piggyOn;
  const ctxEnabled = agreed.ctx && ctxOn;
  const bitrefillSupported = agreed.bitrefill && bitrefillOn;
  const cardsrelaySupported = agreed.cardsrelay && cardsrelayOn;
  const isUs = where === "US";

  const piggyAccount = useQuery({ queryKey: ["giftCards", walletId, "account"], queryFn: () => b.giftCardAccount(walletId), enabled: piggySupported, gcTime: 0, retry: false, ...WAITS_FOR_NETWORK });
  const piggyStored = useQuery({ queryKey: ["giftCards", walletId, "accounts"], queryFn: () => b.giftCardAccounts(walletId), enabled: piggySupported, gcTime: 0, retry: false });
  const ctxAccount = useQuery({ queryKey: ["ctxGiftCards", walletId, "account"], queryFn: () => b.ctxGiftCardAccount(walletId), enabled: ctxEnabled, gcTime: 0, retry: false, ...WAITS_FOR_NETWORK });
  const bitrefillAccount = useQuery({ queryKey: ["bitrefillGiftCards", walletId, "account"], queryFn: () => b.bitrefillGiftCardAccount(walletId), enabled: bitrefillSupported, gcTime: 0, retry: false, ...WAITS_FOR_NETWORK });

  const cardsrelayAccount = useQuery({
    queryKey: ["cardsrelayGiftCards", walletId, "account"],
    queryFn: () => b.cardsrelayGiftCardAccount(walletId),
    enabled: cardsrelaySupported,
    gcTime: 0,
    retry: false,
    ...WAITS_FOR_NETWORK,
  });

  const piggySignedIn = piggySupported && piggyAccount.data?.kind === "signedIn";
  const ctxSignedIn = ctxEnabled && ctxAccount.data?.kind === "signedIn";
  const bitrefillSignedIn = bitrefillSupported && bitrefillAccount.data?.kind === "signedIn";
  const cardsrelaySignedIn = cardsrelaySupported && cardsrelayAccount.data?.kind === "signedIn";

  const ctxMerchants = useQuery({ queryKey: ["ctxGiftCards", network.dirName, "merchants"], queryFn: () => b.ctxGiftCardMerchants(), enabled: ctxEnabled && isUs, staleTime: 5 * 60_000, retry: false });
  const piggyBrands = useQuery({ queryKey: ["giftCards", walletId, "brands"], queryFn: () => b.giftCardBrands(walletId), enabled: piggySignedIn && isUs, staleTime: 5 * 60_000, retry: false });
  const piggyCatalog = useQuery({ queryKey: ["giftCards", walletId, "catalog"], queryFn: () => b.giftCardCatalog(walletId), enabled: piggySignedIn && isUs, staleTime: 5 * 60_000, retry: false });
  const bitrefillMerchants = useQuery({
    queryKey: ["bitrefillGiftCards", network.dirName, walletId, "merchants", where],
    queryFn: () => b.bitrefillGiftCardMerchants(walletId, where),
    enabled: bitrefillSupported,
    staleTime: 5 * 60_000,
    retry: false,
  });
  const cardsrelayMerchants = useQuery({
    queryKey: ["cardsrelayGiftCards", network.dirName, "merchants", where],
    queryFn: () => b.cardsrelayGiftCardMerchants(where),
    enabled: cardsrelaySupported,
    staleTime: 5 * 60_000,
    retry: false,
  });
  const piggyOrders = useQuery({ queryKey: ["giftCards", walletId, "orders"], queryFn: () => b.giftCardOrders(walletId), enabled: piggySignedIn, gcTime: 0, retry: false });
  const ctxOrders = useQuery({
    queryKey: ["ctxGiftCards", walletId, "orders"],
    queryFn: () =>
      b.ctxGiftCardOrders(walletId).then((orders) => {
        kickCtxPaymentRetry(walletId, network.dirName);
        return orders;
      }),
    enabled: ctxSignedIn,
    gcTime: 0,
    retry: false,
  });
  const bitrefillOrders = useQuery({ queryKey: ["bitrefillGiftCards", walletId, "orders"], queryFn: () => b.bitrefillGiftCardOrders(walletId), enabled: bitrefillSupported, gcTime: 0, retry: false, ...WAITS_FOR_NETWORK });
  const cardsrelayOrders = useQuery({ queryKey: ["cardsrelayGiftCards", walletId, "orders"], queryFn: () => b.cardsrelayGiftCardOrders(walletId), enabled: cardsrelaySignedIn, gcTime: 0, retry: false });

  const merchants = useMemo(
    () =>
      mergeMerchants(
        ctxEnabled && isUs ? (ctxMerchants.data ?? []) : [],
        piggySignedIn && isUs ? (piggyBrands.data ?? []) : [],
        piggySignedIn && isUs ? (piggyCatalog.data ?? []) : [],
        bitrefillSupported ? (bitrefillMerchants.data ?? []) : [],
        cardsrelaySupported ? cardsrelayIn(cardsrelayMerchants.data ?? [], where) : [],
      ),
    [ctxEnabled, isUs, where, ctxMerchants.data, piggySignedIn, piggyBrands.data, piggyCatalog.data, bitrefillSupported, bitrefillMerchants.data, cardsrelaySupported, cardsrelayMerchants.data],
  );
  const orders = useMemo(
    () =>
      combineOrders(
        piggySignedIn ? (piggyOrders.data ?? []) : [],
        ctxSignedIn ? (ctxOrders.data ?? []) : [],
        bitrefillSupported ? (bitrefillOrders.data ?? []) : [],
        cardsrelaySignedIn ? (cardsrelayOrders.data ?? []) : [],
      ),
    [piggySignedIn, piggyOrders.data, ctxSignedIn, ctxOrders.data, bitrefillSupported, bitrefillOrders.data, cardsrelaySignedIn, cardsrelayOrders.data],
  );

  const failed = [
    ctxEnabled && isUs && ctxMerchants.isError ? { provider: t("giftCards.ctxName"), message: companyMessage(ctxMerchants.error, t("giftCards.ctx.providerError")), retry: ctxMerchants.refetch } : null,
    piggySignedIn && isUs && piggyBrands.isError ? { provider: t("giftCards.piggyName"), message: companyMessage(piggyBrands.error, t("giftCards.providerError")), retry: piggyBrands.refetch } : null,
    bitrefillSupported && bitrefillMerchants.isError
      ? { provider: t("giftCards.bitrefillName"), message: companyMessage(bitrefillMerchants.error, t("giftCards.bitrefill.providerError")), retry: bitrefillMerchants.refetch }
      : null,
    cardsrelaySupported && cardsrelayMerchants.isError
      ? { provider: t("giftCards.cardsrelayName"), message: companyMessage(cardsrelayMerchants.error, t("giftCards.cardsrelay.providerError")), retry: cardsrelayMerchants.refetch }
      : null,
  ].filter((f) => f !== null);

  const loading =
    (ctxEnabled && isUs && ctxMerchants.isPending) ||
    (piggySignedIn && isUs && piggyBrands.isPending) ||
    (bitrefillSupported && bitrefillMerchants.isPending) ||
    (cardsrelaySupported && cardsrelayMerchants.isPending);
  const catalogReady = !loading && !failed.length && (!piggySupported || !isUs || piggyAccount.isSuccess);
  useEffect(() => {
    if (catalogReady) migrateGiftFavorites(giftFavoritesKey(walletId, network.dirName, where), merchants, bitrefillMerchants.data ?? []);
  }, [catalogReady, walletId, network.dirName, where, merchants, bitrefillMerchants.data]);

  const account = (query: { isPending: boolean }, signedIn: boolean): AskedSeller["account"] => (signedIn ? "signedIn" : query.isPending ? "reading" : "signedOut");
  const asked: Record<ProviderId, AskedSeller> = {
    piggy: { on: piggyOn, agreed: agreed.piggy, account: account(piggyAccount, piggySignedIn), ordersRead: piggyOrders.isSuccess },
    ctx: { on: ctxOn, agreed: agreed.ctx, account: account(ctxAccount, ctxSignedIn), ordersRead: ctxOrders.isSuccess },
    // Its orders need no account.
    bitrefill: { on: bitrefillOn, agreed: agreed.bitrefill, account: "signedIn", ordersRead: bitrefillOrders.isSuccess },
    cardsrelay: { on: cardsrelayOn, agreed: agreed.cardsrelay, account: account(cardsrelayAccount, cardsrelaySignedIn), ordersRead: cardsrelayOrders.isSuccess },
  };

  return {
    asked,
    /** Some seller is on, agreed to or not. */
    on: piggyOn || ctxOn || bitrefillOn || cardsrelayOn,
    piggySupported,
    ctxEnabled,
    bitrefillSupported,
    cardsrelaySupported,
    piggySignedIn,
    /** PiggyCards sells here once signed in: it lists US cards only. */
    piggyJoinable: piggySupported && !piggySignedIn && isUs,
    /** The directory's gift card stores are US ones: with another country chosen only a seller's own list counts. */
    storesSellCards: isUs,
    ctxSignedIn,
    bitrefillSignedIn,
    cardsrelaySignedIn,
    piggyAccount,
    piggyStored,
    ctxAccount,
    bitrefillAccount,
    cardsrelayAccount,
    merchants,
    loading,
    failed,
    piggyCatalogReady: !piggySignedIn || piggyCatalog.isFetched,
    piggyBrandsState: !piggySignedIn || !isUs || piggyBrands.data ? ("read" as const) : piggyBrands.isFetching || piggyBrands.isPending ? ("loading" as const) : ("failed" as const),
    orders,
    // An account not read yet may have cards: none are said to be missing before it answered.
    ordersLoading:
      (piggySupported && piggyAccount.isPending) ||
      (ctxEnabled && ctxAccount.isPending) ||
      (cardsrelaySupported && cardsrelayAccount.isPending) ||
      (piggySignedIn && piggyOrders.isPending) || (ctxSignedIn && ctxOrders.isPending) || (bitrefillSupported && bitrefillOrders.isPending) || (cardsrelaySignedIn && cardsrelayOrders.isPending),
    // Only the wallet's keys open the accounts and the orders: without them every read fails, cards or not, and
    // what was read before can't be opened.
    ordersSealed: keyless,
    ordersError:
      (piggySignedIn && piggyOrders.isError ? orderMessage(piggyOrders.error, t("giftCards.providerError")) : null) ??
      (ctxSignedIn && ctxOrders.isError ? orderMessage(ctxOrders.error, t("giftCards.ctx.providerError")) : null) ??
      (bitrefillSupported && bitrefillOrders.isError ? orderMessage(bitrefillOrders.error, t("giftCards.bitrefill.providerError")) : null) ??
      (cardsrelaySignedIn && cardsrelayOrders.isError ? orderMessage(cardsrelayOrders.error, t("giftCards.cardsrelay.providerError")) : null),
  };
}

export type GiftCatalog = ReturnType<typeof useGiftCatalog>;

const forgetAsked = () => ui.set({ giftOrder: null });

const activeOrder = (order: UnifiedOrder): ActiveOrder => ({
  provider: order.provider,
  id: order.id,
  preview: { merchantName: order.merchantName, cents: order.cents, currency: order.currency },
});

/** The order open in a pane, dropped (with its cached voucher) when its provider signs out or
 * switches accounts. */
function useActiveOrder(catalog: GiftCatalog, walletId: string) {
  const client = useQueryClient();
  const [active, setActive] = useState<ActiveOrder | null>(null);
  const piggyEmail = catalog.piggySignedIn && catalog.piggyAccount.data?.kind === "signedIn" ? catalog.piggyAccount.data.email : null;
  const ctxEmail = catalog.ctxSignedIn && catalog.ctxAccount.data?.kind === "signedIn" ? catalog.ctxAccount.data.email : null;
  const prevPiggy = useRef(piggyEmail);
  const prevCtx = useRef(ctxEmail);
  const prevBitrefill = useRef(catalog.bitrefillSignedIn);
  const cardsrelayEmail = catalog.cardsrelaySignedIn && catalog.cardsrelayAccount.data?.kind === "signedIn" ? catalog.cardsrelayAccount.data.email : null;
  const prevCardsrelay = useRef(cardsrelayEmail);
  useEffect(() => {
    if (prevCardsrelay.current === cardsrelayEmail) return;
    prevCardsrelay.current = cardsrelayEmail;
    setActive((cur) => (cur?.provider === "cardsrelay" ? null : cur));
    client.removeQueries({ queryKey: ["cardsrelayGiftCards", walletId, "detail"] });
  }, [cardsrelayEmail, walletId, client]);
  useEffect(() => {
    if (prevPiggy.current === piggyEmail) return;
    prevPiggy.current = piggyEmail;
    setActive((cur) => (cur?.provider === "piggy" ? null : cur));
    client.removeQueries({ queryKey: ["giftCards", walletId, "detail"] });
  }, [piggyEmail, walletId, client]);
  useEffect(() => {
    if (prevCtx.current === ctxEmail) return;
    prevCtx.current = ctxEmail;
    setActive((cur) => (cur?.provider === "ctx" ? null : cur));
    client.removeQueries({ queryKey: ["ctxGiftCards", walletId, "detail"] });
  }, [ctxEmail, walletId, client]);
  useEffect(() => {
    if (prevBitrefill.current && !catalog.bitrefillSignedIn) {
      setActive((cur) => (cur?.provider === "bitrefill" ? null : cur));
      client.removeQueries({ queryKey: ["bitrefillGiftCards", walletId, "detail"] });
    }
    prevBitrefill.current = catalog.bitrefillSignedIn;
  }, [catalog.bitrefillSignedIn, walletId, client]);
  useEffect(() => {
    if (forgetSignedOutOrders(client, walletId, { piggy: catalog.piggySignedIn, ctx: catalog.ctxSignedIn, cardsrelay: catalog.cardsrelaySignedIn }, active?.provider ?? null)) setActive(null);
  }, [client, walletId, catalog.piggySignedIn, catalog.ctxSignedIn, catalog.cardsrelaySignedIn, active?.provider]);
  const visible =
    active && ((active.provider === "piggy" && catalog.piggySignedIn) || (active.provider === "ctx" && catalog.ctxSignedIn) || (active.provider === "bitrefill" && catalog.bitrefillSupported) || (active.provider === "cardsrelay" && catalog.cardsrelaySignedIn)) ? active : null;
  const created = (order: ActiveOrder) => {
    setActive(order);
    void client.invalidateQueries({ queryKey: [QUERY_ROOT[order.provider], walletId, "orders"] });
  };
  return { active: visible, setActive, created };
}

// ------------------------------------------------------------------ accounts

function AccountReadError({ name, message, fetching, retry }: { name: string; message: string; fetching: boolean; retry: () => void }) {
  const t = useT();
  return (
    <div className="card-l1 gift-panel form-stack">
      <h3>{name}</h3>
      <p className="form-problem" role="alert">
        {message}
      </p>
      <div className="gift-actions">
        <DashButton variant="tintedBlue" size="small" disabled={fetching} onClick={retry}>
          {t("giftCards.retry")}
        </DashButton>
      </div>
    </div>
  );
}

/** Refetches enabled providers that are signed in or stuck in `canSignIn` when Accounts opens,
 * once per provider per opening (retrying once if an in-flight read settles into `canSignIn`). */
export function refreshGiftAccountsOnOpen(
  c: Pick<
    GiftCatalog,
    "piggySupported" | "ctxEnabled" | "bitrefillSupported" | "cardsrelaySupported" | "piggyAccount" | "ctxAccount" | "bitrefillAccount" | "cardsrelayAccount"
  >,
  handled: Set<ProviderId>,
  inFlightAtOpen: Set<ProviderId>,
) {
  const entries: [ProviderId, boolean, { data?: { kind: string }; isFetching: boolean; refetch: () => unknown }][] = [
    ["piggy", c.piggySupported, c.piggyAccount],
    ["ctx", c.ctxEnabled, c.ctxAccount],
    ["bitrefill", c.bitrefillSupported, c.bitrefillAccount],
    ["cardsrelay", c.cardsrelaySupported, c.cardsrelayAccount],
  ];
  for (const [id, enabled, query] of entries) {
    if (!enabled || handled.has(id)) continue;
    if (query.isFetching) {
      inFlightAtOpen.add(id);
      continue;
    }
    const kind = query.data?.kind;
    if (inFlightAtOpen.has(id)) {
      handled.add(id);
      if (kind === "canSignIn") void query.refetch();
      continue;
    }
    handled.add(id);
    if (kind === "signedIn" || kind === "canSignIn") void query.refetch();
  }
}

/** Each provider's account: sign in, sign out, switch. */
export function GiftAccountsSheet({ wallet, catalog, onClose, returnFocus }: { wallet: WalletSummary; catalog: GiftCatalog; onClose: () => void; returnFocus?: () => HTMLElement | null }) {
  const t = useT();
  const { walletId } = wallet;
  const c = catalog;
  const refreshState = useRef<{ walletId: string; done: Set<ProviderId>; waiting: Set<ProviderId> }>({
    walletId,
    done: new Set(),
    waiting: new Set(),
  });
  if (refreshState.current.walletId !== walletId) {
    refreshState.current = { walletId, done: new Set(), waiting: new Set() };
  }
  useEffect(() => {
    refreshGiftAccountsOnOpen(c, refreshState.current.done, refreshState.current.waiting);
  }, [
    walletId,
    c.piggySupported,
    c.piggyAccount.isFetching,
    c.piggyAccount.data?.kind,
    c.ctxEnabled,
    c.ctxAccount.isFetching,
    c.ctxAccount.data?.kind,
    c.bitrefillSupported,
    c.bitrefillAccount.isFetching,
    c.bitrefillAccount.data?.kind,
    c.cardsrelaySupported,
    c.cardsrelayAccount.isFetching,
    c.cardsrelayAccount.data?.kind,
  ]);
  return (
    <Sheet title={t("giftCards.accounts")} width="medium" testId="gift-accounts-drawer" returnFocus={returnFocus} onClose={onClose}>
      <div className="gift-accounts-sheet">
        {c.ordersSealed && (
          <p className="field-hint" role="status" data-testid="gift-accounts-sealed">
            {t("giftCards.keysFirst")}
          </p>
        )}
        {c.piggySupported && c.piggyAccount.data && !c.ordersSealed && <PiggyAccountPanel walletId={walletId} status={c.piggyAccount.data} stored={c.piggyStored.data ?? []} />}
        {c.piggySupported && c.piggyAccount.isError && !c.ordersSealed && (
          <AccountReadError name={t("giftCards.piggyName")} message={companyMessage(c.piggyAccount.error, t("giftCards.providerError"))} fetching={c.piggyAccount.isFetching} retry={() => void c.piggyAccount.refetch()} />
        )}
        {c.ctxEnabled && c.ctxAccount.data && !c.ordersSealed && <CtxAccountPanel walletId={walletId} status={c.ctxAccount.data} />}
        {c.ctxEnabled && c.ctxAccount.isError && !c.ordersSealed && (
          <AccountReadError name={t("giftCards.ctxName")} message={companyMessage(c.ctxAccount.error, t("giftCards.ctx.providerError"))} fetching={c.ctxAccount.isFetching} retry={() => void c.ctxAccount.refetch()} />
        )}
        {c.bitrefillSupported && c.bitrefillAccount.data && !c.ordersSealed && <BitrefillAccountPanel walletId={walletId} status={c.bitrefillAccount.data} />}
        {c.bitrefillSupported && c.bitrefillAccount.isError && !c.ordersSealed && (
          <AccountReadError
            name={t("giftCards.bitrefillName")}
            message={companyMessage(c.bitrefillAccount.error, t("giftCards.bitrefill.providerError"))}
            fetching={c.bitrefillAccount.isFetching}
            retry={() => void c.bitrefillAccount.refetch()}
          />
        )}
        {c.cardsrelaySupported && c.cardsrelayAccount.data && !c.ordersSealed && <CardsRelayAccountPanel walletId={walletId} status={c.cardsrelayAccount.data} />}
        {c.cardsrelaySupported && c.cardsrelayAccount.isError && !c.ordersSealed && (
          <AccountReadError
            name={t("giftCards.cardsrelayName")}
            message={companyMessage(c.cardsrelayAccount.error, t("giftCards.cardsrelay.providerError"))}
            fetching={c.cardsrelayAccount.isFetching}
            retry={() => void c.cardsrelayAccount.refetch()}
          />
        )}
      </div>
    </Sheet>
  );
}

// ------------------------------------------------------------------ buying

/** Buying one merchant's gift card, from its card in Stores: the purchase, then the order it made.
 * A window shows it beside the list; a phone covers the list with it. */
export function GiftBuyPane({
  wallet,
  network,
  merchant,
  onClose,
  onOtherStore,
  details,
  signInOffers,
}: {
  wallet: WalletSummary;
  network: NetworkInfo;
  merchant: UnifiedMerchant;
  onClose: () => void;
  onOtherStore?: () => void;
  /** Where the merchant is, under its purchase (Stores' directory). */
  details?: ReactNode;
  /** Sellers one sign-in away, from the directory (PurchasePane). */
  signInOffers?: readonly { provider: "piggy" }[] | null;
}) {
  const catalog = useGiftCatalog(wallet, network);
  const { active, setActive, created } = useActiveOrder(catalog, wallet.walletId);
  const country = useGiftCountry();
  const [openedIn] = useState(country);
  // The catalog may re-read while buying: the newest copy of this merchant, else the one chosen. Another
  // country's card, or one in another currency that took its name's key meanwhile, is a different card.
  const current = (country === openedIn && catalog.merchants.find((m) => m.key === merchant.key && m.currency === merchant.currency)) || merchant;
  if (active)
    return (
      <OrderPane
        key={`${active.provider}:${active.id}`}
        walletId={wallet.walletId}
        provider={active.provider}
        orderId={active.id}
        preview={active.preview}
        initialPiggyOrder={active.initialPiggyOrder}
        initialCtxOrder={active.initialCtxOrder}
        initialBitrefillOrder={active.initialBitrefillOrder}
        initialCardsRelayOrder={active.initialCardsRelayOrder}
        network={network}
        merchants={catalog.merchants}
        piggySignedIn={catalog.piggySignedIn}
        piggyCatalogReady={catalog.piggyCatalogReady}
        onClose={onClose}
        onBuyAgain={() => setActive(null)}
        onOtherStore={onOtherStore}
      />
    );
  return (
    <PurchasePane
      key={current.key}
      merchant={current}
      wallet={wallet}
      network={network}
      piggyCatalogReady={catalog.piggyCatalogReady}
      ctxAccount={catalog.ctxAccount.data ?? null}
      piggyAccount={catalog.piggyAccount.data ?? null}
      piggyStored={catalog.piggyStored.data ?? []}
      bitrefillAccount={catalog.bitrefillAccount.data ?? null}
      cardsrelayAccount={catalog.cardsrelayAccount.data ?? null}
      onClose={onClose}
      onOrderCreated={created}
      details={details}
      signInOffers={signInOffers}
      piggyBrandsState={catalog.piggyBrandsState}
    />
  );
}

// ------------------------------------------------------------------ my gift cards

/** Why a card asked for by its payment is not shown, and the way on. The card stays asked for. */
function AskedCardNotice({ text, action, onAction }: { text: string; action: string; onAction: () => void }) {
  return (
    <div className="gift-banner" role="status" data-testid="gift-asked-notice">
      <p>{text}</p>
      <DashButton variant="tintedBlue" size="small" onClick={onAction}>
        {action}
      </DashButton>
    </div>
  );
}

/** The cards bought, newest first, each opening its voucher (and "Buy again" its purchase); the
 * providers' accounts behind Accounts. With every provider off, the way to turn them on. */
export function MyGiftCards({ wallet, network, onBack, onOtherStore }: { wallet: WalletSummary; network: NetworkInfo; onBack: () => void; onOtherStore?: () => void }) {
  const t = useT();
  const catalog = useGiftCatalog(wallet, network);
  const { active, setActive } = useActiveOrder(catalog, wallet.walletId);
  const providerName = useProviderName();
  const [accounts, setAccounts] = useState(false);
  const [again, setAgain] = useState<UnifiedMerchant | null>(null);
  const accountsButton = useRef<HTMLButtonElement>(null);
  const { sellers, missing, none } = useGiftSellers(network);
  const [refused, setRefused] = useState(false);
  const compact = useCompact();
  const { walletId } = wallet;
  const c = catalog;
  // A payment in Activity asks for the card it bought: it opens once its order is listed, over whatever was left open
  // here, after an agreement or a sign-in when its seller needs one.
  const asked = useUi((s) => s.giftOrder);
  const askedOrder = asked && c.orders.find((o) => o.provider === asked.seller && o.id === asked.id);
  const step = asked && askedCard(!!askedOrder, c.asked[asked.seller]);
  const unagreed = asked !== null && !c.asked[asked.seller].agreed;
  useEffect(() => {
    if (!asked) return;
    // Never the code of another card in its place, at a till.
    setActive(null);
    setAgain(null);
    if (unagreed) setRefused(false);
  }, [asked]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (step === "signIn") setAccounts(true);
    if (step === "open" && askedOrder) {
      setAccounts(false);
      setActive(activeOrder(askedOrder));
    }
    if (step === "open") forgetAsked();
  }, [step, askedOrder, setActive]);
  // Shown again (after an order, say): the CTX `Payment` retry runs once, so a report that is due
  // goes now and a sent order moves on without waiting out the retry's timer.
  useEffect(() => kickCtxPaymentRetry(walletId, network.dirName), [walletId, network.dirName]);

  const off = step === "off" && (
    <AskedCardNotice text={t("giftCards.sellerOff", { provider: providerName(asked!.seller) })} action={t("giftCards.openSettings")} onAction={openGiftCardSettings} />
  );
  if (off && (!c.on || none)) return off;
  if (!c.on)
    return (
      <div className="gift-banner" data-testid="gift-unavailable">
        <p>{t(network.kind === "testnet" ? "giftCards.unavailableCardsRelay" : "giftCards.unavailable")}</p>
        <DashButton variant="tintedBlue" size="small" onClick={openGiftCardSettings}>
          {t("giftCards.openSettings")}
        </DashButton>
      </div>
    );

  // A card bought from a seller not agreed to can't be read: it asks rather than leave the card out.
  const asking = !off && missing && (none || !refused) && (
    <GiftServicesSheet
      sellers={sellers}
      onAgreed={() => undefined}
      onClose={() => {
        if (unagreed) forgetAsked();
        if (none) onBack();
        else setRefused(true);
      }}
    />
  );
  if (none) return asking;

  const anySignedIn = c.piggySignedIn || c.ctxSignedIn || c.bitrefillSignedIn || c.cardsrelaySignedIn;
  if (again)
    return (
      <div className="gift-body has-detail">
        <GiftBuyPane wallet={wallet} network={network} merchant={again} onClose={() => setAgain(null)} onOtherStore={onOtherStore} />
      </div>
    );
  // The providers' accounts: a toolbar button in the window; on a phone a row of its own under the cards.
  const accountsToggle = (
    <ActionOnPhone
      ref={accountsButton}
      variant="tintedGray"
      size="small"
      className="gift-accounts-btn"
      icon="person"
      tone="gray"
      label={t("giftCards.accounts")}
      aria-haspopup="dialog"
      data-testid="gift-accounts-toggle"
      onClick={() => setAccounts(true)}
    >
      <span className={`gift-status-dot${anySignedIn ? " is-active" : ""}`} aria-hidden="true" />
      {t("giftCards.accounts")}
    </ActionOnPhone>
  );
  return (
    <div className="gift-layout" data-testid="gift-cards">
      {!compact && (
        <div className="gift-toolbar">
          <div className="gift-toolbar-controls">{accountsToggle}</div>
        </div>
      )}
      {asking}
      {off}
      {step === "missing" && (
        <AskedCardNotice text={t("giftCards.notInAccount", { provider: providerName(asked!.seller) })} action={t("giftCards.accounts")} onAction={() => setAccounts(true)} />
      )}
      {accounts && <GiftAccountsSheet wallet={wallet} catalog={c} onClose={() => {
            // Closed instead of signing in: the card is no longer asked for.
            if (step === "signIn") forgetAsked();
            setAccounts(false);
          }} returnFocus={() => accountsButton.current} />}
      <div className={`gift-body${active ? " has-detail" : ""}`}>
        <div className="gift-list-pane">
          {c.ordersLoading && !c.ordersSealed && c.orders.length === 0 && <LoadingState testId="gift-orders-loading" text={t("giftCards.loadingOrder")} />}
          {c.ordersSealed ? (
            <p className="field-hint" role="status" data-testid="gift-orders-sealed">
              {t("giftCards.keysFirst")}
            </p>
          ) : (
            c.ordersError && (
              <p className="form-problem" role="alert">
                {c.ordersError}
              </p>
            )
          )}
          {!off && step !== "missing" && !c.ordersLoading && !c.ordersError && !c.ordersSealed && c.orders.length === 0 && <EmptyState title={t("giftCards.noCards")} testId="gift-orders-empty" />}
          {c.orders.length > 0 && !c.ordersSealed && (
            <ul className="gift-orders-list" data-testid="gift-orders-list">
              {c.orders.map((order) => {
                const selected = active?.provider === order.provider && active.id === order.id;
                const matched = findMerchantForOrder(order.merchantName, c.merchants);
                const expired =
                  !order.hasTxid && !order.paymentUnknown && (!order.statusHint || order.statusHint === "awaitingPayment") && (order.expiresAt === 0 || order.expiresAt * 1000 <= Date.now());
                const formatted = order.cents !== null ? formatMoney(order.cents, order.currency) : null;
                return (
                  <li key={order.key}>
                    <button
                      type="button"
                      className={`gift-order-row${selected ? " is-selected" : ""}`}
                      aria-pressed={selected}
                      data-testid={`gift-order-${order.id}`}
                      onClick={() => {
                        forgetAsked();
                        setActive(activeOrder(order));
                      }}
                    >
                      {matched ? (
                        <MerchantLogo walletId={walletId} networkDir={network.dirName} merchant={matched} piggySignedIn={c.piggySignedIn} piggyCatalogReady={c.piggyCatalogReady} />
                      ) : (
                        <span className={`gift-logo-tile is-fallback tone-${monogramTone(order.merchantName)}`} aria-hidden="true">
                          {merchantInitials(order.merchantName)}
                        </span>
                      )}
                      <span className="gift-order-row-main">
                        <span className="gift-order-row-title">{order.merchantName}</span>
                        <ProviderIdentity provider={order.provider} />
                        <span className="gift-order-row-sub">
                          {expired ? `${t("giftCards.expiredStatus")} · ` : order.statusHint ? `${t(`giftCards.status.${order.statusHint}`)} · ` : ""}
                          <span className="mono">{order.id}</span>
                        </span>
                      </span>
                      <span className="gift-order-row-end">
                        {formatted !== null && (
                          <span className="gift-order-row-amount">{formatted}</span>
                        )}
                        <span className="gift-order-row-chevron" aria-hidden="true">
                          ›
                        </span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
          {compact && (
            <ul className="ph-group gift-accounts-group" role="list">
              <li>{accountsToggle}</li>
            </ul>
          )}
        </div>
        {active && (
          <OrderPane
            key={`${active.provider}:${active.id}`}
            walletId={walletId}
            provider={active.provider}
            orderId={active.id}
            preview={active.preview}
            initialPiggyOrder={active.initialPiggyOrder}
            initialCtxOrder={active.initialCtxOrder}
            initialBitrefillOrder={active.initialBitrefillOrder}
            initialCardsRelayOrder={active.initialCardsRelayOrder}
            network={network}
            merchants={c.merchants}
            piggySignedIn={c.piggySignedIn}
            piggyCatalogReady={c.piggyCatalogReady}
            onClose={() => setActive(null)}
            onBuyAgain={(merchantKey) => {
              const m = c.merchants.find((x) => x.key === merchantKey);
              setActive(null);
              if (m) setAgain(m);
            }}
            onOtherStore={onOtherStore}
          />
        )}
      </div>
    </div>
  );
}
