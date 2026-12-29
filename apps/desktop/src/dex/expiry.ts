import type { DexOrder, DexOrderStatus } from "../api/generated/types";

/** A swap quote is live only while its provider-stated expiry (seconds) is still ahead. */
export function quoteLive(expiresAt: number | null | undefined, nowMs: number): boolean {
  return expiresAt != null && expiresAt * 1000 > nowMs;
}

/** ConfirmSheet refuses a Dash DEX sell whose quote has expired or never stated an expiry. */
export function swapQuoteRefused(draft: { dexSwap?: boolean; dexExpiresAt?: number | null }, nowMs: number): boolean {
  return draft.dexSwap === true && !quoteLive(draft.dexExpiresAt, nowMs);
}

/** What the Buy deposit screen shows for an order: one still awaiting its deposit reads as expired
 * once its deposit window closed, so the screen stops asking for a deposit. */
export function buyDepositStatus(status: DexOrderStatus, expiresAt: number | null, nowSec: number): DexOrderStatus {
  return status === "awaitingDeposit" && expiresAt !== null && expiresAt <= nowSec ? "expired" : status;
}

/** A Sell swap whose deposit may have gone out and was not seen since: it never reads as awaiting one,
 * which on a Buy asks for a payment. */
export const sellUnconfirmed = (order: Pick<DexOrder, "direction" | "status">): boolean =>
  order.direction === "sell" && (order.status === "awaitingDeposit" || order.status === "expired");

/** Orders whose status can still change. An incomplete one waits for its refund. */
export const ACTIVE_STATUSES: ReadonlySet<DexOrderStatus> = new Set(["awaitingDeposit", "incomplete", "pending", "swapping"]);

/** Whether the Buy deposit screen offers Refresh status: while the stored order is active, and for
 * an expired one (shown or stored), so a deposit sent late can still be found. */
export function buyRefreshOffered(orderStatus: DexOrderStatus, shown: DexOrderStatus): boolean {
  return ACTIVE_STATUSES.has(orderStatus) || shown === "expired";
}
