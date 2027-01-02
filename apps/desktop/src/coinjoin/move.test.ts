// "Move mixed coins" (move.ts) against the fixture's engine rules (fixture/coinjoin.ts, shielded.ts):
// to the wallet, the plan's mixed split, the refusal while mixing and Stop Mixing, the spend grant,
// and the complete, partial and unknown outcomes; into Shielded, the drain's quote and grant, the
// consolidation round above 50 coins, and the refusals of coins that are not ready.

import { forgetShieldMoves, shieldArrivals } from "../shielded/arrivals";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import { IpcBackend } from "../api/tauri";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { installFixture } from "../fixture/index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W, type ScenarioName } from "../fixture/scenarios";
import { t } from "../i18n";
import { appError } from "../onboarding/testWorld";
import type { MixedCoinsSweepPlan, CoinJoinStatus, MixedCoinsDestination, MixedCoinsConsolidationPlan, MixedShieldQuote } from "../api/generated/types";
import { onShieldedSettled, SHIELDED_COPY } from "../shielded/flow";
import { SHIELDED_SYNC_COPY } from "../shielded/syncing";
import type { ShieldedStatus } from "../api/generated/types";
import {
  canRetry,
  combineResultText,
  MoveMixedFlow,
  type MoveMixedApi,
  moveErrorText,
  moveShieldWait,
  MOVE_COPY,
  planFee,
  planReceives,
  refusalText,
  resetMoveMixed,
  resetReturnToCore,
  resultText,
  RETURN_COPY,
  returnRefusalText,
  returnResultText,
  ReturnToCoreFlow,
  returnToCoreFor,
  type ReturnToCoreApi,
  shieldResultText,
  showsMoveCard,
} from "./move";

const until = async (cond: () => boolean) => {
  for (let i = 0; i < 200 && !cond(); i++) await new Promise((r) => setTimeout(r, 0));
  expect(cond()).toBe(true);
};

let flow: MoveMixedFlow;
const open = async (scenario: ScenarioName, destination: MixedCoinsDestination = "wallet") => {
  const fixture = installFixture({ scenario });
  flow = new MoveMixedFlow(new IpcBackend("fixture"), W);
  flow.begin(destination);
  await until(() => flow.step !== "plan");
  return fixture;
};

/** Move (or combine), answering the passphrase prompt if the vault asks for one. */
const move = async (run: () => Promise<void> = () => flow.move()) => {
  const done = run();
  await until(() => flow.grants.pending !== null || !flow.running);
  if (flow.grants.pending) expect(await flow.grants.submit(FIXTURE_PASSPHRASE)).toBe(true);
  await done;
};

beforeEach(() => vi.stubGlobal("window", globalThis));
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const amount = (d: number) => `${d} duffs`;

