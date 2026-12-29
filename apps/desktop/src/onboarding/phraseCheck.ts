// The written-down check (D4): four of the phrase's words asked in order, from their chips and two
// decoys. Shared by onboarding and the backup from Home or Security.

export const systemRandom = () => crypto.getRandomValues(new Uint32Array(1))[0] / 2 ** 32;

/** One word chip on the verify screen. */
export interface VerifyChip {
  id: number;
  word: string;
  used: boolean;
}

export function shuffled<T>(items: T[], random: () => number): T[] {
  const out = [...items];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

/** Phrase positions (0-based, ascending) to ask, and the chips to pick them from. `asked`: the
 * positions dw-app chose for its check (src/phrase_backup.rs); without them, four at random. */
export function drawChallenge(words: string[], random: () => number, asked?: number[]): { challenge: number[]; chips: VerifyChip[] } {
  const given = asked?.filter((i) => Number.isInteger(i) && i >= 0 && i < words.length);
  const positions = shuffled(
    words.map((_, i) => i),
    random,
  );
  const size = Math.min(4, words.length);
  const picked = given && given.length > 0 ? new Set(given) : null;
  const challenge = picked ? [...picked].sort((a, b) => a - b) : positions.slice(0, size).sort((a, b) => a - b);
  if (picked) positions.sort((a, b) => Number(picked.has(b)) - Number(picked.has(a)));
  const askedWords = new Set(challenge.map((i) => words[i]));
  const decoys = [...new Set(positions.slice(challenge.length).map((i) => words[i]).filter((w) => !askedWords.has(w)))].sort().slice(0, 2);
  const chipWords = shuffled([...challenge.map((i) => words[i]), ...decoys], random);
  return { challenge, chips: chipWords.map((word, id) => ({ id, word, used: false })) };
}
