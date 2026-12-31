import type { GiftCardPayment } from "../api/generated/types";
import { matchesMerchantSearch } from "../screens/giftCards/model";

/** The payments whose gift card is for a store `text` finds, for the engine's search: the history doesn't hold
 * the store. In one order, so a new read of the same cards asks for the same page. */
export function giftCardTxids(cards: ReadonlyMap<string, GiftCardPayment> | undefined, text: string): string[] {
  if (!cards || !text) return [];
  return [...cards.values()].filter((card) => matchesMerchantSearch(card.merchantName, text)).map((card) => card.txid).sort();
}
