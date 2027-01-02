import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CardsRelayMerchant, CardsRelayOrder } from "../../api/generated/types";
import { isGiftFavorite, merchantSections, storedGiftFavorites, toggleGiftFavorite } from "./favorites";
import {
  cardCountry,
  cardsrelayBySaving,
  cardsrelayIn,
  cardsrelayStatusHint,
  combineOrders,
  findMerchantForOrder,
  merchantToBuyAgain,
  forgetSignedOutOrders,
  mergeMerchants,
  pickOffersForAmount,
  providerCatalogs,
  resolveAmountOptions,
} from "./model";

const listing = (over: Partial<CardsRelayMerchant>): CardsRelayMerchant => ({
  id: "cr-1-fixed",
  name: "Mock Dual",
  currency: "USD",
  values: [],
  min: null,
  max: null,
  wholeDollarsOnly: false,
  discountBps: 70,
  savings: [],
  hasLogo: false,
  delayed: false,
  range: false,
  shielded: true,
  countries: ["US"],
  terms: null,
  instructions: null, links: [],
  ...over,
});

const order = (over: Partial<CardsRelayOrder>): CardsRelayOrder => ({
  id: "o-1",
  merchantId: "cr-1-fixed",
  merchantName: "Mock Dual",
  cents: 2500,
  currency: "USD",
  paymentCents: 2483,
  discountBps: 70,
  status: "unpaid",
  reason: null,
  network: "core",
  invoice: null,
  txid: null,
  paymentUnknown: false,
  refundAddress: null,
  country: null,
  createdAt: 10,
  expiresAt: 0,
  ...over,
});

describe("CardsRelay outside the US", () => {
  it("lists only the cards that work in the country chosen, and its global ones everywhere", () => {
    const us = listing({ id: "us" });
    const anywhere = listing({ id: "global", countries: ["GLOBAL"] });
    const spain = listing({ id: "es", countries: ["ES", "PT"] });
    const unsaid = listing({ id: "unsaid", countries: [] });
    const ids = (country: string) => cardsrelayIn([us, anywhere, spain, unsaid], country).map((l) => l.id);
    expect(ids("US")).toEqual(["us", "global", "unsaid"]);
    expect(ids("ES")).toEqual(["global", "es"]);
    expect(ids("DE")).toEqual(["global"]);
  });

  it("leaves out its cards in pounds and euros", () => {
    const cards = [listing({ id: "usd", countries: ["GLOBAL"] }), listing({ id: "gbp", currency: "GBP", countries: ["GB"] }), listing({ id: "eur", currency: "EUR", countries: ["GLOBAL"] })];
    for (const country of ["GB", "IT", "US"]) expect(cardsrelayIn(cards, country).map((l) => l.id)).toEqual(["usd"]);
  });

  it("keeps its USD card beside a card of the same name in another currency", () => {
    const euro = { id: "nord-spain", name: "Nord VPN Spain", country: "ES", currency: "EUR", inStock: true };
    const cards = [listing({ id: "a", name: "Nord VPN Global", countries: ["GLOBAL"] }), listing({ id: "b", name: "Nord VPN Global", countries: ["GLOBAL"], discountBps: 300 })];
    const rows = mergeMerchants([], [], [], [euro], cards.map((c) => ({ ...c, name: "Nord VPN" })));
    expect(rows.map((r) => [r.key, r.currency])).toEqual([["nord vpn", "EUR"], ["nord vpn#cardsrelay", "USD"]]);
    expect(rows[1].cardsrelayOffers.map((o) => o.id)).toEqual(["a", "b"]);
    expect(rows[1].bestDiscountBps).toBe(300);
    expect(cardCountry(rows[0], "bitrefill", "ES")).toBe("ES");
    expect(cardCountry(rows[1], "cardsrelay", "ES")).toBe("GLOBAL");
    // Both rows keep their own star, and a purchase made in USD leads with the USD one.
    const starred = new Set(["merchant:nord vpn"]);
    expect(rows.map((r) => isGiftFavorite(r, starred))).toEqual([false, true]);
    const bought = { merchantName: "Nord VPN", statusHint: "complete" as const, currency: "USD" };
    expect(merchantSections(rows, [bought], new Set()).pinned).toEqual([rows[1]]);
  });

  it("never says a card works in the country chosen when it doesn't", () => {
    const card = (...countries: string[][]) => mergeMerchants([], [], [], [], countries.map((c, i) => listing({ id: `${i}`, countries: c })))[0];
    expect(cardCountry(card(["US"]), "cardsrelay", "DE")).toBe("US");
    expect(cardCountry(card([]), "cardsrelay", "US")).toBeNull();
    expect(cardCountry(card(["US"], []), "cardsrelay", "US")).toBeNull();
    expect(cardCountry(card(["GLOBAL"], ["US"]), "cardsrelay", "DE")).toBe("US");
    expect(cardCountry(card(["ES", "PT"]), "cardsrelay", "PT")).toBe("PT");
    // The listing chosen says it, not another one of the same name.
    expect(cardCountry(card(["ES", "PT"], ["ES"]), "cardsrelay", "PT", "1")).toBe("ES");
    expect(cardCountry(card(["GLOBAL"], ["US"]), "cardsrelay", "DE", "0")).toBe("GLOBAL");
  });
});

