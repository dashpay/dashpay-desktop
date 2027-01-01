// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
import type { AppError, BitrefillAccount, BitrefillMerchant, BitrefillMerchantDetails, BitrefillOrder, CardsRelayAccount, CardsRelayCard, CardsRelayMerchant, CardsRelayOrder, CtxAccount, CtxMerchant, CtxOrder, GiftAccount, GiftCardPayment, GiftCardProduct, GiftCardSeller, GiftOrder, GiftStoredAccount, ShieldedMost, ShieldedSpendOutcome } from "../api/generated/types";
import { CARDSRELAY_CURRENCY_CHANGED, CARDSRELAY_PRICE_CHANGED, PIGGY_FEWER_LEFT } from "../screens/giftCards/model";
import { HUDSON_MARKET_LOGO } from "./explore";
import type { Ctx, Handlers } from "./handlers";
import { isProviderRequest, openProviderRequest, paymentRequestHandlers, providerOrderOfDraft } from "./paymentRequests";
import type { World } from "./scenarios";
import { SMALL_CHANGE } from "./send";
import { SHIELDED_HANDLERS } from "./shielded";

const ADDRESS = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
const SHIELDED_ADDRESS = "tdash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s9zx9et";
const MAINNET_SHIELDED_ADDRESS = "dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj";
const VALUES = [2500, 5000, 10000];
const inStock = (world: World): GiftCardProduct[] =>
  world.giftCardProducts ?? [{ id: 21, name: IN_STOCK.name, values: VALUES, min: null, max: null, maxQuantity: 5, discountBps: 350, instantDelivery: true }];
const BRANDS = [{ id: "45", name: "Hudson Market" }, { id: "88", name: "Pagebound Books" }];
/** Each brand's own drawn logo (plainly made up); a brand without one shows its initials. */
const LOGOS: Record<string, string> = {
  hudson: HUDSON_MARKET_LOGO,
  coffee: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAMAAACdt4HsAAAAPFBMVEVrPyRsQSZ/Vzycel+8oYbZw6js2r/z48i3m4CBWj/TvKFvRSqKZUrr2r/Ir5SbeV54TjPu3cKvkXbgzLGaeNGMAAAA90lEQVRYw+2W2RKDIAxFEZfgBoj//6+d9kFDGxbnPnWG8+glkSxAlGo0GgU63Q/jRNM49Lp7bq4NcYx+Zj4v9M0y15uvhiTMWrt7SlEXx0ZpNtC+xoOmPKUoVipRyKQpOjBZ+zlau1vnlXd2j75m+4H3zxGuz+HgHVWZwTNSzro8mpR95CGdhY7t/0dkUSTPJosg/IihIob+zr+g8lpYuRTDvUBQbbmY4yU7QXWRA+kXarpkL6g+7kjJQV5VZQfwDuAcwFWA+wDuRPgswKcRvw/gGwm/E+FbGX8X4JcJfxvx1xmfD/AJRcEz0icObEp7A86JjcZ/8QI15R9ruDa2LAAAAABJRU5ErkJggg==",
  arcade: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAMAAACdt4HsAAAADFBMVEU7H2v/T6P/0j8/0+ARe8bkAAAAQUlEQVRYw+3TMQoAMAgEQZP7/5/TXiMcqQR3SsG1sgrASMfZ/DoCBJYFZOKA84DSJQIEZgTU6J4svkqAwLYAgF8PlLYGkVf+JDQAAAAASUVORK5CYII=",
};
/** A merchant's logo its page asked for, which this computer has from now on. */
function downloaded(world: World, logo: string): string {
  world.giftCardLogosHere?.push(logo);
  return logo;
}
const IN_STOCK = BRANDS[0];
const CTX_MERCHANTS: CtxMerchant[] = [
  { id: "ctx-1", name: "Hudson Market", values: [], min: 500, max: 25_000, wholeDollarsOnly: false, discountBps: 500, hasLogo: true },
  { id: "ctx-2", name: "Corner Roast Coffee", values: [1000, 2500, 5000], min: null, max: null, wholeDollarsOnly: false, discountBps: 650, hasLogo: true },
];
const CARDSRELAY_MERCHANTS: CardsRelayMerchant[] = [
  { id: "cr-groceries-range", name: "Fixture Groceries", currency: "USD", values: [], min: 500, max: 20_000, wholeDollarsOnly: false, discountBps: 400, savings: [{ min: 500, max: 9_999, discountBps: -150 }, { min: 10_000, max: 20_000, discountBps: 400 }], hasLogo: true, delayed: false, range: true, shielded: false, countries: ["US"], terms: "This card is redeemable in the U.S. only.\nIt cannot be exchanged for cash, except as required by law.\nLost or stolen cards are not replaced.", instructions: "1. Choose your groceries.\n2. Show the card\'s barcode at the till, or enter its number and PIN online.\n3. For help, visit www.fixture-groceries.example/help.", links: ["www.fixture-groceries.example/help"] },
  { id: "cr-barcode-fixed", name: "Fixture Barcode", currency: "USD", values: [1000, 2500], min: null, max: null, wholeDollarsOnly: false, discountBps: 70, savings: [], hasLogo: false, delayed: false, range: false, shielded: false, countries: ["GLOBAL"], terms: null, instructions: null, links: [] },
  { id: "cr-premium-fixed", name: "Fixture Premium", currency: "USD", values: [1000, 2500], min: null, max: null, wholeDollarsOnly: false, discountBps: -150, savings: [], hasLogo: false, delayed: true, range: false, shielded: false, countries: ["US"], terms: "https://www.fixture-premium.example/terms", instructions: null, links: ["https://www.fixture-premium.example/terms"] },
  { id: "cr-uk-fixed", name: "Fixture Bookshop", currency: "GBP", values: [1000, 5000], min: null, max: null, wholeDollarsOnly: false, discountBps: 500, savings: [], hasLogo: false, delayed: false, range: false, shielded: false, countries: ["GB"], terms: null, instructions: null, links: [] },
  { id: "cr-uk-range", name: "Fixture Barcode", currency: "GBP", values: [], min: 500, max: 20_000, wholeDollarsOnly: false, discountBps: 300, savings: [], hasLogo: false, delayed: false, range: true, shielded: false, countries: ["GLOBAL"], terms: null, instructions: null, links: [] },
  { id: "cr-italy-fixed", name: "Fixture Trattoria", currency: "EUR", values: [1000, 5000], min: null, max: null, wholeDollarsOnly: false, discountBps: 400, savings: [], hasLogo: false, delayed: false, range: false, shielded: false, countries: ["IT"], terms: null, instructions: null, links: [] },
];
/** The cards CardsRelay lists for `country`: the UK's and Italy's lists hold theirs, any other is the US one. */
const cardsrelayList = (country: string) => {
  const [currency, where] = country === "GB" ? ["GBP", "GB"] : country === "IT" ? ["EUR", "IT"] : ["USD", "US"];
  return CARDSRELAY_MERCHANTS.filter((m) => m.countries.includes(where) || (m.countries.includes("GLOBAL") && ["USD", currency].includes(m.currency)));
};
const BITREFILL_CATALOG: Record<string, BitrefillMerchant[]> = {
  US: [
    { id: "fixture-groceries-usa", name: "Hudson Market USA", country: "US", currency: "USD", inStock: true },
    { id: "steam-usa", name: "Pixel Arcade USA", country: "US", currency: "USD", inStock: true },
  ],
  DE: [
    { id: "amazon_de-germany", name: "Amazon.de Germany", country: "DE", currency: "EUR", inStock: true },
    { id: "rewe-germany", name: "REWE Germany", country: "DE", currency: "EUR", inStock: true },
  ],
  FR: [{ id: "rewe-france", name: "REWE France", country: "FR", currency: "EUR", inStock: true }],
  GB: [
    { id: "amazon_co_uk-uk", name: "Amazon.co.uk UK", country: "GB", currency: "GBP", inStock: true },
  ],
  JP: [
    { id: "amazon_jp-japan", name: "Amazon.co.jp Japan", country: "JP", currency: "JPY", inStock: true },
    { id: "rakuten-japan", name: "楽天ポイント", country: "JP", currency: "JPY", inStock: true },
  ],
};
const BITREFILL_DETAILS: Record<string, BitrefillMerchantDetails> = {
  "fixture-groceries-usa": {
    id: "fixture-groceries-usa",
    name: "Hudson Market USA",
    country: "US",
    currency: "USD",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "10", faceMinor: 1000, paymentMinor: 1050 },
      { packageValue: "50", faceMinor: 5000, paymentMinor: 5250 },
    ],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: "Redeem at Hudson Market checkout.",
    links: [],
  },
  "steam-usa": {
    id: "steam-usa",
    name: "Pixel Arcade USA",
    country: "US",
    currency: "USD",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "20", faceMinor: 2000, paymentMinor: 2000 },
      { packageValue: "50", faceMinor: 5000, paymentMinor: 5000 },
      { packageValue: "100", faceMinor: 10_000, paymentMinor: 10_000 },
    ],
    minMinor: 1500,
    maxMinor: 25_000,
    stepMinor: 100,
    instructions: "Cashier, please scan the QR code.",
    links: [],
  },
  "amazon_de-germany": {
    id: "amazon_de-germany",
    name: "Amazon.de Germany",
    country: "DE",
    currency: "EUR",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "10", faceMinor: 1000, paymentMinor: 1050 },
      { packageValue: "25", faceMinor: 2500, paymentMinor: 2625 },
      { packageValue: "50", faceMinor: 5000, paymentMinor: 5250 },
    ],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: "Go to amazon.de/einloesen and enter your gift card code.",
    links: ["amazon.de/einloesen"],
  },
  "rewe-germany": {
    id: "rewe-germany",
    name: "REWE Germany",
    country: "DE",
    currency: "EUR",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "25", faceMinor: 2500, paymentMinor: 2500 },
      { packageValue: "50", faceMinor: 5000, paymentMinor: 5000 },
    ],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: "Show the voucher code at any REWE checkout in Germany.",
    links: [],
  },
  "rewe-france": {
    id: "rewe-france",
    name: "REWE France",
    country: "FR",
    currency: "EUR",
    inStock: true,
    supportsDash: true,
    packages: [{ packageValue: "30", faceMinor: 3000, paymentMinor: 3000 }],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: null,
    links: [],
  },
  "amazon_co_uk-uk": {
    id: "amazon_co_uk-uk",
    name: "Amazon.co.uk UK",
    country: "GB",
    currency: "GBP",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "25", faceMinor: 2500, paymentMinor: 2550 },
      { packageValue: "50", faceMinor: 5000, paymentMinor: 5100 },
    ],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: "Redeem at amazon.co.uk.",
    links: [],
  },
  "amazon_jp-japan": {
    id: "amazon_jp-japan",
    name: "Amazon.co.jp Japan",
    country: "JP",
    currency: "JPY",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "1000", faceMinor: 100_000, paymentMinor: null },
      { packageValue: "5000", faceMinor: 500_000, paymentMinor: null },
      { packageValue: "10000", faceMinor: 1_000_000, paymentMinor: null },
    ],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: "Redeem at amazon.co.jp.",
    links: [],
  },
  "rakuten-japan": {
    id: "rakuten-japan",
    name: "楽天ポイント",
    country: "JP",
    currency: "JPY",
    inStock: true,
    supportsDash: true,
    packages: [
      { packageValue: "1000", faceMinor: 100_000, paymentMinor: null },
      { packageValue: "3000", faceMinor: 300_000, paymentMinor: null },
    ],
    minMinor: null,
    maxMinor: null,
    stepMinor: null,
    instructions: "Redeem with Rakuten Point.",
    links: [],
  },
};
const fail = (message: string): AppError => ({ code: "invalid_argument", message, data: null });
const refuseBitrefill = ({ bitrefillRefusal: said }: World) => {
  if (said !== undefined) throw { ...fail("Bitrefill declined the request. Check the details and try again."), data: said ? { kind: "reason", reason: said } : null } satisfies AppError;
};
/** The network fee the fixture's Pay step would add to a gift card payment, in duffs. */
const PAY_FEE = 22_600;

