// Every currency the rate sources quote DASH in gets a name and an intentional mark, even on a
// webview whose ICU knows neither (Android's trimmed data named ANG, AOA, AWG only by their codes).

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { currencyMark, currencyName, NAMED_CURRENCIES } from "./currencies";
import { isLocalCurrency, REGION_CURRENCY } from "./fiat";

const rates = resolve(import.meta.dirname, "../../../../rust/crates/dw-engine/tests/fixtures/rates");
const ctx = JSON.parse(readFileSync(resolve(rates, "ctx.json"), "utf8")) as { baseCurrency: string; quoteCurrency: string }[];
const bitpay = JSON.parse(readFileSync(resolve(rates, "bitpay.json"), "utf8")) as { data: { code: string }[] };
const quoted = [...new Set([...ctx.filter((r) => r.baseCurrency === "DASH").map((r) => r.quoteCurrency), ...bitpay.data.map((r) => r.code)])].filter(isLocalCurrency).sort();
const shared = ["ANG", "EUR", "XAF", "XCD", "XCG", "XOF", "XPF"];

const RealDisplayNames = Intl.DisplayNames;
/** A webview whose ICU names no currency and no region. */
function trimmedIcu() {
  (Intl as { DisplayNames: unknown }).DisplayNames = class {
    of() {
      return undefined;
    }
  };
}
afterEach(() => {
  (Intl as { DisplayNames: unknown }).DisplayNames = RealDisplayNames;
});

describe("currencies the sources quote", () => {
  it("lists only real money: no crypto, metals or units of account", () => {
    expect(quoted.length).toBeGreaterThan(150);
    for (const code of ["APE", "BCH", "BTC", "PAX", "SOL", "XAU", "XRP", "CLF", "XDR"]) expect(quoted, code).not.toContain(code);
  });

  it("holds every currency a region starts prices in", () => {
    const both = new Set(bitpay.data.map((r) => r.code).filter((code) => quoted.includes(code)));
    for (const [region, code] of Object.entries(REGION_CURRENCY)) expect(quoted, region).toContain(code);
    for (const region of ["RE", "JE", "GL", "LI", "GI", "VC", "NU"]) expect(both.has(REGION_CURRENCY[region]), region).toBe(true);
  });

  it("each has a name and a mark that is not a stray letter, with no help from the webview's ICU", () => {
    trimmedIcu();
    const bare: string[] = [];
    for (const code of quoted) {
      if (currencyName(code, "en") === code) bare.push(`${code}: name is its code`);
      // Windows marks every currency by its symbol, a letter where that is the symbol (R, Q, P).
      for (const os of ["ios", "android"] as const) {
        const mark = currencyMark(code, os);
        if (/^[A-Z]$/.test(mark.text)) bare.push(`${code} on ${os}: letter "${mark.text}"`);
      }
    }
    expect(bare).toEqual([]);
    expect(NAMED_CURRENCIES).toEqual(expect.arrayContaining(quoted));
    expect(currencyName("AOA", "en")).toBe("Angolan Kwanza");
    expect(currencyName("JEP", "en")).toBe("Jersey Pound");
  });

  it("a single country's currency shows its flag; a shared one its symbol; Windows the symbol always", () => {
    trimmedIcu();
    for (const code of quoted) expect(currencyMark(code, "android").kind, code).toBe(shared.includes(code) ? "symbol" : "flag");
    expect(currencyMark("AOA", "android")).toEqual({ kind: "flag", text: "🇦🇴" });
    expect(currencyMark("AWG", "ios")).toEqual({ kind: "flag", text: "🇦🇼" });
    expect(currencyMark("ANG", "ios")).toEqual({ kind: "symbol", text: "ƒ" });
    expect(currencyMark("EUR", "android")).toEqual({ kind: "symbol", text: "€" });
    expect(currencyMark("XOF", "android")).toEqual({ kind: "symbol", text: "CFA" });
    expect(currencyMark("XCG", "android")).toEqual({ kind: "symbol", text: "Cg" });
    expect(currencyMark("XPF", "android")).toEqual({ kind: "symbol", text: "CFP" });
    expect(currencyMark("USD", "windows")).toEqual({ kind: "symbol", text: "$" });
    // No symbol of its own: the generic currency sign, never the code again beside the code.
    expect(currencyMark("AED", "windows")).toEqual({ kind: "symbol", text: "¤" });
    for (const code of quoted) expect(currencyMark(code, "windows").kind, code).toBe("symbol");
  });

  it("names a currency in the app's language when the webview knows it", () => {
    expect(currencyName("USD", "de")).toBe("US-Dollar");
    expect(currencyName("EUR", "ar")).not.toBe("Euro");
  });
});