describe("Move mixed coins to the wallet", () => {
  it("plans the whole CoinJoin balance, fully mixed and not, then moves it under a spend grant", async () => {
    await open("coinjoin-move");
    expect(flow.step).toBe("confirm");
    const plan = flow.plan!;
    // Two of the three coins have the network's rounds, one is short of them.
    expect([plan.fullyMixed, plan.notFullyMixed]).toEqual([2 * 10_000_100, 10_000_100]);
    expect(plan.total).toBe(plan.fullyMixed + plan.notFullyMixed);
    expect(plan.chunks).toHaveLength(1);
    expect(planReceives(plan) + planFee(plan)).toBe(plan.total);

    await move();
    expect(flow.step).toBe("done");
    const r = flow.result!;
    expect(r).toMatchObject({ moved: plan.total, received: planReceives(plan), fee: planFee(plan), remaining: 0, failureCode: null, unknownTxid: null });
    // What arrives, the fee apart (R5).
    expect(resultText(r, amount)).toEqual({ kind: "done", title: MOVE_COPY.done.title, text: MOVE_COPY.done.text(amount(planReceives(plan)), amount(planFee(plan))) });
    // The CoinJoin account is empty: a new plan has nothing to move.
    await expect(cmd.mixedCoinsSweepPlan(W, "wallet")).rejects.toMatchObject({ code: "coinjoin.nothing_to_move" });
  });

  it("is refused while the wallet mixes, and offers Stop Mixing", async () => {
    await open("coinjoin-move-mixing");
    expect(flow.step).toBe("mixing");
    expect(moveErrorText(flow.error)).toBe(MOVE_COPY.mixing.text);
    await expect(cmd.moveMixedCoins(W, "wallet", "no-quote", "no-grant")).rejects.toMatchObject({ code: "coinjoin.mixing_active" });

    await flow.stopMixing();
    await until(() => flow.step !== "plan");
    expect((await cmd.coinjoinStatus(W)).state).toBe("idle");
    expect(flow.step).toBe("confirm");
  });

  it("asks for a grant covering the plan's total", async () => {
    await open("coinjoin-move");
    const small = await cmd.authorize({ kind: "spend", maxDuffs: flow.plan!.total - 1 }, W, { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE });
    await expect(cmd.moveMixedCoins(W, "wallet", flow.plan!.quoteId, small.id)).rejects.toMatchObject({ code: "coinjoin.grant_invalid" });
  });

  it("reports a partial move: what moved and what stayed", async () => {
    await open("coinjoin-move-partial");
    expect(flow.plan!.chunks.map((c) => c.inputs)).toEqual([500, 100]);
    await move();
    const r = flow.result!;
    expect(r.failureCode).toBe("coinjoin.broadcast_rejected");
    expect(r.txids).toHaveLength(1);
    expect(r.moved + r.remaining).toBe(flow.plan!.total);
    expect(r.received + r.fee).toBe(r.moved);
    expect(resultText(r, amount)).toMatchObject({ kind: "partial", text: MOVE_COPY.partial.text(amount(r.received), amount(r.fee), amount(r.remaining)) });
    expect(resultText(r, amount, () => "#")).toMatchObject({ text: MOVE_COPY.partial.text(amount(r.received), amount(r.fee), "#") });
    expect(returnResultText(r, amount, () => "#")).toMatchObject({ kind: "partial", text: RETURN_COPY.partial.text(amount(r.received), amount(r.fee), "#") });

    // Try again plans what stayed.
    flow.again();
    await until(() => flow.step !== "plan");
    expect(flow.plan!.chunks.map((c) => c.inputs)).toEqual([100]);
  });

  it("names a chunk whose broadcast outcome is unknown, its coins held", async () => {
    await open("coinjoin-move-unknown");
    await move();
    const r = flow.result!;
    expect(r).toMatchObject({ failureCode: "coinjoin.broadcast_unknown", moved: 0 });
    expect(r.unknownTxid).not.toBeNull();
    expect(resultText(r, amount)).toMatchObject({ kind: "unknown", text: MOVE_COPY.unknown });
    // Its coins stay reserved: nothing left to plan.
    await expect(cmd.mixedCoinsSweepPlan(W, "wallet")).rejects.toMatchObject({ code: "coinjoin.nothing_to_move" });
  });

  it("Try again on an unknown chunk sends its recorded transaction again: no grant, no new move", async () => {
    installFixture({ scenario: "coinjoin-move-unknown" });
    const api = new IpcBackend("fixture");
    flow = new MoveMixedFlow(api, W);
    flow.begin();
    await until(() => flow.step !== "plan");
    await move();
    const txid = flow.result!.unknownTxid!;
    const resend = vi.spyOn(api, "resendMixedCoins");
    const moveAgain = vi.spyOn(api, "moveMixedCoins");
    const authorize = vi.spyOn(api, "authorize");
    await flow.resend();
    expect(resend).toHaveBeenCalledWith(W, txid);
    expect(moveAgain).not.toHaveBeenCalled();
    expect(authorize).not.toHaveBeenCalled();
    expect(flow).toMatchObject({ step: "done", resent: "unknown" });
    expect(MOVE_COPY.resent.unknown).toContain("sends it again");
    // A chunk the wallet no longer records resolved earlier.
    await expect(cmd.resendMixedCoins(W, "ab".repeat(32))).resolves.toEqual([{ txid: "ab".repeat(32), state: "resolved" }]);
  });

  it("a move whose coins changed after the confirm returns to the confirm with the new plan", async () => {
    installFixture({ scenario: "coinjoin-move" });
    const api = new IpcBackend("fixture");
    flow = new MoveMixedFlow(api, W);
    flow.begin();
    await until(() => flow.step !== "plan");
    const confirmed = flow.plan!;
    // Another plan (another sheet, or the coins changing) replaces the confirmed quote.
    await api.mixedCoinsSweepPlan(W, "wallet");
    await expect(api.moveMixedCoins(W, "wallet", confirmed.quoteId, "no-grant")).rejects.toMatchObject({ code: "coinjoin.plan_changed" });
    await api.mixedCoinsSweepPlan(W, "wallet");
    const moveSpy = vi.spyOn(api, "moveMixedCoins").mockRejectedValueOnce(appError("coinjoin.plan_changed"));
    await move();
    expect(moveSpy).toHaveBeenCalledTimes(1);
    expect(flow).toMatchObject({ step: "confirm", replanned: true });
    expect(flow.plan!.quoteId).not.toBe(confirmed.quoteId);
  });

  it("keeps a running move's result for the reopened sheet", async () => {
    await open("coinjoin-move");
    const done = move();
    flow.close();
    await done;
    expect(flow).toMatchObject({ open: false, step: "done" });
    flow.begin();
    expect(flow).toMatchObject({ open: true, step: "done" });
    // Closing a seen result drops it: the next open plans again.
    flow.close();
    expect(flow.step).toBe("plan");
  });

  it("a cancelled passphrase moves nothing: back at the confirm", async () => {
    await open("coinjoin-move");
    const going = flow.move();
    await until(() => flow.grants.pending !== null);
    flow.grants.cancel();
    await going;
    expect(flow.step).toBe("confirm");
    expect((await cmd.mixedCoinsSweepPlan(W, "wallet")).total).toBe(flow.plan!.total);
  });

  it("leaves the shielded destination to the shielded flow", async () => {
    installFixture({ scenario: "coinjoin-move" });
    await expect(cmd.mixedCoinsSweepPlan(W, "shielded")).rejects.toMatchObject({ code: "platform.not_implemented" });
  });
});

