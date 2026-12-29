import { describe, expect, it } from "vitest";
import { flatten } from "./core";
import { en } from "./en";

// The owner's ruling: the word "Explore" is not in the product. Its screens are "Spend & buy",
// their tabs Stores, Gift cards, ATMs and Buy Dash. A block explorer is another thing.
const ALLOWED = /\bexplorers?\b/gi;

describe("the word Explore", () => {
  it("appears in no English string a user can see", () => {
    const offenders = [...flatten(en).entries()].flatMap(([key, message]) =>
      (typeof message === "string" ? [message] : Object.values(message))
        .filter((text) => /explor/i.test(text.replace(ALLOWED, "")))
        .map((text) => `${key}: ${text}`),
    );
    expect(offenders).toEqual([]);
  });
});
