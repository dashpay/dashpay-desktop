// The copy the scripts expect, read from the catalog the app ships, so a wording change
// moves the expectation with it: a script checks the kind of message (a wrong passphrase, the
// attempts left, a wait), not one sentence.

import { lock } from "../src/i18n/catalog/lock.ts";
import { onboarding } from "../src/i18n/catalog/onboarding.ts";
import { settings } from "../src/i18n/catalog/settings.ts";

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** A catalog string as a pattern source: each `{placeholder}` matches `fill`. */
const pattern = (s: string, fill: string) => escape(s).replace(/\\\{\w+\\\}/g, fill);

/** "{count} attempts remaining", for `left` attempts or (without it) any count. */
export function attemptsRemaining(left?: number): RegExp {
  if (left === undefined) return new RegExp(`(?:${pattern(lock.attemptsRemaining.one, "1")}|${pattern(lock.attemptsRemaining.other, "\\d+")})`);
  return new RegExp(pattern(left === 1 ? lock.attemptsRemaining.one : lock.attemptsRemaining.other, String(left)));
}

/** A wrong passphrase refused; with `left` ("any" for any count), followed by the attempts remaining. */
export function wrongPassphrase(left?: number | "any"): RegExp {
  const refused = escape(lock.wrongPassphrase);
  if (left === undefined) return new RegExp(refused);
  return new RegExp(`${refused}.*${attemptsRemaining(left === "any" ? undefined : left).source}`);
}

/** The vault's wait after too many wrong passphrases. */
export const tryAgainIn = new RegExp(pattern(lock.tryAgainIn, ".+"));

/** Delete All's stop when every wallet went but the vault's own deletion failed with the storage
 * class (its data folder could not be written); another class says another reason. */
export const vaultKeptStorage = new RegExp(pattern(settings.security.vaultKept, escape(onboarding.failure.storage)));

/** A recovery phrase's word that is not in the word list, named. */
export const unknownWord = (word: string) => new RegExp(pattern(onboarding.phrase.unknownWord, escape(word)));
