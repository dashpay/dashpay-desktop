import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import {
  alsoAt,
  amountProblem,
  bitrefillPlaceholder,
  chipDollars,
  chipMoney,
  cleanMerchantName,
  cleanOrderMerchantName,
  combineOrders,
  computeDiscountBreakdown,
  confirmSheetVisible,
  ctxPlaceholder,
  deleteOffered,
  discountedCents,
  estimateDuffs,
  ESTIMATE_RATE_MAX_AGE_MS,
  findMerchantForOrder,
  findsMerchant,
  storesSearched,
  forgetSignedOutOrders,
  shortfall,
  formatDiscountBps,
  formatMoney,
  orderMoney,
  formatPlainAmount,
  quotedShortfall,
  fulfillmentProgressPercent,
  merchantMatchKey,
  merchantToBuyAgain,
  matchesMerchantSearch,
  mergeMerchants,
  parseCents,
  paymentSent,
  pickOffersForAmount,
  piggyPlaceholder,
  presetAmountsForRange,
  resolveAmountOptions,
  savingsCents,
  showExpiredNotice,
} from "./model";

describe("gift card merchant normalization & merging", () => {
  it("strips USD/USA/US and delivery suffixes so PiggyCards and CTX merge cleanly", () => {
    expect(cleanMerchantName("Amazon USD")).toBe("Amazon");
    expect(cleanMerchantName("Abercrombie &amp; Fitch USD")).toBe("Abercrombie & Fitch");
    expect(cleanMerchantName("Domino’s Pizza")).toBe("Domino's Pizza");
    expect(merchantMatchKey("Amazon USD")).toBe(merchantMatchKey("Amazon"));
    expect(merchantMatchKey("adidas USD")).toBe(merchantMatchKey("Adidas"));
    expect(merchantMatchKey("The Home Depot")).toBe(merchantMatchKey("Home Depot USD"));
    expect(merchantMatchKey("Domino's Pizza")).toBe(merchantMatchKey("Domino's USD"));
  });

  const relay = (id: string, name: string) => ({
    id, name, currency: "USD", values: [], min: null, max: null, wholeDollarsOnly: false, discountBps: 0, savings: [], hasLogo: false,
    delayed: false, range: true, shielded: false, countries: ["US"], terms: null, instructions: null, links: [],
  });
  const refill = (id: string, name: string) => ({ id, name, country: "US", currency: "USD", inStock: true });

  it("puts one brand's card in one row, whatever each seller calls it", () => {
    const merged = mergeMerchants(
      [{ id: "ctx-regal", name: "Regal", values: [], min: 500, max: 50_000, wholeDollarsOnly: false, discountBps: 600, hasLogo: true }],
      [{ id: "1", name: "Albertson's/Safeway" }, { id: "2", name: "Kentucky Fried Chicken (KFC)" }],
      [],
      [refill("albertsons-usa", "Albertsons USA"), refill("safeway-usa", "Safeway USA"), refill("regal-usa", "Regal Cinemas USA"), refill("kfc-usa", "KFC USA")],
      [relay("cr-a", "Albertsons"), relay("cr-r", "Regal Cinemas")],
    );
    expect(merged.map((m) => m.key).sort()).toEqual(["albertsons", "kfc", "regal", "safeway"]);
    const albertsons = merged.find((m) => m.key === "albertsons")!;
    expect([albertsons.piggy?.brand.id, albertsons.bitrefill?.id, albertsons.cardsrelayOffers.map((o) => o.id)]).toEqual(["1", "albertsons-usa", ["cr-a"]]);
    expect(merged.find((m) => m.key === "regal")!.cardsrelayOffers).toHaveLength(1);
  });

  it("finds a merged brand by any seller's name for it, and by a store its card also pays at", () => {
    const [regal, albertsons] = mergeMerchants(
      [{ id: "ctx-regal", name: "Regal", values: [], min: 500, max: 50_000, wholeDollarsOnly: false, discountBps: 600, hasLogo: true }],
      [], [], [refill("regal-usa", "Regal Cinemas USA")], [relay("cr-a", "Albertsons")],
    );
    expect(findsMerchant(regal, "regal cinemas")).toBe(true);
    expect(findsMerchant(regal, "shaws")).toBe(false);
    expect(findsMerchant(albertsons, "shaws")).toBe(true);
    expect(storesSearched(albertsons, "shaws")).toEqual(["Shaw's"]);
    expect(storesSearched(albertsons, "albert")).toEqual([]);
    expect(storesSearched(albertsons, " ")).toEqual([]);
    expect(storesSearched(regal, "shaws")).toEqual([]);
    // The start of the store's name, and never what the row already shows.
    expect(storesSearched(albertsons, "market")).toEqual([]);
    expect(storesSearched(albertsons, "safeway", "Albertson's/Safeway")).toEqual([]);
    expect(alsoAt(albertsons)).not.toContain("Lucky");
  });

  it.each([
    ["Kentucky Fried Chicken (KFC) 25 USD", "KFC"],
    ["NFLShop.com 25 USD", "NFL Shop"],
    ["Regal Cinemas eGift $25", "Regal"],
    ["Wayfair.com E-Gift Card - $25", "Wayfair"],
    ["Dunkin' Donuts Physical Gift Card", "Dunkin"],
    ["Albertson's/Safeway Voucher", "Albertsons"],
    ["Carnival Cruise Lines", "Carnival Cruise"],
    ["Carnival Cruise 25 USD", "Carnival Cruise Lines USA"],
  ])("buys %s again from %s's row", (order, brand) => {
    const catalog = mergeMerchants([], [], [], [], [relay("cr", brand), relay("other", "Another Shop")]);
    expect(merchantToBuyAgain(order, "USD", catalog)).toBe(catalog[0]);
    expect(findMerchantForOrder(order, catalog)).toBe(catalog[0]);
  });

  it("merges CTX and PiggyCards merchants and keeps the higher discount", () => {
    const merged = mergeMerchants(
      [
        { id: "ctx-amz", name: "Amazon", values: [], min: 500, max: 200_000, wholeDollarsOnly: false, discountBps: 100, hasLogo: true },
        { id: "ctx-only", name: "Target", values: [2500, 5000], min: null, max: null, wholeDollarsOnly: false, discountBps: 350, hasLogo: true },
      ],
      [
        { id: "10", name: "Amazon USD" },
        { id: "20", name: "Apple USD" },
      ],
      [
        { brandId: "10", discountBps: 250, hasFixed: true, hasRange: false, minCents: 500, maxCents: 50_000 },
        { brandId: "20", discountBps: 150, hasFixed: true, hasRange: true, minCents: 1000, maxCents: 50_000 },
      ],
    );
    expect(merged).toHaveLength(3);
    const amazon = merged.find((m) => m.key === "amazon")!;
    expect(amazon.name).toBe("Amazon");
    expect(amazon.bestDiscountBps).toBe(250);
    expect(amazon.hasFixed).toBe(true);
    expect(amazon.hasRange).toBe(true);
    expect(amazon.ctx?.id).toBe("ctx-amz");
    expect(amazon.piggy?.brand.id).toBe("10");

    const apple = merged.find((m) => m.key === "apple")!;
    expect(apple.name).toBe("Apple");
    expect(apple.ctx).toBeNull();
    expect(apple.piggy?.brand.id).toBe("20");
  });

  it("cleans PiggyCards product names and matches them back to merchants", () => {
    expect(cleanOrderMerchantName("Amazon digital gift card 5 USD (Instant Delivery)")).toBe("Amazon");
    expect(cleanOrderMerchantName("Target eGift Card $25")).toBe("Target");
    expect(cleanOrderMerchantName("Uber Digital Gift Card 15-500")).toBe("Uber");
    expect(cleanOrderMerchantName("Fixture Groceries")).toBe("Fixture Groceries");

    const merged = mergeMerchants(
      [{ id: "ctx-amz", name: "Amazon", values: [], min: 500, max: 200_000, wholeDollarsOnly: false, discountBps: 100, hasLogo: true }],
      [],
      [],
    );
    expect(findMerchantForOrder("Amazon digital gift card 5 USD (Instant Delivery)", merged)?.key).toBe("amazon");
  });
});

