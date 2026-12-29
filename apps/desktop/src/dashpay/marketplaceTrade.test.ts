// MarketplaceTrade: each write sizes its grant with `grant_request` (the purchase with the price
// the user saw), asks the vault through the grant model, says its outcome, and runs one at a time.

import { describe, expect, it, vi } from "vitest";
import type { GrantAction, MarketplaceName } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { GrantModel, PAYMENT_PROMPT } from "../tools/grant";
import { fakeVault } from "../tools/testApi";
import { MarketplaceTrade, tradeError, type TradeApi } from "./marketplaceTrade";

const ME = "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF";
const BOB = "8GopLQQPjKr2gXjNEt9G8k2PzRZrdbBqQBNTCXV2DYiN";

const name = (over: Partial<MarketplaceName> = {}): MarketplaceName => ({
  documentId: "Doc1",
  label: "Coffee",
  normalizedLabel: "coffee",
  ownerId: BOB,
  price: "200000000000",
  createdAtMs: 0,
  updatedAtMs: 0,
  transferredAtMs: null,
  ...over,
});

const until = async (cond: () => boolean) => {
  for (let i = 0; i < 100 && !cond(); i++) await new Promise((r) => setTimeout(r, 0));
  expect(cond()).toBe(true);
};

function setup(overrides: Partial<TradeApi> = {}) {
  const { api: vault, calls } = fakeVault();
  const api: TradeApi = {
    grantRequest: vi.fn(async (_w: string, _i: string, a: GrantAction) => ({
      maxDuffs: 0,
      maxCredits: a.kind === "marketplacePurchase" ? String(BigInt(a.price) + 300_000_000n) : "300000000",
    })),
    marketplaceNameState: vi.fn(async () => name()),
    marketplacePurchase: vi.fn(async () => name({ ownerId: ME, price: null })),
    marketplaceSetPrice: vi.fn(async (_w, _i, _n, price) => name({ ownerId: ME, price })),
    marketplaceDelist: vi.fn(async () => name({ ownerId: ME, price: null })),
    marketplaceTransfer: vi.fn(async (_w, _i, _n, to) => name({ ownerId: to, price: null })),
    ...overrides,
  };
  const done: (MarketplaceName | null)[] = [];
  const grants = new GrantModel(vault);
  const trade = new MarketplaceTrade(api, grants, WALLET_A, ME, (n) => done.push(n));
  const authorize = async () => {
    await until(() => grants.pending !== null);
    expect(await grants.submit("pw")).toBe(true);
  };
  return { vault, api, calls, grants, trade, done, authorize };
}

