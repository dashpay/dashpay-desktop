// A phone's figures for money leaving the wallet: every duff, trailing zeros trimmed, "≈" only before a
// real estimate.

import { describe, expect, it } from "vitest";
import { phoneFigure } from "./ReviewSummary";
import type { PhoneAmount } from "./phoneAmount";

const phone: PhoneAmount = (d) => {
  const whole = (d / 1e8).toFixed(8).replace(/0+$/, "").replace(/\.(\d)$/, ".$10").replace(/\.$/, ".00");
  return { text: `${whole} tDASH`, exact: true, whole: `${whole} tDASH` };
};
const approx = (amount: string) => `≈ ${amount}`;

describe("phoneFigure", () => {
  it("says money leaving the wallet exactly, without padding zeros", () => {
    expect(phoneFigure(50_012_345, "exact", phone, approx)).toBe("0.50012345 tDASH");
    expect(phoneFigure(1_000_000, "exact", phone, approx)).toBe("0.01 tDASH");
  });

  it("puts ≈ only before a real estimate, a limit under its own label", () => {
    expect(phoneFigure(275_191, "about", phone, approx)).toBe("≈ 0.00275191 tDASH");
    expect(phoneFigure(400_000, "atMost", phone, approx)).toBe("0.004 tDASH");
  });
});
