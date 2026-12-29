import { afterEach, describe, expect, it, vi } from "vitest";
import { hidePaymentLine, paymentLineHidden } from "./hiddenPayments";

afterEach(() => vi.unstubAllGlobals());

const storage = () => {
  const kept = new Map<string, string>();
  return { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) };
};

describe("Home's line about an unconfirmed payment", () => {
  it("hides for that payment of that wallet only", () => {
    vi.stubGlobal("localStorage", storage());
    expect(paymentLineHidden("w1", "a")).toBe(false);
    hidePaymentLine("w1", "a");
    expect(paymentLineHidden("w1", "a")).toBe(true);
    expect(paymentLineHidden("w1", "b")).toBe(false);
    expect(paymentLineHidden("w2", "a")).toBe(false);
  });

  it("hides for the session where nothing can be stored", () => {
    const refuse = () => {
      throw new Error("restricted");
    };
    vi.stubGlobal("localStorage", { getItem: refuse, setItem: refuse });
    hidePaymentLine("w3", "c");
    expect(paymentLineHidden("w3", "c")).toBe(true);
  });
});