/** What a move from Shielded brings to the Dash wallet at most, in duffs (dw-app reads the engine's `shielded_most`). */
function shieldedReach(ctx: Ctx, walletId: string): number {
  try {
    const most = SHIELDED_HANDLERS.shielded_most({ walletId, kind: "core" } as never, ctx) as ShieldedMost;
    return Number(BigInt(most.whole) / 1000n);
  } catch {
    return 0;
  }
}

/** dw-app's refusal of a quote the wallet can't pay with its fee, from the Dash wallet or with what the
 * Shielded balance brings on top (the payment's fee room, 200,000 duffs, with it): the order is not kept.
 * A move leaves a small Dash balance (`SMALL_CHANGE`) out, as funding.ts `counted` does. */
function checkAffordable(ctx: Ctx, walletId: string, duffs: number): void {
  const coins = ctx.world.wallets.find((w) => w.summary.walletId === walletId)?.coins ?? [];
  const available = coins.filter((c) => c.spendable && !c.reserved && !c.userLocked).reduce((n, c) => n + c.amount, 0);
  const counted = available > SMALL_CHANGE ? available : 0;
  if (available >= duffs + PAY_FEE || shieldedReach(ctx, walletId) >= duffs + PAY_FEE - counted + 200_000) return;
  throw { code: "send.amount_exceeds_balance", message: "fixture: amount exceeds balance", data: { kind: "duffs", needed: duffs + PAY_FEE, available } } satisfies AppError;
}
const PAID_DELETE = "A payment was recorded for this gift card order. Delete it once it is complete or cancelled.";
type Wallet = { account: GiftAccount; accounts: GiftStoredAccount[] };
type CtxState = { account: CtxAccount; pendingEmail: string | null; orders: (CtxOrder & { walletId: string; paid: boolean; redeemHost: string | null; unacknowledged?: boolean; /** The one account it was bought with; else any's. */ email?: string })[]; drafts: Map<number, string>; nextOrderId: number };
/** CTX's account and orders as the app's store keeps them, so a relaunch finds them again. */
export type CtxSaved = Omit<CtxState, "drafts">;
type BitrefillState = {
  accounts: Map<string, BitrefillAccount>;
  orders: (BitrefillOrder & { walletId: string; paid: boolean; instructions: string | null; claimHost: string | null })[];
  drafts: Map<number, string>;
  nextOrderId: number;
};
const states = new WeakMap<World, { wallets: Map<string, Wallet>; orders: (GiftOrder & { walletId: string; paid: boolean })[]; drafts: Map<number, string>; nextOrderId: number }>();
const ctxStates = new WeakMap<World, CtxState>();
type CardsRelayState = { account: CardsRelayAccount; pendingEmail: string | null; orders: (CardsRelayOrder & { walletId: string; paid: boolean })[]; drafts: Map<number, string>; nextOrderId: number };
const cardsrelayStates = new WeakMap<World, CardsRelayState>();
const bitrefillStates = new WeakMap<World, BitrefillState>();

