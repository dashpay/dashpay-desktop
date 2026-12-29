// A QR code drawn from dw-uri's module matrix (`qrMatrix`, level L): one SVG path, dark modules
// on a light square with the 4-module quiet zone scanners need, in either appearance. No centre
// badge: at level L it would break scanning (UX-SPEC §4.8). A phone draws `MarkedQrCode`
// instead: the same text at level H, which leaves room for the Dash mark in its centre.

import { useMemo } from "react";
import qrcode from "qrcode-generator";
import type { QrMatrix } from "../api/generated/types";
import { DASH_MARK } from "./icons/dashMark";

const QUIET = 4;

/** The dark modules as one path of 1×1 squares, offset by the quiet zone. */
export function qrPath(m: QrMatrix): string {
  let d = "";
  for (let y = 0; y < m.size; y++)
    for (let x = 0; x < m.size; x++) if (m.modules[y * m.size + x]) d += `M${x + QUIET} ${y + QUIET}h1v1h-1z`;
  return d;
}

export function QrCode({ matrix, size, label, testId }: { matrix: QrMatrix; size: number; label: string; testId?: string }) {
  const side = matrix.size + 2 * QUIET;
  return (
    <svg className="qr" width={size} height={size} viewBox={`0 0 ${side} ${side}`} role="img" aria-label={label} data-testid={testId} shapeRendering="crispEdges">
      <rect className="qr-light" width={side} height={side} />
      <path className="qr-dark" d={qrPath(matrix)} />
    </svg>
  );
}

export function QrPlaceholder({ size, label, testId, showLabel = false }: { size: number; label: string; testId?: string; showLabel?: boolean }) {
  return (
    <div className={showLabel ? "qr-placeholder qr-placeholder-labeled" : "qr-placeholder"} style={{ width: size, height: size }} role="status" data-testid={testId}>
      {showLabel ? (
        <>
          <span className="spinner" aria-hidden="true" />
          <span className="qr-placeholder-label">{label}</span>
        </>
      ) : (
        <span className="sr-only">{label}</span>
      )}
    </div>
  );
}

/** `text` at error correction level H (30% of the code may be lost), its UTF-8 bytes in byte mode,
 * as payment links are read. With `lower`, a text whose level-H code has an alignment pattern in its
 * centre (no room for the mark) is drawn at level M when that leaves room: the mark covers under 6%
 * of the code, within what M recovers (qrMarked.test.ts reads it back). Q never leaves room where H
 * does not. */
export function markedMatrix(text: string, lower = false): QrMatrix {
  const at = (level: "H" | "M") => {
    const q = qrcode(0, level);
    q.addData(String.fromCharCode(...new TextEncoder().encode(text)), "Byte");
    q.make();
    const size = q.getModuleCount();
    const modules: boolean[] = [];
    for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) modules.push(q.isDark(y, x));
    return { size, modules };
  };
  const high = at("H");
  if (markSpan(high.size) || !lower) return high;
  const m = at("M");
  return markSpan(m.size) ? m : high;
}

/** The centres of a code's alignment patterns, by version (ISO/IEC 18004 Annex E); every pair of
 * them is a pattern, except the three under the finder patterns. */
const ALIGNMENT: readonly (readonly number[])[] = [
  [], [], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34], [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50],
  [6, 30, 54], [6, 32, 58], [6, 34, 62], [6, 26, 46, 66], [6, 26, 48, 70], [6, 26, 50, 74], [6, 30, 54, 78],
  [6, 30, 56, 82], [6, 30, 58, 86], [6, 34, 62, 90], [6, 28, 50, 72, 94], [6, 26, 50, 74, 98], [6, 30, 54, 78, 102],
  [6, 28, 54, 80, 106], [6, 32, 58, 84, 110], [6, 30, 58, 86, 114], [6, 34, 62, 90, 118], [6, 26, 50, 74, 98, 122],
  [6, 30, 54, 78, 102, 126], [6, 26, 52, 78, 104, 130], [6, 30, 56, 82, 108, 134], [6, 34, 60, 86, 112, 138],
  [6, 30, 58, 86, 114, 142], [6, 34, 62, 90, 118, 146], [6, 30, 54, 78, 102, 126, 150], [6, 24, 50, 76, 102, 128, 154],
  [6, 28, 54, 80, 106, 132, 158], [6, 32, 58, 84, 110, 136, 162], [6, 26, 54, 82, 110, 138, 166], [6, 30, 58, 86, 114, 142, 170],
];

