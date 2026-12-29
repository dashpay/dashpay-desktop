import type { DexAsset, DexOrder } from "../api/generated/types";
import { t } from "../i18n";
import { ACTIVE_STATUSES } from "./expiry";
import { asciiUpper } from "./picker";

export function resolveCatalogAsset(
  assets: readonly DexAsset[],
  targetId: string,
  fallback?: { chain?: string; symbol?: string },
): DexAsset | null {
  const upper = asciiUpper(targetId);
  const exact = assets.find((a) => asciiUpper(a.id) === upper);
  if (exact) return exact;
  if (fallback?.chain && fallback?.symbol && !upper.includes("-")) {
    const chain = asciiUpper(fallback.chain);
    const symbol = asciiUpper(fallback.symbol);
    const matches = assets.filter(
      (a) => asciiUpper(a.chain) === chain && asciiUpper(a.symbol) === symbol && !a.id.includes("-"),
    );
    if (matches.length === 1) return matches[0];
  }
  return null;
}

export function normalizeDexTxid(raw: string): string {
  return raw.trim().replace(/^0x/i, "").toLowerCase();
}

/** Indexes DEX swap orders by their Dash transaction ID (including Buy orders' destination Dash hash). */
export function dexOrdersByTxid(orders: readonly DexOrder[] | null | undefined): Map<string, DexOrder> {
  const map = new Map<string, DexOrder>();
  if (!orders) return map;
  for (const order of orders) {
    if (order.dashTxid) {
      const key = normalizeDexTxid(order.dashTxid);
      if (key && !map.has(key)) map.set(key, order);
    }
    if (order.direction === "buy" && order.outboundTxHash) {
      const key = normalizeDexTxid(order.outboundTxHash);
      if (key && !map.has(key)) map.set(key, order);
    }
  }
  return map;
}

/** `order` as it is shown: with balances hidden, `mask` in place of each amount, and of a sale's memo,
 * which names the least to be received. */
export const orderShown = (order: DexOrder, mask: string | null): DexOrder =>
  mask === null ? order : {
    ...order,
    fromAmount: mask,
    expectedToAmount: mask,
    actualToAmount: mask,
    depositMemo: order.direction === "sell" && order.depositMemo !== null ? mask : order.depositMemo,
  };

export function dexOrderRowTitle(order: DexOrder): string {
  if (order.direction === "buy") {
    return t("dex.history.buyTitle", { amount: order.fromAmount, symbol: order.symbol });
  }
  const amount = order.actualToAmount ?? order.expectedToAmount;
  if (order.status === "completed") {
    return t("dex.history.sellTitle", { amount, symbol: order.symbol });
  }
  if (ACTIVE_STATUSES.has(order.status) && order.status !== "awaitingDeposit") {
    return t("dex.history.sellPendingTitle", { amount, symbol: order.symbol });
  }
  return t("dex.history.sellOtherTitle", { amount, symbol: order.symbol });
}

/** What a swap gives and what it gets. */
export function dexOrderSides(order: DexOrder): [string, string] {
  const toAmount = order.actualToAmount ?? order.expectedToAmount;
  return order.direction === "buy"
    ? [`${order.fromAmount} ${order.symbol}`, `${toAmount} DASH`]
    : [`${order.fromAmount} DASH`, `${toAmount} ${order.symbol}`];
}
