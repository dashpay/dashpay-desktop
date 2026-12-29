// Which balances a phone leaves out while they say nothing (W4), decided here for every screen that
// lists them (Home's breakdown, Receive's tabs). Platform stays out while it is zero and the wallet
// has no identity; Shielded while it is zero and was never used. A window lists every pool, as
// before. A balance that is not read yet, or failed, is never left out: it may not be zero.

import { useQuery } from "@tanstack/react-query";
import { keys, useBackend, usePoolBalances, useShieldedHistory } from "../api/queries";
import { device } from "../app/device";
import type { PoolReading } from "./homeBalance";

export interface QuietInputs {
  platform: PoolReading;
  shielded: PoolReading;
  /** The wallet has an identity; `undefined` while unknown. */
  identity: boolean | undefined;
  /** Shielded has history, pending credits or a hold; `undefined` while unknown. */
  shieldedUsed: boolean | undefined;
}

export interface QuietPools {
  platform: boolean;
  shielded: boolean;
  /** Every read behind the answer has come in (always, in a window): a screen that would drop a
   * choice once they land can wait for this rather than show it and take it away. */
  settled?: boolean;
}

/** The pools left out. Unknown identity or history counts as none: a zero balance hides either way
 * until they say otherwise. */
export function quietPools(i: QuietInputs, phone: boolean = device.info.mobile): QuietPools {
  if (!phone) return { platform: false, shielded: false };
  return { platform: i.platform === 0 && i.identity !== true, shielded: i.shielded === 0 && i.shieldedUsed !== true };
}

/** `shown`: the pools as the screen counts them (Home's last figures while they are read again). */
export function useQuietPools(walletId: string, shown?: { shielded: PoolReading; platform: PoolReading }): QuietPools {
  const pools = usePoolBalances(walletId);
  const b = useBackend();
  const phone = device.info.mobile;
  // The identities page's read; a window never asks.
  const identities = useQuery({ queryKey: keys.identities(walletId), queryFn: () => b.identities(walletId), enabled: phone });
  // Shielded history, the read Home and Activity make (one reader per key); a window never asks here.
  const history = useShieldedHistory(walletId, phone);
  const shieldedUsed = (history.data?.length ?? 0) > 0 || BigInt(pools.shieldedPendingCredits) > 0n || pools.shieldedHold !== null ? true : history.isSuccess ? false : undefined;
  const shielded = shown?.shielded ?? pools.shieldedDisplay ?? pools.shielded;
  const platform = shown?.platform ?? pools.platform;
  const read = (r: PoolReading) => r !== "loading";
  const settled = !phone || (read(platform) && read(shielded) && !identities.isPending && !history.isPending);
  return {
    ...quietPools({
      platform,
      shielded,
      identity: identities.data ? identities.data.length > 0 : undefined,
      shieldedUsed,
    }, phone),
    settled,
  };
}
