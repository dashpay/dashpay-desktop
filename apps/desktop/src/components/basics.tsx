// Small building blocks (UX-SPEC §3.1): icons, the Dash glyph and wordmark, AmountText (C10),
// chips and the network capsule (C20) and DashButton (C14). Styles are in styles/app.css and read only --dw-* tokens.

import type { CSSProperties, ReactNode } from "react";
import { useAppearance } from "../app/theme";
import type { NetworkInfo } from "../api/generated/types";
import { useT } from "../i18n";
import { useCompact } from "../app/layout";
import { iconFiles, vectorMasks, VECTOR_ICONS, type IconFiles, type UsedIcon } from "./icons";
import { VectorBadge, VectorIcon, type VectorName } from "./icons/vector";

export function Icon({ id, size, className }: { id: UsedIcon; size: number; className?: string }) {
  const appearance = useAppearance();
  const compact = useCompact();
  const vector = compact && id !== "dashCurrency" && id !== "dashLogo" ? VECTOR_ICONS[id] : null;
  if (vector) {
    const look = vector.badgeFrom !== undefined && size >= vector.badgeFrom ? "tint" : vector.look;
    if (look === "plain") return <VectorIcon name={vector.glyph} size={size} className={className} />;
    return <VectorBadge name={vector.glyph} look={look} tone={vector.tone ?? "accent"} size={size} className={className} />;
  }
  const files: IconFiles = iconFiles[id];
  const src = appearance === "dark" && files.dark ? files.dark : files.light;
  return <img className={className} src={src} width={size} height={size} alt="" aria-hidden="true" draggable={false} />;
}

/** A drawn glyph on a tinted circle (`className` sets the circle) in a window; on a phone the same
 * destination as a tinted badge from the vector set, like the icons above. */
export function GlyphIcon({ vector, size, className, children }: { vector: VectorName; size: number; className: string; children: ReactNode }) {
  if (useCompact()) return <VectorBadge name={vector} look="tint" tone="accent" size={size} className={className} />;
  return (
    <span className={className} aria-hidden="true">
      <svg viewBox="0 0 24 24">{children}</svg>
    </span>
  );
}

/** The Dash wordmark as a template, tinted by the `.dash-logo` rule's colour. */
export function DashLogo({ className }: { className: string }) {
  const style = { "--logo-url": `url("${iconFiles.dashLogo.light}")`, "--logo-vector": `url("${vectorMasks.dashLogo}")` } as CSSProperties;
  return <span className={`dash-logo ${className}`} style={style} role="img" aria-label="Dash" />;
}

/** The orange capsule naming a non-mainnet network (Overview hero, lock screen). */
export function NetworkCapsule({ network, testId }: { network: NetworkInfo; testId?: string }) {
  const t = useT();
  if (network.kind === "mainnet") return null;
  return (
    <span className="network-capsule" data-testid={testId}>
      {(network.kind === "devnet" ? network.dirName : t(`network.${network.kind}`)).toLocaleUpperCase(t.language.tag)}
    </span>
  );
}

export function EyeIcon({ hidden }: { hidden: boolean }) {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true" className="toolbar-icon">
      <path d="M2 10s3-5.5 8-5.5S18 10 18 10s-3 5.5-8 5.5S2 10 2 10Z" />
      <circle cx="10" cy="10" r="2.5" />
      {hidden && <path d="M3 17 17 3" />}
    </svg>
  );
}

/** The Dash currency glyph, a template image tinted with the text colour. */
export function Glyph({ factor = 1 }: { factor?: number }) {
  const style = { "--glyph-url": `url("${iconFiles.dashCurrency.light}")`, "--glyph-vector": `url("${vectorMasks.dashCurrency}")`, "--glyph-factor": factor } as CSSProperties;
  return <span className="glyph" style={style} aria-hidden="true" />;
}

export function VisuallyHidden({ children }: { children: ReactNode }) {
  return <span className="sr-only">{children}</span>;
}

/** The glyph stands for a whole Dash only: any smaller unit is written out by its name. */
const GLYPH_UNITS: ReadonlySet<string> = new Set(["DASH", "tDASH"]);
export const drawsGlyph = (unitName: string) => GLYPH_UNITS.has(unitName);

/**
 * `[sign][number]` then the Dash glyph (DASH/tDASH) or a space and the unit name. The view
 * never formats numbers; callers pass the formatted string. The unit name is always spoken
 * and copied, so testnet units stay visible to assistive technology (UX-SPEC §5.1). The amount
 * is a left-to-right isolate, so a right-to-left window keeps its sign before the digits.
 */
export function AmountText({
  text,
  unitName,
  glyph = true,
  glyphFactor = 0.7,
  className,
  title,
  minor = "",
  testId,
}: {
  text: string;
  unitName: string;
  glyph?: boolean;
  glyphFactor?: number;
  className?: string;
  title?: string;
  /** Digits that follow `text`, drawn smaller (the hero's decimals past the second). */
  minor?: string;
  testId?: string;
}) {
  return (
    <span className={`amount ${className ?? ""}`} dir="ltr" title={title} data-testid={testId}>
      <span className="amount-number">
        {text}
        {minor && <span className="amount-minor">{minor}</span>}
      </span>
      {glyph && drawsGlyph(unitName) ? (
        <>
          <Glyph factor={glyphFactor} />
          <VisuallyHidden> {unitName}</VisuallyHidden>
        </>
      ) : (
        <span className="amount-unit"> {unitName}</span>
      )}
    </span>
  );
}

export type Tone = "info" | "warning" | "danger";

/** `quiet`: an ordinary state (InstantSend) a phone's list leaves out, where only the unusual shows. */
export function Chip({ tone = "info", quiet = false, children }: { tone?: Tone; quiet?: boolean; children: ReactNode }) {
  return <span className={`chip chip-${tone}${quiet ? " chip-quiet" : ""}`}>{children}</span>;
}

export { DashButton, SlotLabel, type ButtonSize, type ButtonStyle } from "./button";
