// What a flow has to know of the BIP39 word list to use a random recovery phrase.

import { BIP39_ENGLISH } from "../src/onboarding/bip39English.ts";

/** Whether the app suggests `word` once all but its last letter is typed: it offers the first five words that fit, and
 * after "ar" those do not reach "art". */
export const suggestedEarly = (word: string): boolean =>
  BIP39_ENGLISH.filter((w) => w.startsWith(word.slice(0, -1)))
    .slice(0, 5)
    .includes(word);
