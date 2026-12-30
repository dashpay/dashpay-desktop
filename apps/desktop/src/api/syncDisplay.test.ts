import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { LONG_CATCH_UP_MS, NEWS_MS, SETTLE_MS, syncPercent } from "../format/sync";
import type { SyncStatus } from "./generated/types";
import { announceable, endSync, feedSync, rawSync, readTicket, resetSync, resetSyncProgress, shownSync, showSyncForWallet, useLongCatchUp, watchSync } from "./syncDisplay";

const owner = {};
const status = (caughtUp: boolean, behind = 0): SyncStatus => ({
  running: true,
  phases: [{ phase: "headers", currentHeight: 1000 - behind, targetHeight: 1000, done: caughtUp }],
  checking: null,
  scan: null,
  activePhase: null,
  tipHeight: 1000,
  tipTime: null,
  chainlockHeight: null,
  connectedPeers: 8,
  caughtUp,
  secondsSinceProgress: null, stuck: false,
});

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  resetSync(owner);
  vi.useRealTimers();
});

describe("a long catch-up", () => {
  const at = (left: number, phase: "filters" | "masternodes" = "filters", caughtUp = false): SyncStatus => ({
    ...status(caughtUp),
    phases: [
      { phase: "headers", currentHeight: 2_600_000, targetHeight: 2_600_000, done: true },
      { phase, currentHeight: 2_600_000 - left, targetHeight: 2_600_000, done: false },
    ],
  });
  const said = () => {
    let said: boolean | undefined;
    const Probe = () => ((said = useLongCatchUp(owner)), null);
    renderToString(createElement(Probe));
    return said;
  };
  const later = (ms: number) => vi.setSystemTime(Date.now() + ms);

  it("is said once it has run for five seconds, and then to its end", () => {
    feedSync(owner, at(5_000));
    later(LONG_CATCH_UP_MS - 1);
    expect(said()).toBe(false);
    later(1);
    expect(said()).toBe(true);
    feedSync(owner, at(3));
    expect(said()).toBe(true);
    feedSync(owner, at(0, "filters", true));
    expect(said()).toBe(false);
    feedSync(owner, at(3));
    later(60_000);
    expect(said()).toBe(false);
  });

  it("is not said of a short one, nor for the masternode list, which reads 0 before it starts", () => {
    feedSync(owner, at(4_999));
    later(60_000);
    expect(said()).toBe(false);
    feedSync(owner, at(2_600_000, "masternodes"));
    later(60_000);
    expect(said()).toBe(false);
  });

  it("ends with the sync itself, and counts anew when that runs again", () => {
    feedSync(owner, at(100_000));
    later(60_000);
    const told = vi.fn();
    const stop = watchSync(owner, told);
    endSync(owner);
    stop();
    expect(told).toHaveBeenCalled();
    expect(said()).toBe(false);
    feedSync(owner, at(100_000));
    expect(said()).toBe(false);
    later(LONG_CATCH_UP_MS);
    expect(said()).toBe(true);
  });
});

