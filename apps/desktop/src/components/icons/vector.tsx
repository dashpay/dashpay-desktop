// The phone's vector icon set: one 24-unit grid, round caps and joins, drawn in `currentColor`.
// Every glyph is a stroke on that grid (a few `fill` parts are marked `is-fill`); the stroke width
// is optical, set inline from the size the icon is drawn at (vectorStroke), so a 20 px row glyph
// and a 28 px tab glyph read the same weight and no stylesheet can thin one out. icons.ts picks these over the raster set on a phone.
//
// To add one: draw it on the 24 grid inside 2.5…21.5, add it to GLYPHS, and use <VectorIcon name>.
// A coloured disc or tint around it (Home's shortcuts, history rows) is a `VectorBadge`.

import type { CSSProperties, ReactNode } from "react";

const dot = (x: number, y: number) => <circle className="is-fill" cx={x} cy={y} r="1.15" />;
const tile = (x: number, y: number, fill?: boolean) => <rect className={fill ? "is-fill" : undefined} x={x} y={y} width="6.5" height="6.5" rx="1.75" />;

export const GEAR =
  "M12.82 4.75 14.08 2.83 17.01 4.05 16.55 6.29 17.71 7.45 19.95 6.99 21.17 9.92 19.25 11.18 19.25 12.82 21.17 14.08 19.95 17.01 17.71 16.55 16.55 17.71 17.01 19.95 14.08 21.17 12.82 19.25 11.18 19.25 9.92 21.17 6.99 19.95 7.45 17.71 6.29 16.55 4.05 17.01 2.83 14.08 4.75 12.82 4.75 11.18 2.83 9.92 4.05 6.99 6.29 7.45 7.45 6.29 6.99 4.05 9.92 2.83 11.18 4.75Z";
const HOUSE = "M4 10.6 12 4l8 6.6v8.4a1.5 1.5 0 0 1-1.5 1.5H15v-5a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v5H5.5A1.5 1.5 0 0 1 4 19Z";
const PERSON_BODY = "M5 20c.7-3.7 3.4-5.6 7-5.6s6.3 1.9 7 5.6";
const ROWS = "M9 6.5h11M9 12h11M9 17.5h11";
const ROW_DOTS = (
  <>
    {dot(4.75, 6.5)}
    {dot(4.75, 12)}
    {dot(4.75, 17.5)}
  </>
);
const EYE = (
  <>
    <path d="M2.75 12S6.2 5.75 12 5.75 21.25 12 21.25 12 17.8 18.25 12 18.25 2.75 12 2.75 12Z" />
    <circle cx="12" cy="12" r="3" />
  </>
);

