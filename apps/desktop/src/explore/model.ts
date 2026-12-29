// Explore's pure parts: distance units and labels, the radius steps, discounts as percentages, the
// list queries a screen state stands for, and the Buy Dash providers.

import { addressLines } from "../format/addressLines";
import type { AtmFilter, AtmQuery, Bounds, BuyProvider, ExploreSort, MerchantQuery, MerchantScope, MerchantSummary, PaymentFilter, ProviderOffer } from "../api/generated/types";
import { regionLocale } from "../i18n";
import type { UnifiedMerchant } from "../screens/giftCards/model";

export type DistanceUnit = "km" | "mi";

const KM_PER_MI = 1.609344;
/** Regions that give road distances in miles. */
const MILE_REGIONS = new Set(["US", "AS", "GU", "MP", "VI", "GB", "GG", "IM", "JE", "LR", "MM"]);

export function distanceUnit(locale: string | undefined = regionLocale()): DistanceUnit {
  if (!locale) return "km";
  try {
    return MILE_REGIONS.has(new Intl.Locale(locale).region ?? "") ? "mi" : "km";
  } catch {
    return "km";
  }
}

/** A distance in the user's unit, rounded to what a list needs: one decimal under 10, whole above. */
export function distanceNumber(km: number, unit: DistanceUnit, locale?: string): string {
  const n = unit === "mi" ? km / KM_PER_MI : km;
  const digits = n < 10 ? 1 : 0;
  return new Intl.NumberFormat(locale, { maximumFractionDigits: digits, minimumFractionDigits: n < 0.1 ? 1 : 0 }).format(Math.max(n, 0.1));
}

/** The radius steps the Nearby filter offers, in kilometres, labelled in the user's unit. */
export function radiusSteps(unit: DistanceUnit): { km: number; shown: number }[] {
  const shown = unit === "mi" ? [1, 5, 20, 50] : [2, 10, 30, 80];
  return shown.map((n) => ({ km: unit === "mi" ? n * KM_PER_MI : n, shown: n }));
}

const DEFAULT_RADIUS_STEP = 2;

export interface SpendFilters {
  payment: PaymentFilter;
  sort: ExploreSort;
  radiusStep: number;
  territory: string | null;
}

export const DEFAULT_SPEND_FILTERS: SpendFilters = { payment: "any", sort: "distance", radiusStep: DEFAULT_RADIUS_STEP, territory: null };

export function defaultSpendScope(mobile: boolean): MerchantScope {
  return mobile ? "nearby" : "all";
}

/** How many filters differ from the defaults, for the Filters button's badge. */
export function filtersChanged(f: SpendFilters, scope: MerchantScope, bounded = false): number {
  return [
    f.payment !== "any",
    f.sort !== "distance",
    scope === "nearby" && !bounded && f.radiusStep !== DEFAULT_RADIUS_STEP,
    scope !== "nearby" && !bounded && f.territory !== null,
  ].filter(Boolean).length;
}

const PAGE = 30;

/** Whether a merchant query lists every matching physical location rather than one row per brand. */
export function isPerLocation(scope: MerchantScope, text: string, bounds: Bounds | null): boolean {
  return text.trim() !== "" && (scope === "nearby" || (scope !== "online" && bounds !== null));
}

export function merchantQuery(
  text: string,
  scope: MerchantScope,
  f: SpendFilters,
  at: { lat: number; lon: number } | null,
  unit: DistanceUnit,
  offset: number,
  bounds: Bounds | null = null,
): MerchantQuery {
  const activeBounds = scope === "online" ? null : bounds;
  return {
    text: text.trim(),
    scope,
    payment: f.payment,
    at: at ? { lat: at.lat, lon: at.lon } : null,
    radiusKm: scope === "nearby" && !activeBounds ? radiusSteps(unit)[f.radiusStep].km : null,
    bounds: activeBounds,
    territory: scope === "nearby" || activeBounds ? null : f.territory,
    sort: f.sort,
    offset,
    limit: PAGE,
  };
}

/** What to ask the directory when its gift card stores sell nothing for the country chosen: the ones that
 * take Dash, or nothing (`null`) when only gift cards are wanted. */