describe("Move mixed coins to Shielded", () => {
  it("quotes every coin of the CoinJoin balance in one lock, then moves it under a spend grant of their sum", async () => {
    await open("coinjoin-move", "shielded");
    expect(flow.step).toBe("confirm");
    const q = flow.shieldQuote!;
    expect(q).toMatchObject({ inputs: 3, totalDuffs: 3 * 10_000_100, fullyMixedDuffs: 2 * 10_000_100, notFullyMixedDuffs: 10_000_100 });
    // The lock's fee comes out of the coins, the pool fee out of the credits.
    expect(q.duffs + q.feeDuffs).toBe(q.totalDuffs);
    expect(BigInt(q.credits) + BigInt(q.poolFeeCredits)).toBe(BigInt(q.duffs) * 1000n);
    const short = await cmd.authorize({ kind: "spend", maxDuffs: q.totalDuffs - 1 }, W, { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE });
    await expect(cmd.shieldMixedCoins(W, short.id)).rejects.toMatchObject({ code: "platform.grant_exceeded" });

    await move();
    expect(flow.step).toBe("done");
    expect(flow.shielded!.state.kind).toBe("applied");
    expect(shieldResultText(flow.shielded!)).toEqual(SHIELDED_COPY.done.add);
    // The CoinJoin account is empty: a new quote has nothing to move.
    await expect(cmd.shieldMixedQuote(W)).rejects.toMatchObject({ code: "shielded.nothing_to_move" });
  });

  it("above 50 coins, combines them inside the CoinJoin balance first, then waits for them to confirm", async () => {
    await open("coinjoin-move-many", "shielded");
    expect(flow.step).toBe("combine");
    const plan = flow.consolidation!;
    expect(plan).toMatchObject({ total: 60 * 10_000_100, coinsAfter: 1, unconfirmed: 0 });
    expect(plan.chunks).toHaveLength(1);

    await move(() => flow.combine());
    expect(flow.step).toBe("done");
    expect(flow.combined).toBe(true);
    expect(combineResultText(flow.result!, amount)).toEqual({ kind: "done", title: MOVE_COPY.combine.done.title, text: MOVE_COPY.combine.done.text(amount(planFee(plan))) });
    // One coin is left, in the CoinJoin account, waiting for its confirmation: the move takes every coin.
    flow.again();
    await until(() => flow.step !== "plan");
    expect(flow.step).toBe("refused");
    expect(moveErrorText(flow.error)).toBe(MOVE_COPY.unconfirmed(1));
    expect(canRetry(flow.error)).toBe(true);
  });

  it("says Dash Platform off as at a send only where the move was sent: a refused quote sent nothing", async () => {
    const off = appError("platform.feature_off", { kind: "feature", feature: "platform" });
    installFixture({ scenario: "coinjoin-move-mixing" });
    const backend = new IpcBackend("fixture");
    vi.spyOn(backend, "shieldMixedQuote").mockRejectedValue(off);
    flow = new MoveMixedFlow(backend, W);
    flow.begin("shielded");
    await until(() => flow.step !== "plan");
    expect([flow.step, flow.planFailed]).toEqual(["refused", true]);
    expect(refusalText(flow)).toBe("Dash Platform is off until you next start DashPay Desktop, and this needs it.");
    expect(refusalText({ error: off, planFailed: false })).toBe("Nothing was sent: Dash Platform is off until you next start DashPay Desktop, and this needs it.");
  });

  it("is refused while the wallet mixes, and quotes once Stop Mixing ends it", async () => {
    await open("coinjoin-move-mixing", "shielded");
    expect(flow.step).toBe("mixing");
    expect(moveErrorText(flow.error)).toBe(MOVE_COPY.mixing.text);
    await flow.stopMixing();
    await until(() => flow.step !== "plan");
    expect(flow.step).toBe("confirm");
    expect(flow.shieldQuote).not.toBeNull();
  });

  it("a coin that came after the quote shows the new quote at the confirm", async () => {
    const fixture = await open("coinjoin-move", "shielded");
    const before = flow.shieldQuote!;
    const w = fixture.world.wallets[0];
    const coin = w.coins.find((u) => u.coinjoinRounds !== null)!;
    w.coins.push({ ...coin, outpoint: { txid: "ab".repeat(32), vout: 7 } });
    await move();
    expect(flow.step).toBe("confirm");
    expect(flow.replanned).toBe(true);
    expect(flow.shieldQuote!.totalDuffs).toBe(before.totalDuffs + coin.amount);
  });

  it("coins that changed as the lock was built show a fresh quote at the confirm, and the next Move goes", async () => {
    const fixture = await open("coinjoin-move", "shielded");
    const quotes = () => fixture.calls.filter((c) => c === "shield_mixed_quote").length;
    fixture.world.coinjoin.drainChanged = true;
    await move();
    expect([flow.step, flow.replanned, quotes()]).toEqual(["confirm", true, 2]);
    await move();
    expect(flow.step).toBe("done");
    expect(flow.shielded!.state.kind).toBe("applied");
  });

  it("a lock that signed with no verdict reads possibly sent and points to Tools ▸ Repair, and so does the next Move", async () => {
    const fixture = await open("coinjoin-move", "shielded");
    fixture.world.coinjoin.drainUnknown = "next";
    await move();
    expect([flow.step, moveErrorText(flow.error), canRetry(flow.error)]).toEqual(["refused", SHIELDED_COPY.fundingUnknown, false]);
    expect(flow.error).toMatchObject({ code: "platform.broadcast_unknown", data: { kind: "artifact", artifact: "shield/0/funding" } });
    flow.close();
    flow.begin("shielded");
    await until(() => flow.step !== "plan");
    await move();
    expect([flow.step, moveErrorText(flow.error)]).toEqual(["refused", SHIELDED_COPY.fundingUnknown]);
  });

  it("tells the Shielded card's listeners at once when a move that ran fails, as when it succeeds", async () => {
    const fixture = await open("coinjoin-move", "shielded");
    const heard = vi.fn();
    const off = onShieldedSettled(heard);
    try {
      fixture.world.coinjoin.drainUnknown = "next";
      await move();
      expect(flow.step).toBe("refused");
      await until(() => heard.mock.calls.length > 0);
      expect(heard).toHaveBeenCalledTimes(1);
    } finally {
      off();
    }
  });

  it("is one move on its way to Shielded, worth what its quote says arrives, as any other", async () => {
    const kept = () => shieldArrivals(W).moves.map(({ txid, duffs, state }) => ({ named: txid !== null, duffs, state }));
    for (const [ends, state] of [["applied", "landed"], ["proofWaiting", "sent"], ["notApplied", "refused"], ["refused", null]] as const) {
      forgetShieldMoves();
      const fixture = installFixture({ scenario: "coinjoin-move" });
      if (ends === "refused") fixture.world.coinjoin.drainUnknown = "next";
      else fixture.world.pending.shielded!.shield = ends;
      const api = new IpcBackend("fixture");
      flow = new MoveMixedFlow(api, W);
      flow.begin("shielded");
      await until(() => flow.step !== "plan");
      const duffs = Number(BigInt(flow.shieldQuote!.credits) / 1000n);
      const send = api.shieldMixedCoins.bind(api);
      vi.spyOn(api, "shieldMixedCoins").mockImplementation((...args) => {
        expect(kept()).toEqual([{ named: false, duffs, state: "running" }]);
        return send(...args);
      });
      await move();
      expect(kept(), ends).toEqual(state === null ? [] : [{ named: true, duffs, state }]);
    }
  });

  it("any other refusal of the move is shown, not quoted again", async () => {
    const fixture = installFixture({ scenario: "coinjoin-move" });
    const api = new IpcBackend("fixture");
    flow = new MoveMixedFlow(api, W);
    flow.begin("shielded");
    await until(() => flow.step !== "plan");
    vi.spyOn(api, "shieldMixedCoins").mockRejectedValueOnce(appError("invalid_argument"));
    await move();
    expect([flow.step, flow.replanned, fixture.calls.filter((c) => c === "shield_mixed_quote").length]).toEqual(["refused", false, 1]);
    expect(canRetry(flow.error)).toBe(false);
  });

  it("names the drain's refusals", () => {
    expect(moveErrorText(appError("shielded.coins_unconfirmed", { kind: "number", value: 2 }))).toBe(MOVE_COPY.unconfirmed(2));
    expect(moveErrorText(appError("shielded.coins_locked"))).toBe(MOVE_COPY.held);
    expect(moveErrorText(appError("shielded.move_running"))).toBe(MOVE_COPY.otherMove);
    expect(moveErrorText(appError("shielded.nothing_to_move"))).toBe(MOVE_COPY.nothing);
    expect(moveErrorText(appError("shielded.not_active"))).toBe(SHIELDED_COPY.card.inactive);
    expect(canRetry(appError("shielded.move_running"))).toBe(true);
    expect([moveErrorText(appError("shielded.coins_changed")), canRetry(appError("shielded.coins_changed"))]).toEqual([MOVE_COPY.planChanged, true]);
  });

  // MG: the card waits as Add does, with the same cause lines, and offers the unlock that lets it run.
  it("waits on Shielded's cause before the call, and names it on a refusal", () => {
    const status = (account: ShieldedStatus["account"], ready = false) => ({ active: true, ready, account, syncing: false, lastPassFailed: false }) as ShieldedStatus;
    expect(moveShieldWait(status("locked"))).toEqual({ why: "Unlock the wallet to sync Shielded, then try again.", unlock: "unlock" });
    expect(moveShieldWait(status("mixingOnly"))).toEqual({
      why: "Unlock the wallet fully to sync Shielded, then try again.",
      unlock: "unlockFully",
    });
    expect(moveShieldWait(status("watchOnly"))).toEqual({ why: "Shielded isn't available in a watch-only wallet.", unlock: null });
    expect(moveShieldWait(status("bound"))).toEqual({ why: SHIELDED_SYNC_COPY.syncing, unlock: null });
    expect(moveShieldWait(status("bound", true))).toBeNull();
    expect(moveShieldWait(null)).toBeNull();
    const notSynced = appError("shielded.not_synced");
    for (const wait of ["locked", "mixingOnly", "watchOnly", "syncing"] as const) expect(moveErrorText(notSynced, String, wait)).toBe(SHIELDED_SYNC_COPY.wait(wait));
    expect(moveErrorText(notSynced)).toBe(SHIELDED_SYNC_COPY.syncing);
  });

  it("sends a drain that may be out to Tools ▸ Repair, in the Shielded screen's words", () => {
    const unknown = appError("platform.broadcast_unknown", { kind: "artifact", artifact: "shield/0/funding" });
    expect([moveErrorText(unknown), canRetry(unknown)]).toEqual([SHIELDED_COPY.fundingUnknown, false]);
    expect(SHIELDED_COPY.fundingUnknown).toBe("This may have been sent. Open Tools ▸ Repair to settle it before moving into Shielded again.");
  });

  it("explains a drain refused for an earlier lock still being sent, splitting txid rows from recorded steps and unknown artifacts", () => {
    const row = appError("platform.will_be_sent", { kind: "artifact", artifact: "9f".repeat(32) });
    expect([moveErrorText(row), canRetry(row)]).toEqual([SHIELDED_COPY.fundingWillBeSentRow, false]);
    expect(moveErrorText(row)).toBe("An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop.");

    const step = appError("platform.will_be_sent", { kind: "artifact", artifact: "shield/0/funding" });
    expect([moveErrorText(step), canRetry(step)]).toEqual([SHIELDED_COPY.fundingWillBeSent, false]);
    expect(moveErrorText(step)).toBe("An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop, then open Tools ▸ Repair.");

    expect(moveErrorText(appError("platform.will_be_sent"))).toBe(SHIELDED_COPY.fundingWillBeSent);
    expect(moveErrorText(appError("platform.will_be_sent", { kind: "artifact", artifact: "unknown" }))).toBe(SHIELDED_COPY.fundingWillBeSent);
  });

  it("reads that refusal in the language in use when it is shown, not the one the app started in", () => {
    const unknown = appError("platform.broadcast_unknown", { kind: "artifact", artifact: "shield/0/funding" });
    try {
      ui.set({ prefs: { ...DEFAULT_PREFS, language: "en-XA" } });
      expect(moveErrorText(unknown)).toMatch(/^⟦.+⟧$/);
    } finally {
      ui.set({ prefs: { ...DEFAULT_PREFS, language: null } });
    }
    expect(moveErrorText(unknown)).toBe("This may have been sent. Open Tools ▸ Repair to settle it before moving into Shielded again.");
  });
});

