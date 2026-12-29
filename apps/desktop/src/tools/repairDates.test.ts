import { describe, expect, it } from "vitest";
import { birthHeightFor } from "../onboarding/birthHeight";
import { dateForHeight, heightForDate } from "./repair";

const DAY = 24 * 3600;
// Mainnet's 2,400,000 checkpoint, as the tip.
const TIP = { height: 2_400_000, time: 1_767_528_049 };

describe("a rescan date as a block height", () => {
  it("starts at or before the checkpoint onboarding would pick", () => {
    const date = new Date((TIP.time - 365 * DAY) * 1000);
    const height = heightForDate(date, "mainnet", TIP);
    expect(height).toBeLessThanOrEqual(birthHeightFor(date, "mainnet"));
    expect(height).toBe(2_150_000);
  });

  it("never starts after the tip's own clock puts a week before the date", () => {
    // The fixture's testnet: its tip lags its checkpoints' dates by months.
    const tip = { height: 1_214_880, time: 1_791_291_600 };
    const date = new Date((tip.time - 30 * DAY) * 1000);
    expect(heightForDate(date, "testnet", tip)).toBe(tip.height - Math.ceil((37 * DAY) / 150));
  });

  it("falls back to the checkpoint without a tip, and to 0 before the first block", () => {
    const date = new Date((TIP.time - 30 * DAY) * 1000);
    expect(heightForDate(date, "mainnet", { height: null, time: null })).toBe(birthHeightFor(date, "mainnet"));
    expect(heightForDate(new Date(0), "mainnet", TIP)).toBe(0);
  });
});

describe("a block height as a date", () => {
  it("reads between the checkpoints around it", () => {
    // Mainnet's 2,350,000 and 2,400,000 checkpoints: halfway is halfway between their times.
    expect(dateForHeight(2_375_000, "mainnet", TIP)?.getTime()).toBe(((1_759_648_416 + 1_767_528_049) / 2) * 1000);
  });

  it("counts back from the tip at 2.5 minutes a block past the last checkpoint", () => {
    const tip = { height: 2_600_000, time: 1_800_000_000 };
    expect(dateForHeight(tip.height - 576, "mainnet", tip)?.getTime()).toBe((tip.time - DAY) * 1000);
  });

  it("has none past the tip, or past the checkpoints without a tip", () => {
    expect(dateForHeight(2_600_000, "mainnet", { height: null, time: null })).toBeNull();
    expect(dateForHeight(TIP.height + 1, "mainnet", TIP)).toBeNull();
  });
});
