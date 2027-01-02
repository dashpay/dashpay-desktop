import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ShieldOutcome } from "../api/generated/types";
import { takenRead } from "../api/queries";
import { LATE_MS } from "../transfer/pendingFinish";
import { ARRIVING_MS, arrivingShields, forgetShieldMoves, shieldArrivals, shieldedRead, shieldFinishing, shieldSending, UNKNOWN_FEE_DUFFS, type OpenShield } from "./arrivals";

const W = "w";
const LOCK = "a".repeat(64);
const T0 = 1_000_000;
const GAIN = 1_990_000;
const outcome = (kind: ShieldOutcome["state"]["kind"], txid = LOCK): ShieldOutcome =>
  ({ txid, state: kind === "applied" ? { kind, balance: "0" } : kind === "notApplied" ? { kind, error: "platform.unavailable" } : { kind } });
const listed = (over: Partial<OpenShield> = {}): OpenShield => ({ txid: LOCK, duffs: 2_000_000, waits: true, lateAt: T0 + LATE_MS, ...over });
const moves = () => shieldArrivals(W).moves;
const sum = (open: OpenShield[] = [], over: Partial<Parameters<typeof arrivingShields>[2]> = {}) =>
  arrivingShields(shieldArrivals(W), open, { now: Date.now(), quoteAt: 0, shown: shieldArrivals(W).balance, ...over });
const duffs = (...args: Parameters<typeof sum>) => sum(...args).duffs;
/** The full status, asked for `after` ms from the start; a pass runs unless it says not. */
const status = (balance: number | null, after = 1, over: Partial<Parameters<typeof shieldedRead>[2]> = {}) =>
  shieldedRead(W, T0 + after, { syncing: true, lastPassFailed: false, ready: balance !== null, balance: `${balance ?? 0}000`, ...over });
const info = (after: number, over = {}) => shieldedRead(W, T0 + after, { syncing: false, lastPassFailed: false, ...over });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: T0 });
  forgetShieldMoves();
});
afterEach(() => vi.useRealTimers());

describe("one record per move into Shielded", () => {
  it("a running send counts what its quote says arrives, once, also when its lock is already listed", () => {
    const ended = shieldSending(W, GAIN);
    expect(duffs()).toBe(GAIN);
    expect(duffs([listed()])).toBe(GAIN);
    ended(outcome("proofWaiting"));
    expect(duffs([listed()])).toBe(GAIN);
  });

  it("a sent one counts until a list asked for after it lacks it, or says it waits no more", () => {
    shieldSending(W, GAIN)(outcome("proofWaiting"));
    status(0, 0, { pendingShields: [] });
    expect(duffs()).toBe(GAIN);
    status(0, 1, { pendingShields: [{ txid: LOCK }] });
    expect(duffs([listed()])).toBe(GAIN);
    expect(duffs([listed({ waits: false })])).toBeNull();
    status(0, 2, { pendingShields: [] });
    expect(duffs()).toBeNull();
  });

  it("one that Platform refused, that failed or may have landed does not", () => {
    shieldSending(W, GAIN)(outcome("notApplied"));
    expect(duffs([listed()])).toBeNull();
    for (const ends of [outcome("consumptionUnknown"), null]) {
      forgetShieldMoves();
      shieldSending(W, GAIN)(ends);
      expect(moves()).toEqual([]);
    }
  });

  it("a finish keeps the amount and counts while it runs, though the list has dropped the lock", () => {
    const ended = shieldFinishing(W, { ...listed(), checking: false });
    status(0, 1, { pendingShields: [] });
    expect(duffs()).toBe(2_000_000 - UNKNOWN_FEE_DUFFS);
    ended("applied");
    expect(duffs()).toBe(2_000_000 - UNKNOWN_FEE_DUFFS);
    forgetShieldMoves();
    shieldFinishing(W, { ...listed(), checking: false })(null);
    expect(duffs([listed()])).toBe(2_000_000 - UNKNOWN_FEE_DUFFS);
  });

  it("trying a refused one again does not count until it lands; one being checked never does", () => {
    shieldSending(W, GAIN)(outcome("notApplied"));
    const again = shieldFinishing(W, { ...listed(), checking: false });
    expect(duffs([listed()])).toBeNull();
    again("applied");
    expect(duffs()).toBe(GAIN);
    forgetShieldMoves();
    const check = shieldFinishing(W, { ...listed({ waits: false }), checking: true });
    expect(duffs()).toBeNull();
    check("applied");
    expect(duffs()).toBeNull();
  });

  it("a refused one whose Finish waits for its proof is on its way again, worth what it was", () => {
    shieldSending(W, GAIN)(outcome("notApplied"));
    shieldFinishing(W, { ...listed(), checking: false })("proofWaiting");
    expect(moves()).toMatchObject([{ txid: LOCK, state: "sent", duffs: GAIN, left: GAIN }]);
    expect(duffs([listed()])).toBe(GAIN);
    // Also one whose last finish failed, so that the list no longer waits for it; never one being checked.
    forgetShieldMoves();
    shieldFinishing(W, { ...listed({ waits: false }), checking: false })("proofWaiting");
    expect(duffs([listed()])).toBe(2_000_000 - UNKNOWN_FEE_DUFFS);
    forgetShieldMoves();
    shieldFinishing(W, { ...listed({ waits: false }), checking: true })("proofWaiting");
    expect(moves()).toEqual([]);
  });

  it("a refused one refused again, or whose Finish was cancelled, still waits for the user", () => {
    for (const came of ["notApplied", "consumptionUnknown", null] as const) {
      forgetShieldMoves();
      shieldSending(W, GAIN)(outcome("notApplied"));
      shieldFinishing(W, { ...listed(), checking: false })(came);
      expect(moves()).toMatchObject([{ txid: LOCK, state: "refused", duffs: GAIN }]);
      expect(duffs([listed()])).toBeNull();
    }
  });

  it("a lock of an earlier session leaves room for the fee it was not told", () => {
    expect(duffs([listed()])).toBe(2_000_000 - UNKNOWN_FEE_DUFFS);
    expect(duffs([listed({ waits: false })])).toBeNull();
    expect(duffs([listed({ duffs: 1 })])).toBe(0);
  });

  it("none is waited for after 20 minutes, and says when that is", () => {
    expect(ARRIVING_MS).toBe(LATE_MS);
    for (const ends of ["running", "proofWaiting", "applied"] as const) {
      forgetShieldMoves();
      vi.setSystemTime(T0);
      const ended = shieldSending(W, GAIN);
      if (ends !== "running") ended(outcome(ends));
      expect(sum().until).toBe(T0 + ARRIVING_MS);
      vi.setSystemTime(T0 + ARRIVING_MS - 1);
      expect(duffs()).toBe(GAIN);
      vi.setSystemTime(T0 + ARRIVING_MS);
      expect(duffs()).toBeNull();
      // Its lock, seen a moment later and so not late yet, is no other move.
      expect(duffs([listed({ lateAt: T0 + ARRIVING_MS + 5_000 })])).toBeNull();
    }
    forgetShieldMoves();
    expect(sum([listed({ lateAt: T0 + 7 })]).until).toBe(T0 + 7);
  });
});

