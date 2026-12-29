// Sync progress (IOS-023): one phase's line, and when the sheet says the sync is stuck.

import { describe, expect, it } from "vitest";
import type { SyncStatus } from "../api/generated/types";
import { NOT_SETTLED, settleSync } from "../format/sync";
import { t } from "../i18n";
import { checkStuck, phaseText, processingBlock, scanNotes, stalledMinutes } from "./SyncSheet";

const phase = (over: object) => ({ phase: "filters" as const, currentHeight: 600, targetHeight: 1000, done: false, ...over });

describe("the new-block hold", () => {
  const held = (filtersDone: boolean) =>
    ({
      running: true,
      caughtUp: true,
      phases: [phase({ phase: "headers", done: true }), phase({ currentHeight: 999, done: filtersDone })],
    }) as unknown as SyncStatus;
  it("says the latest block is being processed under Up to date while a phase is short of done", () => {
    expect(processingBlock(held(false))).toBe(true);
    expect(phaseText(t, held(false).phases[1], "en-US")).toBe("999 of 1,000 (99%)");
    expect(t("shell.sync.processingBlock")).toBe("Processing the latest block…");
  });
  it("drops the line once that phase reads done, and while not caught up", () => {
    expect(processingBlock(held(true))).toBe(false);
    expect(processingBlock({ ...held(false), caughtUp: false })).toBe(false);
    expect(processingBlock({ ...held(false), running: false })).toBe(false);
    expect(processingBlock({ ...held(true), phases: [phase({ targetHeight: null, currentHeight: null })] } as unknown as SyncStatus)).toBe(false);
  });
  it("shows only on the status the bar holds after a caught-up reading, never on a first sync", () => {
    const raw = { ...held(false), caughtUp: false };
    expect(processingBlock(raw)).toBe(false);
    expect(processingBlock(settleSync({ synced: true, heldSince: null }, raw, 0).status)).toBe(true);
    expect(processingBlock(settleSync(NOT_SETTLED, raw, 0).status)).toBe(false);
  });
});

describe("checkStuck", () => {
  const checking = (over: Partial<SyncStatus> = {}) => ({ running: false, caughtUp: false, checking: { percent: 42 }, secondsSinceProgress: 300, ...over }) as SyncStatus;

  it("holds once the check of the stored blocks has not moved for five minutes, and for good", () => {
    expect(checkStuck(checking())).toBe(true);
    expect(checkStuck(checking({ secondsSinceProgress: 90_000 }))).toBe(true);
    expect(checkStuck(checking({ checking: { percent: null } }))).toBe(true);
    expect(checkStuck(checking({ secondsSinceProgress: 299 }))).toBe(false);
    expect(checkStuck(checking({ secondsSinceProgress: 270 }), 30)).toBe(true);
  });

  it("is nothing of a sync, nor of one that is off", () => {
    expect(checkStuck(checking({ running: true }))).toBe(false);
    expect(checkStuck(checking({ checking: null }))).toBe(false);
    expect(checkStuck(checking({ secondsSinceProgress: null }))).toBe(false);
    expect(stalledMinutes(checking())).toBeNull();
  });
});

describe("sync phases", () => {
  it("reads done, waiting, or current of target", () => {
    expect(phaseText(t, phase({ done: true }), "en-US")).toBe("Done");
    expect(phaseText(t, phase({ targetHeight: null }), "en-US")).toBe("Waiting");
    expect(phaseText(t, phase({}), "en-US")).toBe("600 of 1,000 (60%)");
    // Never "100%" for a phase that isn't done.
    expect(phaseText(t, phase({ currentHeight: 1000 }), "en-US")).toBe("1,000 of 1,000 (99%)");
  });

  it("says how far the look through past blocks is, without a second percentage", () => {
    const scan = { fromHeight: 500, height: 600, targetHeight: 1000, blocksRead: 12, wentBack: false, runningSecs: 0 };
    expect(phaseText(t, phase({}), "en-US", scan)).toBe("600 of 1,000");
    expect(phaseText(t, phase({ phase: "headers" }), "en-US", scan)).toBe("600 of 1,000 (60%)");
  });

  it("says a look is long after a minute, and that it went back, but not beside a stall", () => {
    const at = (runningSecs: number, wentBack = false) => ({ running: true, caughtUp: false, secondsSinceProgress: 0, scan: { runningSecs, wentBack } }) as unknown as SyncStatus;
    expect(scanNotes(at(59))).toEqual({ wentBack: false, long: false });
    expect(scanNotes(at(50), 10)).toEqual({ wentBack: false, long: true });
    expect(scanNotes(at(5, true))).toEqual({ wentBack: true, long: false });
    expect(scanNotes({ ...at(900, true), secondsSinceProgress: 125 })).toEqual({ wentBack: false, long: false });
    expect(scanNotes({ ...at(900), caughtUp: true })).toEqual({ wentBack: false, long: false });
    expect(scanNotes({ ...at(900), scan: null })).toEqual({ wentBack: false, long: false });
  });

  it("calls a sync stuck after a minute without progress, only while it runs behind", () => {
    const s = { running: true, caughtUp: false, secondsSinceProgress: 59 } as SyncStatus;
    expect(stalledMinutes(s)).toBeNull();
    expect(stalledMinutes({ ...s, secondsSinceProgress: 125 })).toBe(2);
    expect(stalledMinutes({ ...s, secondsSinceProgress: 125, caughtUp: true })).toBeNull();
    expect(stalledMinutes({ ...s, secondsSinceProgress: 125, running: false })).toBeNull();
    // Verified filters can advance for minutes without a visible phase change.
    expect(stalledMinutes({ ...s, secondsSinceProgress: 0 }, 120)).toBeNull();
    expect(stalledMinutes({ ...s, secondsSinceProgress: 44 }, 120)).toBeNull();
    // The engine's one-time stall reading at 45 s, then no event: the sheet's own clock carries it on.
    expect(stalledMinutes({ ...s, secondsSinceProgress: 45 }, 10)).toBeNull();
    expect(stalledMinutes({ ...s, secondsSinceProgress: 45 }, 20)).toBe(1);
  });
});
