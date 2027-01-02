// Dash in CoinJoin: one name, one figure, one place it counts and one action, for every screen that says anything
// about the coins mixing left on the CoinJoin account (Home, Send, Transfer, Top-up, Registration, the CoinJoin page).
//
// - The coins: the CoinJoin account's own, free (`coinjoinAccount`) or held after a mixing round (`heldFromMixing`).
//   No plain payment, move or asset lock takes them; the CoinJoin page frees them back to the Dash wallet.
// - The figure: `coinjoinAccount + heldFromMixing`, as the engine reports them. What can leave is `coinjoinMovable`
//   and `heldReturnable`: a coin that costs as much to spend as it is worth stays. Nothing else is called "in CoinJoin": a figure with mixing's earmark or ordinary-account
//   denominations in it (`poolBalance`, `mixingBalance`) is a different fact and is not said under this name.
// - Where it counts: in Home's Dash row on a phone while the mixer is idle (Home folds CoinJoin into Dash); while it
//   mixes, and always in a window, Home shows CoinJoin's money in its own Mixing and Mixed rows, so it is no part
//   of Dash and no Dash figure's difference names it.
// - The action: "Return to wallet", beside the figure. A screen frees them in place, over what was typed
//   (components/CoinJoinFree); `run` opens the CoinJoin page, where its move card frees them, for a screen with none.

import type { CoinJoinStatus } from "../api/generated/types";
import { navigate } from "../app/ui";
import { t } from "../i18n";

export interface CoinJoinMoney {
  /** In CoinJoin, duffs: `free + held`, and the coins too small to leave. */
  duffs: number;
  /** What "Move" takes of the CoinJoin account's free coins. */
  free: number;
  /** What "Return" recovers of the coins held after a mixing round. */
  held: number;
  /** Home's Dash row holds them: a phone, the mixer idle. */
  inHomeDash: boolean;
}

/** Dash in CoinJoin, or `null` while the status is unread or there is none. `phone`: the compact layout, where
 * Home folds an idle CoinJoin into Dash. */
export function coinJoinMoney(status: CoinJoinStatus | null | undefined, phone: boolean): CoinJoinMoney | null {
  if (!status || status.unavailable?.kind === "watchOnly") return null;
  const { coinjoinAccount, coinjoinMovable: free, heldFromMixing, heldReturnable: held } = status.balances;
  const duffs = coinjoinAccount + heldFromMixing;
  if (duffs === 0) return null;
  return { duffs, free, held, inHomeDash: phone && status.state === "idle" };
}

/** Its name with its figure: "2.22 in CoinJoin". */
export const inCoinJoinText = (amount: string): string => t("home.core.gap.coinjoin", { amount });

/** The action that frees it, everywhere it is offered. */
export const COINJOIN_FREE_ACTION = {
  get label() {
    return t("coinjoin.move.returnToCore.open");
  },
  run: () => navigate("coinJoin"),
};
