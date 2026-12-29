// The fixture marketplace (marketplace.ts) through the generated commands: browse order and pages,
// and each write's refusals before it spends the identity's credits and the grant.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import { IDENTITY } from "./dashpay";
import { WORK_IDENTITY } from "./identities";
import { installFixture } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W } from "./scenarios";

const PASS = { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE } as const;
const ME = IDENTITY.alice;
const DASH = 100_000_000_000n;
const FEE = 300_000_000n;

const grant = async (maxCredits: bigint) => (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: String(maxCredits) }, W, PASS)).id;
const balance = async () => (await cmd.identities(W)).find((i) => i.identity === ME)!.balance;
const codeOf = (p: Promise<unknown>) => p.then(() => "ok", (e: { code: string }) => e.code);

beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  installFixture({ scenario: "dashpay-registered" });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("fixture marketplace", () => {
  it("browses in normalized order, by prefix and by page", async () => {
    const all = await cmd.searchMarketplaceNames(W, "", 100, null);
    const labels = all.map((n) => n.normalizedLabel);
    expect(labels).toHaveLength(27);
    expect(labels).toEqual([...labels].sort((a, b) => a.localeCompare(b)));
    expect(new Set(all.map((n) => n.documentId)).size).toBe(all.length);
    // Junk names nobody listed lead the label order; ten names have a price.
    expect(labels.slice(0, 2)).toEqual(["000", "0000"]);
    expect(all.filter((n) => n.price !== null).map((n) => n.label).sort()).toEqual(["alice-art", "averylongusernamewithoutanyplacetobreakit0123456789abcdefghijkm", "bob-shop", "coffee", "dash-dev", "moon", "pizza", "satoshi", "vault", "whale"]);
    expect((await cmd.searchMarketplaceNames(W, "AL", 25, null)).map((n) => n.label)).toEqual(["alice", "alice-art"]);
    const page = await cmd.searchMarketplaceNames(W, "", 2, all[1].documentId);
    expect(page.map((n) => n.label)).toEqual([all[2].label, all[3].label]);
    expect((await cmd.marketplaceNameHistory(W, "coffee")).map((e) => e.kind)).toEqual(["priceSet", "purchased", "registered"]);
    // A DashPay user's own name, never listed: its owner, as the transfer sheet checks.
    expect(await cmd.marketplaceNameState(W, "marta")).toMatchObject({ ownerId: IDENTITY.marta, price: null });
    expect(await cmd.marketplaceNameState(W, "nobody")).toBeNull();
  });

  it("sizes the grant as the engine does: the price plus one document's reserve", async () => {
    expect(await cmd.grantRequest(W, ME, { kind: "marketplacePurchase", price: String(DASH / 2n) })).toEqual({ maxDuffs: 0, maxCredits: String(DASH / 2n + FEE) });
    expect(await cmd.grantRequest(W, ME, { kind: "marketplaceWrite" })).toEqual({ maxDuffs: 0, maxCredits: String(FEE) });
  });

  it("buys a listed name at its price, charging price and fee", async () => {
    const before = BigInt((await balance())!);
    const bought = await cmd.marketplacePurchase(W, ME, "bob-shop", String(DASH / 2n), await grant(DASH / 2n + FEE));
    expect(bought).toMatchObject({ ownerId: ME, price: null });
    expect(BigInt((await balance())!)).toBe(before - DASH / 2n - FEE);
    expect((await cmd.marketplaceNameHistory(W, "bob-shop"))[0]).toMatchObject({ kind: "purchased", seller: IDENTITY.bob, buyer: ME });
  });

  it("refuses a purchase at a moved price, of an own name, with too few credits, or over the grant", async () => {
    expect(await codeOf(cmd.marketplacePurchase(W, ME, "bob-shop", String(DASH), await grant(DASH + FEE)))).toBe("platform.price_changed");
    expect(await codeOf(cmd.marketplacePurchase(W, ME, "alice-art", String(DASH), await grant(DASH + FEE)))).toBe("invalid_argument");
    expect(await codeOf(cmd.marketplacePurchase(W, ME, "coffee", String(2n * DASH), await grant(2n * DASH + FEE)))).toBe("platform.insufficient_credits");
    expect(await codeOf(cmd.marketplacePurchase(W, ME, "bob-shop", String(DASH / 2n), await grant(FEE)))).toBe("platform.grant_exceeded");
    expect((await cmd.marketplaceNameState(W, "bob-shop"))?.ownerId).toBe(IDENTITY.bob);
  });

  it("lists, reprices, delists and transfers only the identity's own names", async () => {
    expect((await cmd.marketplaceSetPrice(W, ME, "alice", String(3n * DASH), await grant(FEE))).price).toBe(String(3n * DASH));
    expect((await cmd.marketplaceDelist(W, ME, "alice", await grant(FEE))).price).toBeNull();
    expect(await codeOf(cmd.marketplaceSetPrice(W, ME, "coffee", String(DASH), await grant(FEE)))).toBe("invalid_argument");
    expect(await codeOf(cmd.marketplaceSetPrice(W, ME, "alice", "0", await grant(FEE)))).toBe("invalid_argument");
    expect(await codeOf(cmd.marketplaceDelist(W, ME, "alice", await grant(FEE)))).toBe("platform.not_for_sale");
    expect(await codeOf(cmd.marketplaceTransfer(W, ME, "alice-art", "not-an-id", await grant(FEE)))).toBe("invalid_argument");
    expect(await codeOf(cmd.marketplaceTransfer(W, ME, "alice-art", ME, await grant(FEE)))).toBe("invalid_argument");
    const given = await cmd.marketplaceTransfer(W, ME, "alice-art", IDENTITY.bob, await grant(FEE));
    expect(given).toMatchObject({ ownerId: IDENTITY.bob, price: null });
    expect((await cmd.marketplaceNameHistory(W, "alice-art"))[0]).toMatchObject({ kind: "transferred", from: ME, to: IDENTITY.bob });
  });

  it("lists and transfers only under a grant a passphrase was given for; buys and delists without one", async () => {
    installFixture({ scenario: "dashpay-registered" }).world.paymentAuth = false;
    const quick = async (credits: bigint) => (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: String(credits) }, W, { kind: "unencrypted" })).id;
    expect(await codeOf(cmd.marketplaceTransfer(W, ME, "alice-art", IDENTITY.bob, await quick(FEE)))).toBe("platform.needs_grant");
    expect(await codeOf(cmd.marketplaceSetPrice(W, ME, "alice", String(DASH), await quick(FEE)))).toBe("platform.needs_grant");
    expect((await cmd.marketplaceNameState(W, "alice-art"))?.ownerId).toBe(ME);
    expect((await cmd.marketplaceDelist(W, ME, "alice-art", await quick(FEE))).price).toBeNull();
    expect(await cmd.marketplacePurchase(W, ME, "moon", String(DASH / 4n), await quick(DASH / 4n + FEE))).toMatchObject({ ownerId: ME });
    expect(await cmd.marketplaceTransfer(W, ME, "alice-art", IDENTITY.bob, await grant(FEE))).toMatchObject({ ownerId: IDENTITY.bob });
  });

  it("a transfer takes the name off the sender's own list, and with it a main name; a recipient of the wallet's gains it", async () => {
    installFixture({ scenario: "dashpay-identities" });
    const of = async (identity: string) => {
      const { names, mainName } = (await cmd.identities(W)).find((i) => i.identity === identity)!;
      return { names, mainName };
    };
    expect(await of(WORK_IDENTITY)).toEqual({ names: ["alicework", "aliceatwork"], mainName: "alicework" });
    // A refused transfer leaves the names as they were.
    expect(await codeOf(cmd.marketplaceTransfer(W, WORK_IDENTITY, "alicework", ME, await grant(FEE - 1n)))).toBe("platform.grant_exceeded");
    expect(await codeOf(cmd.marketplaceTransfer(W, ME, "alicework", IDENTITY.bob, await grant(FEE)))).toBe("invalid_argument");
    expect(await of(WORK_IDENTITY)).toEqual({ names: ["alicework", "aliceatwork"], mainName: "alicework" });

    expect(await cmd.marketplaceTransfer(W, WORK_IDENTITY, "alicework", ME, await grant(FEE))).toMatchObject({ label: "alicework", ownerId: ME });
    expect(await of(WORK_IDENTITY)).toEqual({ names: ["aliceatwork"], mainName: "aliceatwork" });
    expect(await of(ME)).toEqual({ names: ["alice", "alicework"], mainName: "alice" });

    await cmd.marketplaceTransfer(W, WORK_IDENTITY, "aliceatwork", IDENTITY.bob, await grant(FEE));
    expect(await of(WORK_IDENTITY)).toEqual({ names: [], mainName: null });
    expect((await cmd.marketplaceNameState(W, "aliceatwork"))?.ownerId).toBe(IDENTITY.bob);
  });
});
