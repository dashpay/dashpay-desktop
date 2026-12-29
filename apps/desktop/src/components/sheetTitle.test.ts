import { describe, expect, it } from "vitest";
import { splitLastWords } from "./sheetTitle";

describe("splitLastWords", () => {
  it("sets the last two words of a title of three or more apart", () => {
    expect(splitLastWords("Target balance (DASH)", false)).toEqual(["Target ", "balance (DASH)"]);
    expect(splitLastWords("Pay without confirming up to", false)).toEqual(["Pay without confirming ", "up to"]);
    // A no-break space holds a word and its mark together: they are one.
    expect(splitLastWords("Conserver moins de sauvegardes automatiques\u00a0?", false)).toEqual(["Conserver moins de ", "sauvegardes automatiques\u00a0?"]);
  });
  it("leaves one or two words, and a text without spaces, as they are", () => {
    for (const title of ["Recovery phrase", "Language", "", "自動バックアップを減らしますか？"]) expect(splitLastWords(title, false)).toEqual([title, ""]);
  });
  it("cuts no direction isolate in two", () => {
    expect(splitLastWords("\u2066Target balance (DASH)\u2069", true)).toEqual(["\u2066Target balance (DASH)\u2069", ""]);
    expect(splitLastWords("إرسال إلى \u2066@bob\u2069 الآن", true)).toEqual(["إرسال إلى ", "\u2066@bob\u2069 الآن"]);
    expect(splitLastWords("\u2066DASH\u2069 إلى محفظة أخرى", true)).toEqual(["\u2066DASH\u2069 إلى ", "محفظة أخرى"]);
  });
  it("leaves a title whole whose words would change places", () => {
    // Right to left: a store's Latin name, alone or in a sentence. A name whole on one side of the cut is safe.
    expect(splitLastWords("Bean & Barrel Coffee", true)).toEqual(["Bean & Barrel Coffee", ""]);
    expect(splitLastWords("تصدير إلى Dash Core الآن", true)).toEqual(["تصدير إلى Dash Core الآن", ""]);
    expect(splitLastWords("تصدير إلى Dash Core", true)).toEqual(["تصدير إلى ", "Dash Core"]);
    // Left to right: a label with right-to-left words.
    expect(splitLastWords("Bean & Barrel Coffee", false)).toEqual(["Bean & ", "Barrel Coffee"]);
    expect(splitLastWords("متجر القهوة الكبير", false)).toEqual(["متجر القهوة الكبير", ""]);
    expect(splitLastWords("Pay קפה של דני", false)).toEqual(["Pay קפה של דני", ""]);
  });
  it("loses nothing, a trailing space included", () => {
    for (const title of ["Show your phrase ", "a  b  c", "Keep fewer automatic backups?"]) for (const rtl of [false, true]) expect(splitLastWords(title, rtl).join("")).toBe(title);
  });
});
