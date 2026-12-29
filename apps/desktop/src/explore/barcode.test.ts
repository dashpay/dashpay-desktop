import { describe, expect, it } from "vitest";
import { code128Bars, code128Values, patternWidths, QUIET_ZONE } from "./barcode";

describe("Code 128", () => {
  it("has 11-module symbols and a 13-module stop", () => {
    const widths = patternWidths();
    expect(widths).toHaveLength(107);
    expect(widths.slice(0, 106).every((w) => w === 11)).toBe(true);
    expect(widths[106]).toBe(13);
  });

  it("packs an even run of digits two to a symbol (set C)", () => {
    // Start C, 12, 34, 56, check (105 + 12 + 34·2 + 56·3) mod 103 = 44, stop.
    expect(code128Values("123456")).toEqual([105, 12, 34, 56, 44, 106]);
  });

  it("uses set B for text, with the weighted check symbol", () => {
    // Start B, P J J 1 2 3 C: (104 + 48 + 42·2 + 42·3 + 17·4 + 18·5 + 19·6 + 35·7) mod 103 = 55.
    expect(code128Values("PJJ123C")).toEqual([104, 48, 42, 42, 17, 18, 19, 35, 55, 106]);
    expect(code128Values("12345")?.[0]).toBe(104);
  });

  it("refuses what it cannot hold", () => {
    expect(code128Values("")).toBeNull();
    expect(code128Values("café")).toBeNull();
    expect(code128Values("x".repeat(81))).toBeNull();
  });

  it("lays the bars out with a quiet zone each side", () => {
    const drawn = code128Bars("1234")!;
    // Start, two data symbols, check: 4 × 11, the stop 13.
    expect(drawn.width).toBe(2 * QUIET_ZONE + 4 * 11 + 13);
    expect(drawn.bars[0]).toEqual([QUIET_ZONE, 2]);
    const last = drawn.bars.at(-1)!;
    expect(last[0] + last[1]).toBe(drawn.width - QUIET_ZONE);
  });
});
