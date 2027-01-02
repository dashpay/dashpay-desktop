import { describe, expect, it } from "vitest";
import type { WalletSummary } from "../api/generated/types";
import { appError } from "../onboarding/testWorld";
import { historyGapModel, HistoryGapModel, HistoryGapText, STUCK_SHEET, STUCK_SYNC } from "./historyGap";
import { RepairText, resetChainAndResync } from "./repair";

const wallet = (walletId: string, name: string): WalletSummary => ({ walletId, name, customName: name, dpnsUsername: null, watchOnly: false, trezor: false, hasMnemonic: true, account: null, restored: false, canHaveAccounts: true, legacyIssued: false, raisedLookahead: false, hd: true, birthHeight: 900_000, createdAt: null, balances: null });

function fakeApi(fails = false) {
  const calls: string[] = [];
  const resetChainData = async () => {
    calls.push("reset");
    if (fails) throw appError("spv_running");
    return null;
  };
  return { calls, api: { resetChainData } };
}

describe("history gap notice", () => {
  it("names the one wallet and counts several", () => {
    const wallets = [wallet("a", "Main"), wallet("b", "Savings")];
    expect(HistoryGapText.body({ startHeight: 1_100_000, walletIds: ["a"] }, wallets)).toBe(
      "Payments in “Main” before block 1100000 aren't shown yet, so its balance may be missing coins.",
    );
    expect(HistoryGapText.body({ startHeight: 1_100_000, walletIds: ["a", "b"] }, wallets)).toBe(
      "Payments in 2 wallets before block 1100000 aren't shown yet, so their balances may be missing coins.",
    );
  });

  it("offers the reset under Repair's own label", () => {
    expect(HistoryGapText.reset).toBe("Reset chain data and resync");
    expect(HistoryGapText.reset).toBe(RepairText.resetChainDataButton);
  });

  it("has the app reset the chain data once it was confirmed", async () => {
    const { calls, api } = fakeApi();
    const model = new HistoryGapModel(api);
    expect(await model.confirm()).toBe(false);
    model.ask();
    expect(model.state.kind).toBe("confirming");
    expect(await model.confirm()).toBe(true);
    expect(calls).toEqual(["reset"]);
    expect(model.state.kind).toBe("shown");
  });

  it("a failed reset says why", async () => {
    const { calls, api } = fakeApi(true);
    const model = new HistoryGapModel(api);
    model.ask();
    expect(await model.confirm()).toBe(false);
    expect(calls).toEqual(["reset"]);
    expect(model.state).toEqual({ kind: "failed", text: "Stop syncing first." });
  });

  it("Not now and a reset under way outlive Home's mounts", async () => {
    const { api } = fakeApi();
    const model = historyGapModel(api);
    expect(historyGapModel(api)).toBe(model);
    model.ask();
    model.dismiss();
    expect(model.state.kind).toBe("shown");
    expect(model.hides(["a"])).toBe(false);
    model.notNow(["a"]);
    expect(historyGapModel(api).hides(["a"])).toBe(true);
    expect(historyGapModel(fakeApi().api).hides(["a"])).toBe(false);

    const other = fakeApi().api;
    historyGapModel(other).ask();
    const done = historyGapModel(other).confirm();
    expect(historyGapModel(other).state.kind).toBe("working");
    historyGapModel(other).notNow(["a"]);
    expect(historyGapModel(other).hides(["a"])).toBe(false);
    expect(await done).toBe(true);
  });

  it("Not now shows the notice again for a wallet it did not cover", () => {
    const model = new HistoryGapModel(fakeApi().api);
    model.notNow(["a"]);
    expect(model.hides(["a"])).toBe(true);
    expect(model.hides(["a", "b"])).toBe(false);
  });

  it("Home and Repair asking at once share one reset", async () => {
    const { calls, api } = fakeApi();
    const home = new HistoryGapModel(api);
    home.ask();
    const first = home.confirm();
    const second = resetChainAndResync(api);
    expect(await first).toBe(true);
    await second;
    expect(calls).toEqual(["reset"]);
  });

  it("stays about the sync it was asked for, though the reset stops that", async () => {
    const { api } = fakeApi(true);
    const model = new HistoryGapModel(api);
    expect(model.asks(STUCK_SYNC)).toBe(false);
    model.ask(["a"]);
    expect(model.asks(STUCK_SYNC)).toBe(false);
    model.dismiss();
    model.ask(STUCK_SYNC);
    expect(model.asks(STUCK_SYNC)).toBe(true);
    expect(await model.confirm()).toBe(false);
    expect(model.state.kind).toBe("failed");
    expect(model.asks(STUCK_SYNC)).toBe(true);
    model.notNow(STUCK_SYNC);
    expect(model.asks(STUCK_SYNC)).toBe(false);
    expect(model.hides(STUCK_SYNC)).toBe(true);
    expect(model.hides(["a"])).toBe(false);
  });

  it("a sheet that closes takes its question and its failure along, and a reset goes on", async () => {
    const model = new HistoryGapModel(fakeApi(true).api);
    model.ask(STUCK_SHEET);
    model.leave(STUCK_SYNC);
    expect(model.state.kind).toBe("confirming");
    model.leave(STUCK_SHEET);
    expect(model.state.kind).toBe("shown");
    model.ask(STUCK_SHEET);
    const done = model.confirm();
    model.leave(STUCK_SHEET);
    expect(model.state.kind).toBe("working");
    expect(await done).toBe(false);
    expect(model.state.kind).toBe("failed");
    expect(model.asks(STUCK_SYNC)).toBe(true);
  });

  it("a failure to reset a stuck sync goes once that is through, and one for older payments stays", async () => {
    for (const [about, left] of [[STUCK_SYNC, "shown"], [STUCK_SHEET, "shown"], [["a"], "failed"]] as const) {
      const model = new HistoryGapModel(fakeApi(true).api);
      model.ask(about);
      model.synced();
      expect(model.state.kind).toBe("confirming");
      await model.confirm();
      model.synced();
      expect(model.state.kind).toBe(left);
    }
  });
});