describe("Move mixed coins, the flow's edges", () => {
  const PLAN: MixedCoinsSweepPlan = { destination: "wallet", total: 30, chunks: [{ inputs: 3, amount: 27, fee: 3 }], fullyMixed: 20, notFullyMixed: 10, unconfirmed: 0, quoteId: "q" };
  const stub = (over: Partial<Record<keyof MoveMixedApi, unknown>>) => new MoveMixedFlow({ stopMixing: vi.fn().mockResolvedValue(undefined), ...over } as unknown as MoveMixedApi, W);

  it("after Stop Mixing, plans again while the last session winds down", async () => {
    const mixing = appError("coinjoin.mixing_active");
    const plan = vi.fn().mockRejectedValueOnce(mixing).mockRejectedValueOnce(mixing).mockRejectedValueOnce(mixing).mockResolvedValue(PLAN);
    const f = stub({ mixedCoinsSweepPlan: plan });
    f.begin();
    await vi.waitFor(() => expect(f.step).toBe("mixing"));
    await f.stopMixing();
    expect([f.step, plan.mock.calls.length]).toEqual(["confirm", 4]);
  });

  it("a stale approval offers Try again, which plans afresh", async () => {
    const plan = vi.fn().mockResolvedValue(PLAN);
    const f = stub({ mixedCoinsSweepPlan: plan, moveMixedCoins: vi.fn().mockRejectedValue(appError("coinjoin.grant_invalid")) });
    f.grants.withGrant = (async (_p: unknown, _w: unknown, run: (g: { id: string }) => Promise<unknown>) => ({ value: await run({ id: "g" }) })) as typeof f.grants.withGrant;
    f.begin();
    await vi.waitFor(() => expect(f.step).toBe("confirm"));
    await f.move();
    expect([f.step, moveErrorText(f.error), canRetry(f.error)]).toEqual(["refused", MOVE_COPY.changed, true]);
    expect(canRetry(appError("coinjoin.nothing_to_move"))).toBe(false);
    f.again();
    await vi.waitFor(() => expect(f.step).toBe("confirm"));
    expect(plan).toHaveBeenCalledTimes(2);
  });

  it("a plan refusal that came while the sheet was closed is not kept: reopening plans again", async () => {
    const plan = vi.fn().mockRejectedValueOnce(appError("coinjoin.mixing_active")).mockRejectedValueOnce(appError("coinjoin.nothing_to_move")).mockResolvedValue(PLAN);
    let stopped!: () => void;
    const f = stub({ mixedCoinsSweepPlan: plan, stopMixing: vi.fn(() => new Promise<void>((ok) => (stopped = ok))) });
    f.begin();
    await vi.waitFor(() => expect(f.step).toBe("mixing"));
    const stopping = f.stopMixing();
    f.close();
    stopped();
    await stopping;
    expect(f.step).toBe("refused");
    f.begin();
    await vi.waitFor(() => expect(f.step).toBe("confirm"));
  });

  describe("a plan read after a close and reopen", () => {
    const QUOTE: MixedShieldQuote = { inputs: 3, totalDuffs: 30, feeDuffs: 2, duffs: 28, poolFeeCredits: "1000", credits: "27000", fullyMixedDuffs: 20, notFullyMixedDuffs: 10 };
    const COMBINE: MixedCoinsConsolidationPlan = { total: 30, chunks: [{ inputs: 60, amount: 29, fee: 1 }], fullyMixed: 20, notFullyMixed: 10, coinsAfter: 1, unconfirmed: 0, quoteId: "c" };
    const MOVED = { moved: 30, received: 27, fee: 3, remaining: 0, txids: [], failureCode: null, unknownTxid: null };
    const deferred = <T,>() => {
      let resolve!: (v: T) => void;
      let reject!: (e: unknown) => void;
      const promise = new Promise<T>((ok, no) => ((resolve = ok), (reject = no)));
      return { promise, resolve, reject };
    };
    const settle = () => new Promise((r) => setTimeout(r, 0));
    const granted = (f: MoveMixedFlow) => {
      f.grants.withGrant = (async (_p: unknown, _w: unknown, run: (g: { id: string }) => Promise<unknown>) => ({ value: await run({ id: "g" }) })) as typeof f.grants.withGrant;
    };
    /** Only the current destination's plan is shown. */
    const shows = (f: MoveMixedFlow, step: string, kind: "wallet" | "shielded" | "combine") =>
      expect({ step: f.step, destination: f.destination, plan: f.plan !== null, quote: f.shieldQuote !== null, combine: f.consolidation !== null }).toEqual({
        step,
        destination: kind === "wallet" ? "wallet" : "shielded",
        plan: kind === "wallet",
        quote: kind === "shielded",
        combine: kind === "combine",
      });

    it("a late Shielded quote does not show beside the wallet plan, and Move moves to the wallet", async () => {
      const quote = deferred<MixedShieldQuote>();
      const shieldMixedCoins = vi.fn();
      const moveMixedCoins = vi.fn().mockResolvedValue(MOVED);
      const f = stub({ mixedCoinsSweepPlan: vi.fn().mockResolvedValue(PLAN), shieldMixedQuote: vi.fn(() => quote.promise), shieldMixedCoins, moveMixedCoins });
      granted(f);
      f.begin("shielded");
      f.close();
      f.begin("wallet");
      await vi.waitFor(() => expect(f.step).toBe("confirm"));
      quote.resolve(QUOTE);
      await settle();
      shows(f, "confirm", "wallet");
      await f.move();
      expect(moveMixedCoins).toHaveBeenCalledWith(W, "wallet", "q", "g");
      expect(shieldMixedCoins).not.toHaveBeenCalled();
      expect(f.step).toBe("done");
    });

    it("a late wallet plan does not show while the Shielded quote is read, nor after", async () => {
      const plan = deferred<MixedCoinsSweepPlan>();
      const quote = deferred<MixedShieldQuote>();
      const f = stub({ mixedCoinsSweepPlan: vi.fn(() => plan.promise), shieldMixedQuote: vi.fn(() => quote.promise) });
      f.begin("wallet");
      f.close();
      f.begin("shielded");
      plan.resolve(PLAN);
      await settle();
      expect([f.step, f.plan]).toEqual(["plan", null]);
      quote.resolve(QUOTE);
      await vi.waitFor(() => expect(f.step).toBe("confirm"));
      shows(f, "confirm", "shielded");
    });

    it("a late consolidation round does not replace the wallet plan", async () => {
      const combine = deferred<MixedCoinsConsolidationPlan>();
      const f = stub({
        mixedCoinsSweepPlan: vi.fn().mockResolvedValue(PLAN),
        shieldMixedQuote: vi.fn().mockRejectedValue(appError("shielded.too_many_inputs", { kind: "number", value: 60 })),
        mixedCoinsConsolidationPlan: vi.fn(() => combine.promise),
      });
      f.begin("shielded");
      await settle();
      f.close();
      f.begin("wallet");
      await vi.waitFor(() => expect(f.step).toBe("confirm"));
      combine.resolve(COMBINE);
      await settle();
      shows(f, "confirm", "wallet");
    });

    it("a late plan read that fails does not refuse the current plan", async () => {
      const quote = deferred<MixedShieldQuote>();
      const f = stub({ mixedCoinsSweepPlan: vi.fn().mockResolvedValue(PLAN), shieldMixedQuote: vi.fn(() => quote.promise) });
      f.begin("shielded");
      f.close();
      f.begin("wallet");
      await vi.waitFor(() => expect(f.step).toBe("confirm"));
      quote.reject(appError("shielded.coins_locked"));
      await settle();
      expect(f.error).toBeNull();
      shows(f, "confirm", "wallet");
    });

    it("a late Shielded quote while the wallet move runs leaves the move and its result alone", async () => {
      const quote = deferred<MixedShieldQuote>();
      const moved = deferred<typeof MOVED>();
      const shieldMixedCoins = vi.fn();
      const f = stub({ mixedCoinsSweepPlan: vi.fn().mockResolvedValue(PLAN), shieldMixedQuote: vi.fn(() => quote.promise), shieldMixedCoins, moveMixedCoins: vi.fn(() => moved.promise) });
      granted(f);
      f.begin("shielded");
      f.close();
      f.begin("wallet");
      await vi.waitFor(() => expect(f.step).toBe("confirm"));
      const going = f.move();
      await vi.waitFor(() => expect(f.step).toBe("running"));
      quote.resolve(QUOTE);
      await settle();
      expect([f.step, f.running, f.shieldQuote]).toEqual(["running", true, null]);
      moved.resolve(MOVED);
      await going;
      expect([f.step, f.shieldQuote, f.result?.received]).toEqual(["done", null, 27]);
      expect(shieldMixedCoins).not.toHaveBeenCalled();
    });

    it("a late wallet plan while Stop Mixing runs does not offer a move", async () => {
      const plan = deferred<MixedCoinsSweepPlan>();
      const stopped = deferred<void>();
      const f = stub({
        mixedCoinsSweepPlan: vi.fn(() => plan.promise),
        shieldMixedQuote: vi.fn().mockRejectedValueOnce(appError("shielded.mixing_active")).mockResolvedValue(QUOTE),
        stopMixing: vi.fn(() => stopped.promise),
      });
      f.begin("wallet");
      f.close();
      f.begin("shielded");
      await vi.waitFor(() => expect(f.step).toBe("mixing"));
      const stopping = f.stopMixing();
      plan.resolve(PLAN);
      await settle();
      expect([f.step, f.running, f.plan]).toEqual(["mixing", true, null]);
      stopped.resolve();
      await stopping;
      shows(f, "confirm", "shielded");
    });
  });

  it("a refusal that came while the sheet was closed waits for it", async () => {
    let refuse!: (e: unknown) => void;
    const plan = vi.fn().mockResolvedValueOnce(PLAN).mockResolvedValue(PLAN);
    const f = stub({ mixedCoinsSweepPlan: plan, moveMixedCoins: vi.fn(() => new Promise((_, no) => (refuse = no))) });
    f.grants.withGrant = (async (_p: unknown, _w: unknown, run: (g: { id: string }) => Promise<unknown>) => ({ value: await run({ id: "g" }) })) as typeof f.grants.withGrant;
    f.begin();
    await vi.waitFor(() => expect(f.step).toBe("confirm"));
    const going = f.move();
    await vi.waitFor(() => expect(f.step).toBe("running"));
    f.close();
    refuse(appError("coinjoin.vault_locked"));
    await going;
    f.begin();
    expect([f.open, f.step, plan.mock.calls.length]).toEqual([true, "refused", 1]);
    f.close();
    expect(f.step).toBe("plan");
  });
});

