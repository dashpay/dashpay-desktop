import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { CtxMerchant, GiftCardProduct, NetworkInfo } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { ConfirmSheet } from "../pay/ConfirmSheet";
import { confirmedOf, type Advanced, type Sending } from "../pay/model";
import type { DraftApi, DraftSpec } from "../pay/useDraft";
import { CtxAccountPanel, PiggyAccountPanel } from "./AccountForms";
import { asSeveralCards, cardsrelayTexts, chooseOffer, invoiceRecipient, mergeMerchants, mostCards, offerForCards, pickOffersForAmount, providerCatalogs, quoteBlocker, type ProviderOffer, type UnifiedMerchant } from "./model";
import { MerchantProviders, ProviderIdentity, ProviderOfferPicker, QuoteProviderRow } from "./ProviderIdentity";
import { placeGiftOrder } from "./PurchasePane";

const CTX: CtxMerchant[] = [
  { id: "ctx-1", name: "Fixture Groceries", values: [], min: 500, max: 25_000, wholeDollarsOnly: false, discountBps: 500, hasLogo: true },
];
const PIGGY: GiftCardProduct[] = [
  { id: 21, name: "Fixture Groceries", values: [1000, 2500, 5000], min: null, max: null, maxQuantity: 5, discountBps: 350, instantDelivery: true },
];
const SIGNED_IN = { ctx: true, piggy: true };
const INVOICE = { address: "yS9g2k4M6n8P1q3R5t7V9w2X4y6Z8a1B3c", duffs: 2_345_678 };
const CHANGE_ADDRESS = "yC3d5e7F9g1H3j5K7m9N2p4Q6r8S1t3U5v";
const NETWORK: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };

const merchant = (over: Partial<UnifiedMerchant>): UnifiedMerchant => ({
  key: "fixture groceries",
  name: "Fixture Groceries",
  currency: "USD",
  bestDiscountBps: 500,
  minCents: 500,
  maxCents: 25_000,
  hasFixed: true,
  hasRange: true,
  ctx: CTX[0],
  ctxOffers: CTX,
  piggy: { brand: { id: "45", name: "Fixture Groceries" } as never, summary: null },
  bitrefill: null,
  cardsrelayOffers: [],
  ...over,
});

function render(node: ReactNode, seed?: (client: QueryClient) => void, backend: Partial<Backend> = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  seed?.(client);
  return renderToStaticMarkup(
    createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend as Backend }, node)),
  );
}

const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

