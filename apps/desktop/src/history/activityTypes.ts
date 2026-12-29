// Which of Activity's types a phone offers: All, Sent and Received always, the others only once the
// wallet is seen to have such a row. Every key is a read Activity or Home already holds: no read of
// its own.

import { useRef } from "react";
import type { CoinJoinStatus, ShieldedActivity, TxRow } from "../api/generated/types";

export const ALWAYS_OFFERED: readonly string[] = ["all", "sent", "received"];

/** CoinJoin has run in this wallet: it is mixing, holds a mixed or mixing balance or coins in CoinJoin, or rounds are done. */
export function hasMixed(s: CoinJoinStatus | null | undefined): boolean {
  if (!s) return false;
  const b = s.balances;
  return s.state !== "idle" || b.used || b.mixedBalance > 0 || b.mixingBalance > 0 || b.coinjoinAccount > 0 || b.denominated > 0 || b.fullyMixed > 0 || s.progress.averageRounds > 0;
}

/** The conditional types the rows and the CoinJoin status show this wallet has. `core`: the loaded
 * Core rows; `shielded`: every Shielded record's row. */
export function typesSeen(core: readonly Pick<TxRow, "category">[], shielded: readonly unknown[], coinjoin: CoinJoinStatus | null | undefined): Set<string> {
  const seen = new Set<string>();
  if (shielded.length > 0) seen.add("shielded");
  for (const row of core) {
    if (row.category === "coinJoin") seen.add("mixing");
    else if (row.category === "reward") seen.add("rewards");
  }
  if (hasMixed(coinjoin)) seen.add("mixing");
  return seen;
}

/** Shielded's own rows: `rows[i]` is `records[i]`'s row, and a payment the Dash wallet made to someone else's
 * Shielded address (`paidFromCore`) is its Core row, not Shielded's. */
export const ownShieldedRows = <R,>(records: readonly Pick<ShieldedActivity, "paidFromCore">[], rows: readonly R[]): R[] =>
  rows.filter((_, i) => !records[i]?.paidFromCore);

/** The types offered so far on this visit: once offered, a type stays offered until Activity closes. */
export function useOfferedTypes(seen: ReadonlySet<string>): ReadonlySet<string> {
  const offered = useRef(new Set<string>(ALWAYS_OFFERED));
  for (const id of seen) offered.current.add(id);
  return offered.current;
}
