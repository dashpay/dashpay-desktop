import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { exact, floorWithUnit, format, formatAmount, formatWithUnit, masked, MINUS, short, shortDuffs, THIN_SP, trimDecimals, type Unit } from "./amount";

// The dash-qt oracle vectors rust/crates/dw-units is tested against.
const vectors = JSON.parse(readFileSync(resolve(__dirname, "../../../../testdata/amount_format.json"), "utf8"));
const unit = (u: string) => u as Unit;

describe("dash-qt golden vectors (testdata/amount_format.json)", () => {
  it("format", () => {
    for (const v of vectors.format) {
      expect(format(unit(v.unit), v.amount, v.plus, v.separators, v.justify), JSON.stringify(v)).toBe(v.out);
    }
    expect(vectors.format.length).toBe(1440);
  });

  it("format_with_unit", () => {
    for (const v of vectors.format_with_unit) {
      expect(formatWithUnit(unit(v.unit), v.amount, v.plus, v.separators, v.network), JSON.stringify(v)).toBe(v.out);
    }
  });

  it("floor_with_unit", () => {
    for (const v of vectors.floor_with_unit) {
      expect(floorWithUnit(unit(v.unit), v.amount, v.plus, v.separators, v.digits, v.network), JSON.stringify(v)).toBe(v.out);
    }
  });

  it("format_amount", () => {
    for (const v of vectors.format_amount) {
      expect(formatAmount(unit(v.unit), v.amount, v.signed, v.truncate, v.network), JSON.stringify(v)).toBe(v.out);
    }
  });
});

describe("UX-SPEC §5.2 styles", () => {
  it("exact keeps every significant duff and at least two decimals", () => {
    expect(exact(20_000_000, false)).toBe("0.20");
    expect(exact(3_039_698_287, false)).toBe("30.39698287");
    expect(exact(-50_000_226, true)).toBe(`${MINUS}0.50000226`);
    expect(exact(125_000_000, true)).toBe("+1.25");
    expect(exact(0, true)).toBe("0.00");
    expect(exact(1_234_567_800_000_000, false)).toBe("12 345 678.00");
  });

  it("trims only after the decimal mark", () => {
    expect(trimDecimals("100")).toBe("100");
    expect(trimDecimals("1.10000000")).toBe("1.10");
  });

  it("short: two decimals from one coin, four below, cut toward zero and trimmed", () => {
    expect(short(3_219_698_287, false)).toBe("32.19");
    expect(short(3_219_998_287, false)).toBe("32.19");
    expect(short(3_019_698_287, false)).toBe("30.19");
    expect(short(99_999_500_000, false)).toBe(`999.99`);
    expect(short(113_733_920, false)).toBe("1.13");
    expect(short(99_999_999, false)).toBe("0.9999");
    expect(short(125_000_000, true)).toBe("+1.25");
    expect(short(100_000_000, false)).toBe("1.00");
    expect(short(25_000_000, false)).toBe("0.25");
    expect(short(25_000_226, false)).toBe("0.25");
    expect(short(12_345_678, false)).toBe("0.1234");
    expect(short(-20_000_000, true)).toBe(`${MINUS}0.20`);
    expect(short(0, false)).toBe("0.00");
    expect(short(1_234_567_800_000_000, false)).toBe(`12${THIN_SP}345${THIN_SP}678.00`);
  });

  // The figures table (owner's ruling, 2026-12-13): every row, today → the short and exact forms.
  it.each([
    [0, "0.00", "0.00"],
    [20_000_000, "0.20", "0.20"],
    [565_000_000, "5.65", "5.65"],
    [71_561_845, "0.7156", "0.71561845"],
    [1_704_698_287, "17.04", "17.04698287"],
    [100_226, "0.001", "0.00100226"],
    [10_000, "0.0001", "0.0001"],
    [226, "\u2066<0.0001\u2069", "0.00000226"],
    [-226, "\u2066\u2212\u2060<0.0001\u2069", "\u22120.00000226"],
    [-100_000_000, "\u22121.00", "\u22121.00"],
    [99_999_999, "0.9999", "0.99999999"],
  ])("%i duffs: short %s, exact %s", (duffs, s, e) => {
    expect(short(duffs, false)).toBe(s);
    expect(exact(duffs, false)).toBe(e);
  });

  it("short never shows a non-zero amount as zero, nor an 8-decimal tail", () => {
    expect(short(1, false)).toBe("\u2066<0.0001\u2069");
    expect(short(9_999, false)).toBe("\u2066<0.0001\u2069");
    expect(short(25_026, false)).toBe("0.0002");
    expect(short(226, true)).toBe("\u2066+\u2060<0.0001\u2069");
  });

  it("short takes a chosen precision, and a unit's own decimals", () => {
    expect(short(3_219_698_287, false, "DASH", 5)).toBe("32.19698");
    expect(short(3_219_698_287, false, "DASH", 8)).toBe("32.19698287");
    expect(short(3_200_000_000, false, "DASH", 8)).toBe("32.00");
    expect(short(226, false, "DASH", 8)).toBe("0.00000226");
    expect(short(226, false, "DASH", 5)).toBe("\u2066<0.00001\u2069");
    expect(short(3_219_698_287, false, "duffs")).toBe(`3${THIN_SP}219${THIN_SP}698${THIN_SP}287`);
    expect(short(3_219_698_287, false, "uDASH")).toBe(`32${THIN_SP}196${THIN_SP}982.87`);
    expect(short(3_219_698_287, false, "mDASH")).toBe(`32${THIN_SP}196.98`);
    expect(short(-5, true, "duffs")).toBe(`${MINUS}5`);
  });

  it("exact keeps every duff, trimmed to two decimals, in every unit", () => {
    expect(exact(25_000_000, false)).toBe("0.25");
    expect(exact(125_000_000, true)).toBe("+1.25");
    expect(exact(3_219_698_287, false, "mDASH")).toBe(`32${THIN_SP}196.98287`);
    expect(exact(3_219_698_287, false, "uDASH")).toBe(`32${THIN_SP}196${THIN_SP}982.87`);
    expect(exact(-3_219_698_287, true, "duffs")).toBe(`${MINUS}3${THIN_SP}219${THIN_SP}698${THIN_SP}287`);
  });

  it("the dash-qt format keeps its hyphen-minus: only drawn figures change", () => {
    expect(format("DASH", -20_000_000, false, "standard", false)).toBe("-0.20000000");
    expect(exact(-20_000_000, false)).toBe(`${MINUS}0.20`);
  });

  it("masks with the floored width", () => {
    expect(masked()).toBe("#.##");
  });
});

describe("shortDuffs", () => {
  it("is the amount the short form shows, the dropped digits dropped, never rounded up; a bound keeps the whole amount", () => {
    expect(short(109_800_000, false)).toBe("1.09");
    expect(shortDuffs(109_800_000)).toBe(109_000_000);
    expect(shortDuffs(-109_800_000)).toBe(-109_000_000);
    expect(shortDuffs(1_234_567)).toBe(1_230_000);
    expect(shortDuffs(1)).toBe(1);
    expect(shortDuffs(-226)).toBe(-226);
    expect(shortDuffs(109_800_000, "DASH", 3)).toBe(109_800_000);
    expect(shortDuffs(12_345, "duffs")).toBe(12_345);
  });
});
