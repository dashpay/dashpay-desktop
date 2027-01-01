import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetWalletLocalState, giftFavoritesKey } from "../../app/walletLocalState";
import { merchantSections, migrateGiftFavorites, storedGiftFavorites, toggleGiftFavorite } from "./favorites";
import { combineOrders, mergeMerchants, type UnifiedOrder } from "./model";

const merchants = mergeMerchants([], Array.from({ length: 8 }, (_, index) => ({ id: String(index), name: `Shop ${index}` })), []);
const appleStore = { id: "apple-store-usa", name: "Apple USA", country: "US", currency: "USD", inStock: true };
const appleTunes = { ...appleStore, id: "apple-itunes-usa", name: "Apple US" };
const apples = mergeMerchants([], [], [], [appleStore, appleTunes]);
const refreshed = mergeMerchants([], [], [], [{ ...appleStore, inStock: false }, appleTunes]);
const order = (index: number, statusHint: UnifiedOrder["statusHint"] = "complete") => ({
  merchantName: `Shop ${index} Gift Card`, statusHint, currency: "USD",
});

describe("pinned gift card merchants", () => {
  it("takes six distinct available merchants in purchase order, skipping unpaid and cancelled orders", () => {
    const orders = [
      order(9), order(0, "awaitingPayment"), order(0, "cancelled"), order(0, "refunded"),
      { ...order(0), currency: "EUR" }, order(7, "paymentSubmitted"), order(6, "processing"),
      order(7), order(5), order(4), order(3), order(2), order(1),
    ];
    const { pinned, hasFavorites, rest } = merchantSections(merchants, orders, new Set(["missing"]));
    expect(hasFavorites).toBe(false);
    expect(pinned.map((merchant) => merchant.key)).toEqual(["shop 7", "shop 6", "shop 5", "shop 4", "shop 3", "shop 2"]);
    expect(rest).toEqual(merchants.slice(0, 2));
  });

  it("requires exact names but still normalizes aliases and gift card suffixes", () => {
    const catalog = mergeMerchants([], [{ id: "uber", name: "Uber" }, { id: "tj", name: "T.J.Maxx" }], []);
    const orders = ["Uber Eats", "TJX Gift Card $25"].map((merchantName) => ({ ...order(0), merchantName }));
    expect(merchantSections(catalog, orders, new Set()).pinned).toEqual([catalog[1]]);
  });

  it("finds the store of an order that adds words to a seller's own name for the brand", () => {
    const catalog = mergeMerchants([], [{ id: "regal", name: "Regal" }, { id: "dunkin", name: "Dunkin" }], []);
    const orders = ["Regal Cinemas eGift $25", "Dunkin' Donuts Physical Gift Card"].map((merchantName) => ({ ...order(0), merchantName }));
    expect(merchantSections(catalog, orders, new Set()).pinned.map((m) => m.key)).toEqual(["regal", "dunkin"]);
  });

  it("matches Bitrefill purchases to the exact product, even when two names normalize alike", () => {
    const orders = combineOrders([], [], [{
      id: "purchase", merchantId: appleTunes.id, merchantName: appleTunes.name, currency: "USD",
      faceMinor: 2500, paymentMinor: 2500, status: "complete", invoice: null, txid: "abc",
      paymentUnknown: false, country: null, createdAt: 1, expiresAt: 0,
    }]);
    expect(merchantSections(apples, orders, new Set()).pinned).toEqual([apples[1]]);
    expect(merchantSections(refreshed, orders, new Set()).pinned).toEqual(refreshed);
    expect(merchantSections([apples[0]], orders, new Set()).pinned).toEqual([]);
  });

  it("keeps rejected payments visible as submitted without displacing a recent purchase", () => {
    const orders = combineOrders([], [{
      id: "ctx", merchantName: "Shop 7", cents: 2500, status: "rejected", invoice: null, request: null,
      txid: "abc", paymentUnknown: false, createdAt: 2, expiresAt: 0,
    }], [], [{
      id: "cr", merchantId: "cr-6", merchantName: "Shop 6", cents: 2500, currency: "USD", paymentCents: 2500, discountBps: 0,
      status: "rejected", reason: "underpaid", network: "core", invoice: null, txid: "def", paymentUnknown: false, country: null,
      refundAddress: null, createdAt: 1, expiresAt: 0,
    }]);
    expect(orders.map((o) => o.statusHint)).toEqual(["paymentSubmitted", "paymentSubmitted"]);
    const recent = [...orders, ...Array.from({ length: 6 }, (_, i) => order(i))];
    expect(merchantSections(merchants, recent, new Set()).pinned).toEqual(merchants.slice(0, 6));
  });

  it("pins every available favorite in catalog sort order instead of filling with recents", () => {
    const stars = new Set(merchants.slice(1).reverse().map((merchant) => `piggy:${merchant.piggy!.brand.id}`));
    expect(merchantSections(merchants, [order(0)], stars)).toEqual({
      pinned: merchants.slice(1), hasFavorites: true, rest: [merchants[0]],
    });
  });
});

