import { describe, expect, it } from "vitest";
import { defaultSource } from "./defaultSource";
import { fromRows, type FromInputs, type PaySource } from "./fromBalance";

const base: FromInputs = {
  coreDuffs: 0,
  shielded: 0,
  platform: 0,
  amount: (d) => `${d / 1e8} tDASH`,
  discreet: false,
  acceptsToo: false,
};
const address = { ...base, directAddress: true };

// Only for a form Shielded can't pay: another is left to the wallet, Shielded first (sendFunds.ts).
describe("defaultSource", () => {
  it("starts on a funded Dash wallet", () => {
    expect(defaultSource(fromRows({ ...address, coreDuffs: 5e8, mixedDuffs: 2e8, mixedAvailable: 2e8 }), undefined, null)).toEqual({ source: "core", by: "fallback" });
  });

  it("starts on the funded source when the Dash wallet is empty", () => {
    expect(defaultSource(fromRows({ ...address, coreDuffs: 0, mixedDuffs: 2e8, mixedAvailable: 2e8 }), undefined, null)).toEqual({ source: "mixed", by: "funded" });
    expect(defaultSource(fromRows({ ...base, coreDuffs: 0, platform: 4e7 }), undefined, null)).toEqual({ source: "platform", by: "funded" });
  });

  it("never starts on a funded source that cannot pay this recipient", () => {
    // A Dash address: Platform pays it only in two steps, which the form never starts on by itself.
    expect(defaultSource(fromRows({ ...address, coreDuffs: 0, shielded: 0, platform: 4e7, dest: "core" }), undefined, null, true)).toEqual({ source: "core", by: "fallback" });
    // A Platform address: Shielded cannot pay it.
    expect(defaultSource(fromRows({ ...address, coreDuffs: 0, shielded: 19.4e8, platform: 0, recipientPool: "platform" }), "platform", null)).toEqual({ source: "platform", by: "recipient" });
  });

  it("is never Shielded itself for a Dash address: there it can't pay, or the wallet chooses", () => {
    expect(defaultSource(fromRows({ ...address, coreDuffs: 0, shielded: 19.4e8, platform: 4e7, dest: "core" }), undefined, null, true)).toEqual({ source: "core", by: "fallback" });
    // Picked, it stays: the user unshields to the address on purpose.
    expect(defaultSource(fromRows({ ...address, coreDuffs: 0, shielded: 19.4e8 }), undefined, "shielded")).toEqual({ source: "shielded", by: "user" });
  });

  it("is never Shielded itself for a contact either, though only it holds funds", () => {
    const live = new Set<PaySource>(["shielded"]);
    const rows = fromRows({ ...base, coreDuffs: 0, shielded: 19.4e8, platform: 0, live });
    expect(rows.find((r) => r.source === "shielded")).toMatchObject({ reason: null, duffs: 19.4e8 });
    expect(defaultSource(rows, undefined, null)).toEqual({ source: "core", by: "fallback" });
  });

  it("starts on Shielded for an address that takes a shielded payment", () => {
    const rows = fromRows({ ...address, coreDuffs: 5e8, shielded: 19.4e8, recipientPool: "shielded", dest: "shielded" });
    expect(defaultSource(rows, "shielded", null, true)).toEqual({ source: "shielded", by: "recipient" });
    const empty = fromRows({ ...address, coreDuffs: 5e8, shielded: 0, recipientPool: "shielded", dest: "shielded" });
    expect(defaultSource(empty, "shielded", null, true)).toEqual({ source: "core", by: "funded" });
    expect(defaultSource(empty, "shielded", "shielded", true)).toEqual({ source: "shielded", by: "user" });
    expect(defaultSource(rows, "shielded", "core", true)).toEqual({ source: "core", by: "user" });
  });

  it("falls back to the Dash wallet when every source is empty", () => {
    expect(defaultSource(fromRows({ ...base, coreDuffs: 0, shielded: "absent", platform: "absent" }), undefined, null)).toEqual({ source: "core", by: "fallback" });
  });

  it("keeps an explicit choice, even of an empty source", () => {
    const rows = fromRows({ ...base, coreDuffs: 5e8, platform: 0 });
    expect(defaultSource(rows, undefined, "platform")).toEqual({ source: "platform", by: "user" });
    expect(defaultSource(fromRows({ ...base, coreDuffs: 0, platform: 4e7 }), undefined, "core")).toEqual({ source: "core", by: "user" });
  });

  it("decides nothing while a source that could pay is unread", () => {
    expect(defaultSource(fromRows({ ...base, coreDuffs: undefined, platform: 4e7 }), undefined, null)).toBeNull();
    expect(defaultSource(fromRows({ ...base, coreDuffs: 0, platform: "loading" }), undefined, null)).toBeNull();
    // An unread source that cannot pay this recipient does not hold the decision.
    expect(defaultSource(fromRows({ ...address, coreDuffs: 5e8, shielded: "loading" }), undefined, null)).toEqual({ source: "core", by: "fallback" });
  });
});
