// The Swap token picker: which catalog assets it lists, in what order, and which it marks as not canonical.

import type { DexAsset } from "../api/generated/types";
import { EVM_CHOICES, LINK_TOKENS, SPL_TOKENS } from "./address";

/** Assets priced below this show as "$0.0000" and are hidden until the user asks for every asset. */
export const MIN_LISTED_PRICE_USD = 0.00005;

/** A chain's own coin where its symbol is not the chain code (`BTC.BTC`, `SOL.SOL` need no entry). */
const NATIVE_SYMBOL: Readonly<Record<string, string>> = {
  ARB: "ETH",
  BASE: "ETH",
  OP: "ETH",
  SCROLL: "ETH",
  HOOD: "ETH",
  PLASMA: "XPL",
  BSC: "BNB",
  TRON: "TRX",
  TON: "GRAM",
  STELLAR: "XLM",
  THOR: "RUNE",
  MAYA: "CACAO",
  GNO: "XDAI",
  XLAYER: "OKB",
  MONAD: "MON",
};

/** Uppercase `a-z` only. Unicode case folding (`ſ` → `S`, `ı` → `I`) must not make a lookalike match. */
export function asciiUpper(value: string): string {
  return value.replace(/[a-z]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) - 32));
}

/** A catalog id as its chain compares it: an EVM hex contract in any case, any other contract (base58) exactly. */
function idKey(id: string): string {
  const contract = assetContract(id);
  if (contract === null || /^0x/i.test(contract)) return asciiUpper(id);
  return asciiUpper(id.slice(0, id.length - contract.length)) + contract;
}

type KnownToken = { chain: string; symbol: string };

/**
 * Token contracts this wallet already knows, keyed the way ids compare.
 * The value is the chain and symbol that own that id. A row whose symbol merely
 * spells the id does not own it.
 */
const KNOWN_TOKENS: ReadonlyMap<string, KnownToken> = new Map(
  [
    ...EVM_CHOICES.map((c) => ({ id: c.assetId, chain: c.chain, symbol: c.symbol })),
    ...Object.values(SPL_TOKENS).map((s) => ({ id: s.assetId, chain: "SOL", symbol: s.symbol })),
    ...LINK_TOKENS.map((t) => ({ id: t.assetId, chain: t.chain, symbol: t.symbol })),
    { id: "BSC.USDT-0x55d398326f99059fF775485246999027B3197955", chain: "BSC", symbol: "USDT" },
  ].map((entry) => [
    idKey(entry.id),
    { chain: asciiUpper(entry.chain), symbol: asciiUpper(entry.symbol) },
  ]),
);

export function sameAssetId(a: string | null | undefined, b: string | null | undefined): boolean {
  return a != null && b != null && asciiUpper(a) === asciiUpper(b);
}

/** The token contract in a catalog id (`ETH.USDC-0xa0b8…` → `0xa0b8…`), or null for a chain's own coin. */
export function assetContract(id: string): string | null {
  const dot = id.indexOf(".");
  if (dot < 0) return null;
  const dash = id.indexOf("-", dot + 1);
  return dash < 0 ? null : id.slice(dash + 1);
}

/**
 * Canonical: a known contract whose chain, symbol and contract all match that entry, or a chain's own coin
 * (no contract, and the symbol is that chain's coin). A symbol that merely spells another asset's id is not.
 */
export function isCanonicalAsset(asset: Pick<DexAsset, "id" | "chain" | "symbol">): boolean {
  const chain = asciiUpper(asset.chain);
  const symbol = asciiUpper(asset.symbol);
  if (symbol.includes("-") || symbol.includes(".") || /[^A-Za-z0-9]/.test(chain) || /[^A-Za-z0-9]/.test(symbol)) return false;
  const known = KNOWN_TOKENS.get(idKey(asset.id));
  if (known) return known.chain === chain && known.symbol === symbol;
  const id = asciiUpper(asset.id);
  return id === `${chain}.${symbol}` && symbol === (NATIVE_SYMBOL[chain] ?? chain);
}

export function isPricedAsset(asset: DexAsset): boolean {
  return Number.isFinite(asset.priceUsd) && asset.priceUsd >= MIN_LISTED_PRICE_USD;
}

/** Canonical assets first; the catalog's own order within each group. */
export function rankAssets(assets: readonly DexAsset[]): DexAsset[] {
  return [...assets.filter(isCanonicalAsset), ...assets.filter((a) => !isCanonicalAsset(a))];
}

function matchesSearch(asset: DexAsset, query: string): boolean {
  if (!query) return true;
  return [asset.symbol, asset.name, asset.chainName, assetContract(asset.id) ?? ""].some((s) => s.toLowerCase().includes(query));
}

/**
 * The rows the picker lists for `search`: unpriced assets stay hidden unless `showAll` (the selected one always shows),
 * ranked canonical first. `hidden` counts the matches left out.
 */
export function pickerRows(
  assets: readonly DexAsset[],
  { search, showAll, selectedId }: { search: string; showAll: boolean; selectedId: string },
): { rows: DexAsset[]; hidden: number } {
  const query = search.trim().toLowerCase();
  const matches = assets.filter((a) => matchesSearch(a, query));
  const rows = matches.filter((a) => showAll || isPricedAsset(a) || sameAssetId(a.id, selectedId));
  return { rows: rankAssets(rows), hidden: matches.length - rows.length };
}

/** The asset Buy starts on: the first canonical asset that can buy Dash, priced if one is. Never a lookalike. */
export function defaultBuyAsset(assets: readonly DexAsset[]): DexAsset | null {
  const canonical = assets.filter((a) => a.supportsBuy && !a.halted && isCanonicalAsset(a));
  return canonical.find(isPricedAsset) ?? canonical[0] ?? null;
}

/**
 * The amount to keep when the user picks another token. Buy's amount is in the token it pays with, so a new token
 * clears it; Sell's amount is DASH, so it stays and its estimate is quoted again for the new token.
 */
export function amountAfterAssetChange(direction: "buy" | "sell", fromId: string, toId: string, amount: string): string {
  if (sameAssetId(fromId, toId)) return amount;
  return direction === "buy" ? "" : amount;
}
