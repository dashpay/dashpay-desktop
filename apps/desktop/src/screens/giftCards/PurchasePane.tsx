import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { companyMessage } from "../../api/errorText";
import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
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
import { CardsRelayAccountPanel, CtxAccountPanel, PiggyAccountPanel, useBitrefillAuth } from "./AccountForms";
import { useGiftCountry } from "./country";
import { FavoriteStar } from "./FavoriteStar";
import { coveredWith, useShieldedReach, useShieldedWaiting } from "./funding";
import { cardsrelayNetwork, useShieldedPaysWhole } from "./shieldedInvoice";
import { InsufficientNote } from "./InsufficientNote";
import { MerchantLogo } from "./MerchantLogo";
import { TextRow } from "./RedeemCard";
import { MerchantProviders, ProviderIdentity, ProviderOfferPicker, QuoteProviderRow, useProviderName, WorksIn } from "./ProviderIdentity";
import {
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
  chooseOffer,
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
} from "./model";


const REFUSALS = {
  ctx: { message: "CTX refused access. Sign in again.", key: "ctxGiftCards" },
  piggy: { message: "PiggyCards refused access. Check your code or sign in again.", key: "giftCards" },
  cardsrelay: { message: "CardsRelay refused access. Sign in again.", key: "cardsrelayGiftCards" },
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
  /** A seller one sign-in away (PiggyCards before its account, on mainnet), offered beside the live
   * ones; its price shows once signed in (the directory's figure can be stale). */
  signInOffers?: readonly { provider: "piggy" }[] | null;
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
  const signedIn = { ctx: ctxSignedIn, piggy: piggySignedIn, bitrefill: bitrefillSignedIn, cardsrelay: cardsrelaySignedIn };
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
  const ctxAnyFailed = failedCtxQuery !== null;
  const bitrefillFailed = merchant.bitrefill !== null && bitrefillDetail.isError;
  const ctxOffers = useMemo(() => {
    if (!ctxSignedIn) return merchant.ctxOffers;
    return merchant.ctxOffers.flatMap((listing, idx) => {
      const q = ctxDetailQueries[idx];
      if (q?.isError) return [];
      return [q?.data ?? listing];
    });
  }, [ctxSignedIn, merchant.ctxOffers, ctxDetailQueries]);
  const failedCardsrelayQuery = cardsrelayDetailQueries.find((q) => q.isError) ?? null;
  const cardsrelayAnyFailed = failedCardsrelayQuery !== null;
  const cardsrelayOffers = useMemo(
    () =>
      merchant.cardsrelayOffers.flatMap((listing, idx) => {
        const q = cardsrelayDetailQueries[idx];
        if (q?.isError) return [];
        return q?.data ? cardsrelayBySaving({ ...q.data, currency: listing.currency, hasLogo: listing.hasLogo, delayed: listing.delayed, countries: listing.countries }) : [listing];
      }),
    [merchant.cardsrelayOffers, cardsrelayDetailQueries],
  );
  const cardsrelayHasAmounts = cardsrelayOffers.some((o) => o.values.length > 0 || o.min !== null);
  const products = piggyFailed ? null : (piggyProducts.data ?? null);
  const effectiveBitrefill = bitrefillFailed ? null : (bitrefillDetail.data ?? null);
  const comparingPiggy =
    merchant.piggy !== null && piggySignedIn && (piggyProducts.isPending || piggyProducts.isFetching);
  const comparingCtx =
    ctxSignedIn && ctxDetailQueries.some((q) => q.isPending || q.isFetching);
  const comparingBitrefill =
    merchant.bitrefill !== null && (bitrefillDetail.isPending || bitrefillDetail.isFetching);
  const comparingCardsrelay = cardsrelayDetailQueries.some((q) => q.isPending || q.isFetching);
  const comparingRates = comparingPiggy || comparingCtx || comparingBitrefill || comparingCardsrelay;
  const comparisonIncomplete =
    (piggyFailed && (ctxOffers.length > 0 || effectiveBitrefill !== null || cardsrelayHasAmounts)) ||
    (ctxAnyFailed && (ctxOffers.length > 0 || products !== null || effectiveBitrefill !== null || cardsrelayHasAmounts)) ||
    (bitrefillFailed && (ctxOffers.length > 0 || products !== null || cardsrelayHasAmounts)) ||
    (cardsrelayAnyFailed && (ctxOffers.length > 0 || products !== null || effectiveBitrefill !== null));
  const othersLoading =
    (comparingPiggy && ctxOffers.length === 0 && effectiveBitrefill === null) ||
    (comparingCtx &&
      merchant.ctxOffers.length > 0 &&
      merchant.ctxOffers.every((m) => m.values.length === 0 && m.min === null) &&
      products === null &&
      effectiveBitrefill === null) ||
    (comparingBitrefill && ctxOffers.length === 0 && products === null);

  const options = useMemo(
    () => resolveAmountOptions(ctxOffers, products, effectiveBitrefill, cardsrelayOffers),
    [ctxOffers, products, effectiveBitrefill, cardsrelayOffers],
  );
  const loading =
    signInOffers === null ||
    (othersLoading && !cardsrelayHasAmounts) ||
    (comparingCardsrelay && options.fixedValues.length === 0 && options.range === null);

  const hasFixed = options.fixedValues.length > 0;
  const hasRange = options.range !== null;
  const presets = useMemo(
    () =>
      options.range
        ? presetAmountsForRange(options.range.min, options.range.max).filter(
            (c) =>
              pickOffersForAmount(
                c,
                ctxOffers,
                merchant.piggy?.brand.id ?? null,
                products,
                signedIn,
                effectiveBitrefill,
                cardsrelayOffers,
              ).length > 0,
          )
        : [],
    [options.range, ctxOffers, merchant.piggy?.brand.id, products, ctxSignedIn, piggySignedIn, bitrefillSignedIn, cardsrelaySignedIn, effectiveBitrefill, cardsrelayOffers],
  );
  const discounts = useMemo(
    () =>
      computeDiscountBreakdown(
        options,
        presets,
        ctxOffers,
        merchant.piggy?.brand.id ?? null,
        products,
        signedIn,
        effectiveBitrefill,
        cardsrelayOffers,
      ),
    [options, presets, ctxOffers, merchant.piggy?.brand.id, products, ctxSignedIn, piggySignedIn, bitrefillSignedIn, cardsrelaySignedIn, effectiveBitrefill, cardsrelayOffers],
  );

  const [mode, setMode] = useState<"fixed" | "custom">(() => (hasFixed ? "fixed" : "custom"));
  const userPickedMode = useRef(false);
  const [fixedCents, setFixedCents] = useState<number | null>(null);
  const [customInput, setCustomInput] = useState("");
  const [authNeeded, setAuthNeeded] = useState<ProviderId | null>(null);
  const [joining, setJoining] = useState(false);
  const joinPanel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (joining) joinPanel.current?.scrollIntoView({ block: "nearest" });
  }, [joining]);
  const joinable = piggySignedIn || !piggyAccount ? [] : (signInOffers ?? []).filter((o) => o.provider === "piggy");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [quotedShort, setQuotedShort] = useState<Shortfall | null>(null);
  const working = useRef(false);
  const bitrefillAuth = useBitrefillAuth(wallet.walletId);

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
    if (mode === "fixed" && options.fixedValues.length === 1) {
      setFixedCents(options.fixedValues[0]);
    } else if (mode === "fixed" && fixedCents !== null && !options.fixedValues.includes(fixedCents)) {
      setFixedCents(null);
    }
  }, [mode, options.fixedValues, fixedCents]);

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
  }, [cents, ctxOffers, merchant.piggy?.brand.id, products, ctxSignedIn, piggySignedIn, bitrefillSignedIn, cardsrelaySignedIn, effectiveBitrefill, cardsrelayOffers]);

  const [preferredChoice, setPreferredChoice] = useState<{ key: string; provider: ProviderId } | null>(null);
  const preferredProvider = preferredChoice?.key === merchant.key ? preferredChoice.provider : null;
  const catalogs = useMemo(
    () => providerCatalogs(ctxOffers, products, effectiveBitrefill, cardsrelayOffers),
    [ctxOffers, products, effectiveBitrefill, cardsrelayOffers],
  );

  // How many cards of which value: another value starts at one again.
  const [wanted, setWanted] = useState<{ cents: number; count: number } | null>(null);
  useEffect(() => setWanted((w) => (w?.cents === cents ? w : null)), [cents]);
  const maxCards = cents === null ? 1 : mostCards(chooseOffer(offersForOne, preferredProvider), cents);
  const cards = wanted !== null && wanted.cents === cents ? Math.min(wanted.count, maxCards) : 1;
  const offers = useMemo(
    () => (cents === null ? offersForOne : offersForOne.map((o) => offerForCards(o, cards, cents, products))),
    [offersForOne, cards, cents, products],
  );
  const bestOffer = offers[0] ?? null;
  const chosen = chooseOffer(offers, preferredProvider);
  const pickedProvider =
    chosen?.provider ?? catalogs.find((c) => c.provider === preferredProvider)?.provider ?? catalogs[0]?.provider ?? null;
  // What the seller says of the card before it is paid: how to use it, its terms.
  const said =
    pickedProvider === "cardsrelay"
      ? cardsrelayTexts(cardsrelayOffers, chosen?.provider === "cardsrelay" ? chosen.merchantId : null, cardsrelayDetailQueries.some((q) => q.isPending))
      : pickedProvider === "bitrefill" && effectiveBitrefill
        ? { instructions: effectiveBitrefill.instructions, terms: null, links: effectiveBitrefill.links }
        : null;
  // Bitrefill's product says where it works; the catalogue may only repeat the country it was asked for.
  const worksIn =
    pickedProvider === null
      ? null
      : pickedProvider === "bitrefill" && effectiveBitrefill
        ? effectiveBitrefill.country || null
        : cardCountry(merchant, pickedProvider, country, chosen?.provider === "cardsrelay" ? chosen.merchantId : null);
  const providerName = useProviderName();
  const pickProvider = (provider: ProviderId | null) => {
    setPreferredChoice(provider === null ? null : { key: merchant.key, provider });
    setAuthNeeded(null);
    setError(null);
  };
  const altBitrefillOffer =
    chosen && !chosen.signedIn
      ? offers.find(
          (o): o is Extract<(typeof offers)[number], { provider: "bitrefill" }> =>
            o.provider === "bitrefill" && o.signedIn,
        ) ?? null
      : null;
  const canSwitchBackToBest =
    preferredProvider !== null && bestOffer !== null && chosen !== null && bestOffer.provider !== chosen.provider;

  useEffect(() => {
    if (authNeeded === "ctx" && (ctxSignedIn || chosen?.provider !== "ctx")) setAuthNeeded(null);
    if (authNeeded === "piggy" && (piggySignedIn || chosen?.provider !== "piggy")) setAuthNeeded(null);
    if (authNeeded === "cardsrelay" && (cardsrelaySignedIn || chosen?.provider !== "cardsrelay")) setAuthNeeded(null);
  }, [authNeeded, ctxSignedIn, piggySignedIn, cardsrelaySignedIn, chosen?.provider]);

  const needsBitrefillGuestEmail = chosen?.provider === "bitrefill" && !chosen.accountSignedIn;
  const worthCents = (cents ?? 0) * cards;
  const several = useMemo(
    () => (cents === null || cents <= 0 || cards > 1 || !piggySignedIn || comparingRates ? null : asSeveralCards(cents, bestOffer, products, merchant.piggy?.brand.id ?? null)),
    [cents, cards, piggySignedIn, comparingRates, bestOffer, products, merchant.piggy?.brand.id],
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
    comparing: comparingRates,
    estimatedShort: estimatedShort !== null,
    guestEmail,
  });

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!chosen || cents === null || working.current || blocker !== null) return;
    if (!chosen.signedIn) {
      setAuthNeeded(chosen.provider);
      return;
    }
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
      const fallbackKey =
        chosen.provider === "ctx"
          ? "giftCards.ctx.providerError"
          : chosen.provider === "bitrefill"
            ? "giftCards.bitrefill.providerError"
            : chosen.provider === "cardsrelay"
              ? "giftCards.cardsrelay.providerError"
              : "giftCards.providerError";
      setError(companyMessage(err, t(fallbackKey)));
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
  const maxDiscountBps =
    piggyFailed || ctxAnyFailed
      ? options.bestDiscountBps
      : Math.max(options.bestDiscountBps, merchant.bestDiscountBps);
  const activeDiscountBps = chosen && chosen.discountBps !== null && chosen.discountBps > 0 ? chosen.discountBps : 0;
  const headerDiscountBps = Math.max(activeDiscountBps, maxDiscountBps);
  const loadError =
    piggyFailed && ctxOffers.length === 0 && effectiveBitrefill === null
      ? companyMessage(piggyProducts.error, t("giftCards.providerError"))
      : ctxAnyFailed && ctxOffers.length === 0 && products === null && effectiveBitrefill === null
        ? companyMessage(failedCtxQuery.error, t("giftCards.ctx.providerError"))
        : bitrefillFailed && ctxOffers.length === 0 && products === null && !cardsrelayHasAmounts
          ? companyMessage(bitrefillDetail.error, t("giftCards.bitrefill.providerError"))
          : cardsrelayAnyFailed && !cardsrelayHasAmounts && ctxOffers.length === 0 && products === null && effectiveBitrefill === null
            ? companyMessage(failedCardsrelayQuery.error, t("giftCards.cardsrelay.providerError"))
            : null;
  const needsPiggyOnlySignIn =
    !loading &&
    !hasFixed &&
    !hasRange &&
    merchant.ctx === null &&
    merchant.cardsrelayOffers.length === 0 &&
    merchant.piggy !== null &&
    !piggySignedIn;
  const dashUnavailable =
    !loading &&
    !loadError &&
    !hasFixed &&
    !hasRange &&
    !needsPiggyOnlySignIn &&
    effectiveBitrefill !== null &&
    effectiveBitrefill.inStock &&
    !effectiveBitrefill.supportsDash;
  const elsewhere = alsoAt(merchant);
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
          {pickedProvider !== null ? (
            <span className="gift-provider-list" data-testid="gift-merchant-providers">
              <ProviderIdentity provider={pickedProvider} context="soldBy" />
              <WorksIn country={worksIn} />
            </span>
          ) : (
            <MerchantProviders merchant={merchant} context="soldBy" country={country} />
          )}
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
      {loading && <LoadingState testId="gift-products-loading" text={t("giftCards.loadingProducts")} />}
      {loadError && <p className="form-problem" role="alert">{loadError}</p>}
      {dashUnavailable && <p className="field-hint">{t("giftCards.bitrefill.dashUnavailable")}</p>}
      {noStock && <p className="field-hint">{t("giftCards.noProducts")}</p>}

      {needsPiggyOnlySignIn && piggyAccount && (
        <PiggyAccountPanel walletId={wallet.walletId} status={piggyAccount} stored={piggyStored} compact />
      )}

      {!loading && (hasFixed || hasRange) && (
        <form className="form-stack" onSubmit={(e) => void submit(e)}>
          {catalogs.length > 1 && pickedProvider !== null && (
            <ProviderOfferPicker
              catalogs={catalogs}
              offers={offers}
              selected={pickedProvider}
              cents={cents !== null && cents > 0 ? cents : null}
              several={cards > 1}
              currency={currency}
              disabled={busy}
              onSelect={pickProvider}
            />
          )}
          {joinable.map((o) => (
            <button key={o.provider} type="button" className="gift-offer is-join" data-testid={`gift-offer-${o.provider}-join`} aria-expanded={joining} onClick={() => setJoining(true)}>
              <span className="gift-offer-body">
                <ProviderIdentity provider={o.provider} />
                <span className="gift-offer-values">{t("giftCards.joinToBuy")}</span>
              </span>
            </button>
          ))}
          {hasFixed && hasRange && (
            <div className="segmented" role="group" aria-label={t("giftCards.value", { currency })} data-testid="gift-amount-mode">
              <button
                type="button"
                className="segment gift-mode-segment"
                aria-pressed={activeMode === "fixed"}
                data-testid="gift-mode-fixed"
                onClick={() => { userPickedMode.current = true; setMode("fixed"); setError(null); }}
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

          {several && !busy && (
            <DashButton
              variant="tintedBlue"
              size="small"
              className="gift-cta-full"
              data-testid="gift-buy-several"
              onClick={() => {
                userPickedMode.current = true;
                setMode("fixed");
                setFixedCents(several.cents);
                setWanted(several);
                pickProvider("piggy");
              }}
            >
              {t("giftCards.buySeveral", { cards: cardsMoney(several.count, several.cents, currency), total: formatMoney(several.paymentCents, currency) })}
            </DashButton>
          )}

          {chosen && cents !== null && (
            <>
              {maxCards > 1 && (
                <Stepper
                  title={t("giftCards.numberOfCards")}
                  note={t("giftCards.mostCards", { max: maxCards })}
                  value={cards}
                  min={1}
                  max={maxCards}
                  disabled={busy}
                  onChange={(n) => {
                    setWanted({ cents, count: n });
                    setError(null);
                  }}
                  testId="gift-quantity"
                />
              )}
              <dl className="gift-summary" data-testid="gift-summary">
                <div className="gift-summary-row">
                  <dt>{t("giftCards.cardValue")}</dt>
                  <dd>{cardsMoney(cards, cents, currency)}</dd>
                </div>
                <QuoteProviderRow offer={chosen} />
                {chosen.discountBps !== null && chosen.discountBps > 0 && (
                  <div className="gift-summary-row is-discount">
                    <dt>{t("giftCards.discountRow", { percent: formatDiscountBps(chosen.discountBps) })}</dt>
                    <dd>{MINUS}{formatMoney(paymentCents !== null ? Math.max(0, worthCents - paymentCents) : savingsCents(worthCents, chosen.discountBps), currency)}</dd>
                  </div>
                )}
                {chosen.discountBps !== null && chosen.discountBps < 0 && paymentCents !== null && paymentCents > worthCents && (
                  <div className="gift-summary-row is-fee" data-testid="gift-fee-row">
                    <dt>{t("giftCards.feeRow", { percent: formatDiscountBps(chosen.discountBps) })}</dt>
                    <dd>+{formatMoney(paymentCents - worthCents, currency)}</dd>
                  </div>
                )}
                {paymentCents !== null ? (
                  <div className="gift-summary-row is-total">
                    <dt>{t("giftCards.youPayApprox")}</dt>
                    <dd>{formatMoney(paymentCents, currency)}</dd>
                  </div>
                ) : (
                  <div className="gift-summary-row" data-testid="gift-estimate-unavailable">
                    <dt>{t("giftCards.youPayApprox")}</dt>
                    <dd className="field-hint">{t("giftCards.bitrefill.estimateUnavailable")}</dd>
                  </div>
                )}
              </dl>

              {offers.length > 1 &&
                !comparingRates &&
                !comparisonIncomplete &&
                preferredProvider === null &&
                offers.every((o) => o.discountBps !== null) && (
                <div className="gift-provider-note" data-testid="gift-provider-note" data-provider={chosen.provider}>
                  <ProviderIdentity provider={chosen.provider} />
                  <p>{t("giftCards.bestRateSelected")}</p>
                </div>
              )}
              {preferredProvider !== null && chosen.provider !== preferredProvider && (
                <p className="field-hint" role="status" data-testid="gift-preferred-unavailable">
                  {t("giftCards.preferredUnavailable", { preferred: providerName(preferredProvider), provider: providerName(chosen.provider) })}
                </p>
              )}
              {comparisonIncomplete && (
                <p className="field-hint" role="status" data-testid="gift-comparison-incomplete">
                  {t("giftCards.comparisonIncomplete")}
                </p>
              )}

              {needsBitrefillGuestEmail && (
                <div className="gift-guest-email" data-testid="bitrefill-guest-email">
                  <FormField
                    label={t("giftCards.bitrefill.receiptEmail")}
                    hint={t("giftCards.bitrefill.receiptEmailHint")}
                  >
                    {(p) => (
                      <input
                        {...p}
                        type="email"
                        required
                        maxLength={254}
                        autoComplete="email"
                        value={guestEmail}
                        data-testid="bitrefill-guest-email-input"
                        onChange={(e) => {
                          guestEmailTouched.current = true;
                          setGuestEmail(e.target.value);
                          setError(null);
                        }}
                      />
                    )}
                  </FormField>
                  {bitrefillAccount && (
                    bitrefillAuth.signingIn ? (
                      <div className="gift-inline-signin-row">
                        <p className="field-hint" role="status">{t("giftCards.bitrefill.signingIn")}</p>
                        <DashButton
                          variant="tintedGray"
                          size="small"
                          data-testid="bitrefill-cancel-sign-in"
                          onClick={bitrefillAuth.cancelSignIn}
                        >
                          {t("giftCards.bitrefill.cancelSignIn")}
                        </DashButton>
                      </div>
                    ) : (
                      <DashButton
                        variant="tintedBlue"
                        size="small"
                        className="gift-inline-signin-btn"
                        disabled={bitrefillAuth.busy}
                        data-testid="bitrefill-inline-signin"
                        onClick={() => void bitrefillAuth.startSignIn()}
                      >
                        {t("giftCards.bitrefill.signInInstead")}
                      </DashButton>
                    )
                  )}
                  {bitrefillAuth.error && <p className="form-problem" role="alert">{bitrefillAuth.error}</p>}
                </div>
              )}
            </>
          )}

          {wallet.watchOnly && <p className="field-hint">{t("giftCards.watchOnly")}</p>}
          {short && !busy && (waiting > 0 && coveredWith(short, waiting) ? <p className="form-problem" role="alert" data-testid="gift-syncing">{t("errors.stillSyncing")}</p> : <InsufficientNote short={short} network={network} />)}
          {error && <p className="form-problem" role="alert">{error}</p>}

          {(said?.instructions || said?.terms) && (
            <div className="gift-card-texts" data-testid="gift-card-texts">
              {said.instructions && <TextRow label={t("giftCards.howToUse")} text={said.instructions} links={said.links} testId="gift-buy-how" sheetTestId="gift-buy-how-sheet" />}
              {said.terms && <TextRow label={t("giftCards.cardTerms")} text={said.terms} links={said.links} testId="gift-buy-terms" sheetTestId="gift-buy-terms-sheet" />}
            </div>
          )}

          <ActionBar className="action-bar-inline">
          <DashButton
            type="submit"
            variant="filledBlue"
            size="large"
            className="gift-cta-full"
            disabled={blocker !== null}
            why={
              blocker === "receipt"
                ? t("giftCards.bitrefill.receiptEmailRequired")
                : blocker === "amount" && activeMode === "custom" && customInput.trim() !== ""
                  ? amountWhy ?? undefined
                  : undefined
            }
            data-testid="gift-quote-submit"
          >
            {busy ? t("giftCards.gettingQuote") : blocker === "comparing" ? t("giftCards.comparingRates") : t("giftCards.quote")}
          </DashButton>
          </ActionBar>
          {chosen && comparingRates && <p className="field-hint" role="status">{t("giftCards.comparingRates")}</p>}
          {altBitrefillOffer && !busy && (
            <DashButton
              variant="tintedGray"
              size="small"
              className="gift-cta-full"
              data-testid="gift-switch-bitrefill-guest"
              onClick={() => pickProvider("bitrefill")}
            >
              {altBitrefillOffer.accountSignedIn
                ? altBitrefillOffer.paymentCents !== null
                  ? t("giftCards.bitrefill.buyAccountAt", {
                      total: formatMoney(altBitrefillOffer.paymentCents, altBitrefillOffer.currency),
                    })
                  : t("giftCards.bitrefill.buyAccount")
                : altBitrefillOffer.paymentCents !== null
                  ? t("giftCards.bitrefill.buyGuestAt", {
                      total: formatMoney(altBitrefillOffer.paymentCents, altBitrefillOffer.currency),
                    })
                  : t("giftCards.bitrefill.buyGuest")}
            </DashButton>
          )}
          {canSwitchBackToBest && !busy && (
            <DashButton
              variant="tintedBlue"
              size="small"
              className="gift-inline-signin-btn"
              data-testid="gift-switch-best-offer"
              onClick={() => pickProvider(null)}
            >
              {t("giftCards.bitrefill.switchBackToBest")}
            </DashButton>
          )}
        </form>
      )}

      {authNeeded === "ctx" && ctxAccount && !ctxSignedIn && (
        <CtxAccountPanel
          walletId={wallet.walletId}
          status={ctxAccount}
          compact
          onSignedIn={() => setAuthNeeded(null)}
        />
      )}

      {authNeeded === "cardsrelay" && cardsrelayAccount && !cardsrelaySignedIn && (
        <CardsRelayAccountPanel
          walletId={wallet.walletId}
          status={cardsrelayAccount}
          compact
          onSignedIn={() => setAuthNeeded(null)}
        />
      )}

      {(authNeeded === "piggy" || (joining && joinable.length > 0)) && piggyAccount && !piggySignedIn && (
        <div ref={joinPanel}>
          <PiggyAccountPanel
            walletId={wallet.walletId}
            status={piggyAccount}
            stored={piggyStored}
            compact
            onSignedIn={() => setAuthNeeded(null)}
          />
        </div>
      )}
      {details}
    </aside>
  );
}
