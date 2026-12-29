import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { code128Bars } from "../../explore/barcode";
import { giftQrMatrix } from "./Barcode";
import { expiryText, extraLabel, linkParts, preferredPick, RedeemCard, scannable } from "./RedeemCard";

/** Reads drawn Code 128 bars back the way a scanner does: module runs, six per symbol, against
 * the standard table (from widths, not from our own encoder's values). */
function readCode128(drawn: { bars: [number, number][]; width: number }): string | null {
  const runs: number[] = [];
  for (let i = 0; i < drawn.bars.length; i++) {
    const [x, w] = drawn.bars[i];
    runs.push(w);
    const next = drawn.bars[i + 1];
    if (next) runs.push(next[0] - (x + w));
  }
  const TABLE = "212222 222122 222221 121223 121322 131222 122213 122312 132212 221213 221312 231212 112232 122132 122231 113222 123122 123221 223211 221132 221231 213212 223112 312131 311222 321122 321221 312212 322112 322211 212123 212321 232121 111323 131123 131321 112313 132113 132311 211313 231113 231311 112133 112331 132131 113123 113321 133121 313121 211331 231131 213113 213311 213131 311123 311321 331121 312113 312311 332111 314111 221411 431111 111224 111422 121124 121421 141122 141221 112214 112412 122114 122411 142112 142211 241211 221114 413111 241112 134111 111242 121142 121241 114212 124112 124211 411212 421112 421211 212141 214121 412121 111143 111341 131141 114113 114311 411113 411311 113141 114131 311141 411131 211412 211214 211232".split(" ");
  const values: number[] = [];
  for (let i = 0; i + 6 <= runs.length - 7; i += 6) values.push(TABLE.indexOf(runs.slice(i, i + 6).join("")));
  if (values.some((v) => v < 0)) return null;
  const [start, ...rest] = values;
  const check = rest.pop()!;
  if (values.slice(0, -1).reduce((s, v, i) => s + v * Math.max(i, 1), 0) % 103 !== check) return null;
  if (start === 105) return rest.map((v) => String(v).padStart(2, "0")).join("");
  if (start === 104) return rest.map((v) => String.fromCharCode(v + 32)).join("");
  return null;
}

describe("a bought card at the till", () => {
  it("draws what the provider names, else the number as bars or a QR", () => {
    expect(scannable("123", { format: "qr", content: "X" })).toEqual({ fixed: { format: "qr", content: "X" } });
    expect(scannable("FIXTURE-1", null)).toEqual({ value: "FIXTURE-1", code128: true });
    // A format this app cannot draw: its content as bars or a QR.
    expect(scannable(null, { format: "pdf417", content: "6006491234" })).toEqual({ value: "6006491234", code128: true });
    expect(scannable(null, null)).toBeNull();
    expect(scannable("café", null)).toEqual({ value: "café", code128: false });
  });

  it("splits a seller's text at its web addresses", () => {
    const parts = (text: string, links: string[]) => linkParts(text, links).map((p) => (p.link ? `[${p.text}]` : p.text));
    expect(parts("https://example.com/terms", ["https://example.com/terms"])).toEqual(["[https://example.com/terms]"]);
    expect(parts("Visit www.a.com, or www.a.com/help.", ["www.a.com", "www.a.com/help"])).toEqual(["Visit ", "[www.a.com]", ", or ", "[www.a.com/help]", "."]);
    expect(parts("Visit www.a.com or mail help@www.a.com.", ["www.a.com"])).toEqual(["Visit ", "[www.a.com]", " or mail help@www.a.com."]);
    expect(parts("Show the code.", [])).toEqual(["Show the code."]);
  });

  it("starts on the QR when the instructions ask for one", () => {
    expect(preferredPick("Cashier, please scan QR Code.", true)).toBe("qr");
    expect(preferredPick("Redeem at checkout.", true)).toBe("code128");
    expect(preferredPick(null, false)).toBe("qr");
  });

  it("draws bars that read back to the card's number, digits and text alike", () => {
    for (const value of ["6006491234567890", "FIXTURE-GIFT-CODE", "AB12-34cd"]) expect(readCode128(code128Bars(value)!)).toBe(value);
  });

  it("prints a format it re-draws, and lists every extra the provider sent, one line each", () => {
    const html = renderToStaticMarkup(
      createElement(RedeemCard, {
        code: "FIXTURE-CARD",
        codeLabel: "Card code",
        pin: null,
        pinLabel: "PIN",
        claimHost: null,
        barcode: { format: "other", content: "FIXTURE-SCAN-9" },
        extras: [
          { label: "Expires", value: "2030-01-31" },
          { label: "Security code", value: "FIX-77" },
        ],
      }),
    );
    expect(html).toContain('data-format="code128"');
    expect(html).toMatch(/class="gift-barcode-text">FIXTURE-SCAN-9</);
    expect(html).toContain('data-testid="gift-redeem-redrawn"');
    expect(html.match(/data-testid="gift-extra-field"/g)).toHaveLength(2);
    expect(html).toContain("Security code");
    expect(html).toContain("FIX-77");
  });

  it("draws nothing for content too long for a QR code, rather than failing", () => {
    expect(giftQrMatrix("FIXTURE".repeat(1000))).toBeNull();
    expect(giftQrMatrix("FIXTURE-CTX-CODE")).not.toBeNull();
  });

  it("draws no code for a number too long for a QR code (and so for bars), and still shows the number", () => {
    const html = renderToStaticMarkup(
      createElement(RedeemCard, { code: "7".repeat(3000), codeLabel: "Card code", pin: null, pinLabel: "PIN", claimHost: null, instructions: "Scan the QR code." }),
    );
    expect(html).not.toContain('data-testid="gift-redeem-code"');
    expect(html).not.toContain('data-testid="gift-redeem-switch"');
    expect(html).toContain('data-testid="gift-redeem-number"');
  });

  it("writes a provider's ISO expiry as a date, anything else as sent", () => {
    expect(expiryText("2031-12-31T23:59:59.000Z")).toMatch(/2031/);
    expect(expiryText("2031-12-31T23:59:59.000Z")).not.toContain("T23");
    expect(expiryText("Never expires")).toBe("Never expires");
  });

  it("says in one line that a PDF417 card's code is redrawn, and nothing for a code drawn as named", () => {
    const card = (barcode: { format: "pdf417" | "qr"; content: string }) =>
      renderToStaticMarkup(createElement(RedeemCard, { code: "FIXTURE-1", codeLabel: "Card code", pin: null, pinLabel: "PIN", claimHost: null, barcode }));
    expect(card({ format: "pdf417", content: "FIXTURE-1" })).toMatch(/data-testid="gift-redeem-redrawn"[^>]*>Redrawn from the card(’|'|&#x27;)s PDF417 code\.</);
    expect(card({ format: "qr", content: "FIXTURE-1" })).not.toContain("gift-redeem-redrawn");
  });

  it("reads a provider's bare field name as words, and leaves a written label as sent", () => {
    expect(extraLabel("expiry_date")).toBe("Expiry date");
    expect(extraLabel("security code")).toBe("Security code");
    expect(extraLabel("Answer")).toBe("Answer");
    expect(extraLabel("PIN 2")).toBe("PIN 2");
    expect(extraLabel("pin")).toBe("PIN");
    expect(extraLabel("card_cvv")).toBe("Card CVV");
  });
});
