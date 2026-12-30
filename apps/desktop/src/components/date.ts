/** A WebKit date field can expose a two-digit year as a four-digit year in the 0001…0099 range. */
export function normalizeShortYear(text: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!match) return text;
  const year = Number(match[1]);
  return year >= 1 && year <= 99 ? `20${String(year).padStart(2, "0")}-${match[2]}-${match[3]}` : text;
}