/** Whether `draft` pays a gift card order by its address. */
const isOrderDraft = (world: World, draft: number) => [states, ctxStates, cardsrelayStates, bitrefillStates].some((of) => of.get(world)?.drafts.has(draft));

/** Whether CardsRelay orders can ask to be paid from Shielded, as the engine says. */
const takesShielded = (world: World): boolean => !world.cardsrelayCoreOnly;

/** Throws the refusal `world.giftOrderRefusal` sets for this step of an order's payment. */
function refuseOrder(world: World, at: "check" | "prepare" | "broadcast") {
  const refusal = world.giftOrderRefusal;
  if (refusal?.at === at) throw { code: refusal.code, message: refusal.message, data: null } as AppError;
}

function giftCards(world: World) {
  if (world.launch.network.kind !== "mainnet" || !world.settings.ui.giftCardsNetworks.includes("mainnet")) {
    throw fail("Enable experimental PiggyCards gift cards on mainnet first.");
  }
  let state = states.get(world);
  if (!state) {
    state = { wallets: new Map(), orders: [], drafts: new Map(), nextOrderId: 1 };
    states.set(world, state);
  }
  return state;
}

function walletOf(world: World, walletId: string): Wallet {
  const wallets = giftCards(world).wallets;
  let wallet = wallets.get(walletId);
  if (!wallet) {
    wallet = { account: { kind: "signedOut" }, accounts: [] };
    wallets.set(walletId, wallet);
  }
  return wallet;
}

function signedIn(world: World, walletId: string) {
  if (walletOf(world, walletId).account.kind !== "signedIn") throw fail("Sign in to PiggyCards first.");
  return giftCards(world);
}

function activate(wallet: Wallet, email: string): GiftAccount {
  wallet.accounts = [...wallet.accounts.filter((a) => a.email !== email).map((a) => ({ ...a, active: false })),
    { id: `fixture-${email}`, email, active: true }];
  return (wallet.account = { kind: "signedIn", email });
}