describe("typed amount outside the range", () => {
  const range = { min: 500, max: 100_000, wholeDollarsOnly: false };

  it("says what is wrong with the amount", () => {
    expect(amountProblem("3", range)).toBe("tooLow");
    expect(amountProblem("2000", range)).toBe("tooHigh");
    expect(amountProblem("12.345", range)).toBe("decimals");
    expect(amountProblem("abc", range)).toBe("invalid");
    expect(amountProblem("-5", range)).toBe("invalid");
    expect(amountProblem("12.5", { ...range, wholeDollarsOnly: true })).toBe("whole");
    expect(amountProblem("12.345", { ...range, wholeDollarsOnly: true })).toBe("whole");
    expect(amountProblem("1500.5", { min: 100_000, max: 1_000_000, wholeDollarsOnly: false }, "JPY")).toBe("whole");
    expect(amountProblem("12345678", range)).toBe("tooHigh");
    expect(amountProblem("abc.123", range)).toBe("invalid");
    expect(amountProblem("12.500", range)).toBe("decimals");
  });

  it("finds nothing wrong with an amount in the range", () => {
    expect(amountProblem("12.34", range)).toBeNull();
    expect(amountProblem("$5", range)).toBeNull();
    expect(amountProblem("1000", range)).toBeNull();
    expect(amountProblem("12.00", { ...range, wholeDollarsOnly: true })).toBeNull();
    expect(amountProblem("1500.00", { min: 100_000, max: 1_000_000, wholeDollarsOnly: false }, "JPY")).toBeNull();
  });
});

