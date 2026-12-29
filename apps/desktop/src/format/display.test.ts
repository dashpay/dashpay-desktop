// The display settings applied to amounts (U-04 D4): QT-139/QT-152's unit everywhere at once,
// QT-020/QT-036's decimal digits on the hero and breakdown.

import { describe, expect, it } from "vitest";
import type { NetworkInfo } from "../api/generated/types";
import { THIN_SP as T } from "./amount";
import { display } from "./display";

const TESTNET: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const MAINNET: NetworkInfo = { kind: "mainnet", dirName: "mainnet", unitName: "DASH" };
const AMOUNT = 125_000_000;

describe("display unit", () => {
  it("QT139_QT152_everyAmountIsInTheDisplayUnit", () => {
    const shown = (unit: "dash" | "milliDash" | "microDash" | "duffs") => display({ unit, decimalDigits: 2 }, TESTNET);
    expect([shown("dash").full(AMOUNT), shown("milliDash").full(AMOUNT), shown("microDash").full(AMOUNT), shown("duffs").full(AMOUNT)]).toEqual([
      "1.25000000",
      "1250.00000",
      `1${T}250${T}000.00`,
      `125${T}000${T}000`,
    ]);
    expect(shown("milliDash").exact(-AMOUNT, true)).toBe("\u22121250.00");
    expect(["dash", "milliDash", "microDash", "duffs"].map((u) => shown(u as "dash").name)).toEqual(["tDASH", "mtDASH", "μtDASH", "tduffs"]);
    expect(display({ unit: "milliDash", decimalDigits: 2 }, MAINNET).withUnit(AMOUNT)).toBe("1250.00 mDASH");
  });

  it("DEC1058_exactNeverTruncates", () => {
    const d = display({ unit: "dash", decimalDigits: 2 }, MAINNET);
    expect([999_819, 1_000_000, 100_000_000, 1_234_567_890, 0].map((n) => d.exact(n))).toEqual(["0.00999819", "0.01", "1.00", "12.3456789", "0.00"]);
    expect(d.exact(129_999_999)).toBe("1.29999999");
    expect(display({ unit: "milliDash", decimalDigits: 2 }, MAINNET).exact(999_819)).toBe("9.99819");
    // The digits preference has no setting any more: a saved one does not lengthen the mask.
    expect(display({ unit: "dash", decimalDigits: 4 }, TESTNET).masked()).toBe("#.##");
    expect(display({ unit: "duffs", decimalDigits: 2 }, TESTNET).masked()).toBe("#");
  });

  it("amount fields name the unit they parse", () => {
    expect(display({ unit: "dash", decimalDigits: 2 }, TESTNET)).toMatchObject({ placeholder: "0.00", invalidAmount: "Enter an amount in DASH, for example 0.25." });
    expect(display({ unit: "duffs", decimalDigits: 2 }, TESTNET)).toMatchObject({ placeholder: "0", invalidAmount: "Enter an amount in duffs, for example 25000." });
  });

  it("QT036_exactIgnoresDecimalPlaces: every setting, every unit, shows every non-zero digit and no zeros after", () => {
    for (const unit of ["dash", "milliDash", "microDash", "duffs"] as const)
      for (const places of [2, 3, 4, 5, 6, 7, 8]) {
        const d = display({ unit, decimalDigits: places }, MAINNET);
        const least = display({ unit, decimalDigits: 2 }, MAINNET);
        for (const duffs of [999_819, 1, 100_000_000, 1_234_567_890, 0, 129_999_999]) {
          const shown = d.exact(duffs);
          const number = (text: string) => Number(text.replace(/\s/g, ""));
          expect(number(shown), `${unit} ${places} ${duffs}`).toBe(number(d.full(duffs)));
          expect(shown, `${unit} ${places} ${duffs}`).toBe(least.exact(duffs));
          expect(shown, `${unit} ${places} ${duffs}`).not.toMatch(/\.\d{2,}0$/);
        }
      }
    const eight = display({ unit: "dash", decimalDigits: 8 }, MAINNET);
    expect([100_000_000, 999_819, 1].map((n) => eight.exact(n))).toEqual(["1.00", "0.00999819", "0.00000001"]);
  });
});


