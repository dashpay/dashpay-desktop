import { describe, expect, it } from "vitest";
import type { DexAsset, DexOrder } from "../api/generated/types";
import { LINK_TOKENS } from "./address";
import { dexOrderRowTitle, dexOrdersByTxid, dexOrderSides, normalizeDexTxid, resolveCatalogAsset } from "./link";

const ORDER: DexOrder = {
  id: "ord-1",
  direction: "buy",
  provider: "near",
  assetId: "USDC.ARB",
  symbol: "USDC",
  chain: "ARB",
  fromAmount: "25",
  expectedToAmount: "0.81451535",
  actualToAmount: "0.81451535",
  toAddress: "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T",
  refundAddress: "0xabc",
  depositAddress: "0xdep",
  depositMemo: null,
  dashTxid: "AA11BB22",
  outboundTxHash: null,
  explorerUrl: null,
  refundReason: null,
  status: "completed",
  createdAt: 1000,
  expiresAt: 2800,
  updatedAt: 1020,
};

describe("dex history linking", () => {
  it("normalizes txids and indexes both Buy dashTxid and Buy outboundTxHash", () => {
    expect(normalizeDexTxid(" 0xAA11 ")).toBe("aa11");
    const buyNearOnly: DexOrder = { ...ORDER, id: "ord-2", dashTxid: null, outboundTxHash: "0xCC33DD44" };
    const sellOrder: DexOrder = { ...ORDER, id: "ord-3", direction: "sell", symbol: "BTC", chain: "BTC", fromAmount: "1.5", expectedToAmount: "0.0005", actualToAmount: "0.00051", dashTxid: "ee55ff66", outboundTxHash: "btc-hash" };
    const map = dexOrdersByTxid([ORDER, buyNearOnly, sellOrder]);
    expect(map.get("aa11bb22")?.id).toBe("ord-1");
    expect(map.get("cc33dd44")?.id).toBe("ord-2");
    expect(map.get("ee55ff66")?.id).toBe("ord-3");
    // Sell outboundTxHash is on the external chain, never a Dash txid.
    expect(map.get("btc-hash")).toBeUndefined();
  });

  it("formats Swap row titles and summaries for Buy and Sell orders", () => {
    expect(dexOrderRowTitle(ORDER)).toBe("Swapped 25 USDC → DASH");
    expect(dexOrderSides(ORDER)).toEqual(["25 USDC", "0.81451535 DASH"]);
    const sell: DexOrder = { ...ORDER, direction: "sell", symbol: "BTC", fromAmount: "1.5", actualToAmount: "0.00051" };
    expect(dexOrderRowTitle(sell)).toBe("Swapped DASH → 0.00051 BTC");
    expect(dexOrderRowTitle({ ...sell, status: "swapping" })).toBe("Swapping DASH → 0.00051 BTC");
    expect(dexOrderRowTitle({ ...sell, status: "refunded" })).toBe("Swap DASH → 0.00051 BTC");
    expect(dexOrderRowTitle({ ...sell, status: "awaitingDeposit" }), "not known to be sent").toBe("Swap DASH → 0.00051 BTC");
    expect(dexOrderSides(sell)).toEqual(["1.5 DASH", "0.00051 BTC"]);
  });

  it("resolves catalog assets by exact id, rejects conflicting contracts, and falls back only on unique contract-less matches", () => {
    const base: DexAsset = {
      id: "ARB.USDC",
      symbol: "USDC",
      name: "USDC on Arbitrum",
      chain: "ARB",
      chainName: "Arbitrum",
      decimals: 6,
      priceUsd: 1,
      nearAssetId: "nep141:arb-usdc",
      mayaAssetId: null,
      supportsBuy: true,
      supportsSell: true,
      halted: false,
      exampleAddress: null,
    };
    const bridged: DexAsset = { ...base, id: "ARB.USDC-0XFF970A61A04B1CA14834A43F5DE4533EBDDB5CC8" };
    // Never substitute a different smart-contract token when target specifies a contract suffix.
    expect(
      resolveCatalogAsset([bridged], "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831", { chain: "ARB", symbol: "USDC" }),
    ).toBeNull();
    // Exact contract match works.
    expect(
      resolveCatalogAsset([bridged], "ARB.USDC-0XFF970A61A04B1CA14834A43F5DE4533EBDDB5CC8", { chain: "ARB", symbol: "USDC" })?.id,
    ).toBe(bridged.id);
    // Never fall back to a contract-less entry when the target specifies a smart-contract suffix.
    expect(
      resolveCatalogAsset([base], "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831", { chain: "ARB", symbol: "USDC" }),
    ).toBeNull();
    // Unique contract-less catalog entry resolves only when the target itself has no contract suffix.
    expect(
      resolveCatalogAsset([base], "ARB.USDC_ALIAS", { chain: "ARB", symbol: "USDC" })?.id,
    ).toBe("ARB.USDC");
    // Ambiguous matches return null.
    expect(resolveCatalogAsset([base, bridged], "ARB.USDC", { chain: "ARB", symbol: "USDC" })?.id).toBe("ARB.USDC");
    expect(resolveCatalogAsset([bridged, { ...bridged, id: "ARB.USDC-0XOTHER" }], "ARB.UNKNOWN", { chain: "ARB", symbol: "USDC" })).toBeNull();
  });

  it("does not resolve a Unicode lookalike id, symbol, or chain to the canonical asset", () => {
    const longS = "\u017f";
    const dotlessI = "\u0131";
    const sol: DexAsset = {
      id: "SOL.SOL",
      symbol: "SOL",
      name: "Solana",
      chain: "SOL",
      chainName: "Solana",
      decimals: 9,
      priceUsd: 1,
      nearAssetId: "nep141:sol.omft.near",
      mayaAssetId: null,
      supportsBuy: true,
      supportsSell: true,
      halted: false,
      exampleAddress: null,
    };
    const mint = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
    const usdc: DexAsset = { ...sol, id: `SOL.USDC-${mint}`, symbol: "USDC", chain: "SOL" };
    const xdai: DexAsset = { ...sol, id: "GNO.XDAI", symbol: "XDAI", chain: "GNO", chainName: "Gnosis" };

    expect(resolveCatalogAsset([sol], `SOL.${longS}OL`)).toBeNull();
    expect(resolveCatalogAsset([sol], `SOL.${longS}OL`, { chain: "SOL", symbol: `${longS}OL` })).toBeNull();
    expect(resolveCatalogAsset([usdc], `${longS}OL.USDC-${mint}`)).toBeNull();
    expect(resolveCatalogAsset([usdc], "SOL.USDC", { chain: `${longS}OL`, symbol: "USDC" })).toBeNull();
    expect(resolveCatalogAsset([xdai], `GNO.XDA${dotlessI}`, { chain: "GNO", symbol: `XDA${dotlessI}` })).toBeNull();
    expect(resolveCatalogAsset([sol], "sol.sol")?.id).toBe("SOL.SOL");
    expect(resolveCatalogAsset([usdc], `sol.usdc-${mint}`)?.id).toBe(usdc.id);
  });
});

describe("a token named by a link", () => {
  const own = (chain: string, symbol: string) => ({ id: `${chain}.${symbol}`, chain, symbol }) as DexAsset;

  it("is itself in the catalog or nothing: never its chain's own coin or a namesake", () => {
    for (const token of LINK_TOKENS) {
      const others = [own("TON", "GRAM"), own("TON", "TON"), own("SUI", "SUI"), own("TRON", "TRX"), own(token.chain, token.symbol), { ...own(token.chain, token.symbol), id: `${token.assetId}x` }];
      expect(resolveCatalogAsset([], token.assetId, token), token.assetId).toBeNull();
      expect(resolveCatalogAsset(others, token.assetId, token), token.assetId).toBeNull();
      const listed = { ...own(token.chain, token.symbol), id: token.assetId };
      expect(resolveCatalogAsset([...others, listed], token.assetId, token)).toBe(listed);
    }
  });
});