/** The alignment patterns' squares (5 × 5 modules) of a code `size` modules wide, by their top-left module. */
export function alignmentSquares(size: number): { x: number; y: number }[] {
  const at = ALIGNMENT[(size - 17) / 4] ?? [];
  const last = at.length - 1;
  const out: { x: number; y: number }[] = [];
  for (const [i, y] of at.entries())
    for (const [j, x] of at.entries()) if (!((i === 0 && j === 0) || (i === 0 && j === last) || (i === last && j === 0))) out.push({ x: x - 2, y: y - 2 });
  return out;
}

/** The modules a centred mark covers: an odd square near a fifth of the side (about 4% of the code,
 * well inside what level H restores), smaller where an alignment pattern would fall under it, and
 * none where even a small one would: a camera needs those patterns to read a code held at an angle. */
export function markSpan(size: number): { from: number; to: number } | null {
  const squares = alignmentSquares(size);
  for (let span = Math.max(5, Math.round(size * 0.2) | 1); span >= 5; span -= 2) {
    const from = (size - span) / 2;
    const to = from + span;
    if (squares.every((q) => q.x + 5 <= from || q.x >= to || q.y + 5 <= from || q.y >= to)) return { from, to };
  }
  return null;
}

/** The matrix with the mark's square left light. */
export function withMarkCleared(m: QrMatrix): QrMatrix {
  const span = markSpan(m.size);
  if (!span) return m;
  const { from, to } = span;
  return {
    size: m.size,
    modules: m.modules.map((dark, i) => {
      const x = i % m.size;
      const y = Math.floor(i / m.size);
      return dark && !(x >= from && x < to && y >= from && y < to);
    }),
  };
}

/** A payment code for another phone's camera: level H, the Dash mark in its centre, dark on white
 * in either appearance. */
/** `lowerLevel`: the mark matters more than level H's margin (the user's own DashPay code). */
export function MarkedQrCode({ text, label, testId, lowerLevel = false }: { text: string; label: string; testId?: string; lowerLevel?: boolean }) {
  const { matrix, path } = useMemo(() => {
    const m = withMarkCleared(markedMatrix(text, lowerLevel));
    return { matrix: m, path: qrPath(m) };
  }, [text, lowerLevel]);
  const side = matrix.size + 2 * QUIET;
  const { from, to } = markSpan(matrix.size) ?? { from: 0, to: 0 };
  const c = QUIET + (from + to) / 2;
  const r = (to - from) / 2 - 0.4;
  const markWidth = 2 * r * 0.56;
  const k = markWidth / DASH_MARK.width;
  return (
    <svg className="qr qr-marked" viewBox={`0 0 ${side} ${side}`} role="img" aria-label={label} data-testid={testId}>
      <rect className="qr-light" width={side} height={side} />
      <path className="qr-dark" d={path} shapeRendering="crispEdges" />
      <g className="qr-mark" aria-hidden="true" display={to > from ? undefined : "none"}>
        <circle cx={c} cy={c} r={r} className="qr-mark-disc" />
        <g transform={`translate(${c - markWidth / 2} ${c - (DASH_MARK.height * k) / 2}) scale(${k})`} className="qr-mark-d">
          {DASH_MARK.paths.map((d) => (
            <path key={d} d={d} />
          ))}
        </g>
      </g>
    </svg>
  );
}
