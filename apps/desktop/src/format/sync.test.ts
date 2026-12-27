import { describe, expect, it } from "vitest";
import type { SyncStatus } from "../api/generated/types";
import { isSyncing, NOT_SETTLED, percentText, SETTLE_BLOCKS, SETTLE_MS, settleSync, syncPercent, syncState, type Settled, wholePercentText } from "./sync";

const base: SyncStatus = {
  running: true,
  phases: [],
  checking: null,
  scan: null,
  activePhase: null,
  tipHeight: null,
  tipTime: null,
  chainlockHeight: null,
  connectedPeers: 0,
  caughtUp: false,
  secondsSinceProgress: null, stuck: false,
};

describe("syncPercent", () => {
  it("is unknown before any phase reports a target", () => {
    expect(syncPercent(base)).toBeNull();
  });
  it("averages the reporting phases", () => {
    const s: SyncStatus = {
      ...base,
      phases: [
        { phase: "headers", currentHeight: 100, targetHeight: 100, done: true },
        { phase: "filterHeaders", currentHeight: 25, targetHeight: 100, done: false },
        { phase: "masternodes", currentHeight: null, targetHeight: null, done: false },
      ],
    };
    expect(syncPercent(s)).toBe(62.5);
    expect(syncPercent({ ...s, caughtUp: true })).toBe(100);
  });

  // rc.63: 426,000 blocks to look through read 96% for hours, as the chain's height counted.
  describe("while the wallet's blocks are looked through", () => {
    const TIP = 2_593_000;
    const at = (fromHeight: number, height: number, headers = TIP): SyncStatus => ({
      ...base,
      phases: [
        { phase: "headers", currentHeight: headers, targetHeight: TIP, done: headers === TIP },
        { phase: "filterHeaders", currentHeight: headers, targetHeight: TIP, done: headers === TIP },
        { phase: "filters", currentHeight: height, targetHeight: TIP, done: false },
        { phase: "masternodes", currentHeight: TIP, targetHeight: TIP, done: true },
      ],
      scan: { fromHeight, height, targetHeight: TIP, blocksRead: 0, wentBack: false, runningSecs: 0 },
    });
    it("counts from where the look began", () => {
      expect(syncPercent(at(TIP - 426_000, TIP - 426_000))).toBeCloseTo(10);
      expect(syncPercent(at(TIP - 426_000, TIP - 213_000))).toBeCloseTo(55);
      expect(syncPercent(at(TIP - 426_000, TIP - 4))).toBeGreaterThan(99.8);
    });
    it("rises through the headers and on into the look", () => {
      const headers = (share: number): SyncStatus => ({ ...at(200_000, 200_000, TIP * share), scan: null, activePhase: "headers" });
      const seq = [headers(0), headers(0.5), headers(0.99), at(200_000, 200_000), at(200_000, 900_000)].map((s) => syncPercent(s)!);
      for (let i = 1; i < seq.length; i++) expect(seq[i]).toBeGreaterThan(seq[i - 1]);
      expect(seq[3]).toBeCloseTo(10);
    });
    it("is no new block while the block read is at the tip and the look began far back", () => {
      const settled: Settled = { synced: true, heldSince: null };
      expect(settleSync(settled, at(TIP - 500, TIP - 1), 0).status.caughtUp).toBe(false);
      expect(settleSync(settled, at(TIP - 1, TIP - 1), 0).status.caughtUp).toBe(true);
    });
    it("leaves the figure to the headers when there is nothing to look through", () => {
      expect(syncPercent(at(TIP, TIP, TIP / 2))).toBeCloseTo((50 + 50 + 100) / 3);
    });
    it("starts a short catch-up near its end", () => {
      expect(syncPercent(at(TIP - 500, TIP - 500))).toBeGreaterThan(95);
    });
  });

  it("skips an unstarted masternodes phase at 0 so a new-wallet sync rises steadily without a 74% plateau (#389)", () => {
    const TIP = 2_000_000;
    const step = (filterHeaders: number, filters: number, mnDone = false, caughtUp = false): SyncStatus => ({
      ...base,
      caughtUp,
      // Here the engine's scan begins once the filter headers are in (sync.rs `follow_scan`).
      scan: filterHeaders === TIP && filters < TIP ? { fromHeight: 1_940_000, height: filters, targetHeight: TIP, blocksRead: 0, wentBack: false, runningSecs: 0 } : null,
      phases: [
        { phase: "headers", currentHeight: TIP, targetHeight: TIP, done: true },
        { phase: "filterHeaders", currentHeight: filterHeaders, targetHeight: TIP, done: filterHeaders === TIP },
        { phase: "filters", currentHeight: filters, targetHeight: TIP, done: filters === TIP },
        { phase: "masternodes", currentHeight: mnDone ? TIP : 0, targetHeight: TIP, done: mnDone },
      ],
    });
    const seq = [
      syncPercent(step(0, 1_940_000)),
      syncPercent(step(500_000, 1_940_000)),
      syncPercent(step(1_000_000, 1_940_000)),
      syncPercent(step(1_500_000, 1_940_000)),
      syncPercent(step(TIP, 1_940_000)),
      syncPercent(step(TIP, 1_970_000)),
      syncPercent(step(TIP, 1_990_000)),
      syncPercent(step(TIP, TIP, false, false)),
      syncPercent(step(TIP, TIP, true, true)),
    ] as number[];
    // Monotonically rising, no plateau near 74%.
    for (let i = 1; i < seq.length; i++) {
      expect(seq[i]).toBeGreaterThan(seq[i - 1]);
    }
    // The headers are in, and 60,000 blocks are still to be looked through.
    expect(seq[4]).toBeCloseTo(25);
    expect(seq[7]).toBe(99.9);
    expect(seq[8]).toBe(100);
  });
});

