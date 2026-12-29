import { describe, expect, it } from "vitest";
import { figureBreak } from "./figureBreak";

const EN = { group: ",", decimal: "." };
const DE = { group: ".", decimal: "," };
const chars = (s: string) => s.length;

describe("figureBreak", () => {
  it("keeps a figure that fits on one line", () => {
    expect(figureBreak("184,467,440,737.09551615", 24, chars, EN)).toBeNull();
  });

  it("breaks after the latest thousands separator that fits, keeping the last group with the decimals", () => {
    const text = "184,467,440,737.09551615";
    expect(text.slice(0, figureBreak(text, 20, chars, EN)!)).toBe("184,467,440,");
    expect(text.slice(0, figureBreak(text, 12, chars, EN)!)).toBe("184,467,440,");
  });

  it("breaks after the decimal point when no thousands separator leaves both lines fitting", () => {
    const text = "1,844.6744073709551615";
    expect(text.slice(0, figureBreak(text, 19, chars, EN)!)).toBe("1,844.");
  });

  it("leaves no lone group on the first line while the decimal point gives a break that fits", () => {
    const text = "1,844.6744073709551615";
    expect(text.slice(0, figureBreak(text, 20, chars, EN)!)).toBe("1,844.");
    const short = "12,345.678901234567";
    expect(short.slice(0, figureBreak(short, 13, chars, EN)!)).toBe("12,345.");
  });

  it("takes a lone group only when nothing else fits", () => {
    const text = "1,844.6744073709551615";
    expect(text.slice(0, figureBreak(text, 20.5, (s) => (s === "1,844." ? 99 : s.length), EN)!)).toBe("1,");
  });

  it("gives no break when neither works, so the figure wraps wherever it must", () => {
    expect(figureBreak("1,844.6744073709551615", 10, chars, EN)).toBeNull();
    expect(figureBreak("18446744073709551615", 10, chars, EN)).toBeNull();
  });

  it("reads the locale's own separators", () => {
    const text = "184.467.440.737,09551615";
    expect(text.slice(0, figureBreak(text, 20, chars, DE)!)).toBe("184.467.440.");
    const short = "1.844,6744073709551615";
    expect(short.slice(0, figureBreak(short, 19, chars, DE)!)).toBe("1.844,");
  });
});