describe("overall sync progress", () => {
  const shown = () => syncPercent(shownSync(owner)!);

  it("holds the highest observed mean while filter headers step back, keeping phase details live", () => {
    const reading = (headers: number, filters: number): SyncStatus => ({
      ...status(false),
      activePhase: headers === 1000 ? "filters" : "filterHeaders",
      phases: [
        { phase: "headers", currentHeight: 1000, targetHeight: 1000, done: true },
        { phase: "filterHeaders", currentHeight: headers, targetHeight: 1000, done: headers === 1000 },
        { phase: "filters", currentHeight: filters, targetHeight: 1000, done: false },
        { phase: "masternodes", currentHeight: 1000, targetHeight: 1000, done: true },
      ],
      scan: { fromHeight: 0, height: filters, targetHeight: 1000, blocksRead: 0, wentBack: false, runningSecs: 0 },
    });
    feedSync(owner, reading(1000, 504));
    expect(shown()).toBeCloseTo(97.64);
    const dip = reading(900, 508);
    feedSync(owner, dip);
    expect(syncPercent(rawSync(owner)!)).toBeCloseTo(94.48);
    expect(shownSync(owner)?.phases).toEqual(dip.phases);
    expect(shown()).toBeCloseTo(97.64);
    feedSync(owner, reading(1000, 520));
    expect(shown()).toBeCloseTo(97.71);
  });

  it("counts anew when the first peer names the real target, and when the look begins again", () => {
    const TIP = 2_593_000;
    const at = (from: number, height: number, target: number): SyncStatus => ({
      ...status(false),
      phases: [
        { phase: "headers", currentHeight: target, targetHeight: target, done: true },
        { phase: "filters", currentHeight: height, targetHeight: target, done: false },
        { phase: "masternodes", currentHeight: target - 10, targetHeight: target, done: false },
      ],
      scan: { fromHeight: from, height, targetHeight: target, blocksRead: 0, wentBack: false, runningSecs: 0 },
    });
    feedSync(owner, { ...at(TIP - 93_000, TIP - 93_000, TIP - 93_000), scan: null });
    expect(shown()).toBeGreaterThan(99);
    feedSync(owner, at(TIP - 93_000, TIP - 93_000, TIP));
    expect(shown()).toBeLessThan(20);
    feedSync(owner, at(TIP - 93_000, TIP - 20_000, TIP));
    const far = shown();
    // One more block on the chain is the same sync.
    feedSync(owner, at(TIP - 93_000, TIP - 20_000, TIP + 1));
    expect(shown()).toBe(far);
    feedSync(owner, at(TIP - 200_000, TIP - 200_000, TIP + 1));
    expect(shown()).toBeLessThan(20);
  });

  it("does not read nearly done when a wallet is opened again in the middle, or loses its peers", () => {
    const TIP = 2_593_143;
    const at = (headers: number, height: number, activePhase: SyncStatus["activePhase"], scanFrom?: number): SyncStatus => ({
      ...status(false),
      activePhase,
      phases: [
        { phase: "headers", currentHeight: headers, targetHeight: TIP, done: headers === TIP },
        { phase: "filterHeaders", currentHeight: headers, targetHeight: TIP, done: headers === TIP },
        { phase: "filters", currentHeight: height, targetHeight: TIP, done: false },
        { phase: "masternodes", currentHeight: TIP, targetHeight: TIP, done: true },
      ],
      scan: scanFrom === undefined ? null : { fromHeight: scanFrom, height, targetHeight: TIP, blocksRead: 0, wentBack: false, runningSecs: 0 },
    });
    const FROM = 2_167_092;
    const seq = [at(TIP, FROM, null), at(TIP, FROM, "headers"), at(TIP, FROM, "filters", FROM), at(TIP, FROM + 213_100, "filters", FROM), at(TIP, TIP - 42_600, "filters", FROM)];
    const read = (s: SyncStatus) => (feedSync(owner, s), Math.floor(shown()! + 1e-6));
    expect(seq.map(read)).toEqual([10, 10, 10, 55, 91]);
    resetSync(owner);
    const restore = [at(TIP / 2, 200_000, "headers"), at(TIP / 2, 200_000, null), at(TIP, 200_000, "filters", 200_000)].map(read);
    expect(restore[0]).toBeLessThan(10);
    expect(restore[1]).toBe(restore[0]);
    expect(restore[2]).toBe(10);
  });

  it("starts from the live reading when the selected wallet changes", () => {
    showSyncForWallet(owner, "a");
    feedSync(owner, status(false, 200));
    feedSync(owner, status(false, 500));
    showSyncForWallet(owner, "a");
    expect(shown()).toBe(80);
    showSyncForWallet(owner, "b");
    expect(shown()).toBe(50);
    feedSync(owner, status(false, 600));
    expect(shown()).toBe(50);
  });

  it("rejects a late reply from before a restart and starts a fresh peak", () => {
    feedSync(owner, status(false, 200));
    const ticket = readTicket(owner);
    resetSyncProgress(owner);
    expect(feedSync(owner, status(false, 100), Date.now(), ticket)).toBe(false);
    feedSync(owner, status(false, 600));
    expect(shown()).toBe(40);
  });

  it("starts a fresh peak when the filter scan restarts lower", () => {
    const reading = (headers: number, filters: number): SyncStatus => ({
      ...status(false),
      phases: [
        { phase: "filterHeaders", currentHeight: headers, targetHeight: 1000, done: false },
        { phase: "filters", currentHeight: filters, targetHeight: 1000, done: false },
      ],
      scan: { fromHeight: 0, height: filters, targetHeight: 1000, blocksRead: 0, wentBack: false, runningSecs: 0 },
    });
    feedSync(owner, reading(1000, 800));
    const first = shown();
    feedSync(owner, reading(900, 800));
    expect(shown()).toBe(first);
    feedSync(owner, reading(1000, 200));
    const again = shown();
    expect(again).toBeLessThan(first!);
    feedSync(owner, reading(900, 210));
    expect(shown()).toBe(again);
  });

  it("caps a held peak at 99.9 short of the target", () => {
    const at = (current: number): SyncStatus => ({
      ...status(false),
      phases: [{ phase: "headers", currentHeight: current, targetHeight: 10_000, done: false }],
      tipHeight: 10_000,
    });
    feedSync(owner, at(9_996));
    expect(shown()).toBe(99.9);
    feedSync(owner, at(9_000));
    expect(shown()).toBe(99.9);
  });

  it("never carries the peak past completion or a stop", () => {
    // Ten blocks behind: within SETTLE_BLOCKS of the target no figure is shown at all.
    feedSync(owner, status(false, 10));
    expect(shown()).toBeCloseTo(99);
    feedSync(owner, status(true));
    feedSync(owner, status(false, 500));
    expect(shown()).toBe(50);
    feedSync(owner, { ...status(false), running: false });
    feedSync(owner, status(false, 900));
    expect(shown()).toBeCloseTo(10);
  });
});

