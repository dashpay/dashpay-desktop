/** The engine's maximum history search length, measured in Unicode scalar values. */
export const MAX_SEARCH_TEXT = 256;

/** A history search this long is refused by the engine. */
export function historySearchTooLong(text: string | null | undefined): boolean {
  return text != null && [...text].length > MAX_SEARCH_TEXT;
}

export function historyFilterCannotMatch(filter: { text?: string | null }): boolean {
  return historySearchTooLong(filter.text);
}
