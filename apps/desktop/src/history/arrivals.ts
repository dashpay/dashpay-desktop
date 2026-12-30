// What every view of Activity knows about the reads that say what a move between the wallet's own balances brought
// (`arrivalGap`).

import { useMemo } from "react";
import { usePendingPlatformFunds, usePlatformActivity, useShieldedHistory, useShieldedStatus } from "../api/queries";
import type { ShieldLocks } from "./shieldLocks";
import { pendingFundTxids, pendingShieldDispatches, type ArrivalReads } from "./sourceRows";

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