describe("merchant search", () => {
  const matches = matchesMerchantSearch;

  it("ignores punctuation, spacing, case and accents", () => {
    expect(matches("Applebee's", "applebees")).toBe(true);
    expect(matches("1-800-Flowers.com", "1800 flowers")).toBe(true);
    expect(matches("BURGER KING", "burger king")).toBe(true);
    expect(matches("Café Rio", "cafe")).toBe(true);
    expect(matches("Barnes & Noble", "barnes and")).toBe(false);
  });

  it("still matches a search made only of punctuation", () => {
    expect(matches("Barnes & Noble", "&")).toBe(true);
    expect(matches("Applebee's", "&")).toBe(false);
  });
});

describe("automatic best-discount provider selection", () => {
  const ctx = {
    id: "ctx-amz",
    name: "Amazon",
    values: [],
    min: 500,
    max: 50_000,
    wholeDollarsOnly: false,
    discountBps: 200,
    hasLogo: true,
  };
  const piggyProducts = [
    { id: 1, name: "Amazon 25 USD (Instant Delivery)", values: [2500], min: null, max: null, maxQuantity: 5, discountBps: 450, instantDelivery: true },
    { id: 2, name: "Amazon 50 USD", values: [5000], min: null, max: null, maxQuantity: 5, discountBps: 100, instantDelivery: false },
  ];

  it("picks PiggyCards for $25 (4.5% > 2%) and CTX for $50 (2% > 1%) and CTX for $37.50 (range)", () => {
    const at25 = pickOffersForAmount(2500, ctx, "10", piggyProducts, { ctx: true, piggy: true });
    expect(at25[0].provider).toBe("piggy");
    expect(at25[0].discountBps).toBe(450);

    const at50 = pickOffersForAmount(5000, ctx, "10", piggyProducts, { ctx: true, piggy: true });
    expect(at50[0].provider).toBe("ctx");
    expect(at50[0].discountBps).toBe(200);

    const at3750 = pickOffersForAmount(3750, ctx, "10", piggyProducts, { ctx: true, piggy: true });
    expect(at3750).toHaveLength(1);
    expect(at3750[0].provider).toBe("ctx");
  });

  it("breaks equal-discount ties in favor of an already signed-in provider", () => {
    const tied = pickOffersForAmount(
      2500,
      { ...ctx, discountBps: 450 },
      "10",
      piggyProducts,
      { ctx: false, piggy: true },
    );
    expect(tied[0].provider).toBe("piggy");
  });

  it("aggregates fixed and variable modes cleanly", () => {
    const opts = resolveAmountOptions(ctx, piggyProducts);
    expect(opts.fixedValues).toEqual([2500, 5000]);
    expect(opts.range).toEqual({ min: 500, max: 50_000, wholeDollarsOnly: false });
    expect(opts.bestDiscountBps).toBe(450);
  });

  it("formats discounts and calculates savings", () => {
    expect(formatDiscountBps(500)).toBe("5%");
    expect(formatDiscountBps(350)).toBe("3.5%");
    expect(formatDiscountBps(678)).toBe("6.78%");
    expect(discountedCents(5000, 500)).toBe(4750);
    expect(savingsCents(5000, 500)).toBe(250);
    expect(chipDollars(2500)).toBe("$25");
    expect(chipDollars(1525)).toBe("$15.25");
    expect(parseCents("$25.50")).toBe(2550);
  });

  it("detects per-mode and per-amount discount variation cleanly", () => {
    const amazonCtx = {
      id: "ctx-amz",
      name: "Amazon",
      values: [],
      min: 500,
      max: 200_000,
      wholeDollarsOnly: false,
      discountBps: 0,
      hasLogo: true,
    };
    const amazonPiggy = [
      { id: 1, name: "Amazon 10", values: [1000], min: null, max: null, maxQuantity: 5, discountBps: 250, instantDelivery: true },
      { id: 2, name: "Amazon 50", values: [5000], min: null, max: null, maxQuantity: 5, discountBps: 250, instantDelivery: true },
      { id: 3, name: "Amazon 100", values: [10000], min: null, max: null, maxQuantity: 5, discountBps: 150, instantDelivery: true },
    ];
    const opts = resolveAmountOptions(amazonCtx, amazonPiggy);
    const presets = presetAmountsForRange(500, 200_000);
    const breakdown = computeDiscountBreakdown(opts, presets, amazonCtx, "10", amazonPiggy, { ctx: true, piggy: true });

    expect(breakdown.modeDiscountsVary).toBe(true);
    expect(breakdown.fixedMaxBps).toBe(250);
    expect(breakdown.rangeMaxBps).toBe(0);
    expect(breakdown.fixedDiscountsVary).toBe(true);
    expect(breakdown.fixedBps.get(1000)).toBe(250);
    expect(breakdown.fixedBps.get(10000)).toBe(150);
    expect(breakdown.presetDiscountsVary).toBe(true);
    expect(breakdown.presetBps.get(1000)).toBe(250);
    expect(breakdown.presetBps.get(5000)).toBe(250);
    expect(breakdown.presetBps.get(20000)).toBe(0);
  });

  it("ramps fulfillment progress exponentially to 90% at 7s and approaches 98% by 30s", () => {
    expect(fulfillmentProgressPercent(0)).toBeCloseTo(6, 1);
    expect(fulfillmentProgressPercent(7_000)).toBeCloseTo(90, 1);
    expect(fulfillmentProgressPercent(15_000)).toBeGreaterThan(95);
    expect(fulfillmentProgressPercent(30_000)).toBeLessThanOrEqual(98);
    expect(fulfillmentProgressPercent(30_000)).toBeGreaterThan(fulfillmentProgressPercent(7_000));
  });

  it("combineOrders labels wallet-submitted CTX orders as paymentSubmitted and preserves unknown payment state and null cents", () => {
    const combined = combineOrders(
      [
        {
          id: "piggy-unknown",
          name: "Groceries",
          cents: 2500, quantity: 1,
          expiresAt: 0,
          invoice: null,
          txid: null,
          paymentUnknown: true,
        },
      ],
      [
        {
          id: "ctx-submitted",
          merchantName: "Coffee",
          cents: null,
          status: "unpaid",
          invoice: null, request: null,
          txid: "abc123",
          paymentUnknown: false,
          createdAt: 300,
          expiresAt: 0,
        },
        {
          id: "ctx-unknown",
          merchantName: "Books",
          cents: 1500,
          status: "unpaid",
          invoice: null, request: null,
          txid: null,
          paymentUnknown: true,
          createdAt: 200,
          expiresAt: 0,
        },
      ],
    );
    expect(combined.find((o) => o.id === "ctx-submitted")).toMatchObject({
      statusHint: "paymentSubmitted",
      hasTxid: true,
      cents: null,
    });
    expect(combined.find((o) => o.id === "ctx-unknown")).toMatchObject({
      statusHint: "unknown",
      paymentUnknown: true,
    });
    expect(combined.find((o) => o.id === "piggy-unknown")).toMatchObject({
      paymentUnknown: true,
      hasTxid: false,
    });
  });

  it("combineOrders never lists a CTX order money left for as cancelled", () => {
    const ctx = (id: string, txid: string | null, paymentUnknown: boolean) => ({
      id, merchantName: "Coffee", cents: 2500, status: "rejected" as const, invoice: null, request: null, txid, paymentUnknown, createdAt: 1, expiresAt: 0,
    });
    const combined = combineOrders([], [ctx("paid", "abc123", false), ctx("maybe", null, true), ctx("never", null, false)]);
    expect(combined.find((o) => o.id === "paid")?.statusHint).toBe("paymentSubmitted");
    expect(combined.find((o) => o.id === "maybe")?.statusHint).toBe("unknown");
    expect(combined.find((o) => o.id === "never")?.statusHint).toBe("cancelled");
  });
});

