import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { resolveAssetBadge, resolveChainBadge } from "./AssetIcon";

describe("dex AssetIcon lookup", () => {
  it("resolves official vector icons for top assets and wrapped aliases", () => {
    for (const sym of ["BTC", "WBTC", "ETH", "WETH", "SOL", "USDC", "USDC.e", "USDT", "DAI", "DASH", "LTC", "DOGE", "BCH", "ZEC", "XRP", "ADA", "NEAR", "RUNE", "CACAO", "ARB", "OP", "POL", "MATIC", "AVAX", "BNB", "TRX", "TON", "SUI"]) {
      expect(resolveAssetBadge(sym), sym).not.toBeNull();
    }
  });

  it("resolves official vector badges for supported networks", () => {
    for (const chain of ["BTC", "ETH", "SOL", "ARB", "BASE", "OP", "POL", "AVAX", "BSC", "TRON", "TON", "SUI", "NEAR", "LTC", "DOGE", "BCH", "ZEC", "XRP", "ADA", "THOR", "MAYA", "GNO", "STRK", "BERA", "MONAD", "KUJI", "XLM", "XLAYER", "DASH"]) {
      expect(resolveChainBadge(chain), chain).not.toBeNull();
    }
  });

  it("returns null gracefully for exotic long-tail tokens so deterministic fallback renders", () => {
    expect(resolveAssetBadge("GTUSDCP")).toBeNull();
    expect(resolveAssetBadge("LAUSDC")).toBeNull();
  });

  it("uses the official Dash mark in the bundled icon", () => {
    const svg = readFileSync(new URL("./icons/dash.svg", import.meta.url), "utf8");
    expect(svg).toContain("m 15.9667,0.01374038");
    expect(svg).toContain("m 6.7789,17.66794");
    expect(svg).not.toContain("M12.6 9.5h7.6");
  });
});
