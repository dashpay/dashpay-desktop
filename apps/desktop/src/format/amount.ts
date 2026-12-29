// Amount formatting with dash-qt's BitcoinUnits rules, ported from rust/crates/dw-units
// (and checked against the same testdata/amount_format.json vectors), plus the
// UX-SPEC §5.2 compact style. The thousands separator is U+2009, the decimal mark
// always "."; floors truncate, they never round.

export const THIN_SP = " ";
export const COIN = 100_000_000;

export type Unit = "DASH" | "mDASH" | "uDASH" | "duffs";
export type Chain = "main" | "test";
export type Separators = "never" | "standard" | "always";

const FACTOR: Record<Unit, number> = { DASH: 100_000_000, mDASH: 100_000, uDASH: 100, duffs: 1 };
const DECIMALS: Record<Unit, number> = { DASH: 8, mDASH: 5, uDASH: 2, duffs: 0 };
const MAX_DIGITS = 16;

/** How many decimals `unit` has (`format`'s precision). */
export const unitDecimals = (unit: Unit): number => DECIMALS[unit];

export function unitName(unit: Unit, chain: Chain): string {
  const t = chain === "test";
  switch (unit) {
    case "DASH":
      return t ? "tDASH" : "DASH";
    case "mDASH":
      return t ? "mtDASH" : "mDASH";
    case "uDASH":
      return t ? "μtDASH" : "μDASH";
    case "duffs":
      return t ? "tduffs" : "duffs";
  }
}

/** `BitcoinUnits::format`: the amount without a unit name. */
export function format(unit: Unit, amount: number, plus: boolean, separators: Separators, justify: boolean): string {
  const coin = FACTOR[unit];
  const decimals = DECIMALS[unit];
  const abs = Math.abs(amount);
  let q = [...String(Math.floor(abs / coin))];
  if (justify) {
    const width = MAX_DIGITS - decimals;
    if (q.length < width) q = [...Array<string>(width - q.length).fill(" "), ...q];
  }
  const size = q.length;
  const separate = separators === "always" || (separators === "standard" && size > 4);
  if (separate) {
    // Positions are counted from the right on the unmodified length, as in the Qt loop.
    for (let i = 3; i < size; i += 3) q.splice(size - i, 0, THIN_SP);
  }
  let out = amount < 0 ? "-" : plus && amount > 0 ? "+" : "";
  out += q.join("");
  if (decimals > 0) out += "." + String(abs % coin).padStart(decimals, "0");
  return out;
}

export function formatWithUnit(unit: Unit, amount: number, plus: boolean, separators: Separators, chain: Chain): string {
  return `${format(unit, amount, plus, separators, false)} ${unitName(unit, chain)}`;
}

/** `BitcoinUnits::floorWithUnit`: decimals cut (not rounded) to `digits`. */
export function floorWithUnit(
  unit: Unit,
  amount: number,
  plus: boolean,
  separators: Separators,
  digits: number,
  chain: Chain,
): string {
  let s = format(unit, amount, plus, separators, false);
  const decimals = DECIMALS[unit];
  if (decimals > digits) s = s.slice(0, Math.max(0, s.length - (decimals - digits)));
  return `${s} ${unitName(unit, chain)}`;
}

/** `GUIUtil::formatAmount`: always separated, optionally truncated to `truncate` decimals. */
export function formatAmount(unit: Unit, amount: number, signed: boolean, truncate: number | null, chain: Chain): string {
  let s = format(unit, amount, signed, "always", false);
  if (truncate !== null) {
    const dot = s.indexOf(".");
    if (dot >= 0) {
      if (truncate === 0) s = s.slice(0, dot);
      else if (s.length > dot + 1 + truncate) s = s.slice(0, dot + 1 + truncate);
    }
  }
  return `${s} ${unitName(unit, chain)}`;
}

/** Trailing zeros after the decimal mark removed, keeping at least two decimals. */
export function trimDecimals(number: string, keep = 2): string {
  const dot = number.indexOf(".");
  if (dot < 0) return number;
  let end = number.length;
  while (end > dot + 1 + keep && number[end - 1] === "0") end--;
  return number.slice(0, end);
}

/** UX-SPEC §5.2 hero and breakdown: floored to the Decimal digits setting (default 2). */
export function floored(amount: number, digits = 2, unit: Unit = "DASH"): string {
  const s = format(unit, amount, false, "standard", false);
  const decimals = DECIMALS[unit];
  return decimals > digits ? s.slice(0, s.length - (decimals - digits)) : s;
}