describe("two moves at once: Transfer and Move mixed coins each send on their own", () => {
  const FIRST = 3_190_000;
  const SECOND = 1_190_000;

  it("one refused or cancelled while the other is out takes only itself away", () => {
    for (const refused of [null, outcome("consumptionUnknown", "b")]) {
      forgetShieldMoves();
      const first = shieldSending(W, FIRST);
      const second = shieldSending(W, SECOND);
      expect(duffs()).toBe(FIRST + SECOND);
      second(refused);
      expect(moves()).toMatchObject([{ txid: null, state: "running", duffs: FIRST, left: FIRST }]);
      expect(duffs()).toBe(FIRST);
      expect(duffs([listed()])).toBe(FIRST);
      first(outcome("applied"));
      expect(moves()).toMatchObject([{ txid: LOCK, state: "landed", duffs: FIRST, left: FIRST }]);
      // Also the first of the two.
      forgetShieldMoves();
      const other = shieldSending(W, FIRST);
      shieldSending(W, SECOND);
      other(refused);
      expect(moves()).toMatchObject([{ txid: null, duffs: SECOND }]);
    }
  });

  it("each ends as itself, in either order, and keeps its place", () => {
    for (const firstEnds of [0, 1]) {
      forgetShieldMoves();
      status(0, 0);
      const ends = [shieldSending(W, FIRST), shieldSending(W, SECOND)];
      ends[firstEnds](outcome("applied", `${firstEnds}`));
      expect(duffs()).toBe(FIRST + SECOND);
      ends[1 - firstEnds](outcome("applied", `${1 - firstEnds}`));
      expect(moves()).toMatchObject([{ txid: "0", duffs: FIRST, left: FIRST }, { txid: "1", duffs: SECOND, left: SECOND }]);
      status(FIRST, 1);
      expect(moves()).toMatchObject([{ txid: "0", left: 0 }, { txid: "1", left: SECOND }]);
      expect(duffs()).toBe(SECOND);
    }
  });

  it("a lock listed beside one or two running sends is one of theirs", () => {
    const first = shieldSending(W, FIRST);
    expect(duffs([listed()])).toBe(FIRST);
    const second = shieldSending(W, SECOND);
    expect(duffs([listed()])).toBe(FIRST + SECOND);
    second(null);
    first(null);
    expect(duffs([listed()])).toBe(2_000_000 - UNKNOWN_FEE_DUFFS);
  });

  it("a finish of the lock of a send still out is that send's move, never a second one", () => {
    for (const came of ["applied", "proofWaiting", null] as const)
      for (const sendEndsFirst of [false, true]) {
        forgetShieldMoves();
        const send = shieldSending(W, FIRST);
        const finish = shieldFinishing(W, { ...listed(), checking: false });
        expect(duffs([listed()])).toBe(FIRST);
        const steps = [() => finish(came), () => send(outcome("applied"))];
        for (const step of sendEndsFirst ? steps.reverse() : steps) {
          step();
          expect(duffs([listed()]), `${came} ${sendEndsFirst}`).toBe(FIRST);
        }
        expect(moves()).toMatchObject([{ txid: LOCK, state: "landed", duffs: FIRST }]);
      }
  });

  it("a finish that failed leaves what the send itself came to", () => {
    const send = shieldSending(W, FIRST);
    const finish = shieldFinishing(W, { ...listed(), checking: false });
    send(outcome("notApplied"));
    finish(null);
    expect(moves()).toMatchObject([{ txid: LOCK, state: "refused", duffs: FIRST }]);
    expect(duffs([listed()])).toBeNull();
  });

  it("a finish of an older lock is a move of its own: a send started beside it, or refused, takes nothing from it", () => {
    const older = 2_000_000 - UNKNOWN_FEE_DUFFS;
    const finish = shieldFinishing(W, { ...listed(), checking: false });
    const send = shieldSending(W, SECOND);
    expect(duffs([listed()])).toBe(older + SECOND);
    send(null);
    expect(duffs([listed()])).toBe(older);
    finish("applied");
    expect(moves()).toMatchObject([{ txid: LOCK, state: "landed", duffs: older }]);
    // Started while the send is out, it counts once that is refused.
    forgetShieldMoves();
    const refused = shieldSending(W, SECOND);
    shieldFinishing(W, { ...listed(), checking: false })("applied");
    expect(duffs()).toBe(SECOND);
    refused(null);
    expect(duffs()).toBe(older);
  });
});