describe("offers that cover the amount survive the catalog merge", () => {
  const tjMaxx = { id: "ctx-tjmaxx", name: "T.J.Maxx", values: [], min: 300, max: 50_000, wholeDollarsOnly: false, discountBps: 470, hasLogo: true };
  const tjx = { id: "ctx-tjx", name: "TJX", values: [], min: 500, max: 50_000, wholeDollarsOnly: false, discountBps: 850, hasLogo: true };

  it("keeps the $3 T.J.Maxx offer beside the better $5 TJX one", () => {
    const [merchant, ...rest] = mergeMerchants([tjMaxx, tjx], [], []);
    expect(rest).toHaveLength(0);
    expect(merchant.ctx?.id).toBe("ctx-tjx");
    expect(merchant.bestDiscountBps).toBe(850);
    expect(merchant.minCents).toBe(300);
    expect(merchant.ctxOffers.map((m) => m.id).sort()).toEqual(["ctx-tjmaxx", "ctx-tjx"]);
    expect(resolveAmountOptions(merchant.ctxOffers, null).range?.min).toBe(300);

    const at4 = pickOffersForAmount(400, merchant.ctxOffers, null, null, { ctx: true, piggy: false });
    expect(at4).toHaveLength(1);
    expect(at4[0]).toMatchObject({ provider: "ctx", merchantId: "ctx-tjmaxx", discountBps: 470 });

    const at10 = pickOffersForAmount(1000, merchant.ctxOffers, null, null, { ctx: true, piggy: false });
    expect(at10[0]).toMatchObject({ provider: "ctx", merchantId: "ctx-tjx", discountBps: 850 });
  });

  it("keeps it whichever order the catalog lists them in", () => {
    const [merchant] = mergeMerchants([tjx, tjMaxx], [], []);
    const at4 = pickOffersForAmount(400, merchant.ctxOffers, null, null, { ctx: true, piggy: false });
    expect(at4[0]).toMatchObject({ merchantId: "ctx-tjmaxx" });
  });
});