describe("CardsRelay cards in pounds and euros", () => {
  afterEach(() => vi.unstubAllGlobals());
  const pounds = listing({ id: "gbp", currency: "GBP", countries: ["GB"], discountBps: 500 });
  const dollars = listing({ id: "usd", countries: ["GLOBAL"] });
  const bitrefill = (currency: string) => ({ id: `b-${currency}`, name: "Mock Dual UK", country: "GB", currency, inStock: true });

  it("join another seller's card of the same name only in the same currency", () => {
    const [joined, ...none] = mergeMerchants([], [], [], [bitrefill("GBP")], [pounds]);
    expect(none).toEqual([]);
    expect(joined).toMatchObject({ currency: "GBP", bitrefill: { id: "b-GBP" }, cardsrelayOffers: [{ id: "gbp" }], bestDiscountBps: 500 });
    const apart = mergeMerchants([], [], [], [bitrefill("USD")], [pounds]);
    expect(apart.map((r) => [r.key, r.currency, r.cardsrelayOffers.length])).toEqual([["mock dual", "USD", 0], ["mock dual#cardsrelay:GBP", "GBP", 1]]);
  });

  it("are found by an order's name in their own row, once the card bought is gone", () => {
    const rows = mergeMerchants([], [], [], [], [dollars, pounds]);
    const inPounds = rows.filter((r) => r.currency === "GBP");
    expect(inPounds.map((r) => r.key)).toEqual(["mock dual#cardsrelay:GBP"]);
    expect(findMerchantForOrder("Mock Dual", inPounds)).toBe(inPounds[0]);
    expect(findMerchantForOrder("Mock Dual Gift Card £10", inPounds)).toBe(inPounds[0]);
    for (const list of [rows, [...rows].reverse()]) expect(findMerchantForOrder("Mock Dual", list)?.currency).toBe("USD");
  });

  it("are never what \"Buy again\" opens for an order in another currency", () => {
    const onlyPounds = mergeMerchants([], [], [], [], [pounds]);
    expect(onlyPounds.map((r) => [r.key, r.currency])).toEqual([["mock dual", "GBP"]]);
    expect(merchantToBuyAgain("Mock Dual Gift Card $25", "USD", onlyPounds)).toBeNull();
    expect(merchantToBuyAgain("Mock Dual Gift Card £10", "GBP", onlyPounds)).toBe(onlyPounds[0]);
    for (const cards of [[dollars, pounds], [pounds, dollars]]) {
      const rows = mergeMerchants([], [], [], [], cards);
      for (const currency of ["USD", "GBP"]) expect(merchantToBuyAgain("Mock Dual", currency, rows)?.currency).toBe(currency);
      expect(merchantToBuyAgain("Mock Dual", "EUR", rows)).toBeNull();
    }
  });

  it("don't send \"Buy again\" to another brand whose name starts the same", () => {
    const rows = mergeMerchants([], [], [], [], [pounds, listing({ id: "mock", name: "Mock", countries: ["GLOBAL"] })]);
    expect(rows.map((r) => [r.key, r.currency])).toEqual([["mock dual", "GBP"], ["mock", "USD"]]);
    expect(merchantToBuyAgain("Mock Dual", "USD", rows)).toBeNull();
    for (const other of ["Mock Lunch", "Mock Lunch Gift Card $25", "Mock Gift Shop", "Mock 21", "Mock 21 Gift Card $25", "Mock 21 25 USD", "Mock 21 USD $25", "Mock 21 – 25 EUR", "Mock 21 $25", "Mock Lunch 25 USD"]) {
      expect(findMerchantForOrder(other, rows)?.key).toBe("mock");
      expect(merchantToBuyAgain(other, "USD", rows)).toBeNull();
    }
    const own = [
      "Mock", "Mock eGift Card $25", "Mock Gift Card £10", "Mock e-Gift Card 5 USD Instant",
      "Mock 25 USD", "Mock 25 USD (Instant Delivery)", "Mock digital gift card 5 USD (Instant Delivery)", "Mock Digital Gift Card 15-500",
      "Mock $25", "Mock £10", "Mock 25 EUR", "Mock 25€", "Mock 12.50 GBP", "Mock 1,000 USD", "Mock 10-500 USD", "Mock $10 - $500",
    ];
    for (const name of own) {
      expect(merchantToBuyAgain(name, "USD", rows)?.key, name).toBe("mock");
    }
  });

  it("open the brand with a number in its name, not the shorter one beside it", () => {
    const rows = mergeMerchants([], [], [], [], ["Mock", "Mock 21"].map((name) => listing({ id: name, name, countries: ["GLOBAL"] })));
    for (const name of ["Mock 21", "Mock 21 USD", "Mock 21 25 USD", "Mock 21 $25", "Mock 21 Gift Card $25", "Mock 21 USD Gift Card $25"]) {
      expect(merchantToBuyAgain(name, "USD", rows)?.key, name).toBe("mock 21");
    }
    for (const name of ["Mock", "Mock 25 USD", "Mock $21"]) expect(merchantToBuyAgain(name, "USD", rows)?.key, name).toBe("mock");
  });

  it("are a row each beside the same name in dollars, whichever comes first, with a star each that lasts", () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
    for (const cards of [[pounds, dollars], [dollars, pounds]]) {
      const key = `dw.giftFavorites.${cards[0].id}`;
      const row = (list: CardsRelayMerchant[], currency: string) => mergeMerchants([], [], [], [], list).find((r) => r.currency === currency)!;
      const rows = mergeMerchants([], [], [], [], cards);
      expect(new Set(rows.map((r) => r.key)).size).toBe(2);
      expect(rows.map((r) => r.cardsrelayOffers.map((o) => o.id))).toEqual(cards.map((c) => [c.id]));
      toggleGiftFavorite(key, row(cards, "GBP"));
      const starred = (list: CardsRelayMerchant[]) => ["GBP", "USD"].map((c) => isGiftFavorite(row(list, c), storedGiftFavorites(key)));
      expect(starred(cards)).toEqual([true, false]);
      expect(starred([...cards].reverse())).toEqual([true, false]);
      toggleGiftFavorite(key, row(cards, "USD"));
      toggleGiftFavorite(key, row(cards, "GBP"));
      expect(starred(cards)).toEqual([false, true]);
    }
  });

  it("leave a star set before them on the card in dollars, and on Bitrefill's own", () => {
    const rows = mergeMerchants([], [], [], [bitrefill("GBP")], [pounds, dollars]);
    expect(rows.map((r) => r.currency)).toEqual(["GBP", "USD"]);
    expect(rows.map((r) => isGiftFavorite(r, new Set(["merchant:mock dual"])))).toEqual([false, true]);
    expect(rows.map((r) => isGiftFavorite(r, new Set(["bitrefill:b-GBP"])))).toEqual([true, false]);
  });

  it("are listed and led with in their own currency once bought", () => {
    const [bought] = combineOrders([], [], [], [order({ currency: "GBP", cents: 5000, paymentCents: 4750, status: "fulfilled" })]);
    expect(bought).toMatchObject({ currency: "GBP", cents: 5000, paymentCents: 4750 });
    const rows = mergeMerchants([], [], [], [], [dollars, pounds]);
    expect(merchantSections(rows, [bought], new Set()).pinned.map((r) => r.currency)).toEqual(["GBP"]);
  });
});

