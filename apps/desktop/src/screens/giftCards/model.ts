import type { QueryClient } from "@tanstack/react-query";
import type { BitrefillMerchant, BitrefillMerchantDetails, BitrefillOrder, BitrefillOrderDetails, CardsRelayMerchant, CardsRelayOrder, CardsRelayOrderDetails, CtxMerchant, CtxOrder, CtxOrderDetails, CurrencyRate, GiftBrand, GiftBrandSummary, GiftCardProduct, GiftOrder, GiftOrderDetails, Recipient } from "../../api/generated/types";
import { isAppError } from "../../api/backend";
import { formatMinor, minorToDuffs, minorUnits } from "../../format/fiat";
import type { Outcome } from "../pay/model";
import { typedAmount } from "../../format/typedAmount";

export type ProviderId = "ctx" | "piggy" | "bitrefill" | "cardsrelay";

/** The networks CardsRelay serves: its production server on mainnet, its staging server on testnet. */
export const CARDSRELAY_NETWORKS: readonly string[] = ["mainnet", "testnet"];

/** dw-app's refusal (cardsrelay_commands.rs) when CardsRelay asks for more than the user was shown: no order is
 * kept or paid, and the new price is read. */
export const CARDSRELAY_PRICE_CHANGED = "CardsRelay changed this card's price. Check the new one and try again.";

/** dw-app's refusal (cardsrelay.rs) when a card isn't in the currency the user was shown: no order is made. */
export const CARDSRELAY_CURRENCY_CHANGED = "CardsRelay changed this card's currency. Close the card and open it again.";

/** dw-app's refusal (gift_cards/mod.rs) when PiggyCards has fewer of a card left than were asked for: no order is made. */
export const PIGGY_FEWER_LEFT = "PiggyCards does not have that many of this card. Choose fewer.";

export interface CountryOption {
  code: string;
  name: string;
  currency: string;
}

export const SUPPORTED_COUNTRIES: readonly CountryOption[] = [
  { code: "US", name: "United States", currency: "USD" },
  { code: "CA", name: "Canada", currency: "CAD" },
  { code: "GB", name: "United Kingdom", currency: "GBP" },
  { code: "DE", name: "Germany", currency: "EUR" },
  { code: "FR", name: "France", currency: "EUR" },
  { code: "ES", name: "Spain", currency: "EUR" },
  { code: "IT", name: "Italy", currency: "EUR" },
  { code: "NL", name: "Netherlands", currency: "EUR" },
  { code: "SE", name: "Sweden", currency: "SEK" },
  { code: "CH", name: "Switzerland", currency: "CHF" },
  { code: "AT", name: "Austria", currency: "EUR" },
  { code: "BE", name: "Belgium", currency: "EUR" },
  { code: "IE", name: "Ireland", currency: "EUR" },
  { code: "PT", name: "Portugal", currency: "EUR" },
  { code: "PL", name: "Poland", currency: "PLN" },
  { code: "NO", name: "Norway", currency: "NOK" },
  { code: "DK", name: "Denmark", currency: "DKK" },
  { code: "FI", name: "Finland", currency: "EUR" },
  { code: "AU", name: "Australia", currency: "AUD" },
  { code: "NZ", name: "New Zealand", currency: "NZD" },
  { code: "BR", name: "Brazil", currency: "BRL" },
  { code: "MX", name: "Mexico", currency: "MXN" },
  { code: "AR", name: "Argentina", currency: "ARS" },
  { code: "CO", name: "Colombia", currency: "COP" },
  { code: "JP", name: "Japan", currency: "JPY" },
  { code: "SG", name: "Singapore", currency: "SGD" },
  { code: "IN", name: "India", currency: "INR" },
  { code: "PH", name: "Philippines", currency: "PHP" },
  { code: "ZA", name: "South Africa", currency: "ZAR" },
  { code: "AE", name: "United Arab Emirates", currency: "AED" },
];

/** The key of a CardsRelay card listed beside a card of the same name in another currency. */
const besideKey = (nameKey: string, currency: string) => `${nameKey}#cardsrelay${currency === "USD" ? "" : `:${currency}`}`;

