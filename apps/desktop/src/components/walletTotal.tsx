import type { ReactNode } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { settledBalance, useBalance, useIncomingTransfers, usePoolBalances } from "../api/queries";
import { useUi } from "../app/ui";
import { useDisplay } from "../format/display";
import { homeBalance } from "../format/homeBalance";
import { AmountText } from "./basics";

/** What one wallet or account holds, as its Home counts it, in duffs; `null` while a part of it is still being
 * read or could not be read, as a partial total is not what it holds. */
export function useWalletTotal(walletId: string): number | null {
  const balance = settledBalance(useBalance(walletId).data ?? null);
  const { shieldedDisplay: shielded, platform } = usePoolBalances(walletId);
  const incoming = (useIncomingTransfers(walletId).data ?? []).reduce((sum, t) => sum + t.duffs, 0);
  if (!balance || [shielded, platform].some((r) => r === "loading" || r === "failed")) return null;
  return homeBalance(balance, shielded, platform, undefined, undefined, incoming).total;
}

/** `useWalletTotal` as a list shows it: hidden with the other balances, and `otherwise` while it isn't known. */
export function WalletTotal({ walletId, network, className, testId, otherwise = null }: { walletId: string; network: NetworkInfo; className?: string; testId?: string; otherwise?: ReactNode }) {
  const total = useWalletTotal(walletId);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  if (total === null) return otherwise;
  return <AmountText className={className} testId={testId} text={discreet ? shown.masked() : shown.brief(total)} unitName={shown.name} glyph={false} />;
}
