// The syncs the status bar and Sync progress list (format/syncItems.ts), read for the open wallet.
// Platform and Shielded are read again every few seconds while one is still syncing or its read
// failed, as their progress comes with no event; never while the window is hidden (TanStack's
// default). Shielded's is the read that answers while a pass holds the note store.

import { useSyncExternalStore } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { dashpayKeys } from "../dashpay/queries";
import { awaitsMasternodes, besideNetwork, coreItem, platformItem, shieldedItem, type SyncItem } from "../format/syncItems";
import type { Reach } from "../contacts/searchWait";
import type { DashPaySyncStatus } from "./generated/types";
import { shownSync, watchSync } from "./syncDisplay";
import { SHIELDED_SCAN_POLL_MS, useBackend, useIsTrezor, useLockStatus, useShieldedBind, useShieldedSyncInfo, useSyncStatus } from "./queries";

/** Its contacts are counted down, and it can go on by itself. */
const unsettled = (i: SyncItem | null) => i?.state === "syncing" || i?.state === "network" || i?.contacts !== undefined || i?.pass === true;

/** Whether the app can verify Platform's answers by now. */
export function usePlatformReady(walletId: string): boolean {
  const b = useBackend();
  const sync = useSyncStatus().raw;
  const coreOnly = useIsTrezor(walletId);
  const platform = useQuery({ queryKey: dashpayKeys.syncInfo(walletId), queryFn: () => b.dashpaySyncStatus(walletId), enabled: !coreOnly, retry: false });
  return !awaitsMasternodes(sync, platform.data?.quorumSource);
}

/** Whether the app can verify Platform's answers, and has the sync's peers as well (`live`). A new
 * block's short catch-up changes neither. `now` answers it at any moment. */
export function usePlatformReach(walletId: string): { reach: Reach; now: () => Reach } {
  const b = useBackend();
  const client = useQueryClient();
  const queryKey = dashpayKeys.syncInfo(walletId);
  // Drawn again only when the source changes, not at each of the sync's reads.
  void useQuery({ queryKey, queryFn: () => b.dashpaySyncStatus(walletId), enabled: !useIsTrezor(walletId), retry: false, select: (s) => s.quorumSource }).data;
  const now = () => {
    const sync = shownSync(b);
    if (awaitsMasternodes(sync, client.getQueryData<DashPaySyncStatus>(queryKey)?.quorumSource)) return "none";
    return sync!.connectedPeers > 0 ? "live" : "ready";
  };
  return { reach: useSyncExternalStore((l) => watchSync(b, l), now), now };
}

/** The open wallet's syncs, the network's first; `null` items are not on this network or wallet. */
export function useSyncItems(walletId: string | null): (SyncItem | null)[] {
  const b = useBackend();
  const sync = useSyncStatus().data;
  const coreOnly = useIsTrezor(walletId ?? "");
  const platform = useQuery({
    queryKey: dashpayKeys.syncInfo(walletId ?? ""),
    queryFn: () => b.dashpaySyncStatus(walletId!),
    enabled: walletId !== null && !coreOnly,
    retry: false,
    refetchInterval: (q) => (q.state.status === "error" || unsettled(platformItem(q.state.data)) ? SHIELDED_SCAN_POLL_MS : false),
  });
  const shielded = useShieldedSyncInfo(walletId ?? "", walletId !== null);
  useShieldedBind(walletId ?? "", shielded.data, walletId !== null);
  const lock = useLockStatus(walletId !== null).data?.state;
  if (walletId === null || coreOnly) return [coreItem(sync)];
  const source = platform.data?.quorumSource;
  return [
    coreItem(sync),
    besideNetwork(sync, platformItem(platform.data, platform.isError, lock), source),
    besideNetwork(sync, shieldedItem(shielded.data, shielded.isError), source),
  ];
}
