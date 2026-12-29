import { describe, expect, it } from "vitest";
import { addressLines, collapseRepeat } from "./addressLines";

describe("collapseRepeat", () => {
  it("says a repeated run of words once", () => {
    expect(collapseRepeat("1200 Main St Ste 2036 Ste 2036")).toBe("1200 Main St Ste 2036");
    expect(collapseRepeat("Ste 2036 Ste 2036")).toBe("Ste 2036");
    expect(collapseRepeat("1 Infinite Loop 1 Infinite Loop")).toBe("1 Infinite Loop");
  });
  it("leaves a single word said twice, and anything not repeated", () => {
    expect(collapseRepeat("12 Walla Walla Rd")).toBe("12 Walla Walla Rd");
    expect(collapseRepeat("250 W 57th St")).toBe("250 W 57th St");
    expect(collapseRepeat("  31  Bedford Ave ")).toBe("31 Bedford Ave");
  });
});

describe("addressLines", () => {
  it("drops a line that repeats the one before, and empty ones", () => {
    expect(addressLines(["1200 Main St", "Ste 2036", "Ste 2036", ""])).toEqual(["1200 Main St", "Ste 2036"]);
    expect(addressLines(["1200 Main St Ste 2036 Ste 2036"])).toEqual(["1200 Main St Ste 2036"]);
  });
});
