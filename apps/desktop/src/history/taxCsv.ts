// Activity ▸ Export: the two tax formats beside dash-qt's CSV (exportCsv.ts). Both list the Core
// history the filters select, every page, and leave out what never happened (conflicted,
// abandoned, not accepted). Columns and category words stay in English whatever the app's
// language: a tax tool or a spreadsheet reads them by name.
//
// - Tax report: one line per record, with its tax category, amount, fee, what it was worth when
//   first seen (its price stamp, MP-01), its label and its private note.
// - TaxBit: TaxBit's universal CSV, whose transaction types are the same four categories. An
//   Internal record (mixing, a payment to yourself) moved nothing out of the wallet, so only its
//   network fee is listed, as an Expense.

import type { Backend } from "../api/backend";
import type { TxNote, TxRow } from "../api/generated/types";
import { device } from "../app/device";
import { saveText } from "../app/files";
import { productName } from "../i18n/deviceCopy";
import { localDate, type CsvFilter } from "./exportCsv";
import { historyFilterCannotMatch } from "./filter";
import { taxClassOf, type TaxClass } from "./taxCategory";

export type TaxFormat = "taxReport" | "taxBit";

const DUFFS = 100_000_000n;

const ENGLISH: Record<TaxClass, string> = {
  income: "Income",
  expense: "Expense",
  transferIn: "Transfer In",
  transferOut: "Transfer Out",
  internal: "Internal",
};

/** Records that count: not conflicted, abandoned or refused by the network. */
export const happened = (r: Pick<TxRow, "status">) => r.status.kind !== "conflicted" && r.status.kind !== "abandoned" && r.status.kind !== "notAccepted";

/** Duffs as DASH with all eight decimals, `-` for a negative amount, no separators. */
export function dashText(duffs: number): string {
  const v = BigInt(Math.trunc(duffs));
  const abs = v < 0n ? -v : v;
  return `${v < 0n ? "-" : ""}${abs / DUFFS}.${(abs % DUFFS).toString().padStart(8, "0")}`;
}

/** `duffs` at `price` (fiat per DASH, an exact decimal string) to the cent, rounded half up;
 * `null` for a price that is not a plain decimal. */
export function fiatValue(duffs: number, price: string): string | null {
  const m = /^(\d+)(?:\.(\d+))?$/.exec(price);
  if (!m) return null;
  const frac = m[2] ?? "";
  const scaled = BigInt(m[1] + frac);
  const den = DUFFS * 10n ** BigInt(frac.length);
  const abs = BigInt(Math.abs(Math.trunc(duffs)));
  const cents = (abs * scaled * 100n * 2n + den) / (2n * den);
  return `${cents / 100n}.${(cents % 100n).toString().padStart(2, "0")}`;
}

/** UTC, ISO 8601 with a `Z`, to the second. */
export const utcText = (secs: number | null) => (secs === null ? "" : new Date(secs * 1000).toISOString().replace(/\.\d{3}Z$/, "Z"));

/** One field: quoted, quotes doubled, and a leading `=`, `+`, `-`, `@`, tab or return defused with
 * an apostrophe, so a spreadsheet never runs a label or a note as a formula. Numbers are written by
 * this file and passed with `raw`. */
function field(value: string, raw = false): string {
  const safe = !raw && /^[=+\-@\t\r]/.test(value) ? `'${value}` : value;
  return `"${safe.replace(/"/g, '""')}"`;
}

const line = (fields: string[]) => `${fields.join(",")}\r\n`;

/** The records that carry their transaction's fee. Every record of a transaction reports its whole
 * fee, but only its first send record's amount includes it (dw-engine `history.rs`), so the fee is
 * counted there and nowhere else. */
function feeRecords(rows: readonly TxRow[]): ReadonlySet<TxRow> {
  const first = new Map<string, TxRow>();
  for (const r of rows) {
    if (r.amount >= 0) continue;
    const seen = first.get(r.txid);
    if (!seen || r.recordIndex < seen.recordIndex) first.set(r.txid, r);
  }
  return new Set(first.values());
}

/** What the record moved: received, or sent besides the fee, and the fee if it carries it. */
function moved(r: TxRow, carriesFee: boolean): { sent: number; received: number; fee: number } {
  if (r.amount >= 0) return { sent: 0, received: r.amount, fee: 0 };
  const fee = carriesFee ? (r.fee ?? 0) : 0;
  return { sent: Math.max(0, -r.amount - fee), received: 0, fee };
}

