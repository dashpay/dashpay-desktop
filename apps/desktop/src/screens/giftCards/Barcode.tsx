// A gift card's barcode, drawn here (Code 128 bars, or a QR code from qrcode-generator, as Receive
// draws its own): black on white whatever the theme. RedeemCard.tsx places it and its full-screen
// view for the cashier.

import qrcode from "qrcode-generator";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { GiftBarcode, QrMatrix } from "../../api/generated/types";
import { useCompact } from "../../app/layout";
import { QrCode } from "../../components/qr";
import { code128Bars } from "../../explore/barcode";
import { useT } from "../../i18n";
import "./barcode.css";

/** Whole device pixels per module that fit `room` CSS pixels: a scanner misreads bars whose
 * widths round unevenly. */
function moduleSize(room: number, modules: number): number {
  const dpr = window.devicePixelRatio || 1;
  return Math.max(1, Math.floor((room * dpr) / modules)) / dpr;
}

/** The width in CSS pixels of the box `ref` is put on, followed as it changes; 0 before layout. */
function useRoom<T extends HTMLElement>() {
  const box = useRef<T>(null);
  const [room, setRoom] = useState(0);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setRoom(el.clientWidth);
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(el);
    return () => observer?.disconnect();
  }, []);
  return [box, room] as const;
}

function Bars({ content, height }: { content: string; height: number }) {
  const t = useT();
  const drawn = code128Bars(content);
  const [box, room] = useRoom<HTMLSpanElement>();
  if (!drawn) return null;
  return (
    <span ref={box} className="gift-barcode-box">
      {room > 0 && (
        <svg
          className="gift-barcode-bars"
          width={Math.min(room, drawn.width * moduleSize(room, drawn.width))}
          height={height}
          viewBox={`0 0 ${drawn.width} ${height}`}
          preserveAspectRatio="none"
          role="img"
          aria-label={t("explore.barcode.label")}
          shapeRendering="crispEdges"
          data-testid="gift-barcode-bars"
        >
          <rect className="gift-barcode-ground" width={drawn.width} height={height} />
          {drawn.bars.map(([x, w]) => (
            <rect key={x} x={x} width={w} height={height} fill="currentColor" />
          ))}
        </svg>
      )}
    </span>
  );
}

/** `content` as a QR code at level M, its UTF-8 bytes in byte mode, drawn here (no round trip);
 * `null` when it is too long for a QR code. */
export function giftQrMatrix(content: string): QrMatrix | null {
  const q = qrcode(0, "M");
  let bytes = "";
  for (const b of new TextEncoder().encode(content)) bytes += String.fromCharCode(b);
  try {
    q.addData(bytes, "Byte");
    q.make();
  } catch {
    return null;
  }
  const size = q.getModuleCount();
  const modules: boolean[] = [];
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) modules.push(q.isDark(y, x));
  return { size, modules };
}

/** The QR of `content`, `size` CSS pixels square (its 4-module quiet zone included); or, given `most`,
 * as wide as its box allows up to that, each module whole device pixels. */
function Qr({ content, size, most }: { content: string; size?: number; most?: number }) {
  const t = useT();
  const matrix = useMemo(() => giftQrMatrix(content), [content]);
  const [box, room] = useRoom<HTMLSpanElement>();
  if (!matrix) return null;
  const code = (side: number) => <QrCode matrix={matrix} size={side} label={t("explore.barcode.label")} testId="gift-barcode-qr" />;
  if (most === undefined) return code(size!);
  const modules = matrix.size + 8;
  return (
    <span ref={box} className="gift-barcode-box">
      {room > 0 && code(modules * moduleSize(Math.min(room, most), modules))}
    </span>
  );
}

/** Whether this app can draw the barcode. */
export function drawable(b: GiftBarcode | null | undefined): b is GiftBarcode {
  return !!b && (b.format === "qr" || (b.format === "code128" && code128Bars(b.content) !== null));
}

export function Drawn({ barcode, large }: { barcode: GiftBarcode; large: boolean }) {
  const compact = useCompact();
  if (barcode.format === "qr")
    return compact ? <Qr key="phone" content={barcode.content} most={large ? 360 : 240} /> : <Qr key="window" content={barcode.content} size={large ? 260 : 168} />;
  return <Bars content={barcode.content} height={large ? (compact ? 160 : 140) : 88} />;
}
