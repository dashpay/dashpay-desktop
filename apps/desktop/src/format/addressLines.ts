// A directory's address as the provider gave it, without its exact repeats: a run of two or more words
// said twice in a row ("Ste 2036 Ste 2036"), and a line that repeats the one before. A single word said
// twice is left alone: it can be a place's own name ("Walla Walla", "Bora Bora").

/** `text` with each run of two or more words that follows itself said once. */
export function collapseRepeat(text: string): string {
  const words = text.trim().split(/\s+/);
  for (let k = Math.floor(words.length / 2); k >= 2; k--) {
    for (let i = 0; i + 2 * k <= words.length; i++) {
      const a = words.slice(i, i + k);
      const b = words.slice(i + k, i + 2 * k);
      if (a.every((w, j) => w.toLowerCase() === b[j].toLowerCase())) return collapseRepeat([...words.slice(0, i + k), ...words.slice(i + 2 * k)].join(" "));
    }
  }
  return words.join(" ");
}

/** The lines with each one's repeats collapsed and a line the same as the one before dropped. */
export function addressLines(lines: readonly string[]): string[] {
  const out: string[] = [];
  for (const line of lines) {
    const said = collapseRepeat(line);
    if (said !== "" && said.toLowerCase() !== out[out.length - 1]?.toLowerCase()) out.push(said);
  }
  return out;
}
