import { initials } from "../contacts/model";
import { t } from "../i18n";

interface WalletNameSource {
  name: string;
  customName?: string | null;
  dpnsUsername?: string | null;
  /** The wallet this one is a further account of (format/accounts.ts). */
  account?: { walletName: string; index: number } | null;
}

const usernameLabel = (username: string | null | undefined) => username?.trim().replace(/^@+/, "").replace(/\.dash$/i, "") || null;

/** The user's name, else the DPNS username as `name.dash`, else `null`. */
export function chosenName({ customName, dpnsUsername }: Pick<WalletNameSource, "customName" | "dpnsUsername">, liveUsername?: string | null): string | null {
  const username = usernameLabel(liveUsername) ?? usernameLabel(dpnsUsername);
  return customName?.trim() || (username ? `${username}.dash` : null);
}

/** The user's name, else the DPNS username as `name.dash`, else the default: an account's with its
 * wallet's name before it, as several wallets have an "Account 2". `liveUsername` is the main
 * identity's name as My Profile reads it, ahead of the summary's verified one, which the wallet
 * list may not have yet. */
export function walletDisplayName(wallet: WalletNameSource, liveUsername?: string | null): string {
  return chosenName(wallet, liveUsername) ?? (wallet.account ? `${wallet.account.walletName} · ${t("accounts.numbered", { number: wallet.account.index + 1 })}` : wallet.name);
}

/** Control characters and bidi formatting characters (U+061C, U+200E/U+200F, U+202A–U+202E,
 * U+2066–U+2069), which the engine refuses in a wallet name: a direction control can reorder the
 * text a name is shown in. */
const REFUSED_IN_NAME = /[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/;

export const hasRefusedNameCharacter = (text: string) => REFUSED_IN_NAME.test(text);

/** `text` without the characters the engine refuses in a name. */
export const withoutRefusedNameCharacters = (text: string) => text.replace(new RegExp(REFUSED_IN_NAME.source, "g"), "");

/** The wallet's avatar letters: a contact's from the same name (`initials`), without the `.dash` of a username. */
export function walletAvatarLetter(displayName: string): string {
  return initials(displayName.trim().replace(/\.dash$/i, ""));
}
