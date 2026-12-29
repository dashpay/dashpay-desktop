// What the engine keeps of the Dash a swap's deposit or a merchant's payment request moved from Shielded before it was
// sent. Such a payment has no order that outlives the app: a swap asked for again is quoted anew. So its moves go by
// the wallet, under one name for the payments Shielded makes alone and one for those both balances make. Written
// before anything of a move is sent, and removed with the wallet: a payment after a restart finds them here.

import type { Backend } from "../../api/backend";
import type { PurchaseIntent, PurchaseMove } from "../../api/generated/types";

const PROVIDER = "payment";

/** The payments Shielded makes alone: the coins at a move's address are for the next of them. */
export const ALONE = { provider: PROVIDER, order: "alone" } as const;
/** The payments both balances make: a move's Dash is the Dash wallet's. */
export const JOINT = { provider: PROVIDER, order: "joint" } as const;

/** `purchase` is a payment's with no order of its own, not a gift card's. */
export const sharesMoves = (purchase: Pick<PurchaseIntent, "provider">): boolean => purchase.provider === PROVIDER;

/** How long a move counts as on its way, whatever the engine still waits for: one that never lands doesn't hold up
 * every payment after it. */
const ARRIVES_WITHIN_S = 24 * 60 * 60;

/** The moves made for any payment of `of`, the oldest first. */
export const movesOf = async (api: Pick<Backend, "purchaseMoves">, walletId: string, of: typeof ALONE | typeof JOINT): Promise<PurchaseMove[]> =>
  asKept(await api.purchaseMoves(walletId, of.provider, of.order));

export const asKept = (moves: PurchaseMove[]): PurchaseMove[] =>
  moves.map((m) => (m.arriving && Date.now() / 1000 >= m.at + ARRIVES_WITHIN_S ? { ...m, arriving: false } : m));
