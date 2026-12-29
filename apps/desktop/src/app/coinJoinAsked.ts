// Whether a wallet has asked for CoinJoin (history/activityTypes.ts `hasMixed`): a phone offers CoinJoin's
// starting points only to such a wallet. Decided by the wallet's CoinJoin status, the read Home and every
// CoinJoin screen share. Nothing is written anywhere: once a read said yes, this session's memory keeps it, so
// a row that showed stays while the session lasts (a lock, a wallet switch, a read that later says idle).

import type { CoinJoinStatus } from "../api/generated/types";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { hasMixed } from "../history/activityTypes";

const asked = new Set<string>();

export function coinJoinAsked(walletId: string, status: CoinJoinStatus | null | undefined): boolean {
  if (hasMixed(status)) asked.add(walletId);
  return asked.has(walletId);
}

/** The predicate for a wallet; a screen opened before Home reads the status itself. */
export function useCoinJoinAsked(walletId: string | null | undefined): boolean {
  const status = useCoinJoinStatus(walletId ?? "", !!walletId).data;
  return !!walletId && coinJoinAsked(walletId, status);
}
