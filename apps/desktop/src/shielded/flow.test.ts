// The shielded flow: each move runs under the quote's platformOp grant, the sheet can close while the
// call runs, a lock that was not applied is finished with one duff of grant, and the refusals have
// their words.

import { afterEach, describe, expect, it, vi } from "vitest";
import { installDeviceBridge, webDeviceInfo } from "../app/device";
import type { PaidSince, ShieldedMoveOutcome, ShieldedMoveTo, ShieldedMoveView, ShieldedSpendOutcome, ShieldOutcome, FundAmount, ShieldState } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { handOverEstimate, keys, latestSyncRead, moveRefreshEndedAt, takenRead } from "../api/queries";
import { QueryClient } from "@tanstack/react-query";
import type { Backend } from "../api/backend";
import { bridgeEvents } from "../api/events";
import type { AppEvent } from "../api/generated/commands";
import { lockGeneration, resetWalletGate, seedLockStatus } from "../api/lockGate";
import { fakeVault } from "../tools/testApi";
import { namedElsewhere } from "../tools/grant";
import { nextMillisecond } from "./testClock";
import { moveThrough, moveView } from "./testNotes";
import { forgetShieldMoves, shieldArrivals, shieldedRead, shieldSending } from "./arrivals";
import { clearOptimisticShielded, endShieldedRefresh, moveSpend, onShieldedSettled, resetShielded, shieldedEstimate, SHIELDED_COPY, shieldedCanChange, shieldedErrorText, shieldedFor, ShieldedFlow, ShieldedMoveStopped, type ShieldedRequest } from "./flow";

const duffsOf = (a: FundAmount) => (a.kind === "duffs" ? a.duffs : 0);

const TO = "tdash1zq0k8y";
const SPEND: ShieldedSpendOutcome = { credits: "10000000000", balance: "114980000000", to: TO, state: "done", unresolved: null, pendingReason: null };
const APPLIED: ShieldOutcome = { txid: "lock1", state: { kind: "applied", balance: "130000000000" } };
const GRANT = { maxDuffs: 0, maxCredits: "10020000000" };
const credits = (c: string) => `${Number(BigInt(c) / 1000n) / 1e8} tDASH`;
const duffs = (d: number) => `${d / 1e8} tDASH`;

function setup(lock = { encrypted: false }) {
  const vault = fakeVault(lock);
  const calls: string[] = [];
  let answer: ((o: ShieldedSpendOutcome) => void) | null = null;
  const api = {
    ...vault.api,
    shieldFromCore: vi.fn(async (_w: string, a: FundAmount, grant: string, _progressId?: number) => (calls.push(`add ${duffsOf(a)} ${grant}`), APPLIED)),
    resumeShield: vi.fn(async (_w: string, txid: string, grant: string) => (calls.push(`resume ${txid} ${grant}`), APPLIED)),
    shieldedSend: vi.fn(
      (_w: string, to: string, c: string, memo: string | null, grant: string) =>
        new Promise<ShieldedSpendOutcome>((resolve) => {
          calls.push(`send ${to} ${c} ${memo} ${grant}`);
          answer = resolve;
        }),
    ),
    unshieldToCore: vi.fn(async (_w: string, c: string, to: string | null, grant: string, _confirm: boolean, _progressId?: number) => (calls.push(`out ${c} ${to} ${grant}`), SPEND)),
    unshieldToPlatform: vi.fn(async (_w: string, c: string, to: string | null, grant: string, confirm: boolean, _progressId?: number) => (calls.push(`toPlatform ${c} ${to} ${grant} ${confirm}`), { ...SPEND, record: null })),
    platformAddressesSync: vi.fn(async (_w: string) => (calls.push("platformSync"), { credits: "0", movableCredits: "0", duffs: 0, addresses: [], syncedAt: null, syncing: false, sendsActive: true, sendsOff: null, oldRecipientsRefused: false })),
    // A move of one transition is the ordinary spend (dw-engine `shielded_move::start`).
    shieldedMove: vi.fn((w: string, to: ShieldedMoveTo, c: string, grant: string, confirm: boolean, progressId?: number) => moveThrough(api)(w, to, c, grant, confirm, progressId)),
    shieldedMoveFinish: vi.fn(async (_w: string, id: string, grant: string): Promise<ShieldedMoveOutcome> => {
      calls.push(`finishMove ${id} ${grant}`);
      return { view: moveView({ id, state: "done" }), balance: "0", stopped: null, unresolved: null, pendingReason: null, record: null };
    }),
    shieldedMoveDismiss: vi.fn(async (_w: string, id: string) => (calls.push(`dismissMove ${id}`), moveView({ id, state: "stopped" }))),
  };
  const flow = new ShieldedFlow(api, WALLET_A);
  return { flow, api, vault, calls, answer: (o: ShieldedSpendOutcome) => answer!(o) };
}

afterEach(() => resetShielded());

