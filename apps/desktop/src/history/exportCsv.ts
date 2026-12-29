// Activity ▸ Export CSV (QT-093, 0.1 release plan): the history the filters select, as dash-qt's
// CSV, through the OS's save dialog. The engine writes the bytes (`export_history_csv`); the
// renderer picks the unit, the timezone and the file name.

import type { Backend } from "../api/backend";
import type { CsvUnitName, HistoryRequest } from "../api/generated/types";
import { device } from "../app/device";
import { saveText } from "../app/files";
import { productName } from "../i18n/deviceCopy";
import { historyFilterCannotMatch } from "./filter";

export type CsvFilter = Omit<HistoryRequest, "cursor" | "limit">;

/** `2026-11-01`, the local date. */
export function localDate(now: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}

/** `DashPay Desktop history 2026-11-01.csv`, the local date, with the app named as the device does
 * (`DashPay history …` on a phone). */
export function csvFileName(now: Date): string {
  return productName(`DashPay Desktop history ${localDate(now)}.csv`, "en", device.info.mobile);
}

/** Seconds east of UTC at `now`, for the CSV's local dates. */
export const utcOffsetSecs = (now: Date): number => -now.getTimezoneOffset() * 60;

/** Exports the records `filter` selects, in its order. The saved path; `null` when the user
 * cancelled the dialog or the engine refuses the filter. */
export async function exportHistory(
  b: Pick<Backend, "exportHistoryCsv" | "saveFileAs">,
  walletId: string,
  filter: CsvFilter,
  unit: CsvUnitName,
  now: Date,
): Promise<string | null> {
  if (historyFilterCannotMatch(filter)) return null;
  const { sort, ...request } = filter;
  const csv = await b.exportHistoryCsv(walletId, request, sort, unit, [], utcOffsetSecs(now));
  return saveText(b, "historyCsv", csvFileName(now), csv);
}
