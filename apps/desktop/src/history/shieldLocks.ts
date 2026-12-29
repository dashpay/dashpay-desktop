// The wallet's Shield locks, read once for Home, every Activity view and the details sheet, so a Shielded add no
// link names pairs with one lock everywhere (`activityList`, `detailArrived`).

import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import type { HistoryRows, ShieldedActivity, TxRow } from "../api/generated/types";
import { keys, useBackend, useShieldedHistory, useShieldedStatus } from "../api/queries";
import { withShieldedLegs } from "./sourceRows";

/** The engine's largest page: the wallet's newest asset locks, in one read. */
const LOCKS_READ = 500;

const NONE: readonly TxRow[] = [];

/** The locks an unlinked add may pair with. `pairUnlinked` only when every lock is read (no add lacks a link, or
 * a read answered and held them all; a later read that fails keeps it): pending, failed or cut at a page, an add
 * no link names pairs with no lock, never with one picked without the others. `pending` while the first read is
 * out. */
export interface ShieldLocks {
  locks: readonly TxRow[];
  pairUnlinked: boolean;
  pending: boolean;
}

/** Whether a confirmed Shielded add names no Core lock: only then can two locks compete for one add, and only then
 * is every lock read (`history_page` builds every record of the wallet in the engine). */
export function unlinkedAdds(shielded: readonly ShieldedActivity[] | null | undefined): boolean {
  return !!shielded?.some((a) => a.kind === "shieldFromCore" && a.status === "confirmed" && !a.coreTxid);
}

/** What the locks read gives, as `ShieldLocks`; `named` applies Shielded's scan names to its rows. */
export function shieldLockSet(needed: boolean, read: { data?: HistoryRows; isError: boolean }, named: (rows: TxRow[]) => readonly TxRow[]): ShieldLocks {
  if (!needed) return { locks: NONE, pairUnlinked: true, pending: false };
  const complete = !!read.data && read.data.nextCursor === null;
  return { locks: complete ? named(read.data!.rows) : NONE, pairUnlinked: complete, pending: !read.data && !read.isError };
}

/** The wallet's asset locks, named as History names them (a rescan's Shield included). */
export function useShieldLocks(walletId: string, enabled = true): ShieldLocks {
  const b = useBackend();
  const shielded = useShieldedHistory(walletId, enabled);
  const needed = enabled && unlinkedAdds(shielded.data);
  const status = useShieldedStatus(walletId, false, needed);
  const locks = useQuery({
    queryKey: keys.shieldLocks(walletId),
    queryFn: () => b.historyPage(walletId, { sort: "newestFirst", cursor: null, limit: LOCKS_READ, categories: [], types: ["assetLock"], text: null }),
    enabled: needed,
    retry: false,
  });
  return useMemo(
    () => shieldLockSet(needed, locks, (rows) => withShieldedLegs(rows, shielded.data, status.data?.pendingShields)),
    [needed, locks.data, locks.isError, shielded.data, status.data],
  );
}