export const GLYPHS = {
  // the tab bar (outline, and the filled form a selected tab shows)
  home: <path d={HOUSE} />,
  homeFill: <path className="is-fill" d={HOUSE} />,
  activity: (
    <>
      <path d={ROWS} />
      {ROW_DOTS}
    </>
  ),
  activityFill: (
    <>
      <path className="is-bold" d={ROWS} />
      {ROW_DOTS}
    </>
  ),
  person: (
    <>
      <circle cx="12" cy="8.25" r="3.75" />
      <path d={PERSON_BODY} />
    </>
  ),
  personFill: (
    <>
      <circle className="is-fill" cx="12" cy="8.25" r="3.75" />
      <path className="is-fill" d={`${PERSON_BODY}Z`} />
    </>
  ),
  grid: (
    <>
      {tile(4, 4)}
      {tile(13.5, 4)}
      {tile(4, 13.5)}
      {tile(13.5, 13.5)}
    </>
  ),
  gridFill: (
    <>
      {tile(4, 4, true)}
      {tile(13.5, 4, true)}
      {tile(4, 13.5, true)}
      {tile(13.5, 13.5, true)}
    </>
  ),
  // money
  payments: <path d="M8.5 4.5V19m0 0L5 15.5M8.5 19l3.5-3.5M15.5 19.5V5m0 0L12 8.5M15.5 5 19 8.5" />,
  send: <path d="M12 21v-15m0 0-6 6m6-6 6 6" />,
  receive: <path d="M12 3v15m0 0-6-6m6 6 6-6" />,
  scan: <path d="M4 9V6.5A2.5 2.5 0 0 1 6.5 4H9m6 0h2.5A2.5 2.5 0 0 1 20 6.5V9m0 6v2.5a2.5 2.5 0 0 1-2.5 2.5H15m-6 0H6.5A2.5 2.5 0 0 1 4 17.5V15m3.5-3h9" />,
  transfer: <path d="M8 19V5m0 0L4.5 8.5M8 5l3.5 3.5M16 5v14m0 0 3.5-3.5M16 19l-3.5-3.5" />,
  swap: <path d="M4.5 8h15m0 0L16 4.5M19.5 8 16 11.5M19.5 16h-15m0 0L8 12.5M4.5 16 8 19.5" />,
  payContact: (
    <>
      <circle cx="9.5" cy="8.25" r="3.25" />
      <path d="M3.5 19.5c.6-3.3 2.9-5.1 6-5.1s5.4 1.8 6 5.1M15.5 9.5H21m-2.25-2.25L21 9.5l-2.25 2.25" />
    </>
  ),
  request: <path d="M12 3.5v10.5m-4.5-4.5L12 14l4.5-4.5M4.5 15.5V18a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-2.5" />,
  layers: <path d="M12 4 3.5 8.5 12 13l8.5-4.5ZM3.5 12.5 12 17l8.5-4.5M3.5 16.5 12 21l8.5-4.5" />,
  pencil: <path d="M4.5 19.5 5.5 15 15.8 4.7a2 2 0 0 1 2.8 0l.7.7a2 2 0 0 1 0 2.8L9 18.5Zm9.5-13 3.5 3.5" />,
  shuffle: <path d="M4 7.5h2.5c4.5 0 6.5 9 11 9H20m0 0-2.5-2.5M20 16.5 17.5 19M4 16.5h2.5c1.7 0 3-1.3 4.1-3.1m2.8-2.8c1.1-1.8 2.4-3.1 4.1-3.1H20m0 0L17.5 5M20 7.5 17.5 10" />,
  cross: <path d="M7 7l10 10M17 7 7 17" />,
  star: <path d="m12 4.2 2.4 4.9 5.4.8-3.9 3.8.9 5.4L12 16.6l-4.8 2.5.9-5.4-3.9-3.8 5.4-.8Z" />,
  list: (
    <>
      <path d="M9 7h10.5M9 12h10.5M9 17h10.5" />
      {dot(5, 7)}
      {dot(5, 12)}
      {dot(5, 17)}
    </>
  ),
  // the bars and rows
  bell: (
    <>
      <path d="M18 16.6v-5.3a6 6 0 0 0-12 0v5.3l-1.6 2h15.2Z" />
      <path d="M10 21h4" />
    </>
  ),
  eye: EYE,
  eyeOff: (
    <>
      {EYE}
      <path d="M4.5 4.5l15 15" />
    </>
  ),
  chevronRight: <path d="m9.5 5.5 6.5 6.5-6.5 6.5" />,
  chevronDown: <path d="m6 9.5 6 6 6-6" />,
  back: <path d="M15 4.5 7.5 12l7.5 7.5" />,
  arrowBack: <path d="M19.5 12h-15m6.5-6.5L4.5 12l6.5 6.5" />,
  check: <path d="m5 12.5 4.5 4.5L19 7.5" />,
  close: <path d="M6.5 6.5l11 11m0-11-11 11" />,
  plus: <path d="M12 5v14M5 12h14" />,
  more: (
    <>
      <circle cx="5.5" cy="12" r="1" />
      <circle cx="12" cy="12" r="1" />
      <circle cx="18.5" cy="12" r="1" />
    </>
  ),
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6" />
      <path d="m15 15 5 5" />
    </>
  ),
  external: <path d="M8 16 16 8M9.5 8H16v6.5" />,
  copy: (
    <>
      <rect x="8" y="8" width="12" height="12" rx="2" />
      <path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2" />
    </>
  ),
  warning: (
    <>
      <path d="M10.3 4.8 3.4 17a2 2 0 0 0 1.7 3h13.8a2 2 0 0 0 1.7-3L13.7 4.8a2 2 0 0 0-3.4 0Z" />
      <path d="M12 9.5v4" />
      {dot(12, 16.6)}
    </>
  ),
  settings: (
    <>
      <path d={GEAR} />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  security: <path d="M12 3.5 5 6.3v5.2c0 4.3 2.9 7.6 7 9 4.1-1.4 7-4.7 7-9V6.3l-7-2.8Zm-3 8.6 2.2 2.2 4-4.2" />,
  help: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M9.6 9.6a2.5 2.5 0 1 1 3.5 2.3c-.7.3-1.1.9-1.1 1.6v.3" />
      {dot(12, 16.7)}
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 11v5.5" />
      {dot(12, 7.9)}
    </>
  ),
  tools: <path d="M14.5 5.5a3.5 3.5 0 0 0-4.6 4.4L4.5 15.3a1.6 1.6 0 0 0 2.2 2.2l5.4-5.4a3.5 3.5 0 0 0 4.4-4.6l-2.2 2.2-2-.4-.4-2 2.6-1.8Z" />,
  lock: (
    <>
      <rect x="5.5" y="10.5" width="13" height="9.5" rx="2" />
      <path d="M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5" />
    </>
  ),
  sync: <path d="M19 12a7 7 0 0 1-12.2 4.7M5 12a7 7 0 0 1 12.2-4.7M17.5 4v3.5H14M6.5 20v-3.5H10" />,
  chat: <path d="M5 6.5A2.5 2.5 0 0 1 7.5 4h9A2.5 2.5 0 0 1 19 6.5v7a2.5 2.5 0 0 1-2.5 2.5H11l-4 3.5V16a2 2 0 0 1-2-2Z" />,
  flag: <path d="M6 20.5v-16m0 1h10.5l-2 3.5 2 3.5H6" />,
  globe: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="M4 12h16M12 4c2.2 2.2 3.2 5 3.2 8s-1 5.8-3.2 8c-2.2-2.2-3.2-5-3.2-8s1-5.8 3.2-8Z" />
    </>
  ),
  code: <path d="m8.5 8-4 4 4 4m7-8 4 4-4 4M13.5 5.5l-3 13" />,
  coinJoin: (
    <>
      <circle cx="9.5" cy="12" r="5" />
      <circle cx="14.5" cy="12" r="5" />
    </>
  ),
  explore: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="m15.4 8.6-2.2 4.6-4.6 2.2 2.2-4.6Z" />
    </>
  ),
  masternodes: (
    <>
      <rect x="4.5" y="4.5" width="15" height="6" rx="1.5" />
      <rect x="4.5" y="13.5" width="15" height="6" rx="1.5" />
      {dot(8, 7.5)}
      {dot(8, 16.5)}
    </>
  ),
  walletConnect: <path d="M6.5 9a7.8 7.8 0 0 1 11 0M4 12.4l2.8 2.8 2.8-2.8 2.4 2.4 2.4-2.4 2.8 2.8 2.8-2.8" />,
  marketplace: <path d="M4.5 9.5 6 5h12l1.5 4.5M4.5 9.5h15M4.5 9.5v9a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-9M9.5 19.5v-5h5v5" />,
  wallet: (
    <>
      <path d="M4.5 7.5a2 2 0 0 1 2-2h11v3M4.5 7.5v10a2 2 0 0 0 2 2h13v-11h-13a2 2 0 0 1-2-1Z" />
      {dot(16, 14)}
    </>
  ),
  backup: <path d="M12 20a8 8 0 1 0-8-8m0 0-2.5-2.5M4 12l2.5-2.5M12 8v4l2.8 1.8" />,
  sliders: <path d="M5 7h8m3 0h3M5 17h3m3 0h8M13 5v4M8 15v4" />,
  console: <path d="M4.5 6.5a2 2 0 0 1 2-2h11a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2ZM8 10l2.5 2L8 14m4.5 0H16" />,
  peers: (
    <>
      <circle cx="12" cy="6.5" r="2" />
      <circle cx="6" cy="17.5" r="2" />
      <circle cx="18" cy="17.5" r="2" />
      <path d="M11 8.3 7 15.7m6-7.4 4 7.4M8 17.5h8" />
    </>
  ),
  addressBook: <path d="M6.5 4.5h11v15h-11a1.5 1.5 0 0 1-1.5-1.5V6a1.5 1.5 0 0 1 1.5-1.5Zm2.5 0v15m3.5-10h3" />,
  signVerify: <path d="M5 19l1-4L15.5 5.5l3 3L9 18l-4 1Zm8.5-11.5 3 3M12 19h7" />,
  document: <path d="M7 4.5h7l4 4v11H7ZM14 4.5v4h4M9.5 13h6m-6 3h4" />,
  giftCard: <path d="M4 9.5h16v3H4ZM5.5 12.5h13v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1ZM12 9.5v11M12 9.5C10.6 6.3 7 5.6 7 7.6c0 1.4 2.4 1.9 5 1.9Zm0 0c1.4-3.2 5-3.9 5-1.9 0 1.4-2.4 1.9-5 1.9Z" />,
  store: <path d="M3.5 9.5h17l-1.7 9.3a1.5 1.5 0 0 1-1.5 1.2H6.7a1.5 1.5 0 0 1-1.5-1.2ZM8.5 9.5l2.5-5.5M15.5 9.5 13 4M9 13.5v3M12 13.5v3M15 13.5v3" />,
  atm: (
    <>
      <rect x="3.5" y="4" width="17" height="10.5" rx="2" />
      <path d="M7 14.5v5.5h10v-5.5M9.5 9.25h5" />
    </>
  ),
  buyDash: (
    <>
      <rect x="3" y="5.5" width="18" height="13" rx="2.25" />
      <path d="M3 10h18M6.5 14.75h4" />
    </>
  ),
  key: (
    <>
      <circle cx="7.75" cy="12" r="3.75" />
      <path d="M11.5 12h9m-3 0v3m3-3v2.5" />
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5V12l3 2" />
    </>
  ),
  pin: (
    <>
      <rect x="3" y="6.5" width="18" height="11" rx="2.5" />
      {dot(8, 12)}
      {dot(12, 12)}
      {dot(16, 12)}
    </>
  ),
  faceId: <path d="M4 8.5V6a2 2 0 0 1 2-2h2.5M15.5 4H18a2 2 0 0 1 2 2v2.5M20 15.5V18a2 2 0 0 1-2 2h-2.5M8.5 20H6a2 2 0 0 1-2-2v-2.5M9 9v1.5M15 9v1.5M12 9v4h-1M9.25 16c1.6 1.1 3.9 1.1 5.5 0" />,
  fingerprint: <path d="M6.2 7.2A7.5 7.5 0 0 1 19.5 12c0 1.6-.2 3.2-.6 4.7M4.6 15.4c.6-1.1.9-2.2.9-3.4M8.6 19.2c1-2.2 1.4-4.6 1.4-7.2a2 2 0 0 1 4 0c0 2.8-.4 5.4-1.3 7.8M16.3 15.2c-.3 1.6-.8 3.1-1.4 4.4" />,
  appearance: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path className="is-fill" d="M12 3.5a8.5 8.5 0 0 1 0 17Z" />
    </>
  ),
  decimals: (
    <>
      <rect x="3" y="6.5" width="6.5" height="11" rx="3.25" />
      {dot(12, 16.5)}
      <rect x="14.5" y="6.5" width="6.5" height="11" rx="3.25" />
    </>
  ),
  cash: (
    <>
      <rect x="2.5" y="6" width="19" height="12" rx="2" />
      <circle cx="12" cy="12" r="2.75" />
      <path d="M6 9.5v5m12-5v5" />
    </>
  ),
  fileIn: <path d="M12 3.5v10.5m-4-4 4 4 4-4M4.5 15.5V19a1.5 1.5 0 0 0 1.5 1.5h12a1.5 1.5 0 0 0 1.5-1.5v-3.5" />,
  fileOut: <path d="M12 14V3.5m-4 4 4-4 4 4M4.5 15.5V19a1.5 1.5 0 0 0 1.5 1.5h12a1.5 1.5 0 0 0 1.5-1.5v-3.5" />,
  coins: (
    <>
      <ellipse cx="12" cy="7" rx="6.5" ry="2.5" />
      <path d="M5.5 7v5c0 1.4 2.9 2.5 6.5 2.5s6.5-1.1 6.5-2.5V7M5.5 12v5c0 1.4 2.9 2.5 6.5 2.5s6.5-1.1 6.5-2.5v-5" />
    </>
  ),
  /** The generic currency sign (¤): Settings ▸ Currency. */
  currency: (
    <>
      <circle cx="12" cy="12" r="5" />
      <path d="M5.5 5.5l2.9 2.9m7.2 7.2 2.9 2.9M18.5 5.5l-2.9 2.9m-7.2 7.2-2.9 2.9" />
    </>
  ),
  mail: <path d="M5.5 5.5h13a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2ZM4 7l8 6 8-6" />,
  /** An adhesive bandage: Tools ▸ Repair, apart from Tools' wrench. */
  bandage: (
    <>
      <path d="M3.9 15.3 15.3 3.9a3.3 3.3 0 0 1 4.8 4.8L8.7 20.1a3.3 3.3 0 0 1-4.8-4.8Z" />
      <path d="M10.5 12h.01M12 10.5h.01M13.5 12h.01M12 13.5h.01" />
    </>
  ),
} satisfies Record<string, ReactNode>;