/** Full unit decimals (`.gui`), padded: a phone's coin tables, and what `fieldAmount` trims for a field. */
export function full(amount: number, signed: boolean, unit: Unit = "DASH"): string {
  return format(unit, amount, signed, "standard", false);
}

/** `amount` cut toward zero to `keep` of the unit's decimals, in duffs: never more than it is. */
export function floorDuffs(amount: number, unit: Unit, keep: number): number {
  const step = 10 ** Math.max(0, DECIMALS[unit] - keep);
  return Math.sign(amount) * Math.floor(Math.abs(amount) / step) * step;
}

/** The real minus a drawn figure starts with (A-15). `format` keeps dash-qt's "-" for its vectors. */
export const MINUS = "\u2212";
/** A figure as drawn: a leading hyphen-minus becomes the real minus. Display only. */
export const drawn = (text: string): string => (text.startsWith("-") ? MINUS + text.slice(1) : text);
/** A figure with a "<" bound kept left to right inside any text (B-18: "< $0.01" mirrored in
 * Arabic reads "> 0.01"). Display only. */
export const isolated = (text: string): string => `\u2066${text}\u2069`;
/** No line break between a sign and the bound after it ("−<0.0001" reads as one figure). */
const JOIN = "\u2060";

/** The decimals the short form keeps of `amount`: the Decimal places setting when above two, else
 * two from one unit up and four below one; at most the unit's own. */
export function briefKeep(amount: number, unit: Unit, places: number | null): number {
  return Math.min(DECIMALS[unit], places ?? (Math.abs(amount) >= FACTOR[unit] ? 2 : 4));
}

/** `amount` cut toward zero to `keep` decimals, trailing zeros trimmed to two. */
export function briefAt(amount: number, signed: boolean, unit: Unit, keep: number): string {
  const s = format(unit, floorDuffs(amount, unit, keep), signed, "standard", false);
  const dot = s.indexOf(".");
  if (dot < 0) return s;
  return trimDecimals(s.slice(0, dot + 1 + keep), Math.min(2, keep));
}

/** The short form (lists, rows, captions, balances, sentences): cut toward zero to two decimals
 * from one unit up and four below one (or the Decimal places setting when above two), trailing
 * zeros trimmed to two, so a figure never reads more than it is. A non-zero amount below the last
 * decimal shown is that bound ("<0.0001", "−<0.0001"), never "0.00" and never an 8-decimal tail.
 * The real minus. Display only: nothing parses it. */
export function short(amount: number, signed: boolean, unit: Unit = "DASH", places: number | null = null): string {
  if (DECIMALS[unit] === 0) return drawn(format(unit, amount, signed, "standard", false));
  const keep = briefKeep(amount, unit, places);
  if (amount !== 0 && floorDuffs(amount, unit, keep) === 0) {
    const sign = amount < 0 ? MINUS + JOIN : signed ? `+${JOIN}` : "";
    return isolated(`${sign}<${briefAt(10 ** (DECIMALS[unit] - keep), false, unit, keep)}`);
  }
  return drawn(briefAt(amount, signed, unit, keep));
}

/** The duffs a value beside the short form is of: the digits it drops, dropped; a bound keeps the
 * whole amount, so its value reads what it is ("< $0.01"), never zero. */
export function shortDuffs(amount: number, unit: Unit = "DASH", places: number | null = null): number {
  const shown = floorDuffs(amount, unit, briefKeep(amount, unit, places));
  return shown === 0 ? amount : shown;
}

/** The exact form (the amount typed, a review's Amount / Fee / Total, a transaction's details, coin
 * control): every significant decimal, never cut, trailing zeros trimmed to two. The real minus.
 * Display only: a field takes `fieldAmount`, not this. */
export function exact(amount: number, signed: boolean, unit: Unit = "DASH"): string {
  const s = format(unit, amount, signed, "standard", false);
  return drawn(DECIMALS[unit] > 2 ? trimDecimals(s, 2) : s);
}

/** The exact form and the unit's name ("0.20 tDASH"). */
export const exactWithUnit = (unit: Unit, amount: number, chain: Chain): string => `${exact(amount, false, unit)} ${unitName(unit, chain)}`;

/** Discreet mode (QT-039): every digit of the floored zero replaced by `#`. */
export function masked(digits = 2, unit: Unit = "DASH"): string {
  return floored(0, digits, unit).replace(/0/g, "#");
}