describe("CardsRelay in the merchant list", () => {
  it("joins a card's fixed and range listings into one merchant, and joins another provider's merchant", () => {
    const [dual] = mergeMerchants([], [], [], [], [
      listing({ id: "cr-1-fixed" }),
      listing({ id: "cr-1-range", range: true, discountBps: 50 }),
    ]);
    expect(dual.cardsrelayOffers.map((o) => o.id)).toEqual(["cr-1-fixed", "cr-1-range"]);
    expect(dual.hasFixed && dual.hasRange).toBe(true);
    expect(dual.bestDiscountBps).toBe(70);

    const ctx = { id: "ctx-1", name: "Mock Dual", values: [1000], min: null, max: null, wholeDollarsOnly: false, discountBps: 300, hasLogo: false };
    const [joined] = mergeMerchants([ctx], [], [], [], [listing({})]);
    expect(joined.ctxOffers).toHaveLength(1);
    expect(joined.cardsrelayOffers).toHaveLength(1);
    expect(joined.minCents).toBeNull();
  });

  it("offers the best listing that sells the amount, and ranks a premium card last", () => {
    const fixed = listing({ values: [1000, 2500], discountBps: 70 });
    const premium = listing({ id: "cr-2-fixed", values: [2500], discountBps: -150 });
    const offers = pickOffersForAmount(2500, [], null, null, { ctx: false, piggy: false, cardsrelay: true }, null, [premium, fixed]);
    expect(offers).toEqual([
      { provider: "cardsrelay", merchantId: "cr-1-fixed", currency: "USD", shielded: true, discountBps: 70, paymentCents: 2483, instantDelivery: true, signedIn: true },
    ]);
    const only = pickOffersForAmount(2500, [], null, null, { ctx: false, piggy: false }, null, [premium]);
    expect(only[0]).toMatchObject({ discountBps: -150, paymentCents: 2538, signedIn: false });
    expect(pickOffersForAmount(5000, [], null, null, { ctx: false, piggy: false }, null, [fixed])).toEqual([]);
    const bitrefill = {
      id: "b-1", name: "Mock Dual", country: "US", currency: "USD", inStock: true, supportsDash: true,
      packages: [], minMinor: 500, maxMinor: 10_000, stepMinor: 100, instructions: null, links: [],
    };
    const ranked = pickOffersForAmount(2500, [], null, null, { ctx: false, piggy: false }, bitrefill, [premium]);
    expect(ranked.map((o) => o.provider)).toEqual(["bitrefill", "cardsrelay"]);
  });

  it("shows a price with a part of a cent rounded up, as the wallet limits the order", () => {
    const price = (cents: number, discountBps: number) =>
      pickOffersForAmount(cents, [], null, null, { ctx: false, piggy: false }, null, [listing({ values: [cents], discountBps })])[0].paymentCents;
    expect([price(1025, 300), price(2303, 72), price(5000, 500), price(1000, -50)]).toEqual([995, 2287, 4750, 1005]);
  });

  it("reads the amounts of loaded listings only", () => {
    const loaded = [listing({ values: [1000, 2500] }), listing({ id: "cr-1-range", range: true, min: 500, max: 10_000 })];
    expect(resolveAmountOptions(null, null, null, loaded)).toMatchObject({ fixedValues: [1000, 2500], range: { min: 500, max: 10_000 } });
    expect(providerCatalogs(null, null, null, [listing({})])).toEqual([]);
    expect(providerCatalogs(null, null, null, loaded).map((c) => c.provider)).toEqual(["cardsrelay"]);
    const premium = [listing({ values: [2500], discountBps: -150 })];
    const bitrefill = {
      id: "b-1", name: "Mock Dual", country: "US", currency: "USD", inStock: true, supportsDash: true,
      packages: [], minMinor: 500, maxMinor: 10_000, stepMinor: 100, instructions: null, links: [],
    };
    expect(providerCatalogs(null, null, bitrefill, premium).map((c) => c.provider)).toEqual(["bitrefill", "cardsrelay"]);
  });
});

