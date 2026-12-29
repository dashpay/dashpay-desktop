// A swap's deposit or a merchant's payment whose Dash moved from Shielded and which was not sent, as after the app was
// closed in between. Home says so, and where that Dash is. The engine's record of the move tells it, never a memory
// of the payment: one that may have been sent is not among them, and nothing here sends it.

import { onWalletRemoved } from "../../api/walletRemoved";
import { JOINT } from "./paymentMoves";
import { jointWaits } from "./payFunds";
import { isHeld, leftOf, type Left } from "./shieldedAlone";

const DISMISSED = "pay.unsent.dismissed";
const dismissedHere = new Set<string>();
const nameOf = (walletId: string, address: string) => `${DISMISSED}:${walletId}:${address}`;

function isDismissed(name: string): boolean {
  if (dismissedHere.has(name)) return true;
  try {
    return localStorage.getItem(name) === "1";
  } catch {
    return false;
  }
}

/** The addresses that Dash went to, and whether some of it is still on its way. */
export interface UnsentPayment {
  addresses: string[];
  coming: boolean;
}

/** What moved for payments that were not sent and is still there or on its way; `null` for nothing. To be asked only of
 * a wallet whose scan is done: another has not seen all it sent. */
export async function readUnsent(api: Parameters<typeof leftOf>[0], walletId: string): Promise<UnsentPayment | null> {
  const [alone, joint] = await Promise.all([leftOf(api, walletId), leftOf(api, walletId, JOINT)]);
  const stands = (l: Left) => l.duffs.length > 0 && !l.maybePaid && !isDismissed(nameOf(walletId, l.address));
  const found = [...alone.filter((l) => !isHeld(walletId, l.address)), ...(jointWaits(walletId) ? [] : joint)].filter(stands);
  if (found.length === 0) return null;
  return { addresses: found.map((l) => l.address), coming: found.some((l) => l.coming > 0) };
}

export function dismissUnsent(walletId: string, { addresses }: UnsentPayment): void {
  for (const address of addresses) {
    const name = nameOf(walletId, address);
    dismissedHere.add(name);
    try {
      localStorage.setItem(name, "1");
    } catch {
      // This window still remembers it.
    }
  }
}

/** The wallet was removed: what was put away of it is forgotten. */
onWalletRemoved((walletId) => {
  const of = nameOf(walletId, "");
  for (const name of dismissedHere) if (name.startsWith(of)) dismissedHere.delete(name);
  try {
    for (const name of Object.keys(localStorage)) if (name.startsWith(of)) localStorage.removeItem(name);
  } catch {
    // Nothing is stored where it can't be read.
  }
});