describe("PiggyCards net discount below zero", () => {
  const ctx = { id: "ctx-a", name: "Shop", values: [2500], min: null, max: null, wholeDollarsOnly: false, discountBps: 0, hasLogo: true };
  const piggy = (discountBps: number) => [
    { id: 7, name: "Shop 25 (Instant Delivery)", values: [2500], min: null, max: null, maxQuantity: 5, discountBps, instantDelivery: true },
  ];
  const signedIn = { ctx: true, piggy: true };

  it("a 100 bps discount under a 150 bps fee loses to no discount", () => {
    const offers = pickOffersForAmount(2500, ctx, "10", piggy(-50), signedIn);
    expect(offers.map((o) => [o.provider, o.discountBps])).toEqual([["ctx", 0], ["piggy", -50]]);
    expect(discountedCents(2500, -50)).toBe(2513);
    expect(savingsCents(2500, -50)).toBe(0);
  });

  it("a stocked brand below zero keeps its place over an alias with no catalog entry", () => {
    const [merchant] = mergeMerchants(
      [],
      [{ id: "1", name: "Dominos Pizza" }, { id: "2", name: "Domino's" }],
      [{ brandId: "1", discountBps: -50, hasFixed: true, hasRange: false, minCents: 2500, maxCents: 2500 }],
    );
    expect(merchant.piggy?.brand.id).toBe("1");
    expect(merchant.bestDiscountBps).toBe(-50);
  });

  it("a net discount above zero still wins", () => {
    const offers = pickOffersForAmount(2500, ctx, "10", piggy(50), signedIn);
    expect(offers[0]).toMatchObject({ provider: "piggy", discountBps: 50 });
  });
});

describe("signing out of a provider", () => {
  it("drops that provider's cached codes and PINs and closes its open order", () => {
    const client = new QueryClient();
    const piggyKey = ["giftCards", "w1", "detail", "p1"];
    const ctxKey = ["ctxGiftCards", "w1", "detail", "c1"];
    client.setQueryData(piggyKey, { cards: [{ code: "FIXTURE-CODE", pin: "0000" }] });
    client.setQueryData(ctxKey, { cardNumber: "FIXTURE-CTX", cardPin: "1111" });

    expect(forgetSignedOutOrders(client, "w1", { piggy: false, ctx: true }, "piggy")).toBe(true);
    expect(client.getQueryData(piggyKey)).toBeUndefined();
    expect(client.getQueryData(ctxKey)).toBeDefined();

    expect(forgetSignedOutOrders(client, "w1", { piggy: true, ctx: false }, "piggy")).toBe(false);
    expect(client.getQueryData(ctxKey)).toBeUndefined();

    expect(forgetSignedOutOrders(client, "w1", { piggy: true, ctx: true }, "ctx")).toBe(false);
    client.clear();
  });
});

describe("after a gift card payment's broadcast", () => {
  it("only a sent payment skips the result sheet; unknown and failed outcomes keep it for retry or recovery", () => {
    expect(paymentSent({ kind: "sent", txid: "ab".repeat(32), amount: 1, fee: 1 })).toBe(true);
    expect(
      paymentSent({ kind: "unknown", text: "Maybe sent", retry: true, txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 1, fee: 1 }),
    ).toBe(false);
    expect(paymentSent({ kind: "failed", text: "Not sent" })).toBe(false);
  });

  it("discountedCents reflects negative net discounts while savingsCents stays non-negative", () => {
    expect(discountedCents(2500, -150)).toBe(2538);
    expect(savingsCents(2500, -150)).toBe(0);
    expect(discountedCents(2500, 500)).toBe(2375);
    expect(savingsCents(2500, 500)).toBe(125);
  });
});