describe("syncPercent at the targets", () => {
  it("is no figure once every phase with a height is at its target while the engine is not caught up yet", () => {
    const at: SyncStatus = {
      ...base,
      phases: [
        { phase: "headers", currentHeight: 100, targetHeight: 100, done: true },
        { phase: "filters", currentHeight: 100, targetHeight: 100, done: false },
        { phase: "masternodes", currentHeight: null, targetHeight: null, done: false },
      ],
    };
    expect(syncPercent(at)).toBeNull();
    expect(syncPercent({ ...at, phases: [at.phases[0], { phase: "filters", currentHeight: 98, targetHeight: 100, done: false }] })).toBeNull();
    expect(syncPercent({ ...at, phases: [at.phases[0], { phase: "filterHeaders", currentHeight: 50, targetHeight: 100, done: false }] })).toBe(75);
  });
});

describe("syncState", () => {
  it("names the state without the percentage", () => {
    expect(syncState(undefined)).toBe("Connecting…");
    expect(syncState({ ...base, running: false })).toBe("Not syncing");
    expect(syncState(base)).toBe("Synchronizing with network…");
    expect(syncState({ ...base, caughtUp: true })).toBe("Up to date");
    expect(isSyncing(base)).toBe(true);
    expect(isSyncing({ ...base, caughtUp: true })).toBe(false);
  });
});

