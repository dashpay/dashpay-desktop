// Recovery-phrase helpers that need no engine: word counts, normalization and suggestions
// (IOS-002, IOS-007). The checksum and the word lists of every language are the engine's
// (`checkMnemonic`).

import type { MnemonicLanguageName } from "../api/generated/types";
import { BIP39_ENGLISH } from "./bip39English";
import { BIP39_LANGUAGES, BIP39_WORDLISTS } from "./bip39Wordlists";

/** Word counts a recovery phrase may have (IOS-007, QT-104). */
export const RESTORE_COUNTS: ReadonlySet<number> = new Set([12, 15, 18, 21, 24]);
/** Word counts offered when creating a wallet (IOS-002). */
export const CREATE_COUNTS = [12, 24] as const;
export type CreateCount = (typeof CREATE_COUNTS)[number];

/** Lower case, words joined by single spaces. */
export function normalizePhrase(text: string): string {
  return text.toLowerCase().split(/\s+/u).filter(Boolean).join(" ");
}

/** The words of a normalized phrase. */
export const wordsOf = (phrase: string): string[] => (phrase ? phrase.split(" ") : []);

const WORD_SETS: Readonly<Record<MnemonicLanguageName, ReadonlySet<string>>> = Object.fromEntries(
  BIP39_LANGUAGES.map((lang) => [lang, new Set(BIP39_WORDLISTS[lang])]),
) as unknown as Record<MnemonicLanguageName, ReadonlySet<string>>;

function suggestionsFrom(list: readonly string[], lower: string, limit: number): string[] {
  if (!lower) return [];
  const found: string[] = [];
  for (const w of list) {
    if (w.startsWith(lower)) found.push(w);
    if (found.length === limit) break;
  }
  return found.length === 1 && found[0] === lower ? [] : found;
}

/** English words starting with `prefix` (case-insensitive), at most `limit`. Empty for an empty
 * prefix or when the prefix is already the only match. */
export function suggestions(prefix: string, limit = 5): string[] {
  return suggestionsFrom(BIP39_ENGLISH, prefix.normalize("NFC").toLowerCase(), limit);
}

/** Word suggestions for the word being typed in `text`, drawn from the BIP39 language of the
 * phrase (#2449). Earlier words in no list (typos) are ignored. While the language is still
 * ambiguous, English chips are never offered for a prefix that is already a complete word in
 * another supported list. */
export function suggestionsForPhrase(text: string, hint: MnemonicLanguageName | null = null, limit = 5): string[] {
  const lower = partialWord(text).normalize("NFC").toLowerCase();
  if (!lower) return [];
  const known = wordsOf(normalizePhrase(text).normalize("NFC"))
    .slice(0, -1)
    .filter((w) => BIP39_LANGUAGES.some((lang) => WORD_SETS[lang].has(w)));
  if (hint && known.every((w) => WORD_SETS[hint].has(w))) {
    return suggestionsFrom(BIP39_WORDLISTS[hint], lower, limit);
  }
  const holding = BIP39_LANGUAGES.filter((lang) => known.every((w) => WORD_SETS[lang].has(w)));
  const candidates = holding.length > 0 ? holding : BIP39_LANGUAGES;
  if (candidates.length === 1) return suggestionsFrom(BIP39_WORDLISTS[candidates[0]], lower, limit);
  const matching = candidates.filter((lang) => BIP39_WORDLISTS[lang].some((w) => w.startsWith(lower)));
  if (matching.length === 0) return [];
  if (matching.length === 1) return suggestionsFrom(BIP39_WORDLISTS[matching[0]], lower, limit);
  if (matching.includes("english")) {
    if (WORD_SETS.english.has(lower)) return suggestionsFrom(BIP39_ENGLISH, lower, limit);
    if (matching.some((lang) => lang !== "english" && WORD_SETS[lang].has(lower))) return [];
    return suggestionsFrom(BIP39_ENGLISH, lower, limit);
  }
  if (matching.some((lang) => WORD_SETS[lang].has(lower))) return [];
  return suggestionsFrom(BIP39_WORDLISTS[matching[0]], lower, limit);
}

/** The word being typed in an English phrase can no longer become a word: no English word starts
 * with it, and at least one word before it is typed and every one is English (the first word, or
 * another language's phrase, is never judged early). */
export function deadEndWord(text: string): boolean {
  const typed = partialWord(text).toLowerCase();
  if (!typed || BIP39_ENGLISH.some((w) => w.startsWith(typed))) return false;
  const before = text.toLowerCase().split(/\s+/u).filter(Boolean).slice(0, -1);
  return before.length > 0 && before.every((w) => WORD_SETS.english.has(w));
}

/** The word being typed: the last one, unless the text ends in whitespace. */
export function partialWord(text: string): string {
  if (!text || /\s$/u.test(text)) return "";
  return text.split(/\s+/u).at(-1) ?? "";
}

/** `text` with its last, partly typed word replaced by `word` and a space after it. */
export function completeWord(text: string, word: string): string {
  const partial = partialWord(text);
  return `${text.slice(0, text.length - partial.length)}${word} `;
}
