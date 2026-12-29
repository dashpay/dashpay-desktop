import { useEffect, useReducer, useSyncExternalStore } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { keys, shieldedDuffs, useBackend, useShieldedStatus } from "../api/queries";
import { shieldedReadinessKey, type ReadinessRead } from "../dashpay/queries";
import { navigate } from "../app/ui";
import { useModel } from "../onboarding/model";
import { fundFor } from "../platform/fund";
import { arrivingShields, onShieldArrivals, shieldArrivals } from "../shielded/arrivals";
import { shieldedFor } from "../shielded/flow";
import { paysOther, pendingFinisherFor } from "./pendingFinish";

/** The wallet's Dash on its way into Shielded that its Shielded balance lacks (duffs), `null` when there is none:
 * `arriving` by itself, `toFinish` with the moves that wait for the user's Finish, `null` when none does; `finish` leads
 * to where Home offers it. `identityOnly`: for the quote of an identity without a username, read on its own. */
export function useShieldArriving(walletId: string, identityOnly = false): { arriving: number | null; toFinish: number | null; finish: () => void } {
  const b = useBackend();
  const client = useQueryClient();
  const finisher = useModel(pendingFinisherFor(walletId, { shielded: shieldedFor(b, walletId), platform: fundFor(b, walletId) }));
  const arrivals = useSyncExternalStore(onShieldArrivals, () => shieldArrivals(walletId));
  // A read that failed keeps the list it had.
  const status = useShieldedStatus(walletId).data ?? null;
  const asking = finisher.shieldsToFinish;
  const open = (status?.pendingShields ?? []).filter((s) => !paysOther(s)).map((s) => ({ txid: s.txid, duffs: s.duffs, ...finisher.shieldWaits(s), asks: asking.some((a) => a.txid === s.txid) }));
  const quoteAt = client.getQueryData<ReadinessRead>(shieldedReadinessKey(walletId, identityOnly))?.takenAt ?? 0;
  const { duffs, toFinish, until, unread } = arrivingShields(arrivals, open, { now: Date.now(), quoteAt, shown: shieldedDuffs(status) });
  const [, wake] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    if (!Number.isFinite(until)) return;
    const id = setTimeout(wake, Math.max(0, until - Date.now()) + 1);
    return () => clearTimeout(id);
  }, [until]);
  useEffect(() => {
    if (unread) void client.invalidateQueries({ queryKey: keys.shieldedStatus(walletId) });
  }, [client, walletId, unread]);
  return {
    arriving: duffs,
    toFinish,
    // A late one is a line of Home's own; until then its Finish is in the balance's sheet.
    finish: () => navigate("home", { poolSheet: finisher.transfers.some((p) => p.kind === "shielded" && p.state === "needsUser" && !paysOther(p)) ? "shielded" : null }),
  };
}
