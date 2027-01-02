import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { companyMessage } from "../../api/errorText";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { isAppError, type Backend } from "../../api/backend";
import type { BitrefillAccount, BitrefillOrder, CardsRelayAccount, CardsRelayNetwork, CardsRelayOrder, CtxAccount, CtxOrder, GiftAccount, GiftOrder, GiftStoredAccount, NetworkInfo, WalletSummary } from "../../api/generated/types";
import { useCompact } from "../../app/layout";
import { useBackend, usePlainSpendable } from "../../api/queries";
import { useBackHandler } from "../../app/navigation";
import { ActionBar } from "../../components/ActionBar";
import { Stepper } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { LoadingState } from "../../components/history";
import { useSheetDrag } from "../../components/sheetDrag";
import { useRateCurrencies, useRates } from "../../fiat/rates";
import { MINUS } from "../../format/amount";
import { useT } from "../../i18n";
import { FormField } from "../pay/form";
import { useGiftCountry } from "./country";
import { FavoriteStar } from "./FavoriteStar";
import { coveredWith, useShieldedReach, useShieldedWaiting } from "./funding";
import { cardsrelayNetwork, useShieldedPaysWhole } from "./shieldedInvoice";
import { InsufficientNote } from "./InsufficientNote";
import { MerchantLogo } from "./MerchantLogo";
import { TextRow } from "./RedeemCard";
import { merchantProviders, ProviderIdentity, ProviderPicker, QuoteProviderRow, useProviderName, WorksIn, type Seller } from "./ProviderIdentity";
import { SellerStepSheet } from "./SellerStepSheet";
import {
  accountsFirst,
  alsoAt,
  asSeveralCards,
  amountProblem,
  cardCountry,
  CARDSRELAY_CURRENCY_CHANGED,
  CARDSRELAY_PRICE_CHANGED,
  cardsrelayBySaving,
  cardsMoney,
  cardsrelayTexts,
  chipMoney,
  computeDiscountBreakdown,
  estimateDuffs,
  formatDiscountBps,
  formatMoney,
  formatPlainAmount,
  mostCards,
  offerForCards,
  parseCents,
  pickOffersForAmount,
  presetAmountsForRange,
  providerCatalogs,
  PIGGY_FEWER_LEFT,
  quoteBlocker,
  quotedShortfall,
  resolveAmountOptions,
  savingsCents,
  shortfall,
  type ProviderId,
  type ProviderOffer,
  type Shortfall,
  type UnifiedMerchant,
  sellerFor,
  withAccount,
  type NoPrice,
} from "./model";

/** How long the purchase waits for every seller's prices before it shows what it has: drawn once, it stays put. */
const PRICES_WAIT_MS = 2_000;

/** A row's value that is not known yet. */
const NO_VALUE = "—";

/** Keeps the line of the note to come. */
const NO_NOTE = "\u00a0";

const REFUSALS = {
  ctx: { message: "CTX refused access. Sign in again.", key: "ctxGiftCards" },
  piggy: { message: "PiggyCards refused access. Check your code or sign in again.", key: "giftCards" },
  cardsrelay: { message: "CardsRelay refused access. Sign in again.", key: "cardsrelayGiftCards" },
} as const;

const PROVIDER_ERROR = {
  ctx: "giftCards.ctx.providerError",
  piggy: "giftCards.providerError",
  bitrefill: "giftCards.bitrefill.providerError",
  cardsrelay: "giftCards.cardsrelay.providerError",
} as const;

export interface CreatedOrder {
  provider: ProviderId;
  id: string;
  preview: { merchantName: string; cents: number; currency?: string };
  initialPiggyOrder?: GiftOrder;
  initialCtxOrder?: CtxOrder;
  initialBitrefillOrder?: BitrefillOrder;
  initialCardsRelayOrder?: CardsRelayOrder;
}

/** Places the order with the provider of the offer the quote shows, and only that provider: `quantity` cards of `cents`
 * each where it sells several at once (`mostCards`). */
export async function placeGiftOrder(
  b: Backend,
  walletId: string,
  chosen: ProviderOffer,
  cents: number,
  merchantName: string,
  guestEmail: string,
  network: CardsRelayNetwork = "core",
  quantity = 1,
): Promise<CreatedOrder> {
  if (chosen.provider === "ctx") {
    const order = await b.ctxGiftCardPurchase(walletId, chosen.merchantId, cents);
    return { provider: "ctx", id: order.id, preview: { merchantName, cents, currency: "USD" }, initialCtxOrder: order };
  }
  if (chosen.provider === "cardsrelay") {
    const order = await b.cardsrelayGiftCardPurchase(walletId, chosen.merchantId, merchantName, cents, chosen.currency, chosen.discountBps, network);
    return { provider: "cardsrelay", id: order.id, preview: { merchantName, cents, currency: chosen.currency }, initialCardsRelayOrder: order };
  }
  if (chosen.provider === "bitrefill") {
    const isGuest = !chosen.accountSignedIn;
    const order = await b.bitrefillGiftCardPurchase(walletId, {
      merchantId: chosen.merchantId,
      merchantName,
      currency: chosen.currency,
      packageValue: chosen.packageValue,
      faceMinor: cents,
      paymentMinor: chosen.paymentCents,
      email: isGuest ? guestEmail.trim() : null,
      guest: isGuest,
    });
    return {
      provider: "bitrefill",
      id: order.id,
      preview: { merchantName, cents, currency: chosen.currency },
      initialBitrefillOrder: order,
    };
  }
  const order = await b.giftCardCreateOrder(walletId, chosen.brandId, chosen.productId, cents, quantity);
  return { provider: "piggy", id: order.id, preview: { merchantName, cents: cents * quantity, currency: "USD" }, initialPiggyOrder: order };
}

/** Failed, or asked again after its first read failed: what the catalogue says of it is no price to buy at. */
const unansweredYet = (q: { isError: boolean; data: unknown; errorUpdateCount: number } | undefined) =>
  q !== undefined && (q.isError || (q.data === undefined && q.errorUpdateCount > 0));