describe("shortened amounts (W4)", () => {
  const phone = (decimalDigits = 2) => display({ unit: "dash", decimalDigits }, TESTNET, true);

  it("a window writes every amount as a phone does", () => {
    for (const unit of ["dash", "milliDash", "microDash", "duffs"] as const)
      for (const decimalDigits of [2, 5, 8]) {
        const [desk, hand] = [false, true].map((onPhone) => display({ unit, decimalDigits }, TESTNET, onPhone));
        for (const duffs of [0, 1, 226, 227_670, 10_227_670, 25_000_000, 1_752_431_721, 1_919_471_665])
          expect([desk.brief(duffs), desk.exact(duffs), desk.withUnit(duffs), desk.briefWithUnit(duffs), desk.briefTotal(duffs, duffs)]).toEqual([
            hand.brief(duffs), hand.exact(duffs), hand.withUnit(duffs), hand.briefWithUnit(duffs), hand.briefTotal(duffs, duffs),
          ]);
      }
    expect(display({ unit: "dash", decimalDigits: 2 }, TESTNET, false).shortens).toBe(false);
  });

  it("a total beside its fee keeps the fee in sight whatever its size", () => {
    expect(phone().brief(227_670)).toBe("0.0022");
    expect(phone().briefTotal(10_227_670, 10_000_000)).toBe("0.1022");
    expect(phone().briefTotal(500_227_670, 500_000_000)).toBe("5.0022");
    expect(phone().briefTotal(10_000_226, 10_000_000)).toBe("0.10");
    expect(phone(8).briefTotal(10_000_226, 10_000_000)).toBe("0.10000226");
  });

  it("a total never reads less than an amount finer than four decimals", () => {
    expect(phone().briefTotal(319_999_774, 319_999_548)).toBe("3.19999774");
    expect(phone().briefTotal(12_345_904, 12_345_678)).toBe("0.12345904");
    // The fee comes out of the amount: the total is the amount typed.
    expect(phone().briefTotal(10_000_226, 10_000_226)).toBe("0.10000226");
    expect(phone().briefTotal(10_000_000, 10_000_000)).toBe("0.10");
  });

  it("shortens balances and keeps payments exact, trimmed", () => {
    expect(phone().brief(3_219_698_287)).toBe("32.19");
    expect(phone().brief(-12_345_678, true)).toBe("\u22120.1234");
    expect(phone().brief(-226, true)).toBe("\u2066\u2212\u2060<0.0001\u2069");
    expect(phone().briefWithUnit(226)).toBe("\u2066<0.0001\u2069 tDASH");
    expect(phone().exact(25_000_000)).toBe("0.25");
    expect(phone().exact(25_000_226)).toBe("0.25000226");
    expect(phone().exact(226)).toBe("0.00000226");
    expect(phone().shortens).toBe(true);
  });

  it("a chosen precision is kept; 8 shows every duff and nothing is shortened", () => {
    expect(phone(5).brief(3_219_698_287)).toBe("32.19698");
    expect(phone(8).brief(3_219_698_287)).toBe("32.19698287");
    expect(phone(8).shortens).toBe(false);
  });
});

describe("a phone's hidden amount", () => {
  it("is dots, whatever the unit; a window keeps dash-qt's #.##", () => {
    expect(display({ unit: "dash", decimalDigits: 2 }, TESTNET, true).masked()).toBe("••••");
    expect(display({ unit: "duffs", decimalDigits: 2 }, TESTNET, true).masked()).toBe("••••");
    expect(display({ unit: "dash", decimalDigits: 2 }, TESTNET, false).masked()).toBe("#.##");
  });
});

describe("withUnit", () => {
  it("keeps every duff without padding zeros", () => {
    const phone = display({ unit: "dash", decimalDigits: 2 }, TESTNET, true);
    expect(phone.withUnit(20_000_000)).toBe("0.20 tDASH");
    expect(phone.withUnit(20_000_123)).toBe("0.20000123 tDASH");
  });
});

describe("briefParts", () => {
  it("shows Home's rows cut down at the total's decimals, and the total as the rows shown added up", () => {
    const phone = display({ unit: "dash", decimalDigits: 2 }, TESTNET, true);
    // The iOS judge's Home: Dash 7.8711 and Shielded 1.1373392 with 0.0116 on its way to it.
    const split = phone.briefParts(787_110_000 + 113_733_920 + 1_160_000, [787_110_000, 113_733_920 + 1_160_000]);
    expect(split.parts).toEqual([
      { text: "7.87", duffs: 787_000_000 },
      { text: "1.14", duffs: 114_000_000 },
    ]);
    expect(split.total).toEqual({ text: "9.01", duffs: 901_000_000 });
    expect(phone.briefParts(787_110_000 + 113_733_920, [787_110_000, 113_733_920]).total.text).toBe("9.00");
    expect(phone.briefParts(60_000_000, [40_004_000, 19_996_000])).toEqual({
      total: { text: "0.5999", duffs: 59_990_000 },
      parts: [
        { text: "0.40", duffs: 40_000_000 },
        { text: "0.1999", duffs: 19_990_000 },
      ],
    });
    expect(phone.briefParts(165_010_000, [100_000, 125_000_000, 39_910_000])).toEqual({
      total: { text: "1.64", duffs: 164_000_000 },
      parts: [
        { text: "\u2066<0.01\u2069", duffs: 0 },
        { text: "1.25", duffs: 125_000_000 },
        { text: "0.39", duffs: 39_000_000 },
      ],
    });
    expect(phone.briefParts(201_000_000, [100_500_000, 100_500_000])).toEqual({ total: { text: "2.00", duffs: 200_000_000 }, parts: [{ text: "1.00", duffs: 100_000_000 }, { text: "1.00", duffs: 100_000_000 }] });
    // Dust alone is never zero.
    expect(phone.briefParts(5_000, [5_000]).total).toEqual({ text: "\u2066<0.0001\u2069", duffs: 5_000 });
    expect(phone.briefParts(0, [0]).total).toEqual({ text: "0.00", duffs: 0 });
  });
});

describe("shownDuffs", () => {
  it("is the figure brief shows on a phone, so a currency figure beside it is of that; the whole amount in a window", () => {
    const phone = display({ unit: "dash", decimalDigits: 2 }, TESTNET, true);
    expect(phone.brief(109_800_000)).toBe("1.09");
    expect(phone.shownDuffs(109_800_000)).toBe(109_000_000);
    expect(display({ unit: "dash", decimalDigits: 4 }, TESTNET, true).shownDuffs(109_876_543)).toBe(109_870_000);
    expect(display({ unit: "dash", decimalDigits: 2 }, TESTNET, false).shownDuffs(109_800_000)).toBe(109_800_000);
  });
});
