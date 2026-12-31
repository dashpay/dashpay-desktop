import { describe, expect, it } from "vitest";
import type { GiftCardPayment } from "../api/generated/types";
import { giftCardTxids } from "./giftCardSearch";

const card = (txid: string, merchantName: string): [string, GiftCardPayment] => [
  txid,
  { txid, seller: "ctx", orderId: txid, merchantName, minor: 2500, currency: "USD", cards: 1, logo: null },
];

describe("payments found by their gift card's store", () => {
  const cards = new Map([card("c", "Dick's Sporting Goods"), card("b", "Hudson Market"), card("a", "Hudson Market USA")]);
  it("matches a store's name in part, in any case and without its punctuation, in one order", () => {
    expect(giftCardTxids(cards, "hudson")).toEqual(["a", "b"]);
    expect(giftCardTxids(cards, "DICKS sport")).toEqual(["c"]);
    expect(giftCardTxids(cards, "books")).toEqual([]);
    expect(giftCardTxids(cards, "´")).toEqual([]);
  });
  it("is empty without a search or before the cards are read", () => {
    expect(giftCardTxids(cards, "")).toEqual([]);
    expect(giftCardTxids(undefined, "hudson")).toEqual([]);
  });
});
