import { describe, expect, it } from "vitest";
import { isDead, isSettled } from "./settled";

describe("a payment's settlement", () => {
  const status = (kind: "unconfirmed" | "confirming" | "confirmed" | "conflicted" | "abandoned" | "notAccepted", over: Partial<{ instantLocked: boolean; chainLocked: boolean; confirmations: number }> = {}) => ({ kind, instantLocked: false, chainLocked: false, confirmations: 0, ...over });
  it("is settled once InstantSend-locked, ChainLocked or in a block", () => {
    expect(isSettled(status("unconfirmed"))).toBe(false);
    expect(isSettled(status("confirming", { instantLocked: true }))).toBe(true);
    expect(isSettled(status("confirming", { chainLocked: true }))).toBe(true);
    expect(isSettled(status("confirmed", { confirmations: 1 }))).toBe(true);
  });
  it("is dead once it can no longer land", () => {
    expect(isDead(status("conflicted"))).toBe(true);
    expect(isDead(status("abandoned"))).toBe(true);
    expect(isDead(status("notAccepted"))).toBe(true);
    expect(isDead(status("unconfirmed"))).toBe(false);
  });
});