export function PurchasePane({
  merchant,
  wallet,
  network,
  piggyCatalogReady,
  ctxAccount,
  piggyAccount,
  piggyStored,
  bitrefillAccount,
  cardsrelayAccount,
  onClose,
  onOrderCreated,
  details,
  signInOffers = [],
  piggyBrandsState = "read",
}: {
  merchant: UnifiedMerchant;
  wallet: WalletSummary;
  network: NetworkInfo;
  piggyCatalogReady: boolean;
  ctxAccount: CtxAccount | null;
  piggyAccount: GiftAccount | null;
  piggyStored: readonly GiftStoredAccount[];
  bitrefillAccount: BitrefillAccount | null;
  cardsrelayAccount: CardsRelayAccount | null;
  onClose: () => void;
  onOrderCreated: (created: CreatedOrder) => void;
  /** Where the merchant is (its places, directions), under the purchase. */
  details?: ReactNode;
  /** A seller one sign-in away (PiggyCards before its account, on mainnet), listed with the live
   * ones; its price shows once signed in (the directory's figure can be stale). */
  signInOffers?: readonly { provider: "piggy" }[] | null;
  /** Whether PiggyCards' shops are known: just signed in to, it is not in `merchant` before they are. */
  piggyBrandsState?: "read" | "loading" | "failed";
}) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const compact = useCompact();
  const pane = useRef<HTMLElement>(null);
  // On a phone the merchant covers the list as a page of its own: back returns to the merchants.
  useBackHandler(true, onClose, { page: true });
  // The purchase page behaves like a phone sheet at its scroll origin: a downward swipe dismisses
  // it, while fields and content that has been scrolled down keep their own touch gestures.
  useSheetDrag(pane, compact, true, onClose, {
    backdrop: false,
    scrollRootSelector: ".page",
    transformChildren: true,
  });
  const networkDir = network.dirName;
  const spendable = usePlainSpendable(wallet.walletId);
  const ratesOn = useRates().data?.settings.enabled === true;
  const rates = useRateCurrencies(ratesOn).data;
  const ctxSignedIn = ctxAccount?.kind === "signedIn";
  const piggySignedIn = piggyAccount?.kind === "signedIn";
  const bitrefillSignedIn = bitrefillAccount?.kind === "signedIn";
  const cardsrelaySignedIn = cardsrelayAccount?.kind === "signedIn";
  const signedIn = useMemo(
    () => ({ ctx: ctxSignedIn, piggy: piggySignedIn, bitrefill: bitrefillSignedIn, cardsrelay: cardsrelaySignedIn }),
    [ctxSignedIn, piggySignedIn, bitrefillSignedIn, cardsrelaySignedIn],
  );
  const currency = merchant.currency || "USD";
  const country = useGiftCountry();

  const defaultGuestEmail = bitrefillAccount?.guestEmail ?? "";
  const [guestEmail, setGuestEmail] = useState(defaultGuestEmail);
  const guestEmailTouched = useRef(false);
  useEffect(() => {
    if (!guestEmailTouched.current && defaultGuestEmail) {
      setGuestEmail(defaultGuestEmail);
    }
  }, [defaultGuestEmail]);

  const refreshAccountOnRefusal = (provider: "ctx" | "piggy" | "cardsrelay", error: unknown) => {
    const { message, key } = REFUSALS[provider];
    if (isAppError(error) && error.message === message) {
      void client.invalidateQueries({ queryKey: [key, wallet.walletId, "account"] });
    }
  };

  const ctxDetailQueries = useQueries({
    queries: merchant.ctxOffers.map((listing) => ({
      queryKey: ["ctxGiftCards", wallet.walletId, "merchant", listing.id] as const,
      queryFn: () => b.ctxGiftCardMerchant(wallet.walletId, listing.id).catch((error: unknown) => {
        refreshAccountOnRefusal("ctx", error);
        throw error;
      }),
      enabled: ctxSignedIn,
      staleTime: 60_000,
      retry: false,
    })),
  });

  const cardsrelayDetailQueries = useQueries({
    queries: merchant.cardsrelayOffers.map((listing) => ({
      queryKey: ["cardsrelayGiftCards", networkDir, "merchant", listing.id, listing.currency] as const,
      queryFn: () => b.cardsrelayGiftCardMerchant(listing.id, listing.name),
      staleTime: 60_000,
      retry: false,
    })),
  });

  const piggyProducts = useQuery({
    queryKey: ["giftCards", wallet.walletId, "products", merchant.piggy?.brand.id],
    queryFn: () => b.giftCardProducts(wallet.walletId, merchant.piggy!.brand.id).catch((error: unknown) => {
      refreshAccountOnRefusal("piggy", error);
      throw error;
    }),
    enabled: merchant.piggy !== null && piggySignedIn,
    staleTime: 60_000,
    retry: false,
  });

  const bitrefillDetail = useQuery({
    queryKey: ["bitrefillGiftCards", wallet.walletId, "merchant", merchant.bitrefill?.id, currency],
    queryFn: () => b.bitrefillGiftCardMerchant(wallet.walletId, merchant.bitrefill!.id, currency),
    enabled: merchant.bitrefill !== null,
    staleTime: 60_000,
    retry: false,
  });

  const piggyFailed = merchant.piggy !== null && piggySignedIn && piggyProducts.isError;
  const failedCtxQuery = ctxSignedIn ? ctxDetailQueries.find((q) => q.isError) ?? null : null;
  const bitrefillFailed = merchant.bitrefill !== null && bitrefillDetail.isError;
  // A seller that fails has no price, but keeps the amounts it last said it sells: the page and what is chosen on it stay.
  const ctxListed = useMemo(
    () => (ctxSignedIn ? merchant.ctxOffers.map((listing, idx) => ctxDetailQueries[idx]?.data ?? listing) : merchant.ctxOffers),
    [ctxSignedIn, merchant.ctxOffers, ctxDetailQueries],
  );
  const ctxOffers = useMemo(
    () => (ctxSignedIn ? ctxListed.filter((_, idx) => !unansweredYet(ctxDetailQueries[idx])) : ctxListed),
    [ctxSignedIn, ctxListed, ctxDetailQueries],
  );
  const failedCardsrelayQuery = cardsrelayDetailQueries.find((q) => q.isError) ?? null;
  const [cardsrelayListed, cardsrelayOffers] = useMemo(() => {
    const each = merchant.cardsrelayOffers.map((listing, idx) => {
      const data = cardsrelayDetailQueries[idx]?.data;
      return data ? cardsrelayBySaving({ ...data, currency: listing.currency, hasLogo: listing.hasLogo, delayed: listing.delayed, countries: listing.countries }) : [listing];
    });
    return [each.flat(), each.filter((_, idx) => !unansweredYet(cardsrelayDetailQueries[idx])).flat()];
  }, [merchant.cardsrelayOffers, cardsrelayDetailQueries]);
  const productsListed = piggyProducts.data ?? null;
  const products = piggyFailed ? null : productsListed;
  const bitrefillListed = bitrefillDetail.data ?? null;
  const effectiveBitrefill = bitrefillFailed ? null : bitrefillListed;
  const comparingPiggy =
    merchant.piggy !== null && piggySignedIn && (piggyProducts.isPending || piggyProducts.isFetching);
  const comparingCtx =
    ctxSignedIn && ctxDetailQueries.some((q) => q.isPending || q.isFetching);
  const comparingBitrefill =
    merchant.bitrefill !== null && (bitrefillDetail.isPending || bitrefillDetail.isFetching);
  const comparingCardsrelay = cardsrelayDetailQueries.some((q) => q.isPending || q.isFetching);
  const comparingRates = comparingPiggy || comparingCtx || comparingBitrefill || comparingCardsrelay;
  // A seller that answers late would add amounts, a mode or a better default to a page in use.
  const pricesPending =
    piggyProducts.isLoading ||
    bitrefillDetail.isLoading ||
    ctxDetailQueries.some((q) => q.isLoading) ||
    cardsrelayDetailQueries.some((q) => q.isLoading) ||
    (merchant.ctxOffers.length > 0 && ctxAccount === null) ||
    (merchant.cardsrelayOffers.length > 0 && cardsrelayAccount === null) ||
    (merchant.bitrefill !== null && bitrefillAccount === null);
  const [settled, setSettled] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(true), PRICES_WAIT_MS);
    return () => window.clearTimeout(timer);
  }, []);
  if (!settled && !pricesPending) setSettled(true);

  const options = useMemo(
    () => resolveAmountOptions(ctxListed, productsListed, bitrefillListed, cardsrelayListed),
    [ctxListed, productsListed, bitrefillListed, cardsrelayListed],
  );
  const reads = [piggyProducts, bitrefillDetail, ...ctxDetailQueries, ...cardsrelayDetailQueries];
  const loading =
    !settled ||
    signInOffers === null ||
    (reads.some((q) => q.isLoading) && options.fixedValues.length === 0 && options.range === null);

  const hasFixed = options.fixedValues.length > 0;
  const hasRange = options.range !== null;
  const presets = useMemo(
    () =>
      options.range
        ? presetAmountsForRange(options.range.min, options.range.max).filter(
            (c) =>
              pickOffersForAmount(
                c,
                ctxListed,
                merchant.piggy?.brand.id ?? null,
                productsListed,
                signedIn,
                bitrefillListed,
                cardsrelayListed,
              ).length > 0,
          )
        : [],
    [options.range, ctxListed, merchant.piggy?.brand.id, productsListed, signedIn, bitrefillListed, cardsrelayListed],
  );
  const discounts = useMemo(
    () =>
      computeDiscountBreakdown(
        options,
        presets,
        ctxListed,
        merchant.piggy?.brand.id ?? null,
        productsListed,
        signedIn,
        bitrefillListed,
        cardsrelayListed,
      ),
    [options, presets, ctxListed, merchant.piggy?.brand.id, productsListed, signedIn, bitrefillListed, cardsrelayListed],
  );

  const [mode, setMode] = useState<"fixed" | "custom">(() => (hasFixed ? "fixed" : "custom"));
  const userPickedMode = useRef(false);
  const [fixedCents, setFixedValue] = useState<number | null>(null);
  const [customInput, setCustomValue] = useState("");
  // One amount at a time: a seller can answer that it no longer sells one, and no other amount steps in.
  const amountSet = useRef(false);
  const setFixedCents = (value: number) => {
    amountSet.current = true;
    setFixedValue(value);
    setCustomValue("");
  };
  const setCustomInput = (text: string) => {
    amountSet.current = true;
    setCustomValue(text);
    setFixedValue(null);
  };
  const [step, setStep] = useState<ProviderId | null>(null);
  const joinable = piggySignedIn || !piggyAccount ? [] : (signInOffers ?? []);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [quotedShort, setQuotedShort] = useState<Shortfall | null>(null);
  const working = useRef(false);

  useEffect(() => {
    if (hasFixed && !hasRange) {
      setMode("fixed");
    } else if (hasRange && !hasFixed) {
      setMode("custom");
    } else if (hasFixed && hasRange && !userPickedMode.current) {
      setMode(discounts.fixedMaxBps > discounts.rangeMaxBps ? "fixed" : "custom");
    }
  }, [hasFixed, hasRange, discounts.fixedMaxBps, discounts.rangeMaxBps]);

  useEffect(() => {
    if (mode !== "fixed" || loading) return;
    if (options.fixedValues.length === 1 && !amountSet.current) setFixedCents(options.fixedValues[0]);
    else if (fixedCents !== null && !options.fixedValues.includes(fixedCents)) setFixedValue(null);
  }, [mode, loading, options.fixedValues, fixedCents]);

  const activeMode = hasFixed && hasRange ? mode : hasFixed ? "fixed" : "custom";
  const cents = activeMode === "fixed" ? fixedCents : parseCents(customInput);

  const offersForOne = useMemo(() => {
    if (cents === null || cents <= 0) return [];
    return pickOffersForAmount(
      cents,
      ctxOffers,
      merchant.piggy?.brand.id ?? null,
      products,
      signedIn,
      effectiveBitrefill,
      cardsrelayOffers,
    );
  }, [cents, ctxOffers, merchant.piggy?.brand.id, products, signedIn, effectiveBitrefill, cardsrelayOffers]);
  const listedForOne = useMemo(() => {
    if (cents === null || cents <= 0) return [];
    return pickOffersForAmount(
      cents,
      ctxListed,
      merchant.piggy?.brand.id ?? null,
      productsListed,
      signedIn,
      bitrefillListed,
      cardsrelayListed,
    );
  }, [cents, ctxListed, merchant.piggy?.brand.id, productsListed, signedIn, bitrefillListed, cardsrelayListed]);

  const [preferredChoice, setPreferredChoice] = useState<{ key: string; provider: ProviderId } | null>(null);
  const preferredProvider = preferredChoice?.key === merchant.key ? preferredChoice.provider : null;
  const catalogs = useMemo(
    () => providerCatalogs(ctxOffers, products, effectiveBitrefill, cardsrelayOffers),
    [ctxOffers, products, effectiveBitrefill, cardsrelayOffers],
  );

  // How many cards of which value: another value starts at one again.
  const [wanted, setWanted] = useState<{ cents: number; count: number } | null>(null);
  useEffect(() => setWanted((w) => (w?.cents === cents ? w : null)), [cents]);
  const maxCards = cents === null ? 1 : Math.max(1, ...listedForOne.map((o) => mostCards(o, cents)));
  const cards = wanted !== null && wanted.cents === cents ? Math.min(wanted.count, maxCards) : 1;
  const offers = useMemo(
    () => (cents === null ? offersForOne : offersForOne.map((o) => offerForCards(o, cards, cents, products))),
    [offersForOne, cards, cents, products],
  );
  const sellsAsMany = (o: ProviderOffer) => cents !== null && mostCards(o, cents) >= cards;
  const accounts = { ctx: ctxAccount, piggy: piggyAccount, bitrefill: bitrefillAccount, cardsrelay: cardsrelayAccount };
  const signInNeeded = (p: ProviderId) => p !== "bitrefill" && accounts[p] !== null && !signedIn[p];
  const accountUnread = (p: ProviderId) => p !== "bitrefill" && accounts[p] === null;
  const accountFailed = (p: ProviderId) => p !== "bitrefill" && accountUnread(p) && client.getQueryState([REFUSALS[p].key, wallet.walletId, "account"])?.status === "error";
  /** Why a seller has no price for the amount; nothing when it has one, or has answered and doesn't sell it. */
  const noPrice = (p: ProviderId): NoPrice | undefined => {
    if (cents === null ? catalogs.some((c) => c.provider === p) : offersForOne.some((o) => o.provider === p)) return undefined;
    if (p === "piggy" && !piggySignedIn) return piggyAccount ? "signIn" : "loading";
    if (p === "piggy" && piggyBrandsState !== "read") return piggyBrandsState;
    const asked = {
      ctx: ctxSignedIn ? ctxDetailQueries : [],
      piggy: merchant.piggy !== null ? [piggyProducts] : [],
      bitrefill: merchant.bitrefill !== null ? [bitrefillDetail] : [],
      cardsrelay: cardsrelayDetailQueries,
    }[p];
    if (asked.some((q) => q.isPending || (q.isError && q.isFetching))) return "loading";
    return asked.some((q) => q.isError) ? "failed" : undefined;
  };
  const wantedCards = wanted !== null && wanted.cents === cents ? wanted.count : 1;
  // A seller is changed by the buyer or the amount, never by another that answers under a press.
  const [shown, setShown] = useState<{ key: string; provider: ProviderId } | null>(null);
  const shownKey = `${merchant.key} ${cents} ${wantedCards}`;
  const shownProvider = shown?.key === shownKey ? shown.provider : null;
  const sellable = offers.filter(sellsAsMany);
  const everListed = accountsFirst(providerCatalogs(ctxListed, productsListed, bitrefillListed, cardsrelayListed).map((c) => c.provider), signedIn);
  const { offer: chosen, waiting: unpriced } = sellerFor(sellable, {
    shown: shownProvider,
    preferred: preferredProvider,
    others: cents !== null ? accountsFirst(listedForOne.filter(sellsAsMany).map((o) => o.provider), signedIn) : catalogs.length === 0 ? everListed : [],
    noPrice,
    accountUnread,
  });
  // The seller wanted before the amount is: the user's pick, else the best of those signed in to, else the best.
  const firstChoice =
    unpriced?.provider ??
    catalogs.find((c) => c.provider === preferredProvider)?.provider ??
    (cents === null ? catalogs.find((c) => c.provider === shownProvider)?.provider : everListed.find((p) => signedIn[p])) ??
    (catalogs.find((c) => signedIn[c.provider]) ?? catalogs.find((c) => !accountUnread(c.provider)) ?? catalogs[0])?.provider ??
    everListed[0] ??
    null;
  const pickedProvider = chosen?.provider ?? firstChoice;
  const held = chosen?.provider ?? unpriced?.provider ?? (cents === null ? firstChoice : null);
  if (!loading && held && held !== shownProvider) setShown({ key: shownKey, provider: held });
  const expectedProvider = preferredProvider ?? firstChoice;
  const passedOver = chosen !== null && expectedProvider !== null && !noPrice(expectedProvider) && !sellable.some((o) => o.provider === expectedProvider) ? expectedProvider : null;
  const listed = [...new Set([...merchantProviders(merchant), ...joinable.map((o) => o.provider), ...(unpriced ? [unpriced.provider] : [])])];
  const sellers: Seller[] = [
    ...catalogs.map((catalog) => ({ provider: catalog.provider, catalog, noPrice: noPrice(catalog.provider), signInNeeded: signInNeeded(catalog.provider) })),
    ...listed
      .filter((p) => !catalogs.some((c) => c.provider === p) && noPrice(p))
      .map((provider) => ({ provider, catalog: null, noPrice: noPrice(provider), signInNeeded: signInNeeded(provider) })),
  ];
  // What the seller says of the card before it is paid: how to use it, its terms.
  const said =
    pickedProvider === "cardsrelay"
      ? cardsrelayTexts(cardsrelayListed, chosen?.provider === "cardsrelay" ? chosen.merchantId : null, cardsrelayDetailQueries.some((q) => q.isPending))
      : pickedProvider === "bitrefill" && bitrefillListed
        ? { instructions: bitrefillListed.instructions, terms: null, links: bitrefillListed.links }
        : null;
  // Bitrefill's product says where it works; the catalogue may only repeat the country it was asked for.
  const worksIn =
    pickedProvider === null
      ? null
      : pickedProvider === "bitrefill" && bitrefillListed
        ? bitrefillListed.country || null
        : cardCountry(merchant, pickedProvider, country, chosen?.provider === "cardsrelay" ? chosen.merchantId : null);
  const providerName = useProviderName();
  /** What a seller failed to answer is read again when it is picked. */
  const askAgain = (p: ProviderId) => {
    if (p !== "bitrefill" && accountFailed(p)) void client.refetchQueries({ queryKey: [REFUSALS[p].key, wallet.walletId, "account"] });
    if (p === "piggy" && piggyBrandsState === "failed") void client.refetchQueries({ queryKey: ["giftCards", wallet.walletId, "brands"] });
    const prices = { ctx: ctxSignedIn ? ctxDetailQueries : [], cardsrelay: cardsrelayDetailQueries, piggy: piggyFailed ? [piggyProducts] : [], bitrefill: [bitrefillDetail] }[p];
    for (const q of prices) if (q.isError) void q.refetch();
  };
  const pickProvider = (provider: ProviderId) => {
    setPreferredChoice({ key: merchant.key, provider });
    setShown(null);
    // Only PiggyCards sells several at once.
    const offer = offers.find((o) => o.provider === provider);
    if (provider !== "piggy" || (offer && !sellsAsMany(offer))) setWanted(null);
    setError(null);
    askAgain(provider);
  };
  const worthCents = (cents ?? 0) * cards;
  const several = useMemo(
    () => (cents === null || cents <= 0 || cards > 1 || !piggySignedIn || comparingRates || unpriced ? null : asSeveralCards(cents, chosen, products, merchant.piggy?.brand.id ?? null)),
    [cents, cards, piggySignedIn, comparingRates, unpriced, chosen, products, merchant.piggy?.brand.id],
  );
  const paymentCents = chosen === null || chosen.paymentCents === null ? null : chosen.paymentCents * cards;
  useEffect(() => setQuotedShort(null), [cents, cards, chosen?.provider]);
  const dashShort =
    chosen && !wallet.watchOnly
      ? shortfall(
          estimateDuffs(paymentCents, chosen.provider === "bitrefill" || chosen.provider === "cardsrelay" ? chosen.currency : "USD", rates, Date.now()),
          spendable.data,
          false,
        )
      : null;
  // What the Dash wallet lacks the Shielded balance may pay (funding.ts): the card is short only of both,
  // and of neither while the Shielded balance is still being read.
  const shielded = useShieldedReach(wallet.walletId, dashShort !== null);
  const paysWhole = useShieldedPaysWhole(wallet.walletId, dashShort && chosen?.provider === "cardsrelay" && chosen.shielded ? dashShort.needed : null);
  const estimatedShort = dashShort && shielded !== undefined && paysWhole === false && !coveredWith(dashShort, shielded) ? dashShort : null;
  const short = estimatedShort ?? quotedShort;
  const waiting = useShieldedWaiting(wallet.walletId, short !== null);
  const blocker = quoteBlocker(chosen, {
    busy,
    watchOnly: wallet.watchOnly,
    comparing: comparingRates || unpriced?.noPrice === "loading",
    estimatedShort: estimatedShort !== null,
  });
  const signInFirst = pickedProvider !== null && signInNeeded(pickedProvider);
  const unanswered = pickedProvider !== null && (unpriced?.noPrice === "failed" || accountFailed(pickedProvider));
  const accountPending = pickedProvider !== null && accountUnread(pickedProvider) && !unanswered;
  const blocked = unanswered ? busy : signInFirst ? blocker === "busy" || blocker === "watchOnly" || blocker === "funds" : blocker !== null || !chosen?.signedIn;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (blocked || working.current) return;
    if (unanswered) {
      setError(null);
      return askAgain(pickedProvider);
    }
    if (!chosen || !withAccount(chosen)) setStep(pickedProvider);
    else void order(chosen.provider);
  };

  const order = async (from: ProviderId) => {
    setStep(null);
    if (!chosen || chosen.provider !== from || !chosen.signedIn || cents === null || working.current || blocker !== null) return;
    working.current = true;
    setBusy(true);
    setError(null);
    setQuotedShort(null);
    try {
      const network = chosen.provider === "cardsrelay" && chosen.shielded && dashShort ? await cardsrelayNetwork(b, wallet.walletId, dashShort.needed) : "core";
      onOrderCreated(await placeGiftOrder(b, wallet.walletId, chosen, cents, merchant.name, guestEmail, network, cards));
    } catch (err) {
      if (chosen.provider !== "bitrefill") refreshAccountOnRefusal(chosen.provider, err);
      if (chosen.provider === "cardsrelay" && isAppError(err) && err.message === CARDSRELAY_PRICE_CHANGED) void client.invalidateQueries({ queryKey: ["cardsrelayGiftCards", networkDir, "merchant", chosen.merchantId] });
      if (isAppError(err) && err.message === CARDSRELAY_CURRENCY_CHANGED) void client.invalidateQueries({ queryKey: ["cardsrelayGiftCards", networkDir, "merchants"] });
      if (isAppError(err) && err.message === PIGGY_FEWER_LEFT) void client.invalidateQueries({ queryKey: ["giftCards", wallet.walletId, "products", merchant.piggy?.brand.id] });
      const lacking = quotedShortfall(err);
      if (lacking) {
        setQuotedShort(lacking);
        return;
      }
      setError(companyMessage(err, t(PROVIDER_ERROR[chosen.provider])));
    } finally {
      working.current = false;
      setBusy(false);
    }
  };

  const [showAllFixed, setShowAllFixed] = useState(false);
  const rangeText = options.range
    ? options.range.wholeDollarsOnly
      ? t("giftCards.wholeDollarsOnly", { min: chipMoney(options.range.min, currency), max: chipMoney(options.range.max, currency) })
      : t("giftCards.range", { min: formatMoney(options.range.min, currency), max: formatMoney(options.range.max, currency) })
    : null;
  const typedProblem = options.range ? amountProblem(customInput, options.range, currency) : null;
  const amountWhy =
    options.range && typedProblem
      ? t(`giftCards.amountProblem.${typedProblem}`, {
          min: formatMoney(options.range.min, currency),
          max: formatMoney(options.range.max, currency),
        })
      : rangeText;
  const maxDiscountBps = Math.max(options.bestDiscountBps, merchant.bestDiscountBps);
  const activeDiscountBps = chosen && chosen.discountBps !== null && chosen.discountBps > 0 ? chosen.discountBps : 0;
  const headerDiscountBps = Math.max(activeDiscountBps, maxDiscountBps);
  // With no amount known there is no form. Once every seller answered or failed, a failure is said with a way to ask
  // again, and keeps its words and its place meanwhile.
  const noAmounts = !hasFixed && !hasRange;
  const askedAgain = noAmounts && reads.some((q) => q.isFetching && unansweredYet(q));
  const failure = !noAmounts || (!askedAgain && loading)
    ? null
    : piggyFailed
      ? companyMessage(piggyProducts.error, t("giftCards.providerError"))
      : failedCtxQuery
        ? companyMessage(failedCtxQuery.error, t("giftCards.ctx.providerError"))
        : bitrefillFailed
          ? companyMessage(bitrefillDetail.error, t("giftCards.bitrefill.providerError"))
          : failedCardsrelayQuery
            ? companyMessage(failedCardsrelayQuery.error, t("giftCards.cardsrelay.providerError"))
            : null;
  const [lastFailure, setLastFailure] = useState<string | null>(null);
  if (!askedAgain && failure !== lastFailure) setLastFailure(failure);
  const loadError = askedAgain ? (lastFailure ?? failure) : failure;
  const needsPiggyOnlySignIn = !loading && !hasFixed && !hasRange && merchant.piggy !== null && merchantProviders(merchant).length === 1 && !piggySignedIn;
  const dashUnavailable =
    !loading &&
    !loadError &&
    !hasFixed &&
    !hasRange &&
    !needsPiggyOnlySignIn &&
    bitrefillListed !== null &&
    bitrefillListed.inStock &&
    !bitrefillListed.supportsDash;
  const elsewhere = alsoAt(merchant);
  const onlySeller = listed.length === 1 ? listed[0] : null;
  // What stands over the button while it can't be pressed, or after a press that failed: drawn over the page
  // (giftCards.css), so it comes and goes without moving anything.
  const noticeId = useId();
  const typedWhy = blocker === "amount" && !unpriced && activeMode === "custom" && customInput.trim() !== "" ? amountWhy : null;
  const notice = busy ? null : error ? (
    <p className="form-problem" role="alert">{error}</p>
  ) : short ? (
    waiting > 0 && coveredWith(short, waiting) ? (
      <p className="form-problem" role="alert" data-testid="gift-syncing">{t("errors.stillSyncing")}</p>
    ) : (
      <InsufficientNote short={short} network={network} />
    )
  ) : typedWhy ? (
    <p className="field-hint" id={noticeId}>{typedWhy}</p>
  ) : unanswered && !loadError ? (
    <p className="form-problem" role="alert">{t(PROVIDER_ERROR[pickedProvider])}</p>
  ) : null;
  // Only PiggyCards sells several at once; where it may, the row is there before the amount is.
  const sellsSeveral = (piggyProducts.data ?? []).some((p) => p.maxQuantity > 1);
  const discountBps = chosen?.discountBps ?? null;
  const noStock =
    !loading &&
    !loadError &&
    !dashUnavailable &&
    !hasFixed &&
    !hasRange &&
    (merchant.piggy === null || piggySignedIn);

  return (
    <aside ref={pane} className="gift-detail-pane gift-detail-pane--drag-children" aria-label={merchant.name} data-testid="gift-purchase-pane">
      <DashButton variant="tintedGray" size="small" className="gift-back" onClick={onClose} data-testid="gift-back">
        ← {t("giftCards.backToMerchants")}
      </DashButton>
      <div className="gift-detail-head">
        <MerchantLogo
          walletId={wallet.walletId}
          networkDir={networkDir}
          merchant={merchant}
          piggySignedIn={piggySignedIn}
          piggyCatalogReady={piggyCatalogReady}
          large
        />
        <div className="gift-detail-title-group">
          <h2>{merchant.name}</h2>
          <span className="gift-provider-list gift-detail-facts" data-testid="gift-merchant-providers">
            {/* Of several sellers, the picker names the one chosen. */}
            {onlySeller && <ProviderIdentity provider={onlySeller} context="soldBy" />}
            <WorksIn country={pickedProvider === null ? cardCountry(merchant, merchantProviders(merchant)[0], country) : worksIn} />
          </span>
          {headerDiscountBps > 0 && (
            <span className="gift-discount-pill" data-testid="gift-detail-discount">
              {/* The merchant's best saving, the same before and after a value is picked: the summary
                  states the chosen value's own. */}
              {t("giftCards.saveUpTo", { percent: formatDiscountBps(headerDiscountBps) })}
            </span>
          )}
        </div>
        <FavoriteStar walletId={wallet.walletId} network={networkDir} merchant={merchant} />
        <button
          type="button"
          className="gift-icon-close gift-close"
          onClick={onClose}
          aria-label={t("giftCards.closeDetail")}
        >
          ✕
        </button>
      </div>

      {elsewhere.length > 0 && (
        <p className="field-hint" data-testid="gift-also-at">
          {t("giftCards.alsoAt", { stores: new Intl.ListFormat(t.language.tag, { type: "conjunction" }).format(elsewhere) })}
        </p>
      )}
      {loading && !loadError && <LoadingState testId="gift-products-loading" text={t("giftCards.loadingProducts")} />}
      {loadError && (
        <>
          <p className="form-problem" role="alert">{loadError}</p>
          <DashButton
            variant="filledBlue"
            size="large"
            className="gift-cta-full"
            data-testid="gift-ask-again"
            disabled={askedAgain}
            onClick={() => merchantProviders(merchant).forEach(askAgain)}
          >
            {t(askedAgain ? "giftCards.offerLoading" : "giftCards.retry")}
          </DashButton>
        </>
      )}
      {dashUnavailable && <p className="field-hint">{t("giftCards.bitrefill.dashUnavailable")}</p>}
      {noStock && <p className="field-hint">{t("giftCards.noProducts")}</p>}

      {needsPiggyOnlySignIn && piggyAccount && (
        <ActionBar className="action-bar-inline">
          <DashButton variant="filledBlue" size="large" className="gift-cta-full" data-testid="gift-sign-in" onClick={() => setStep("piggy")}>
            {t("giftCards.signInTo", { provider: providerName("piggy") })}
          </DashButton>
        </ActionBar>
      )}

      {!loading && (hasFixed || hasRange) && (
        <form className="form-stack gift-purchase" onSubmit={submit}>
          {!onlySeller && pickedProvider !== null && (
            <ProviderPicker
              sellers={sellers}
              offers={offers}
              selected={pickedProvider}
              passedOver={passedOver}
              passedOverCount={passedOver !== null && offersForOne.some((o) => o.provider === passedOver)}
              cents={cents !== null && cents > 0 ? cents : null}
              several={cards > 1}
              currency={currency}
              disabled={busy}
              onSelect={pickProvider}
            />
          )}
          {hasFixed && hasRange && (
            <div className="segmented" role="group" aria-label={t("giftCards.value", { currency })} data-testid="gift-amount-mode">
              <button
                type="button"
                className="segment gift-mode-segment"
                aria-pressed={activeMode === "fixed"}
                data-testid="gift-mode-fixed"
                onClick={() => {
                  userPickedMode.current = true;
                  setMode("fixed");
                  if (options.fixedValues.length === 1) setFixedCents(options.fixedValues[0]);
                  setError(null);
                }}
              >
                <span>{t("giftCards.fixedAmount")}</span>
                {discounts.modeDiscountsVary && discounts.fixedMaxBps > 0 && (
                  <span className="gift-mini-discount" data-testid="gift-mode-fixed-discount">
                    {formatDiscountBps(discounts.fixedMaxBps)}
                  </span>
                )}
              </button>
              <button
                type="button"
                className="segment gift-mode-segment"
                aria-pressed={activeMode === "custom"}
                data-testid="gift-mode-custom"
                onClick={() => { userPickedMode.current = true; setMode("custom"); setError(null); }}
              >
                <span>{t("giftCards.customAmount")}</span>
                {discounts.modeDiscountsVary && discounts.rangeMaxBps > 0 && (
                  <span className="gift-mini-discount" data-testid="gift-mode-custom-discount">
                    {formatDiscountBps(discounts.rangeMaxBps)}
                  </span>
                )}
              </button>
            </div>
          )}

          {activeMode === "fixed" && hasFixed && (
            <FormField label={t("giftCards.value", { currency })}>
              {() => {
                const visibleFixed = showAllFixed ? options.fixedValues : options.fixedValues.slice(0, 24);
                return (
                  <>
                    <div className="gift-chips" role="group" aria-label={t("giftCards.value", { currency })} data-testid="gift-fixed-chips">
                      {visibleFixed.map((c) => {
                        const selected = fixedCents === c;
                        const chipBps = discounts.fixedBps.get(c) ?? 0;
                        const showChipDiscount = discounts.fixedDiscountsVary && chipBps > 0;
                        return (
                          <button
                            key={c}
                            type="button"
                            className={`gift-chip-btn${selected ? " is-selected" : ""}${discounts.fixedDiscountsVary ? " has-sub" : ""}`}
                            aria-pressed={selected}
                            data-testid={`gift-amount-${c}`}
                            onClick={() => {
                              userPickedMode.current = true;
                              setMode("fixed");
                              setFixedCents(c);
                              setError(null);
                            }}
                          >
                            <span>{chipMoney(c, currency)}</span>
                            {showChipDiscount && (
                              <span className="gift-mini-discount" data-testid={`gift-amount-${c}-discount`}>
                                -{formatDiscountBps(chipBps)}
                              </span>
                            )}
                          </button>
                        );
                      })}
                    </div>
                    {!showAllFixed && options.fixedValues.length > 24 && (
                      <DashButton
                        variant="tintedBlue"
                        size="small"
                        onClick={() => setShowAllFixed(true)}
                      >
                        {t("giftCards.showAllAmounts", { count: options.fixedValues.length })}
                      </DashButton>
                    )}
                  </>
                );
              }}
            </FormField>
          )}

          {activeMode === "custom" && options.range && (
            <FormField
              label={t("giftCards.value", { currency })}
              hint={rangeText ?? undefined}
            >
              {(p) => (
                <>
                  <div className="gift-amount-input-wrap">
                    <span className="gift-amount-currency" aria-hidden="true">
                      {currency === "USD" ? "$" : currency}
                    </span>
                    <input
                      {...p}
                      inputMode={options.range!.wholeDollarsOnly ? "numeric" : "decimal"}
                      placeholder={t("giftCards.amountPlaceholder")}
                      value={customInput}
                      maxLength={8}
                      data-testid="gift-custom-input"
                      onChange={(e) => {
                        userPickedMode.current = true;
                        setMode("custom");
                        setCustomInput(e.target.value);
                        setError(null);
                      }}
                    />
                  </div>
                  {presets.length > 0 && (
                    <div className="gift-presets" data-testid="gift-custom-presets">
                      {presets.map((c) => {
                        const presetBps = discounts.presetBps.get(c) ?? 0;
                        const showPresetDiscount = discounts.presetDiscountsVary && presetBps > 0;
                        return (
                          <button
                            key={c}
                            type="button"
                            className={`gift-preset-btn${cents === c ? " is-selected" : ""}`}
                            data-testid={`gift-preset-${c}`}
                            onClick={() => {
                              userPickedMode.current = true;
                              setMode("custom");
                              setCustomInput(
                                options.range!.wholeDollarsOnly
                                  ? String(Math.round(c / 100))
                                  : formatPlainAmount(c, currency),
                              );
                              setError(null);
                            }}
                          >
                            <span>{chipMoney(c, currency)}</span>
                            {showPresetDiscount && (
                              <span className="gift-mini-discount" data-testid={`gift-preset-${c}-discount`}>
                                -{formatDiscountBps(presetBps)}
                              </span>
                            )}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </>
              )}
            </FormField>
          )}

          {sellsSeveral && (
            <div className="gift-several-slot">
              {several && !busy ? (
                <DashButton
                  variant="tintedBlue"
                  size="small"
                  className="gift-cta-full"
                  data-testid="gift-buy-several"
                  onClick={() => {
                    userPickedMode.current = true;
                    if (activeMode === "custom") setCustomInput(formatPlainAmount(several.cents, currency));
                    else setFixedCents(several.cents);
                    pickProvider("piggy");
                    setWanted(several);
                  }}
                >
                  {t("giftCards.buySeveral", { cards: cardsMoney(several.count, several.cents, currency), total: formatMoney(several.paymentCents, currency) })}
                </DashButton>
              ) : (
                <Stepper
                  title={t("giftCards.numberOfCards")}
                  note={cents === null ? NO_NOTE : t("giftCards.mostCards", { max: maxCards })}
                  value={cards}
                  min={1}
                  max={maxCards}
                  disabled={busy || cents === null}
                  onChange={(n) => {
                    setWanted({ cents: cents!, count: n });
                    setError(null);
                  }}
                  testId="gift-quantity"
                />
              )}
            </div>
          )}

          {/* Every row from the start, its value to come: the amount fills them in and moves nothing. */}
          <dl className="gift-summary" data-testid="gift-summary">
            <div className="gift-summary-row">
              <dt>{t("giftCards.cardValue")}</dt>
              <dd>{chosen && cents !== null ? cardsMoney(cards, cents, currency) : NO_VALUE}</dd>
            </div>
            {pickedProvider !== null && <QuoteProviderRow provider={pickedProvider} />}
            {discountBps !== null && discountBps > 0 ? (
              <div className="gift-summary-row is-discount">
                <dt>{t("giftCards.discountRow", { percent: formatDiscountBps(discountBps) })}</dt>
                <dd>{MINUS}{formatMoney(paymentCents !== null ? Math.max(0, worthCents - paymentCents) : savingsCents(worthCents, discountBps), currency)}</dd>
              </div>
            ) : discountBps !== null && discountBps < 0 && paymentCents !== null && paymentCents > worthCents ? (
              <div className="gift-summary-row is-fee" data-testid="gift-fee-row">
                <dt>{t("giftCards.feeRow", { percent: formatDiscountBps(discountBps) })}</dt>
                <dd>+{formatMoney(paymentCents - worthCents, currency)}</dd>
              </div>
            ) : (
              <div className="gift-summary-row">
                <dt>{t("giftCards.discount")}</dt>
                <dd>{NO_VALUE}</dd>
              </div>
            )}
            {chosen && paymentCents === null ? (
              <div className="gift-summary-row is-total" data-testid="gift-estimate-unavailable">
                <dt>{t("giftCards.youPayApprox")}</dt>
                <dd>{t("giftCards.bitrefill.estimateUnavailable")}</dd>
              </div>
            ) : (
              <div className="gift-summary-row is-total">
                <dt>{t("giftCards.youPayApprox")}</dt>
                <dd>{paymentCents !== null ? formatMoney(paymentCents, currency) : NO_VALUE}</dd>
              </div>
            )}
          </dl>

          {wallet.watchOnly && <p className="field-hint">{t("giftCards.watchOnly")}</p>}

          <div className="gift-buy-action">
            <ActionBar className="action-bar-inline">
              <DashButton
                type="submit"
                variant="filledBlue"
                size="large"
                className="gift-cta-full"
                disabled={blocked}
                why={typedWhy}
                whyId={noticeId}
                data-testid="gift-quote-submit"
              >
                {busy
                  ? t("giftCards.gettingQuote")
                  : unanswered
                    ? t("giftCards.retry")
                    : signInFirst
                      ? t("giftCards.signInTo", { provider: providerName(pickedProvider!) })
                      : (blocker === "comparing" || accountPending) && cents !== null
                        ? t("giftCards.comparingRates")
                        : t("giftCards.quote")}
              </DashButton>
              {notice && <div className="gift-notice" data-testid="gift-notice">{notice}</div>}
            </ActionBar>
          </div>
        </form>
      )}

      {step !== null && (
        <SellerStepSheet
          provider={step}
          walletId={wallet.walletId}
          accounts={accounts}
          piggyStored={piggyStored}
          guestEmail={guestEmail}
          onGuestEmail={(email) => {
            guestEmailTouched.current = true;
            setGuestEmail(email);
          }}
          onGuest={() => void order("bitrefill")}
          onClose={() => setStep(null)}
        />
      )}
      {(!loading || loadError) && details}
      {/* Last: they are the chosen seller's, and another seller has other ones or none. */}
      {!loading && (said?.instructions || said?.terms) && (
        <div className="gift-card-texts" data-testid="gift-card-texts">
          {said.instructions && <TextRow label={t("giftCards.howToUse")} text={said.instructions} links={said.links} testId="gift-buy-how" sheetTestId="gift-buy-how-sheet" />}
          {said.terms && <TextRow label={t("giftCards.cardTerms")} text={said.terms} links={said.links} testId="gift-buy-terms" sheetTestId="gift-buy-terms-sheet" />}
        </div>
      )}
    </aside>
  );
}
