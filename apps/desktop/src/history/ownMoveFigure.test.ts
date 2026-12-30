// What Activity says of a move between the wallet's own balances: the amount that arrived, or that it is not known,
// never the amount sent in its place.

import { describe, expect, it } from "vitest";
import type { PlatformActivity, ShieldedActivity, TxRow } from "../api/generated/types";
import { activityList, decorateActivityRow, mergeActivity, platformRow, rowFigure, shieldedRow, SourceRowText } from "./sourceRows";

const SENT = 20_000_000;
const FEE = 263;
const NO_LOCKS: readonly TxRow[] = [];

const lock = (txid: string, over: Partial<TxRow> = {}): TxRow => ({
  txid,
  recordIndex: 0,
  txType: "assetLock",
  category: "platform",
  status: { kind: "confirmed", confirmations: 6, instantLocked: false, chainLocked: true, maturesIn: null },
  timestamp: 1000,
  blockHeight: 1,
  amount: -(SENT + FEE),
  fee: FEE,
  address: null,
  label: null,
  countsTowardBalance: true,
  involvesWatchOnly: false,
  ...over,
});
const toShielded = lock("shield1", { purpose: { kind: "shield" } });
const toPlatform = lock("topup1", { purpose: { kind: "platformTopUp" }, ownMove: true });

const add: ShieldedActivity = {
  id: "s1", kind: "shieldFromCore", direction: "selfTransfer", credits: "19835860000", feeCredits: null, counterparty: null, memo: null, blockHeight: 12, status: "confirmed", createdAt: 1005, coreTxid: "shield1",
};
const credit: PlatformActivity = {
  id: "fund-topup1", kind: "fromCore", state: "done", credits: "19940000000", address: "tdash1abc", to: null, expectedDuffs: null, feeCredits: null, at: 1005, mayLand: false, estimated: false,
};

const none = () => false;
const READING = { platform: true, shielded: true, onTheWay: none, unnamed: none };
const READ = { platform: false, shielded: false, onTheWay: none, unnamed: none };

/** What the list draws at the end of `txid`'s row, and what the Table does. */
function shown(rows: TxRow[], extra: TxRow[], reads: typeof READ) {
  const list = mergeActivity(rows, false, extra, NO_LOCKS, true, reads);
  const table = activityList(rows, false, [], undefined, { sources: extra, competing: NO_LOCKS, pairUnlinked: true, reads }).rows;
  return rows.map(({ txid }) => {
    const row = list.find((r) => r.txid === txid)!;
    const decor = decorateActivityRow(row, new Map());
    const figure = rowFigure(row, (duffs) => String(duffs));
    const cell = rowFigure(table.find((r) => r.txid === txid)!, (duffs) => String(duffs));
    expect(cell).toEqual(figure);
    return { amount: decor.hideAmount || decor.readsAmount ? null : figure.duffs, reads: !!decor.readsAmount, note: decor.note ?? null };
  });
}

describe("a move between the wallet's own balances", () => {
  it("shows no amount after a start, until the app has read what arrived, then that", () => {
    const unread = { amount: null, reads: true, note: null };
    expect(shown([toShielded, toPlatform], [], READING)).toEqual([unread, unread]);
    expect(shown([toShielded, toPlatform], [shieldedRow(add), platformRow(credit)], READ)).toEqual([
      { amount: 19_835_860, reads: false, note: null },
      { amount: 19_940_000, reads: false, note: null },
    ]);
  });

  it("says that the amount isn't known in a wallet restored from its phrase that has no record of what arrived", () => {
    const unknown = { amount: null, reads: false, note: SourceRowText.amountUnknown };
    expect(shown([toShielded, toPlatform], [], READ)).toEqual([unknown, unknown]);
    // One read still out keeps only its own rows waiting.
    expect(shown([toShielded, toPlatform], [], { ...READ, shielded: true })).toEqual([{ amount: null, reads: true, note: null }, unknown]);
    expect(shown([toShielded, toPlatform], [], { ...READ, platform: true })).toEqual([unknown, { amount: null, reads: true, note: null }]);
  });

  it("waits for the amount of a move made just now that no read names yet, then shows it on its way, then what arrived", () => {
    const status = { kind: "unconfirmed", confirmations: 0, instantLocked: true, chainLocked: false, maturesIn: null } as const;
    const moves = [{ ...toShielded, status }, { ...toPlatform, status }];
    const waits = { amount: null, reads: true, note: null };
    expect(shown(moves, [], READ)).toEqual([waits, waits]);
    // Known to be on its way: what was sent, beside "Pending" (the list's own decor), is right.
    const onTheWay = mergeActivity(moves, false, [], NO_LOCKS, true, { ...READ, onTheWay: () => true });
    expect(onTheWay.map((row) => [row.arrivalGap, rowFigure(row, (duffs) => String(duffs)).duffs])).toEqual([[undefined, SENT], [undefined, SENT]]);
    expect(shown(moves, [shieldedRow(add), platformRow(credit)], READ).map((row) => row.amount)).toEqual([19_835_860, 19_940_000]);
  });

  it("says that the amount isn't known of a move still confirming, once the app has asked again and no read names it", () => {
    const status = { kind: "confirming", confirmations: 1, instantLocked: true, chainLocked: false, maturesIn: null } as const;
    const moves = [{ ...toShielded, status }, { ...toPlatform, status }];
    const unknown = { amount: null, reads: false, note: SourceRowText.amountUnknown };
    expect(shown(moves, [], { ...READ, unnamed: () => true })).toEqual([unknown, unknown]);
    // Named after all: on its way, then what arrived.
    expect(shown(moves, [], { ...READ, onTheWay: () => true, unnamed: () => true }).map((row) => row.amount)).toEqual([SENT, SENT]);
    expect(shown(moves, [shieldedRow(add), platformRow(credit)], { ...READ, unnamed: () => true }).map((row) => row.amount)).toEqual([19_835_860, 19_940_000]);
  });

  it("keeps the amount of a move that failed: nothing arrived", () => {
    const status = { kind: "abandoned", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null } as const;
    expect(shown([{ ...toShielded, status }], [], READ)).toMatchObject([{ amount: SENT }]);
  });
});