describe("an open gift card order", () => {
  const invoice = { address: "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", duffs: 12_345_678 };

  it("offers Pay only after a fresh read confirms the invoice, never from the listed order", () => {
    const piggy = piggyPlaceholder({
      id: "p1", name: "Fixture", cents: 2500, quantity: 1, expiresAt: 4_000_000_000, invoice, txid: null, paymentUnknown: false,
    });
    expect(piggy.invoiceVerifiable).toBe(false);
    expect(piggy.order.invoice).toEqual(invoice);
    const ctx = ctxPlaceholder({
      id: "c1", merchantName: "Fixture", cents: 2500, status: "unpaid", invoice, request: null, txid: null,
      paymentUnknown: false, createdAt: 1, expiresAt: 4_000_000_000,
    });
    expect(ctx.invoiceVerifiable).toBe(false);
    expect(ctx.finished).toBe(false);
    expect(ctx.order.invoice).toEqual(invoice);
  });

  it("hides Delete while a recorded payment's order is unfinished", () => {
    expect(deleteOffered(true, false)).toBe(false);
    expect(deleteOffered(true, true)).toBe(true);
    expect(deleteOffered(false, false)).toBe(true);
    expect(deleteOffered(false, true)).toBe(true);
  });

  it("merges Bitrefill merchants, ranks discounted offers ahead of Bitrefill markups, and formats non-USD currencies", () => {
    const merged = mergeMerchants(
      [{ id: "ctx-amz", name: "Amazon", values: [], min: 500, max: 50_000, wholeDollarsOnly: false, discountBps: 200, hasLogo: true }],
      [],
      [],
      [
        { id: "amazon_com-usa", name: "Amazon.com USA", country: "US", currency: "USD", inStock: true },
        { id: "steam-usa", name: "Steam USA", country: "US", currency: "USD", inStock: true },
        { id: "amazon_de-germany", name: "Amazon.de Germany", country: "DE", currency: "EUR", inStock: true },
      ],
    );
    const amazonUs = merged.find((m) => m.key === "amazon")!;
    expect(amazonUs.ctx?.id).toBe("ctx-amz");
    expect(amazonUs.bitrefill?.id).toBe("amazon_com-usa");
    expect(amazonUs.minCents).toBeNull();
    expect(amazonUs.maxCents).toBeNull();
    expect(merged.find((m) => m.key === "steam")?.bitrefill?.id).toBe("steam-usa");
    const amazonDe = merged.find((m) => m.currency === "EUR")!;
    expect(amazonDe.bitrefill?.id).toBe("amazon_de-germany");

    const bitrefillDetails = {
      id: "amazon_com-usa",
      name: "Amazon.com USA",
      country: "US",
      currency: "USD",
      inStock: true,
      supportsDash: true,
      packages: [{ packageValue: "50", faceMinor: 5000, paymentMinor: 5250 }],
      minMinor: null,
      maxMinor: null,
      stepMinor: null,
      instructions: null, links: [],
    };
    // CTX 2% discount beats Bitrefill +5% markup.
    const both = pickOffersForAmount(5000, amazonUs.ctx, null, null, { ctx: false, piggy: false, bitrefill: false }, bitrefillDetails);
    expect(both[0].provider).toBe("ctx");
    expect(both[1].provider).toBe("bitrefill");
    expect(both[1].discountBps).toBe(-500);
    expect(both[1].paymentCents).toBe(5250);

    // Bitrefill-only EUR formatting & order combination.
    expect(formatMoney(2625, "EUR")).toContain("26.25");
    expect(chipMoney(2500, "EUR")).not.toContain(".00");
    const orders = combineOrders([], [], [
      {
        id: "br-1",
        merchantId: "amazon_de-germany",
        merchantName: "Amazon.de Germany",
        currency: "EUR",
        faceMinor: 2500,
        paymentMinor: 2625,
        status: "complete",
        invoice: null,
        txid: "abc",
        country: "DE",
        paymentUnknown: false,
        createdAt: 1000,
        expiresAt: 0,
      },
    ]);
    expect(orders).toHaveLength(1);
    expect(orders[0].currency).toBe("EUR");
    expect(orders[0].cents).toBe(2500);
    expect(orders[0].paymentCents).toBe(2625);

    const placeholder = bitrefillPlaceholder({
      id: "br-pending",
      merchantId: "amazon_de-germany",
      merchantName: "Amazon.de Germany",
      currency: "EUR",
      faceMinor: 2500,
      paymentMinor: 2625,
      status: "unpaid",
      invoice: { address: "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T", duffs: 12_345_678 },
      txid: null,
      country: "DE",
      paymentUnknown: false,
      createdAt: 1000,
      expiresAt: 1900,
    });
    expect(placeholder.invoiceVerifiable).toBe(false);
    expect(placeholder.finished).toBe(false);
    expect(placeholder.cards).toEqual([]);
  });

  it("handles 0-decimal/3-decimal currencies, rejects negative parseCents, and avoids mangling brand names or prototype keys", () => {
    expect(formatMoney(100_000, "JPY")).toMatch(/1,000/);
    expect(formatMoney(100_000, "JPY")).not.toContain(".00");
    expect(chipMoney(100_000, "JPY")).toMatch(/1,000/);
    expect(chipMoney(500_000, "JPY")).toMatch(/5,000/);
    expect(chipMoney(1_000_000, "KRW")).toMatch(/10,000/);
    expect(formatPlainAmount(100_000, "JPY")).toBe("1000");
    expect(chipMoney(1_000, "KWD")).not.toContain(".0");
    expect(chipMoney(100_000, "KWD")).toMatch(/1,000/);
    // The currency once, as the locale writes it: never "$25.00 USD" or "CHF 25.00 CHF".
    expect(formatMoney(2500, "CHF").match(/CHF/g)).toHaveLength(1);
    expect(formatMoney(2500, "USD")).toBe("$25.00");

    expect(parseCents("-50")).toBeNull();
    expect(parseCents("abc25")).toBeNull();
    expect(parseCents("$25.50")).toBe(2550);
    expect(parseCents("€100")).toBe(10_000);

    expect(merchantMatchKey("Constructor")).toBe("constructor");
    expect(cleanMerchantName("Air Canada")).toBe("Air Canada");
    expect(cleanMerchantName("Air France")).toBe("Air France");
    expect(cleanMerchantName("Air New Zealand")).toBe("Air New Zealand");
    expect(cleanMerchantName("Bank of Ireland")).toBe("Bank of Ireland");
    expect(cleanMerchantName("Toys R Us")).toBe("Toys R Us");
    expect(cleanMerchantName("Amazon.de Germany")).toBe("Amazon.de");
  });

  it("names what each card is worth beside the total only for several", () => {
    expect(orderMoney(1, 5000)).toBe("$50.00");
    expect(orderMoney(3, 15_000)).toBe("$150.00 (3 × $50.00)");
  });

  it("preserves non-Latin merchant names, colliding Bitrefill products, and unquoted paymentCents", () => {
    const merged = mergeMerchants([], [], [], [
      { id: "rakuten-japan", name: "楽天ポイント", country: "JP", currency: "JPY", inStock: true },
      { id: "apple-store-usa", name: "Apple USA", country: "US", currency: "USD", inStock: true },
      { id: "apple-itunes-usa", name: "Apple US", country: "US", currency: "USD", inStock: true },
    ]);
    expect(merged).toHaveLength(3);
    const rakuten = merged.find((m) => m.bitrefill?.id === "rakuten-japan");
    expect(rakuten?.name).toBe("楽天ポイント");
    expect(merchantMatchKey("楽天ポイント")).toBe("楽天ポイント");

    const jpyOffers = pickOffersForAmount(
      100_000,
      [],
      null,
      null,
      { ctx: false, piggy: false, bitrefill: false },
      {
        id: "amazon_jp-japan",
        name: "Amazon.co.jp Japan",
        country: "JP",
        currency: "JPY",
        inStock: true,
        supportsDash: true,
        packages: [{ packageValue: "1000", faceMinor: 100_000, paymentMinor: null }],
        minMinor: 100_000,
        maxMinor: 500_000,
        stepMinor: 100_000,
        instructions: null, links: [],
      },
    );
    expect(jpyOffers).toHaveLength(1);
    expect(jpyOffers[0].paymentCents).toBeNull();
    expect(jpyOffers[0].discountBps).toBeNull();
  });
});