describe("a wallet's favorite stores", () => {
  const store = new Map<string, string>();

  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", {
      get length() {
        return store.size;
      },
      key: (i: number) => [...store.keys()][i] ?? null,
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });

  afterEach(() => vi.unstubAllGlobals());

  it("keeps a star on the second product when the first goes out of stock", () => {
    const key = giftFavoritesKey("w-second", "mainnet", "US");
    toggleGiftFavorite(key, apples[1]);
    expect(JSON.parse(store.get(key)!)).toEqual(["bitrefill:apple-itunes-usa"]);
    expect(merchantSections(refreshed, [], storedGiftFavorites(key)).pinned).toEqual(refreshed);
    toggleGiftFavorite(key, refreshed[0]);
    expect(merchantSections(apples, [], storedGiftFavorites(key)).pinned).toEqual([]);
  });

  it("never transfers a star from the first product to the second", () => {
    const key = giftFavoritesKey("w-first", "mainnet", "US");
    toggleGiftFavorite(key, apples[0]);
    expect(merchantSections(refreshed, [], storedGiftFavorites(key)).pinned).toEqual([]);
    const reversed = mergeMerchants([], [], [], [appleTunes, appleStore]);
    expect(merchantSections(reversed, [], storedGiftFavorites(key)).pinned).toEqual([reversed[1]]);
  });

  it("upgrades legacy names and split keys without guessing between same-name products", () => {
    const key = giftFavoritesKey("w-legacy", "mainnet", "US");
    const catalog = [...refreshed, ...merchants];
    const products = [{ ...appleStore, inStock: false }, appleTunes];
    store.set(key, JSON.stringify(["apple", "shop 1"]));
    migrateGiftFavorites(key, catalog, products);
    expect(merchantSections(catalog, [], storedGiftFavorites(key)).pinned).toEqual([merchants[1]]);
    expect(storedGiftFavorites(key)).toContain("piggy:1");
    migrateGiftFavorites(key, catalog, [appleTunes]);
    expect(merchantSections(catalog, [], storedGiftFavorites(key)).pinned).toEqual([merchants[1]]);
    store.set(key, JSON.stringify(["apple#bitrefill:apple-itunes-usa"]));
    migrateGiftFavorites(key, catalog, products);
    expect(merchantSections(apples, [], storedGiftFavorites(key)).pinned).toEqual([apples[1]]);
  });

  const amazon = { id: "ctx-amz", name: "Amazon", currency: "USD", values: [1000], min: null, max: null, wholeDollarsOnly: false, discountBps: 0, hasLogo: false };
  const piggy = { id: "pg-amz", name: "Amazon" };
  const bitrefill = { ...appleStore, id: "amazon-usa", name: "Amazon USA" };
  const relay = { ...amazon, id: "relay-amz", range: false, delayed: false, shielded: true, countries: ["US"], savings: [], terms: null, instructions: null, links: [] };
  const ctxOnly = mergeMerchants([amazon], [], []);

  describe.each(["CTX", "CardsRelay"])("%s with same-name Bitrefill products", (provider) => {
    const sibling = { ...bitrefill, id: "amazon-other" };
    const products = [{ ...bitrefill, inStock: false }, sibling];
    const catalog = (offers: typeof products) => mergeMerchants(
      provider === "CTX" ? [amazon] : [], [], [], offers, provider === "CardsRelay" ? [relay] : [],
    );

    it("keeps the store starred when a sibling replaces an unavailable product", () => {
      const key = giftFavoritesKey(provider, "mainnet", "US");
      const initial = catalog([bitrefill, sibling]);
      toggleGiftFavorite(key, initial[0]);
      const remaining = catalog(products);
      expect(merchantSections(remaining, [], storedGiftFavorites(key)).pinned).toEqual(remaining);
      toggleGiftFavorite(key, remaining[0]);
      expect(merchantSections(initial, [], storedGiftFavorites(key)).pinned).toEqual([]);
    });

    it.each(["amazon", "unresolved:amazon"])("upgrades %s to the store without choosing a product", (entry) => {
      const key = giftFavoritesKey(provider, "mainnet", "US");
      store.set(key, JSON.stringify([entry]));
      const both = [bitrefill, sibling];
      const initial = catalog(both);
      migrateGiftFavorites(key, initial, both);
      expect([...storedGiftFavorites(key)]).toEqual(["merchant:amazon"]);
      expect(merchantSections(initial, [], storedGiftFavorites(key)).pinned).toEqual([initial[0]]);
      const remaining = catalog(products);
      expect(merchantSections(remaining, [], storedGiftFavorites(key)).pinned).toEqual(remaining);
    });
  });

  it.each([false, true])("keeps a CTX star after PiggyCards sign-out (legacy: %s)", (legacy) => {
    const key = giftFavoritesKey("w-signed-in", "mainnet", "US");
    const combined = mergeMerchants([amazon], [piggy], []);
    if (legacy) {
      store.set(key, JSON.stringify(["amazon"]));
      migrateGiftFavorites(key, combined, []);
    } else {
      toggleGiftFavorite(key, combined[0]);
    }
    expect(merchantSections(ctxOnly, [], storedGiftFavorites(key)).pinned).toEqual(ctxOnly);
    toggleGiftFavorite(key, ctxOnly[0]);
    expect(merchantSections(combined, [], storedGiftFavorites(key)).pinned).toEqual([]);
  });

  it("keeps a CTX star while Bitrefill has no stock", () => {
    const key = giftFavoritesKey("w-stock", "mainnet", "US");
    const combined = mergeMerchants([amazon], [], [], [bitrefill]);
    toggleGiftFavorite(key, combined[0]);
    const refreshed = mergeMerchants([amazon], [], [], [{ ...bitrefill, inStock: false }]);
    expect(merchantSections(refreshed, [], storedGiftFavorites(key)).pinned).toEqual(refreshed);
  });

  it("keeps a CardsRelay and Bitrefill star with either provider, and clears both together", () => {
    const key = giftFavoritesKey("w-relay", "mainnet", "US");
    const combined = mergeMerchants([], [], [], [bitrefill], [relay]);
    const relayOnly = mergeMerchants([], [], [], [], [relay]);
    const bitrefillOnly = mergeMerchants([], [], [], [bitrefill]);
    toggleGiftFavorite(key, combined[0]);
    expect(merchantSections(relayOnly, [], storedGiftFavorites(key)).pinned).toEqual(relayOnly);
    expect(merchantSections(bitrefillOnly, [], storedGiftFavorites(key)).pinned).toEqual(bitrefillOnly);
    toggleGiftFavorite(key, bitrefillOnly[0]);
    expect(merchantSections(relayOnly, [], storedGiftFavorites(key)).pinned).toEqual([]);
  });

  it("follows the starred product if another Bitrefill product takes its place beside CTX", () => {
    const key = giftFavoritesKey("w-siblings", "mainnet", "US");
    const sibling = { ...bitrefill, id: "amazon|other" };
    const catalog = mergeMerchants([amazon], [], [], [sibling, bitrefill]);
    toggleGiftFavorite(key, catalog[0]);
    const reordered = mergeMerchants([amazon], [], [], [bitrefill, sibling]);
    expect(merchantSections(reordered, [], storedGiftFavorites(key)).pinned).toEqual([reordered[1]]);
  });

  it("keeps a merged merchant starred when another provider joins or its offers reorder", () => {
    const key = giftFavoritesKey("w-offers", "mainnet", "US");
    const ctx = { id: "tjx", name: "TJX", currency: "USD", values: [1000], min: null, max: null, wholeDollarsOnly: false, discountBps: 300, hasLogo: false };
    const other = { ...ctx, id: "tj-maxx", name: "T.J.Maxx" };
    const initial = mergeMerchants([ctx, other], [], []);
    toggleGiftFavorite(key, initial[0]);
    const catalog = mergeMerchants([other, ctx], [{ id: "brand", name: "TJ Maxx" }], []);
    expect(merchantSections(catalog, [], storedGiftFavorites(key)).pinned).toEqual(catalog);
    toggleGiftFavorite(key, catalog[0]);
    expect(storedGiftFavorites(key).size).toBe(0);
  });

  it.each(["merchant:regal cinemas", "regal cinemas", "unresolved:regal cinemas"])("keeps the star of a seller's own name (%s) once the brand is one row", (entry) => {
    const key = giftFavoritesKey("w-renamed", "mainnet", "US");
    store.set(key, JSON.stringify([entry]));
    const catalog = mergeMerchants([{ ...amazon, id: "ctx-regal", name: "Regal" }], [], [], [], [{ ...relay, id: "cr-regal", name: "Regal Cinemas" }]);
    migrateGiftFavorites(key, catalog, []);
    expect(merchantSections(catalog, [], storedGiftFavorites(key)).pinned).toEqual(catalog);
    toggleGiftFavorite(key, catalog[0]);
    expect(storedGiftFavorites(key).size).toBe(0);
  });

  it("go with the wallet: a removed wallet restored in the same session has none", () => {
    const key = giftFavoritesKey("w-restored", "testnet", "US");
    toggleGiftFavorite(key, merchants[1]);
    const before = storedGiftFavorites(key);
    expect(storedGiftFavorites(key)).toBe(before);
    expect([...before]).toEqual(["piggy:1"]);
    forgetWalletLocalState("w-restored");
    expect([...storedGiftFavorites(key)]).toEqual([]);
    toggleGiftFavorite(key, merchants[2]);
    expect(JSON.parse(store.get(key) ?? "[]")).toEqual(["piggy:2"]);
  });
});