describe("a CardsRelay card whose saving depends on the amount", () => {
  const signedIn = { ctx: false, piggy: false };
  const airline = cardsrelayBySaving(listing({
    range: true, min: 2000, max: 250_000, discountBps: -150,
    savings: [{ min: 2000, max: 64_000, discountBps: -150 }, { min: 64_001, max: 187_999, discountBps: 160 }, { min: 188_000, max: 250_000, discountBps: -150 }],
  }));
  const quote = (cents: number) => pickOffersForAmount(cents, null, null, null, signedIn, null, airline).map((o) => [o.discountBps, o.paymentCents]);

  it("quotes each amount of a range with its own saving", () => {
    expect(quote(5000)).toEqual([[-150, 5075]]);
    expect(quote(100_000)).toEqual([[160, 98_400]]);
    expect(quote(200_000)).toEqual([[-150, 203_000]]);
    expect(resolveAmountOptions(null, null, null, airline)).toMatchObject({ range: { min: 2000, max: 250_000 }, bestDiscountBps: 160 });
  });

  it("says its best saving is one of several until an amount is chosen", () => {
    expect(providerCatalogs(null, null, null, airline)).toMatchObject([{ discountBps: 160, discountVaries: true, range: { min: 2000, max: 250_000 } }]);
  });

  it("lets another seller lead where the card costs more than its value, and leads where it saves", () => {
    const bitrefill = {
      id: "b-1", name: "Mock Dual", country: "US", currency: "USD", inStock: true, supportsDash: true,
      packages: [{ packageValue: "50", faceMinor: 5000, paymentMinor: 5000 }, { packageValue: "1000", faceMinor: 100_000, paymentMinor: 100_000 }],
      minMinor: null, maxMinor: null, stepMinor: null, instructions: null, links: [],
    };
    const first = (cents: number) => pickOffersForAmount(cents, null, null, null, signedIn, bitrefill, airline)[0].provider;
    expect([first(5000), first(100_000)]).toEqual(["bitrefill", "cardsrelay"]);
  });

  it("splits fixed values by saving, and keeps a listing whose amounts are not read whole", () => {
    const fixed = cardsrelayBySaving(listing({
      values: [1000, 2500, 5000],
      savings: [{ min: 1000, max: 1000, discountBps: 380 }, { min: 2500, max: 2500, discountBps: 380 }, { min: 5000, max: 5000, discountBps: -30 }],
    }));
    expect(fixed.map((l) => [l.values, l.min, l.discountBps])).toEqual([[[1000, 2500], null, 380], [[5000], null, -30]]);
    const unread = listing({});
    expect(cardsrelayBySaving(unread)).toEqual([unread]);
  });
});

