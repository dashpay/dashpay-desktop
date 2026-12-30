// One list of places to spend: the directory's merchants (paged by dw-explore) and the gift card
// providers' merchants, one row per merchant. A directory merchant whose name matches a provider's
// merchant carries that offer; a provider's merchant the directory lacks joins as an online one, at
// the place the directory's own order would put it.
//
// Matching is by name only (the providers give no shared id or domain): `merchantMatchKey` folds
// case, accents, punctuation, a country suffix ("… USA", "… Germany") and a few known aliases. Only
// a merchant the directory lists as sold by gift card takes an offer, since a wrong merge (a local
// shop given a chain's card) is worse than the same name twice; a directory name that is the
// whole-word start of exactly one provider's name ("Domino's" and "Domino's Pizza") matches too.

import type { ExploreSort, MerchantScope, MerchantSummary, PaymentFilter } from "../api/generated/types";
import { alsoAt, findsMerchant, merchantMatchKey, storesSearched, type UnifiedMerchant } from "../screens/giftCards/model";

export interface StoreRow {
  key: string;
  name: string;
  /** The directory's merchant, or `null` for one only a gift card provider lists. */
  directory: MerchantSummary | null;
  /** A provider's live offer for it, when one sells its gift cards. */
  gift: UnifiedMerchant | null;
}

export interface MergeQuery {
  text: string;
  scope: MerchantScope;
  payment: PaymentFilter;
  sort: ExploreSort;
  /** Whether a place is chosen: the directory then sorts by distance. */
  located: boolean;
  territory: string | null;
  /** Whether results are constrained to a map viewport (physical places only). */
  bounded?: boolean;
}

/** Brand ids that appear more than once in `items` (per-location search results, or a placeholder
 * frame right after leaving one). */
export function duplicateMerchantIds(items: readonly Pick<MerchantSummary, "merchantId">[]): Set<string> {
  const seen = new Set<string>();
  const dupes = new Set<string>();
  for (const m of items) {
    if (seen.has(m.merchantId)) dupes.add(m.merchantId);
    else seen.add(m.merchantId);
  }
  return dupes;
}

/** A directory row's stable key (and map pin id): per brand when grouped, per row when listing
 * individual locations or when a brand appears more than once. */
export function directoryRowKey(
  d: Pick<MerchantSummary, "merchantId" | "rowId">,
  perLocation: boolean,
  duplicates?: ReadonlySet<string>,
): string {
  return perLocation || duplicates?.has(d.merchantId) ? `d:${d.merchantId}:${d.rowId}` : `d:${d.merchantId}`;
}

/** A provider row's key without its variant suffix ("name#bitrefill:id"). */
const baseKey = (key: string) => key.split("#")[0];

/** SQLite's NOCASE order: ASCII letters folded, the rest by code point. */
function nocase(a: string, b: string): number {
  const x = a.replace(/[A-Z]/g, (c) => c.toLowerCase());
  const y = b.replace(/[A-Z]/g, (c) => c.toLowerCase());
  return x < y ? -1 : x > y ? 1 : 0;
}

/** Where a row falls in the directory's order (dw-explore's `ORDER BY`), as a comparable tuple. */
function rank(row: StoreRow, q: MergeQuery): [number, number, string] {
  const d = row.directory;
  const name = d?.name ?? row.name;
  // Found only as a card that pays at the store searched for: after what the search names itself.
  if (!d && row.gift && storesSearched(row.gift, q.text).length > 0) return [Number.MAX_VALUE, 0, name];
  if (q.sort === "discount") return d && !waits(row, q) ? [-d.discountBps, 0, name] : [-rowDiscount(row), rowDiscount(row) === 0 ? -1 : 1, name];
  if (q.sort === "distance" && q.located) {
    const online = !d || d.kind === "online" || q.scope === "online";
    const km = d?.nearest?.distanceKm;
    // dw-explore's MIN skips a place without coordinates: alone (physical) it sorts first; beside
    // an online row (both), it sorts with the online ones.
    if (!online && km == null) return d!.kind === "physical" ? [-1, 0, name] : [1, 0, name];
    return online ? [1, 0, name] : [0, km!, name];
  }
  return [0, 0, name];
}

function before(a: [number, number, string], b: [number, number, string]): boolean {
  if (a[0] !== b[0]) return a[0] < b[0];
  if (a[1] !== b[1]) return a[1] < b[1];
  return nocase(a[2], b[2]) < 0;
}

/** The catalog's merchants by match key, one per name (a second offer under a name is a row of its
 * own), and the keys in order for the word-start match. */
export interface Offers {
  byKey: Map<string, UnifiedMerchant>;
  sorted: string[];
}

export function offersByKey(catalog: readonly UnifiedMerchant[]): Offers {
  const byKey = new Map<string, UnifiedMerchant>();
  for (const m of catalog) if (m.key === baseKey(m.key)) byKey.set(m.key, m);
  return { byKey, sorted: [...byKey.keys()].sort() };
}

/** A directory merchant's provider offer: by its name's key, else the one provider whose name
 * starts with it word for word, when there is exactly one. */