export type VectorName = keyof typeof GLYPHS;

/** The stroke a glyph drawn at `size` px gets, in grid units: optical sizes, a touch heavier as the
 * glyph grows (1.5 px at 16, 1.7 at 20, 1.85 at 24, 2 at 28 and up), never thinner than a hairline. */
export function vectorStroke(size: number, px = size <= 16 ? 1.5 : size <= 20 ? 1.7 : size <= 24 ? 1.85 : 2): number {
  return Math.round((px * 24 * 100) / size) / 100;
}

/** A glyph of the set, `size` px square, in the text colour. */
export function VectorIcon({ name, size = 24, className, stroke }: { name: VectorName; size?: number; className?: string; stroke?: number }) {
  return (
    <svg viewBox="0 0 24 24" width={size} height={size} aria-hidden="true" focusable="false" className={className ? `vicon ${className}` : "vicon"} style={{ strokeWidth: stroke ?? vectorStroke(size) }}>
      {GLYPHS[name]}
    </svg>
  );
}

export type VectorTone = "accent" | "success" | "danger" | "neutral" | "mixing" | "reward";

/** A glyph on a circle: `disc` is filled in the tone with a white glyph (Home's shortcuts), `tint`
 * a soft wash of the tone behind the glyph in the tone (history rows, a result's mark). Its size is
 * a default (`--vbadge-size`): a class that sizes the icon wins, and the glyph keeps its share. */
export function VectorBadge({ name, tone, look, size, className }: { name: VectorName; tone: VectorTone; look: "disc" | "tint"; size: number; className?: string }) {
  const glyph = Math.round(size * (look === "disc" ? 0.5 : 0.52));
  return (
    <span className={`vbadge is-${look} is-${tone}${className ? ` ${className}` : ""}`} style={{ "--vbadge-size": `${size}px` } as CSSProperties} aria-hidden="true">
      <VectorIcon name={name} size={glyph} stroke={vectorStroke(glyph, look === "disc" ? 2.2 : 2)} />
    </span>
  );
}