describe("balance check before and after a quote", () => {
  const NOW = 1_800_000_000_000;
  const usd = (price: string, rateAt = NOW / 1000) => [{ code: "USD", price, rateAt, source: "ctx" as const }];

  it("estimates the DASH a payment costs only from a price of its currency at most 30 minutes old", () => {
    expect(estimateDuffs(9650, "USD", usd("30"), NOW)).toBe(321_666_667n);
    expect(estimateDuffs(9650, "USD", usd("30", (NOW - ESTIMATE_RATE_MAX_AGE_MS) / 1000), NOW)).toBe(321_666_667n);
    expect(estimateDuffs(9650, "USD", usd("30", (NOW - ESTIMATE_RATE_MAX_AGE_MS) / 1000 - 1), NOW)).toBeNull();
    expect(estimateDuffs(9650, "USD", usd("30", NOW / 1000 + 60), NOW)).toBeNull();
    expect(estimateDuffs(9650, "EUR", usd("30"), NOW)).toBeNull();
    expect(estimateDuffs(9650, "USD", undefined, NOW)).toBeNull();
    expect(estimateDuffs(null, "USD", usd("30"), NOW)).toBeNull();
    expect(estimateDuffs(0, "USD", usd("30"), NOW)).toBeNull();
    expect(estimateDuffs(9650, "USD", usd("not a price"), NOW)).toBeNull();
    // Zero-decimal currency (JPY): 100_000 in 1/100th units is ¥1,000, not ¥100,000.
    const jpy = [{ code: "JPY", price: "4500", rateAt: NOW / 1000, source: "ctx" as const }];
    expect(estimateDuffs(100_000, "JPY", jpy, NOW)).toBe(22_222_222n);
    expect(estimateDuffs(10, "JPY", jpy, NOW)).toBeNull();
    // Three-decimal currency (KWD): 1000 in 1/100th units is 10.00 KWD = 10_000 fils.
    const kwd = [{ code: "KWD", price: "10", rateAt: NOW / 1000, source: "ctx" as const }];
    expect(estimateDuffs(1000, "KWD", kwd, NOW)).toBe(100_000_000n);
  });

  it("reports a shortfall only when both amounts are known and the wallet has less", () => {
    expect(shortfall(321_666_667n, 5_000_000, false)).toEqual({ needed: 321_666_667n, available: 5_000_000n, quoted: false });
    expect(shortfall(12_345_678, 5_000_000, true)).toEqual({ needed: 12_345_678n, available: 5_000_000n, quoted: true });
    expect(shortfall(5_000_000, 5_000_000, true)).toBeNull();
    expect(shortfall(4_999_999, 5_000_000, true)).toBeNull();
    expect(shortfall(null, 5_000_000, false)).toBeNull();
    expect(shortfall(12_345_678, undefined, true)).toBeNull();
    expect(shortfall(12_345_678, -1, true)).toBeNull();
  });

  it("reads a quote's shortfall only from the engine's refusal with what it needs", () => {
    const refusal = (data: unknown, code = "send.amount_exceeds_balance") => ({ code, message: "", data });
    expect(quotedShortfall(refusal({ kind: "duffs", needed: 12_345_904, available: 5_000_000 }))).toEqual({
      needed: 12_345_904n,
      available: 5_000_000n,
      quoted: true,
    });
    expect(quotedShortfall(refusal({ kind: "duffs", needed: null, available: 5_000_000 }))).toBeNull();
    expect(quotedShortfall(refusal({ kind: "fee", fee: 226, available: 5_000_000 }))).toBeNull();
    expect(quotedShortfall(refusal({ kind: "duffs", needed: 12_345_904, available: 5_000_000 }, "send.amount_with_fee_exceeds_balance"))).toBeNull();
    expect(quotedShortfall(new Error("offline"))).toBeNull();
  });

  it("keeps the confirmation sheet open and suppresses the expired notice while a send is in flight", () => {
    // Payable quote: confirm sheet shows, expired notice does not.
    expect(confirmSheetVisible("confirm", true, false)).toBe(true);
    expect(showExpiredNotice(true, false, false, false)).toBe(false);

    // Quote expired before Send was pressed: confirm sheet closes and expired notice shows.
    expect(confirmSheetVisible("confirm", false, false)).toBe(false);
    expect(showExpiredNotice(true, true, false, false)).toBe(true);

    // Quote expired mid-send (preparing/sending): confirm sheet stays open, expired notice stays hidden.
    expect(confirmSheetVisible("confirm", false, true)).toBe(true);
    expect(showExpiredNotice(true, true, false, true)).toBe(false);

    // Other phases never render ConfirmSheet; pending orders never show the expired notice.
    expect(confirmSheetVisible("editing", true, true)).toBe(false);
    expect(confirmSheetVisible("sending", false, true)).toBe(false);
    expect(confirmSheetVisible("result", false, false)).toBe(false);
    expect(showExpiredNotice(true, true, true, false)).toBe(false);
    expect(showExpiredNotice(false, true, false, false)).toBe(false);
  });
});