export function giftCardsHandlers(send: Handlers): Handlers {
  return {
    gift_card_account: ({ walletId }, { world }) => walletOf(world, walletId).account,
    gift_card_accounts: ({ walletId }, { world }) => walletOf(world, walletId).accounts,
    gift_card_signup: ({ walletId, email, termsAccepted }, { world }) => {
      if (!termsAccepted) throw fail("Accept the PiggyCards terms and conditions first.");
      return (walletOf(world, walletId).account = { kind: "codeSent", email });
    },
    gift_card_open_terms: () => null,
    gift_card_open_link: ({ link }) => {
      if (![...CARDSRELAY_MERCHANTS, ...Object.values(BITREFILL_DETAILS)].some((m) => m.links.includes(link))) throw fail("No gift card seller gave this address.");
      return null;
    },
    gift_card_verify_email: ({ walletId, code }, { world }) => {
      const wallet = walletOf(world, walletId);
      if (wallet.account.kind !== "codeSent" || code !== "123456") throw fail("Check the email code.");
      return activate(wallet, wallet.account.email);
    },
    gift_card_sign_in: ({ walletId, account }, { world }) => {
      const wallet = walletOf(world, walletId);
      const chosen = account === null ? wallet.accounts.find((a) => a.active) : wallet.accounts.find((a) => a.id === account);
      if (!chosen) throw fail("Set up a PiggyCards account first.");
      if (world.giftCardPasswordRefused) return (wallet.account = { kind: "codeSent", email: chosen.email });
      return activate(wallet, chosen.email);
    },
    gift_card_sign_out: ({ walletId }, { world }) => {
      const wallet = walletOf(world, walletId);
      const active = wallet.accounts.find((a) => a.active);
      return (wallet.account = active ? { kind: "canSignIn", email: active.email, autoResume: false } : { kind: "signedOut" });
    },
    gift_card_brands: ({ walletId }, { world }) => {
      signedIn(world, walletId);
      return BRANDS;
    },
    gift_card_catalog: ({ walletId }, { world }) => {
      signedIn(world, walletId);
      return [{ brandId: IN_STOCK.id, discountBps: 350, hasFixed: true, hasRange: false, minCents: 2500, maxCents: 10000 }];
    },
    gift_card_logo: ({ walletId, brand }, { world }) => {
      signedIn(world, walletId);
      return brand === IN_STOCK.id ? downloaded(world, LOGOS.hudson) : null;
    },
    gift_card_products: ({ walletId, brand }, { world }) => {
      signedIn(world, walletId);
      return brand === IN_STOCK.id ? inStock(world) : [];
    },
    gift_card_payments: ({ walletId }, { world }) => {
      const bought = (seller: GiftCardSeller, orders: readonly { id: string; walletId: string; txid: string | null; merchantName?: string; name?: string; cents?: number | null; faceMinor?: number; currency?: string; quantity?: number }[]) =>
        orders.flatMap((o): GiftCardPayment[] => {
          if (!o.txid || o.walletId !== walletId) return [];
          const merchantName = o.merchantName ?? o.name ?? "";
          const logo = merchantName.startsWith("Hudson Market") ? LOGOS.hudson : null;
          const here = logo !== null && (world.giftCardLogosHere?.includes(logo) ?? true);
          return [{ txid: o.txid, seller, orderId: o.id, merchantName, minor: o.faceMinor ?? o.cents ?? null, currency: o.currency ?? "USD", cards: o.quantity ?? 1, logo: here ? logo : null }];
        });
      return [...bought("piggy", states.get(world)?.orders ?? []), ...bought("ctx", (world.ctxGiftCards as CtxState | undefined)?.orders ?? []), ...bought("bitrefill", bitrefillStates.get(world)?.orders ?? []), ...bought("cardsrelay", cardsrelayStates.get(world)?.orders ?? [])];
    },
    gift_card_orders: ({ walletId }, { world }) =>
      signedIn(world, walletId).orders.filter((order) => order.walletId === walletId).map((order) => ({ ...order })).reverse(),
    gift_card_create_order: ({ walletId, brand, productId, cents, quantity }, ctx) => {
      const { world } = ctx;
      const state = signedIn(world, walletId);
      const product = brand === IN_STOCK.id ? inStock(world).find((p) => p.id === productId && p.values.includes(cents)) : undefined;
      if (!product) throw fail("This gift card value is unavailable.");
      if (quantity < 1 || quantity > product.maxQuantity) throw fail(PIGGY_FEWER_LEFT);
      const duffs = 12_345_678 * quantity;
      checkAffordable(ctx, walletId, duffs);
      const expiresAt = Math.floor(Date.now() / 1000) + 120;
      const order = {
        id: `fixture-order-${state.nextOrderId++}`, name: IN_STOCK.name, cents: cents * quantity, quantity, expiresAt, txid: null,
        paymentUnknown: false,
        invoice: { address: ADDRESS, duffs }, walletId, paid: false,
      };
      state.orders.push(order);
      return order;
    },
    gift_card_delete_order: ({ walletId, orderId }, { world }) => {
      const state = giftCards(world);
      const idx = state.orders.findIndex((o) => o.id === orderId && o.walletId === walletId);
      if (idx === -1) throw fail("This gift card order is unavailable for this wallet.");
      if (state.orders[idx].txid && !state.orders[idx].paid) throw fail(PAID_DELETE);
      state.orders.splice(idx, 1);
      for (const [handle, id] of state.drafts) {
        if (id === orderId) state.drafts.delete(handle);
      }
      return null;
    },
    gift_card_details: ({ walletId, orderId }, { world }) => {
      refuseOrder(world, "check");
      const order = signedIn(world, walletId).orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order) throw fail("Gift card order unavailable.");
      return {
        order,
        invoiceVerifiable: !order.paid && order.invoice !== null && !world.giftCardQuoteUnconfirmed,
        status: !order.paid ? "awaitingPayment" : world.giftCardCancelled ? "cancelled" : "complete",
        cards: order.paid ? Array.from({ length: world.giftCardsSent ?? order.quantity }, (_, i) => order.cents === 5000 && order.quantity === 1
          ? { name: order.name, code: null, pin: null, claimHost: "link-only.fixture.invalid", barcode: null, extras: [] }
          : world.giftCardLongCode
            ? { name: order.name, code: "6006491234567890123456789012345678", pin: "84210975316420", claimHost: null, barcode: null, extras: [] }
            : { name: order.name, code: `FIXTURE-GIFT-CODE${i > 0 ? `-${i + 1}` : ""}`, pin: "0000", claimHost: null, barcode: { format: "code128", content: `FIXTURE-GIFT-CODE${i > 0 ? `-${i + 1}` : ""}` }, extras: world.giftCardExtras ?? [] }) : [],
      };
    },
    gift_card_resend: ({ walletId, orderId }, { world }) => {
      const order = signedIn(world, walletId).orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order?.txid || order.paid) throw fail("This order cannot be resent.");
      order.paid = true;
      return null;
    },
    gift_card_open_claim: ({ walletId, orderId, card, host }, { world }) => {
      const order = signedIn(world, walletId).orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order?.paid || order.cents !== 5000 || card !== 0 || host !== "link-only.fixture.invalid") throw fail("The redemption link is unavailable.");
      world.giftClaimOpened = host;
      return null;
    },
    gift_card_draft: ({ walletId, orderId }, ctx) => {
      const state = signedIn(ctx.world, walletId);
      const order = state.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order || !order.invoice || order.txid || Date.now() >= order.expiresAt * 1000) throw fail("The gift card invoice is unavailable.");
      const handle = send.new_tx_draft!({ walletId }, ctx);
      ctx.world.send.drafts[handle].smallChangeToFee = true;
      state.drafts.set(handle, orderId);
      return handle;
    },
    draft_broadcast: (args, ctx) => {
      if (isOrderDraft(ctx.world, args.draft)) {
        throw fail("This draft belongs to a different payment flow.");
      }
      return send.draft_broadcast!(args, ctx);
    },
    draft_create_unsigned: (args, ctx) => {
      if (isOrderDraft(ctx.world, args.draft)) {
        throw fail("This draft belongs to a different payment flow.");
      }
      return send.draft_create_unsigned!(args, ctx);
    },
    gift_card_broadcast: ({ orderId, draft, prepared }, ctx) => {
      const { world } = ctx;
      refuseOrder(world, "broadcast");
      const tx = world.send.prepared[prepared];
      const state = signedIn(world, tx?.walletId ?? "");
      const order = state.orders.find((o) => o.id === orderId && o.walletId === tx?.walletId);
      const invoice = order?.invoice;
      const recipients = tx?.summary.outputs.filter((o) => !o.isChange);
      if (!order || !invoice || !tx || state.drafts.get(draft) !== orderId || tx.draft !== draft || recipients?.length !== 1 ||
        recipients[0].address !== invoice.address || recipients[0].amount !== invoice.duffs ||
        recipients[0].isMine || tx.summary.outputs.some((o) => o.isChange && !o.isMine)) throw fail("The payment differs from the gift card invoice.");
      if (order.txid && order.txid !== tx.summary.txid) throw fail("A payment already started for this order.");
      order.txid = tx.summary.txid;
      try {
        const result = send.draft_broadcast!({ draft, prepared }, ctx);
        order.paid = true;
        return result;
      } catch (e) {
        if (!tx.handedOver) order.txid = null;
        throw e;
      }
    },
    // --- CTX fixture handlers ---
    ctx_gift_card_login: ({ email }, { world }) => {
      const s = ctxState(world);
      s.pendingEmail = email;
      return null;
    },
    ctx_gift_card_verify: ({ email, code }, { world }) => {
      const s = ctxState(world);
      if (s.pendingEmail !== email || code !== "123456") throw fail("Check the email code.");
      s.pendingEmail = null;
      s.account = { kind: "signedIn", email };
      return s.account;
    },
    ctx_gift_card_account: (_args, { world }) => ctxState(world).account,
    ctx_gift_card_sign_in: (_args, { world }) => {
      const s = ctxState(world);
      if (s.account.kind === "canSignIn") s.account = { kind: "signedIn", email: s.account.email };
      else if (s.account.kind !== "signedIn") throw fail("Sign in to CTX first.");
      return s.account;
    },
    ctx_gift_card_sign_out: (_args, { world }) => {
      const s = ctxState(world);
      s.account = { kind: "signedOut" };
      return s.account;
    },
    ctx_gift_card_merchants: (_args, { world }) => {
      ctxState(world);
      return ctxMerchants(world);
    },
    ctx_gift_card_logo: ({ merchantId }, { world }) => {
      ctxState(world);
      const m = CTX_MERCHANTS.find((x) => x.id === merchantId);
      return m?.hasLogo ? downloaded(world, m.id === "ctx-1" ? LOGOS.hudson : LOGOS.coffee) : null;
    },
    ctx_gift_card_merchant: ({ merchantId }, { world }) => {
      ctxSignedIn(world);
      const m = ctxMerchants(world).find((m) => m.id === merchantId);
      if (!m) throw fail("CTX merchant unavailable.");
      return m;
    },
    ctx_gift_card_open_claim: ({ orderId, host }, { world }) => {
      const s = ctxSignedIn(world);
      const order = s.orders.find((o) => o.id === orderId);
      if (!order?.paid || !order.redeemHost || order.redeemHost !== host) throw fail("The redemption link is unavailable.");
      world.giftClaimOpened = host;
      return null;
    },
    ctx_gift_card_purchase: ({ walletId, merchantId, cents }, { world }) => {
      const s = ctxSignedIn(world);
      const m = CTX_MERCHANTS.find((m) => m.id === merchantId);
      const valid =
        m !== undefined &&
        (m.values.includes(cents) || (m.min !== null && m.max !== null && cents >= m.min && cents <= m.max));
      if (!m || !valid) throw fail("This gift card value is unavailable.");
      const createdAt = Math.floor(Date.now() / 1000);
      const order: CtxOrder & { walletId: string; paid: boolean; redeemHost: string | null } = {
        id: `ctx-order-${s.nextOrderId++}`,
        merchantName: m.name,
        cents,
        status: "unpaid",
        invoice: world.ctxPaymentRequest ? null : { address: ADDRESS, duffs: 12_345_678 },
        request: world.ctxPaymentRequest ? { duffs: 12_345_678, host: "pay.ctx.com" } : null,
        txid: null,
        paymentUnknown: false,
        createdAt,
        expiresAt: createdAt + 120,
        walletId,
        paid: false,
        redeemHost: cents === 5000 ? "ctx-link.fixture.invalid" : null,
      };
      s.orders.push(order);
      return order;
    },
    ctx_gift_card_delete_order: ({ walletId, orderId }, { world }) => {
      const s = ctxState(world);
      const idx = s.orders.findIndex((o) => o.id === orderId && o.walletId === walletId);
      if (idx === -1) throw fail("This CTX order is unavailable.");
      if (s.orders[idx].txid && !s.orders[idx].paid) throw fail(PAID_DELETE);
      s.orders.splice(idx, 1);
      for (const [handle, id] of s.drafts) {
        if (id === orderId) s.drafts.delete(handle);
      }
      return null;
    },
    ctx_gift_card_details: ({ orderId }, { world }) => {
      refuseOrder(world, "check");
      const s = ctxSignedIn(world);
      const order = s.orders.find((o) => o.id === orderId);
      if (!order) throw fail("CTX order unavailable.");
      return {
        order,
        invoiceVerifiable: order.status === "unpaid" && (order.invoice !== null || order.request !== null) && !world.giftCardQuoteUnconfirmed && !world.ctxInvoiceProblem,
        finished: order.status === "fulfilled" || order.status === "rejected",
        cardNumber: order.paid ? "FIXTURE-CTX-CODE" : null,
        cardPin: order.paid ? "1234" : null,
        redeemUrl: order.paid && order.redeemHost ? `https://${order.redeemHost}/claim` : null,
        barcode: order.paid ? { format: "qr", content: "FIXTURE-CTX-CODE" } : null,
        extras: [],
        invoiceProblem: order.status === "unpaid" && !order.paid ? world.ctxInvoiceProblem ?? null : null,
        paymentUnacknowledged: order.unacknowledged === true && order.status === "unpaid",
      };
    },
    ctx_gift_card_open_request: ({ walletId, orderId }, { world }) => {
      const s = ctxSignedIn(world);
      const order = s.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order?.request || order.status !== "unpaid") throw fail("The CTX invoice is unavailable.");
      if (order.txid) throw { code: "uri.payment_request_paid", message: "this payment request already has a payment", data: null } as AppError;
      const failure = world.ctxInvoiceProblem === "changed" ? { kind: "invalidAmount" as const } : world.ctxRequestFailure;
      if (failure) return { kind: "failed", reason: failure, fallback: null };
      const ack = world.ctxPaymentRequest === "acknowledged" || world.ctxPaymentRequest === undefined ? "acknowledged" : "notAcknowledged";
      const request = openProviderRequest(world, `ctx:${orderId}`, order.request.host, null, [{ address: ADDRESS, amount: order.request.duffs }], ack, world.ctxRequestValidSecs);
      return { kind: "ready", request };
    },
    ctx_gift_card_request_broadcast: ({ orderId, requestId, draft, prepared }, ctx) => {
      const { world } = ctx;
      refuseOrder(world, "broadcast");
      const s = ctxSignedIn(world);
      const order = s.orders.find((o) => o.id === orderId);
      if (!order?.request || !isProviderRequest(world, requestId, `ctx:${orderId}`)) throw fail("The CTX invoice is unavailable.");
      const txid = world.send.prepared[prepared]?.summary.txid ?? null;
      const payment = paymentRequestHandlers(send).bip70_broadcast!({ requestId, draft, prepared }, ctx);
      order.txid = txid;
      if (payment.ack.kind === "acknowledged") {
        order.paid = true;
        order.status = "paid";
      } else if (world.ctxPaymentRequest !== "notYetAcknowledged") {
        order.unacknowledged = true;
      }
      return payment;
    },
    draft_prepare: (args, ctx) => {
      const refusal = ctx.world.ctxPrepareRefusal;
      const requested = providerOrderOfDraft(ctx.world, args.draft)?.startsWith("ctx:") === true;
      if (refusal && requested) throw fail(refusal);
      if (requested || isOrderDraft(ctx.world, args.draft)) refuseOrder(ctx.world, "prepare");
      return send.draft_prepare!(args, ctx);
    },
    ctx_gift_card_post_due: ({ walletId }, { world }) => {
      world.ctxRetryCalls = (world.ctxRetryCalls ?? 0) + 1;
      if (ctxState(world).account.kind !== "signedIn") return { handled: 0, nextAt: null, failed: false };
      const untold = ctxState(world).orders.filter((o) => o.walletId === walletId && o.txid !== null && !o.paid && !o.unacknowledged && o.status === "unpaid");
      if (untold.length === 0) return { handled: 0, nextAt: null, failed: false };
      if (!world.ctxRetryAcknowledges) return { handled: 0, nextAt: Math.floor(Date.now() / 1000) + 30, failed: false };
      for (const order of untold) {
        order.paid = true;
        order.status = "paid";
      }
      return { handled: untold.length, nextAt: null, failed: false };
    },
    ctx_gift_card_orders: ({ walletId }, { world }) => {
      const { account, orders } = ctxSignedIn(world);
      const email = account.kind === "signedIn" ? account.email : null;
      return orders.filter((order) => order.walletId === walletId && (order.email ?? email) === email).map((order) => ({ ...order })).reverse();
    },
    ctx_gift_card_draft: ({ walletId, orderId }, ctx) => {
      const s = ctxSignedIn(ctx.world);
      const order = s.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order || !order.invoice || order.txid) throw fail("The CTX invoice is unavailable.");
      const handle = send.new_tx_draft!({ walletId }, ctx);
      ctx.world.send.drafts[handle].smallChangeToFee = true;
      s.drafts.set(handle, orderId);
      return handle;
    },
    ctx_gift_card_broadcast: ({ orderId, draft, prepared }, ctx) => {
      const { world } = ctx;
      refuseOrder(world, "broadcast");
      const tx = world.send.prepared[prepared];
      const s = ctxSignedIn(world);
      const order = s.orders.find((o) => o.id === orderId);
      const invoice = order?.invoice;
      const recipients = tx?.summary.outputs.filter((o) => !o.isChange);
      if (!order || !invoice || !tx || s.drafts.get(draft) !== orderId || tx.draft !== draft || recipients?.length !== 1 ||
        recipients[0].address !== invoice.address || recipients[0].amount !== invoice.duffs) throw fail("The payment differs from the CTX invoice.");
      order.txid = tx.summary.txid;
      try {
        const result = send.draft_broadcast!({ draft, prepared }, ctx);
        order.paid = true;
        order.status = "paid";
        return result;
      } catch (e) {
        if (!tx.handedOver) order.txid = null;
        throw e;
      }
    },
    // --- CardsRelay fixture handlers ---
    cardsrelay_gift_card_login: ({ email }, { world }) => {
      cardsrelayState(world).pendingEmail = email;
      return null;
    },
    cardsrelay_gift_card_verify: ({ email, code }, { world }) => {
      const s = cardsrelayState(world);
      if (s.pendingEmail !== email || code !== "123456") throw fail("That code is not right. 4 tries left.");
      s.pendingEmail = null;
      s.account = { kind: "signedIn", email };
      return s.account;
    },
    cardsrelay_gift_card_account: (_args, { world }) => cardsrelayState(world).account,
    cardsrelay_gift_card_sign_in: (_args, { world }) => {
      const s = cardsrelayState(world);
      if (s.account.kind === "canSignIn") s.account = { kind: "signedIn", email: s.account.email };
      else if (s.account.kind !== "signedIn") throw fail("Sign in to CardsRelay first.");
      return s.account;
    },
    cardsrelay_gift_card_sign_out: (_args, { world }) => {
      const s = cardsrelayState(world);
      s.account = { kind: "signedOut" };
      return s.account;
    },
    cardsrelay_gift_card_merchants: ({ country }, { world }) => {
      cardsrelayState(world);
      return cardsrelayList(country).map((m) => ({ ...m, shielded: takesShielded(world), values: [], min: null, max: null, savings: [], terms: null, instructions: null, links: [] }));
    },
    cardsrelay_gift_card_logo: ({ merchantId }, { world }) => {
      cardsrelayState(world);
      return CARDSRELAY_MERCHANTS.find((m) => m.id === merchantId)?.hasLogo ? LOGOS.hudson : null;
    },
    cardsrelay_gift_card_merchant: ({ merchantId }, { world }) => {
      cardsrelayState(world);
      const m = CARDSRELAY_MERCHANTS.find((m) => m.id === merchantId);
      if (!m) throw fail("This CardsRelay merchant is currently unavailable.");
      const less = world.cardsrelayDearerBps ?? 0;
      const savings = m.savings.map((s) => ({ ...s, discountBps: s.discountBps - less }));
      return { ...m, shielded: takesShielded(world), discountBps: m.discountBps - less, savings, hasLogo: false, delayed: false };
    },
    cardsrelay_gift_card_open_claim: ({ orderId, card, host }, { world }) => {
      const order = cardsrelaySignedIn(world).orders.find((o) => o.id === orderId);
      if (!order?.paid || cardsrelayCards(order)[card]?.redeemHost !== host) throw fail("The redemption link is unavailable.");
      world.giftClaimOpened = host;
      return null;
    },
    cardsrelay_gift_card_purchase: ({ walletId, merchantId, merchantName, cents, currency, discountBps: shown, network: asked }, { world }) => {
      const s = cardsrelaySignedIn(world);
      const m = CARDSRELAY_MERCHANTS.find((m) => m.id === merchantId);
      if (!m || !(m.values.includes(cents) || (m.min !== null && m.max !== null && cents >= m.min && cents <= m.max))) {
        throw fail("This merchant doesn't sell that amount. Choose another amount.");
      }
      if (currency !== m.currency) throw fail(CARDSRELAY_CURRENCY_CHANGED);
      const createdAt = Math.floor(Date.now() / 1000);
      const mainnet = world.launch.network.kind === "mainnet";
      const network = takesShielded(world) ? asked : "core";
      const discountBps = (m.savings.find((s) => cents >= s.min && cents <= s.max) ?? m).discountBps - (world.cardsrelayDearerBps ?? 0);
      if (discountBps < shown) throw fail(CARDSRELAY_PRICE_CHANGED);
      const order: CardsRelayOrder & { walletId: string; paid: boolean } = {
        id: `cr-order-${s.nextOrderId++}`,
        merchantId,
        merchantName,
        cents,
        currency,
        paymentCents: Math.ceil((cents * (10_000 - discountBps)) / 10_000),
        discountBps,
        status: "unpaid",
        reason: null,
        network,
        invoice: { address: network === "shielded" ? (mainnet ? MAINNET_SHIELDED_ADDRESS : SHIELDED_ADDRESS) : mainnet ? ADDRESS : "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd", duffs: 12_345_678 },
        txid: null,
        paymentUnknown: false,
        country: m.countries[0] ?? null,
        refundAddress: mainnet ? "XpESxaUmonkq8RaLLp46Brx2K39ggQe226" : "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV",
        createdAt,
        expiresAt: createdAt + 1740,
        walletId,
        paid: false,
      };
      s.orders.push(order);
      return order;
    },
    cardsrelay_gift_card_delete_order: ({ walletId, orderId }, { world }) => {
      const s = cardsrelayState(world);
      const idx = s.orders.findIndex((o) => o.id === orderId && o.walletId === walletId);
      if (idx === -1) throw fail("This CardsRelay order is unavailable.");
      if (s.orders[idx].txid && !s.orders[idx].paid) throw fail(PAID_DELETE);
      s.orders.splice(idx, 1);
      for (const [handle, id] of s.drafts) {
        if (id === orderId) s.drafts.delete(handle);
      }
      return null;
    },
    cardsrelay_gift_card_details: ({ orderId }, { world }) => {
      refuseOrder(world, "check");
      const order = cardsrelaySignedIn(world).orders.find((o) => o.id === orderId);
      if (!order) throw fail("This CardsRelay order is unavailable.");
      reprice(world, order, "details");
      if (world.cardsrelayRefund && !order.paid) {
        Object.assign(order, { status: "rejected", reason: "refunded", invoice: null, expiresAt: 0 });
      }
      return {
        order: { ...order, ...(world.cardsrelayListingGone && { merchantId: "cr-gone" }) },
        invoiceVerifiable: order.status === "unpaid" && order.invoice !== null && !world.giftCardQuoteUnconfirmed && !world.cardsrelayPriceChanged,
        priceChanged: order.status === "unpaid" && !order.txid && world.cardsrelayPriceChanged === true,
        finished: order.status === "fulfilled" || order.reason === "refunded",
        cards: order.paid ? cardsrelayCards(order) : [],
        refund: order.reason === "refunded" ? (world.cardsrelayRefund ?? null) : null,
        partialRefund: null,
      };
    },
    cardsrelay_gift_card_orders: ({ walletId }, { world }) =>
      cardsrelaySignedIn(world).orders.filter((o) => o.walletId === walletId).map((o) => ({ ...o })).reverse(),
    cardsrelay_gift_card_draft: ({ walletId, orderId }, ctx) => {
      const s = cardsrelaySignedIn(ctx.world);
      const order = s.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order || !order.invoice || order.txid || order.network !== "core") throw fail("The CardsRelay invoice is unavailable or has expired.");
      const handle = send.new_tx_draft!({ walletId }, ctx);
      ctx.world.send.drafts[handle].smallChangeToFee = true;
      s.drafts.set(handle, orderId);
      return handle;
    },
    cardsrelay_gift_card_broadcast: ({ orderId, draft, prepared }, ctx) => {
      const { world } = ctx;
      refuseOrder(world, "broadcast");
      const tx = world.send.prepared[prepared];
      const s = cardsrelaySignedIn(world);
      const order = s.orders.find((o) => o.id === orderId);
      const invoice = order?.invoice;
      const recipients = tx?.summary.outputs.filter((o) => !o.isChange);
      if (!order || !invoice || !tx || s.drafts.get(draft) !== orderId || tx.draft !== draft || recipients?.length !== 1 ||
        recipients[0].address !== invoice.address || recipients[0].amount !== invoice.duffs) throw fail("The payment differs from the gift card invoice.");
      order.txid = tx.summary.txid;
      try {
        const result = send.draft_broadcast!({ draft, prepared }, ctx);
        order.paid = true;
        order.status = "fulfilled";
        return result;
      } catch (e) {
        if (!tx.handedOver) order.txid = null;
        throw e;
      }
    },
    cardsrelay_gift_card_pay_shielded: ({ walletId, orderId, invoice, grant }, ctx) => {
      const order = cardsrelaySignedIn(ctx.world).orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order?.invoice || order.network !== "shielded") throw fail("The CardsRelay invoice is unavailable or has expired.");
      if (order.txid) throw fail("A payment was already started for this CardsRelay order.");
      refuseOrder(ctx.world, "prepare");
      reprice(ctx.world, order, "pay");
      if (order.invoice.address !== invoice.address || order.invoice.duffs !== invoice.duffs) throw fail("The CardsRelay invoice changed. Get a new quote before paying.");
      const spend = { walletId, to: order.invoice.address, credits: `${order.invoice.duffs}000`, memo: null, grant, confirmUnrecorded: false, tip: false };
      const { state } = SHIELDED_HANDLERS.shielded_send(spend as never, ctx) as ShieldedSpendOutcome;
      order.txid = "5e".repeat(32);
      if (ctx.world.pending.shielded!.recordLost || state !== "done") throw { code: "platform.broadcast_unknown", message: "fixture: this payment may have left", data: { kind: "artifact", artifact: "shielded transfer" } } satisfies AppError;
      Object.assign(order, { paid: true, status: "fulfilled" });
      return { txid: order.txid };
    },
    // --- Bitrefill fixture handlers ---
    bitrefill_gift_card_account: ({ walletId }, { world }) => bitrefillAccount(bitrefillState(world), walletId),
    bitrefill_gift_card_resume: ({ walletId }, { world }) => {
      const s = bitrefillState(world);
      const cur = bitrefillAccount(s, walletId);
      const next: BitrefillAccount = cur.kind === "canSignIn" ? { kind: "signedIn", guestEmail: cur.guestEmail } : cur;
      s.accounts.set(walletId, next);
      return next;
    },
    bitrefill_gift_card_sign_in: ({ walletId }, { world }) => {
      const s = bitrefillState(world);
      const cur = bitrefillAccount(s, walletId);
      const next: BitrefillAccount = { kind: "signedIn", guestEmail: cur.guestEmail };
      s.accounts.set(walletId, next);
      return next;
    },
    bitrefill_gift_card_cancel_sign_in: () => null,
    bitrefill_gift_card_sign_out: ({ walletId }, { world }) => {
      const s = bitrefillState(world);
      const cur = bitrefillAccount(s, walletId);
      const next: BitrefillAccount = { kind: "guest", guestEmail: cur.guestEmail };
      s.accounts.set(walletId, next);
      return next;
    },
    bitrefill_gift_card_merchants: ({ country }, { world }) => {
      bitrefillState(world);
      return BITREFILL_CATALOG[country.toUpperCase()] ?? [];
    },
    bitrefill_gift_card_logo: ({ merchantId }, { world }) => {
      bitrefillState(world);
      return merchantId === "fixture-groceries-usa" ? LOGOS.hudson : merchantId === "steam-usa" ? LOGOS.arcade : null;
    },
    bitrefill_gift_card_merchant: ({ merchantId }, { world }) => {
      bitrefillState(world);
      const d = BITREFILL_DETAILS[merchantId];
      if (!d) throw fail("Bitrefill merchant unavailable.");
      return d;
    },
    bitrefill_gift_card_purchase: ({ walletId, purchase }, { world }) => {
      const s = bitrefillState(world);
      const d = BITREFILL_DETAILS[purchase.merchantId];
      if (!d) throw fail("Bitrefill merchant unavailable.");
      const acc = bitrefillAccount(s, walletId);
      if (purchase.guest) {
        const em = purchase.email?.trim() ?? "";
        if (!em.includes("@")) throw fail("Enter a valid email address for your receipt.");
        s.accounts.set(walletId, { ...acc, guestEmail: em });
      } else if (acc.kind !== "signedIn") {
        throw fail("Sign in with Bitrefill or check out as guest with a receipt email.");
      }
      refuseBitrefill(world);
      const createdAt = Math.floor(Date.now() / 1000);
      const order: BitrefillOrder & { walletId: string; paid: boolean; instructions: string | null; claimHost: string | null } = {
        id: `br-order-${s.nextOrderId++}`,
        merchantId: d.id,
        merchantName: purchase.merchantName,
        currency: purchase.currency,
        faceMinor: purchase.faceMinor,
        paymentMinor: purchase.paymentMinor,
        status: "unpaid",
        invoice: { address: ADDRESS, duffs: 12_345_678 },
        txid: null,
        country: d.country,
        paymentUnknown: false,
        createdAt,
        expiresAt: createdAt + 900,
        walletId,
        paid: false,
        instructions: d.instructions,
        claimHost: null,
      };
      s.orders.push(order);
      return order;
    },
    bitrefill_gift_card_orders: ({ walletId }, { world }) =>
      bitrefillState(world).orders.filter((order) => order.walletId === walletId).map((order) => ({ ...order })).reverse(),
    bitrefill_gift_card_details: ({ walletId, orderId }, { world }) => {
      refuseOrder(world, "check");
      const s = bitrefillState(world);
      const order = s.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order) throw fail("Bitrefill order unavailable.");
      refuseBitrefill(world);
      return {
        order: { ...order, currency: world.bitrefillOrderCurrency ?? order.currency },
        invoiceVerifiable: order.status === "unpaid" && order.invoice !== null && !world.giftCardQuoteUnconfirmed,
        finished: order.status === "complete" || order.status === "failed",
        cards: order.paid
          ? [{
              code: "FIXTURE-BITREFILL-CODE",
              pin: "4321",
              claimHost: order.claimHost,
              instructions: order.instructions,
              links: BITREFILL_DETAILS[order.merchantId]?.links ?? [],
              barcode: world.bitrefillNoBarcode ? null : { format: "qr", content: "FIXTURE-BITREFILL-CODE" },
              expires: null,
              extras: [],
            }]
          : [],
      };
    },
    bitrefill_gift_card_delete_order: ({ walletId, orderId }, { world }) => {
      const s = bitrefillState(world);
      const idx = s.orders.findIndex((o) => o.id === orderId && o.walletId === walletId);
      if (idx === -1) throw fail("This Bitrefill order is unavailable.");
      if (s.orders[idx].txid && !s.orders[idx].paid) throw fail(PAID_DELETE);
      s.orders.splice(idx, 1);
      for (const [handle, id] of s.drafts) {
        if (id === orderId) s.drafts.delete(handle);
      }
      return null;
    },
    bitrefill_gift_card_open_claim: ({ walletId, orderId, host }, { world }) => {
      const s = bitrefillState(world);
      const order = s.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order?.paid || order.claimHost !== host) throw fail("The redemption link is unavailable.");
      world.giftClaimOpened = host;
      return null;
    },
    bitrefill_gift_card_draft: ({ walletId, orderId }, ctx) => {
      const s = bitrefillState(ctx.world);
      const order = s.orders.find((o) => o.id === orderId && o.walletId === walletId);
      if (!order || !order.invoice || order.txid) throw fail("The Bitrefill invoice is unavailable.");
      const handle = send.new_tx_draft!({ walletId }, ctx);
      ctx.world.send.drafts[handle].smallChangeToFee = true;
      s.drafts.set(handle, orderId);
      return handle;
    },
    bitrefill_gift_card_broadcast: ({ orderId, draft, prepared }, ctx) => {
      const { world } = ctx;
      refuseOrder(world, "broadcast");
      const tx = world.send.prepared[prepared];
      const s = bitrefillState(world);
      const order = s.orders.find((o) => o.id === orderId);
      const invoice = order?.invoice;
      const recipients = tx?.summary.outputs.filter((o) => !o.isChange);
      if (!order || !invoice || !tx || s.drafts.get(draft) !== orderId || tx.draft !== draft || recipients?.length !== 1 ||
        recipients[0].address !== invoice.address || recipients[0].amount !== invoice.duffs) {
        throw fail("The payment differs from the Bitrefill invoice.");
      }
      order.txid = tx.summary.txid;
      try {
        const result = send.draft_broadcast!({ draft, prepared }, ctx);
        order.paid = true;
        order.status = "complete";
        return result;
      } catch (e) {
        if (!tx.handedOver) order.txid = null;
        throw e;
      }
    },
  };
}

