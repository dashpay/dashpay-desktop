// What every view of Activity knows about the reads that say what a move between the wallet's own balances brought
// (`arrivalGap`).

import { useEffect, useMemo } from "react";
import { skipToken, useQuery, useQueryClient, type QueryClient, type QueryKey } from "@tanstack/react-query";
import { keys, usePendingPlatformFunds, usePlatformActivity, useShieldedHistory, useShieldedStatus } from "../api/queries";
import type { ShieldLocks } from "./shieldLocks";
import { pendingFundTxids, pendingShieldDispatches, isNewLock, type ActivityRow, type ArrivalReads } from "./sourceRows";

export function useArrivalReads(walletId: string, locks: ShieldLocks, enabled = true): ArrivalReads {
  const activity = usePlatformActivity(walletId, enabled);
  const funds = usePendingPlatformFunds(walletId, enabled);
  const history = useShieldedHistory(walletId, enabled);
  const status = useShieldedStatus(walletId, false, enabled);
  const { data: marks } = useQuery<MoveMarks>({ queryKey: keys.newMoves(walletId), queryFn: skipToken });
  const platform = activity.isPending || funds.isPending;
  const shielded = history.isPending || status.isPending || locks.pending;
  return useMemo(() => {
    const shields = pendingShieldDispatches(status.data, status.isError);
    const adds = pendingFundTxids(funds.data, funds.isError);
    return { platform, shielded, onTheWay: (txid) => shields.has(txid) || adds.has(txid), unnamed: (txid) => marks?.[txid] === "unnamed" };
  }, [platform, shielded, status.data, status.isError, funds.data, funds.isError, marks]);
}

/** What the reads said of a new move: named it, now or before, or did not in a read begun after it was listed. */
type MoveMark = "onTheWay" | "unnamed";
type MoveMarks = Readonly<Record<string, MoveMark>>;

/** Once named, a move stays so: between leaving the reads and its amount's record it is still on its way. */
function markMoves(client: QueryClient, walletId: string, txids: readonly string[], mark: MoveMark) {
  client.setQueryData<MoveMarks>(keys.newMoves(walletId), (marks) => {
    const added = txids.filter((txid) => marks?.[txid] !== mark && marks?.[txid] !== "onTheWay");
    return added.length === 0 ? marks : { ...marks, ...Object.fromEntries(added.map((txid) => [txid, mark])) };
  });
}

/** Reads `queryKeys` once more for the new moves `txids`, and marks each by whether the answers name it (`onTheWay`).
 * A first read still out lands first: it began before the moves were listed, and an invalidation would take its
 * answer for theirs. A move it names is not asked about again. Nothing is marked `unnamed` when a read did not
 * answer: a screen that closed meanwhile leaves it undone. */
export async function rereadNewMoves(client: QueryClient, walletId: string, txids: readonly string[], queryKeys: readonly QueryKey[], onTheWay: () => { has: (txid: string) => boolean }) {
  const answers = (queryKey: QueryKey) => {
    const state = client.getQueryState(queryKey);
    return state ? state.dataUpdateCount + state.errorUpdateCount : 0;
  };
  const read = (queryKey: QueryKey) => client.invalidateQueries({ queryKey });
  const unnamed = (asked: readonly string[]) => {
    const now = onTheWay();
    markMoves(client, walletId, asked.filter((txid) => now.has(txid)), "onTheWay");
    return asked.filter((txid) => !now.has(txid));
  };
  await Promise.all(queryKeys.filter((queryKey) => answers(queryKey) === 0).map(read));
  const asked = unnamed(txids);
  if (asked.length === 0) return;
  const before = queryKeys.map(answers);
  await Promise.all(queryKeys.map(read));
  const left = unnamed(asked);
  if (queryKeys.every((queryKey, idx) => answers(queryKey) > before[idx])) markMoves(client, walletId, left, "unnamed");
}

/** Asks again which moves are on their way when a new one is listed that no read names: the engine says that a lock
 * is in history, not that these reads are out of date. Asked once for the moves waiting, and again when another joins
 * them or the screen is opened anew. */
export function useNewMoveReread(walletId: string, rows: readonly ActivityRow[], reads: ArrivalReads) {
  const client = useQueryClient();
  const news = rows.filter(isNewLock);
  const named = news.filter((row) => reads.onTheWay(row.txid)).map((row) => row.txid).join();
  const waiting = news.filter((row) => row.arrivalGap === "reading");
  const shields = waiting.filter((row) => row.purpose?.kind === "shield").map((row) => row.txid).join();
  const adds = waiting.filter((row) => row.purpose?.kind === "platformTopUp").map((row) => row.txid).join();
  useEffect(() => {
    if (named) markMoves(client, walletId, named.split(","), "onTheWay");
  }, [client, walletId, named]);
  useEffect(() => {
    if (!shields) return;
    const key = keys.shieldedStatus(walletId);
    void rereadNewMoves(client, walletId, shields.split(","), [key], () => pendingShieldDispatches(client.getQueryData(key), false));
  }, [client, walletId, shields]);
  useEffect(() => {
    if (!adds) return;
    const key = keys.pendingPlatformFunds(walletId);
    void rereadNewMoves(client, walletId, adds.split(","), [key, keys.platformActivity(walletId)], () => pendingFundTxids(client.getQueryData(key), false));
  }, [client, walletId, adds]);
}
