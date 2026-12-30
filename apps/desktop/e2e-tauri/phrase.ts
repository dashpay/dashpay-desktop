// What a flow has to know of the BIP39 word list to use a random recovery phrase.

import { BIP39_ENGLISH } from "../src/onboarding/bip39English.ts";

/** Whether a flow can type `word` without its last letter and then pick it: the app offers the first five words that fit,
 * and after "ar" those do not reach "art". What is left of "card" is a word itself, and may already end a valid phrase:
 * the app then offers none. */
export const suggestedEarly = (word: string): boolean => {
  const typed = word.slice(0, -1);
  return (
    !BIP39_ENGLISH.includes(typed) &&
    BIP39_ENGLISH.filter((w) => w.startsWith(typed))
      .slice(0, 5)
      .includes(word)
  );
};
