import { describe, expect, it } from "vitest";
import type { DexAsset } from "../api/generated/types";
import { LINK_TOKENS } from "./address";
import { amountAfterAssetChange, assetContract, defaultBuyAsset, isCanonicalAsset, isPricedAsset, pickerRows, rankAssets, sameAssetId } from "./picker";

const asset = (id: string, over: Partial<DexAsset> = {}): DexAsset => {
  const [chain = "", rest = ""] = id.split(".");
  return {
    id,
    symbol: rest.split("-")[0] ?? rest,
    name: id,
    chain,
    chainName: chain,
    decimals: 6,
    priceUsd: 1,
    nearAssetId: `nep141:${id.toLowerCase()}`,
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: null,
    ...over,
  };
};

const ETH_USDC = asset("ETH.USDC-0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");
const ARB_USDC = asset("ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831");
const SOL_USDC = asset("SOL.USDC-EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
const LAUSDC = asset("ETH.LAUSDC-0x000000000000000000000000000000000000f1c1", { priceUsd: 0.97 });
const FAKE_USDC = asset("BASE.USDC-0x000000000000000000000000000000000000f1c2");
const GTUSDCP = asset("ETH.GTUSDCP-0x000000000000000000000000000000000000f1c3", { priceUsd: 0.000001 });
const UNPRICED = asset("ETH.NOPRICE-0x000000000000000000000000000000000000f1c4", { priceUsd: 0 });
const BTC = asset("BTC.BTC", { priceUsd: 95_000, chainName: "Bitcoin", name: "Bitcoin" });

describe("canonical assets", () => {
  it("are the known token contracts, whatever the id's case", () => {
    expect(isCanonicalAsset(ETH_USDC)).toBe(true);
    expect(isCanonicalAsset(ARB_USDC)).toBe(true);
    expect(isCanonicalAsset(SOL_USDC)).toBe(true);
    for (const token of LINK_TOKENS) expect(isCanonicalAsset(asset(token.assetId)), token.assetId).toBe(true);
  });

  it("are a chain's own coin", () => {
    for (const id of ["BTC.BTC", "ETH.ETH", "SOL.SOL", "ARB.ETH", "BASE.ETH", "BSC.BNB", "TRON.TRX", "TON.GRAM", "STELLAR.XLM", "THOR.RUNE", "MAYA.CACAO"]) {
      expect(isCanonicalAsset(asset(id)), id).toBe(true);
    }
  });

  it("exclude a lookalike symbol, a known symbol on an unknown contract, and a non-native coin without a contract", () => {
    expect(isCanonicalAsset(LAUSDC)).toBe(false);
    expect(isCanonicalAsset(FAKE_USDC)).toBe(false);
    expect(isCanonicalAsset(GTUSDCP)).toBe(false);
    expect(isCanonicalAsset(asset("ARB.ARB"))).toBe(false);
    expect(isCanonicalAsset(asset("ETH.USDC"))).toBe(false);
    expect(isCanonicalAsset(asset("ETH.ETH", { symbol: "USDC" }))).toBe(false);
  });

  it("match an EVM contract in any case and a Solana mint exactly", () => {
    expect(isCanonicalAsset(asset("ARB.USDC-0xaf88d065e77c8cc2239327c5edb3a432268e5831"))).toBe(true);
    expect(isCanonicalAsset(asset("SOL.USDC-EPJFWDD5AUFQSSQEM2QN1XZYBAPC8G4WEGGKZWYTDT1V"))).toBe(false);
    expect(isCanonicalAsset(asset("SOL.USDC-epjfwdd5aufqssqem2qn1xzybapc8g4weggkzwytdt1v"))).toBe(false);
  });

  it("does not let a symbol that spells a canonical id count as verified", () => {
    const contract = ETH_USDC.id.split("-")[1]!;
    const forged = asset(ETH_USDC.id, { symbol: `USDC-${contract}` });
    expect(forged.id).toBe(ETH_USDC.id);
    expect(isCanonicalAsset(forged)).toBe(false);
    expect(isCanonicalAsset(ETH_USDC)).toBe(true);
    expect(rankAssets([forged, ETH_USDC]).map((a) => a.symbol)).toEqual(["USDC", forged.symbol]);
  });

  it("does not verify a symbol or chain that only matches after Unicode case folding", () => {
    const longS = "\u017f";
    const dotlessI = "\u0131";
    const contract = ETH_USDC.id.split("-")[1]!;
    const foldedUsdc = asset(`ETH.U${longS}DC-${contract}`);
    const foldedSol = asset(`SOL.${longS}OL`);
    const foldedXdai = asset(`GNO.XDA${dotlessI}`);
    const mint = SOL_USDC.id.split("-")[1]!;
    const foldedChain = asset(`${longS}OL.USDC-${mint}`);

    expect(isCanonicalAsset(foldedUsdc)).toBe(false);
    expect(isCanonicalAsset(foldedSol)).toBe(false);
    expect(isCanonicalAsset(foldedXdai)).toBe(false);
    expect(isCanonicalAsset(foldedChain)).toBe(false);
    expect(isCanonicalAsset(ETH_USDC)).toBe(true);
    expect(isCanonicalAsset(asset("SOL.SOL"))).toBe(true);
    expect(isCanonicalAsset(asset("GNO.XDAI"))).toBe(true);
    expect(isCanonicalAsset(SOL_USDC)).toBe(true);

    expect(sameAssetId(foldedUsdc.id, ETH_USDC.id)).toBe(false);
    expect(sameAssetId(foldedSol.id, "SOL.SOL")).toBe(false);
    expect(sameAssetId(foldedXdai.id, "GNO.XDAI")).toBe(false);
    expect(sameAssetId(foldedChain.id, SOL_USDC.id)).toBe(false);
    expect(sameAssetId(ETH_USDC.id, ETH_USDC.id.toLowerCase())).toBe(true);
  });

  it("treats USDT on TRON and BSC, and the own coins of newer chains as canonical", () => {
    expect(isCanonicalAsset(asset("TRON.USDT-TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"))).toBe(true);
    expect(isCanonicalAsset(asset("BSC.USDT-0x55d398326f99059ff775485246999027b3197955"))).toBe(true);
    expect(isCanonicalAsset(asset("BSC.USDT-0x55D398326F99059FF775485246999027B3197955"))).toBe(true);
    expect(isCanonicalAsset(asset("XLAYER.OKB"))).toBe(true);
    expect(isCanonicalAsset(asset("MONAD.MON"))).toBe(true);
    for (const own of ["SCROLL.ETH", "HOOD.ETH", "PLASMA.XPL"]) expect(isCanonicalAsset(asset(own)), own).toBe(true);
    expect(isCanonicalAsset(asset("TRON.USDT-TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6u"))).toBe(false);
    expect(isCanonicalAsset(asset("TRON.USDT"))).toBe(false);
    expect(isCanonicalAsset(asset("XLAYER.XLAYER"))).toBe(false);
    expect(isCanonicalAsset(asset("MONAD.MONAD"))).toBe(false);
  });

  it("read the contract from the id", () => {
    expect(assetContract(ETH_USDC.id)).toBe("0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");
    expect(assetContract("BTC.BTC")).toBeNull();
    expect(assetContract("ETH.USDC.E-0xabc")).toBe("0xabc");
  });
});

describe("the token picker", () => {
  const catalog = [GTUSDCP, LAUSDC, ETH_USDC, UNPRICED, FAKE_USDC, BTC, ARB_USDC];

  it("hides zero-priced and unpriced assets until Show all, and counts them", () => {
    expect(isPricedAsset(GTUSDCP)).toBe(false);
    expect(isPricedAsset(UNPRICED)).toBe(false);
    expect(isPricedAsset(asset("ETH.NAN-0x1", { priceUsd: Number.NaN }))).toBe(false);
    const shown = pickerRows(catalog, { search: "", showAll: false, selectedId: "BTC.BTC" });
    expect(shown.rows.map((a) => a.id)).not.toContain(GTUSDCP.id);
    expect(shown.rows.map((a) => a.id)).not.toContain(UNPRICED.id);
    expect(shown.hidden).toBe(2);
    const all = pickerRows(catalog, { search: "", showAll: true, selectedId: "BTC.BTC" });
    expect(all.rows).toHaveLength(catalog.length);
    expect(all.hidden).toBe(0);
  });

  it("lists canonical assets first and keeps the catalog's order within each group", () => {
    expect(rankAssets(catalog).map((a) => a.id)).toEqual([ETH_USDC.id, BTC.id, ARB_USDC.id, GTUSDCP.id, LAUSDC.id, UNPRICED.id, FAKE_USDC.id]);
  });

  it("searches 'usdc' to the canonical USDCs, then the priced lookalikes, with the junk hidden", () => {
    const { rows, hidden } = pickerRows(catalog, { search: " Usdc ", showAll: false, selectedId: "BTC.BTC" });
    expect(rows.map((a) => a.id)).toEqual([ETH_USDC.id, ARB_USDC.id, LAUSDC.id, FAKE_USDC.id]);
    expect(rows.map(isCanonicalAsset)).toEqual([true, true, false, false]);
    expect(hidden).toBe(1);
  });

  it("finds an asset by its contract", () => {
    expect(pickerRows(catalog, { search: "f1c2", showAll: false, selectedId: "" }).rows).toEqual([FAKE_USDC]);
  });

  it("always lists the selected asset, even unpriced", () => {
    const { rows, hidden } = pickerRows(catalog, { search: "", showAll: false, selectedId: UNPRICED.id.toLowerCase() });
    expect(rows).toContain(UNPRICED);
    expect(hidden).toBe(1);
  });

  it("starts Buy on the first priced canonical asset that can buy", () => {
    expect(defaultBuyAsset([GTUSDCP, LAUSDC, asset("BTC.BTC", { supportsBuy: false }), ARB_USDC])).toBe(ARB_USDC);
    const unpricedBtc = asset("BTC.BTC", { priceUsd: 0 });
    expect(defaultBuyAsset([unpricedBtc, ARB_USDC])).toBe(ARB_USDC);
    expect(defaultBuyAsset([GTUSDCP, LAUSDC, unpricedBtc])).toBe(unpricedBtc);
    expect(defaultBuyAsset([GTUSDCP, LAUSDC])).toBeNull();
    expect(defaultBuyAsset([asset("BTC.BTC", { supportsBuy: false })])).toBeNull();
  });
});

describe("a token change", () => {
  it("clears Buy's amount, which was in the old token", () => {
    expect(amountAfterAssetChange("buy", ETH_USDC.id, BTC.id, "100")).toBe("");
  });

  it("keeps Sell's DASH amount for a new quote", () => {
    expect(amountAfterAssetChange("sell", ETH_USDC.id, BTC.id, "1.5")).toBe("1.5");
  });

  it("keeps the amount when the same token is picked again", () => {
    expect(amountAfterAssetChange("buy", ARB_USDC.id, ARB_USDC.id.toLowerCase(), "100")).toBe("100");
  });
});
