import { useEffect, useReducer, useSyncExternalStore } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { keys, shieldedDuffs, useBackend, useShieldedStatus } from "../api/queries";
import { shieldedReadinessKey, type ReadinessRead } from "../dashpay/queries";
import { navigate } from "../app/ui";
import { useModel } from "../onboarding/model";
import { fundFor } from "../platform/fund";
import { arrivingShields, gainOf, onShieldArrivals, shieldArrivals } from "../shielded/arrivals";
import { shieldedFor } from "../shielded/flow";
import { paysOther, pendingFinisherFor } from "./pendingFinish";

const useFinisher = (walletId: string) => {
  const b = useBackend();
  return useModel(pendingFinisherFor(walletId, { shielded: shieldedFor(b, walletId), platform: fundFor(b, walletId) }));
};

/** What the wallet's moves into Shielded that wait for the user's Finish would bring it (duffs), `null` when none
 * waits; `finish` leads to where Home offers it. */
export function useShieldToFinish(walletId: string): { duffs: number | null; finish: () => void } {
  const finisher = useFinisher(walletId);
  const { moves } = useSyncExternalStore(onShieldArrivals, () => shieldArrivals(walletId));
  const open = finisher.shieldsToFinish;
  return {
    duffs: open.length === 0 ? null : open.reduce((n, s) => n + (moves.find((m) => m.txid === s.txid)?.duffs ?? gainOf(s.duffs)), 0),
    // A late one is a line of Home's own; until then its Finish is in the balance's sheet.
    finish: () => navigate("home", { poolSheet: finisher.transfers.some((p) => p.kind === "shielded" && p.state === "needsUser" && !paysOther(p)) ? "shielded" : null }),
  };
}

/** The wallet's Dash on its way into Shielded that its Shielded balance lacks (duffs), `null` when there
 * is none. `identityOnly`: for the quote of an identity without a username, read on its own. */
export function useShieldArriving(walletId: string, identityOnly = false): number | null {
  const client = useQueryClient();
  const finisher = useFinisher(walletId);
  const arrivals = useSyncExternalStore(onShieldArrivals, () => shieldArrivals(walletId));
  // A read that failed keeps the list it had.
  const status = useShieldedStatus(walletId).data ?? null;
  const open = (status?.pendingShields ?? []).filter((s) => !paysOther(s)).map((s) => ({ txid: s.txid, duffs: s.duffs, ...finisher.shieldWaits(s) }));
  const quoteAt = client.getQueryData<ReadinessRead>(shieldedReadinessKey(walletId, identityOnly))?.takenAt ?? 0;
  const { duffs, until, unread } = arrivingShields(arrivals, open, { now: Date.now(), quoteAt, shown: shieldedDuffs(status) });
  const [, wake] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    if (!Number.isFinite(until)) return;
    const id = setTimeout(wake, Math.max(0, until - Date.now()) + 1);
    return () => clearTimeout(id);
  }, [until]);
  useEffect(() => {
    if (unread) void client.invalidateQueries({ queryKey: keys.shieldedStatus(walletId) });
  }, [client, walletId, unread]);
  return duffs;
}
