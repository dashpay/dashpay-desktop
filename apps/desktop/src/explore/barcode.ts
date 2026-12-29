// Code 128, for the gift card barcodes a cashier scans (CTX's `code128` cards, PiggyCards' `code-128`
// links). Content of digits only, of even length, uses code set C (two digits a symbol); anything
// else in printable ASCII uses code set B. QR codes are drawn from dw-uri's matrix (components/qr).

/** Each symbol's bar and space widths in modules (bar first); 103–105 start A/B/C, 106 stop. */
const PATTERNS = (
  "212222 222122 222221 121223 121322 131222 122213 122312 132212 221213 221312 231212 112232 122132 122231 113222 " +
  "123122 123221 223211 221132 221231 213212 223112 312131 311222 321122 321221 312212 322112 322211 212123 212321 " +
  "232121 111323 131123 131321 112313 132113 132311 211313 231113 231311 112133 112331 132131 113123 113321 133121 " +
  "313121 211331 231131 213113 213311 213131 311123 311321 331121 312113 312311 332111 314111 221411 431111 111224 " +
  "111422 121124 121421 141122 141221 112214 112412 122114 122411 142112 142211 241211 221114 413111 241112 134111 " +
  "111242 121142 121241 114212 124112 124211 411212 421112 421211 212141 214121 412121 111143 111341 131141 114113 " +
  "114311 411113 411311 113141 114131 311141 411131 211412 211214 211232 2331112"
).split(" ");

const START_B = 104;
const START_C = 105;
const STOP = 106;
/** Modules of white each side: a scanner needs at least ten. */
export const QUIET_ZONE = 10;

/** The symbol values for `content`, start and check symbol included; `null` when Code 128 B/C cannot
 * hold it. */
export function code128Values(content: string): number[] | null {
  if (content.length === 0 || content.length > 80) return null;
  let values: number[];
  if (/^(\d\d)+$/.test(content)) {
    values = [START_C];
    for (let i = 0; i < content.length; i += 2) values.push(Number(content.slice(i, i + 2)));
  } else if (/^[\x20-\x7e]+$/.test(content)) {
    values = [START_B, ...Array.from(content, (c) => c.charCodeAt(0) - 32)];
  } else {
    return null;
  }
  const check = values.reduce((sum, v, i) => sum + v * Math.max(i, 1), 0) % 103;
  return [...values, check, STOP];
}

/** The bars as `[x, width]` in modules, after the quiet zone; and the total width with both zones. */
export function code128Bars(content: string): { bars: [number, number][]; width: number } | null {
  const values = code128Values(content);
  if (!values) return null;
  const bars: [number, number][] = [];
  let x = QUIET_ZONE;
  for (const v of values) {
    const widths = PATTERNS[v];
    for (let i = 0; i < widths.length; i++) {
      const w = Number(widths[i]);
      if (i % 2 === 0) bars.push([x, w]);
      x += w;
    }
  }
  return { bars, width: x + QUIET_ZONE };
}

/** Every pattern is 11 modules wide, the stop 13 (it ends with a two-module bar): checked by the tests. */
export const patternWidths = () => PATTERNS.map((p) => [...p].reduce((s, c) => s + Number(c), 0));
