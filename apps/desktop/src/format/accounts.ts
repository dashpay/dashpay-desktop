// Accounts under a wallet (docs/design/ACCOUNTS.md): each is a wallet of its own to the engine, and
// says which wallet it is an account of. Lists nest them; nothing adds two of them up.

import { t } from "../i18n";
import { chosenName, walletAvatarLetter, walletDisplayName } from "./walletName";

interface Accounted {
  walletId: string;
  name: string;
  customName: string | null;
  dpnsUsername: string | null;
  account: { walletId: string; index: number; walletName: string } | null;
}

export interface WalletGroup<T> {
  /** The wallet: its own first account. */
  wallet: T;
  /** The wallet and its further accounts by number; only the wallet when it has none. */
  accounts: T[];
}

/** `wallets` in their order, each with its accounts. An account whose wallet isn't listed (closed, or not
 * on this device) is a group of its own. */
export function walletGroups<T extends Pick<Accounted, "walletId" | "account">>(wallets: readonly T[]): WalletGroup<T>[] {
  const ids = new Set(wallets.map((w) => w.walletId));
  const nested = (w: T) => w.account !== null && ids.has(w.account.walletId);
  return wallets
    .filter((w) => !nested(w))
    .map((wallet) => ({
      wallet,
      accounts: [
        wallet,
        ...wallets.filter((w) => w.account?.walletId === wallet.walletId).sort((a, b) => a.account!.index - b.account!.index),
      ],
    }));
}

/** What a wallet with several accounts is called above them: its own name, never a username, which is its
 * first account's. */
export const groupName = (wallet: Pick<Accounted, "name" | "customName">): string => wallet.customName?.trim() || wallet.name;

/** An account's name among its wallet's: its username or the name the user gave it, else its number. The
 * first account has no name of its own, as the user's name is the wallet's. */
export function accountName(wallet: Omit<Accounted, "walletId">, liveUsername?: string | null): string {
  const own = wallet.account ? wallet : { ...wallet, customName: null };
  return chosenName(own, liveUsername) ?? t("accounts.numbered", { number: (wallet.account?.index ?? 0) + 1 });
}

/** Its avatar's letters: an account without a name of its own has its number, as they would all be "A". `name`
 * is what the list calls it, with or without its wallet's before it. */
export function accountLetters(wallet: Omit<Accounted, "walletId">, name: string): string {
  const numbered = accountName({ ...wallet, customName: null, dpnsUsername: null });
  return name === numbered || name.endsWith(` · ${numbered}`) ? String((wallet.account?.index ?? 0) + 1) : walletAvatarLetter(name);
}

/** What the window says it shows: a wallet with several accounts says which one. */
export function shownName(wallet: Accounted, wallets: readonly Pick<Accounted, "account">[], liveUsername?: string | null): string {
  const first = wallet.account === null && wallets.some((w) => w.account?.walletId === wallet.walletId);
  return first ? (chosenName({ ...wallet, customName: null }, liveUsername) ?? `${groupName(wallet)} · ${accountName(wallet)}`) : walletDisplayName(wallet, liveUsername);
}

/** The wallet whose recovery phrase restores `walletId`: of an account its wallet, while that is here. */
export function phraseWallet(walletId: string, wallets: readonly Pick<Accounted, "walletId" | "account">[] | undefined): string {
  const of = wallets?.find((w) => w.walletId === walletId)?.account?.walletId;
  return of !== undefined && wallets?.some((w) => w.walletId === of) ? of : walletId;
}
