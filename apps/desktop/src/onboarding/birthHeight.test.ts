import { describe, expect, it } from "vitest";
import { birthHeightFor, downloadSize, scanDownload } from "./birthHeight";

const NOW = new Date("2026-12-21T00:00:00Z");

describe("what a restore downloads", () => {
  it("is about 1.8 GB for all of Mainnet, and less from a later date", () => {
    expect(downloadSize(scanDownload(0, "mainnet", NOW), "en-US")).toBe("1.8 GB");
    const from2024 = scanDownload(birthHeightFor(new Date("2024-01-10T00:00:00Z"), "mainnet"), "mainnet", NOW);
    expect(downloadSize(from2024, "en-US")).toBe("450 MB");
    expect(scanDownload(birthHeightFor(NOW, "mainnet"), "mainnet", NOW)).toBeLessThan(100e6);
    expect(scanDownload(9_000_000, "mainnet", NOW)).toBe(0);
    expect(scanDownload(0, "regtest", NOW)).toBe(0);
  });

  it("is said rounded up, never less than it is", () => {
    expect(downloadSize(101e6, "en-US")).toBe("150 MB");
    expect(downloadSize(950e6, "en-US")).toBe("950 MB");
    expect(downloadSize(951e6, "en-US")).toBe("1 GB");
    expect(downloadSize(1_401e6, "de")).toMatch(/^1,5\sGB$/);
  });
});
