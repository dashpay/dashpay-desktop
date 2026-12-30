import { describe, expect, it, vi } from "vitest";
import { SHIELDED_CODES } from "../api/pending";
import { appError } from "../onboarding/testWorld";
import { quoteLessFee } from "./lessFee";

/** Quotes of a balance of `holds` duffs whose fee is `fee(amount)`. */
const quotes = (holds: number, fee: (amount: number) => number) => vi.fn(async (amount: number) => {
  const takes = BigInt(amount + fee(amount)) * 1000n;
  if (takes > BigInt(holds) * 1000n) throw appError(SHIELDED_CODES.insufficientFunds, { kind: "credits", needed: String(takes), available: String(holds * 1000) });
  return { amount, takes };
});
const leaves = (q: { takes: bigint }) => q.takes;

describe("a payment from Shielded with its fee taken out of the amount", () => {
  it("takes no more out of the balance than was asked, and pays the rest", async () => {
    const quote = quotes(5_000, () => 40);
    expect((await quoteLessFee(1_000, quote, leaves)).amount).toBe(960);
    expect(quote).toHaveBeenCalledTimes(2);
  });

  it("pays out all the balance holds", async () => {
    expect((await quoteLessFee(5_000, quotes(5_000, () => 40), leaves)).amount).toBe(4_960);
  });

  it("goes on while the fee depends on the amount, and never above what was asked", async () => {
    const q = await quoteLessFee(1_000, quotes(5_000, (a) => (a > 900 ? 150 : 90)), leaves);
    expect(Number(q.takes / 1000n)).toBeLessThanOrEqual(1_000);
  });

  it("gives any other refusal back, and one whose fee is more than the amount", async () => {
    await expect(quoteLessFee(1_000, vi.fn().mockRejectedValue(new Error("offline")), leaves)).rejects.toThrow("offline");
    await expect(quoteLessFee(30, quotes(5_000, () => 40), leaves)).rejects.toThrow("the fee takes all of the amount");
  });

  it("does not shrink an amount that one account can't pay whatever the fee: another way may pay all of it", async () => {
    const quote = quotes(6_000, () => 6);
    await expect(quoteLessFee(9_000, quote, leaves)).rejects.toMatchObject({ code: SHIELDED_CODES.insufficientFunds });
    expect(quote).toHaveBeenCalledTimes(1);
  });
});
