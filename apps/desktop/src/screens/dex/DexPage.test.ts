// Swap step 1 asks for the token first, then the amount named by that token, then shows the estimate.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DexAsset, WalletSummary } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { IpcBackend } from "../../api/tauri";
import { sellMaxError } from "../../dex/max";
import { installFixture } from "../../fixture";
import { FIXTURE_WALLET_ID as walletId } from "../../fixture/scenarios";
import { t } from "../../i18n";
import { AssetList, BuyFlow, dryDexAddress, addressRefusal, SellFlow, sellSpec } from "./DexPage";

vi.mock("react", async (original) => {
  const react = await original<typeof import("react")>();
  const useSyncExternalStore: typeof react.useSyncExternalStore = (subscribe, get, server) => react.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...react, default: { ...react, useSyncExternalStore }, useSyncExternalStore };
});

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const noop = () => {};

it("a swap's payment names its memo, which costs a fee, and one without a memo names none", () => {
  vi.stubGlobal("window", globalThis);
  const deposit = { depositAddress: "XmaVault", amountDuffs: 50_000_000 };
  expect(sellSpec({ ...deposit, memo: "=:BTC.BTC:bc1qdest" })).toMatchObject({ recipient: { address: "XmaVault", amount: 50_000_000 }, memo: "=:BTC.BTC:bc1qdest" });
  expect(sellSpec({ ...deposit, memo: null })).not.toHaveProperty("memo");
});

it("keeps a provider-refused address out of the amount estimate", () => {
  vi.stubGlobal("window", globalThis);
  const address = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa";
  expect(dryDexAddress(address, null, address)).toBeNull();
  expect(dryDexAddress(address, null, "different-address")).toBe(address);
  expect(dryDexAddress(address, t("dex.address.typo", { chain: "Bitcoin" }), null)).toBeNull();
});

it("recognizes the engine's address typo refusal", () => {
  vi.stubGlobal("window", globalThis);
  const error = { code: "invalid_argument", message: "That Bitcoin address has a typo. Check it and try again.", data: null };
  const destination = { ...error, data: { kind: "dexAddressRefused", role: "destination", permanent: true } };
  expect(addressRefusal(destination, "destination", "btc")).toMatchObject({ address: "btc", permanent: true });
  expect(addressRefusal(destination, "refund", "btc")).toBeNull();
  expect(addressRefusal(error, "destination", "btc")).toBeNull();
  expect(sellMaxError(destination, String)).toBe(error.message);
  const refund = { ...error, data: { kind: "dexAddressRefused", role: "refund", permanent: false } };
  expect(addressRefusal(refund, "refund", "btc")).toMatchObject({ address: "btc", permanent: false });
  expect(addressRefusal({ ...error, message: "No liquidity available" }, "destination", "btc")).toBeNull();
});

async function setup() {
  vi.stubGlobal("window", globalThis);
  const { world } = installFixture({ scenario: "funded", network: "mainnet" });
  const backend = new IpcBackend("fixture");
  const client = new QueryClient();
  const { assets } = await backend.dexAssets(walletId);
  const balance = await backend.balance(walletId);
  client.setQueryData(keys.balance(walletId), balance);
  const render = (flow: ReactElement) =>
    renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, flow)));
  return { world, assets, render };
}

const usdc = (assets: DexAsset[]) => assets.find((a) => a.id.startsWith("ARB.USDC-"))!;

/** Where each marker first appears in `html`; all must be present. */
function positions(html: string, markers: string[]): number[] {
  const at = markers.map((m) => html.indexOf(m));
  at.forEach((p, i) => expect(p, markers[i]).toBeGreaterThan(-1));
  return at;
}

