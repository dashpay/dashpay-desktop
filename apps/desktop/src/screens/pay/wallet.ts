// Pay ▸ To one of this app's other wallets: display name, avatar metadata, matching, and chip labels,
// mirroring contacts (`contact.ts`) so wallet-to-wallet sends work and feel first-class.

import type { WalletSummary } from "../../api/generated/types";
import type { WalletDashPayInfo } from "../../api/queries";
import { accountLetters, phraseWallet, shownName } from "../../format/accounts";
import { t } from "../../i18n";

/** Another open wallet in this app that Pay can send to directly. */
export interface WalletPayee {
  walletId: string;
  name: string;
  /** `@username` when a custom wallet name hides its DPNS username; `null` otherwise. */
  sub: string | null;
  letters: string;
  /** Main DashPay identity of the target wallet, if any (for its own verified avatar picture). */
  identity: string | null;
  watchOnly: boolean;
  /** An account of the same wallet as the one that pays: a public payment shows that they belong together. */
  sameWallet: boolean;
}

const cleanUsername = (username: string | null | undefined): string | null =>
  username?.trim().replace(/^@+/, "").replace(/\.dash$/i, "") || null;

/** The wallet payee and receive address as Review showed them, kept for the send that follows. */
export interface ReviewedWallet {
  wallet: WalletPayee;
  address: string;
  fromName: string | null;
  note: string;
}

/** Builds a `WalletPayee` using the same display-name and avatar rules as the wallet switcher. `wallets`: all that
 * are open, `currentWalletId` the one that pays. */
export function walletPayeeOf(wallet: WalletSummary, dashPay?: WalletDashPayInfo, wallets: readonly WalletSummary[] = [wallet], currentWalletId = ""): WalletPayee {
  const name = shownName(wallet, wallets, dashPay?.mainName);
  const username = cleanUsername(dashPay?.mainName) ?? cleanUsername(wallet.dpnsUsername);
  const sub =
    username !== null && name.toLocaleLowerCase() !== `${username}.dash`.toLocaleLowerCase()
      ? `@${username}`
      : null;
  return {
    walletId: wallet.walletId,
    name,
    sub,
    letters: accountLetters(wallet, name),
    identity: dashPay?.identity ?? null,
    watchOnly: wallet.watchOnly,
    sameWallet: wallets.some((w) => w.walletId === currentWalletId && phraseWallet(w) === phraseWallet(wallet)),
  };
}

/** Every other loaded wallet, in registry order, formatted for Pay's picker and search. */
export function otherWalletPayees(
  wallets: readonly WalletSummary[],
  currentWalletId: string,
  dashPay?: ReadonlyMap<string, WalletDashPayInfo>,
): WalletPayee[] {
  return wallets
    .filter((w) => w.walletId !== currentWalletId)
    .map((w) => walletPayeeOf(w, dashPay?.get(w.walletId), wallets, currentWalletId));
}

/** Wallets matching a typed recipient query (case-insensitive), prefix matches ranked first. */
export function walletMatches(wallets: readonly WalletPayee[], query: string): WalletPayee[] {
  const typed = query.trim().replace(/^@+/, "").toLocaleLowerCase();
  if (!typed) return [];
  const fields = (w: WalletPayee): string[] => {
    const out = [w.name.toLocaleLowerCase()];
    const bare = w.name.replace(/\.dash$/i, "").toLocaleLowerCase();
    if (bare !== out[0]) out.push(bare);
    if (w.sub) out.push(w.sub.replace(/^@+/, "").toLocaleLowerCase());
    return out;
  };
  const hits = wallets.filter((w) => fields(w).some((f) => f.includes(typed)));
  const rank = (w: WalletPayee) => (fields(w).some((f) => f.startsWith(typed)) ? 0 : 1);
  return hits.sort((a, b) => rank(a) - rank(b));
}

/** Subtitle shown on the picked wallet chip and confirm row: "My wallet", "Watch-only" for a wallet
 * this app cannot spend from, and `@username` when set. */
export function walletChipSubtitle(wallet: Pick<WalletPayee, "sub" | "watchOnly">): string {
  return walletSubtitleParts(wallet).join(" · ");
}

/** The subtitle's parts, each drawn whole: a phone breaks the subtitle only between them. */
export function walletSubtitleParts(wallet: Pick<WalletPayee, "sub" | "watchOnly">): string[] {
  return [t("pay.recipient.myWallet"), wallet.watchOnly ? t("pay.recipient.watchOnly") : null, wallet.sub].filter((p): p is string => !!p);
}

/** Optional quiet right-side label in the picker row (never a blocker: watch-only wallets can receive). */
export function walletRowReason(wallet: Pick<WalletPayee, "watchOnly">): string | null {
  return wallet.watchOnly ? t("pay.recipient.watchOnly") : null;
}
