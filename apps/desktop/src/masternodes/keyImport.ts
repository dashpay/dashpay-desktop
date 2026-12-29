// Import keys' result (mn_import_keys): how many masternodes got a key, and the lines that did not
// make it, each named by its number. No key is ever part of a row.

import type { KeyImportLine } from "../api/generated/types";
import { t } from "../i18n";

export interface ImportSummary {
  /** Masternodes a key was added for. */
  added: number;
  /** Keys that were already there. */
  already: number;
  /** One sentence per line that was not imported, in line order. */
  problems: string[];
  /** A key that can withdraw rewards (owner or payout) was added. */
  canWithdraw: boolean;
  /** The first masternode a key was added for, to show it. */
  first: string | null;
}

const P = "masternodes.myMasternodes.importKeys";

const problem = (row: KeyImportLine): string | null => (row.result === "added" || row.result === "already_added" ? null : t(`${P}.result.${row.result}`, { line: row.line }));

export function importSummary(rows: readonly KeyImportLine[]): ImportSummary {
  const added = rows.filter((row) => row.result === "added");
  return {
    added: new Set(added.map((row) => row.proTxHash)).size,
    already: rows.filter((row) => row.result === "already_added").length,
    problems: rows.flatMap((row) => problem(row) ?? []),
    canWithdraw: added.some((row) => row.roles.some((role) => role !== "voting")),
    first: added[0]?.proTxHash ?? null,
  };
}

/** The most keys one import takes (mn-engine's `MAX_KEY_IMPORT_LINES`). */
export const MAX_KEYS = 500;

/** The lines of `text` that hold a key: not empty, and not a `#` comment. */
export const keyLines = (text: string): number => text.split(/\r?\n/).filter((line) => line.trim() !== "" && !line.trim().startsWith("#")).length;
