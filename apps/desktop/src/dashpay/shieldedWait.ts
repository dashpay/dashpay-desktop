import { usePoolBalances, type ShieldedHold } from "../api/queries";
import { known } from "../format/homeBalance";
import { useShieldArriving } from "../transfer/shieldArriving";

/** What the Shielded balance holds and still gets (duffs, `null` for none or unread), as every screen that pays for a
 * username or an identity (`identityOnly`) judges it: `shieldedWaits`. */
export interface ShieldedWait {
  hold: ShieldedHold | null;
  balance: number | null;
  arriving: number | null;
  toFinish: number | null;
  /** Leads to the move that waits for the user's Finish. */
  finish: () => void;
}

export function useShieldedWait(walletId: string, identityOnly = false): ShieldedWait {
  const pools = usePoolBalances(walletId);
  return { hold: pools.shieldedHold, balance: known(pools.shielded) ? pools.shielded : null, ...useShieldArriving(walletId, identityOnly) };
}