/** A row's key without what sets a CardsRelay card apart from one of the same name in another currency. */
export const withoutBeside = (key: string) => key.replace(/#cardsrelay(?::[A-Z]{3})?$/, "");

/** The country CardsRelay gives a card that works anywhere. */
export const ANYWHERE = "GLOBAL";

/** Whether CardsRelay's cards in pounds and euros are on sale. Orders already made for one stay open and can be followed. */
const SELLS_POUNDS_AND_EUROS = false;

/** The CardsRelay listings on sale that work in `country`; one that names no country is listed with the US ones. */
export function cardsrelayIn(listings: readonly CardsRelayMerchant[], country: string): CardsRelayMerchant[] {
  return listings.filter(
    (l) =>
      (SELLS_POUNDS_AND_EUROS || l.currency === "USD") &&
      (l.countries.includes(country) || l.countries.includes(ANYWHERE) || (l.countries.length === 0 && country === "US")),
  );
}

/** What CardsRelay says of the listing `id`, or before one is chosen, of them all: nothing while they differ, or while
 * one is still being read (`reading`). */
export function cardsrelayTexts(offers: readonly CardsRelayMerchant[], id: string | null, reading = false): Pick<CardsRelayMerchant, "terms" | "instructions" | "links"> | null {
  if (id === null && reading) return null;
  const [first, ...rest] = offers.filter((o) => (id === null ? o.values.length > 0 || o.min !== null : o.id === id));
  return first && rest.every((o) => o.terms === first.terms && o.instructions === first.instructions) ? first : null;
}

/** A CardsRelay listing as one per saving it gives, so each amount is quoted with its own: the catalogue's
 * listing, whose amounts are not read yet, stays whole. */
export function cardsrelayBySaving(listing: CardsRelayMerchant): CardsRelayMerchant[] {
  const parts = new Map<string, CardsRelayMerchant>();
  for (const { min, max, discountBps } of listing.savings) {
    const fixed = listing.values.includes(min);
    const key = fixed ? `${discountBps}` : `${min}-${max}`;
    const part = parts.get(key);
    if (part) part.values.push(min);
    else parts.set(key, { ...listing, discountBps, savings: [], values: fixed ? [min] : [], min: fixed ? null : min, max: fixed ? null : max });
  }
  return parts.size > 0 ? [...parts.values()] : [listing];
}

/** Where a seller's card for this merchant works: `country`, the one chosen, when it does there, else the
 * card's own; or `ANYWHERE`. `null` when CardsRelay doesn't say. Of CardsRelay's listings only `listing`, once one is
 * chosen.
 * CTX and PiggyCards sell US cards only. */
export function cardCountry(merchant: UnifiedMerchant, provider: ProviderId, country: string, listing: string | null = null): string | null {
  if (provider === "bitrefill") return merchant.bitrefill?.country || country;
  if (provider === "cardsrelay") {
    const listed = merchant.cardsrelayOffers.filter((l) => listing === null || l.id === listing);
    if (listed.some((l) => l.countries.length === 0)) return null;
    if (listed.every((l) => l.countries.includes(ANYWHERE))) return ANYWHERE;
    if (listed.some((l) => l.countries.includes(country))) return country;
    return listed.flatMap((l) => l.countries).find((c) => c !== ANYWHERE) ?? null;
  }
  return "US";
}

export interface UnifiedMerchant {
  key: string;
  name: string;
  currency: string;
  bestDiscountBps: number;
  minCents: number | null;
  maxCents: number | null;
  hasFixed: boolean;
  hasRange: boolean;
  ctx: CtxMerchant | null;
  ctxOffers: CtxMerchant[];
  piggy: {
    brand: GiftBrand;
    summary: GiftBrandSummary | null;
  } | null;
  bitrefill: BitrefillMerchant | null;
  otherBitrefillIds?: string[];
  cardsrelayOffers: CardsRelayMerchant[];
}

export interface MerchantAmountOptions {
  fixedValues: number[];
  range: {
    min: number;
    max: number;
    wholeDollarsOnly: boolean;
  } | null;
  bestDiscountBps: number;
}

export type ProviderOffer =
  | {
      provider: "ctx";
      merchantId: string;
      discountBps: number;
      paymentCents: number;
      instantDelivery: boolean;
      signedIn: boolean;
    }
  | {
      provider: "piggy";
      brandId: string;
      productId: number;
      productName: string;
      /** The most cards one order can ask for: of the product that has the most (`offerForCards`). */
      maxQuantity: number;
      discountBps: number;
      paymentCents: number;
      instantDelivery: boolean;
      signedIn: boolean;
    }
  | {
      provider: "bitrefill";
      merchantId: string;
      merchantName: string;
      currency: string;
      packageValue: string;
      discountBps: number | null;
      paymentCents: number | null;
      instantDelivery: boolean;
      signedIn: boolean;
      accountSignedIn: boolean;
    }
  | {
      provider: "cardsrelay";
      merchantId: string;
      currency: string;
      /** An order for it can ask to be paid from Shielded. */
      shielded: boolean;
      discountBps: number;
      paymentCents: number;
      instantDelivery: boolean;
      signedIn: boolean;
    };

export interface UnifiedOrder {
  key: string;
  bitrefillId?: string;
  rejected?: boolean;
  provider: ProviderId;
  id: string;
  merchantName: string;
  currency: string;
  cents: number | null;
  paymentCents: number | null;
  expiresAt: number;
  createdAt: number;
  hasTxid: boolean;
  paymentUnknown: boolean;
  statusHint: "awaitingPayment" | "paymentSubmitted" | "processing" | "complete" | "cancelled" | "refunding" | "refunded" | "unknown" | null;
}

/** One brand's card under the names different sellers and the directory give it (read from their US lists on
 * 2026-12-29): the card is the same one, so its sellers share a row. No name is the start of the one it stands for:
 * an order's longer name would be read twice (`orderMatchKey`). */
const MANUAL_ALIASES: Record<string, string> = {
  "albertsons safeway": "albertsons",
  "amazon com": "amazon",
  "baby gap": "babygap",
  "brinker international": "brinker",
  "carnival cruise lines": "carnival cruise",
  charitychoice: "charity choice",
  "cracker barrel old country store": "cracker barrel",
  "dominos pizza": "dominos",
  "dunkin donuts": "dunkin",
  "goodcents deli fresh subs": "goodcents deli",
  "hulu plus": "hulu",
  kayjewelers: "kay jewelers",
  "kentucky fried chicken kfc": "kfc",
  "landrys restaurants": "landrys",
  "nflshop com": "nfl shop",
  "paramount plus": "paramount",
  "princess cruise lines ltd": "princess cruise lines",
  "regal cinemas": "regal",
  "sling tv": "sling",
  "sweetfrog frozen yogurt": "sweetfrog",
  "the home depot": "home depot",
  tjx: "tj maxx",
  "t j maxx": "tj maxx",
  "tj maxx": "tj maxx",
  "tractor supply company": "tractor supply",
  "ulta beauty": "ulta",
  "vic anthonys steakhouse": "vic anthonys",
  "wayfair com": "wayfair",
  "wetgo car wash locations": "wetgo car wash",
  "zappos com": "zappos",
  "zappos com fixed denom": "zappos",
};

/** The other stores a brand's card pays at, by its match key. Albertsons: the card's terms (Safeway Gift Cards, LLC),
 * less Lucky, which takes it in Utah only. */
const ALSO_AT: Record<string, readonly string[]> = {
  albertsons: ["Safeway", "Vons", "Jewel-Osco", "Shaw's", "Acme Markets", "Star Market", "Tom Thumb", "Randalls", "Pavilions", "Carrs", "Haggen", "Andronico's", "Kings", "Balducci's"],
};

/** The other stores `merchant`'s card pays at. */
export const alsoAt = (merchant: Pick<UnifiedMerchant, "key">): readonly string[] => (Object.hasOwn(ALSO_AT, merchant.key) ? ALSO_AT[merchant.key] : []);

const ALWAYS_COUNTRY_SUFFIX_RE =
  /\s*(?:\((?:us|usa|uk|de|fr|es|it|ca|au|br|mx|jp|nl|se|ch|pl|in|sg)\)|\b(?:usd|usa|united states|united kingdom)\b)\s*$/i;
const UPPER_US_UK_SUFFIX_RE = /\s+\b(?:US|UK)\b\s*$/;
const BARE_COUNTRY_SUFFIX_RE =
  /\s+\b(?:germany|canada|france|spain|italy|netherlands|sweden|switzerland|austria|belgium|ireland|portugal|poland|norway|denmark|finland|australia|new zealand|brazil|mexico|argentina|colombia|japan|singapore|india|philippines|south africa)\b\s*$/i;
const BRAND_COUNTRY_PREFIX_RE =
  /^(?:air|bank\s+of|royal|national|visit|discover|made\s+in|taste\s+of|best\s+of|club|team)$/i;

export function cleanMerchantName(raw: string): string {
  let name = raw
    .replace(/&amp;/gi, "&")
    .replace(/[\u2018\u2019]/g, "'")
    .trim();
  for (;;) {
    let next = name
      .replace(/\s*\((?:same day|instant) delivery\)\s*$/i, "")
      .replace(ALWAYS_COUNTRY_SUFFIX_RE, "")
      .replace(UPPER_US_UK_SUFFIX_RE, "")
      .replace(/-usa$/i, "")
      .replace(/[®™]+$/g, "")
      .trim();
    const withoutCountry = next.replace(BARE_COUNTRY_SUFFIX_RE, "").trim();
    if (withoutCountry && withoutCountry !== next && !BRAND_COUNTRY_PREFIX_RE.test(withoutCountry)) {
      next = withoutCountry;
    }
    if (next === name) break;
    name = next;
  }
  return name || raw.trim();
}

export function cleanOrderMerchantName(raw: string): string {
  let name = cleanMerchantName(raw);
  for (;;) {
    const next = name
      .replace(
        /\s+(?:e-?gift|digital\s+gift|gift)\s+cards?(?:\s+\$?\d+(?:\.\d{1,2})?(?:\s*[-–]\s*\$?\d+(?:\.\d{1,2})?)?)?$/i,
        "",
      )
      .replace(/\s+\$?\d+(?:\.\d{1,2})?\s*[-–]\s*\$?\d+(?:\.\d{1,2})?$/i, "")
      .replace(/\s+\$\d+(?:\.\d{1,2})?$/i, "")
      .trim();
    if (next === name) break;
    name = next;
  }
  return name || cleanMerchantName(raw);
}

export function findMerchantForOrder(
  orderName: string,
  merchants: readonly UnifiedMerchant[],
): UnifiedMerchant | null {
  const key = orderMatchKey(cleanOrderMerchantName(orderName));
  if (!key) return null;
  let best: UnifiedMerchant | null = null;
  let bestName = "";
  for (const m of merchants) {
    const name = withoutBeside(m.key);
    if (name !== key && !key.startsWith(`${name} `)) continue;
    if (!best || name.length > bestName.length || (name.length === bestName.length && m.key.length < best.key.length)) {
      best = m;
      bestName = name;
    }
  }
  return best;
}

/** What sellers add to a brand's name for a card of it, as `merchantMatchKey` writes it: "digital gift card 5 usd". A bare number may be part of the name: "Forever 21". */
const CARD_WORDS_RE = /^(?! \d)(?: (?:e|egift|gift|digital|physical|cards?|vouchers?|usa?|uk|usd|gbp|eur|instant|delivery|\d+))+$/;

/** An amount with its currency: "Amazon 25 USD", "Amazon £10", "Amazon 10-500 EUR". */
const NAMED_AMOUNT_RE = /\s(?:[$£€] ?\d[\d.,]*(?: ?[-–] ?[$£€]?\d[\d.,]*)?|\d[\d.,]*(?:[-–]\d[\d.,]*)? ?(?:USD|GBP|EUR|[£€]))(?![\p{L}\p{N}])/giu;

/** An order's name without the last amount in it. */
function withoutNamedAmount(orderName: string): string {
  const last = [...orderName.matchAll(NAMED_AMOUNT_RE)].at(-1);
  return last ? orderName.slice(0, last.index) + orderName.slice(last.index + last[0].length) : orderName;
}

/** The merchant an order's card can be bought from again: the order's own brand, sold in the order's currency. */
export function merchantToBuyAgain(orderName: string, currency: string, merchants: readonly UnifiedMerchant[]): UnifiedMerchant | null {
  const found = findMerchantForOrder(orderName, merchants);
  if (!found) return null;
  const name = withoutBeside(found.key);
  // The amount can be the brand's own: "Forever 21 USD" at Forever 21.
  const ordered = [withoutNamedAmount(orderName), orderName].map((n) => orderMatchKey(cleanOrderMerchantName(n))).find((k) => k === name || k.startsWith(`${name} `));
  const added = ordered?.slice(name.length);
  if (added === undefined || (added && !CARD_WORDS_RE.test(added))) return null;
  return merchants.find((m) => m.currency === currency && withoutBeside(m.key) === name) ?? null;
}

/** A brand's match key, from one an earlier version made of a seller's name for it ("regal cinemas"). */
export const brandKey = (key: string): string => (Object.hasOwn(MANUAL_ALIASES, key) ? MANUAL_ALIASES[key] : key);

export function merchantMatchKey(raw: string): string {
  const cleaned = cleanMerchantName(raw)
    .normalize("NFKC")
    .toLowerCase()
    .replace(/'/g, "")
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
  return brandKey(cleaned);
}

/** An order's match key: a seller's own name for the brand counts with more words after it, too ("Regal Cinemas eGift $25"). */
function orderMatchKey(raw: string): string {
  const key = merchantMatchKey(raw);
  const named = Object.keys(MANUAL_ALIASES).filter((name) => key.startsWith(`${name} `)).sort((a, b) => b.length - a.length)[0];
  return named ? MANUAL_ALIASES[named] + key.slice(named.length) : key;
}

function foldForSearch(text: string): string {
  return text.normalize("NFKD").replace(/\p{M}/gu, "").toLocaleLowerCase();
}

/** A merchant name or a search with case, accents, punctuation and spaces removed. */
export function merchantSearchKey(text: string): string {
  return foldForSearch(text).replace(/[^\p{L}\p{N}]+/gu, "");
}

/** Whether a merchant name matches a search, ignoring case, accents, punctuation and spaces.
 * A search of punctuation alone is matched as typed; a lone accent finds nothing. */
export function matchesMerchantSearch(name: string, query: string): boolean {
  const key = merchantSearchKey(query);
  if (key) return merchantSearchKey(name).includes(key);
  const typed = foldForSearch(query).trim();
  return typed ? foldForSearch(name).includes(typed) : !query.trim();
}

/** Whether a search finds `merchant`: by the name shown, a seller's own name for it, or a store its card also pays at. */
export function findsMerchant(merchant: UnifiedMerchant, query: string): boolean {
  return [
    merchant.name,
    ...merchant.ctxOffers.map((o) => o.name),
    merchant.piggy?.brand.name,
    merchant.bitrefill?.name,
    ...merchant.cardsrelayOffers.map((o) => o.name),
  ].some((name) => name !== undefined && matchesMerchantSearch(name, query)) || storesSearched(merchant, query).length > 0;
}

/** The stores whose name a search begins and `merchant`'s card also pays at, when it does not find the row by the name it shows (`shown`). */
export function storesSearched(merchant: UnifiedMerchant, query: string, shown = merchant.name): string[] {
  const key = merchantSearchKey(query);
  if (!key || matchesMerchantSearch(shown, query)) return [];
  return alsoAt(merchant).filter((name) => merchantSearchKey(name).startsWith(key));
}

export function merchantInitials(name: string): string {
  const words = name
    .normalize("NFKC")
    .replace(/[^\p{L}\p{N}\s]/gu, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) return "?";
  if (words.length === 1) return Array.from(words[0]).slice(0, 2).join("").toUpperCase();
  return (Array.from(words[0])[0] + Array.from(words[1])[0]).toUpperCase();
}

function minOpt(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return Math.min(a, b);
}

function maxOpt(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return Math.max(a, b);
}

export function mergeMerchants(
  ctxMerchants: readonly CtxMerchant[],
  piggyBrands: readonly GiftBrand[],
  piggySummaries: readonly GiftBrandSummary[],
  bitrefillMerchants: readonly BitrefillMerchant[] = [],
  cardsrelayMerchants: readonly CardsRelayMerchant[] = [],
): UnifiedMerchant[] {
  const summaryByBrand = new Map<string, GiftBrandSummary>();
  for (const s of piggySummaries) {
    summaryByBrand.set(s.brandId, s);
  }

  const byKey = new Map<string, UnifiedMerchant>();

  for (const m of ctxMerchants) {
    const cleaned = cleanMerchantName(m.name);
    const key = merchantMatchKey(cleaned);
    if (!key) continue;
    const hasRange = m.min !== null && m.max !== null;
    const hasFixed = m.values.length > 0;
    const minCents = hasRange ? m.min : m.values.length > 0 ? m.values[0] : null;
    const maxCents = hasRange ? m.max : m.values.length > 0 ? m.values[m.values.length - 1] : null;
    const existing = byKey.get(key);
    if (!existing) {
      byKey.set(key, {
        key,
        name: cleaned,
        currency: "USD",
        bestDiscountBps: m.discountBps,
        minCents,
        maxCents,
        hasFixed,
        hasRange,
        ctx: m,
        ctxOffers: [m],
        piggy: null,
        bitrefill: null,
        cardsrelayOffers: [],
      });
      continue;
    }
    existing.ctxOffers.push(m);
    if (m.discountBps > existing.bestDiscountBps) {
      existing.name = cleaned;
      existing.bestDiscountBps = m.discountBps;
      existing.ctx = m;
    }
    existing.hasFixed = existing.hasFixed || hasFixed;
    existing.hasRange = existing.hasRange || hasRange;
    existing.minCents = minOpt(existing.minCents, minCents);
    existing.maxCents = maxOpt(existing.maxCents, maxCents);
  }

  for (const brand of piggyBrands) {
    const cleaned = cleanMerchantName(brand.name);
    const key = merchantMatchKey(cleaned);
    if (!key) continue;
    const summary = summaryByBrand.get(brand.id) ?? null;
    const existing = byKey.get(key);
    if (existing && !existing.piggy) {
      existing.piggy = { brand, summary };
      if (summary !== null) existing.bestDiscountBps = Math.max(existing.bestDiscountBps, summary.discountBps);
      existing.hasFixed = existing.hasFixed || (summary?.hasFixed ?? false);
      existing.hasRange = existing.hasRange || (summary?.hasRange ?? false);
      existing.minCents = minOpt(existing.minCents, summary?.minCents ?? null);
      existing.maxCents = maxOpt(existing.maxCents, summary?.maxCents ?? null);
    } else {
      const rowKey = existing ? `${key}#piggy:${brand.id}` : key;
      byKey.set(rowKey, {
        key: rowKey,
        name: existing ? brand.name.trim() || cleaned : cleaned,
        currency: "USD",
        bestDiscountBps: summary?.discountBps ?? 0,
        minCents: summary?.minCents ?? null,
        maxCents: summary?.maxCents ?? null,
        hasFixed: summary?.hasFixed ?? false,
        hasRange: summary?.hasRange ?? false,
        ctx: null,
        ctxOffers: [],
        piggy: { brand, summary },
        bitrefill: null,
        cardsrelayOffers: [],
      });
    }
  }

  for (const br of bitrefillMerchants) {
    if (!br.inStock) continue;
    const cleaned = cleanMerchantName(br.name);
    const matchKey = merchantMatchKey(cleaned);
    const key = matchKey || `bitrefill:${br.id}`;
    const currency = br.currency || "USD";
    const existing = matchKey ? byKey.get(matchKey) : undefined;
    if (existing && existing.currency === currency && !existing.bitrefill) {
      existing.bitrefill = br;
      // Bitrefill search results omit denominations until the merchant is opened,
      // so the other provider's min/max would understate or misstate the real range.
      existing.minCents = null;
      existing.maxCents = null;
    } else if (!existing && !byKey.has(key)) {
      byKey.set(key, {
        key,
        name: cleaned || br.name.trim() || br.id,
        currency,
        bestDiscountBps: 0,
        minCents: null,
        maxCents: null,
        hasFixed: false,
        hasRange: false,
        ctx: null,
        ctxOffers: [],
        piggy: null,
        bitrefill: br,
        cardsrelayOffers: [],
      });
    } else {
      const rowKey = `${key}#bitrefill:${br.id}`;
      if (existing) (existing.otherBitrefillIds ??= []).push(br.id);
      byKey.set(rowKey, {
        key: rowKey,
        name: br.name.trim() || cleaned || br.id,
        currency,
        bestDiscountBps: 0,
        minCents: null,
        maxCents: null,
        hasFixed: false,
        hasRange: false,
        ctx: null,
        ctxOffers: [],
        piggy: null,
        bitrefill: br,
        cardsrelayOffers: [],
      });
    }
  }

  for (const cr of cardsrelayMerchants) {
    const cleaned = cleanMerchantName(cr.name);
    const nameKey = merchantMatchKey(cleaned);
    if (!nameKey) continue;
    // Beside a card of the same name in another currency, a row of its own: it is a different card.
    const taken = byKey.get(nameKey);
    const key = taken && taken.currency !== cr.currency ? besideKey(nameKey, cr.currency) : nameKey;
    const existing = byKey.get(key);
    if (existing) {
      if (existing.cardsrelayOffers.length === 0 && (existing.ctxOffers.length > 0 || existing.piggy || existing.bitrefill)) {
        existing.minCents = null;
        existing.maxCents = null;
      }
      existing.cardsrelayOffers.push(cr);
      existing.bestDiscountBps = Math.max(existing.bestDiscountBps, cr.discountBps);
      existing.hasFixed = existing.hasFixed || !cr.range;
      existing.hasRange = existing.hasRange || cr.range;
    } else {
      byKey.set(key, {
        key,
        name: cleaned,
        currency: cr.currency,
        bestDiscountBps: cr.discountBps,
        minCents: null,
        maxCents: null,
        hasFixed: !cr.range,
        hasRange: cr.range,
        ctx: null,
        ctxOffers: [],
        piggy: null,
        bitrefill: null,
        cardsrelayOffers: [cr],
      });
    }
  }

  return Array.from(byKey.values());
}

type CtxOffers = CtxMerchant | readonly CtxMerchant[] | null;

function ctxList(ctx: CtxOffers): readonly CtxMerchant[] {
  if (ctx === null) return [];
  return Array.isArray(ctx) ? (ctx as readonly CtxMerchant[]) : [ctx as CtxMerchant];
}

export function resolveAmountOptions(
  ctxOffers: CtxOffers,
  piggyProducts: readonly GiftCardProduct[] | null,
  bitrefill: BitrefillMerchantDetails | null = null,
  cardsrelay: readonly CardsRelayMerchant[] = [],
): MerchantAmountOptions {
  const fixedSet = new Set<number>();
  let rangeMin: number | null = null;
  let rangeMax: number | null = null;
  let anyFractionalRange = false;
  let anyWholeRange = false;
  let bestDiscountBps = 0;

  for (const ctx of [...ctxList(ctxOffers), ...cardsrelay]) {
    bestDiscountBps = Math.max(bestDiscountBps, ctx.discountBps);
    for (const v of ctx.values) fixedSet.add(v);
    if (ctx.min !== null && ctx.max !== null) {
      rangeMin = minOpt(rangeMin, ctx.min);
      rangeMax = maxOpt(rangeMax, ctx.max);
      if (ctx.wholeDollarsOnly) anyWholeRange = true;
      else anyFractionalRange = true;
    }
  }

  for (const p of piggyProducts ?? []) {
    bestDiscountBps = Math.max(bestDiscountBps, p.discountBps);
    for (const v of p.values) fixedSet.add(v);
    if (p.min !== null && p.max !== null) {
      rangeMin = minOpt(rangeMin, p.min);
      rangeMax = maxOpt(rangeMax, p.max);
      anyFractionalRange = true;
    }
  }

  if (bitrefill && bitrefill.inStock && bitrefill.supportsDash) {
    for (const pkg of bitrefill.packages) {
      fixedSet.add(pkg.faceMinor);
    }
    if (bitrefill.minMinor !== null && bitrefill.maxMinor !== null) {
      rangeMin = minOpt(rangeMin, bitrefill.minMinor);
      rangeMax = maxOpt(rangeMax, bitrefill.maxMinor);
      const step = bitrefill.stepMinor ?? 100;
      if (bitrefill.minMinor % 100 === 0 && step % 100 === 0) anyWholeRange = true;
      else anyFractionalRange = true;
    }
  }

  const fixedValues = Array.from(fixedSet).sort((a, b) => a - b);
  const range =
    rangeMin !== null && rangeMax !== null
      ? { min: rangeMin, max: rangeMax, wholeDollarsOnly: anyWholeRange && !anyFractionalRange }
      : null;

  return { fixedValues, range, bestDiscountBps };
}

function piggyProductPriority(p: GiftCardProduct): number {
  const isRange = p.min !== null && p.max !== null;
  if (!isRange && p.values.length === 1 && p.instantDelivery) return 4;
  if (!isRange && p.values.length === 1) return 3;
  if (isRange) return 2;
  return 1;
}

function formatPackageValueFromCents(cents: number): string {
  if (cents % 100 === 0) return String(cents / 100);
  return (cents / 100).toFixed(2).replace(/0+$/, "");
}

function providerRank(p: ProviderId): number {
  if (p === "ctx") return 0;
  if (p === "piggy") return 1;
  if (p === "bitrefill") return 2;
  return 3;
}

/** Whether `listing` sells `cents`: one of its fixed values, or inside its range. */
function listingSells(listing: CtxMerchant | CardsRelayMerchant, cents: number): boolean {
  return listing.values.includes(cents) || (
    listing.min !== null &&
    listing.max !== null &&
    cents >= listing.min &&
    cents <= listing.max &&
    (!listing.wholeDollarsOnly || cents % 100 === 0)
  );
}

/** PiggyCards' products that sell a card of `cents`, the best first. */
const piggyMatches = (cents: number, products: readonly GiftCardProduct[]): GiftCardProduct[] =>
  products
    .filter((p) => (p.min !== null && p.max !== null ? cents >= p.min && cents <= p.max : p.values.includes(cents)))
    .sort((a, b) => b.discountBps - a.discountBps || piggyProductPriority(b) - piggyProductPriority(a));

export function pickOffersForAmount(
  cents: number,
  ctxOffers: CtxOffers,
  piggyBrandId: string | null,
  piggyProducts: readonly GiftCardProduct[] | null,
  signedIn: { ctx: boolean; piggy: boolean; bitrefill?: boolean; cardsrelay?: boolean },
  bitrefill: BitrefillMerchantDetails | null = null,
  cardsrelay: readonly CardsRelayMerchant[] = [],
): ProviderOffer[] {
  const offers: ProviderOffer[] = [];

  for (const ctx of ctxList(ctxOffers)) {
    const fixedMatch = ctx.values.includes(cents);
    const rangeMatch =
      ctx.min !== null &&
      ctx.max !== null &&
      cents >= ctx.min &&
      cents <= ctx.max &&
      (!ctx.wholeDollarsOnly || cents % 100 === 0);
    if (fixedMatch || rangeMatch) {
      offers.push({
        provider: "ctx",
        merchantId: ctx.id,
        discountBps: ctx.discountBps,
        paymentCents: discountedCents(cents, ctx.discountBps),
        instantDelivery: true,
        signedIn: signedIn.ctx,
      });
    }
  }

  if (piggyBrandId && piggyProducts && piggyProducts.length > 0) {
    const matching = piggyMatches(cents, piggyProducts);
    if (matching.length > 0) {
      const best = matching[0];
      offers.push({
        provider: "piggy",
        brandId: piggyBrandId,
        productId: best.id,
        productName: best.name,
        maxQuantity: Math.max(...matching.map((p) => p.maxQuantity)),
        discountBps: best.discountBps,
        paymentCents: discountedCents(cents, best.discountBps),
        instantDelivery: best.instantDelivery,
        signedIn: signedIn.piggy,
      });
    }
  }

  if (bitrefill && bitrefill.inStock && bitrefill.supportsDash) {
    const exactPkg = bitrefill.packages.find((p) => p.faceMinor === cents);
    const step = Math.max(1, bitrefill.stepMinor ?? 100);
    const rangeMatch =
      bitrefill.minMinor !== null &&
      bitrefill.maxMinor !== null &&
      cents >= bitrefill.minMinor &&
      cents <= bitrefill.maxMinor &&
      (cents - bitrefill.minMinor) % step === 0;
    if (exactPkg || rangeMatch) {
      const paymentCents = exactPkg ? exactPkg.paymentMinor : null;
      const discountBps =
        paymentCents !== null && cents > 0
          ? Math.round(((cents - paymentCents) / cents) * 10_000)
          : null;
      offers.push({
        provider: "bitrefill",
        merchantId: bitrefill.id,
        merchantName: cleanMerchantName(bitrefill.name),
        currency: bitrefill.currency || "USD",
        packageValue: exactPkg ? exactPkg.packageValue : formatPackageValueFromCents(cents),
        discountBps,
        paymentCents,
        instantDelivery: true,
        // Bitrefill supports guest checkout without requiring OAuth sign-in.
        signedIn: true,
        accountSignedIn: Boolean(signedIn.bitrefill),
      });
    }
  }

  const relayed = cardsrelay
    .filter((listing) => listingSells(listing, cents))
    .sort((a, b) => b.discountBps - a.discountBps)[0];
  if (relayed) {
    offers.push({
      provider: "cardsrelay",
      merchantId: relayed.id,
      currency: relayed.currency,
      shielded: relayed.shielded,
      discountBps: relayed.discountBps,
      paymentCents: discountedCents(cents, relayed.discountBps, Math.ceil),
      instantDelivery: !relayed.delayed,
      signedIn: Boolean(signedIn.cardsrelay),
    });
  }

  // A known saving first, then an unknown one, then a card sold above face value.
  const tier = (o: ProviderOffer) => (o.discountBps === null ? 1 : o.discountBps < 0 ? 2 : 0);
  offers.sort((a, b) => {
    if (tier(a) !== tier(b)) return tier(a) - tier(b);
    if (a.discountBps !== null && b.discountBps !== null && b.discountBps !== a.discountBps) {
      return b.discountBps - a.discountBps;
    }
    if (a.signedIn !== b.signedIn) return a.signedIn ? -1 : 1;
    if (a.instantDelivery !== b.instantDelivery) return a.instantDelivery ? -1 : 1;
    return providerRank(a.provider) - providerRank(b.provider);
  });

  return offers;
}

export function quoteBlocker(
  offer: ProviderOffer | null,
  { busy, watchOnly, comparing, estimatedShort }: {
    busy: boolean;
    watchOnly: boolean;
    comparing: boolean;
    estimatedShort: boolean;
  },
) {
  if (busy) return "busy";
  if (watchOnly) return "watchOnly";
  if (!offer) return comparing ? "comparing" : "amount";
  if (estimatedShort) return "funds";
  return null;
}

export interface ProviderCatalog {
  provider: ProviderId;
  /** The best discount any of its listings gives; `null` when unknown. */
  discountBps: number | null;
  /** Whether its listings give different discounts, so `discountBps` is only "up to". */
  discountVaries: boolean;
  fixedValues: number[];
  range: { min: number; max: number } | null;
}

function catalogOf(
  provider: ProviderId,
  listings: readonly { discountBps: number | null; values: readonly number[]; min: number | null; max: number | null }[],
): ProviderCatalog {
  const known = listings.flatMap((l) => (l.discountBps === null ? [] : [l.discountBps]));
  let range: { min: number; max: number } | null = null;
  for (const l of listings) {
    if (l.min !== null && l.max !== null) {
      range = range ? { min: Math.min(range.min, l.min), max: Math.max(range.max, l.max) } : { min: l.min, max: l.max };
    }
  }
  return {
    provider,
    discountBps: known.length > 0 ? Math.max(...known) : null,
    discountVaries: new Set(known).size > 1,
    fixedValues: Array.from(new Set(listings.flatMap((l) => l.values))).sort((a, b) => a - b),
    range,
  };
}

/** Each provider's offer for a merchant, built only from the listings already loaded: best
 * discount first, then CTX, PiggyCards, Bitrefill. */
export function providerCatalogs(
  ctxOffers: CtxOffers,
  piggyProducts: readonly GiftCardProduct[] | null,
  bitrefill: BitrefillMerchantDetails | null,
  cardsrelay: readonly CardsRelayMerchant[] = [],
): ProviderCatalog[] {
  const out: ProviderCatalog[] = [];
  const ctx = ctxList(ctxOffers);
  if (ctx.length > 0) out.push(catalogOf("ctx", ctx));
  if (piggyProducts && piggyProducts.length > 0) out.push(catalogOf("piggy", piggyProducts));
  if (bitrefill && bitrefill.inStock && bitrefill.supportsDash) {
    const packages = bitrefill.packages.map((p) => ({
      discountBps: p.faceMinor > 0 && p.paymentMinor !== null ? Math.round(((p.faceMinor - p.paymentMinor) / p.faceMinor) * 10_000) : null,
      values: [p.faceMinor],
      min: null,
      max: null,
    }));
    const range = bitrefill.minMinor !== null && bitrefill.maxMinor !== null
      ? [{ discountBps: null, values: [], min: bitrefill.minMinor, max: bitrefill.maxMinor }]
      : [];
    out.push(catalogOf("bitrefill", [...packages, ...range]));
  }
  const relayed = cardsrelay.filter((l) => l.values.length > 0 || (l.min !== null && l.max !== null));
  if (relayed.length > 0) out.push(catalogOf("cardsrelay", relayed));
  const tier = (c: ProviderCatalog) => (c.discountBps === null ? 1 : c.discountBps < 0 ? 2 : 0);
  return out.sort((a, b) => {
    if (tier(a) !== tier(b)) return tier(a) - tier(b);
    if (a.discountBps !== null && b.discountBps !== null && a.discountBps !== b.discountBps) return b.discountBps - a.discountBps;
    return providerRank(a.provider) - providerRank(b.provider);
  });
}

/** The most PiggyCards sells in one order (piggy.rs `MAX_ORDER_CENTS`). */
const PIGGY_ORDER_CENTS = 250_000;

/** How many cards of `cents` one order from this offer can ask for: only PiggyCards takes more than one. */
export const mostCards = (offer: ProviderOffer | null, cents: number): number =>
  offer?.provider === "piggy" ? Math.max(1, Math.min(offer.maxQuantity, Math.floor(PIGGY_ORDER_CENTS / cents))) : 1;

/** `offer` for an order of `count` cards of `cents`: PiggyCards can sell one value as several products, and the best
 * for one card may have fewer left than another. */
export function offerForCards<T extends ProviderOffer | null>(offer: T, count: number, cents: number, products: readonly GiftCardProduct[] | null): T {
  const product = offer?.provider === "piggy" && count > 1 ? piggyMatches(cents, products ?? []).find((p) => p.maxQuantity >= count) : undefined;
  if (!product) return offer;
  const { id, name, discountBps, instantDelivery } = product;
  return { ...offer, productId: id, productName: name, discountBps, paymentCents: discountedCents(cents, discountBps), instantDelivery };
}

/** Several smaller cards that are worth `cents` together. */
export interface SeveralCards {
  cents: number;
  count: number;
  paymentCents: number;
}

/** The cheapest way to buy `cents` as several cards of one smaller value, when that costs less than `offer`, the best
 * for one card, or nobody sells the amount as one (`null`). Of two that cost the same, the one with fewer cards. */
export function asSeveralCards(cents: number, offer: ProviderOffer | null, products: readonly GiftCardProduct[] | null, brandId: string | null): SeveralCards | null {
  if (offer && offer.paymentCents === null) return null;
  const values = [...new Set((products ?? []).flatMap((p) => p.values))].filter((v) => v < cents && cents % v === 0).sort((a, b) => b - a);
  let best: SeveralCards | null = null;
  const alone = offer?.paymentCents ?? Infinity;
  for (const value of values) {
    const count = cents / value;
    const one = pickOffersForAmount(value, [], brandId, products, { ctx: false, piggy: true })[0] ?? null;
    if (count > mostCards(one, value)) continue;
    const each = offerForCards(one, count, value, products);
    if (!each || each.paymentCents === null) continue;
    const paymentCents = each.paymentCents * count;
    // Each card's price is rounded: a cent a card is no saving.
    if (paymentCents < alone - count && paymentCents < (best?.paymentCents ?? Infinity)) best = { cents: value, count, paymentCents };
  }
  return best;
}

/** Whether the buyer has an account with the offer's seller, signed in. */
export const withAccount = (offer: ProviderOffer): boolean => (offer.provider === "bitrefill" ? offer.accountSignedIn : offer.signedIn);

/** `providers` in their order, those the buyer is signed in to first. */
export const accountsFirst = (providers: readonly ProviderId[], signedIn: Record<ProviderId, boolean>): ProviderId[] =>
  [...providers].sort((a, b) => Number(signedIn[b]) - Number(signedIn[a]));

/** The offer the purchase uses: the user's pick when that provider sells this amount, else the best of the
 * sellers the buyer is signed in to, else the best of all. `offers` comes sorted best first from
 * `pickOffersForAmount`. */
export function chooseOffer(offers: readonly ProviderOffer[], preferred: ProviderId | null): ProviderOffer | null {
  return (preferred ? offers.find((o) => o.provider === preferred) : undefined) ?? offers.find(withAccount) ?? offers[0] ?? null;
}

/** Why a seller has no price for an amount though it may sell it: still asked, no answer, or only told to a signed-in buyer. */
export type NoPrice = "loading" | "failed" | "signIn";

/** The seller the purchase uses for an amount, and its offer. The one `shown` with the amount stays, and so does the
 * buyer's pick, until it has answered and doesn't sell it: while it has no price (`noPrice`) nobody takes its place.
 * `offers` are those for the amount and the number of cards, best first; a seller whose account is not read yet is
 * taken by itself only when no other sells it. With no offer at all, it is one of `others`, which said they sell it and
 * now have no price. */
export function sellerFor(
  offers: readonly ProviderOffer[],
  { shown, preferred, others, noPrice, accountUnread }: {
    shown: ProviderId | null;
    preferred: ProviderId | null;
    others: readonly ProviderId[];
    noPrice: (provider: ProviderId) => NoPrice | undefined;
    accountUnread: (provider: ProviderId) => boolean;
  },
): { offer: ProviderOffer | null; waiting: { provider: ProviderId; noPrice: NoPrice } | null } {
  for (const provider of [shown, preferred]) {
    if (provider === null) continue;
    const offer = offers.find((o) => o.provider === provider);
    if (offer) return { offer, waiting: null };
    const why = noPrice(provider);
    if (why) return { offer: null, waiting: { provider, noPrice: why } };
  }
  for (const provider of offers.length === 0 ? others : []) {
    const why = noPrice(provider);
    if (why) return { offer: null, waiting: { provider, noPrice: why } };
  }
  const read = offers.filter((o) => !accountUnread(o.provider));
  return { offer: chooseOffer(read.length > 0 ? read : offers, null), waiting: null };
}

/** The payment for a provider's invoice: its address and amount exactly as quoted, labelled with
 * the provider that receives it so the confirm step says who is paid. */
export function invoiceRecipient(
  invoice: { address: string; duffs: number },
  provider: string,
  message: string,
): Recipient {
  return { address: invoice.address, amount: invoice.duffs, subtractFeeFromAmount: false, label: provider, message };
}

export function formatDiscountBps(bps: number): string {
  const pct = Math.abs(bps) / 100;
  if (Number.isInteger(pct)) return `${pct}%`;
  return `${pct.toFixed(2).replace(/0+$/, "").replace(/\.$/, "")}%`;
}

/** Converts 1/100th major units (`cents`) to ISO 4217 minor units for `currency`. */
export function centsToIsoMinor(cents: number, currency = "USD"): bigint {
  const code = currency.trim().toUpperCase() || "USD";
  const decimals = minorUnits(code);
  return decimals === 0 ? BigInt(Math.round(cents / 100)) : BigInt(Math.round(cents)) * 10n ** BigInt(Math.max(0, decimals - 2));
}

export function formatMoney(cents: number, currency = "USD"): string {
  const code = currency.trim().toUpperCase() || "USD";
  return formatMinor(centsToIsoMinor(cents, code), code);
}

/** What cards of one value are worth, their number named when there are several: "3 × $50.00". */
export function cardsMoney(count: number, cents: number, currency = "USD"): string {
  return count > 1 ? `${count} × ${formatMoney(cents, currency)}` : formatMoney(cents, currency);
}

/** What a paid order's cards are worth together, and what each is when there are several: "$150.00 (3 × $50.00)". */
export function orderMoney(cards: number, cents: number, currency = "USD"): string {
  return cards > 1 ? `${formatMoney(cents, currency)} (${cardsMoney(cards, cents / cards, currency)})` : formatMoney(cents, currency);
}

export function formatPlainAmount(cents: number, currency = "USD"): string {
  const code = currency.trim().toUpperCase() || "USD";
  const decimals = minorUnits(code);
  if (decimals === 0) return String(Math.round(cents / 100));
  return (cents / 100).toFixed(2);
}

export function chipMoney(cents: number, currency = "USD"): string {
  const code = currency.trim().toUpperCase() || "USD";
  if (code === "USD") {
    return cents % 100 === 0 ? `$${cents / 100}` : `$${(cents / 100).toFixed(2)}`;
  }
  const decimals = minorUnits(code);
  const formatted = formatMoney(cents, code);
  if (decimals > 0 && cents % 100 === 0) {
    return formatted.replace(new RegExp(`[.,]0{${decimals}}(?=\\s|$|\\D*$)`), "");
  }
  return formatted;
}

export function dollars(cents: number): string {
  return (cents / 100).toFixed(2);
}

export function chipDollars(cents: number): string {
  return chipMoney(cents, "USD");
}

const CURRENCY_PREFIX_RE = /^[$€£¥₹₱₩₪฿₫₺₴₦₲₵₡\s]+/;

export function parseCents(text: string): number | null {
  const trimmed = typedAmount(text.trim().replace(CURRENCY_PREFIX_RE, "")) ?? "";
  return /^\d{1,7}(\.\d{1,2})?$/.test(trimmed) ? Math.round(Number(trimmed) * 100) : null;
}

export type AmountProblem = "invalid" | "decimals" | "tooLow" | "tooHigh" | "whole";

/** Why a typed amount is outside a merchant's range, or null when it is inside. */
export function amountProblem(
  text: string,
  range: { min: number; max: number; wholeDollarsOnly: boolean },
  currency = "USD",
): AmountProblem | null {
  const typed = /^(\d+)(?:\.(\d+))?$/.exec(typedAmount(text.trim().replace(CURRENCY_PREFIX_RE, "")) ?? "");
  if (!typed) return "invalid";
  const fraction = typed[2] ?? "";
  const wholeOnly = range.wholeDollarsOnly || minorUnits(currency.trim().toUpperCase() || "USD") === 0;
  if (wholeOnly && /[1-9]/.test(fraction)) return "whole";
  if (fraction.length > 2) return "decimals";
  const cents = Number(typed[1]) * 100 + Number(fraction.padEnd(2, "0"));
  if (cents < range.min) return "tooLow";
  if (cents > range.max) return "tooHigh";
  return null;
}

export function discountedCents(cents: number, discountBps: number, round = Math.round): number {
  const clamped = Math.max(-9_999, Math.min(9_999, Math.round(discountBps)));
  if (clamped === 0) return cents;
  return round((cents * (10_000 - clamped)) / 10_000);
}

export function savingsCents(cents: number, discountBps: number): number {
  return Math.max(0, cents - discountedCents(cents, discountBps));
}

export function presetAmountsForRange(min: number, max: number): number[] {
  const candidates = [1000, 2500, 5000, 10000, 20000, 50000];
  return candidates.filter((c) => c >= min && c <= max).slice(0, 5);
}

/** Only a payment the network accepted moves on to fulfillment; an unknown or failed outcome keeps the result sheet for retry or recovery. */
export function paymentSent(outcome: Outcome): outcome is Extract<Outcome, { kind: "sent" }> {
  return outcome.kind === "sent";
}

/** Grace window after a successful payment broadcast before showing delayed-payment follow-ups. */
export const FULFILLMENT_GRACE_MS = 30_000;

/**
 * Exponential progress curve (6% → 98%) tuned so 7 seconds after send reaches 90%,
 * then asymptotically glides out through the 30-second grace window.
 */
const FULFILLMENT_TAU_SECS = 7 / Math.log(92 / 8);

export function fulfillmentProgressPercent(elapsedMs: number): number {
  const secs = Math.max(0, elapsedMs / 1000);
  return 6 + 92 * (1 - Math.exp(-secs / FULFILLMENT_TAU_SECS));
}

export interface DiscountBreakdown {
  fixedMaxBps: number;
  rangeMaxBps: number;
  modeDiscountsVary: boolean;
  fixedBps: Map<number, number>;
  fixedDiscountsVary: boolean;
  presetBps: Map<number, number>;
  presetDiscountsVary: boolean;
}

interface RangeBand {
  min: number;
  max: number;
  bps: number;
}

class RangeMaxHeap {
  private readonly items: RangeBand[] = [];

  push(item: RangeBand): void {
    const a = this.items;
    a.push(item);
    let i = a.length - 1;
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (a[p].bps >= a[i].bps) break;
      [a[p], a[i]] = [a[i], a[p]];
      i = p;
    }
  }

  bestAt(cents: number): number | undefined {
    const a = this.items;
    while (a.length > 0 && a[0].max < cents) {
      const last = a.pop()!;
      if (a.length === 0) break;
      a[0] = last;
      let i = 0;
      const n = a.length;
      while (true) {
        const l = (i << 1) + 1;
        const r = l + 1;
        let top = i;
        if (l < n && a[l].bps > a[top].bps) top = l;
        if (r < n && a[r].bps > a[top].bps) top = r;
        if (top === i) break;
        [a[i], a[top]] = [a[top], a[i]];
        i = top;
      }
    }
    return a.length > 0 ? a[0].bps : undefined;
  }
}

function sweepBestRates(
  sortedAmounts: readonly number[],
  fixedIndex: Map<number, number>,
  anyRanges: readonly RangeBand[],
  wholeRanges: readonly RangeBand[],
): Map<number, number> {
  const result = new Map<number, number>();
  const anyHeap = new RangeMaxHeap();
  const wholeHeap = new RangeMaxHeap();
  let ai = 0;
  let wi = 0;
  for (const c of sortedAmounts) {
    while (ai < anyRanges.length && anyRanges[ai].min <= c) {
      if (anyRanges[ai].max >= c) anyHeap.push(anyRanges[ai]);
      ai++;
    }
    while (wi < wholeRanges.length && wholeRanges[wi].min <= c) {
      if (wholeRanges[wi].max >= c) wholeHeap.push(wholeRanges[wi]);
      wi++;
    }
    let best = fixedIndex.get(c);
    const anyBest = anyHeap.bestAt(c);
    if (anyBest !== undefined && (best === undefined || anyBest > best)) best = anyBest;
    if (c % 100 === 0) {
      const wholeBest = wholeHeap.bestAt(c);
      if (wholeBest !== undefined && (best === undefined || wholeBest > best)) best = wholeBest;
    }
    result.set(c, best ?? 0);
  }
  return result;
}

export function computeDiscountBreakdown(
  options: MerchantAmountOptions,
  presets: readonly number[],
  ctx: CtxOffers,
  piggyBrandId: string | null,
  piggyProducts: readonly GiftCardProduct[] | null,
  signedIn: { ctx: boolean; piggy: boolean; bitrefill?: boolean; cardsrelay?: boolean },
  bitrefill: BitrefillMerchantDetails | null = null,
  cardsrelay: readonly CardsRelayMerchant[] = [],
): DiscountBreakdown {
  const fixedIndex = new Map<number, number>();
  const recordFixed = (cents: number, bps: number) => {
    const prev = fixedIndex.get(cents);
    if (prev === undefined || bps > prev) fixedIndex.set(cents, bps);
  };
  const anyRanges: RangeBand[] = [];
  const wholeRanges: RangeBand[] = [];
  let rangeMaxOpt: number | null = null;

  for (const m of [...ctxList(ctx), ...cardsrelay]) {
    for (const v of m.values) recordFixed(v, m.discountBps);
    if (m.min !== null && m.max !== null) {
      const band = { min: m.min, max: m.max, bps: m.discountBps };
      if (m.wholeDollarsOnly) wholeRanges.push(band);
      else anyRanges.push(band);
      if (rangeMaxOpt === null || m.discountBps > rangeMaxOpt) rangeMaxOpt = m.discountBps;
    }
  }
  if (piggyBrandId && piggyProducts) {
    for (const p of piggyProducts) {
      for (const v of p.values) recordFixed(v, p.discountBps);
      if (p.min !== null && p.max !== null) {
        anyRanges.push({ min: p.min, max: p.max, bps: p.discountBps });
        if (rangeMaxOpt === null || p.discountBps > rangeMaxOpt) rangeMaxOpt = p.discountBps;
      }
    }
  }
  if (bitrefill && bitrefill.inStock && bitrefill.supportsDash) {
    for (const pkg of bitrefill.packages) {
      const bps =
        pkg.paymentMinor !== null && pkg.faceMinor > 0
          ? Math.max(0, Math.round(((pkg.faceMinor - pkg.paymentMinor) / pkg.faceMinor) * 10_000))
          : 0;
      recordFixed(pkg.faceMinor, bps);
    }
    if (bitrefill.minMinor !== null && bitrefill.maxMinor !== null) {
      anyRanges.push({ min: bitrefill.minMinor, max: bitrefill.maxMinor, bps: 0 });
      if (rangeMaxOpt === null || 0 > rangeMaxOpt) rangeMaxOpt = 0;
    }
  }
  const rangeMaxBps = rangeMaxOpt ?? 0;
  anyRanges.sort((a, b) => a.min - b.min);
  wholeRanges.sort((a, b) => a.min - b.min);
  void signedIn;

  const fixedBps = sweepBestRates(options.fixedValues, fixedIndex, anyRanges, wholeRanges);
  let fixedMaxOpt: number | null = null;
  for (const bps of fixedBps.values()) {
    if (fixedMaxOpt === null || bps > fixedMaxOpt) fixedMaxOpt = bps;
  }
  const fixedMaxBps = fixedMaxOpt ?? 0;

  const sortedPresets = [...presets].sort((a, b) => a - b);
  const presetBps = sweepBestRates(sortedPresets, fixedIndex, anyRanges, wholeRanges);

  const hasFixed = options.fixedValues.length > 0;
  const hasRange = options.range !== null;
  const modeDiscountsVary = hasFixed && hasRange && fixedMaxBps !== rangeMaxBps;
  const fixedDiscountsVary = options.fixedValues.length > 1 && new Set(fixedBps.values()).size > 1;
  const presetValues = Array.from(presetBps.values());
  const presetDiscountsVary =
    presetValues.length > 0 &&
    (new Set(presetValues).size > 1 || presetValues.some((b) => b !== rangeMaxBps));

  return {
    fixedMaxBps,
    rangeMaxBps,
    modeDiscountsVary,
    fixedBps,
    fixedDiscountsVary,
    presetBps,
    presetDiscountsVary,
  };
}

/** A listed order shown until its first read returns; Pay waits for that read to confirm the invoice. */
export function piggyPlaceholder(order: GiftOrder): GiftOrderDetails {
  return { order, invoiceVerifiable: false, status: "awaitingPayment", cards: [] };
}

/** A listed CTX order shown until its first read returns; Pay and Delete wait for that read. */
export function ctxPlaceholder(order: CtxOrder): CtxOrderDetails {
  return { order, invoiceVerifiable: false, finished: false, cardNumber: null, cardPin: null, redeemUrl: null, barcode: null, extras: [], invoiceProblem: null, paymentUnacknowledged: false };
}

/** A listed CardsRelay order shown until its first read returns; Pay and Delete wait for that read. */
export function cardsrelayPlaceholder(order: CardsRelayOrder): CardsRelayOrderDetails {
  return { order, invoiceVerifiable: false, priceChanged: false, finished: false, cards: [], refund: null, partialRefund: null };
}

/** A listed Bitrefill order shown until its first read returns; Pay and Delete wait for that read. */
export function bitrefillPlaceholder(order: BitrefillOrder): BitrefillOrderDetails {
  return { order, invoiceVerifiable: false, finished: false, cards: [] };
}

/** Delete is hidden while a recorded payment's order is unfinished: the provider still owes its card or a refund. */
export function deleteOffered(paymentRecorded: boolean, finished: boolean): boolean {
  return !paymentRecorded || finished;
}

/** How old a price may be for a gift card's DASH estimate, as the Pay step's market-value line. */
export const ESTIMATE_RATE_MAX_AGE_MS = 30 * 60_000;

/** The DASH, in duffs, `paymentMinor` of `currency` costs at the wallet's price; `null` without a
 * price of that currency fetched in the last 30 minutes. */
export function estimateDuffs(
  paymentMinor: number | null,
  currency: string,
  rates: readonly CurrencyRate[] | undefined,
  nowMs: number,
): bigint | null {
  if (paymentMinor === null || paymentMinor <= 0 || !Number.isSafeInteger(paymentMinor)) return null;
  const code = currency.trim().toUpperCase();
  if (!code) return null;
  const rate = rates?.find((r) => r.code === code);
  if (!rate) return null;
  const age = nowMs - rate.rateAt * 1000;
  if (age < 0 || age > ESTIMATE_RATE_MAX_AGE_MS) return null;
  const isoMinor = centsToIsoMinor(paymentMinor, code);
  if (isoMinor <= 0n) return null;
  return minorToDuffs(isoMinor, rate.price, code);
}

export interface Shortfall {
  /** What the card costs, in duffs: an estimate before the provider quotes, the invoice after. */
  needed: bigint;
  /** What the Dash wallet can spend, in duffs. */
  available: bigint;
  quoted: boolean;
}

/** The Dash wallet can't pay `needed`; `null` when it can or either amount is unknown. */
export function shortfall(needed: bigint | number | null, spendable: number | undefined, quoted: boolean): Shortfall | null {
  if (needed === null || spendable === undefined || !Number.isSafeInteger(spendable) || spendable < 0) return null;
  const want = BigInt(needed);
  const have = BigInt(spendable);
  return want > have ? { needed: want, available: have, quoted } : null;
}

/** The shortfall a provider's quote met, from the engine's refusal of it (`send.amount_exceeds_balance` with
 * what the payment needs, network fee included); `null` for any other error. */
export function quotedShortfall(error: unknown): Shortfall | null {
  if (!isAppError(error) || error.code !== "send.amount_exceeds_balance") return null;
  const data = error.data;
  if (data?.kind !== "duffs" || data.needed === null) return null;
  return shortfall(data.needed, data.available, true);
}

export const QUERY_ROOT: Record<ProviderId, string> = {
  piggy: "giftCards",
  ctx: "ctxGiftCards",
  bitrefill: "bitrefillGiftCards",
  cardsrelay: "cardsrelayGiftCards",
};

/** Drops the cached order details, codes and PINs included, of each provider the wallet is signed out of; true when the open order is one of theirs. */
export function forgetSignedOutOrders(
  client: QueryClient,
  walletId: string,
  signedIn: { piggy: boolean; ctx: boolean; bitrefill?: boolean; cardsrelay?: boolean },
  openProvider: ProviderId | null,
): boolean {
  for (const provider of ["piggy", "ctx"] as const) {
    if (!signedIn[provider]) client.removeQueries({ queryKey: [QUERY_ROOT[provider], walletId, "detail"] });
  }
  for (const provider of ["bitrefill", "cardsrelay"] as const) {
    if (signedIn[provider] === false) client.removeQueries({ queryKey: [QUERY_ROOT[provider], walletId, "detail"] });
  }
  return openProvider !== null && signedIn[openProvider] === false;
}

export function cardsrelayStatusHint(o: CardsRelayOrder): UnifiedOrder["statusHint"] {
  switch (o.status) {
    case "unpaid":
      return o.txid !== null ? "paymentSubmitted" : o.paymentUnknown ? "unknown" : "awaitingPayment";
    case "paid":
      return "processing";
    case "fulfilled":
      return "complete";
    case "rejected":
      if (o.reason === "refunded") return "refunded";
      if (o.reason === "refundPending") return "refunding";
      return o.reason === "underpaid" || o.txid !== null ? "paymentSubmitted" : "cancelled";
    default:
      return "unknown";
  }
}

export function combineOrders(
  piggyOrders: readonly GiftOrder[],
  ctxOrders: readonly CtxOrder[],
  bitrefillOrders: readonly BitrefillOrder[] = [],
  cardsrelayOrders: readonly CardsRelayOrder[] = [],
): UnifiedOrder[] {
  const out: UnifiedOrder[] = [];
  for (const o of piggyOrders) {
    out.push({
      key: `piggy:${o.id}`,
      provider: "piggy",
      id: o.id,
      merchantName: cleanOrderMerchantName(o.name),
      currency: "USD",
      cents: o.cents,
      paymentCents: o.cents,
      expiresAt: o.expiresAt,
      createdAt: o.expiresAt > 0 ? Math.max(0, o.expiresAt - 120) : 0,
      hasTxid: o.txid !== null,
      paymentUnknown: o.paymentUnknown,
      statusHint: o.txid !== null ? "paymentSubmitted" : null,
    });
  }
  for (const o of ctxOrders) {
    const statusHint =
      o.status === "unpaid"
        ? o.txid !== null
          ? "paymentSubmitted"
          : o.paymentUnknown
            ? "unknown"
            : "awaitingPayment"
        : o.status === "paid"
          ? "processing"
          : o.status === "fulfilled"
            ? "complete"
            : o.txid !== null
              ? "paymentSubmitted"
              : o.status === "rejected" && !o.paymentUnknown
                ? "cancelled"
                : "unknown";
    out.push({
      key: `ctx:${o.id}`,
      provider: "ctx",
      id: o.id,
      rejected: o.status === "rejected",
      merchantName: cleanOrderMerchantName(o.merchantName || o.id),
      currency: "USD",
      cents: o.cents,
      paymentCents: o.cents,
      expiresAt: o.expiresAt,
      createdAt: o.createdAt,
      hasTxid: o.txid !== null,
      paymentUnknown: o.paymentUnknown,
      statusHint,
    });
  }
  for (const o of bitrefillOrders) {
    const statusHint =
      o.status === "unpaid"
        ? o.txid !== null
          ? "paymentSubmitted"
          : o.paymentUnknown
            ? "unknown"
            : "awaitingPayment"
        : o.status === "processing"
          ? "processing"
          : o.status === "complete"
            ? "complete"
            : o.status === "failed"
              ? "cancelled"
              : "unknown";
    out.push({
      key: `bitrefill:${o.id}`,
      provider: "bitrefill",
      id: o.id,
      bitrefillId: o.merchantId,
      merchantName: cleanOrderMerchantName(o.merchantName || o.id),
      currency: o.currency || "USD",
      cents: o.faceMinor,
      paymentCents: o.paymentMinor,
      expiresAt: o.expiresAt,
      createdAt: o.createdAt,
      hasTxid: o.txid !== null,
      paymentUnknown: o.paymentUnknown,
      statusHint,
    });
  }
  for (const o of cardsrelayOrders) {
    out.push({
      key: `cardsrelay:${o.id}`,
      provider: "cardsrelay",
      id: o.id,
      rejected: o.status === "rejected",
      merchantName: cleanOrderMerchantName(o.merchantName || o.id),
      currency: o.currency,
      cents: o.cents,
      paymentCents: o.paymentCents,
      expiresAt: o.expiresAt,
      createdAt: o.createdAt,
      hasTxid: o.txid !== null,
      paymentUnknown: o.paymentUnknown,
      statusHint: cardsrelayStatusHint(o),
    });
  }
  out.sort((a, b) => b.createdAt - a.createdAt);
  return out;
}

/** Whether a gift-card checkout's confirmation sheet stays open: while the quote is payable, or
 * while a send attempt is already in flight (`preparing` / `sending`) so quote expiry never hides
 * an active payment. */
export function confirmSheetVisible(phaseKind: "editing" | "confirm" | "sending" | "result", payable: boolean, inFlight: boolean): boolean {
  return phaseKind === "confirm" && (payable || inFlight);
}

/** Whether to show the "This payment quote expired" notice: never while a payment is pending or
 * actively in flight. */
export function showExpiredNotice(unpaid: boolean, expired: boolean, pending: boolean, inFlight: boolean): boolean {
  return unpaid && expired && !pending && !inFlight;
}