describe("a move is over once a balance read has it", () => {
  const landed = (gain = GAIN, txid = LOCK) => shieldSending(W, gain)(outcome("applied", txid));

  it("whatever else that read says, and for good", () => {
    status(500_000, 0);
    landed();
    expect(duffs()).toBe(GAIN);
    status(500_000 + GAIN, 1);
    expect(moves()[0]).toMatchObject({ left: 0, foundAt: T0 + 1 });
    // It adds nothing, and waits for a quote asked for since.
    expect(duffs([], { quoteAt: T0 })).toBe(0);
    expect(duffs([], { quoteAt: T0 + 1 })).toBeNull();
    // Spent, received or read again later.
    for (const [balance, after] of [[0, 2], [9_000_000, 3], [100, 4]] as const) {
      status(balance, after);
      info(after);
      expect(duffs([], { quoteAt: T0 + 1 })).toBeNull();
    }
  });

  it("adds up with the balance on screen, older or newer than the one last read", () => {
    status(500_000, 0);
    landed();
    expect(duffs([], { shown: 500_000 })).toBe(GAIN);
    expect(duffs([], { shown: 500_000 + GAIN })).toBe(0);
    status(500_000 + GAIN, 1);
    expect(duffs([], { shown: 500_000 })).toBe(GAIN);
  });

  it("also when it is read before the call returns; one that did not land is whole again", () => {
    status(0, 0);
    const ended = shieldSending(W, GAIN);
    status(GAIN, 1);
    expect(duffs()).toBe(0);
    ended(outcome("applied"));
    expect(duffs([], { quoteAt: T0 + 1 })).toBeNull();
    const other = shieldSending(W, GAIN);
    status(2 * GAIN, 2);
    other(outcome("proofWaiting", "b"));
    expect(duffs([listed({ txid: "b" })], { quoteAt: T0 + 9 })).toBe(GAIN);
  });

  it("two in a row are found one by one", () => {
    status(0, 0);
    landed(1_190_000, "a");
    const second = shieldSending(W, 1_190_000);
    expect(duffs()).toBe(2_380_000);
    status(1_190_000, 1);
    expect(duffs()).toBe(1_190_000);
    second(outcome("applied", "b"));
    status(2_380_000, 2);
    expect(duffs([], { quoteAt: T0 + 2 })).toBeNull();
  });

  it("a payment from Shielded meanwhile takes nothing from it", () => {
    status(2_000_000, 0);
    landed();
    status(1_000_000, 1);
    expect(duffs()).toBe(GAIN);
    status(1_000_000 + GAIN, 2);
    expect(duffs([], { quoteAt: T0 + 2 })).toBeNull();
  });

  it("where such a payment hides the rise, a balance asked for after the pass ends it", () => {
    status(2_000_000, 0);
    landed();
    status(1_000_000 + GAIN, 1);
    expect(duffs()).toBe(1_000_000);
    expect(sum().unread).toBe(false);
    info(2);
    expect(sum()).toMatchObject({ duffs: 1_000_000, unread: true });
    status(1_000_000 + GAIN, 3);
    expect(sum([], { quoteAt: T0 + 3 })).toMatchObject({ duffs: null, unread: false });
  });

  it("Dash someone else sends meanwhile ends it early, never late", () => {
    status(0, 0);
    landed();
    status(1_000_000, 1);
    expect(duffs()).toBe(GAIN - 1_000_000);
    status(1_000_000 + GAIN, 2);
    expect(duffs([], { quoteAt: T0 + 2 })).toBeNull();
  });

  it("with no balance read before it, the first one read counts as what arrived", () => {
    landed();
    status(null, 1);
    expect(duffs()).toBe(GAIN);
    status(5_000_000, 2);
    expect(duffs([], { quoteAt: T0 + 2 })).toBeNull();
  });

  it("only a pass that ended well after it ends it without a rise", async () => {
    status(0, 0);
    landed();
    vi.setSystemTime(T0 + 1);
    for (const [syncing, lastPassFailed, passAt] of [[true, false, null], [false, true, null], [false, false, T0 + 1]] as const) {
      await takenRead(`info:${W}`, async () => ({ syncing, lastPassFailed }));
      expect(moves()[0].passAt).toBe(passAt);
    }
    forgetShieldMoves();
    vi.setSystemTime(T0);
    landed();
    info(0);
    expect(moves()[0].passAt).toBeNull();
  });
});

