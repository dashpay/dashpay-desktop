import type { DexOrder } from "../api/generated/types";
import { dexOrderSides } from "./link";

/** Both amounts of a swap, in reading order in every language, broken only between them. */
export function SwapAmounts({ order }: { order: DexOrder }) {
  const [from, to] = dexOrderSides(order);
  return <bdi dir="ltr"><span>{from}</span> → <span>{to}</span></bdi>;
}
