/** Which DashPay row Home showed after its last read, per network and wallet: nothing, the
 * join offer, or another card. It holds only that word, in the web view's storage, read once the wallet
 * is open and Home draws, and is deleted with the wallet. A phone's wallet last seen with nothing says nothing
 * while its status is read again, so no "Looking…" row comes and goes; one last seen with the offer has it from the
 * next start on, not first the card that waits for the sync. The read always decides. */
export type HomeCardHint = "none" | "join" | "card";

const PREFIX = "dashpay.home.card:";
const HINTS: readonly string[] = ["none", "join", "card"] satisfies HomeCardHint[];

const key = (network: string, walletId: string) => `${PREFIX}${network}:${walletId}`;

export function readHomeCardHint(network: string, walletId: string): HomeCardHint | null {
  try {
    const value = localStorage.getItem(key(network, walletId));
    return value !== null && HINTS.includes(value) ? (value as HomeCardHint) : null;
  } catch {
    return null;
  }
}

export function keepHomeCardHint(network: string, walletId: string, hint: HomeCardHint): void {
  try {
    if (localStorage.getItem(key(network, walletId)) !== hint) localStorage.setItem(key(network, walletId), hint);
  } catch {
    return;
  }
}

/** Deletes `walletId`'s hint on every network. */
export function forgetHomeCardHint(walletId: string, storageKeys: readonly string[]): void {
  try {
    for (const k of storageKeys) if (k.startsWith(PREFIX) && k.endsWith(`:${walletId}`)) localStorage.removeItem(k);
  } catch {
    return;
  }
}
