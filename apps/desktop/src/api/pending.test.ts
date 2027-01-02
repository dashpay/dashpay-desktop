import { describe, expect, it } from "vitest";
import { commandAbsent, coreMaxRefusal } from "./pending";

describe("commands dw-app does not have yet", () => {
  it("recognises Tauri's unknown command and the fixture's", () => {
    expect(commandAbsent("Command get_network_choice not found")).toBe(true);
    expect(commandAbsent("Command get_network_choice not allowed by ACL")).toBe(true);
    expect(commandAbsent("get_network_choice not allowed. Command not found")).toBe(true);
    expect(commandAbsent({ code: "platform.not_implemented", message: "x", data: null })).toBe(true);
  });

  it("does not take another failure for an absent command", () => {
    expect(commandAbsent({ code: "wallet_not_found", message: "x", data: null })).toBe(false);
    expect(commandAbsent("The file could not be read")).toBe(false);
    expect(commandAbsent(new Error("Command x not found"))).toBe(false);
    expect(commandAbsent(null)).toBe(false);
  });
});

describe("integration of the shielded codes (m4 v47)", () => {
  it("SHIELDED_CODES are all generated ShieldedCodes, and isAppError knows every one", async () => {
    const { isAppError } = await import("./backend");
    const { SHIELDED_CODES } = await import("./pending");
    for (const code of Object.values(SHIELDED_CODES)) expect(isAppError({ code, message: "x", data: null }), code).toBe(true);
    expect(Object.values(SHIELDED_CODES)).toContain("shielded.unrecorded_spend");
    expect(isAppError({ code: "shielded.made_up", message: "x", data: null })).toBe(false);
  });
});

describe("what refuses a Core Max", () => {
  const error = (reason?: string) => ({ code: "credits.coins_locked", message: "held", data: reason ? { kind: "reason", reason } : null });
  const said = (reason?: string) => coreMaxRefusal(error(reason), true, String);

  it("a coin that is set aside has the words a typed amount has: none of Max's own", () => {
    expect(said()).toBeNull();
  });

  it("mixed coins that are locked or held, where Max includes them", () => {
    expect(said("userLocked")).toContain("Unlock them in Coin selection");
    expect(said("reserved")).toContain("unfinished");
    expect(coreMaxRefusal(error("reserved"), false, String)).toBeNull();
  });

  it("mixed coins in the Dash wallet are kept apart", () => {
    expect(said("denomination")).toContain("mixed coins");
  });

  it("a coin that can't be moved now", () => {
    expect(said("unavailable")).toContain("unavailable");
  });

  describe("with too little free beside what is locked or held", () => {
    const short = (duffs: number, heldDuffs: number, heldReason?: string) => ({
      code: "shielded.below_minimum",
      message: "below the minimum",
      data: { kind: "maxMinimum", min: 56_001, duffs, leftDuffs: 0, arrivingDuffs: 0, arrivingClears: false, arrivingBlock: null, heldDuffs, heldReason, otherArrivingDuffs: 0 },
    });
    const dash = (d: number) => `${d} duffs`;
    const NOTHING = "There's nothing in your Dash wallet to move.";

    it("says how much is held, beside what Max could move as a typed amount does, never a Max of 0", () => {
      expect(coreMaxRefusal(short(0, 7_000, "userLocked"), true, dash)).toBe("7000 duffs stays in your Dash wallet because it's locked or held. You can unlock coins in Coin selection.");
      expect(coreMaxRefusal(short(0, 7_000, "reserved"), true, dash)).toBe("7000 duffs stays in your Dash wallet because it's locked or held.");
      expect(coreMaxRefusal(short(3_000, 7_000, "userLocked"), true, dash)).toBe("Max can move only 3000 duffs, which is less than the smallest amount, 56001 duffs. Another 7000 duffs is locked or held. You can unlock coins in Coin selection.");
    });

    it("says nothing of a small coin that dust protection keeps out", () => {
      expect(coreMaxRefusal(short(0, 0), true, dash)).toBe(NOTHING);
    });

    it("shows no amount while balances are hidden", () => {
      expect(coreMaxRefusal(short(3_000, 7_000, "userLocked"), true, dash, "••••")).toBe("Max can move only ••••, which is less than the smallest amount, 56001 duffs. Another •••• is locked or held. You can unlock coins in Coin selection.");
      expect(coreMaxRefusal(short(0, 7_000, "reserved"), true, dash, "••••")).toBe("•••• stays in your Dash wallet because it's locked or held.");
    });
  });
});