// The card follows the CoinJoin account's free or held coins, not its denominations.
describe("the move card", () => {
  const status = (coinjoinAccount: number, extra: Partial<CoinJoinStatus["balances"]> = {}) =>
    ({ unavailable: null, balances: { anonymizable: 0, denominated: 0, normalizedAnonymized: 0, fullyMixed: 0, mixableUnfinished: 0, coinjoinAccount, coinjoinMovable: coinjoinAccount, heldFromMixing: 0, heldReturnable: 0, ...extra } }) as unknown as CoinJoinStatus;
  const idle = { open: false, running: false, step: "plan" as const };

  it("shows for a collateral alone, a consolidated output, held coins alone, and after a restart", () => {
    expect(showsMoveCard(status(40_000), idle)).toBe(true);
    expect(showsMoveCard(status(3_000_000_000), idle)).toBe(true);
    // Held legacy or hand-off coins with zero free CoinJoin coins must still show the card.
    expect(showsMoveCard(status(0, { heldFromMixing: 10_000_100, heldReturnable: 10_000_100 }), idle)).toBe(true);
    expect(showsMoveCard(status(0, { heldFromMixing: 40_000, heldReturnable: 40_000 }), idle)).toBe(true);
    // A fresh app: no flow kept, the account's coins are what counts.
    resetMoveMixed();
    resetReturnToCore();
    expect(showsMoveCard(status(3_000_000_000), new MoveMixedFlow({} as MoveMixedApi, W))).toBe(true);
    expect(showsMoveCard(status(0, { heldFromMixing: 10_000_100, heldReturnable: 10_000_100 }), new MoveMixedFlow({} as MoveMixedApi, W), new ReturnToCoreFlow({} as ReturnToCoreApi, W))).toBe(true);
  });

  it("hides when the account holds nothing free or held, unless a move or return runs or waits", () => {
    expect(showsMoveCard(status(0, { denominated: 0 }), idle)).toBe(false);
    // Coins that cost as much to move as they bring stay, and nothing is offered for them.
    expect(showsMoveCard(status(10_000, { coinjoinMovable: 0, heldFromMixing: 10_000, heldReturnable: 0 }), idle)).toBe(false);
    expect(showsMoveCard(status(0), { ...idle, step: "done" })).toBe(true);
    expect(showsMoveCard(status(0), idle, { ...idle, step: "done" })).toBe(true);
    expect(showsMoveCard({ ...status(40_000), unavailable: { kind: "watchOnly" } } as CoinJoinStatus, idle)).toBe(false);
    expect(showsMoveCard({ ...status(0, { heldFromMixing: 10_000_100, heldReturnable: 10_000_100 }), unavailable: { kind: "watchOnly" } } as CoinJoinStatus, idle)).toBe(false);
  });
});

