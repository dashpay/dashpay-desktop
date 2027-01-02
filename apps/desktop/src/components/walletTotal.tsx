import type { ReactNode } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { settledBalance, useBalance, useIncomingTransfers, usePendingPlatformFunds, usePoolBalances, useReadWhileMoving, useShieldedStatus, useUnfinishedTransfers } from "../api/queries";
import { useUi } from "../app/ui";
import { useDisplay } from "../format/display";
import { homeBalance } from "../format/homeBalance";
import { restoredPending, withoutPendingShields } from "../recovery/model";
import { finishableFunds, listedInFlight } from "../transfer/pendingFinish";
import { AmountText } from "./basics";

/** What one wallet or account holds, as its Home counts it, in duffs; `null` while a part of it is still being
 * read or could not be read, as a partial total is not what it holds. */
export function useWalletTotal(walletId: string): number | null {
  const balance = settledBalance(useBalance(walletId).data ?? null);
  const { shieldedDisplay, platform } = usePoolBalances(walletId);
  const status = useShieldedStatus(walletId);
  const shielded = status.data?.account === "watchOnly" ? "absent" : shieldedDisplay;
  const incoming = useIncomingTransfers(walletId);
  const fundsRead = usePendingPlatformFunds(walletId);
  const funds = fundsRead.isError ? null : fundsRead.data;
  const shields = status.isError ? null : status.data?.pendingShields;
  useReadWhileMoving(walletId, [...(shields ?? []), ...finishableFunds(funds)].some((l) => !l.proved));
  const unfinished = useUnfinishedTransfers(walletId);
  const unread = [status, incoming, fundsRead, unfinished].some((q) => q.isPending) || [shielded, platform].some((r) => r === "loading" || r === "failed");
  if (!balance || unread) return null;
  const moving = listedInFlight(shields, funds, restoredPending(withoutPendingShields(unfinished.data, shields))) + (incoming.data ?? []).reduce((sum, t) => sum + t.duffs, 0);
  return homeBalance(balance, shielded, platform, undefined, undefined, moving).total;
}

/** `useWalletTotal` as a list shows it: hidden with the other balances, and `otherwise` while it isn't known. */
export function WalletTotal({ walletId, network, className, testId, otherwise = null }: { walletId: string; network: NetworkInfo; className?: string; testId?: string; otherwise?: ReactNode }) {
  const total = useWalletTotal(walletId);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  if (total === null) return otherwise;
  return <AmountText className={className} testId={testId} text={discreet ? shown.masked() : shown.brief(total)} unitName={shown.name} glyph={false} />;
}
