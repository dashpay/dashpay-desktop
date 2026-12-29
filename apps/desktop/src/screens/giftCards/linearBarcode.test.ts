import { describe, expect, it } from "vitest";
import { encodeLinear, isLinearFormat } from "./linearBarcode";

const bits = (modules: boolean[] | null) => modules?.map((m) => (m ? "1" : "0")).join("") ?? null;

const fromWidths = (...symbols: string[]) =>
  symbols
    .map((widths) => [...widths].map((w, i) => (i % 2 === 0 ? "1" : "0").repeat(Number(w))).join(""))
    .join("");

const L = ["0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011", "0110111", "0001011"];
const R = L.map((code) => [...code].map((b) => (b === "1" ? "0" : "1")).join(""));
const G = R.map((code) => [...code].reverse().join(""));
const PARITY = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"];

function decodeEan13(modules: boolean[] | null): string | null {
  const s = bits(modules);
  if (s?.length !== 95 || !s.startsWith("101") || s.slice(45, 50) !== "01010" || !s.endsWith("101")) return null;
  let digits = "";
  let parity = "";
  for (let i = 0; i < 6; i++) {
    const code = s.slice(3 + i * 7, 10 + i * 7);
    const l = L.indexOf(code);
    const g = G.indexOf(code);
    if (l < 0 && g < 0) return null;
    digits += l >= 0 ? l : g;
    parity += l >= 0 ? "L" : "G";
  }
  for (let i = 0; i < 6; i++) {
    const r = R.indexOf(s.slice(50 + i * 7, 57 + i * 7));
    if (r < 0) return null;
    digits += r;
  }
  const first = PARITY.indexOf(parity);
  return first < 0 ? null : `${first}${digits}`;
}

describe("isLinearFormat", () => {
  it("accepts the 1D formats only", () => {
    for (const f of ["code128", "code128a", "itf", "code39", "ean13", "upca"]) expect(isLinearFormat(f)).toBe(true);
    for (const f of ["qr", "pdf417", "", null, undefined]) expect(isLinearFormat(f)).toBe(false);
  });
});

describe("code128", () => {
  it("encodes TEST in set B with start, check and stop", () => {
    expect(encodeLinear("code128", "TEST")).toHaveLength(79);
  });

  it("matches the PJJ123C reference widths (start B, check 55)", () => {
    expect(bits(encodeLinear("code128", "PJJ123C"))).toBe(
      fromWidths("211214", "313121", "112133", "112133", "123221", "223211", "221132", "131321", "311321", "2331112"),
    );
  });

  it("uses set C for an even run of digits", () => {
    const modules = bits(encodeLinear("code128", "1234567890123456"));
    expect(modules).toHaveLength(123);
    expect(modules?.slice(0, 11)).toBe(fromWidths("211232"));
  });

  it("switches to set C inside text for a run of 4+ digits", () => {
    expect(encodeLinear("code128", "AB123456")).toHaveLength(11 * (1 + 2 + 1 + 3 + 1) + 13);
    expect(encodeLinear("code128", "AB12345")).toHaveLength(11 * (1 + 2 + 1 + 1 + 2 + 1) + 13);
  });

  it("rejects control and non-ASCII characters", () => {
    expect(encodeLinear("code128", "A\tB")).toBeNull();
    expect(encodeLinear("code128", "café")).toBeNull();
    expect(encodeLinear("code128", "")).toBeNull();
  });
});

describe("code128a", () => {
  it("encodes uppercase and control characters with start A", () => {
    const modules = bits(encodeLinear("code128a", "AB\t1"));
    expect(modules).toHaveLength(11 * 6 + 13);
    expect(modules?.slice(0, 11)).toBe(fromWidths("211412"));
  });

  it("rejects lowercase", () => {
    expect(encodeLinear("code128a", "abc")).toBeNull();
  });
});

describe("code39", () => {
  it("has (chars + 2) * 16 - 1 modules at 1:3 and uppercases input", () => {
    const modules = encodeLinear("code39", "abc-12");
    expect(modules).toHaveLength((6 + 2) * 16 - 1);
    expect(modules).toEqual(encodeLinear("code39", "ABC-12"));
  });

  it("wraps the data in * start/stop", () => {
    const star = fromWidths("131131311");
    const s = bits(encodeLinear("code39", "A"));
    expect(s).toBe(`${star}0${fromWidths("311113113")}0${star}`);
  });

  it("rejects * and unsupported characters", () => {
    expect(encodeLinear("code39", "A*B")).toBeNull();
    expect(encodeLinear("code39", "A_B")).toBeNull();
  });
});

describe("itf", () => {
  it("interleaves digit pairs between the start and stop patterns", () => {
    const s = bits(encodeLinear("itf", "12"));
    expect(s).toBe(`1010${fromWidths("3113111133")}11101`);
  });

  it("rejects odd length and non-digits", () => {
    expect(encodeLinear("itf", "123")).toBeNull();
    expect(encodeLinear("itf", "12a4")).toBeNull();
    expect(encodeLinear("itf", "")).toBeNull();
  });
});

describe("ean13 and upca", () => {
  it("computes and verifies the EAN-13 check digit", () => {
    expect(encodeLinear("ean13", "400638133393")).toHaveLength(95);
    expect(decodeEan13(encodeLinear("ean13", "400638133393"))).toBe("4006381333931");
    expect(encodeLinear("ean13", "4006381333931")).toEqual(encodeLinear("ean13", "400638133393"));
    expect(encodeLinear("ean13", "4006381333932")).toBeNull();
  });

  it("computes and verifies the UPC-A check digit", () => {
    expect(encodeLinear("upca", "03600029145")).toHaveLength(95);
    expect(decodeEan13(encodeLinear("upca", "03600029145"))).toBe("0036000291452");
    expect(encodeLinear("upca", "036000291452")).toEqual(encodeLinear("upca", "03600029145"));
    expect(encodeLinear("upca", "036000291453")).toBeNull();
  });

  it("round-trips through a decoder", () => {
    expect(PARITY.slice(1).every((p) => p.replace(/L/g, "").length === 3)).toBe(true);
    for (const value of ["5901234123457", "9780201379624", "0012345678905", "6901234567892"]) {
      expect(decodeEan13(encodeLinear("ean13", value))).toBe(value);
    }
  });

  it("rejects letters and bad lengths", () => {
    expect(encodeLinear("ean13", "40063813339A")).toBeNull();
    expect(encodeLinear("ean13", "40063813339")).toBeNull();
    expect(encodeLinear("upca", "0360002914")).toBeNull();
  });
});

describe("code39 input", () => {
  it("refuses a character that only uppercases into the alphabet", () => {
    expect(encodeLinear("code39", "ß")).toBeNull();
    expect(encodeLinear("code39", "abc-12")).toEqual(encodeLinear("code39", "ABC-12"));
  });
});
