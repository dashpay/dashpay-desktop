import { describe, expect, it } from "vitest";
import type { DexAsset, DexCatalog } from "../../api/generated/types";
import type { Fiat } from "../../fiat/rates";
import { display } from "../../format/display";
import {
  buildExternalPricing,
  duffsToAssetText,
  duffsToFiatFloorMinor,
  duffsToUnitInput,
  fiatAmountToDuffs,
  formatExternalAvailable,
  formatExternalSecondary,
  parseAssetAmount,
  parseDisplayUnitAmount,
  type ExternalPricing,
} from "./externalAmount";

const SHOWN = display({ unit: "dash", decimalDigits: 2 }, { kind: "mainnet", dirName: "mainnet" } as any);

const USDC: DexAsset = {
  id: "ARB.USDC-0XAF88",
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

const BTC: DexAsset = {
  ...USDC,
  id: "BTC.BTC",
  symbol: "BTC",
  name: "Bitcoin",
  chain: "BTC",
  chainName: "Bitcoin",
  decimals: 8,
  priceUsd: 95_000,
};

const CATALOG: DexCatalog = {
  assets: [BTC, USDC],
  dashPriceUsd: 32.5,
  mayaGlobalHalt: false,
  nearError: null,
};

const FIAT_FRESH: Fiat = {
  shown: true,
  stale: false,
  staleTitle: undefined,
  text: () => null,
  view: {
    state: { kind: "fresh" },
    rate: { currency: "USD", price: "32.50", rateAt: 1, source: "ctx" },
    settings: { currency: "USD", enabled: true },
    volatile: false,
    lastAttemptFailed: false,
    lastAttemptAt: null,
  } as any,
};

const FIAT_OFF: Fiat = {
  shown: false,
  stale: false,
  staleTitle: undefined,
  text: () => null,
  view: {
    state: { kind: "unavailable", reason: "network" },
    rate: null,
    settings: { currency: "USD", enabled: true },
    volatile: false,
    lastAttemptFailed: true,
    lastAttemptAt: 1,
  } as any,
};

describe("externalAmount", () => {
  it("builds pricing from fresh fiat and DEX catalog, falling back to catalog USD when rates are unavailable", () => {
    const p1 = buildExternalPricing({ fiat: FIAT_FRESH, catalog: CATALOG, asset: USDC, assetSymbol: "USDC", discreet: false });
    expect(p1).toEqual({
      fiatCurrency: "USD",
      fiatPrice: "32.50",
      dashPriceUsd: 32.5,
      assetPriceUsd: 1,
      assetSymbol: "USDC",
      assetDecimals: 6,
    });

    const p2 = buildExternalPricing({ fiat: FIAT_OFF, catalog: CATALOG, asset: BTC, assetSymbol: "BTC", discreet: false });
    expect(p2.fiatCurrency).toBe("USD");
    expect(p2.fiatPrice).toBe("32.5");
    expect(p2.assetPriceUsd).toBe(95_000);

    const p3 = buildExternalPricing({ fiat: FIAT_FRESH, catalog: CATALOG, asset: USDC, assetSymbol: "USDC", discreet: true });
    expect(p3.fiatPrice).toBeNull();
  });

  it("keeps the currency a field is in, with no price rather than another currency's", () => {
    const of = (held: string | null, fiat = FIAT_FRESH) => {
      const { fiatCurrency, fiatPrice } = buildExternalPricing({ fiat, catalog: CATALOG, asset: USDC, assetSymbol: "USDC", discreet: false, held });
      return [fiatCurrency, fiatPrice];
    };
    expect(of("EUR")).toEqual(["EUR", null]);
    expect(of("USD", FIAT_OFF)).toEqual(["USD", "32.5"]);
    expect(of(null)).toEqual(["USD", "32.50"]);
    const euros = { ...FIAT_OFF, view: { ...FIAT_OFF.view!, settings: { ...FIAT_OFF.view!.settings, currency: "EUR" } } } as typeof FIAT_OFF;
    expect(of(null, euros)).toEqual(["EUR", null]);
  });

  it("parses leading-decimal, 18-decimal ETH, and standard asset amounts and enforces asset decimal precision", () => {
    expect(parseAssetAmount("", 6)).toEqual({ kind: "empty" });
    expect(parseAssetAmount(".5", 6)).toEqual({ kind: "ok", value: 0.5, normalized: "0.5" });
    expect(parseAssetAmount("10.2500", 6)).toEqual({ kind: "ok", value: 10.25, normalized: "10.25" });
    expect(parseAssetAmount("0.123456789012345678", 18)).toEqual({ kind: "ok", value: 0.12345678901234568, normalized: "0.123456789012345678" });
    expect(parseAssetAmount("0.00", 6)).toEqual({ kind: "zero" });
    expect(parseAssetAmount("1.1234567", 6)).toEqual({ kind: "invalid" });
    expect(parseAssetAmount("abc", 8)).toEqual({ kind: "invalid" });
  });

  it("converts fiat to DASH duffs accurately", () => {
    expect(fiatAmountToDuffs("32.50", "32.50", "USD")).toEqual({ kind: "ok", duffs: 100_000_000 });
    expect(fiatAmountToDuffs("0", "32.50", "USD")).toEqual({ kind: "zero" });
    expect(fiatAmountToDuffs("nope", "32.50", "USD")).toEqual({ kind: "invalid" });
  });

  it("floors Max values so displayed USD or asset never exceeds spendable balance", () => {
    // 0.99999810 DASH * $32.50 = $32.49993825 -> floor must be 32.49, not 32.50
    expect(duffsToFiatFloorMinor(99_999_810, "32.50", "USD")).toBe(3249n);
    expect(duffsToAssetText(99_999_810, 32.5, 1, 6, "floor")).toBe("32.49");
    expect(duffsToAssetText(99_999_810, 32.5, 1, 6, "round", true)).toBe("32.50");
    // Tiny positive balance must never silently truncate to 0
    expect(duffsToAssetText(10_000, 32.5, 1, 6, "round")).toBe("0.0033");
  });

  it("formats Available and secondary conversion lines for DASH, USD, and destination asset", () => {
    const pricing: ExternalPricing = {
      fiatCurrency: "USD",
      fiatPrice: "32.50",
      dashPriceUsd: 32.5,
      assetPriceUsd: 1,
      assetSymbol: "USDC",
      assetDecimals: 6,
    };
    expect(formatExternalAvailable(99_999_810, "dash", SHOWN, pricing, "en-US")).toBe("0.9999 DASH");
    expect(formatExternalAvailable(99_999_810, "fiat", SHOWN, pricing, "en-US")).toBe("$32.49 (0.9999 DASH)");
    expect(formatExternalAvailable(99_999_810, "asset", SHOWN, pricing, "en-US")).toBe("≈ 32.49 USDC (0.9999 DASH)");

    expect(formatExternalSecondary(50_000_000, "dash", SHOWN, pricing, "en-US")).toBe("$16.25 · ≈ 16.25 USDC");
    expect(formatExternalSecondary(50_000_000, "fiat", SHOWN, pricing, "en-US")).toBe("≈ 0.50 DASH · ≈ 16.25 USDC");
    expect(formatExternalSecondary(50_000_000, "asset", SHOWN, pricing, "en-US")).toBe("≈ 0.50 DASH · $16.25");

    expect(duffsToUnitInput(50_000_000, "dash", SHOWN, pricing)).toBe("0.50");
    expect(duffsToUnitInput(50_000_000, "fiat", SHOWN, pricing)).toBe("16.25");
    expect(duffsToUnitInput(50_000_000, "asset", SHOWN, pricing)).toBe("16.25");
  });

  it("on a phone, Available is the short form, rounded down, at the Decimal places setting", () => {
    const pricing: ExternalPricing = { fiatCurrency: "USD", fiatPrice: "32.50", dashPriceUsd: 32.5, assetPriceUsd: 1, assetSymbol: "USDC", assetDecimals: 6 };
    const mainnet = { kind: "mainnet", dirName: "mainnet" } as any;
    const phone = display({ unit: "dash", decimalDigits: 2 }, mainnet, true);
    // 0.99999810 never reads as 1.0000: the short form drops digits, it never rounds up.
    expect(formatExternalAvailable(99_999_810, "dash", phone, pricing, "en-US")).toBe("0.9999 DASH");
    expect(formatExternalAvailable(99_999_810, "fiat", phone, pricing, "en-US")).toBe("$32.49 (0.9999 DASH)");
    expect(formatExternalAvailable(99_999_810, "asset", phone, pricing, "en-US")).toBe("≈ 32.49 USDC (0.9999 DASH)");
    expect(formatExternalAvailable(199_999_999, "dash", phone, pricing, "en-US")).toBe("1.99 DASH");
    // The other figure is of the 1.99 DASH shown ($64.675, rounded down), not of the whole 1.99999999 ($64.99).
    expect(formatExternalAvailable(199_999_999, "fiat", phone, pricing, "en-US")).toBe("$64.67 (1.99 DASH)");
    expect(formatExternalAvailable(199_999_999, "asset", phone, pricing, "en-US")).toBe("≈ 64.67 USDC (1.99 DASH)");
    expect(formatExternalAvailable(99_999_810, "dash", display({ unit: "dash", decimalDigits: 6 }, mainnet, true), pricing, "en-US")).toBe("0.999998 DASH");
  });

  it("parses DASH display units (DASH, mDASH, uDASH, duffs) including leading decimals", () => {
    expect(parseDisplayUnitAmount(".5", "dash")).toEqual({ kind: "ok", duffs: 50_000_000 });
    expect(parseDisplayUnitAmount("1.25", "milliDash")).toEqual({ kind: "ok", duffs: 125_000 });
    expect(parseDisplayUnitAmount("12.5", "microDash")).toEqual({ kind: "ok", duffs: 1_250 });
    expect(parseDisplayUnitAmount("5000", "duffs")).toEqual({ kind: "ok", duffs: 5_000 });
    expect(parseDisplayUnitAmount("5.5", "duffs")).toEqual({ kind: "invalid" });
    expect(parseDisplayUnitAmount("0", "dash")).toEqual({ kind: "zero" });
    expect(parseDisplayUnitAmount("", "dash")).toEqual({ kind: "empty" });
  });
});
