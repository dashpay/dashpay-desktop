import { clearWalletTxNotes } from "../history/notes";
import { forgetHiddenPayments } from "../transfer/hiddenPayments";
import { forgetBackupReminder } from "./backupReminder";
import { forgetBip39Restore } from "./bip39Restore";
import { forgetCreatedWallet } from "./createdWallet";
import { forgetHomeCardHint } from "./homeCardHint";
import { forgetJoinRow } from "./homeJoinRow";
import { forgetKeepFileRead } from "./keepFile";
import { forgetLegacyPools } from "./lastPools";
import { forgetPhraseBackup } from "./phraseBackup";

const LAST_WALLET_PREFIX = "dashpay.last-wallet:";
const COINJOIN_EXPLAINER_PREFIX = "dashpay.coinjoin.explainer.seen:";
const GIFT_FAVORITES_PREFIX = "dashpay.gift-favorites:";

export function giftFavoritesKey(walletId: string, network: string, country: string): string {
  return `${GIFT_FAVORITES_PREFIX}${walletId}:${network}:${country}`;
}

export function readGiftFavorites(key: string): Set<string> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return new Set(Array.isArray(value) ? value.filter((entry) => typeof entry === "string") : []);
  } catch {
    return new Set();
  }
}

export function writeGiftFavorites(key: string, favorites: ReadonlySet<string>): void {
  try {
    if (favorites.size) localStorage.setItem(key, JSON.stringify([...favorites]));
    else localStorage.removeItem(key);
  } catch {
    return;
  }
}

function storageKeys(): string[] {
  if (typeof localStorage === "undefined") return [];
  if (typeof localStorage.length === "number" && typeof localStorage.key === "function") {
    const out: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k !== null) out.push(k);
    }
    return out;
  }
  return Object.keys(localStorage);
}

/** Clears per-wallet metadata kept in browser local storage once `walletId` has been removed or
 * wiped, without touching other wallets or global UI preferences. */
export function forgetWalletLocalState(walletId: string): void {
  clearWalletTxNotes(walletId);
  forgetBackupReminder(walletId);
  forgetBip39Restore(walletId);
  forgetCreatedWallet(walletId);
  forgetJoinRow(walletId);
  forgetHomeCardHint(walletId, storageKeys());
  forgetPhraseBackup(walletId);
  forgetKeepFileRead(walletId);
  forgetLegacyPools(walletId, storageKeys());
  forgetHiddenPayments(walletId, storageKeys());
  try {
    localStorage.removeItem(`${COINJOIN_EXPLAINER_PREFIX}${walletId}`);
    for (const k of storageKeys()) {
      if (k.startsWith(`${GIFT_FAVORITES_PREFIX}${walletId}:`)) localStorage.removeItem(k);
      if (k.startsWith(LAST_WALLET_PREFIX) && localStorage.getItem(k) === walletId) {
        localStorage.removeItem(k);
      }
    }
  } catch {
    // Ignore restricted storage contexts.
  }
}