describe("a check of the stored blocks", () => {
  const checking = (percent: number | null): SyncStatus => ({ ...status(false), running: false, checking: { percent } });
  it("ends with the reading that says so, and with its session or its stopped start even if none does", () => {
    feedSync(owner, checking(43));
    expect(shownSync(owner)!.checking).toEqual({ percent: 43 });
    feedSync(owner, { ...status(false), running: false });
    expect(shownSync(owner)!.checking).toBeNull();
    feedSync(owner, checking(null));
    const heard = vi.fn();
    const stop = watchSync(owner, heard);
    endSync(owner);
    expect([rawSync(owner)!.checking, shownSync(owner)!.checking]).toEqual([null, null]);
    expect(heard).toHaveBeenCalled();
    stop();
  });
  it("goes on when another wallet is chosen, or a repair starts the percentage over", () => {
    showSyncForWallet(owner, "a");
    feedSync(owner, checking(null));
    showSyncForWallet(owner, "b");
    expect(shownSync(owner)!.checking).toEqual({ percent: null });
    resetSyncProgress(owner);
    expect(shownSync(owner)!.checking).toEqual({ percent: null });
  });
});

describe("DEC1058_syncHoldExpires", () => {
  it("a hold ends on its own timer, with no further reading, and the raw status is never touched", () => {
    feedSync(owner, status(true), 0);
    expect(shownSync(owner)?.caughtUp).toBe(true);
    const newBlock = status(false, 1);
    feedSync(owner, newBlock, 1000);
    expect(shownSync(owner)?.caughtUp).toBe(true);
    // The engine's reading is what it said.
    expect(rawSync(owner)).toBe(newBlock);
    expect(rawSync(owner)?.caughtUp).toBe(false);
    // Nothing more arrives; the deadline passes.
    vi.setSystemTime(1000 + SETTLE_MS);
    vi.advanceTimersByTime(SETTLE_MS);
    expect(shownSync(owner)?.caughtUp).toBe(false);
    expect(shownSync(owner)).toBe(newBlock);
  });

  it("a reading that is caught up again clears the hold, and its timer does nothing later", () => {
    feedSync(owner, status(true), 0);
    feedSync(owner, status(false, 1), 1000);
    feedSync(owner, status(true), 2000);
    vi.setSystemTime(1000 + SETTLE_MS + 5000);
    vi.advanceTimersByTime(SETTLE_MS + 5000);
    expect(shownSync(owner)?.caughtUp).toBe(true);
  });
});

