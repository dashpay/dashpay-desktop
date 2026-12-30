// What every view of Activity knows about the reads that say what a move between the wallet's own balances brought
// (`arrivalGap`).

import { useMemo } from "react";
import { useQueries, useQueryClient, type QueryClient, type QueryFilters, type QueryKey } from "@tanstack/react-query";
import type { TxRow } from "../api/generated/types";
import { keys, usePendingPlatformFunds, usePlatformActivity, useShieldedHistory, useShieldedStatus } from "../api/queries";
import type { ShieldLocks } from "./shieldLocks";
import { isNewLock, pendingFundTxids, pendingShieldDispatches, type ArrivalReads } from "./sourceRows";

/** `rows`: the Core rows on show, by the names History gives them. */
export function useArrivalReads(walletId: string, locks: ShieldLocks, rows: readonly TxRow[], enabled = true): ArrivalReads {
  const activity = usePlatformActivity(walletId, enabled);
  const funds = usePendingPlatformFunds(walletId, enabled);
  const history = useShieldedHistory(walletId, enabled);
  const status = useShieldedStatus(walletId, false, enabled);
  const news = useNewMoves(walletId, rows, enabled);
  const platform = activity.isPending || funds.isPending;
  const shielded = history.isPending || status.isPending || locks.pending;
  const shieldAgain = news.named && (history.isFetching || status.isFetching);
  const platformAgain = news.named && (activity.isFetching || funds.isFetching);
  return useMemo(() => {
    const shields = pendingShieldDispatches(status.data, status.isError);
    const adds = pendingFundTxids(funds.data, funds.isError);
    return {
      platform,
      shielded,
      onTheWay: (txid) => shields.has(txid) || adds.has(txid),
      waits: (txid) => {
        const move = news.moves.get(txid);
        return move?.said === "asked" || (move?.said === "onTheWay" && (move.shield ? shieldAgain : platformAgain));
      },
    };
  }, [platform, shielded, shieldAgain, platformAgain, status.data, status.isError, funds.data, funds.isError, news]);
}

/** What the one more read of a new move said: `asked` until it answers. */
type MoveSaid = "asked" | "onTheWay" | "unnamed";

/** Asks about each move of `rows` not settled yet, with one more read unless the reads name it: the engine says that a
 * lock is in history, not that the reads naming it are out of date. Each move is one query, so every view asks once
 * and keeps the answer, also when every query is read again. `named`: one was on its way as it was asked about. */
function useNewMoves(walletId: string, rows: readonly TxRow[], enabled: boolean) {
  const client = useQueryClient();
  const own = rows.filter((row) => isNewLock(row) && (row.purpose?.kind === "shield" || (row.purpose?.kind === "platformTopUp" && row.ownMove)));
  const moves = [...new Map(own.map((row) => [row.txid, row])).values()];
  const said = useQueries({
    queries: moves.map(({ txid, purpose }) => ({
      queryKey: keys.newMove(walletId, txid),
      queryFn: () => client.getQueryData<MoveSaid>(keys.newMove(walletId, txid)) ?? askAgain(client, walletId, txid, purpose!.kind === "shield"),
      enabled,
    })),
    combine: (answers) => answers.map((answer): MoveSaid => answer.data ?? (answer.isPending && enabled ? "asked" : "unnamed")),
  });
  const asked = moves.map((row) => `${row.txid}:${row.purpose!.kind === "shield"}`).join();
  const saidKey = said.join();
  return useMemo(() => {
    const answers = saidKey.split(",") as MoveSaid[];
    const entries = asked.split(",").map((move, idx) => {
      const [txid, shield] = move.split(":");
      return [txid, { said: answers[idx], shield: shield === "true" }] as const;
    });
    return { moves: new Map(entries), named: answers.includes("onTheWay") };
  }, [asked, saidKey]);
}

/** Whether the reads name the move `txid` as on its way, read once more unless they do. A first read still out began
 * before the move was listed and can't be restarted: it lands first. A read that fails names nothing. */
async function askAgain(client: QueryClient, walletId: string, txid: string, shield: boolean): Promise<MoveSaid> {
  const naming = shield ? keys.shieldedStatus(walletId) : keys.pendingPlatformFunds(walletId);
  const reads: QueryKey[] = shield ? [naming] : [naming, keys.platformActivity(walletId)];
  const named = () => {
    const failed = client.getQueryState(naming)?.status === "error";
    return shield ? pendingShieldDispatches(client.getQueryData(naming), failed).has(txid) : pendingFundTxids(client.getQueryData(naming), failed).has(txid);
  };
  const read = (out: Pick<QueryFilters, "fetchStatus" | "predicate">, cancelRefetch = false) =>
    Promise.all(reads.map((queryKey) => client.refetchQueries({ queryKey, exact: true, ...out }, { cancelRefetch })));
  await read({ fetchStatus: "fetching", predicate: ({ state }) => state.data === undefined });
  if (named()) return "onTheWay";
  await read({}, true);
  // A Shielded call that settled meanwhile cancelled the read and made it again.
  await read({ fetchStatus: "fetching" });
  return named() ? "onTheWay" : "unnamed";
}