describe("the shielded flow", () => {
  it("shows the engine's current, completed, and failed steps for this move", async () => {
    const { flow, api } = setup();
    let refuse!: (reason: unknown) => void;
    api.shieldFromCore.mockImplementation(() => new Promise<ShieldOutcome>((_, reject) => (refuse = reject)));
    flow.begin("add");
    flow.next({ kind: "add", duffs: 100_000 });
    const going = flow.run({ maxDuffs: 101_000, maxCredits: "0" });
    await vi.waitFor(() => expect(api.shieldFromCore).toHaveBeenCalled());
    const progressId = api.shieldFromCore.mock.calls[0][3]!;
    expect(flow.moveSteps).toEqual([]);
    flow.recordProgress({ progressId: progressId + 1, stage: "shieldedProof", status: { kind: "running" }, canCancel: false });
    expect(flow.moveSteps).toEqual([]);
    flow.recordProgress({ progressId, stage: "coreAssetLock", status: { kind: "running" }, canCancel: false });
    expect(flow.moveSteps.map((row) => row.state)).toEqual(["done", "current", "upcoming", "upcoming"]);
    flow.recordProgress({ progressId, stage: "shieldedProof", status: { kind: "failed", code: "platform.unavailable" }, canCancel: false });
    refuse(appError("platform.unavailable"));
    await going;
    expect(flow.moveSteps.map((row) => row.state)).toEqual(["done", "done", "failed", "upcoming"]);
  });

  it("says the quoted amount of an add, and none for a Max add, whose drain credits what is left after the fee", async () => {
    const { flow } = setup();
    flow.begin("add");
    flow.next({ kind: "add", duffs: 100_000 });
    await flow.run({ maxDuffs: 101_000, maxCredits: "0" });
    expect(flow.quotedAmountCredits).toBe("100000000");
    flow.close();
    flow.begin("add");
    flow.next({ kind: "add", duffs: 199_998_956, all: true });
    await flow.run({ maxDuffs: 200_000_000, maxCredits: "0" });
    expect(flow.quotedAmountCredits).toBeNull();
  });

  it("reveals a successful outcome only after the settled event, even when the command answers first", async () => {
    const { flow, api } = setup();
    flow.begin("add");
    flow.next({ kind: "add", duffs: 100_000 });
    await flow.run({ maxDuffs: 101_000, maxCredits: "0" });
    const progressId = api.shieldFromCore.mock.calls[0][3]!;
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "running" }, canCancel: false });
    expect(flow.displayStep).toBe("running");
    flow.moveEventsOverflowed();
    expect(flow.displayStep).toBe("checkActivity");
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "done" }, canCancel: false });
    expect(flow.displayStep).toBe("done");
    expect(flow.moveSteps.every((row) => row.state === "done")).toBe(true);
  });

  it("uses the command result when final progress was withheld across a lock", async () => {
    resetWalletGate();
    const { api, vault } = setup();
    const client = new QueryClient();
    const lockStatus = { ...await vault.api.lockStatus(), state: "unlocked" as const };
    seedLockStatus(client, lockStatus, lockGeneration());
    const flow = shieldedFor(api, WALLET_A);
    let emit: (event: AppEvent) => void = () => undefined;
    const backend = { onEvent: async (listen: typeof emit) => ((emit = listen), () => undefined) } as unknown as Backend;
    const stop = await bridgeEvents(backend, client, "testnet");
    try {
      let finish!: (outcome: ShieldOutcome) => void;
      api.shieldFromCore.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
      flow.begin("add");
      flow.next({ kind: "add", duffs: 100_000 });
      const move = flow.run({ maxDuffs: 101_000, maxCredits: "0" });
      await vi.waitFor(() => expect(api.shieldFromCore).toHaveBeenCalled());
      const progressId = api.shieldFromCore.mock.calls[0][3]!;
      emit({ kind: "moveProgress", network: "testnet", walletId: WALLET_A, progressId, stage: "platformSubmission", status: { kind: "running" }, canCancel: false });
      emit({ kind: "vaultLockState", network: "testnet", state: "locked" });
      finish(APPLIED);
      await move;
      seedLockStatus(client, lockStatus, lockGeneration());
      expect(flow.displayStep).toBe("checkActivity");
      expect(flow.result).toEqual({ kind: "shield", outcome: APPLIED });
      expect(flow.refreshingInBackground).toBe(false);
    } finally {
      stop();
      resetWalletGate();
    }
  });

  it("keeps a command result when the sheet closes before its settled event", async () => {
    const { flow, api } = setup();
    flow.begin("add");
    flow.next({ kind: "add", duffs: 100_000 });
    await flow.run({ maxDuffs: 101_000, maxCredits: "0" });
    const progressId = api.shieldFromCore.mock.calls[0][3]!;
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "running" }, canCancel: false });
    flow.close();
    flow.begin("add");
    expect(flow.displayStep).toBe("running");
    flow.close();
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "done" }, canCancel: false });
    expect(flow.unseen).toBe(true);
    flow.begin("add");
    expect(flow.displayStep).toBe("done");
    expect(flow.result).toEqual({ kind: "shield", outcome: APPLIED });
    flow.close();
    expect(flow.step).toBe("form");
  });

  it("adds to Shielded under a duffs grant and reads again", async () => {
    const { flow, vault, calls } = setup();
    const settled = vi.fn();
    const stop = onShieldedSettled(settled);
    flow.begin("add");
    flow.next({ kind: "add", duffs: 100_000 });
    await flow.run({ maxDuffs: 101_000, maxCredits: "0" });
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 101_000, maxCredits: "0" }, walletId: WALLET_A });
    expect(calls).toEqual(["add 100000 grant-1"]);
    expect([flow.step, flow.result]).toEqual(["done", { kind: "shield", outcome: APPLIED }]);
    await Promise.resolve();
    expect(settled).toHaveBeenCalledTimes(1);
    stop();
  });

  it("a Core Max (Max from the Dash wallet) is sent with the confirmed coin set, never as an amount with the fee on top", async () => {
    const { flow, api } = setup();
    flow.begin("add");
    flow.next({ kind: "add", duffs: 199_998_956, all: true });
    await flow.run({ maxDuffs: 200_000_000, maxCredits: "0" }, false, "confirmed-set");
    expect(api.shieldFromCore.mock.calls).toEqual([[WALLET_A, { kind: "quotedAll", coinSet: "confirmed-set" }, "grant-1", expect.any(Number)]]);
  });

  it("a Core Max's refusals say what Max needs; an amount's keep their own words", () => {
    const text = (e: unknown, max: boolean) => shieldedErrorText(e, credits, duffs, "add", false, max);
    const locked = appError("shielded.coins_locked");
    for (const max of [true, false]) expect(text(locked, max)).toContain("is set aside for a payment or a masternode");
    expect(text(appError("shielded.too_many_inputs", { kind: "number", value: 61 }), true)).toBe("Max needs at most 50 coins; this wallet has 61. Enter an amount instead.");
    expect(text(appError("shielded.mixing_active"), true)).toBe("Max can't run while mixing. Stop mixing first, or enter an amount.");
    expect(text(appError("shielded.move_running"), true)).toBe("Another move of your coins is running. Try Max again when it's done.");
    expect(text(appError("shielded.coins_changed"), true)).toBe("Your Dash wallet changed since this was worked out. Review the amount again.");
    expect(shieldedCanChange(appError("shielded.coins_changed"))).toBe(true);
  });

  it("a spend of more notes than one move carries says how much fits, and offers another amount", () => {
    const many = (most: string) => appError("shielded.too_many_notes", { kind: "spendNotes", notes: 7, max: 6, most });
    for (const kind of ["send", "out", "toPlatform"] as const) {
      expect(shieldedErrorText(many("59940000000"), credits, duffs, kind)).toBe("That's too many Shielded amounts for one move. Move up to 0.5994 tDASH first, then the rest.");
      expect(shieldedErrorText(many("0"), credits, duffs, kind)).toBe("That takes too many separate Shielded amounts for one move. Try a smaller amount.");
    }
    expect(shieldedCanChange(many("59940000000"))).toBe(true);
  });

  it("a Core Max below the smallest amount says what Max can move, and never that it leaves coins out", () => {
    const text = (e: unknown, max: boolean) => shieldedErrorText(e, credits, duffs, "add", false, max);
    const below = (leftDuffs: number) => appError("shielded.below_minimum", { kind: "maxMinimum", min: 10_001, duffs: 3_852, leftDuffs, arrivingDuffs: 0, arrivingClears: false, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
    for (const left of [10_000_100, 0]) expect(text(below(left), true)).toBe("Max can move only 0.00003852 tDASH, which is less than the smallest amount, 0.00010001 tDASH.");
    const typed = appError("shielded.below_minimum", { kind: "number", value: 10_001 });
    expect(text(typed, false)).toBe("Too small to add: the smallest amount is 0.00010001 tDASH.");
    expect(text(typed, true)).toBe(text(typed, false));
    expect(shieldedCanChange(below(0))).toBe(true);
  });

  it("distinguishes held, too many and other-account arriving coins", () => {
    const refusal = (arrivingDuffs: number, arrivingBlock: "held" | "inputCap" | null, otherArrivingDuffs = 0) =>
      appError("shielded.below_minimum", { kind: "maxMinimum", min: 56_001, duffs: 0, leftDuffs: 0, arrivingDuffs, arrivingClears: false, arrivingBlock, heldDuffs: 0, otherArrivingDuffs });
    const text = (e: unknown) => shieldedErrorText(e, credits, duffs, "add", false, true);
    expect(text(refusal(200_000, "held"))).toBe("Max can't run yet: some arriving Dash is held. Try Max again once it confirms.");
    expect(text(refusal(200_000, "inputCap"))).toBe("Your Dash is still arriving (0.002 tDASH), and Max can't move it as it is.");
    expect(text(refusal(0, null, 200_000))).toBe("Your Dash is still arriving (0.002 tDASH), and Max can't move it as it is.");
  });

  it("a Core Max of nothing says the coins are arriving (and whether Max can move them once they've confirmed), that CoinJoin funds are kept apart, or that the wallet has nothing to move, never 0.00000000 or the minimum", () => {
    const text = (e: unknown, max: boolean) => shieldedErrorText(e, credits, duffs, "add", false, max);
    const zero = (leftDuffs: number, arrivingDuffs: number, arrivingClears = arrivingDuffs > 0) => appError("shielded.below_minimum", { kind: "maxMinimum", min: 10_001, duffs: 0, leftDuffs, arrivingDuffs, arrivingClears, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
    expect(text(zero(7_000, 200_000), true)).toBe("Your Dash is still arriving (0.002 tDASH). Max can move it once it's confirmed.");
    expect(text(zero(7_000, 5_000, false), true)).toBe("Your Dash is still arriving (0.00005 tDASH), and it's less than the smallest amount you can move.");
    expect(text(zero(200_000, 0), true)).toBe("Max has nothing to move: your CoinJoin funds are kept apart from this transfer.");
    expect(text(zero(0, 0), true)).toBe("There's nothing in your Dash wallet to move.");
    for (const e of [zero(7_000, 200_000), zero(7_000, 5_000, false), zero(200_000, 0), zero(0, 0)]) expect(text(e, true)).not.toMatch(/0\.00000000|Too small/);
  });

  it("sends with its memo and moves out to the wallet's own address (null)", async () => {
    const { flow, calls, answer } = setup();
    flow.begin("send");
    flow.next({ kind: "send", credits: "10000000000", to: TO, memo: "Lunch" });
    const going = flow.run(GRANT);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    // Closed while it proves, one call at a time, reopened to its result.
    flow.close();
    await flow.run(GRANT);
    expect(calls).toEqual([`send ${TO} 10000000000 Lunch grant-1`]);
    expect(flow.unseen).toBe(false);
    answer(SPEND);
    await going;
    expect([flow.unseen, flow.result]).toEqual([true, { kind: "spend", outcome: SPEND }]);
    flow.begin("send");
    expect(flow.step).toBe("done");
    flow.close();
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    await flow.run(GRANT);
    expect(calls.at(-1)).toBe("out 10000000000 null grant-2");
  });

  it("moves to the wallet's own Platform receive address (null), passing the user's confirmation", async () => {
    const { flow, calls } = setup();
    flow.begin("toPlatform");
    flow.next({ kind: "toPlatform", credits: "10000000000" });
    await flow.run(GRANT);
    expect(calls).toEqual(["toPlatform 10000000000 null grant-1 false", "platformSync"]);
    expect([flow.step, flow.result]).toEqual(["done", { kind: "spend", outcome: SPEND }]);
    flow.close();
    flow.begin("toPlatform");
    flow.next({ kind: "toPlatform", credits: "10000000000" });
    await flow.run(GRANT, true);
    expect(calls.slice(-2)).toEqual(["toPlatform 10000000000 null grant-2 true", "platformSync"]);
  });

  it("reads the Platform addresses once a move to Platform is done, so Home's total follows it", async () => {
    const { flow, api, calls } = setup();
    const settled = vi.fn();
    const stop = onShieldedSettled(settled);
    flow.begin("toPlatform");
    flow.next({ kind: "toPlatform", credits: "10000000000" });
    await flow.run(GRANT);
    await vi.waitFor(() => expect(settled).toHaveBeenCalledTimes(2));
    expect(api.platformAddressesSync).toHaveBeenCalledWith(WALLET_A);
    // A pending move, or a move out to the Dash wallet, reads nothing more.
    api.unshieldToPlatform.mockResolvedValueOnce({ ...SPEND, record: null, state: "pending" });
    flow.close();
    flow.begin("toPlatform");
    flow.next({ kind: "toPlatform", credits: "10000000000" });
    await flow.run(GRANT);
    flow.close();
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    await flow.run(GRANT);
    expect(calls.filter((c) => c === "platformSync")).toHaveLength(1);
    // A failed read leaves the done move as it was.
    api.platformAddressesSync.mockRejectedValueOnce(appError("platform.unavailable", null as never));
    flow.close();
    flow.begin("toPlatform");
    flow.next({ kind: "toPlatform", credits: "10000000000" });
    await flow.run(GRANT);
    await Promise.resolve();
    expect([flow.step, flow.result]).toEqual(["done", { kind: "spend", outcome: SPEND }]);
    stop();
  });

  it("finishes a lock that was not applied with one duff of grant and no confirm step", async () => {
    const { flow, vault, calls } = setup();
    await flow.resume("lock1");
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 1, maxCredits: "0" } });
    expect(calls).toEqual(["resume lock1 grant-1"]);
    expect([flow.kind, flow.step]).toEqual(["resume", "done"]);
  });

  it("a cancelled passphrase ran nothing: back at the confirm step", async () => {
    const { flow, api } = setup({ encrypted: true });
    const settled = vi.fn();
    const stop = onShieldedSettled(settled);
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    const going = flow.run(GRANT);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await going;
    await Promise.resolve();
    expect([flow.step, api.unshieldToCore.mock.calls.length, settled.mock.calls.length]).toEqual(["confirm", 0, 0]);
    stop();
  });

  it("a refusal keeps its error; Back when another amount or address may pass", async () => {
    const { flow, api } = setup();
    api.unshieldToCore.mockRejectedValueOnce(appError("shielded.insufficient_funds" as never));
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    await flow.run(GRANT);
    // The balance fell after the approval: nothing was signed, and the form says so with what was typed.
    expect([flow.step, flow.notice, flow.error]).toEqual(["form", "changed", null]);
    api.unshieldToCore.mockRejectedValueOnce(appError("shielded.below_minimum" as never));
    flow.next({ kind: "out", credits: "10000000000" });
    expect(flow.notice).toBeNull();
    await flow.run(GRANT);
    expect([flow.step, shieldedCanChange(flow.error)]).toEqual(["refused", true]);
    flow.back();
    expect([flow.step, flow.error]).toEqual(["form", null]);
    flow.next({ kind: "out", credits: "10000000000" });
    api.unshieldToCore.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "x" }));
    await flow.run(GRANT);
    expect([flow.step, shieldedCanChange(flow.error)]).toEqual(["refused", false]);
  });

  describe("the check between the approval and the signature", () => {
    const cancelled = appError("platform.cancelled" as never);
    const checking = async (stop: (id: number) => Promise<boolean>) => {
      const { flow, api } = setup();
      let end!: (e: unknown) => void;
      let id = 0;
      (api as unknown as Record<string, unknown>).cancelMoveCheck = (_: string, progressId: number) => stop(progressId);
      // The flow takes the command when it is made.
      const checked = new ShieldedFlow(api as never, WALLET_A);
      api.shieldedMove.mockImplementationOnce((...a: unknown[]) => {
        id = a[5] as number;
        return new Promise((_, fail) => (end = fail));
      });
      checked.begin("out");
      checked.setText("5");
      checked.next({ kind: "out", credits: "10000000000" });
      const going = checked.run(GRANT);
      await vi.waitFor(() => expect(checked.step).toBe("running"));
      return { flow: checked, going, end, id: () => id, api, other: flow };
    };
    const at = (flow: ShieldedFlow, id: number, stage: "checkTransfer" | "shieldedProof", canCancel = stage === "checkTransfer") => flow.recordProgress({ progressId: id, stage, status: { kind: "running" }, canCancel });

    it("can be cancelled: back on the review, nothing said, the approval revoked", async () => {
      const asked: number[] = [];
      const c = await checking(async (id) => (asked.push(id), true));
      at(c.flow, c.id(), "checkTransfer");
      expect(c.flow.canCancel).toBe(true);
      c.flow.cancelCheck();
      await vi.waitFor(() => expect(asked).toEqual([c.id()]));
      c.end(cancelled);
      await c.going;
      expect([c.flow.step, c.flow.notice, c.flow.running, c.flow.text, c.flow.canCancel]).toEqual(["confirm", null, false, "5", false]);
      expect(c.api.revokeGrant).toHaveBeenCalledTimes(1);
    });

    it("that got no answer in time says that nothing was sent, on the review", async () => {
      const c = await checking(async () => true);
      c.end(cancelled);
      await c.going;
      expect([c.flow.step, c.flow.notice, c.flow.error]).toEqual(["confirm", "late", null]);
      c.flow.back();
      expect(c.flow.notice).toBeNull();
    });

    it("offers no Cancel once the approval is spent, whatever the stage and the order its events come in", async () => {
      const c = await checking(async () => false);
      at(c.flow, c.id(), "checkTransfer");
      at(c.flow, c.id() + 1, "checkTransfer", false);
      expect(c.flow.canCancel).toBe(true);
      at(c.flow, c.id(), "checkTransfer", false);
      expect([c.flow.canCancel, c.flow.cancelTooLate]).toEqual([false, false]);
      at(c.flow, c.id(), "checkTransfer", true);
      expect(c.flow.canCancel).toBe(false);
      c.end(appError("platform.unavailable" as never));
      await c.going;
    });

    it("keeps Cancel when nobody answers it, and the next one counts", async () => {
      const answers = [() => Promise.reject(new Error("no answer")), async () => true];
      const c = await checking(async () => answers.shift()!());
      at(c.flow, c.id(), "checkTransfer");
      c.flow.cancelCheck();
      await vi.waitFor(() => expect(answers).toHaveLength(1));
      await new Promise((r) => setTimeout(r));
      expect([c.flow.canCancel, c.flow.cancelTooLate]).toEqual([true, false]);
      c.flow.cancelCheck();
      await vi.waitFor(() => expect(answers).toHaveLength(0));
      c.end(cancelled);
      await c.going;
      expect([c.flow.step, c.flow.notice]).toEqual(["confirm", null]);
    });

    /** Cancel pressed before the engine knows the move: its first answer is `false`. */
    const early = async () => {
      const answers: ((stopped: boolean) => void)[] = [];
      const c = await checking(() => new Promise((r) => void answers.push(r)));
      c.flow.cancelCheck();
      const turn = () => new Promise((r) => setTimeout(r));
      const ends = async () => (c.end(appError("platform.unavailable" as never)), await c.going);
      return { c, answers, turn, ends, shows: () => [c.flow.canCancel, c.flow.cancelTooLate] };
    };

    it.each(["answer", "event"])("asks again for a Cancel pressed before the engine knew the move, the %s first", async (first) => {
      const { c, answers, turn, shows } = await early();
      if (first === "answer") {
        answers[0](false);
        await turn();
        expect([answers.length, ...shows()]).toEqual([1, true, false]);
        at(c.flow, c.id(), "checkTransfer");
      } else {
        at(c.flow, c.id(), "checkTransfer");
        answers[0](false);
        await turn();
      }
      expect([answers.length, ...shows()]).toEqual([2, true, false]);
      answers[1](true);
      await turn();
      c.end(cancelled);
      await c.going;
      expect([c.flow.step, c.flow.notice]).toEqual(["confirm", null]);
    });

    it.each(["answer", "event"])("says that such a Cancel came too late once the approval is spent, the %s first", async (first) => {
      const { c, answers, turn, ends, shows } = await early();
      if (first === "answer") answers[0](false);
      await turn();
      at(c.flow, c.id(), "checkTransfer", false);
      if (first === "event") answers[0](false);
      await turn();
      expect([answers.length, ...shows()]).toEqual([1, false, true]);
      await ends();
    });

    it("says that a cancel came too late, and changes nothing else", async () => {
      const c = await checking(async () => false);
      at(c.flow, c.id(), "checkTransfer");
      c.flow.cancelCheck();
      await vi.waitFor(() => expect([c.flow.canCancel, c.flow.cancelTooLate]).toEqual([false, true]));
      expect(c.flow.step).toBe("running");
      at(c.flow, c.id(), "shieldedProof");
      c.end(appError("platform.broadcast_unknown" as never, { kind: "artifact", artifact: "x" }));
      await c.going;
      // What may have gone is never offered again.
      expect([c.flow.step, c.flow.notice]).toEqual(["refused", null]);
    });

    it("that finds the balance changed goes back to the form, which keeps what was typed", async () => {
      const c = await checking(async () => true);
      c.end(appError("shielded.insufficient_funds" as never));
      await c.going;
      expect([c.flow.step, c.flow.notice, c.flow.text]).toEqual(["form", "changed", "5"]);
      c.flow.setText("4");
      expect(c.flow.notice).toBeNull();
    });

    it("that ends while the sheet is hidden keeps its result for the user to see", async () => {
      const c = await checking(async () => true);
      c.flow.close();
      c.end(appError("shielded.insufficient_funds" as never));
      await c.going;
      expect([c.flow.step, c.flow.unseen]).toEqual(["refused", true]);
    });
  });

  it("a cancelled Finish passphrase closes the sheet instead of leaving an empty form", async () => {
    const { flow, api } = setup({ encrypted: true });
    const going = flow.resume("lock1");
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await going;
    expect([flow.open, api.resumeShield.mock.calls.length]).toEqual([false, 0]);
  });

  it("Finish starts clean over an unseen result", async () => {
    const { flow, answer } = setup();
    flow.begin("send");
    flow.next({ kind: "send", credits: "10000000000", to: TO, memo: null });
    const going = flow.run(GRANT);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    flow.close();
    answer(SPEND);
    await going;
    expect([flow.unseen, flow.step]).toEqual([true, "done"]);
    await flow.resume("lock1");
    expect([flow.kind, flow.step, flow.error]).toEqual(["resume", "done", null]);
  });

  it("Pay's Review opens the send at its confirm step, Back closes it, and a call still going shows instead", async () => {
    const { flow, answer } = setup();
    flow.pay({ kind: "send", credits: "20000000000", to: TO, memo: "hi" });
    expect([flow.open, flow.kind, flow.step, flow.request]).toEqual([true, "send", "confirm", { kind: "send", credits: "20000000000", to: TO, memo: "hi" }]);
    flow.back();
    expect([flow.open, flow.step]).toEqual([false, "form"]);
    flow.pay({ kind: "send", credits: "20000000000", to: TO, memo: null }, true);
    const going = flow.run(GRANT);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    flow.close();
    flow.pay({ kind: "send", credits: "1", to: "tdash1zother", memo: null });
    expect(flow.fromMax).toBe(true);
    expect([flow.open, flow.step, flow.request]).toEqual([true, "running", { kind: "send", credits: "20000000000", to: TO, memo: null }]);
    answer(SPEND);
    await going;
    flow.close();
    flow.pay({ kind: "send", credits: "1", to: "tdash1zother", memo: null });
    expect(flow.fromMax).toBe(false);
    expect([flow.step, flow.request]).toEqual(["confirm", { kind: "send", credits: "1", to: "tdash1zother", memo: null }]);
  });

  it("Pay's send to a Dash address unshields to that address, and Transfer's move to the wallet's own", async () => {
    const { flow, calls } = setup();
    flow.pay({ kind: "out", credits: "10000000000", to: "yPayee" });
    await flow.run(GRANT);
    expect([flow.kind, flow.step]).toEqual(["send", "done"]);
    flow.close();
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    await flow.run(GRANT);
    expect(calls).toEqual(["out 10000000000 yPayee grant-1", "out 10000000000 null grant-2"]);
  });

  it("Pay's send to a Dash address shows the move's steps and its result once Platform confirms it", async () => {
    const { flow, api } = setup();
    flow.pay({ kind: "out", credits: "10000000000", to: "yPayee" });
    await flow.run(GRANT);
    const progressId = api.unshieldToCore.mock.calls[0][5]!;
    expect(progressId).toEqual(expect.any(Number));
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "running" }, canCancel: false });
    expect([flow.displayStep, flow.moveSteps.map((row) => row.state)]).toEqual(["running", ["done", "done", "current"]]);
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "done" }, canCancel: false });
    expect(flow.displayStep).toBe("done");
  });

  it("keeps one flow per wallet while the app runs", () => {
    const { api } = setup();
    expect(shieldedFor(api, WALLET_A)).toBe(shieldedFor(api, WALLET_A));
    expect(shieldedFor(api, "other")).not.toBe(shieldedFor(api, WALLET_A));
  });
});

