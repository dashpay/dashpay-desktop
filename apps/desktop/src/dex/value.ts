// What a swap keeps of the value sent: both sides at the wallet's own DASH price, what arrives
// through the price in USD its quote came with.

/** `amount` of an asset worth `assetUsd` each, as the duffs it is worth at `dashUsd`; `null` without a price. */
export function worthInDuffs(amount: string, assetUsd: number, dashUsd: string | null): number | null {
  const dash = (Number(amount) * assetUsd) / Number(dashUsd ?? 0);
  return Number.isFinite(dash) && dash > 0 ? Math.max(1, Math.round(dash * 100_000_000)) : null;
}

/** How much less arrives than was sent, in whole percent; 0 when it is about the same, or more. */
export function percentLess(sent: number, received: number): number {
  return Math.max(0, Math.round((1 - received / sent) * 100));
}
