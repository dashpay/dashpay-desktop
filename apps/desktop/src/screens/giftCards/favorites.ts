import { useCallback, useSyncExternalStore } from "react";
import type { BitrefillMerchant } from "../../api/generated/types";
import { giftFavoritesKey, readGiftFavorites, writeGiftFavorites } from "../../app/walletLocalState";
import { useGiftCountry } from "./country";
import { brandKey, cleanOrderMerchantName, merchantMatchKey, withoutBeside, type UnifiedMerchant, type UnifiedOrder } from "./model";

// Bitrefill and PiggyCards split same-name products into separate rows. The first
// one in stock gets the bare catalog key, so that key cannot identify either product.
// Cards of one name in two currencies are two stores: a name alone is the one in USD, whichever row has the bare key.
const storeKey = (merchant: UnifiedMerchant) => `merchant:${withoutBeside(merchant.key)}${merchant.currency === "USD" ? "" : `#${merchant.currency}`}`;

function favoriteKeys(merchant: UnifiedMerchant): string[] {
  const keys: string[] = [];
  if (merchant.bitrefill) keys.push(`bitrefill:${encodeURIComponent(merchant.bitrefill.id)}`);
  if (merchant.piggy) keys.push(`piggy:${encodeURIComponent(merchant.piggy.brand.id)}`);
  if (merchant.ctx || merchant.cardsrelayOffers.length) keys.push(storeKey(merchant));
  return keys;
}

// Keep the row's identities in one entry so removing a star clears even an absent
// provider. Product IDs are escaped above. Normalized merchant names contain no "|".
function matchesFavorite(entry: string, keys: string[], merchant: UnifiedMerchant): boolean {
  if (!entry.includes("|")) return keys.includes(entry);
  const saved = entry.split("|");
  // Follow the product if it moved to a separate row. If it left the catalog,
  // the CTX or CardsRelay offer still identifies the store.
  const store = storeKey(merchant);
  if (keys.includes(store) && saved.includes(store) && saved.some((id) => id.startsWith("bitrefill:"))) {
    return !merchant.otherBitrefillIds?.some((id) => saved.includes(`bitrefill:${encodeURIComponent(id)}`));
  }
  for (const key of keys) {
    const prefix = key.slice(0, key.indexOf(":") + 1);
    const previous = saved.find((id) => id.startsWith(prefix));
    if (previous) return previous === key;
  }
  return false;
}

export function isGiftFavorite(merchant: UnifiedMerchant, favorites: ReadonlySet<string>): boolean {
  const keys = favoriteKeys(merchant);
  for (const entry of favorites) if (matchesFavorite(entry, keys, merchant)) return true;
  return false;
}

export function merchantSections(
  merchants: UnifiedMerchant[],
  orders: readonly Pick<UnifiedOrder, "merchantName" | "statusHint" | "currency" | "rejected" | "bitrefillId">[],
  favorites: ReadonlySet<string>,
) {
  const pinned = merchants.filter((merchant) => isGiftFavorite(merchant, favorites));
  const hasFavorites = pinned.length > 0;
  const pinnedKeys = new Set(pinned.map((merchant) => merchant.key));
  if (!hasFavorites) {
    for (const order of orders) {
      if (order.rejected) continue;
      if (order.statusHint !== "complete" && order.statusHint !== "processing" && order.statusHint !== "paymentSubmitted") continue;
      const key = merchantMatchKey(cleanOrderMerchantName(order.merchantName));
      const merchant = order.bitrefillId
        ? merchants.find((m) => m.bitrefill?.id === order.bitrefillId)
        : merchants.find((m) => withoutBeside(m.key) === key && m.currency === order.currency);
      if (!merchant || merchant.currency !== order.currency || pinnedKeys.has(merchant.key)) continue;
      pinned.push(merchant);
      pinnedKeys.add(merchant.key);
      if (pinned.length === 6) break;
    }
  }
  const rest = merchants.filter((merchant) => !pinnedKeys.has(merchant.key));
  return { pinned, hasFavorites, rest };
}

const watchers = new Set<() => void>();
const read = new Map<string, { raw: string | null; favorites: ReadonlySet<string> }>();

function rawOf(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function storedGiftFavorites(key: string): ReadonlySet<string> {
  const raw = rawOf(key);
  const hit = read.get(key);
  if (hit && hit.raw === raw) return hit.favorites;
  // Older split rows stored the product ID after the normalized name, and a brand sellers name differently was a
  // store per name.
  const favorites = new Set([...readGiftFavorites(key)].map((id) =>
    (id.includes(":") ? id : brandKey(id))
      .replace(/^[^#]+#(bitrefill|piggy):(.+)$/, (_, provider, product) => `${provider}:${encodeURIComponent(product)}`)
      .replace(/(?<=^|\|)(merchant|unresolved):([^|#]+)/g, (_, kind, name) => `${kind}:${brandKey(name)}`),
  ));
  read.set(key, { raw, favorites });
  return favorites;
}

/** The wallet's favorite gift card merchants for the country chosen, the same set wherever a star
 * shows (a Stores row, a merchant's purchase). */
export function useGiftFavorites(walletId: string, network: string) {
  const key = giftFavoritesKey(walletId, network, useGiftCountry());
  const favorites = useSyncExternalStore(
    (w) => {
      watchers.add(w);
      return () => void watchers.delete(w);
    },
    () => storedGiftFavorites(key),
    () => storedGiftFavorites(key),
  );
  const toggle = useCallback((merchant: UnifiedMerchant) => toggleGiftFavorite(key, merchant), [key]);
  return { favorites, toggle };
}

export function toggleGiftFavorite(key: string, merchant: UnifiedMerchant): void {
  const next = new Set(storedGiftFavorites(key));
  const keys = favoriteKeys(merchant);
  const matches = [...next].filter((entry) => matchesFavorite(entry, keys, merchant));
  if (matches.length) {
    for (const entry of matches) next.delete(entry);
  } else {
    next.add(keys.join("|"));
  }
  saveFavorites(key, next);
}

export function migrateGiftFavorites(key: string, merchants: readonly UnifiedMerchant[], bitrefill: readonly BitrefillMerchant[]): void {
  const previous = storedGiftFavorites(key);
  const legacy = [...previous].filter((id) => !id.includes(":") || id.startsWith("unresolved:"));
  if (!legacy.length) return;

  // A legacy name alone cannot identify which of two products was starred, even if
  // one of them has since gone out of stock and no longer has a catalog row.
  const ambiguous = new Set(bitrefill.filter((m) => !m.inStock).map((m) => merchantMatchKey(m.name)));
  for (const m of merchants) {
    if (withoutBeside(m.key).includes("#")) ambiguous.add(m.key.split("#")[0]);
  }
  const next = new Set(previous);
  for (const entry of legacy) {
    const id = entry.replace(/^unresolved:/, "");
    const merchant = merchants.find((m) => m.key === id);
    if (!merchant) continue;
    const keys = favoriteKeys(merchant);
    next.delete(entry);
    if (entry !== id || ambiguous.has(id)) {
      next.add(keys.find((key) => key.startsWith("merchant:")) ?? `unresolved:${id}`);
    } else {
      next.add(keys.join("|"));
    }
  }
  if (legacy.some((id) => !next.has(id))) saveFavorites(key, next);
}

function saveFavorites(key: string, next: Set<string>): void {
  writeGiftFavorites(key, next);
  read.set(key, { raw: rawOf(key), favorites: next });
  for (const w of watchers) w();
}
