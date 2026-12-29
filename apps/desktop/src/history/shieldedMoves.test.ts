// A move out of Shielded of several transitions reads as one history row.

import { describe, expect, it } from "vitest";
import type { ShieldedActivity } from "../api/generated/types";
import { moveView } from "../shielded/testNotes";
import { withShieldedMoves } from "./shieldedMoves";

const ADDR = "yOwnReceive";
const row = (id: string, credits: string, fee: string, at: number, status: ShieldedActivity["status"] = "confirmed", counterparty = ADDR): ShieldedActivity => ({
  id, kind: "withdrawal", direction: "selfTransfer", credits, feeCredits: fee, counterparty, memo: null, blockHeight: status === "confirmed" ? 10 : null, status, createdAt: at,
});
const move = (state: "done" | "pending" | "unfinished" | "stopped", moved = "749000000000", activities = ["a", "b"]) =>
  moveView({ id: "m1", to: "core", address: ADDR, credits: "749000000000", feeCredits: "800000", movedCredits: moved, transitions: 2, doneTransitions: state === "done" ? 2 : 1, state, createdAt: 1000, steps: ["599000000000", "150000000000"], activities });

describe("withShieldedMoves", () => {
  const records = [row("b", "150000000000", "300000", 1100), row("a", "599000000000", "500000", 1050), row("other", "5000000000", "100", 1060, "confirmed", "yElse"), row("old", "150000000000", "300000", 100)];

  it("folds a done move's transitions into one row with the whole amount and fees", () => {
    const got = withShieldedMoves(records, [move("done")]);
    expect(got.map((r) => r.id)).toEqual(["a", "other", "old"]);
    expect(got[0]).toMatchObject({ credits: "749000000000", feeCredits: "800000", status: "confirmed" });
  });

  it("a move with a part still to go is one pending row of its whole amount, never done", () => {
    const got = withShieldedMoves([records[1], records[2]], [move("unfinished", "599000000000", ["a"])]);
    expect(got[0]).toMatchObject({ id: "a", credits: "749000000000", status: "pending", blockHeight: null });
  });

  it("a stopped move shows what moved", () => {
    const got = withShieldedMoves([records[1]], [move("stopped", "599000000000", ["a"])]);
    expect(got[0]).toMatchObject({ credits: "599000000000", status: "confirmed" });
  });

  it("a refused transition's row is not the move's", () => {
    const failed = row("f", "150000000000", "300000", 1080, "failed");
    const got = withShieldedMoves([records[0], failed, records[1]], [move("done", "749000000000", ["a", "b", "f"])]);
    expect(got.map((r) => [r.id, r.status])).toEqual([["f", "failed"], ["a", "confirmed"]]);
  });

  it("a later transfer to the same address of the same amount as a stopped move's unrun part stays its own row", () => {
    const later = row("later", "150000000000", "300000", 5000);
    const got = withShieldedMoves([later, records[1]], [move("stopped", "599000000000", ["a"])]);
    expect(got.map((r) => [r.id, r.credits])).toEqual([["later", "150000000000"], ["a", "599000000000"]]);
  });

  it("a row the move did not record is never its own", () => {
    const got = withShieldedMoves(records, [move("done", "749000000000", [])]);
    expect(got).toEqual(records);
  });

  it("leaves rows alone with no move of several transitions", () => {
    expect(withShieldedMoves(records, [moveView({ id: null })])).toEqual(records);
    expect(withShieldedMoves(records, null)).toEqual(records);
  });
});
