import { describe, expect, it } from "vitest";
import { flatten } from "./core";
import { en } from "./en";

// The owner's ruling: "never use "costs" just "fee"". No English string a user can see says what
// something costs; the screen shows the fee.
const COST = /\bcost(s|ing|ly)?\b/i;

describe("the word cost", () => {
  it("appears in no English string a user can see", () => {
    const offenders = [...flatten(en).entries()].flatMap(([key, message]) =>
      (typeof message === "string" ? [message] : Object.values(message)).filter((text) => COST.test(text)).map((text) => `${key}: ${text}`),
    );
    expect(offenders).toEqual([]);
  });
});
