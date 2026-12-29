import { describe, expect, it } from "vitest";
import { headThatFits } from "./AddressLine";

// The one-line identifier's cut (A-26): the longest start that fits with the ellipsis, measured.
describe("headThatFits", () => {
  const width = (t: string) => t.length * 10;
  it("keeps the whole head when it fits", () => {
    expect(headThatFits("abcdef", 60, width)).toBe("abcdef");
  });
  it("cuts to the longest start that fits with one ellipsis, no space", () => {
    expect(headThatFits("abcdefghij", 50, width)).toBe("abcd…");
    expect(headThatFits("abcdefghij", 5, width)).toBe("…");
  });
});
