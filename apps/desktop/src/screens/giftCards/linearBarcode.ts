/** The 1D barcode formats `encodeLinear` draws. */
export type LinearFormat = "code128" | "code128a" | "itf" | "code39" | "ean13" | "upca";

const LINEAR_FORMATS: readonly string[] = ["code128", "code128a", "itf", "code39", "ean13", "upca"];

const CODE128 = (
  "212222 222122 222221 121223 121322 131222 122213 122312 132212 221213 " +
  "221312 231212 112232 122132 122231 113222 123122 123221 223211 221132 " +
  "221231 213212 223112 312131 311222 321122 321221 312212 322112 322211 " +
  "212123 212321 232121 111323 131123 131321 112313 132113 132311 211313 " +
  "231113 231311 112133 112331 132131 113123 113321 133121 313121 211331 " +
  "231131 213113 213311 213131 311123 311321 331121 312113 312311 332111 " +
  "314111 221411 431111 111224 111422 121124 121421 141122 141221 112214 " +
  "112412 122114 122411 142112 142211 241211 221114 413111 241112 134111 " +
  "111242 121142 121241 114212 124112 124211 411212 421112 421211 212141 " +
  "214121 412121 111143 111341 131141 114113 114311 411113 411311 113141 " +
  "114131 311141 411131 211412 211214 211232 2331112"
).split(" ");
const START_A = 103;
const START_B = 104;
const START_C = 105;
const CODE_B = 100;
const CODE_C = 99;
const STOP = 106;

const CODE39_CHARS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%*";
const CODE39 = [
  0x034, 0x121, 0x061, 0x160, 0x031, 0x130, 0x070, 0x025, 0x124, 0x064, 0x109, 0x049, 0x148, 0x019, 0x118,
  0x058, 0x00d, 0x10c, 0x04c, 0x01c, 0x103, 0x043, 0x142, 0x013, 0x112, 0x052, 0x007, 0x106, 0x046, 0x016,
  0x181, 0x0c1, 0x1c0, 0x091, 0x190, 0x0d0, 0x085, 0x184, 0x0c4, 0x0a8, 0x0a2, 0x08a, 0x02a, 0x094,
];

const ITF = ["nnwwn", "wnnnw", "nwnnw", "wwnnn", "nnwnw", "wnwnn", "nwwnn", "nnnww", "wnnwn", "nwnwn"];

const EAN_L = ["0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011", "0110111", "0001011"];
const EAN_PARITY = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"];

/** Whether `format` is a 1D barcode format that `encodeLinear` can draw. */
export function isLinearFormat(format: string | null | undefined): format is LinearFormat {
  return format != null && LINEAR_FORMATS.includes(format);
}

/** The bar modules left to right (true = dark), without quiet zones; null when `value` can't be encoded in `format` (bad characters, bad length, bad check digit). */
export function encodeLinear(format: LinearFormat, value: string): boolean[] | null {
  switch (format) {
    case "code128":
      return code128(value);
    case "code128a":
      return code128a(value);
    case "code39":
      return code39(value);
    case "itf":
      return itf(value);
    case "ean13":
      return /^\d{12,13}$/.test(value) ? ean13(value) : null;
    case "upca":
      return /^\d{11,12}$/.test(value) ? ean13(`0${value}`) : null;
  }
}

function pushWidths(out: boolean[], widths: string): void {
  for (let i = 0; i < widths.length; i++) {
    for (let w = Number(widths[i]); w > 0; w--) out.push(i % 2 === 0);
  }
}

function code128Symbols(symbols: number[]): boolean[] {
  const check = symbols.reduce((sum, s, i) => sum + s * Math.max(i, 1), 0) % 103;
  const out: boolean[] = [];
  for (const s of [...symbols, check, STOP]) pushWidths(out, CODE128[s]);
  return out;
}

function code128a(value: string): boolean[] | null {
  if (value.length === 0) return null;
  const symbols = [START_A];
  for (let i = 0; i < value.length; i++) {
    const c = value.charCodeAt(i);
    if (c > 95) return null;
    symbols.push(c < 32 ? c + 64 : c - 32);
  }
  return code128Symbols(symbols);
}

function code128(value: string): boolean[] | null {
  if (value.length === 0 || !/^[\x20-\x7e]*$/.test(value)) return null;
  const digitRun = (from: number) => {
    let end = from;
    while (end < value.length && value[end] >= "0" && value[end] <= "9") end++;
    return end - from;
  };
  const firstRun = digitRun(0);
  let setC = firstRun >= 4 && firstRun % 2 === 0;
  const symbols = [setC ? START_C : START_B];
  let i = 0;
  while (i < value.length) {
    const run = digitRun(i);
    if (setC) {
      if (run >= 2) {
        symbols.push(Number(value.slice(i, i + 2)));
        i += 2;
        continue;
      }
      symbols.push(CODE_B);
      setC = false;
    } else if (run >= 4 && run % 2 === 0) {
      symbols.push(CODE_C);
      setC = true;
    } else {
      symbols.push(value.charCodeAt(i) - 32);
      i++;
    }
  }
  return code128Symbols(symbols);
}

function code39(value: string): boolean[] | null {
  if (/[^\x20-\x7e]/.test(value)) return null;
  const upper = value.toUpperCase();
  if (upper.length === 0 || upper.includes("*")) return null;
  const out: boolean[] = [];
  for (const ch of `*${upper}*`) {
    const index = CODE39_CHARS.indexOf(ch);
    if (index < 0) return null;
    if (out.length > 0) out.push(false);
    let widths = "";
    for (let bit = 8; bit >= 0; bit--) widths += (CODE39[index] >> bit) & 1 ? "3" : "1";
    pushWidths(out, widths);
  }
  return out;
}

function itf(value: string): boolean[] | null {
  if (!/^(\d\d)+$/.test(value)) return null;
  const out: boolean[] = [];
  pushWidths(out, "1111");
  for (let i = 0; i < value.length; i += 2) {
    const bars = ITF[Number(value[i])];
    const spaces = ITF[Number(value[i + 1])];
    let widths = "";
    for (let k = 0; k < 5; k++) widths += (bars[k] === "w" ? "3" : "1") + (spaces[k] === "w" ? "3" : "1");
    pushWidths(out, widths);
  }
  pushWidths(out, "311");
  return out;
}

function ean13(value: string): boolean[] | null {
  const digits = [...value].map(Number);
  const check = (10 - (digits.slice(0, 12).reduce((sum, d, i) => sum + d * (i % 2 ? 3 : 1), 0) % 10)) % 10;
  if (digits.length === 13 && digits[12] !== check) return null;
  if (digits.length === 12) digits.push(check);
  const invert = (bits: string) => [...bits].map((b) => (b === "1" ? "0" : "1")).join("");
  let bits = "101";
  for (let i = 1; i <= 6; i++) {
    const l = EAN_L[digits[i]];
    bits += EAN_PARITY[digits[0]][i - 1] === "L" ? l : [...invert(l)].reverse().join("");
  }
  bits += "01010";
  for (let i = 7; i <= 12; i++) bits += invert(EAN_L[digits[i]]);
  bits += "101";
  return [...bits].map((b) => b === "1");
}
