import jsQR from "jsqr";
import { describe, expect, it } from "vitest";
import type { QrMatrix } from "../api/generated/types";
import { alignmentSquares, markedMatrix, markSpan, withMarkCleared } from "./qr";

/** The code as a scanner sees it: 4-module quiet zone, `scale` pixels a module, and the mark's disc
 * drawn `disc` (dark: the worst case, a mark a camera reads as ink). */
function pixels(m: QrMatrix, scale: number, disc: "light" | "dark") {
  const side = (m.size + 8) * scale;
  const data = new Uint8ClampedArray(side * side * 4).fill(255);
  const span = markSpan(m.size);
  const c = span ? 4 + (span.from + span.to) / 2 : 0;
  const r = span ? (span.to - span.from) / 2 - 0.4 : -1;
  for (let py = 0; py < side; py++)
    for (let px = 0; px < side; px++) {
      const x = Math.floor(px / scale) - 4;
      const y = Math.floor(py / scale) - 4;
      const inCode = x >= 0 && y >= 0 && x < m.size && y < m.size;
      let dark = inCode && m.modules[y * m.size + x];
      if (disc === "dark" && Math.hypot(px / scale - c, py / scale - c) <= r) dark = true;
      if (dark) data.fill(0, (py * side + px) * 4, (py * side + px) * 4 + 3);
    }
  return { data, side };
}

/** The same picture seen at an angle: a keystone, the top `k` narrower than the bottom. */
function keystone({ data, side }: { data: Uint8ClampedArray; side: number }, k: number) {
  const out = new Uint8ClampedArray(data.length).fill(255);
  const c = side / 2;
  for (let y = 0; y < side; y++) {
    const scale = 1 + k * (0.5 - y / side);
    for (let x = 0; x < side; x++) {
      const sx = Math.round(c + (x - c) * scale);
      if (sx < 0 || sx >= side) continue;
      const from = (y * side + sx) * 4;
      out.set(data.subarray(from, from + 4), (y * side + x) * 4);
    }
  }
  return { data: out, side };
}

const TEXTS = [
  "dash:yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf",
  "dash:yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf?amount=1.5&label=Coffee%20for%20two&message=Thanks%21&user=alice",
  "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2",
  `dash:yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf?label=${"Café ".repeat(20)}`,
  // The user's own DashPay code: too long for a marked level-H code, so drawn at level M.
  "dashpay://user?id=4EfA9Jrvv3nnCFdSf7fad598vE9c4f5u6Q3wYJ4iSeF&username=alice",
  "dashpay://user?id=4EfA9Jrvv3nnCFdSf7fad598vE9c4f5u6Q3wYJ4iSeF&username=averylongusernamew",
];

describe("the phone's marked QR code", () => {
  for (const text of TEXTS)
    for (const disc of ["light", "dark"] as const)
      it(`reads back with the mark ${disc}: ${text.slice(0, 32)}…`, () => {
        const m = withMarkCleared(markedMatrix(text, true));
        const { data, side } = pixels(m, 4, disc);
        expect(jsQR(data, side, side)?.data).toBe(text);
      });

  for (const text of TEXTS)
    it(`held at an angle, reads back wherever the plain code does: ${text.slice(0, 32)}…`, () => {
      const read = (m: QrMatrix, k: number) => {
        const seen = keystone(pixels(m, 4, "dark"), k);
        return jsQR(seen.data, seen.side, seen.side)?.data ?? null;
      };
      let read_any = false;
      for (const k of [0.04, 0.07, 0.1]) {
        if (read(markedMatrix(text, true), k) === null) continue;
        read_any = true;
        expect(read(withMarkCleared(markedMatrix(text, true)), k), `keystone ${k}`).toBe(text);
      }
      expect(read_any).toBe(true);
    });

  it("a Dash address's code carries the mark: an odd square of about a fifth of the side, centred", () => {
    const m = markedMatrix(TEXTS[0]);
    const span = markSpan(m.size)!;
    expect(span).not.toBeNull();
    expect((span.to - span.from) % 2).toBe(1);
    expect(span.from).toBe(m.size - span.to);
    expect(((span.to - span.from) / m.size) ** 2).toBeLessThan(0.06);
    expect(withMarkCleared(m).modules[Math.floor(m.size / 2) * m.size + Math.floor(m.size / 2)]).toBe(false);
  });

  it("never covers an alignment pattern, at any size a payment link can take", () => {
    const sizes = new Set<number>();
    for (let n = 1; n <= 760; n += 7) sizes.add(markedMatrix("x".repeat(n)).size);
    expect(Math.max(...sizes)).toBeGreaterThanOrEqual(45);
    for (const size of sizes) {
      const span = markSpan(size);
      if (!span) continue;
      for (const q of alignmentSquares(size)) {
        const overlaps = q.x < span.to && q.x + 5 > span.from && q.y < span.to && q.y + 5 > span.from;
        expect(overlaps, `size ${size}: alignment at ${q.x},${q.y} under the mark ${span.from}–${span.to}`).toBe(false);
      }
    }
    // Version 7 has an alignment pattern in its very centre: no mark at all.
    expect(markSpan(45)).toBeNull();
    // A DashPay link that needs version 7 at level H keeps level H unmarked, unless a lower level
    // is allowed: then it is drawn at M, with its mark.
    expect(markSpan(markedMatrix(TEXTS[4]).size)).toBeNull();
    expect(markSpan(markedMatrix(TEXTS[4], true).size)).not.toBeNull();
    // From version 2 a code has its alignment patterns where the table says.
    expect(alignmentSquares(25)).toEqual([{ x: 16, y: 16 }]);
  }, 20_000);
});
