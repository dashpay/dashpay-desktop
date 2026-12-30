// The syncs the status bar and Sync progress list (format/syncItems.ts), read for the open wallet.
// Platform and Shielded are read again every few seconds while one is still syncing or its read
// failed, as their progress comes with no event; never while the window is hidden (TanStack's
// default). Shielded's is the read that answers while a pass holds the note store.

import { useQuery } from "@tanstack/react-query";
import { dashpayKeys } from "../dashpay/queries";
import { awaitsMasternodes, besideNetwork, coreItem, platformItem, shieldedItem, type SyncItem } from "../format/syncItems";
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
