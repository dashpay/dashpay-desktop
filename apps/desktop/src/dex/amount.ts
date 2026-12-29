import { typedAmount } from "../format/typedAmount";

const POSITIVE_DECIMAL_RE = /^(?:\d+(?:\.\d*)?|\.\d+)$/;
const DASH_DECIMAL_RE = /^(?:\d+(?:\.\d{0,8})?|\.\d{1,8})$/;

export function normalizeDecimalInput(text: string): string | null {
  const s = typedAmount(text)?.trim() ?? "";
  if (!POSITIVE_DECIMAL_RE.test(s)) return null;
  const n = Number(s);
  if (!Number.isFinite(n) || n <= 0) return null;
  const withLeadingZero = s.startsWith(".") ? `0${s}` : s;
  return withLeadingZero.endsWith(".") ? withLeadingZero.slice(0, -1) : withLeadingZero;
}

export function receiveInput(estimate: string, decimals: number): string {
  const normalized = normalizeDecimalInput(estimate);
  if (!normalized) return "";
  const [whole = "", fraction = ""] = normalized.split(".");
  const digits = fraction.slice(0, decimals).replace(/0+$/, "");
  return digits ? `${whole}.${digits}` : normalizeDecimalInput(whole) ?? "";
}

export function dashStringToDuffs(text: string): number | null {
  const s = typedAmount(text)?.trim() ?? "";
  if (!DASH_DECIMAL_RE.test(s)) return null;
  const [whole = "", frac = ""] = s.split(".");
  const padded = (frac + "00000000").slice(0, 8);
  const val = Number(whole || "0") * 100_000_000 + Number(padded);
  return Number.isSafeInteger(val) && val > 0 ? val : null;
}

export type DexAmountProblem = "notNumber" | "comma" | "tooManyDecimals" | "notPositive";

export function dexAmountProblem(text: string, decimals: number): DexAmountProblem | null {
  const s = text.trim();
  if (!s) return null;
  const negative = s.startsWith("-");
  const typed = negative ? s.slice(1) : s;
  const body = typedAmount(typed) ?? typed;
  if (body.includes(",") && /^[\d.,]*\d[\d.,]*$/.test(body)) return "comma";
  if (!POSITIVE_DECIMAL_RE.test(body)) return "notNumber";
  if (negative) return "notPositive";
  if ((body.split(".")[1] ?? "").length > decimals) return "tooManyDecimals";
  return /[1-9]/.test(body) ? null : "notPositive";
}