describe("ReturnToCoreFlow", () => {
  afterEach(() => {
    resetReturnToCore();
    clearMocks();
  });

  it("plans, authorizes a spend grant for the held total, returns held coins, and clears heldFromMixing", async () => {
    installFixture({ scenario: "coinjoin-held" });
    const api = new IpcBackend("fixture");
    const before = await api.coinjoinStatus(W);
    expect(before.balances.coinjoinAccount).toBe(0);
    expect(before.balances.heldFromMixing).toBe(20_040_200);

    const rf = returnToCoreFor(api, W);
    rf.begin();
    await until(() => rf.step === "confirm");
    expect(rf.plan?.total).toBe(20_040_200);
    expect(rf.plan?.chunks).toHaveLength(1);

    const done = rf.returnNow();
    await until(() => rf.grants.pending !== null || !rf.running);
    if (rf.grants.pending) expect(await rf.grants.submit(FIXTURE_PASSPHRASE)).toBe(true);
    await done;
    expect(rf.step).toBe("done");
    expect(rf.result?.failureCode).toBeNull();
    expect(rf.result?.moved).toBe(20_040_200);
    expect(returnResultText(rf.result!, (n) => `${n} duffs`).kind).toBe("done");

    const after = await api.coinjoinStatus(W);
    expect(after.balances.heldFromMixing).toBe(0);
  });

  it("offers Stop Mixing when mixing runs, then plans the held return", async () => {
    installFixture({ scenario: "coinjoin-held-mixing" });
    const api = new IpcBackend("fixture");
    const rf = new ReturnToCoreFlow(api, W);
    rf.begin();
    await until(() => rf.step === "mixing");
    expect(returnRefusalText(rf)).toBe(RETURN_COPY.mixing.text);
    await rf.stopMixing();
    expect(rf.step).toBe("confirm");
    expect(rf.plan?.total).toBe(20_040_200);
  });

  it("replans on coinjoin.plan_changed instead of leaving the user stuck", async () => {
    installFixture({ scenario: "coinjoin-held" });
    const api = new IpcBackend("fixture");
    const spy = vi.spyOn(api, "returnFromMixing").mockRejectedValueOnce(appError("coinjoin.plan_changed"));
    const rf = new ReturnToCoreFlow(api, W);
    rf.begin();
    await until(() => rf.step === "confirm");
    const run = rf.returnNow();
    await until(() => rf.grants.pending !== null || !rf.running);
    if (rf.grants.pending) expect(await rf.grants.submit(FIXTURE_PASSPHRASE)).toBe(true);
    await run;
    expect(spy).toHaveBeenCalledTimes(1);
    expect(rf.step).toBe("confirm");
    expect(rf.replanned).toBe(true);
  });

  it("supports Try again (resend) when a return chunk has unknown broadcast outcome", async () => {
    installFixture({ scenario: "coinjoin-held-unknown" });
    const api = new IpcBackend("fixture");
    const rf = new ReturnToCoreFlow(api, W);
    rf.begin();
    await until(() => rf.step === "confirm");
    const run = rf.returnNow();
    await until(() => rf.grants.pending !== null || !rf.running);
    if (rf.grants.pending) expect(await rf.grants.submit(FIXTURE_PASSPHRASE)).toBe(true);
    await run;
    expect(rf.step).toBe("done");
    expect(rf.result?.unknownTxid).not.toBeNull();
    expect(returnResultText(rf.result!, (n) => `${n}`).kind).toBe("unknown");
    await rf.resend();
    expect(rf.resent).toBe("unknown");
  });

  it("explains a gap_limit refusal with the receive gap-limit way out", () => {
    expect(returnRefusalText({ error: appError("gap_limit"), planFailed: false })).toBe(t("receive.dash.gapLimit"));
  });
});