describe("DEC1058_statusDoesNotFlap", () => {
  const phases = (current: number, target = 1000, done = false): SyncStatus["phases"] => [
    { phase: "headers", currentHeight: current, targetHeight: target, done },
    { phase: "filterHeaders", currentHeight: current, targetHeight: target, done },
  ];
  /** The status bar's states over a sequence of [engine reading, ms] pairs, as useSyncStatus feeds them. */
  const run = (readings: [SyncStatus, number][]) => {
    let settled: Settled = NOT_SETTLED;
    return readings.map(([r, at]) => {
      const out = settleSync(settled, r, at);
      settled = out.settled;
      return { text: syncState(out.status), percent: isSyncing(out.status) ? syncPercent(out.status) : null };
    });
  };
  const synced = { ...base, caughtUp: true, phases: phases(1000, 1000, true) };
  const syncing = { ...base, caughtUp: false };

  it("a new block while synced stays Up to date, never Syncing 100%", () => {
    const newBlock = { ...syncing, phases: phases(1000, 1001) };
    const out = run([[synced, 0], [newBlock, 1000], [{ ...newBlock, phases: phases(1001, 1001, true) }, 2000], [synced, 3000], [newBlock, 4000], [synced, 5000]]);
    expect(out.map((o) => o.text)).toEqual(Array(6).fill("Up to date"));
    expect(out.every((o) => o.percent === null)).toBe(true);
  });

  it("syncing from the start shows its progress, and no figure once the heights are in but it is not caught up", () => {
    const out = run([[{ ...syncing, phases: phases(0) }, 0], [{ ...syncing, phases: phases(500) }, 1000], [{ ...syncing, phases: phases(1000, 1000, true) }, 2000], [synced, 3000]]);
    expect(out.map((o) => o.text)).toEqual(["Synchronizing with network…", "Synchronizing with network…", "Synchronizing with network…", "Up to date"]);
    expect(out.map((o) => o.percent)).toEqual([0, 50, null, null]);
  });

  it("a synced wallet that fell behind syncs again, and offline shows", () => {
    const out = run([[synced, 0], [{ ...syncing, phases: phases(300) }, 1000], [{ ...syncing, phases: phases(900) }, 2000], [{ ...synced, running: false }, 3000]]);
    expect(out.map((o) => o.text)).toEqual(["Up to date", "Synchronizing with network…", "Synchronizing with network…", "Not syncing"]);
    expect(out[1].percent).toBe(30);
  });

  it("is a gap in blocks, not in percent: mainnet-scale heights a few days behind are syncing", () => {
    const TIP = 2_380_000;
    const syncedMainnet = { ...base, caughtUp: true, phases: phases(TIP, TIP, true) };
    // One block behind: a new block. 1,700 blocks behind (about 3 days) is 99.93%, and is syncing.
    const behind = (blocks: number) => ({ ...syncing, phases: phases(TIP - blocks, TIP) });
    const out = run([[syncedMainnet, 0], [behind(1), 1000], [behind(SETTLE_BLOCKS), 2000], [behind(SETTLE_BLOCKS + 1), 3000], [behind(1700), 4000]]);
    expect(out.map((o) => o.text)).toEqual(["Up to date", "Up to date", "Up to date", "Synchronizing with network…", "Synchronizing with network…"]);
    expect(out[4].percent).toBeCloseTo(99.9, 1);
  });

  it("a stuck reading one block short stops being held after a minute, and does not hold itself up", () => {
    const stuck = { ...syncing, phases: phases(999, 1000) };
    const out = run([[synced, 0], [stuck, 1000], [stuck, 1000 + SETTLE_MS - 1], [stuck, 1000 + SETTLE_MS], [stuck, 1000 + SETTLE_MS + 5000]]);
    expect(out.map((o) => o.text)).toEqual(["Up to date", "Up to date", "Up to date", "Synchronizing with network…", "Synchronizing with network…"]);
    // Never synced: a reading within the gap is not held.
    expect(run([[stuck, 0], [stuck, 1000]]).map((o) => o.text)).toEqual(["Synchronizing with network…", "Synchronizing with network…"]);
  });
});

describe("one screen, one precision", () => {
  it("cuts the one-decimal figure down as the whole one is, so they never disagree", () => {
    expect(percentText(42.96, "en-US")).toBe("42.9%");
    expect(wholePercentText(42.96, "en-US")).toBe("42%");
    expect(percentText(99.99, "en-US")).toBe("99.9%");
    expect(percentText(42, "en-US")).toBe("42.0%");
    // A ratio that is a whole percent in decimal (0.29) does not floor below it in binary.
    expect(percentText(0.29 * 100, "en-US")).toBe("29.0%");
    // The allowance is added at one scale in both: a figure a hair under 29 reads 29 in each.
    expect(percentText(28.999999999499998, "en-US")).toBe("29.0%");
    expect(wholePercentText(28.999999999499998, "en-US")).toBe("29%");
  });
});
