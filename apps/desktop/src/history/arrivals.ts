// What every view of Activity knows about the reads that say what a move between the wallet's own balances brought
// (`arrivalGap`).

import { useEffect, useMemo } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { keys, usePendingPlatformFunds, usePlatformActivity, useShieldedHistory, useShieldedStatus } from "../api/queries";
import type { ShieldLocks } from "./shieldLocks";
import { pendingFundTxids, pendingShieldDispatches, isNewLock, type ActivityRow, type ArrivalReads } from "./sourceRows";

export function useArrivalReads(walletId: string, locks: ShieldLocks, enabled = true): ArrivalReads {
  const activity = usePlatformActivity(walletId, enabled);
  const funds = usePendingPlatformFunds(walletId, enabled);
  const history = useShieldedHistory(walletId, enabled);
  const status = useShieldedStatus(walletId, false, enabled);
  const platform = activity.isPending || funds.isPending;
  const shielded = history.isPending || status.isPending || locks.pending;
  return useMemo(() => {
    const shields = pendingShieldDispatches(status.data, status.isError);
    const adds = pendingFundTxids(funds.data, funds.isError);
    return { platform, shielded, onTheWay: (txid) => shields.has(txid) || adds.has(txid) };
  }, [platform, shielded, status.data, status.isError, funds.data, funds.isError]);
}

/** Asks again which moves are on their way when a new one is listed that no read names: the engine says that a lock
 * is in history, not that these reads are out of date. Once for each such move. */
export function useNewMoveReread(walletId: string, rows: readonly ActivityRow[]) {
  const client = useQueryClient();
  const waiting = rows.filter((row) => row.arrivalGap === "reading" && isNewLock(row));
  const shields = waiting.filter((row) => row.purpose?.kind === "shield").map((row) => row.txid).join();
  const adds = waiting.filter((row) => row.purpose?.kind === "platformTopUp").map((row) => row.txid).join();
  useEffect(() => {
    if (shields) void client.invalidateQueries({ queryKey: keys.shieldedStatus(walletId) });
  }, [client, walletId, shields]);
  useEffect(() => {
    if (!adds) return;
    void client.invalidateQueries({ queryKey: keys.pendingPlatformFunds(walletId) });
    void client.invalidateQueries({ queryKey: keys.platformActivity(walletId) });
  }, [client, walletId, adds]);
}
