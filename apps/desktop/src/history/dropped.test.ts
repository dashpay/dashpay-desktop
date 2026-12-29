import { describe, expect, it } from "vitest";
import type { TxDropInfo } from "../api/generated/types";
import { droppedLine, invalidSourceDetail, recipientOf } from "./dropped";

const drop = (state: TxDropInfo["state"], cause: TxDropInfo["cause"] = "invalidSource"): TxDropInfo => ({ cause, state });

describe("a dropped transaction's details", () => {
  it("say where the engine's state puts its coins", () => {
    expect(droppedLine(drop({ kind: "released" }))).toContain("is back in your balance.");
    expect(droppedLine(drop({ kind: "releasing" }))).toContain("when the current check finishes.");
    expect(droppedLine(drop({ kind: "held" }))).toContain("open What can I do? under the held amount on Home.");
    expect(droppedLine(drop({ kind: "rescanNeeded" }))).toContain("open Tools and run Rescan from the wallet's birth.");
    expect(droppedLine(drop({ kind: "rescanFromHeight", height: 1200 }))).toContain("open Tools and set Wallet birth height to 1200 or lower.");
    expect(droppedLine(drop({ kind: "awaitingFunding" }))).toContain("if the payment that funded them confirms.");
  });

  it("say a never-valid incoming transaction counts nowhere, whatever its state", () => {
    for (const state of [{ kind: "released" }, { kind: "rescanNeeded" }] as const) {
      expect(droppedLine(drop(state, "invalidClaim"))).toBe(
        "This transaction was never valid. It no longer counts toward your balance.",
      );
    }
  });

  it("explain an invalid source only once its coins are back", () => {
    expect(invalidSourceDetail(drop({ kind: "released" }))).toBe(true);
    expect(invalidSourceDetail(drop({ kind: "releasing" }))).toBe(false);
    expect(invalidSourceDetail(drop({ kind: "released" }, "replaced"))).toBe(false);
  });

  it("name the recipient by contact, then label, then address", () => {
    const counterparty = { identity: "id", username: "alice", displayName: "Alice A." } as never;
    expect(recipientOf({ counterparty, label: "Rent", address: "yAddr" })).toBe("Alice A. (@alice)");
    expect(recipientOf({ label: "Rent", address: "yAddr" })).toBe("Rent");
    expect(recipientOf({ label: null, address: "yAddr" })).toBe("yAddr");
    expect(recipientOf({ label: null, address: null })).toBeNull();
  });
});