function bitrefillAccount(state: BitrefillState, walletId: string): BitrefillAccount {
  let account = state.accounts.get(walletId);
  if (!account) {
    account = { kind: "guest", guestEmail: null };
    state.accounts.set(walletId, account);
  }
  return account;
}

function bitrefillState(world: World): BitrefillState {
  if (world.launch.network.kind !== "mainnet" || !world.settings.ui.bitrefillGiftCardsNetworks.includes("mainnet")) {
    throw fail("Enable experimental Bitrefill gift cards on mainnet first.");
  }
  let state = bitrefillStates.get(world);
  if (!state) {
    state = { accounts: new Map(), orders: [], drafts: new Map(), nextOrderId: 1 };
    bitrefillStates.set(world, state);
  }
  return state;
}

function cardsrelayCards(order: CardsRelayOrder): CardsRelayCard[] {
  const card: CardsRelayCard = { number: "TEST-6A3A-36D8-F87E", pin: "4821", redeemHost: null, redeemChallenge: null, barcodeValue: null, barcodeFormat: null };
  if (order.merchantId === "cr-barcode-fixed") return [{ ...card, barcodeValue: "4006381333931", barcodeFormat: "ean13" }];
  if (order.merchantId === "cr-groceries-range") return [{ ...card, pin: null, redeemHost: "redeem.fixture.invalid", redeemChallenge: "9034" }];
  return [card];
}