describe("shielded refusal copy", () => {
  const text = (code: string, data: unknown = null) => shieldedErrorText(appError(code as never, data as never), credits, duffs);
  it("gives not_active and pool_too_small their own words", () => {
    expect(text("rescan_interrupted")).toBe("The last check was interrupted. Finish it in Repair ▸ Rescan before sending.");
    expect(text("shielded.not_active", { kind: "protocol", protocolVersion: 11, activationVersion: 12 })).toBe("Shielded is not active on this network yet.");
    expect(text("shielded.pool_too_small", { kind: "poolNotes", notes: 120, required: 250 })).toBe(
      "Not enough people use Shielded yet for this. Try again later.",
    );
  });

  it("says what is missing", () => {
    expect(text("shielded.insufficient_funds", { kind: "credits", needed: "2000000", available: "1000000" })).toContain("0.00002 tDASH needed with the fee, 0.00001 tDASH available");
    expect(text("shielded.funding_insufficient", { kind: "duffs", needed: 200_000, available: 100_000 })).toContain("0.002 tDASH needed with the fee, 0.001 tDASH available");
    const minimum = (kind: "add" | "send", value: number) => shieldedErrorText(appError("shielded.below_minimum" as never, { kind: "number", value } as never), credits, duffs, kind);
    // In duffs for a shield, in credits for a spend.
    expect(minimum("add", 20_000)).toBe("Too small to add: the smallest amount is 0.0002 tDASH.");
    expect(minimum("send", 2_000_000_000)).toBe("Too small: the smallest amount is 0.02 tDASH.");
    // A phone's two held lines: the shortfall and the most one move takes say only what to do.
    const brief = (code: string, data: unknown) => shieldedErrorText(appError(code as never, data as never), credits, duffs, "out", false, false, false, true);
    expect(brief("shielded.insufficient_funds", { kind: "credits", needed: "2000000", available: "1000000" })).toBe("Not enough in Shielded.");
    expect(brief("shielded.too_many_notes", { kind: "spendNotes", notes: 60, max: 48, most: "599625240000" })).toBe("Move up to 5.9962524 tDASH.");
    // A move whose last transition would fall under the minimum: the most under it that moves.
    expect(text("shielded.below_minimum", { kind: "creditRange", min: "1190000", max: "599625240000" })).toBe("Move up to 5.9962524 tDASH.");
    expect(text("shielded.invalid_address", { kind: "reason", reason: "x" })).toBe("Enter a Shielded address of this network.");
    expect(text("shielded.shield_pending", { kind: "txid", txid: "t" })).toBe("An earlier move into Shielded is still pending.");
    expect(text("platform.unavailable")).toBe("Dash Platform did not answer. Try again.");
  });

  it("says why Shielded stays closed, by the engine's reason", () => {
    expect(text("shielded.store_closed", { kind: "reason", reason: "in_use" })).toMatch(/^Shielded is in use by another copy of DashPay Desktop/);
    expect(text("shielded.store_closed", { kind: "reason", reason: "damaged" })).toMatch(/^Shielded couldn't be opened\. Choose Report a problem/);
    expect(text("shielded.store_closed", { kind: "reason", reason: "no_upgrade_copy" })).toMatch(/^Shielded couldn't be opened after the update/);
    const failed = text("shielded.store_closed", { kind: "reason", reason: "failed" });
    expect(failed).toMatch(/^Shielded couldn't be opened\. Restart to try again/);
    expect(text("shielded.store_closed", { kind: "reason", reason: "later" })).toBe(failed);
    expect(text("shielded.store_closed")).toBe(failed);
  });

  it("sends an add to Shielded that may be out to Tools ▸ Repair, and a spend to Activity", () => {
    const unknown = appError("platform.broadcast_unknown", { kind: "artifact", artifact: "shield/0/funding" });
    expect(shieldedErrorText(unknown, credits, duffs, "add")).toBe(SHIELDED_COPY.fundingUnknown);
    expect(SHIELDED_COPY.fundingUnknown).toContain("Open Tools ▸ Repair");
    for (const kind of ["send", "out"] as const) expect(shieldedErrorText(unknown, credits, duffs, kind)).toBe("It may have been sent. Check Activity before trying again.");
  });

  it("says of a payment refused for an earlier step that the earlier one may have been sent, or still is", () => {
    const said = (artifact: string, sending: boolean) => shieldedErrorText(appError("shielded.earlier_step", { kind: "earlierStep", artifact, sending }), credits, duffs, "add");
    expect(said("shield/0/funding", false)).toBe("An earlier payment or move into Shielded may have been sent. Open Tools ▸ Repair to settle it first.");
    expect(said("shield/0/funding", true)).toBe(SHIELDED_COPY.fundingWillBeSent);
    expect(said("9f".repeat(32), true)).toBe(SHIELDED_COPY.fundingWillBeSentRow);
  });

  it("says an add to Shielded waits for an earlier transfer still being sent, pointing a step or unknown artifact to Repair and a txid row to restart only", () => {
    const rowTxid = "9f".repeat(32);
    const row = appError("platform.will_be_sent", { kind: "artifact", artifact: rowTxid });
    const rowText = shieldedErrorText(row, credits, duffs, "add");
    expect(rowText).toBe("An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop.");
    expect(rowText).toBe(SHIELDED_COPY.fundingWillBeSentRow);
    expect(rowText).not.toContain("platform.will_be_sent");
    expect(rowText).not.toContain("Repair");

    const step = appError("platform.will_be_sent", { kind: "artifact", artifact: "shield/0/funding" });
    const payStep = appError("platform.will_be_sent", { kind: "artifact", artifact: `shield/pay-${"ab".repeat(32)}/funding` });
    const stepText = shieldedErrorText(step, credits, duffs, "add");
    expect(stepText).toBe("An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop, then open Tools ▸ Repair.");
    expect(stepText).toBe(SHIELDED_COPY.fundingWillBeSent);
    expect(stepText).not.toContain("platform.will_be_sent");
    expect(shieldedErrorText(payStep, credits, duffs, "add")).toBe(stepText);

    // Unknown or missing artifact falls back to the step copy so no user loses the Repair pointer.
    expect(shieldedErrorText(appError("platform.will_be_sent"), credits, duffs, "add")).toBe(stepText);
    expect(shieldedErrorText(appError("platform.will_be_sent", { kind: "artifact", artifact: "unknown-artifact" }), credits, duffs, "add")).toBe(stepText);
    expect(shieldedErrorText(appError("platform.will_be_sent", { kind: "artifact", artifact: "g".repeat(64) }), credits, duffs, "add")).toBe(stepText);

    try {
      installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148", "") });
      expect(shieldedErrorText(row, credits, duffs, "add")).toBe(
        "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay.",
      );
      expect(shieldedErrorText(step, credits, duffs, "add")).toBe(
        "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay, then open Tools ▸ Repair.",
      );
    } finally {
      installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)", "") });
    }
  });

  it("never invites a second move after an unshield to Platform that may be out", async () => {
    const { flow, api } = setup();
    api.unshieldToPlatform.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "shielded unshield" }));
    flow.begin("toPlatform");
    flow.next({ kind: "toPlatform", credits: "10000000000" });
    await flow.run(GRANT);
    expect([flow.step, shieldedCanChange(flow.error)]).toEqual(["refused", false]);
    const words = shieldedErrorText(flow.error, credits, duffs, flow.kind);
    expect(words).toBe("This move may still go through. Don't move these Shielded funds again until Activity shows it done or failed.");
    expect(words).not.toMatch(/try(ing)? again/i);
  });

  it("DEC1058_syncingNeverReadsAsPlatformDown", () => {
    const syncing = (code: string, on: boolean) => shieldedErrorText(appError(code as never, null as never), credits, duffs, "add", on);
    const SAID = "Shielded is still syncing. Try again when it finishes.";
    expect(syncing("shielded.not_synced", false)).toBe(SAID);
    for (const code of ["platform.unavailable", "platform.timeout", "platform.context_unavailable"]) expect(syncing(code, true)).toBe(SAID);
    // Not syncing: a real Platform outage keeps its own words.
    expect(syncing("platform.unavailable", false)).toBe("Dash Platform did not answer. Try again.");
  });
});

