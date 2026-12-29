import { useQrMatrix } from "../../api/queries";
import { QrCode } from "../../components/qr";
import { encodeLinear, isLinearFormat } from "./linearBarcode";

const QUIET = 10;
const HEIGHT = 60;
/** Whole pixels per module, so every bar keeps its exact width; 2 for long codes. */
const modulePixels = (width: number) => (width <= 136 ? 3 : 2);

/** A card's barcode for a shop's scanner: dark bars on a light ground in either appearance. A format the
 * wallet can't draw, or a value that doesn't fit it, draws nothing; the value is shown as text beside it. */
export function GiftBarcode({ value, format, label }: { value: string; format: string | null; label: string }) {
  const qr = useQrMatrix(format === "qr" ? value : undefined);
  if (format === "qr") {
    return qr.data ? <QrCode matrix={qr.data} size={168} label={label} testId="gift-barcode" /> : null;
  }
  const modules = isLinearFormat(format) ? encodeLinear(format, value) : null;
  if (!modules) return null;
  const width = modules.length + 2 * QUIET;
  let d = "";
  modules.forEach((dark, x) => {
    if (dark) d += `M${x + QUIET} 0h1v${HEIGHT}h-1z`;
  });
  return (
    <svg
      className="qr gift-barcode"
      viewBox={`0 0 ${width} ${HEIGHT}`}
      width={width * modulePixels(width)}
      height={72}
      preserveAspectRatio="none"
      role="img"
      aria-label={label}
      data-testid="gift-barcode"
      shapeRendering="crispEdges"
    >
      <rect className="qr-light" width={width} height={HEIGHT} />
      <path className="qr-dark" d={d} />
    </svg>
  );
}