function cardsrelayState(world: World): CardsRelayState {
  if (!world.settings.ui.cardsrelayGiftCardsNetworks.includes(world.launch.network.dirName)) {
    throw fail("Turn on CardsRelay gift cards in Settings first.");
  }
  let state = cardsrelayStates.get(world);
  if (!state) {
    const orders = (world.cardsrelayOrders ?? []).map((o) => ({ ...o, walletId: world.wallets[0].summary.walletId, paid: o.status === "fulfilled" }));
    state = { account: orders.length > 0 ? { kind: "signedIn", email: "buyer@example.invalid" } : { kind: "signedOut" }, pendingEmail: null, orders, drafts: new Map(), nextOrderId: orders.length + 1 };
    cardsrelayStates.set(world, state);
  }
  return state;
}

/** `world.cardsrelayRepriceAt`: the order asks for another amount from this read on. */
function reprice(world: World, order: CardsRelayOrder, at: "details" | "pay") {
  if (world.cardsrelayRepriceAt !== at || !order.invoice) return;
  world.cardsrelayRepriceAt = undefined;
  order.invoice = { ...order.invoice, duffs: 12_500_000 };
}

function cardsrelaySignedIn(world: World): CardsRelayState {
  const s = cardsrelayState(world);
  if (s.account.kind !== "signedIn") throw fail("Sign in to CardsRelay first.");
  return s;
}

/** CTX's merchants, each under the name a test gave it (`world.ctxMerchantNames`), if any. */
const ctxMerchants = (world: World): CtxMerchant[] =>
  CTX_MERCHANTS.map((m) => (world.ctxMerchantNames?.[m.id] ? { ...m, name: world.ctxMerchantNames[m.id] } : m));

function ctxState(world: World): CtxState {
  if (!world.settings.ui.ctxGiftCardsNetworks.includes(world.launch.network.dirName)) {
    throw fail("Enable experimental CTX gift cards in Settings first.");
  }
  let state = ctxStates.get(world);
  if (!state) {
    const saved = (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 });
    // Open drafts live in memory only, as in the app: not enumerable, so a relaunch drops them.
    state = Object.defineProperty(saved, "drafts", { value: new Map<number, string>(), enumerable: false }) as CtxState;
    ctxStates.set(world, state);
  }
  return state;
}

function ctxSignedIn(world: World): CtxState {
  const s = ctxState(world);
  if (s.account.kind !== "signedIn") throw fail("Sign in to CTX first.");
  return s;
}
