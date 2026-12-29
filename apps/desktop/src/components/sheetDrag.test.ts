import { describe, expect, it } from "vitest";
import { dismissed, DISMISS_FRACTION, FLICK_VELOCITY, sheetOffset } from "./sheetDrag";

describe("a sheet's drag", () => {
  it("follows the finger down when the sheet may close, and resists upward", () => {
    expect(sheetOffset(120, true)).toBe(120);
    expect(sheetOffset(-100, true)).toBeLessThan(0);
    expect(sheetOffset(-100, true)).toBeGreaterThan(-100);
  });

  it("only gives a little either way when the sheet is held open", () => {
    expect(sheetOffset(200, false)).toBeLessThan(60);
    expect(sheetOffset(200, false)).toBeGreaterThan(0);
  });

  it("closes past a third of the height or on a downward flick, and springs back otherwise", () => {
    expect(dismissed(500 * DISMISS_FRACTION + 1, 0, 500)).toBe(true);
    expect(dismissed(100, 0, 500)).toBe(false);
    expect(dismissed(40, FLICK_VELOCITY + 0.1, 500)).toBe(true);
    expect(dismissed(10, 2, 500)).toBe(false);
    expect(dismissed(100, -1, 500)).toBe(false);
  });
});