export function withoutGiftCardStores(q: MerchantQuery): MerchantQuery | null {
  return q.payment === "giftCard" ? null : { ...q, payment: "dash" };
}

/** ATMs near the chosen place, within `radiusKm` of it (`null`: anywhere, nearest first), or
 * within the map's viewport (`bounds`). */
export function atmQuery(
  text: string,
  filter: AtmFilter,
  at: { lat: number; lon: number } | null,
  offset: number,
  radiusKm: number | null = null,
  bounds: Bounds | null = null,
): AtmQuery {
  return {
    text: text.trim(),
    filter,
    at: at ? { lat: at.lat, lon: at.lon } : null,
    radiusKm: at && !bounds ? radiusKm : null,
    bounds,
    sort: "distance",
    offset,
    limit: PAGE,
  };
}

/** How far "near" reaches by default, the same for Stores and ATMs. */
export const nearRadiusKm = (unit: DistanceUnit): number => radiusSteps(unit)[DEFAULT_RADIUS_STEP].km;

/** The initials a merchant without a logo shows. */
export function monogram(name: string): string {
  const words = name.replace(/[^\p{L}\p{N} ]/gu, " ").trim().split(/\s+/).filter(Boolean);
  const letters = words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? "?").slice(0, 2);
  return letters.toLocaleUpperCase();
}

/** A stable hue for a monogram tile, from the name. */
export function monogramTone(name: string): number {
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.codePointAt(0)!) % 6;
  return h;
}

/** The location line under a merchant's name: the nearest store's street and city. */
export function nearestLine(m: Pick<MerchantSummary, "nearest">): string | null {
  const n = m.nearest;
  if (!n) return null;
  return [addressLines(n.address)[0], n.city].filter(Boolean).join(", ") || null;
}

export interface BuyOption {
  id: Exclude<BuyProvider, "faucet">;
  /** The provider's name: a brand, the same in every language. */
  name: string;
  hintKey: "explore.buy.topper" | "explore.buy.uphold" | "explore.buy.coinbase" | "explore.buy.kraken";
}

export const BUY_OPTIONS: readonly BuyOption[] = [
  { id: "topper", name: "Topper", hintKey: "explore.buy.topper" },
  { id: "uphold", name: "Uphold", hintKey: "explore.buy.uphold" },
  { id: "coinbase", name: "Coinbase", hintKey: "explore.buy.coinbase" },
  { id: "kraken", name: "Kraken", hintKey: "explore.buy.kraken" },
];

/** A gift card seller as the directory names it (`CTX`, `PiggyCards`), as Gift cards knows it. */
export function sellerId(provider: string): "ctx" | "piggy" | "bitrefill" | "cardsrelay" | null {
  const p = provider.toLowerCase();
  return p === "ctx" ? "ctx" : p === "piggycards" ? "piggy" : p === "bitrefill" ? "bitrefill" : p === "cardsrelay" ? "cardsrelay" : null;
}

/** A provider merchant's offers as seller rows: CTX's best, PiggyCards' and Bitrefill's (which
 * names its saving only at checkout). */
export function liveSellers(m: UnifiedMerchant): ProviderOffer[] {
  const out: ProviderOffer[] = [];
  if (m.ctxOffers.length > 0)
    out.push({
      provider: "CTX",
      discountBps: Math.max(...m.ctxOffers.map((o) => o.discountBps)),
      denominations: m.ctxOffers.some((o) => o.min !== null && o.max !== null) ? "min-max" : "fixed",
    });
  if (m.piggy) out.push({ provider: "PiggyCards", discountBps: m.piggy.summary?.discountBps ?? 0, denominations: m.piggy.summary?.hasRange ? "min-max" : m.piggy.summary ? "fixed" : "" });
  if (m.bitrefill) out.push({ provider: "Bitrefill", discountBps: 0, denominations: "" });
  if (m.cardsrelayOffers.length > 0)
    out.push({
      provider: "CardsRelay",
      discountBps: Math.max(...m.cardsrelayOffers.map((o) => o.discountBps)),
      denominations: m.cardsrelayOffers.some((o) => o.min !== null && o.max !== null) ? "min-max" : "fixed",
    });
  return out;
}