describe("the raw reading's subscribers", () => {
  it("hear of an event the display holds back, and of nothing when a stale reply is refused", () => {
    feedSync(owner, status(true), 0);
    const seen: (boolean | undefined)[] = [];
    const stop = watchSync(owner, () => seen.push(rawSync(owner)?.caughtUp));
    const ticket = readTicket(owner);
    feedSync(owner, status(false, 1), 1000); // one block behind: the display holds "caught up"
    expect(shownSync(owner)?.caughtUp).toBe(true);
    expect(seen.length).toBeGreaterThan(0);
    expect(seen.every((caughtUp) => caughtUp === false)).toBe(true);
    const heard = seen.length;
    expect(feedSync(owner, status(true), 2000, ticket)).toBe(false);
    expect(seen.length).toBe(heard);
    stop();
    feedSync(owner, status(true), 3000);
    expect(seen.length).toBe(heard);
  });
});

describe("DEC1058_staleSyncReply", () => {
  it("a read that started before an event is dropped when it answers, and the hold's timer stays", () => {
    feedSync(owner, status(true), 0);
    const ticket = readTicket(owner); // the read starts: its snapshot says caught up
    const behind = status(false, 1);
    expect(feedSync(owner, behind, 1000)).toBe(true); // an event: one block behind
    expect(feedSync(owner, status(true), 2000, ticket)).toBe(false); // the old reply arrives
    expect(rawSync(owner)).toBe(behind);
    expect(shownSync(owner)?.caughtUp).toBe(true); // still the hold
    vi.setSystemTime(1000 + SETTLE_MS);
    vi.advanceTimersByTime(SETTLE_MS);
    expect(shownSync(owner)?.caughtUp).toBe(false);
  });

  it("of two reads, the one that started later wins whichever answers first", () => {
    const first = readTicket(owner);
    const second = readTicket(owner);
    const newer = status(false, 5);
    expect(feedSync(owner, newer, 0, second)).toBe(true);
    expect(feedSync(owner, status(true), 1, first)).toBe(false);
    expect(rawSync(owner)).toBe(newer);
  });

  it("a read nothing overtook is applied", () => {
    expect(feedSync(owner, status(true), 0, readTicket(owner))).toBe(true);
    expect(rawSync(owner)?.caughtUp).toBe(true);
  });
});

describe("DEC1058_announceable", () => {
  it("is false before any reading, and for a wallet that starts one block behind", () => {
    expect(announceable(owner, 0)).toBe(false);
    feedSync(owner, status(false, 1), 0);
    expect(announceable(owner, 1000)).toBe(false);
  });

  it("is true when caught up, and for NEWS_MS after a caught-up wallet is a block behind, past the display's hold", () => {
    feedSync(owner, status(true), 0);
    expect(announceable(owner, 100)).toBe(true);
    feedSync(owner, status(false, 1), 1000);
    expect(announceable(owner, 1000 + SETTLE_MS - 1)).toBe(true);
    // A payment of a block that took longer than the display holds for is still announced.
    expect(announceable(owner, 1000 + SETTLE_MS + 1000)).toBe(true);
    expect(announceable(owner, 1000 + NEWS_MS - 1)).toBe(true);
    expect(announceable(owner, 1000 + NEWS_MS)).toBe(false);
  });

  it("keeps the display's own hold at SETTLE_MS", () => {
    feedSync(owner, status(true), 0);
    feedSync(owner, status(false, 1), 1000);
    vi.setSystemTime(1000 + SETTLE_MS);
    vi.advanceTimersByTime(SETTLE_MS);
    expect(shownSync(owner)?.caughtUp).toBe(false);
  });

  it("is false when the wallet is far behind, even after being caught up", () => {
    feedSync(owner, status(true), 0);
    feedSync(owner, status(false, 5000), 1000);
    expect(announceable(owner, 1100)).toBe(false);
  });
});