export function offerFor(d: Pick<MerchantSummary, "name" | "payment">, offers: Offers): UnifiedMerchant | null {
  if (d.payment !== "giftCard") return null;
  const k = merchantMatchKey(d.name);
  if (!k) return null;
  const exact = offers.byKey.get(k);
  if (exact) return exact;
  if (k.length < 4) return null;
  const start = `${k} `;
  let lo = 0;
  let hi = offers.sorted.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (offers.sorted[mid] < start) lo = mid + 1;
    else hi = mid;
  }
  const first = offers.sorted[lo];
  if (!first?.startsWith(start) || offers.sorted[lo + 1]?.startsWith(start)) return null;
  return offers.byKey.get(first) ?? null;
}

/** The provider merchants a query shows that the directory does not: none for Nearby, for "Pay
 * with Dash" or within a region, since they have no place; but a search there still finds a card known
 * to pay at a chain's stores. A second offer under the same name
 * (another PiggyCards brand, a Bitrefill card in another currency) is a row of its own, as it is a
 * different card. */
export function giftOnly(catalog: readonly UnifiedMerchant[], matched: ReadonlySet<string>, q: MergeQuery): UnifiedMerchant[] {
  const text = q.text.trim();
  const placed = q.scope === "nearby" || q.bounded || q.territory;
  if (q.payment === "dash" || (placed && !text)) return [];
  return catalog.filter((m) => (!placed || alsoAt(m).length > 0) && !(m.key === baseKey(m.key) && matched.has(m.key)) && (!text || findsMerchant(m, text)));
}

/** The directory's loaded rows with their offers, and the provider-only merchants placed among
 * them; those that sort after the last loaded row wait until the directory has no more pages.
 * `giftStores` are all the gift card merchants the directory has for this query (every page): with
 * them a provider merchant the directory lists on a later page is known now, and `count` (the
 * provider-only rows the whole list will hold) is exact from the first page. Without them `count`
 * holds only the rows placed so far. `held` are the known rows not placed yet, in order: a favorite
 * among them still leads the list. */
export function mergeStoreRows(
  directory: readonly MerchantSummary[],
  complete: boolean,
  catalog: readonly UnifiedMerchant[],
  q: MergeQuery,
  giftStores: readonly MerchantSummary[] | null = null,
): { rows: StoreRow[]; count: number; held: StoreRow[] } {
  const offers = offersByKey(catalog);
  const matched = new Set<string>();
  const loaded = new Set(directory.map((d) => d.merchantId));
  const later: StoreRow[] = [];
  for (const d of giftStores ?? []) {
    const gift = offerFor(d, offers);
    if (!gift) continue;
    matched.add(gift.key);
    if (!complete && !loaded.has(d.merchantId)) later.push({ key: directoryRowKey(d, false), name: d.name, directory: d, gift });
  }
  const perLocation = q.text.trim() !== "" && (q.scope === "nearby" || (q.scope !== "online" && !!q.bounded));
  const dupes = duplicateMerchantIds(directory);
  const dirRows: StoreRow[] = directory.map((d) => {
    const gift = offerFor(d, offers);
    if (gift) matched.add(gift.key);
    return { key: directoryRowKey(d, perLocation, dupes), name: d.name, directory: d, gift };
  });
  const only = giftOnly(catalog, matched, q).map((m): StoreRow => ({ key: `g:${m.key}`, name: m.name, directory: null, gift: m }));
  const moved = dirRows.filter((r) => waits(r, q));
  const inOrder = moved.length ? dirRows.filter((r) => !moved.includes(r)) : dirRows;
  const waiting = [...only, ...moved];
  const byRank = (a: StoreRow, b: StoreRow) => (before(rank(a, q), rank(b, q)) ? -1 : before(rank(b, q), rank(a, q)) ? 1 : 0);
  waiting.sort(byRank);
  const rows: StoreRow[] = [];
  let j = 0;
  for (const row of inOrder) {
    while (j < waiting.length && before(rank(waiting[j], q), rank(row, q))) rows.push(waiting[j++]);
    rows.push(row);
  }
  if (complete) while (j < waiting.length) rows.push(waiting[j++]);
  const placed = rows.filter((r) => r.directory === null).length;
  return { rows, count: giftStores || complete ? only.length : placed, held: [...waiting.slice(j), ...later].sort(byRank) };
}

/** Sorted by saving, the directory orders by its own figure, which can be a provider's that is off
 * or cannot sell here. A row keeps its directory place unless it shows a smaller saving (or none):
 * then it waits, as a provider-only row does, for the place that saving gives it (one with none,
 * for the directory's first row without a saving), so nothing lands above rows already shown when
 * a page loads. */
const waits = (r: StoreRow, q: MergeQuery) => q.sort === "discount" && r.directory !== null && rowDiscount(r) < r.directory.discountBps;

/** The saving a row shows: only what the store page offers, the live offer of a provider that is on
 * and sells here; never the directory's figure, which can come from one that is off (the adidas
 * "Save 9.5%" that only PiggyCards, switched off, gives). */
export const rowDiscount = (r: StoreRow): number => r.gift?.bestDiscountBps ?? 0;
