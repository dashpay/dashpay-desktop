import { afterEach, describe, expect, it } from "vitest";
import { feedSync, resetSync } from "../api/syncDisplay";
import { caughtUp } from "../fixture/wallet";
import { carriedFor, noteLine, noteSyncingShown, resetLateSyncing } from "./lateSyncing";

const tip = caughtUp();
const behind = { ...tip, caughtUp: false };
const stopped = { ...tip, running: false };

describe("the chip's syncing form carried to the Home an unlock draws again", () => {
  const owner = {};
  afterEach(() => {
    resetLateSyncing();
    resetSync(owner);
  });

  it("is carried for the wallet whose chip showed it, not another", () => {
    feedSync(owner, behind);
    noteSyncingShown(owner, "a");
    expect(carriedFor(owner, "a")).toBe(true);
    expect(carriedFor(owner, "b")).toBe(false);
    expect(carriedFor({}, "a")).toBe(false);
  });

  it("goes when the sync stops, a reading that comes while the wallet is locked too", () => {
    feedSync(owner, behind);
    noteSyncingShown(owner, "a");
    feedSync(owner, stopped);
    expect(carriedFor(owner, "a")).toBe(false);
  });

  it("goes when the network sync it showed for reaches the tip, and a new sync after it waits its second", () => {
    feedSync(owner, behind);
    noteSyncingShown(owner, "a");
    feedSync(owner, behind);
    expect(carriedFor(owner, "a")).toBe(true);
    feedSync(owner, tip);
    expect(carriedFor(owner, "a")).toBe(false);
    feedSync(owner, behind);
    expect(carriedFor(owner, "a")).toBe(false);
  });

  it("stays through readings at the tip while the wallet itself catches up, and goes once Home shows no sync", () => {
    feedSync(owner, tip);
    noteSyncingShown(owner, "a");
    feedSync(owner, tip);
    expect(carriedFor(owner, "a")).toBe(true);
    noteLine(owner, "a", true);
    expect(carriedFor(owner, "a")).toBe(true);
    noteLine(owner, "a", false);
    expect(carriedFor(owner, "a")).toBe(false);
  });

  it("goes when another wallet's Home is drawn, syncing or not", () => {
    for (const syncing of [true, false]) {
      feedSync(owner, behind);
      noteSyncingShown(owner, "a");
      noteLine(owner, "b", syncing);
      expect(carriedFor(owner, "a")).toBe(false);
      expect(carriedFor(owner, "b")).toBe(false);
    }
  });

  it("goes when the same wallet's Home is drawn for another backend", () => {
    feedSync(owner, behind);
    noteSyncingShown(owner, "a");
    noteLine({}, "a", true);
    expect(carriedFor(owner, "a")).toBe(false);
  });

  it("a newer one stops the earlier one's watch: the earlier sync's end leaves it", () => {
    const other = {};
    try {
      feedSync(owner, behind);
      noteSyncingShown(owner, "a");
      feedSync(other, behind);
      noteSyncingShown(other, "b");
      feedSync(owner, stopped);
      expect(carriedFor(other, "b")).toBe(true);
      feedSync(other, stopped);
      expect(carriedFor(other, "b")).toBe(false);
    } finally {
      resetSync(other);
    }
  });
});