describe("DEC-1057: an unrecorded spend", () => {
  it("passes the user's confirmation to a send and a move, and not otherwise", async () => {
    const { flow, api } = setup();
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    await flow.run(GRANT);
    expect(api.unshieldToCore.mock.calls[0][4]).toBe(false);
    flow.close();
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    await flow.run(GRANT, true);
    expect(api.unshieldToCore.mock.calls[1][4]).toBe(true);
  });

  it("offers Back after that refusal, so a status that was stale can be read again and ask", () => {
    expect(shieldedCanChange(appError("shielded.unrecorded_spend"))).toBe(true);
  });

  it("says in words that an earlier payment may still go through when the engine refuses without it", () => {
    const text = shieldedErrorText(appError("shielded.unrecorded_spend"), credits, duffs, "send");
    expect(text).toBe("A shielded payment from before the restart may still go through. Confirm to send anyway.");
  });
});

describe("a move ends on Platform's confirmation; the balance refreshes after it", () => {
  for (const kind of ["add", "out", "toPlatform"] as const) {
    it(`${kind}: done with every step complete once Platform confirms, with no refresh step`, async () => {
      const { api } = setup();
      const flow = shieldedFor(api, WALLET_A);
      const settled = vi.fn();
      const stop = onShieldedSettled(settled);
      flow.begin(kind);
      if (kind === "add") flow.next({ kind, duffs: 100_000 });
      else flow.next({ kind, credits: "100000000" });
      let answer!: () => void;
      const answered = new Promise<void>((resolve) => (answer = resolve));
      if (kind === "add") api.shieldFromCore.mockImplementation(async () => (await answered, APPLIED));
      else (kind === "out" ? api.unshieldToCore : api.unshieldToPlatform).mockImplementation(async () => (await answered, SPEND));
      const going = flow.run(kind === "add" ? { maxDuffs: 101_000, maxCredits: "0" } : GRANT);
      const called = kind === "add" ? api.shieldFromCore : kind === "out" ? api.unshieldToCore : api.unshieldToPlatform;
      await vi.waitFor(() => expect(called).toHaveBeenCalled());
      const progressId = called.mock.calls[0].at(-1) as number;
      flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "running" }, canCancel: false });
      expect(flow.moveSteps.map((row) => row.stage)).not.toContain("refreshShielded");
      flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "done" }, canCancel: false });
      answer();
      await going;
      expect(flow.displayStep).toBe("done");
      expect(flow.moveSteps.every((row) => row.state === "done")).toBe(true);
      expect(flow.moveSteps.map((row) => row.stage)).not.toContain("refreshShielded");
      await Promise.resolve();
      const balance = kind === "add" ? (APPLIED.state.kind === "applied" ? APPLIED.state.balance : undefined) : SPEND.balance;
      expect(settled).toHaveBeenCalledWith({ walletId: WALLET_A, balance });
      stop();
    });
  }

  async function confirmed(flow: ShieldedFlow, api: ReturnType<typeof setup>["api"], kind: "out" | "send", credits: string, baselineDuffs: number) {
    const call = kind === "out" ? api.unshieldToCore : api.shieldedSend;
    let answer!: () => void;
    const answered = new Promise<void>((resolve) => (answer = resolve));
    call.mockImplementationOnce(async () => (await answered, { ...SPEND, balance: "0" }));
    flow.begin(kind);
    flow.next(kind === "out" ? { kind, credits } : { kind, credits, to: TO, memo: null });
    const deltaDuffs = -Number(BigInt(credits) / 1000n);
    const before = call.mock.calls.length;
    const going = flow.run(GRANT, false, undefined, { deltaDuffs, amountCredits: credits, baselineDuffs });
    await vi.waitFor(() => expect(call.mock.calls.length).toBe(before + 1));
    if (kind === "out") {
      const progressId = call.mock.calls.at(-1)!.at(-1) as number;
      flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "done" }, canCancel: false });
    }
    answer();
    await going;
    expect(flow.displayStep).toBe("done");
    flow.close();
  }

  it("stacks confirmed moves' estimates, sends included, until a read after the last one says its pass ended", async () => {
    const { api } = setup();
    const flow = shieldedFor(api, WALLET_A);
    // Notes of 1.0 and 0.5; the engine's figure lacks each move's change until the pass finds it.
    await confirmed(flow, api, "out", "10000000000", 150_000_000);
    const first = shieldedEstimate(WALLET_A)!;
    expect(first.duffs).toBe(140_000_000);
    // The second move reads the engine's low 0.5 as its baseline; the estimate stacks on the first.
    await confirmed(flow, api, "out", "20000000000", 50_000_000);
    const second = shieldedEstimate(WALLET_A)!;
    expect(second.duffs).toBe(120_000_000);
    expect(second.settledAt).toBeGreaterThanOrEqual(first.settledAt);
    // A send has no progress events; its result confirms it.
    await confirmed(flow, api, "send", "10000000000", 0);
    expect(shieldedEstimate(WALLET_A)!.duffs).toBe(110_000_000);
    // A read taken before the last move ends nothing; one taken after it does.
    const last = shieldedEstimate(WALLET_A)!.settledAt;
    endShieldedRefresh(WALLET_A, last);
    expect(shieldedEstimate(WALLET_A)).not.toBeNull();
    endShieldedRefresh(WALLET_A, last + 1);
    expect(shieldedEstimate(WALLET_A)).toBeNull();
  });

  it("keeps one record of a move into Shielded, worth what its quote says arrives", async () => {
    const { api } = setup();
    const flow = shieldedFor(api, WALLET_A);
    const kept = () => shieldArrivals(WALLET_A).moves.map(({ txid, duffs, state }) => ({ txid, duffs, state }));
    const add = async (state: ShieldState["kind"] | null) => {
      api.shieldFromCore.mockImplementationOnce(async () => {
        expect(kept().filter((m) => m.txid === null)).toEqual([{ txid: null, duffs: 4_990_000, state: "running" }]);
        if (state === null) throw new Error("refused");
        return { txid: state, state: state === "applied" ? { kind: state, balance: "0" } : state === "notApplied" ? { kind: state, error: "platform.unavailable" } : { kind: state } };
      });
      forgetShieldMoves();
      flow.close();
      flow.begin("add");
      flow.next({ kind: "add", duffs: 5_000_000 });
      await flow.run(GRANT, false, undefined, { deltaDuffs: 4_990_000, amountCredits: "4990000000" });
      return kept();
    };
    for (const [ends, state] of [["proofWaiting", "sent"], ["applied", "landed"], ["notApplied", "refused"]] as const)
      expect(await add(ends)).toEqual([{ txid: ends, duffs: 4_990_000, state }]);
    for (const ends of ["consumptionUnknown", null] as const) expect(await add(ends)).toEqual([]);
  });

  it("a change of network forgets the moves and the balance read with them", () => {
    shieldedRead(WALLET_A, 1, { syncing: false, lastPassFailed: false, ready: true, balance: "5000" });
    shieldSending(WALLET_A, 4_990_000);
    expect(shieldArrivals(WALLET_A)).toMatchObject({ balance: 5, moves: [{ duffs: 4_990_000 }] });
    clearOptimisticShielded();
    expect(shieldArrivals(WALLET_A)).toEqual({ balance: null, moves: [] });
  });

  it("drops the estimate when a later move runs and ends without Platform's confirmation", async () => {
    const { api } = setup();
    const flow = shieldedFor(api, WALLET_A);
    await confirmed(flow, api, "out", "10000000000", 150_000_000);
    expect(shieldedEstimate(WALLET_A)!.duffs).toBe(140_000_000);
    api.shieldedSend.mockResolvedValueOnce({ ...SPEND, state: "pending" });
    flow.begin("send");
    flow.next({ kind: "send", credits: "10000000000", to: TO, memo: null });
    await flow.run(GRANT, false, undefined, { deltaDuffs: -10_000_000, amountCredits: "10000000000", baselineDuffs: 50_000_000 });
    expect(api.shieldedSend).toHaveBeenCalledTimes(1);
    expect(shieldedEstimate(WALLET_A)).toBeNull();
  });

  it("reads the status again when the hand-over read fails, then ends the estimate", async () => {
    const { api } = setup();
    const flow = shieldedFor(api, WALLET_A);
    await confirmed(flow, api, "out", "10000000000", 150_000_000);
    const endedAt = shieldedEstimate(WALLET_A)!.settledAt + 1;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    let reads = 0;
    const queryFn = async () => {
      reads += 1;
      if (reads === 1) throw new Error("status unavailable");
      return { balance: "0" };
    };
    await client.prefetchQuery({ queryKey: keys.shieldedStatus(WALLET_A), queryFn, staleTime: Infinity });
    vi.useFakeTimers();
    try {
      reads = 0;
      const stop = handOverEstimate(client, WALLET_A, endedAt);
      await vi.advanceTimersByTimeAsync(0);
      expect([reads, shieldedEstimate(WALLET_A) !== null]).toEqual([1, true]);
      await vi.advanceTimersByTimeAsync(5_000);
      expect([reads, shieldedEstimate(WALLET_A)]).toEqual([2, null]);
      stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("ends the estimate when each status read starts the hand-over again", async () => {
    const { api } = setup();
    const flow = shieldedFor(api, WALLET_A);
    await confirmed(flow, api, "out", "10000000000", 150_000_000);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    let reads = 0;
    let armed = false;
    let stop = () => {};
    // As usePoolBalances: a status read moves the latest sync read's time, so its effect stops the
    // hand-over and starts it again, while the read's answer is still on its way to the cache.
    const restart = () => {
      stop();
      stop = handOverEstimate(client, WALLET_A, Date.now());
    };
    const queryFn = async () => {
      reads += 1;
      await new Promise((r) => setTimeout(r, 1));
      if (armed && reads < 50) restart();
      return { balance: "0" };
    };
    await client.prefetchQuery({ queryKey: keys.shieldedStatus(WALLET_A), queryFn, staleTime: Infinity });
    reads = 0;
    armed = true;
    await new Promise((r) => setTimeout(r, 2));
    restart();
    for (let i = 0; i < 100 && shieldedEstimate(WALLET_A) !== null; i++) await new Promise((r) => setTimeout(r, 2));
    stop();
    expect(shieldedEstimate(WALLET_A)).toBeNull();
    expect(reads).toBeLessThanOrEqual(2);
  });

  it("hands over from the estimate only on a read taken after the last move that says its pass ended", () => {
    const at = 1_000;
    const read = (takenAt: number, syncing: boolean, lastPassFailed = false) => ({ takenAt, syncing, lastPassFailed });
    expect(moveRefreshEndedAt(undefined, [read(2_000, false)])).toBeNull();
    expect(moveRefreshEndedAt(at, [read(900, false)])).toBeNull();
    expect(moveRefreshEndedAt(at, [undefined])).toBeNull();
    expect(moveRefreshEndedAt(at, [read(2_000, true)])).toBeNull();
    // A failed pass ends it too (Home then says the balance may be out of date).
    expect(moveRefreshEndedAt(at, [read(2_000, false, true)])).toBe(2_000);
    expect(moveRefreshEndedAt(at, [read(2_000, true), read(1_500, false)])).toBe(1_500);
  });

  it("records each sync read's time through the query cache, which shares equal data", async () => {
    const client = new QueryClient();
    const key = ["syncInfo", "w-taken"];
    let answer = { syncing: true, lastPassFailed: false };
    const fetch = () => client.fetchQuery({ queryKey: key, queryFn: () => takenRead("info:w-taken", async () => answer), staleTime: 0 });
    await fetch();
    const first = latestSyncRead("info:w-taken")!;
    expect(first.syncing).toBe(true);
    const settledAt = first.takenAt;
    await nextMillisecond();
    answer = { syncing: false, lastPassFailed: false };
    await fetch();
    await nextMillisecond();
    // The same data again: TanStack keeps the earlier object, the read's time still moves on.
    await fetch();
    const last = latestSyncRead("info:w-taken")!;
    expect(last.syncing).toBe(false);
    expect(moveRefreshEndedAt(settledAt, [last])).toBe(last.takenAt);
  });

  it("does not emit a balance cache hint for send (no progressId)", async () => {
    const { api } = setup();
    const flow = shieldedFor(api, WALLET_A);
    const settled = vi.fn();
    const stop = onShieldedSettled(settled);
    api.shieldedSend.mockResolvedValueOnce({ ...SPEND, state: "done", balance: "0" });

    flow.begin("send");
    flow.next({ kind: "send", credits: "100000000", to: "tdash1zdest", memo: null });
    await flow.run(GRANT);
    await Promise.resolve();
    expect(settled).toHaveBeenCalledWith(undefined);
    stop();
  });

});

describe("finishing a payment whose recipient was paid again since", () => {
  const SINCE = { madeAt: 1, count: 1, last: null, unnamed: false };
  const payment = (duffs: number) => ({ duffs, since: SINCE, named: namedElsewhere({ head: "Finish this payment?", tail: "" }) });
  /** The engine's refusal for a changed review, which it brings. */
  const again = (paidSince: PaidSince | null = { ...SINCE, count: 2 }, paymentPlan = "plan2") =>
    appError("shielded.paid_since", { kind: "finishReview", txid: "lock1", delivers: 1, paidSince, paymentPlan });

  it("a second Finish ends the review of the first, which sends nothing", async () => {
    const { flow, calls } = setup();
    const first = flow.resume("lock1", TO, "plan1", undefined, payment(1));
    const second = flow.resume("lock2", TO, "plan2", undefined, payment(2));
    await first;
    expect([flow.open, flow.step, flow.request]).toMatchObject([true, "confirm", { txid: "lock2" }]);
    flow.decideFinish(true);
    await second;
    expect(calls).toEqual(["resume lock2 grant-1"]);
  });

  it("shows the review the refusal brings, and says that they were paid again only where one had not said it", async () => {
    for (const [reviewed, now, changed] of [
      [SINCE, { ...SINCE, count: 2 }, true],
      [SINCE, { ...SINCE, unnamed: true }, false],
      [{ ...SINCE, count: 0, unnamed: true }, SINCE, false],
      [undefined, SINCE, false],
    ] as const) {
      const { flow, api, calls } = setup();
      api.resumeShield.mockRejectedValueOnce(again(now));
      const going = flow.resume("lock1", TO, "plan1", undefined, { ...payment(5), since: reviewed });
      if (reviewed) flow.decideFinish(true);
      await vi.waitFor(() => expect(flow.request).toMatchObject({ paymentPlan: "plan2", review: { duffs: 1, changed, since: now } }));
      expect([flow.step, flow.error]).toEqual(["confirm", null]);
      flow.decideFinish(true);
      await going;
      expect([flow.step, calls]).toEqual(["done", ["resume lock1 grant-2"]]);
    }
  });

  it("claims nothing of a later payment where the refusal brings no other review", async () => {
    for (const refusal of [again(SINCE, "plan1"), again(null, "plan1"), appError("shielded.paid_since")]) {
      const { flow, api } = setup();
      api.resumeShield.mockRejectedValueOnce(refusal);
      const going = flow.resume("lock1", TO, "plan1", undefined, payment(1));
      flow.decideFinish(true);
      await going;
      expect([flow.step, api.resumeShield.mock.calls.length]).toEqual(["refused", 1]);
      expect(shieldedErrorText(flow.error, credits, duffs)).toBe("Couldn't check whether you paid them again. Try again.");
    }
  });

  it("asks for a new approval, with no review, once nothing counts as paid since any more; a change after that is caught too", async () => {
    for (const more of [false, true]) {
      const { flow, api, calls } = setup();
      const asked = vi.spyOn(flow.grants, "withGrant");
      api.resumeShield.mockRejectedValueOnce(again(null));
      if (more) api.resumeShield.mockRejectedValueOnce(again(SINCE, "plan3"));
      const going = flow.resume("lock1", TO, "plan1", undefined, payment(1));
      flow.decideFinish(true);
      if (more) {
        await vi.waitFor(() => expect(flow.request).toMatchObject({ paymentPlan: "plan3", review: { since: SINCE, changed: false } }));
        flow.decideFinish(true);
      }
      await going;
      const plans = ["plan1", "plan2", ...(more ? ["plan3"] : [])];
      expect(asked.mock.calls.map(([purpose]) => purpose)).toMatchObject(plans.map((plan) => ({ kind: "shieldPayment", plan })));
      expect([flow.step, calls]).toEqual(["done", [`resume lock1 grant-${plans.length}`]]);
      expect(flow.request?.kind === "resume" && !!flow.request.review).toBe(more);
    }
  });

  it("shows no changed review once the sheet was closed", async () => {
    const { flow, api, calls } = setup();
    let refuse!: () => void;
    api.resumeShield.mockImplementationOnce(() => new Promise((_, reject) => (refuse = () => reject(again()))));
    const going = flow.resume("lock1", TO, "plan1", undefined, payment(1));
    flow.decideFinish(true);
    await vi.waitFor(() => expect(api.resumeShield).toHaveBeenCalled());
    flow.close();
    refuse();
    await going;
    expect([flow.open, flow.step, calls]).toEqual([false, "form", []]);
  });
});

describe("where a payment's recipient receives now (lookUp)", () => {
  const MALLORY = { identity: "id-mallory", username: "mallory" };
  const published = (shielded: string | null) => ({ revision: "1", core: "yCore", platform: null, shielded });
  function world(tips: () => Promise<unknown>) {
    const made = setup();
    const read = vi.fn(tips);
    Object.assign(made.api, { dashpayTipAddresses: read });
    return { ...made, read };
  }

  it("says whether they still receive at the payment's address", async () => {
    for (const [tips, says] of [
      [async () => published(TO), "same"],
      [async () => published("tdash1zother"), "another"],
      [async () => published(null), "nowhere"],
      [async () => Promise.reject(appError("platform.unavailable")), "unread"],
    ] as const) {
      const { flow, read } = world(tips);
      const looking = flow.lookUp("lock1", MALLORY, TO);
      expect(flow.looking).toBe("lock1");
      expect(await looking).toBe(says);
      expect([flow.looking, flow.open, read.mock.calls]).toEqual([null, false, [[WALLET_A, "id-mallory", "mallory"]]]);
    }
  });

  it("waits 5 seconds at most", async () => {
    vi.useFakeTimers();
    try {
      const { flow } = world(() => new Promise(() => undefined));
      const said = vi.fn();
      void flow.lookUp("lock1", MALLORY, TO).then(said);
      await vi.advanceTimersByTimeAsync(4_999);
      expect([flow.looking, said.mock.calls]).toEqual(["lock1", []]);
      await vi.advanceTimersByTimeAsync(1);
      expect([flow.looking, said.mock.calls]).toEqual([null, [["unread"]]]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("drops the answer once nobody waits for it, or the flow is used for something else", async () => {
    for (const leave of [(f: ShieldedFlow) => f.stopLooking(), (f: ShieldedFlow) => f.close(), (f: ShieldedFlow) => f.begin("add"), (f: ShieldedFlow) => void f.lookUp("lock2", MALLORY, TO)]) {
      let answer!: (tips: unknown) => void;
      const { flow } = world(() => new Promise((resolve) => (answer = resolve)));
      const looking = flow.lookUp("lock1", MALLORY, TO);
      const answered = answer;
      leave(flow);
      answered(published("tdash1zother"));
      expect(await looking).toBe("dropped");
      expect(flow.looking).not.toBe("lock1");
      flow.stopLooking();
    }
  });

  it("another address is reviewed and approved also with nothing paid since, and a later one is said in the same review", async () => {
    const { flow, api, read } = world(async () => published(null));
    const named = namedElsewhere({ head: "Finish this payment?", tail: "" });
    const since = { madeAt: 1, count: 1, last: null, unnamed: false };
    api.resumeShield.mockRejectedValueOnce(appError("shielded.paid_since", { kind: "finishReview", txid: "lock1", delivers: 1, paidSince: since, paymentPlan: "plan2" }));
    const going = flow.resume("lock1", TO, "plan1", "@mallory", { duffs: 1, user: MALLORY, receives: "another", named });
    expect([flow.step, flow.request]).toMatchObject(["confirm", { recipient: TO, review: { since: null, receives: "another", changed: false } }]);
    expect([api.resumeShield.mock.calls, read.mock.calls]).toEqual([[], []]);
    flow.decideFinish(true);
    // Where they receive is looked up again with it.
    await vi.waitFor(() => expect(flow.request).toMatchObject({ paymentPlan: "plan2", review: { since, receives: "nowhere", changed: false } }));
    flow.decideFinish(true);
    await going;
    expect([flow.step, api.resumeShield.mock.calls.length, read.mock.calls.length]).toEqual(["done", 2, 1]);
  });

  it("a refusal with nothing paid since any more is reviewed again where they receive somewhere else, and only approved again where they don't", async () => {
    for (const elsewhere of [true, false]) {
      const { flow, api, read } = world(async () => published(elsewhere ? null : TO));
      const named = namedElsewhere({ head: "Finish this payment?", tail: "" });
      api.resumeShield.mockRejectedValueOnce(appError("shielded.paid_since", { kind: "finishReview", txid: "lock1", delivers: 1, paidSince: null, paymentPlan: "plan2" }));
      const going = flow.resume("lock1", TO, "plan1", "@mallory", { duffs: 1, user: MALLORY, since: { madeAt: 1, count: 1, last: null, unnamed: false }, receives: "another", named });
      flow.decideFinish(true);
      if (elsewhere) {
        await vi.waitFor(() => expect(flow.request).toMatchObject({ paymentPlan: "plan2", review: { since: null, receives: "nowhere", changed: false } }));
        expect(api.resumeShield).toHaveBeenCalledTimes(1);
        flow.decideFinish(true);
      }
      await going;
      expect([flow.step, api.resumeShield.mock.calls.length, read.mock.calls.length]).toEqual(["done", 2, 1]);
      expect(flow.request).toMatchObject({ paymentPlan: "plan2" });
      expect(flow.request?.kind === "resume" && !!flow.request.review).toBe(elsewhere);
    }
  });
});

describe("the wallet's own finish of a lock (finishQuietly)", () => {
  it("applies the lock with no sheet, no prompt and no unseen result", async () => {
    const { flow, calls } = setup();
    const settled = vi.fn();
    const off = onShieldedSettled(settled);
    expect(await flow.finishQuietly("lock1")).toEqual({ kind: "ran", outcome: APPLIED });
    expect(calls).toEqual(["resume lock1 grant-1"]);
    expect([flow.open, flow.step, flow.unseen, flow.grants.pending, flow.running]).toEqual([false, "form", false, null, false]);
    await vi.waitFor(() => expect(settled).toHaveBeenCalled());
    off();
  });

  it("calls nothing where the vault would ask for a credential", async () => {
    const { flow, api } = setup({ encrypted: true });
    expect(await flow.finishQuietly("lock1")).toEqual({ kind: "needsUser" });
    expect([api.resumeShield.mock.calls.length, flow.grants.pending, flow.open]).toEqual([0, null, false]);
  });

  it("stands aside while another call runs", async () => {
    const { flow, api } = setup();
    flow.running = true;
    expect(await flow.finishQuietly("lock1")).toEqual({ kind: "busy" });
    expect(api.resumeShield).not.toHaveBeenCalled();
  });

  it("revokes the grant of a refused call and reports the refusal", async () => {
    const { flow, api, vault } = setup();
    const refusal = appError("platform.broadcast_unknown");
    api.resumeShield.mockRejectedValueOnce(refusal);
    expect(await flow.finishQuietly("lock1")).toEqual({ kind: "refused", error: refusal, ran: true });
    expect(vault.calls.revoked).toEqual(["grant-1"]);
    expect([flow.step, flow.unseen]).toEqual(["form", false]);
  });
});

describe("a move of several transitions", () => {
  const several = (v: Partial<ShieldedMoveView>, stopped: string | null = null): ShieldedMoveOutcome => ({
    view: moveView({ address: TO, id: "m1", credits: "749000000000", transitions: 2, steps: ["599000000000", "150000000000"], ...v }),
    balance: "0",
    stopped,
    unresolved: null,
    pendingReason: null,
    record: null,
  });

  it("reads as one transfer: done when every transition is, pending while the wallet finishes it", () => {
    expect(moveSpend(several({ state: "done", movedCredits: "749000000000", doneTransitions: 2 }))).toMatchObject({ credits: "749000000000", state: "done" });
    for (const state of ["pending", "unfinished"] as const) {
      const got = moveSpend(several({ state, movedCredits: "599000000000", doneTransitions: 1 }));
      expect(got).toMatchObject({ credits: "749000000000", state: "pending", pendingDispatch: "queued" });
    }
  });

  it("a stop after a part says what moved and what stays; a stop before anything is its refusal", () => {
    let caught: unknown = null;
    try {
      moveSpend(several({ state: "stopped", movedCredits: "599000000000", leftCredits: "150000000000", doneTransitions: 1 }, "shielded.coins_changed"));
    } catch (e) {
      caught = e;
    }
    expect(caught).toBeInstanceOf(ShieldedMoveStopped);
    expect(shieldedErrorText(caught, (c) => `${Number(c) / 1e11}`, duffs)).toBe("5.99 moved. 1.5 is still in Shielded.");
    expect(() => moveSpend(several({ state: "stopped", movedCredits: "0", doneTransitions: 0 }, "shielded.coins_changed"))).toThrow(expect.objectContaining({ code: "shielded.coins_changed" }));
    // What is left is read from the notes: spent elsewhere, nothing is said to stay.
    let gone: unknown = null;
    try {
      moveSpend(several({ state: "stopped", movedCredits: "599000000000", leftCredits: "0", doneTransitions: 1 }, "shielded.coins_changed"));
    } catch (e) {
      gone = e;
    }
    expect(shieldedErrorText(gone, (c) => `${Number(c) / 1e11}`, duffs)).toBe("5.99 moved.");
  });

  it("Transfer's move to the Dash wallet goes through the move; Pay's send to an address stays one transition", async () => {
    const { flow, api } = setup();
    flow.begin("out");
    flow.next({ kind: "out", credits: "10000000000" });
    const shown = { totalCredits: "10020000000", expectedDuffs: 9_990_000, transitions: 1 };
    await flow.run(GRANT, false, undefined, null, shown);
    expect(api.shieldedMove).toHaveBeenCalledWith(WALLET_A, "core", "10000000000", expect.any(String), false, expect.any(Number), undefined, "own", shown);
    flow.close();
    flow.begin("send");
    flow.next({ kind: "out", credits: "10000000000", to: "yPayee" });
    await flow.run(GRANT);
    expect(api.shieldedMove).toHaveBeenCalledTimes(1);
    expect(api.unshieldToCore.mock.calls.at(-1)?.slice(1, 3)).toEqual(["10000000000", "yPayee"]);
  });

  it("asks for a grant for the payment to someone else, and names none for a move of its own", async () => {
    const { flow, api, vault } = setup();
    api.shieldedSend.mockResolvedValue(SPEND);
    const asked = async (kind: "out" | "send", request: ShieldedRequest) => {
      flow.close();
      flow.begin(kind);
      flow.next(request);
      await flow.run(GRANT);
      return vi.mocked(vault.api.authorize).mock.calls.at(-1)?.[0];
    };
    expect(await asked("out", { kind: "out", credits: "10000000000" })).toEqual({ kind: "platformOp", ...GRANT });
    expect(await asked("send", { kind: "out", credits: "10000000000", to: "yPayee" })).toEqual({ kind: "platformOp", ...GRANT, to: { kind: "core", to: "yPayee", credits: "10000000000" } });
    expect(await asked("send", { kind: "send", to: "pool", credits: "10000000000", memo: null })).toEqual({ kind: "platformOp", ...GRANT, to: { kind: "shielded", to: "pool", credits: "10000000000" } });
  });

  it("finishes the rest under a grant of exactly what is left, quietly where the vault needs no credential", async () => {
    const { flow, api, vault } = setup();
    const got = await flow.finishMove("m1", "150020000000", true);
    expect(got.kind).toBe("ran");
    expect(api.shieldedMoveFinish).toHaveBeenCalledTimes(1);
    expect(vault.api.authorize).toHaveBeenCalledWith(expect.objectContaining({ kind: "platformOp", maxDuffs: 0, maxCredits: "150020000000" }), WALLET_A, expect.anything());
  });

  it("reads the Platform address balance after a Finish that moved credits there, quiet or the user's, as a done move does", async () => {
    const finished = (to: ShieldedMoveTo, partWay = false) => async (_w: string, id: string): Promise<ShieldedMoveOutcome> => ({
      view: moveView({ id, to, state: partWay ? "stopped" : "done", movedCredits: "150000000000" }),
      balance: "0",
      // A Finish that moved part and was then refused answers the move, stopped with the refusal's code.
      stopped: partWay ? "shielded.coins_changed" : null,
      unresolved: null,
      pendingReason: null,
      record: null,
    });
    for (const quiet of [true, false])
      for (const partWay of [false, true]) {
        const { flow, api } = setup();
        api.shieldedMoveFinish.mockImplementationOnce(finished("platform", partWay));
        expect((await flow.finishMove("m1", "150020000000", quiet)).kind).toBe("ran");
        await vi.waitFor(() => expect(api.platformAddressesSync).toHaveBeenCalledWith(WALLET_A));
      }
    const { flow, api } = setup();
    api.shieldedMoveFinish.mockImplementationOnce(finished("core"));
    expect((await flow.finishMove("m1", "150020000000", true)).kind).toBe("ran");
    expect(api.platformAddressesSync).not.toHaveBeenCalled();
  });
});
