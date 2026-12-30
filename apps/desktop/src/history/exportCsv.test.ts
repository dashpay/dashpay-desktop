import { describe, expect, it } from "vitest";
import { device, installDeviceBridge, webDeviceInfo } from "../app/device";
import { csvFileName, exportHistory, utcOffsetSecs, type CsvFilter } from "./exportCsv";

describe("Export CSV", () => {
  it("names the file with the local date", () => {
    expect(csvFileName(new Date(2026, 10, 1, 23, 59))).toBe("DashPay Desktop history 2026-11-01.csv");
    expect(csvFileName(new Date(2026, 0, 9))).toBe("DashPay Desktop history 2026-01-09.csv");
  });

  it("names the app as a phone does on a phone", () => {
    const desktop = device.info;
    installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148", "") });
    try {
      expect(csvFileName(new Date(2026, 10, 1))).toBe("DashPay history 2026-11-01.csv");
    } finally {
      installDeviceBridge({ info: desktop });
    }
  });

  it("gives the offset east of UTC in seconds", () => {
    const now = new Date(2026, 10, 1, 12);
    expect(utcOffsetSecs(now)).toBe(-now.getTimezoneOffset() * 60);
  });

  it("asks the engine for the selected history and saves what it answers", async () => {
    const calls: unknown[][] = [];
    const saved: unknown[][] = [];
    const filter: CsvFilter = { sort: "oldestFirst", categories: ["received"], text: "alice", minAmount: 5 };
    const path = await exportHistory(
      {
        exportHistoryCsv: async (...args) => (calls.push(args), '"a"\n'),
        saveFileAs: async (...args) => (saved.push(args), "/home/user/h.csv"),
      },
      "w1",
      filter,
      "milliDash",
      new Date(2026, 10, 1),
    );
    expect(path).toBe("/home/user/h.csv");
    expect(calls).toEqual([["w1", { categories: ["received"], text: "alice", minAmount: 5 }, "oldestFirst", "milliDash", [], utcOffsetSecs(new Date(2026, 10, 1))]]);
    expect(saved).toEqual([["historyCsv", "DashPay Desktop history 2026-11-01.csv", btoa('"a"\n')]]);
  });

  it("answers null when the dialog is cancelled", async () => {
    const path = await exportHistory({ exportHistoryCsv: async () => "x", saveFileAs: async () => null }, "w1", { sort: "newestFirst", categories: [], text: null }, "dash", new Date());
    expect(path).toBeNull();
  });

  it("does not call the engine or save a file for an unmatchable search", async () => {
    let calls = 0;
    let saves = 0;
    const path = await exportHistory(
      {
        exportHistoryCsv: async () => (calls++, "x"),
        saveFileAs: async () => (saves++, "/tmp/history.csv"),
      },
      "w1",
      { sort: "newestFirst", categories: [], text: "x".repeat(257) },
      "dash",
      new Date(),
    );
    expect(path).toBeNull();
    expect(calls).toBe(0);
    expect(saves).toBe(0);
  });
});