export function taxReportCsv(rows: readonly TxRow[], notes: ReadonlyMap<string, TxNote> | undefined): string {
  let out = line(
    ["Date (UTC)", "Category", "Amount (DASH)", "Fee (DASH)", "Value then", "Currency", "Price per DASH", "Label", "Note", "Transaction ID"].map((h) => field(h)),
  );
  const counted = rows.filter(happened);
  const withFee = feeRecords(counted);
  for (const r of counted) {
    const { fee } = moved(r, withFee.has(r));
    const priced = r.fiatThen ?? null;
    const value = priced ? fiatValue(r.amount, priced.price) : null;
    out += line([
      field(utcText(r.timestamp), true),
      field(ENGLISH[taxClassOf(r, notes)], true),
      field(dashText(r.amount), true),
      field(fee ? dashText(fee) : "", true),
      field(value ?? "", true),
      field(value !== null ? priced!.currency : "", true),
      field(value !== null ? priced!.price : "", true),
      field(r.label ?? ""),
      field(notes?.get(r.txid)?.note ?? ""),
      field(r.txid, true),
    ]);
  }
  return out;
}

const TAXBIT_SOURCE = "Dash Wallet";

export function taxBitCsv(rows: readonly TxRow[], notes: ReadonlyMap<string, TxNote> | undefined): string {
  let out = line(
    [
      "Date and Time",
      "Transaction Type",
      "Sent Quantity",
      "Sent Currency",
      "Sending Source",
      "Received Quantity",
      "Received Currency",
      "Receiving Destination",
      "Fee",
      "Fee Currency",
      "Exchange Transaction ID",
      "Blockchain Transaction Hash",
    ].map((h) => field(h)),
  );
  const counted = rows.filter(happened);
  const withFee = feeRecords(counted);
  for (const r of counted) {
    const c = taxClassOf(r, notes);
    const m = moved(r, withFee.has(r));
    const fields = (type: string, sent: number, received: number, fee: number) =>
      [
        utcText(r.timestamp),
        type,
        sent ? dashText(sent) : "",
        sent ? "DASH" : "",
        sent ? TAXBIT_SOURCE : "",
        received ? dashText(received) : "",
        received ? "DASH" : "",
        received ? TAXBIT_SOURCE : "",
        fee ? dashText(fee) : "",
        fee ? "DASH" : "",
        "",
        r.txid,
      ].map((v) => field(v, true));
    if (c === "internal") {
      const fee = withFee.has(r) ? (r.fee ?? -r.amount) : 0;
      if (fee > 0) out += line(fields(ENGLISH.expense, fee, 0, 0));
      continue;
    }
    if (!m.sent && !m.received && !m.fee) continue;
    out += line(fields(ENGLISH[c], m.sent, m.received, m.fee));
  }
  return out;
}

/** Every Core record `filter` selects, all pages, in its order. */
export async function allHistory(b: Pick<Backend, "historyPage">, walletId: string, filter: CsvFilter): Promise<TxRow[]> {
  if (historyFilterCannotMatch(filter)) return [];
  const rows: TxRow[] = [];
  let cursor: string | null = null;
  for (;;) {
    const page = await b.historyPage(walletId, { ...filter, cursor, limit: 500 });
    rows.push(...page.rows);
    if (!page.nextCursor || page.nextCursor === cursor) return rows;
    cursor = page.nextCursor;
  }
}

/** `DashPay Desktop tax report 2026-11-01.csv` (or `… TaxBit …`), the local date, with the app named
 * as the device does (`DashPay tax report …` on a phone). */
export function taxFileName(format: TaxFormat, now: Date): string {
  const what = format === "taxBit" ? "TaxBit" : "tax report";
  return productName(`DashPay Desktop ${what} ${localDate(now)}.csv`, "en", device.info.mobile);
}

/** Builds and saves a tax export of the records `keep` lets through (Activity's tax category
 * filter). The saved path; `null` when the user cancelled the dialog. */
export async function exportTax(
  b: Pick<Backend, "historyPage" | "txNotes" | "saveFileAs">,
  walletId: string,
  filter: CsvFilter,
  format: TaxFormat,
  now: Date,
  keep: (r: TxRow, notes: ReadonlyMap<string, TxNote>) => boolean = () => true,
): Promise<string | null> {
  if (historyFilterCannotMatch(filter)) return null;
  const [rows, list] = await Promise.all([allHistory(b, walletId, filter), b.txNotes(walletId)]);
  const notes = new Map(list.map((n) => [n.txid, n] as const));
  const kept = rows.filter((r) => keep(r, notes));
  const csv = format === "taxBit" ? taxBitCsv(kept, notes) : taxReportCsv(kept, notes);
  return saveText(b, "historyCsv", taxFileName(format, now), csv);
}
