import { describe, expect, it } from "vitest";
import { dashStringToDuffs, dexAmountProblem, normalizeDecimalInput, receiveInput } from "./amount";

describe("dex amount parsing", () => {
  it("accepts leading-decimal and standard DASH inputs", () => {
    expect(dashStringToDuffs(".1")).toBe(10_000_000);
    expect(dashStringToDuffs(" .00000001 ")).toBe(1);
    expect(dashStringToDuffs("0.1")).toBe(10_000_000);
    expect(dashStringToDuffs("1.")).toBe(100_000_000);
    expect(dashStringToDuffs("1.5")).toBe(150_000_000);
  });

  it("rejects zero, negative, malformed, and over-precision DASH inputs", () => {
    for (const bad of ["", ".", "0", "0.0", ".0", "-.1", "-1", ".123456789", "1.2.3", "1e3"]) {
      expect(dashStringToDuffs(bad), bad).toBeNull();
    }
  });

  it("normalizes positive external asset amounts", () => {
    expect(normalizeDecimalInput(".1")).toBe("0.1");
    expect(normalizeDecimalInput(" .005 ")).toBe("0.005");
    expect(normalizeDecimalInput("25.")).toBe("25");
    expect(normalizeDecimalInput("0.01")).toBe("0.01");
    for (const bad of ["", ".", "0", ".0", "0.00", "-0.5", "1e2", "abc"]) {
      expect(normalizeDecimalInput(bad), bad).toBeNull();
    }
  });

  it("fits an estimate to the receive token without rounding up or losing precision", () => {
    expect(receiveInput("32.30512399", 6)).toBe("32.305123");
    expect(receiveInput("0.00000099", 6)).toBe("");
    expect(receiveInput("10.98", 0)).toBe("10");
    expect(receiveInput("0.123456789012345678", 18)).toBe("0.123456789012345678");
  });

  it("says what is wrong with a typed swap amount", () => {
    const cases: [string, number, ReturnType<typeof dexAmountProblem>][] = [
      ["", 8, null],
      ["   ", 8, null],
      ["1.5", 8, null],
      [".1", 8, null],
      ["1.", 8, null],
      ["0.00000001", 8, null],
      ["5.123456", 6, null],
      ["abc", 8, "notNumber"],
      [".", 8, "notNumber"],
      ["1.2.3", 8, "notNumber"],
      ["1e3", 8, "notNumber"],
      ["-abc", 8, "notNumber"],
      ["1,5", 8, null],
      [",5", 8, null],
      ["1,000", 8, "comma"],
      ["1,000.5", 6, "comma"],
      ["1.000,5", 6, "comma"],
      ["0.000000001", 8, "tooManyDecimals"],
      ["5.1234567", 6, "tooManyDecimals"],
      ["0", 8, "notPositive"],
      ["0.0", 8, "notPositive"],
      [".0", 8, "notPositive"],
      ["-1", 8, "notPositive"],
      ["-0.5", 6, "notPositive"],
    ];
    for (const [text, decimals, want] of cases) {
      expect(dexAmountProblem(text, decimals), `${text} (${decimals})`).toBe(want);
    }
  });
});