describe("MarketplaceTrade", () => {
  it("IOS-084 buys at the price shown, under a grant of that price plus the fee reserve", async () => {
    const { api, calls, trade, done, authorize } = setup();
    const result = trade.buy(name());
    expect(trade.running).toBe("buy");
    await authorize();
    expect(await result).toEqual({ kind: "buy", ok: true, text: "Coffee is yours now." });
    expect(api.grantRequest).toHaveBeenCalledWith(WALLET_A, ME, { kind: "marketplacePurchase", price: "200000000000" });
    expect(calls.authorize[0].purpose).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "200300000000" });
    expect(api.marketplacePurchase).toHaveBeenCalledWith(WALLET_A, ME, "Coffee", "200000000000", "grant-1");
    expect(done.map((n) => n?.ownerId)).toEqual([ME]);
    expect(trade.running).toBeNull();
  });

  it("IOS-084 a name not for sale cannot be bought", async () => {
    const { api, trade } = setup();
    expect(await trade.buy(name({ price: null }))).toBeNull();
    expect(api.grantRequest).not.toHaveBeenCalled();
  });

  it("IOS-084 lists, delists and transfers under a marketplaceWrite grant", async () => {
    const { api, trade, done, authorize } = setup();
    const mine = name({ ownerId: ME, price: null });
    let r = trade.list(mine, "50000000000");
    await authorize();
    expect((await r)?.text).toBe("Coffee is listed for sale.");
    expect(api.marketplaceSetPrice).toHaveBeenCalledWith(WALLET_A, ME, "Coffee", "50000000000", "grant-1");
    r = trade.delist(mine);
    await authorize();
    expect((await r)?.text).toBe("Coffee is no longer for sale.");
    r = trade.transfer(mine, BOB);
    await authorize();
    expect((await r)?.text).toBe("Coffee was transferred.");
    expect(api.marketplaceTransfer).toHaveBeenCalledWith(WALLET_A, ME, "Coffee", BOB, "grant-3");
    expect(vi.mocked(api.grantRequest).mock.calls.map((c) => c[2])).toEqual([{ kind: "marketplaceWrite" }, { kind: "marketplaceWrite" }, { kind: "marketplaceWrite" }]);
    expect(done.map((n) => n?.ownerId)).toEqual([ME, ME, BOB]);
  });

  it("asks to give a username away or offer it, and not to buy one or take an offer down, while payments under the limit don't ask", async () => {
    const { vault, api, calls, grants, trade, authorize } = setup();
    vault.paymentAuthentication.mockResolvedValue(false);
    const mine = name({ ownerId: ME });
    expect((await trade.buy(name()))?.ok).toBe(true);
    expect((await trade.delist(mine))?.ok).toBe(true);
    expect(calls.authorize.map((c) => c.credential.kind)).toEqual(["unencrypted", "unencrypted"]);
    for (const [start, write] of [
      [() => trade.list(mine, "1"), api.marketplaceSetPrice],
      [() => trade.transfer(mine, BOB), api.marketplaceTransfer],
    ] as const) {
      let r = start();
      await until(() => grants.pending !== null);
      expect(write).not.toHaveBeenCalled();
      trade.cancel();
      expect(await r).toBeNull();
      expect(write).not.toHaveBeenCalled();
      r = start();
      await authorize();
      expect((await r)?.ok).toBe(true);
      expect(calls.authorize.at(-1)?.credential.kind).toBe("passphrase");
    }
  });

  it("IOS-084 one action at a time; a cancelled passphrase writes nothing", async () => {
    const { api, grants, trade, done } = setup();
    const first = trade.buy(name());
    expect(await trade.delist(name({ ownerId: ME }))).toBeNull();
    await until(() => grants.pending !== null);
    trade.cancel();
    expect(await first).toBeNull();
    expect(api.marketplacePurchase).not.toHaveBeenCalled();
    expect(done).toEqual([]);
    expect(trade.outcome).toBeNull();
    expect(trade.busy).toBe(false);
  });

  it("IOS-084 a refusal is said in plain words, the unused grant is revoked and the name read again", async () => {
    const credits = appError("platform.insufficient_credits", { kind: "credits", needed: "200300000000", available: "1" });
    const { calls, grants, trade, done, authorize } = setup({ marketplacePurchase: vi.fn(async () => Promise.reject(credits)) });
    const r = trade.buy(name());
    expect(grants.prompt).toBe(PAYMENT_PROMPT);
    await authorize();
    expect(await r).toEqual({ kind: "buy", ok: false, text: "Your DashPay balance is too low. Top it up and try again." });
    expect(calls.revoked).toEqual(["grant-1"]);
    expect(done).toEqual([null]);
    trade.list(name({ ownerId: ME }), "1");
    expect(grants.prompt).toBeNull();
  });

  it("IOS-084 a refused purchase says what changed: a new price, a sale, or that it landed after all", async () => {
    const refused = vi.fn(async () => Promise.reject(appError("platform.price_changed")));
    for (const [now, text] of [
      [name({ price: "300000000000" }), "The price of Coffee changed. Check the new price before you buy."],
      [name({ price: null }), "Coffee is no longer for sale at this price."],
      [name({ ownerId: "9xyz", price: "200000000000" }), "Coffee is no longer for sale at this price."],
      [name({ ownerId: ME, price: null }), "Coffee is yours now."],
      // The re-read still shows the price the user saw (a lagging node): the typed refusal's words.
      [name(), "The price changed. Check the new price before you buy."],
    ] as const) {
      const { trade, done, authorize } = setup({ marketplacePurchase: refused, marketplaceNameState: vi.fn(async () => now) });
      const r = trade.buy(name());
      await authorize();
      const landed = now.ownerId === ME;
      expect(await r).toEqual({ kind: "buy", ok: landed, text });
      expect(done).toEqual([landed ? now : null]);
    }
  });

  it("IOS-084 tradeError words the refusals a write can meet", () => {
    expect(tradeError(appError("platform.unavailable"))).toBe("Dash Platform didn't answer. Try again in a moment.");
    expect(tradeError(appError("platform.timeout"))).toBe("This may have gone through. Check the username again before trying again.");
    expect(tradeError(appError("platform.cancelled"))).toBe("The approval ended before this finished. Try again.");
    expect(tradeError(appError("platform.price_changed"))).toBe("The price changed. Check the new price before you buy.");
    expect(tradeError(appError("platform.not_for_sale"))).toBe("This username is not for sale.");
    expect(tradeError(appError("platform.broadcast_unknown"))).toBe("This may have gone through. Check the username again before trying again.");
    expect(tradeError(appError("vault.locked"))).toBe("Unlock the wallet and try again.");
    expect(tradeError(appError("invalid_argument"))).toBe("Platform refused this. Check the username and try again.");
    expect(tradeError(new Error("boom"))).toBe("Something went wrong.");
  });
});