describe("a move that waits for the user's Finish is told apart from what arrives by itself", () => {
  const OTHER = "b".repeat(64);
  const asks = (over: Partial<OpenShield> = {}) => listed({ txid: OTHER, asks: true, ...over });
  const both = (open: OpenShield[]) => {
    const { duffs, toFinish } = sum(open);
    return [duffs, toFinish];
  };

  it("alone, and beside one that landed: once, with this session's figure where it has one", () => {
    expect(both([asks()])).toEqual([null, 2_000_000 - UNKNOWN_FEE_DUFFS]);
    shieldSending(W, 700_000)(outcome("applied"));
    expect(both([asks()])).toEqual([700_000, 700_000 + 2_000_000 - UNKNOWN_FEE_DUFFS]);
    shieldSending(W, GAIN)(outcome("proofWaiting", OTHER));
    expect(both([asks()])).toEqual([700_000, 700_000 + GAIN]);
    expect(both([])[1]).toBeNull();
  });

  it("listed beside a send that has not named its lock, is that send's: once", () => {
    const ended = shieldSending(W, GAIN);
    expect(both([asks()])).toEqual([GAIN, null]);
    shieldFinishing(W, { txid: OTHER, duffs: 2_000_000, waits: true, checking: false })(null);
    expect(both([asks()])).toEqual([GAIN, null]);
    ended(outcome("proofWaiting", OTHER));
    expect(both([asks()])).toEqual([null, GAIN]);
  });

  it("one that Platform refused still waits for it, with this session's figure", () => {
    shieldSending(W, GAIN)(outcome("notApplied", OTHER));
    for (const waits of [true, false]) expect(both([asks({ waits })])).toEqual([null, GAIN]);
    expect(both([asks({ asks: false })])).toEqual([null, null]);
  });

  it("late too, however long ago it was sent, where one that does not ask is waited for no more", () => {
    shieldSending(W, GAIN)(outcome("proofWaiting", OTHER));
    vi.setSystemTime(T0 + ARRIVING_MS);
    expect(both([asks({ waits: false })])).toEqual([null, GAIN]);
    expect(both([asks({ waits: false, asks: false })])).toEqual([null, null]);
  });

  it("is on its way by itself while the user finishes it", () => {
    const ended = shieldFinishing(W, { txid: OTHER, duffs: 2_000_000, waits: true, checking: false });
    expect(both([asks()])).toEqual([2_000_000 - UNKNOWN_FEE_DUFFS, null]);
    ended("applied");
    expect(both([asks()])).toEqual([2_000_000 - UNKNOWN_FEE_DUFFS, null]);
  });
});