describe("Swap step 1", () => {
  it("Buy: token picker, then the amount named by the chosen token, then the estimate and route", async () => {
    const { assets, render } = await setup();
    const asset = usdc(assets);
    const html = render(
      createElement(BuyFlow, {
        walletId,
        amountMask: null,
        assets,
        catalogPending: false,
        onRetryCatalog: noop,
        step: "amount",
        setStep: noop,
        assetId: asset.id,
        setAssetId: noop,
        amountText: "",
        setAmountText: noop,
        refundAddress: "",
        setRefundAddress: noop,
        activeOrder: null,
        onOrderCreated: noop,
        onRefreshOrder: async () => {},
        refreshOk: 0,
        onBackToPortal: noop,
      }),
    );
    const [picker, coin, amount, estimate, next] = positions(html, [
      'data-testid="dex-buy-step1"',
      'data-testid="dex-selected-asset"',
      t("dex.buy.youPay", { symbol: "USDC" }),
      'data-testid="dex-buy-quote-slot"',
      'data-testid="dex-buy-next-refund"',
    ]);
    expect(picker).toBeLessThan(coin);
    expect(coin).toBeLessThan(amount);
    expect(amount).toBeLessThan(estimate);
    expect(estimate).toBeLessThan(next);
    expect(html).not.toContain(t("pay.form.max"));
  });

  it("Sell: token picker, then the DASH amount named for the chosen token with Max, then the estimate and route", async () => {
    const { world, assets, render } = await setup();
    const asset = usdc(assets);
    const html = render(
      createElement(SellFlow, {
        wallet: { walletId, watchOnly: false } as WalletSummary,
        network: world.launch.network,
        assets,
        catalogPending: false,
        nearError: null,
        onRetryCatalog: noop,
        step: "amount",
        setStep: noop,
        assetId: asset.id,
        setAssetId: noop,
        amountText: "",
        setAmountText: noop,
        destAddress: "",
        setDestAddress: noop,
        prefillBanner: null,
        onBackToPortal: noop,
        onLeave: noop,
      }),
    );
    const [picker, coin, amount, max, estimate, next] = positions(html, [
      'data-testid="dex-sell-step1"',
      'data-testid="dex-selected-asset"',
      'data-testid="dex-sell-unit-asset"',
      `>${t("pay.form.max")}<`,
      'data-testid="dex-sell-quote-slot"',
      'data-testid="dex-sell-next-dest"',
    ]);
    expect(picker).toBeLessThan(coin);
    expect(coin).toBeLessThan(amount);
    expect(amount).toBeLessThan(max);
    expect(max).toBeLessThan(estimate);
    expect(estimate).toBeLessThan(next);
  });

  it("Sell: an asset without an example address reaches the destination step without a dry quote", async () => {
    const { world, assets, render } = await setup();
    const stellar = {
      id: "STELLAR.USDC", symbol: "USDC", name: "USDC", chain: "STELLAR", chainName: "Stellar", decimals: 7,
      priceUsd: 1, nearAssetId: "nep141:stellar-usdc.near", mayaAssetId: null, supportsBuy: false, supportsSell: true,
      halted: false, exampleAddress: null,
    } satisfies DexAsset;
    const html = render(createElement(SellFlow, {
      wallet: { walletId, watchOnly: false } as WalletSummary,
      network: world.launch.network, assets: [...assets, stellar], catalogPending: false, nearError: null,
      onRetryCatalog: noop, step: "amount", setStep: noop, assetId: stellar.id, setAssetId: noop,
      amountText: "1.5", setAmountText: noop, destAddress: "", setDestAddress: noop, prefillBanner: null,
      onBackToPortal: noop, onLeave: noop,
    }));
    expect(html).toContain('data-testid="dex-sell-quote-slot"');
    expect(html).toContain(t("errors.swap.destinationNeeded"));
    expect(html).not.toContain('data-testid="dex-sell-dry-quote"');
  });

  it.each([
    ["a halted coin", "BTC.BTC", (a: DexAsset) => ({ ...a, halted: true }), () => `>${t("dex.route.halted")}<`],
    ["a coin no fixed amount can be asked of", "MAYA.CACAO", (a: DexAsset) => a, () => t("dex.sell.inputOnly")],
  ] as const)("Sell's first step says so for %s", async (_, assetId, change, said) => {
    const { world, assets, render } = await setup();
    const html = render(
      createElement(SellFlow, {
        wallet: { walletId, watchOnly: false } as WalletSummary,
        network: world.launch.network,
        assets: assets.map((a) => (a.id === assetId ? change(a) : a)),
        catalogPending: false,
        nearError: null,
        onRetryCatalog: noop,
        step: "amount",
        setStep: noop,
        assetId,
        setAssetId: noop,
        amountText: "",
        setAmountText: noop,
        destAddress: "",
        setDestAddress: noop,
        prefillBanner: null,
        onBackToPortal: noop,
        onLeave: noop,
      }),
    );
    expect(html).toContain(said());
  });

  it("lists Sell assets without a route badge and still identifies halted markets", async () => {
    const { assets, render } = await setup();
    const html = render(
      createElement(AssetList, {
        label: t("dex.sell.selectAsset"),
        assets: assets.map((a) => a.id === "BTC.BTC" ? { ...a, halted: true } : a),
        selectedId: usdc(assets).id,
        onPick: noop,
      }),
    );
    expect(html).toContain(`>${t("dex.route.halted")}<`);
    const marketDetails = [...html.matchAll(/class="dex-asset-right">(.*?)<\/button>/g)];
    expect(marketDetails.length).toBeGreaterThan(0);
    for (const [, details] of marketDetails) expect(details).not.toMatch(/>(NEAR|Maya)</);
  });

  it("marks only the non-canonical rows Unverified and hides the unpriced one behind Show all", async () => {
    const { assets, render } = await setup();
    const html = render(
      createElement(AssetList, {
        label: t("dex.buy.selectAsset"),
        assets: assets.filter((a) => a.supportsBuy),
        selectedId: "BTC.BTC",
        onPick: noop,
        buyOnly: true,
      }),
    );
    const rows = [...html.matchAll(/data-testid="dex-asset-([^"]+)" data-canonical="(true|false)"[^>]*>(.*?)<\/button>/g)].map(([, id, canonical, body]) => ({
      id: id!,
      canonical: canonical === "true",
      tagged: body!.includes(">" + t("dex.picker.unverified") + "<"),
    }));
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) expect(row.tagged, row.id).toBe(!row.canonical);
    const firstUnverified = rows.findIndex((r) => !r.canonical);
    expect(firstUnverified).toBeGreaterThan(0);
    expect(rows.slice(firstUnverified).every((r) => !r.canonical)).toBe(true);
    expect(rows.map((r) => r.id)).toContain("ETH.LAUSDC-0x000000000000000000000000000000000000f1c1");
    expect(rows.map((r) => r.id)).not.toContain("ETH.GTUSDCP-0x000000000000000000000000000000000000f1c3");
    expect(html).toContain(t("dex.picker.showUnpriced", { count: 1 }));
  });
});