function checked(html: string): string[] {
  return [...html.matchAll(/<input[^>]*value="(\w+)"[^>]*>/g)].filter((m) => / checked=""/.test(m[0])).map((m) => m[1]);
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("gift card provider labels", () => {
  it("says the seller once: the CTX logo alone, words wherever there is a sentence", () => {
    const ctxMark = render(createElement(ProviderIdentity, { provider: "ctx" }));
    expect(ctxMark).toMatch(/<img src="[^"]*ctx\.svg"[^>]*alt="CTX"/);
    expect(text(ctxMark).trim()).toBe("");
    const ctx = render(createElement(ProviderIdentity, { provider: "ctx", context: "soldBy" }));
    expect(text(ctx)).toContain("Sold by CTX");
    expect(ctx).not.toContain("<img");
    const piggy = render(createElement(ProviderIdentity, { provider: "piggy", context: "paymentGoesTo" }));
    expect(text(piggy)).toContain("Payment goes to PiggyCards");
    expect(piggy).not.toContain("<img");
    expect(ctxMark).not.toMatch(/src="(https?:)?\/\//);
    const bitrefill = render(createElement(ProviderIdentity, { provider: "bitrefill" }));
    expect(text(bitrefill)).toContain("Bitrefill");
    expect(bitrefill).not.toContain("<img");
  });

  it("lists every provider of a merchant on its list row and detail page", () => {
    const row = render(createElement(MerchantProviders, { merchant: merchant({}) }));
    expect(row).toContain('data-provider="ctx"');
    expect(row).toContain('data-provider="piggy"');
    expect(row).not.toContain('data-provider="bitrefill"');
    const detail = render(createElement(MerchantProviders, { merchant: merchant({ piggy: null }), context: "soldBy" }));
    expect(text(detail)).toContain("Sold by CTX");
    expect(detail).not.toContain("PiggyCards");
  });

  it("shows both US Amazon providers on the merged result", () => {
    const [amazon] = mergeMerchants(
      [{ ...CTX[0], id: "ctx-amazon", name: "Amazon", max: 200_000 }],
      [],
      [],
      [{ id: "amazon_com-usa", name: "Amazon.com", country: "US", currency: "USD", inStock: true }],
    );
    expect(amazon).toMatchObject({ key: "amazon", ctx: { id: "ctx-amazon" }, bitrefill: { id: "amazon_com-usa" } });
    const html = render(createElement(MerchantProviders, { merchant: amazon }));
    expect(html).toContain('data-provider="ctx"');
    expect(html).toContain('data-provider="bitrefill"');
  });

  it("names the provider on the sign-in boxes that block a purchase", () => {
    const ctx = render(createElement(CtxAccountPanel, { walletId: "w1", status: { kind: "signedOut" }, compact: true }));
    expect(text(ctx)).toContain("Sign in to CTX to complete purchase");
    expect(text(ctx)).toContain("buy this gift card from CTX");
    const piggy = render(createElement(PiggyAccountPanel, { walletId: "w1", status: { kind: "signedOut" }, stored: [], compact: true }));
    expect(text(piggy)).toContain("Sign in to PiggyCards to complete purchase");
    const piggyCode = render(createElement(PiggyAccountPanel, { walletId: "w1", status: { kind: "codeSent", email: "a@example.invalid" }, stored: [], compact: true }));
    expect(text(piggyCode)).toContain("Sign in to PiggyCards to complete purchase");
  });
});

describe("gift card provider offers", () => {
  it("shows each provider's discount and denominations, better discount first", () => {
    const catalogs = providerCatalogs(CTX, PIGGY, null);
    expect(catalogs.map((c) => [c.provider, c.discountBps])).toEqual([["ctx", 500], ["piggy", 350]]);
    expect(catalogs[0].range).toEqual({ min: 500, max: 25_000 });
    expect(catalogs[1].fixedValues).toEqual([1000, 2500, 5000]);
    const better = providerCatalogs(CTX, [{ ...PIGGY[0], discountBps: 800 }], null);
    expect(better.map((c) => c.provider)).toEqual(["piggy", "ctx"]);

    const html = render(createElement(ProviderOfferPicker, {
      catalogs, offers: [], selected: catalogs[0].provider, cents: null, currency: "USD", onSelect: () => undefined,
    }));
    const shown = text(html);
    expect(shown).toContain("Save 5%");
    expect(shown).toContain("Save 3.5%");
    expect(shown).toContain("From $5.00 to $250.00");
    expect(shown).toContain("$10.00, $25.00, $50.00");
  });

  it("says \"up to\" when a provider's listings give different discounts", () => {
    const catalogs = providerCatalogs([...CTX, { ...CTX[0], id: "ctx-2", min: null, max: null, values: [1000], discountBps: 200 }], PIGGY, null);
    expect(catalogs[0]).toMatchObject({ provider: "ctx", discountBps: 500, discountVaries: true, fixedValues: [1000] });
    const html = render(createElement(ProviderOfferPicker, {
      catalogs, offers: [], selected: "ctx", cents: null, currency: "USD", onSelect: () => undefined,
    }));
    expect(text(html)).toContain("Save up to 5%");
    expect(text(html)).toContain("Save 3.5%");
  });

  it("allows a $100 CTX quote while another provider is still loading", () => {
    const chosen = chooseOffer(pickOffersForAmount(10_000, CTX, null, null, SIGNED_IN), null);
    expect(chosen?.provider).toBe("ctx");
    const controls = { busy: false, watchOnly: false, comparing: true, estimatedShort: false, guestEmail: "" };
    expect(quoteBlocker(chosen, controls)).toBeNull();
    expect(quoteBlocker(null, controls)).toBe("comparing");
  });

  it("requires an email for a Bitrefill guest quote and allows it after entry", () => {
    const bitrefill = {
      id: "amazon_com-usa", name: "Amazon.com", country: "US", currency: "USD", inStock: true,
      supportsDash: true, minMinor: null, maxMinor: null, stepMinor: null, instructions: null, links: [],
      packages: [{ packageValue: "100", faceMinor: 10_000, paymentMinor: 10_000 }],
    };
    const [offer] = pickOffersForAmount(10_000, [], null, null, SIGNED_IN, bitrefill);
    expect(offer.provider).toBe("bitrefill");
    const controls = { busy: false, watchOnly: false, comparing: false, estimatedShort: false, guestEmail: "" };
    expect(quoteBlocker(offer, controls)).toBe("receipt");
    expect(quoteBlocker(offer, { ...controls, guestEmail: "fixture@example.invalid" })).toBeNull();
    expect(quoteBlocker(offer, { ...controls, estimatedShort: true })).toBe("funds");
  });

  it("preselects the better offer for the chosen amount", () => {
    const offers = pickOffersForAmount(2500, CTX, "45", PIGGY, SIGNED_IN);
    const chosen = chooseOffer(offers, null);
    expect(chosen?.provider).toBe("ctx");
    const html = render(createElement(ProviderOfferPicker, {
      catalogs: providerCatalogs(CTX, PIGGY, null), offers, selected: chosen!.provider, cents: 2500, currency: "USD", onSelect: () => undefined,
    }));
    expect(checked(html)).toEqual(["ctx"]);
    expect(text(html)).toContain("You pay about $23.75 ");
    expect(text(html)).toContain("You pay about $24.13 ");
    expect(text(html)).not.toContain("USD");
  });

  it("draws a price above face value as a cost, and names none that depends on the amount before one is chosen", () => {
    const relay = (id: string, discountBps: number, value: number) => ({
      id, name: "Fixture Groceries", currency: "USD", values: [value], min: null, max: null, wholeDollarsOnly: false, discountBps, savings: [], hasLogo: false, delayed: false, range: false, shielded: true, countries: ["US"], terms: null, instructions: null, links: [],
    });
    const picker = (cents: number | null, relayed: ReturnType<typeof relay>[]) => {
      const offers = cents === null ? [] : pickOffersForAmount(cents, CTX, null, null, SIGNED_IN, null, relayed);
      const html = render(createElement(ProviderOfferPicker, {
        catalogs: providerCatalogs(CTX, null, null, relayed), offers, selected: "ctx", cents, currency: "USD", onSelect: () => undefined,
      }));
      return html.slice(html.indexOf('data-testid="gift-offer-cardsrelay"'));
    };
    const mixed = [relay("a", -150, 1000), relay("b", -50, 2500)];
    expect(picker(2500, mixed)).toContain('<span class="gift-offer-discount is-premium">0.5% above face value</span>');
    expect(picker(null, mixed)).not.toContain("gift-offer-discount");
    expect(picker(null, [relay("a", -150, 1000)])).toContain("1.5% above face value");
    expect(picker(null, [relay("a", -150, 1000), relay("b", 160, 2500)])).toContain('<span class="gift-offer-discount is-saving">Save up to 1.6%</span>');
  });

  it("re-quotes with the other provider when the user switches, and falls back when it does not sell the amount", () => {
    const offers = pickOffersForAmount(2500, CTX, "45", PIGGY, SIGNED_IN);
    const switched = chooseOffer(offers, "piggy");
    expect(switched).toMatchObject({ provider: "piggy", productId: 21, paymentCents: 2413 });
    const quote = render(createElement("dl", null, createElement(QuoteProviderRow, { offer: switched! })));
    expect(quote).toContain('data-provider="piggy"');
    expect(text(quote)).toContain("Pay to PiggyCards");

    const onlyCtx = pickOffersForAmount(700, CTX, "45", PIGGY, SIGNED_IN);
    expect(chooseOffer(onlyCtx, "piggy")?.provider).toBe("ctx");
    const html = render(createElement(ProviderOfferPicker, {
      catalogs: providerCatalogs(CTX, PIGGY, null), offers: onlyCtx, selected: "ctx", cents: 700, currency: "USD", onSelect: () => undefined,
    }));
    expect(html).toMatch(/<input(?=[^>]*value="piggy")(?=[^>]*disabled="")/);
    expect(text(html)).toContain("Not sold at this amount");
  });

  it("orders from, and pays, the provider the quote names", async () => {
    const offers = pickOffersForAmount(2500, CTX, "45", PIGGY, SIGNED_IN);
    for (const preferred of ["ctx", "piggy"] as const) {
      const backend = {
        ctxGiftCardPurchase: vi.fn().mockResolvedValue({ id: "ctx-order" }),
        giftCardCreateOrder: vi.fn().mockResolvedValue({ id: "piggy-order" }),
        bitrefillGiftCardPurchase: vi.fn(),
      };
      const chosen = chooseOffer(offers, preferred) as ProviderOffer;
      const quote = render(createElement("dl", null, createElement(QuoteProviderRow, { offer: chosen })));
      const created = await placeGiftOrder(backend as unknown as Backend, "w1", chosen, 2500, "Fixture Groceries", "");
      expect(quote).toContain(`data-provider="${created.provider}"`);
      expect(created.provider).toBe(preferred);
      if (preferred === "ctx") {
        expect(backend.ctxGiftCardPurchase).toHaveBeenCalledExactlyOnceWith("w1", "ctx-1", 2500);
        expect(backend.giftCardCreateOrder).not.toHaveBeenCalled();
      } else {
        expect(backend.giftCardCreateOrder).toHaveBeenCalledExactlyOnceWith("w1", "45", 21, 2500, 1);
        expect(backend.ctxGiftCardPurchase).not.toHaveBeenCalled();
      }
      expect(backend.bitrefillGiftCardPurchase).not.toHaveBeenCalled();
    }
  });

  it("orders several PiggyCards cards as one order worth all of them", async () => {
    const backend = { giftCardCreateOrder: vi.fn().mockResolvedValue({ id: "piggy-order" }) };
    const chosen = chooseOffer(pickOffersForAmount(5000, CTX, "45", PIGGY, SIGNED_IN), "piggy") as ProviderOffer;
    const placed = await placeGiftOrder(backend as unknown as Backend, "w1", chosen, 5000, "Fixture Groceries", "", "core", 3);
    expect(backend.giftCardCreateOrder).toHaveBeenCalledExactlyOnceWith("w1", "45", 21, 5000, 3);
    expect(placed.preview.cents).toBe(15_000);
  });

  it("offers several cards only of a seller that takes them, up to its stock and its order limit", () => {
    const [ctx, piggy] = ["ctx", "piggy"].map((p) => chooseOffer(pickOffersForAmount(5000, CTX, "45", PIGGY, SIGNED_IN), p as "ctx" | "piggy"));
    expect(mostCards(null, 5000)).toBe(1);
    expect(mostCards(ctx, 5000)).toBe(1);
    expect(mostCards(piggy, 5000)).toBe(5);
    expect(mostCards(piggy, 100_000)).toBe(2);
    expect(mostCards(piggy, 200_000)).toBe(1);
  });

  it("offers an amount as several smaller cards when that costs less, or no one sells it as one", () => {
    const products: GiftCardProduct[] = [
      { ...PIGGY[0], id: 1, values: [2500], discountBps: 350, maxQuantity: 5 },
      { ...PIGGY[0], id: 2, values: [5000], discountBps: 1050 },
      { ...PIGGY[0], id: 3, values: [15_000], discountBps: 60 },
    ];
    const at = (cents: number) => chooseOffer(pickOffersForAmount(cents, [], "45", products, SIGNED_IN), null);
    expect(asSeveralCards(15_000, at(15_000), products, "45")).toEqual({ cents: 5000, count: 3, paymentCents: 13_425 });
    expect(asSeveralCards(10_000, null, products, "45")).toMatchObject({ cents: 5000, count: 2 });
    expect(asSeveralCards(5000, at(5000), products, "45")).toBeNull();
    expect(asSeveralCards(12_000, null, products, "45")).toBeNull();
    expect(asSeveralCards(100_000, null, products, "45")).toBeNull();
    expect(asSeveralCards(15_000, null, null, "45")).toBeNull();
    // Two cards of a third of a cent less each are no saving.
    const same = [{ ...PIGGY[0], values: [2500, 5000], discountBps: 333 }];
    expect(asSeveralCards(5000, chooseOffer(pickOffersForAmount(5000, [], "45", same, SIGNED_IN), null), same, "45")).toBeNull();
    // Nor are twenty cards of a cent less each, when two larger ones do save.
    const cheap = [[10_000, 0], [5000, 4], [500, 20]].map(([value, discountBps], id) => ({ ...PIGGY[0], id, values: [value], discountBps, maxQuantity: 20 }));
    const alone = chooseOffer(pickOffersForAmount(10_000, [], "45", cheap, SIGNED_IN), null);
    expect(asSeveralCards(10_000, alone, cheap, "45")).toEqual({ cents: 5000, count: 2, paymentCents: 9996 });
  });

  it("takes several cards from a product that has that many left, at its own price", () => {
    const products = [
      { ...PIGGY[0], id: 1, name: "Fixture 50", values: [5000], discountBps: 1100, maxQuantity: 1 },
      { ...PIGGY[0], id: 2, name: "Fixture 50 more", values: [5000], discountBps: 1000, maxQuantity: 5 },
    ];
    const [one] = pickOffersForAmount(5000, [], "45", products, SIGNED_IN);
    expect(one).toMatchObject({ productId: 1, paymentCents: 4450 });
    expect(mostCards(one, 5000)).toBe(5);
    expect(offerForCards(one, 1, 5000, products)).toBe(one);
    expect(offerForCards(one, 3, 5000, products)).toMatchObject({ productId: 2, productName: "Fixture 50 more", discountBps: 1000, paymentCents: 4500 });
    expect(asSeveralCards(15_000, null, products, "45")).toEqual({ cents: 5000, count: 3, paymentCents: 13_500 });
  });

  it("orders a CardsRelay card at the rate the quote showed for its amount", async () => {
    const backend = { cardsrelayGiftCardPurchase: vi.fn().mockResolvedValue({ id: "cr-order" }) };
    const listing = { id: "cr-1", name: "Fixture Groceries", currency: "GBP", values: [], wholeDollarsOnly: false, savings: [], hasLogo: false, delayed: false, range: true, shielded: true, countries: ["US"], terms: null, instructions: null, links: [] };
    const parts = [{ ...listing, min: 500, max: 9_999, discountBps: -150 }, { ...listing, min: 10_000, max: 20_000, discountBps: 400 }];
    const [chosen] = pickOffersForAmount(15_000, null, null, null, SIGNED_IN, null, parts);
    const placed = await placeGiftOrder(backend as unknown as Backend, "w1", chosen, 15_000, "Fixture Groceries", "");
    expect(placed.preview.currency).toBe("GBP");
    expect(backend.cardsrelayGiftCardPurchase).toHaveBeenCalledExactlyOnceWith("w1", "cr-1", "Fixture Groceries", 15_000, "GBP", 400, "core");
  });

  it("asks for a Shielded order only where the listing takes one", () => {
    const listing = { id: "cr-1", name: "Fixture Groceries", currency: "GBP", values: [], min: 500, max: 20_000, wholeDollarsOnly: false, discountBps: 0, savings: [], hasLogo: false, delayed: false, range: true, countries: ["US"], terms: null, instructions: null, links: [] };
    for (const shielded of [true, false]) expect(pickOffersForAmount(1_000, null, null, null, SIGNED_IN, null, [{ ...listing, shielded }])).toMatchObject([{ provider: "cardsrelay", shielded }]);
  });

  it("names the paying provider on the confirm step without changing the invoice", () => {
    const recipient = invoiceRecipient(INVOICE, "CTX", "CTX gift card order ctx-order");
    expect(recipient).toEqual({
      address: INVOICE.address,
      amount: INVOICE.duffs,
      subtractFeeFromAmount: false,
      label: "CTX",
      message: "CTX gift card order ctx-order",
    });
    const spec: DraftSpec = {
      recipient,
      payee: null,
      more: [],
      source: { kind: "any" },
      fee: { kind: "recommended", targetBlocks: 2 },
      change: { kind: "address", address: CHANGE_ADDRESS },
    };
    const confirmed = confirmedOf(recipient, { fee: 226, sizeBytes: 226, inputCount: 1, change: 1_000, totalSent: INVOICE.duffs, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false }, spec.change);
    const coins: Advanced = { coins: "any", selected: [], fee: { kind: "recommended", targetBlocks: 2 }, changeAddress: CHANGE_ADDRESS };
    const draft: DraftApi = { estimate: vi.fn(), open: vi.fn(), prepare: vi.fn(), broadcast: vi.fn(), abandon: vi.fn(), createUnsigned: vi.fn(), close: vi.fn() };
    const html = render(
      createElement(ConfirmSheet, {
        confirmed, spec, coins, walletId: "w1", network: NETWORK, draft,
        returnFocus: () => null,
        onCancel: () => undefined,
        onOutcome: () => undefined,
        onSend: (_sending: Sending) => ({ broadcasting: vi.fn(), outcome: vi.fn(), notice: vi.fn(), release: vi.fn() }),
      }),
      (client) => {
        client.setQueryData(keys.wallets, [{ walletId: "w1", label: "Main", watchOnly: false }]);
        client.setQueryData(keys.lockStatus, { locked: false, retryAfterSecs: 0 });
        client.setQueryData(keys.paymentAuth, false);
      },
    );
    const payTo = html.slice(html.indexOf('data-testid="pay-confirm-address"'));
    expect(payTo).toContain('<span class="confirm-label verbatim">CTX</span><span class="address-full">yS9g2k4M6n8P1q3R5t7V9w2X4y6Z8a1B3c</span>');
  });
});

it("shows CardsRelay's texts before an amount only when every listing it could be says the same", () => {
  const listing = (id: string, terms: string | null, values = [1000]) => ({
    id, name: "X", currency: "USD", values, min: null, max: null, wholeDollarsOnly: false, discountBps: 0, savings: [], hasLogo: false, delayed: false, range: false, shielded: true, countries: ["US"], terms, instructions: null, links: [],
  });
  const two = [listing("a", "One"), listing("b", "Two")];
  expect(cardsrelayTexts(two, null)).toBeNull();
  expect(cardsrelayTexts(two, "b")?.terms).toBe("Two");
  expect(cardsrelayTexts([listing("a", "One"), listing("b", null)], null)).toBeNull();
  expect(cardsrelayTexts([listing("a", "One"), listing("b", "One")], null)?.terms).toBe("One");
  expect(cardsrelayTexts([listing("a", "One"), listing("b", "Two", [])], null)?.terms).toBe("One");
  // The other listing is not read yet: it may say something else.
  expect(cardsrelayTexts([listing("a", "One"), listing("b", null, [])], null, true)).toBeNull();
  expect(cardsrelayTexts([listing("a", "One"), listing("b", null, [])], "a", true)?.terms).toBe("One");
  expect(cardsrelayTexts([], null)).toBeNull();
});
