import { describe, expect, it } from "vitest";
import { overpays } from "../fiat/market";
import { percentLess, worthInDuffs } from "./value";

describe("what a swap keeps of the value sent", () => {
  it("prices what arrives with the wallet's own DASH price", () => {
    // A live quote: 0.2 DASH ($5.53) for 0.00010352 BTC ($4.66).
    const received = worthInDuffs("0.00010352", 44_970, "27.65")!;
    expect(received).toBe(16_836_508);
    expect(percentLess(20_000_000, received)).toBe(16);
    expect(overpays(20_000_000n, BigInt(received))).toBe(true);
  });

  it("warns only above 5%, and never says less for the same or more", () => {
    expect(overpays(105n, 100n)).toBe(false);
    expect(overpays(1051n, 1000n)).toBe(true);
    expect(percentLess(1000, 994)).toBe(1);
    expect(percentLess(1000, 996)).toBe(0);
    expect(percentLess(1000, 1100)).toBe(0);
  });

  it("still counts a payout worth less than a duff", () => {
    expect(worthInDuffs("0.0000000001", 1, "32.5")).toBe(1);
    expect(percentLess(20_000_000, 1)).toBe(100);
  });

  it("has nothing to compare without both prices", () => {
    expect(worthInDuffs("1", 95_000, null)).toBeNull();
    expect(worthInDuffs("1", 0, "32.5")).toBeNull();
    expect(worthInDuffs("0", 95_000, "32.5")).toBeNull();
    expect(worthInDuffs("", 95_000, "32.5")).toBeNull();
  });
});
