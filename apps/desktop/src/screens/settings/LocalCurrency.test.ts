// The phone currency list's common group.

import { describe, expect, it } from "vitest";
import { commonCurrencies } from "./LocalCurrency";

const list = ["AUD", "CHF", "EUR", "GBP", "JPY", "USD"].map((code) => ({ code }));
const codes = (rows: { code: string }[]) => rows.map((r) => r.code);

describe("commonCurrencies", () => {
  it("puts the region's, the chosen one, then USD, EUR and GBP, once each", () => {
    expect(codes(commonCurrencies(list, "JPY", "de-CH"))).toEqual(["CHF", "JPY", "USD", "EUR", "GBP"]);
    expect(codes(commonCurrencies(list, "USD", "en-US"))).toEqual(["USD", "EUR", "GBP"]);
  });

  it("leaves out what the list does not have", () => {
    expect(codes(commonCurrencies(list.filter((r) => r.code !== "GBP"), null, "en-GB"))).toEqual(["USD", "EUR"]);
  });
});
