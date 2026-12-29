import { describe, expect, it } from "vitest";
import { historyFilterCannotMatch, historySearchTooLong, MAX_SEARCH_TEXT } from "./filter";

describe("history search length", () => {
  it("counts Unicode scalar values, not UTF-16 code units", () => {
    expect(historySearchTooLong("😀".repeat(MAX_SEARCH_TEXT))).toBe(false);
    expect(historySearchTooLong("😀".repeat(MAX_SEARCH_TEXT + 1))).toBe(true);
  });

  it("keeps null and absent text matchable", () => {
    expect(historyFilterCannotMatch({ text: null })).toBe(false);
    expect(historyFilterCannotMatch({})).toBe(false);
  });
});