describe("CardsRelay orders", () => {
  it("says what CardsRelay still owes", () => {
    expect(cardsrelayStatusHint(order({}))).toBe("awaitingPayment");
    expect(cardsrelayStatusHint(order({ txid: "ab" }))).toBe("paymentSubmitted");
    expect(cardsrelayStatusHint(order({ status: "paid" }))).toBe("processing");
    expect(cardsrelayStatusHint(order({ status: "fulfilled" }))).toBe("complete");
    expect(cardsrelayStatusHint(order({ status: "rejected", reason: "underpaid" }))).toBe("paymentSubmitted");
    expect(cardsrelayStatusHint(order({ status: "rejected", reason: "quoteExpired", txid: "ab" }))).toBe("paymentSubmitted");
    expect(cardsrelayStatusHint(order({ status: "rejected", reason: "refundPending" }))).toBe("refunding");
    expect(cardsrelayStatusHint(order({ status: "rejected", reason: "refunded" }))).toBe("refunded");
    expect(cardsrelayStatusHint(order({ status: "rejected", reason: "quoteExpired" }))).toBe("cancelled");
  });

  it("lists with the other providers' orders, newest first", () => {
    const listed = combineOrders([], [], [], [order({ id: "old", createdAt: 1 }), order({ id: "new", createdAt: 9 })]);
    expect(listed.map((o) => o.key)).toEqual(["cardsrelay:new", "cardsrelay:old"]);
    expect(listed[0]).toMatchObject({ provider: "cardsrelay", cents: 2500, paymentCents: 2483, currency: "USD" });
  });

  it("drops a signed-out wallet's cached cards", () => {
    const client = new QueryClient();
    client.setQueryData(["cardsrelayGiftCards", "w", "detail", "o-1"], { cards: ["code"] });
    expect(forgetSignedOutOrders(client, "w", { piggy: true, ctx: true, cardsrelay: false }, "cardsrelay")).toBe(true);
    expect(client.getQueryData(["cardsrelayGiftCards", "w", "detail", "o-1"])).toBeUndefined();
  });
});
