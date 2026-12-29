/** A typed amount as every reader of one takes it: with "." for its point, as the app writes amounts in every language.
 * A comma counts as the point where it can be nothing else ("12,5", "0,234", "1 234,50"). What could be two numbers is
 * refused (`null`), never guessed: "1,234" is 1234 to one reader and 1.234 to another. Text without a comma comes back
 * as it was typed, for the reader's own rules; where numbers grouped with points stand beside the field
 * (`pointGroups`), "1.234" is refused too. The field keeps what was typed: only readers call this. */
export function typedAmount(text: string, pointGroups = false): string | null {
  const mark = text.includes(",") ? "," : pointGroups ? "." : null;
  if (mark === null || !text.includes(mark)) return text;
  const [whole, part, ...more] = text.trim().split(mark);
  if (more.length > 0 || !/^\d*$/.test(part)) return mark === "," ? null : text;
  if (part.length === 3 && /^[1-9]\d{0,2}$/.test(whole)) return null;
  if (mark === ".") return text;
  return /^(?:\d*|\d{1,3}(?:\s\d{3})+)$/.test(whole) ? `${whole.replace(/\s/g, "")}.${part}` : null;
}
