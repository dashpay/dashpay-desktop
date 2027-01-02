// The "Add from Dash wallet" flow: it runs under the quote's duffs grant, a lock that was not applied
// is finished with one duff of grant, the sheet can close while the call runs, and the refusals have
// their words.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { PendingPlatformFund, PlatformFundOutcome, FundAmount } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { fakeVault } from "../tools/testApi";
import { endedBeforeApply, finishAfter, fundCanChange, fundMoved, fundErrorText, fundFor, fundRowView, PlatformFundFlow, resetPlatformFunds } from "./fund";
import { onMoveSettled } from "./move";

const duffsOf = (a: FundAmount) => (a.kind === "duffs" ? a.duffs : 0);

const APPLIED: PlatformFundOutcome = { txid: "lock1", state: { kind: "applied", credits: "49944000000" } };
const GRANT = { maxDuffs: 50_001_000, maxCredits: "0" };
const credits = (c: string) => `${Number(BigInt(c) / 1000n) / 1e8} tDASH`;
const duffs = (d: number) => `${d / 1e8} tDASH`;
const text = (e: unknown) => fundErrorText(e, credits, duffs);

function setup(lock = { encrypted: false }) {
  const vault = fakeVault(lock);
  const calls: string[] = [];
  let answer: ((o: PlatformFundOutcome) => void) | null = null;
  const api = {
    ...vault.api,
    platformFund: vi.fn(
      (_w: string, a: FundAmount, grant: string) =>
        new Promise<PlatformFundOutcome>((resolve) => {
          calls.push(`fund ${duffsOf(a)} ${grant}`);
          answer = resolve;
        }),
    ),
    resumePlatformFund: vi.fn(async (_w: string, txid: string, grant: string) => (calls.push(`resume ${txid} ${grant}`), APPLIED)),
  };
  const flow = new PlatformFundFlow(api, WALLET_A);
  return { flow, api, vault, calls, answer: (o: PlatformFundOutcome) => answer!(o) };
}

afterEach(() => resetPlatformFunds());

const pendingFund = (p: Partial<PendingPlatformFund> = {}): PendingPlatformFund => ({ txid: "lock1", duffs: 5_000, proved: true, consumptionUnknown: false, state: "ready", ...p });

describe("the Add from Dash wallet flow", () => {
  it("names Repair for an add that waits to be sent and that Platform takes no more", () => {
    const refused = appError("credits.preflight_refused");
    const repair = "Dash Platform no longer accepts this transfer, so the app won't send it. To get this Dash back, open Tools ▸ Repair.";
    expect(fundErrorText(refused, credits, duffs, { request: { kind: "resume", txid: "aa" } })).toBe(repair);
    expect(fundErrorText(refused, credits, duffs, { request: { kind: "add", duffs: 1 } })).not.toBe(repair);
  });

  it("names the update for an add under rules this version doesn't know", () => {
    const newer = appError("credits.rules_unsupported");
    const update = "Dash Platform's rules changed. Nothing was sent. Update DashPay Desktop, then try again.";
    for (const request of [{ kind: "add", duffs: 1 }, { kind: "resume", txid: "aa" }] as const) expect(fundErrorText(newer, credits, duffs, { request })).toBe(update);
  });

  it("an add Platform took before ends as one it took now", async () => {
    const { flow, api } = setup();
    api.resumePlatformFund.mockImplementationOnce(async (...[, txid, , progressId]: unknown[]) => {
      flow.recordProgress({ kind: "moveProgress", network: "testnet", walletId: WALLET_A, progressId: progressId as number, stage: "confirmCoreLock", status: { kind: "running" } });
      return { txid: txid as string, state: { kind: "alreadyAdded" } };
    });
    await flow.resume("lockA");
    expect([flow.step, flow.moveSteps.length > 0]).toEqual(["done", true]);
    expect(flow.moveSteps.every((s) => s.state === "done")).toBe(true);
  });

  it("says it is preparing once an add's call has been pending for a second, and only then", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { flow, answer } = setup();
      flow.begin();
      flow.next(50_000_000);
      const going = flow.run(GRANT);
      await vi.advanceTimersByTimeAsync(0);
      expect(flow.step).toBe("running");
      await vi.advanceTimersByTimeAsync(999);
      expect(flow.preparing.shown).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(flow.preparing.shown).toBe(true);
      answer(APPLIED);
      await going;
      expect([flow.step, flow.preparing.shown]).toEqual(["done", false]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("adds under a duffs grant, can close while it runs, and reads again", async () => {
    const { flow, vault, calls, answer } = setup();
    const settled = vi.fn();
    const stop = onMoveSettled(settled);
    flow.begin();
    flow.next(50_000_000);
    const going = flow.run(GRANT);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 50_001_000, maxCredits: "0" }, walletId: WALLET_A });
    flow.close();
    await flow.run(GRANT);
    expect(calls).toEqual(["fund 50000000 grant-1"]);
    expect(flow.unseen).toBe(false);
    answer(APPLIED);
    await going;
    expect([flow.unseen, flow.step, flow.outcome]).toEqual([true, "done", APPLIED]);
    flow.begin();
    expect(flow.step).toBe("done");
    flow.close();
    expect([flow.unseen, flow.step]).toEqual([false, "form"]);
    expect(settled).toHaveBeenCalledTimes(1);
    stop();
  });

  it("a Core Max (Max from the Dash wallet) is sent with the confirmed coin set, never as an amount with the fee on top", async () => {
    const { flow, api, answer } = setup();
    flow.begin();
    flow.next(199_998_956, true);
    expect(flow.request).toEqual({ kind: "add", duffs: 199_998_956, all: true });
    const going = flow.run({ maxDuffs: 200_000_000, maxCredits: "0" }, "confirmed-set");
    await vi.waitFor(() => expect(api.platformFund).toHaveBeenCalled());
    answer(APPLIED);
    await going;
    expect(api.platformFund.mock.calls).toEqual([[WALLET_A, { kind: "quotedAll", coinSet: "confirmed-set" }, "grant-1", expect.any(Number)]]);
    flow.begin();
    flow.close();
    flow.begin();
    flow.next(50_000_000);
    expect(flow.request).toEqual({ kind: "add", duffs: 50_000_000 });
  });

  it("a Core Max's refusals say what Max needs; an amount's keep their own words", () => {
    const max = { request: { kind: "add" as const, duffs: 1, all: true } };
    for (const said of [fundErrorText(appError("credits.coins_locked"), credits, duffs, max), text(appError("credits.coins_locked"))]) expect(said).toContain("is set aside for a payment or a masternode");
    expect(fundErrorText(appError("credits.too_many_inputs", { kind: "number", value: 61 }), credits, duffs, max)).toBe("Max needs at most 50 coins; this wallet has 61. Enter an amount instead.");
    expect(text(appError("credits.mixing_active"))).toBe("Max can't run while mixing. Stop mixing first, or enter an amount.");
    expect(text(appError("credits.move_running"))).toBe("Another move of your coins is running. Try Max again when it's done.");
    expect(text(appError("credits.coins_changed"))).toBe("Your Dash wallet changed since this was worked out. Review the amount again.");
    expect(fundCanChange(appError("credits.coins_changed"))).toBe(true);
    // A Max's grant is exactly its quote's total: one exceeded means the coins grew since.
    expect(fundErrorText(appError("platform.grant_exceeded"), credits, duffs, max)).toBe("Your Dash wallet changed since this was worked out. Review the amount again.");
    expect(text(appError("platform.grant_exceeded"))).not.toContain("Your Dash wallet changed");
  });

  it("a Core Max below the smallest amount says what Max can move, and never that it leaves coins out", () => {
    const max = { request: { kind: "add" as const, duffs: 1, all: true } };
    const below = (leftDuffs: number) => appError("credits.below_minimum", { kind: "maxMinimum", min: 56_001, duffs: 3_852, leftDuffs, arrivingDuffs: 0, arrivingClears: false, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
    for (const left of [3_000, 0]) expect(fundErrorText(below(left), credits, duffs, max)).toBe("Max can move only 0.00003852 tDASH, which is less than the smallest amount, 0.00056001 tDASH.");
    const typed = appError("credits.below_minimum", { kind: "limit", duffs: 56_001 });
    expect(text(typed)).toBe("Too small to add: the smallest amount is 0.00056001 tDASH.");
    expect(fundErrorText(typed, credits, duffs, max)).toBe(text(typed));
  });

  it("distinguishes held, too many and other-account arriving coins", () => {
    const refusal = (arrivingDuffs: number, arrivingBlock: "held" | "inputCap" | null, otherArrivingDuffs = 0) =>
      appError("credits.below_minimum", { kind: "maxMinimum", min: 56_001, duffs: 0, leftDuffs: 0, arrivingDuffs, arrivingClears: false, arrivingBlock, heldDuffs: 0, otherArrivingDuffs });
    const text = (e: unknown) => fundErrorText(e, credits, duffs, { request: { kind: "add", duffs: 0, all: true } });
    expect(text(refusal(200_000, "held"))).toBe("Max can't run yet: some arriving Dash is held. Try Max again once it confirms.");
    expect(text(refusal(200_000, "inputCap"))).toBe("Your Dash is still arriving (0.002 tDASH), and Max can't move it as it is.");
    expect(text(refusal(0, null, 200_000))).toBe("Your Dash is still arriving (0.002 tDASH), and Max can't move it as it is.");
  });

  it("a Core Max of nothing says the coins are arriving (and whether Max can move them once they've confirmed), that CoinJoin funds are kept apart, or that the wallet has nothing to move, never 0.00000000 or the minimum", () => {
    const max = { request: { kind: "add" as const, duffs: 1, all: true } };
    const zero = (leftDuffs: number, arrivingDuffs: number, arrivingClears = arrivingDuffs > 0) => appError("credits.below_minimum", { kind: "maxMinimum", min: 56_001, duffs: 0, leftDuffs, arrivingDuffs, arrivingClears, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
    expect(fundErrorText(zero(7_000, 200_000), credits, duffs, max)).toBe("Your Dash is still arriving (0.002 tDASH). Max can move it once it's confirmed.");
    expect(fundErrorText(zero(7_000, 5_000, false), credits, duffs, max)).toBe("Your Dash is still arriving (0.00005 tDASH), and it's less than the smallest amount you can move.");
    expect(fundErrorText(zero(200_000, 0), credits, duffs, max)).toBe("Max has nothing to move: your CoinJoin funds are kept apart from this transfer.");
    expect(fundErrorText(zero(0, 0), credits, duffs, max)).toBe("There's nothing in your Dash wallet to move.");
    for (const e of [zero(7_000, 200_000), zero(7_000, 5_000, false), zero(200_000, 0), zero(0, 0)]) expect(fundErrorText(e, credits, duffs, max)).not.toMatch(/0\.00000000|Too small/);
  });

  it("finishes a lock that was not applied with one duff of grant and no confirm step", async () => {
    const { flow, vault, calls } = setup();
    await flow.resume("lock1");
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 1, maxCredits: "0" } });
    expect(calls).toEqual(["resume lock1 grant-1"]);
    expect([flow.open, flow.step, flow.outcome]).toEqual([true, "done", APPLIED]);
  });

  it("a cancelled passphrase ran nothing: back at the confirm step, and nothing is read again", async () => {
    const { flow, api } = setup({ encrypted: true });
    const settled = vi.fn();
    const stop = onMoveSettled(settled);
    flow.begin();
    flow.next(50_000_000);
    const going = flow.run(GRANT);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await going;
    expect([flow.step, api.platformFund.mock.calls.length, settled.mock.calls.length]).toEqual(["confirm", 0, 0]);
    stop();
  });

  it("a cancelled Finish passphrase closes the sheet instead of leaving an empty form", async () => {
    const { flow, api } = setup({ encrypted: true });
    const going = flow.resume("lock1");
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await going;
    expect([flow.open, flow.step, api.resumePlatformFund.mock.calls.length]).toEqual([false, "form", 0]);
  });

  it("a refusal keeps its error, reads again, and offers Back when another amount may pass", async () => {
    const { flow, api } = setup();
    const settled = vi.fn();
    const stop = onMoveSettled(settled);
    api.platformFund.mockRejectedValueOnce(appError("credits.below_minimum", { kind: "limit", duffs: 56_001 }));
    flow.begin();
    flow.next(10);
    await flow.run(GRANT);
    expect([flow.step, fundCanChange(flow.error)]).toEqual(["refused", true]);
    expect(settled).toHaveBeenCalledTimes(1);
    flow.back();
    expect([flow.step, flow.error]).toEqual(["form", null]);
    flow.next(50_000_000);
    api.platformFund.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "x" }));
    await flow.run(GRANT);
    expect([flow.step, fundCanChange(flow.error)]).toEqual(["refused", false]);
    stop();
  });

  it("a refused Finish offers its own lock again, never another add", async () => {
    const { flow, api, calls } = setup();
    api.resumePlatformFund.mockRejectedValueOnce(appError("platform.needs_grant"));
    await flow.resume("lockA");
    expect(flow.step).toBe("refused");
    const ctx = { request: flow.request, pending: [pendingFund({ txid: "lockB" }), pendingFund({ txid: "lockA", duffs: 50_000_000 })] };
    expect(finishAfter(flow.error, ctx)).toEqual({ txid: "lockA", duffs: 50_000_000, action: "finish" });
    expect(fundErrorText(flow.error, credits, duffs, ctx)).toBe(
      "0.5 tDASH isn't added yet. Choose Finish: it adds the same Dash, not more.",
    );
    await flow.resume(finishAfter(flow.error, ctx)!.txid);
    expect(api.resumePlatformFund.mock.calls.map((c) => c[1])).toEqual(["lockA", "lockA"]);
    expect(calls).toEqual(["resume lockA grant-2"]);
    expect([flow.step, flow.outcome]).toEqual(["done", APPLIED]);
  });

  it("a refused Check again keeps Check again on its own lock, whatever else waits, in either order", async () => {
    const { flow, api } = setup();
    api.resumePlatformFund.mockRejectedValueOnce(appError("platform.lease_expired"));
    await flow.resume("lockA");
    const a = pendingFund({ txid: "lockA", state: "checking", consumptionUnknown: true });
    const b = pendingFund({ txid: "lockB", duffs: 70_000_000 });
    for (const pending of [
      [a, b],
      [b, a],
    ]) {
      const ctx = { request: flow.request, pending };
      expect(finishAfter(flow.error, ctx)).toEqual({ txid: "lockA", duffs: 5_000, action: "checkAgain" });
      expect(fundErrorText(flow.error, credits, duffs, ctx)).toBe("Choose Check again: it adds no more Dash.");
    }
  });

  it("a new add's refusal never offers a lock listed for another add", async () => {
    const { flow, api } = setup();
    api.platformFund.mockRejectedValueOnce(appError("platform.needs_grant"));
    flow.begin();
    flow.next(50_000_000);
    await flow.run(GRANT);
    const ctx = { request: flow.request, pending: [pendingFund({ txid: "other", duffs: 70_000_000 })] };
    expect(finishAfter(flow.error, ctx)).toBeNull();
    expect(fundErrorText(flow.error, credits, duffs, ctx)).toBe(
      "This didn't finish. If Home shows it pending, finish it there. Otherwise, try again.",
    );
  });

  it("keeps one flow per wallet", () => {
    const { api } = setup();
    expect(fundFor(api, WALLET_A)).toBe(fundFor(api, WALLET_A));
    expect(fundFor(api, "other")).not.toBe(fundFor(api, WALLET_A));
  });
});

describe("the Add from Dash wallet error texts", () => {
  it("names the minimum and what is short", () => {
    expect(text(appError("credits.below_minimum", { kind: "limit", duffs: 56_001 }))).toBe("Too small to add: the smallest amount is 0.00056001 tDASH.");
    expect(text(appError("credits.below_minimum", { kind: "number", value: 56_001 }))).toBe("Too small to add.");
    expect(text(appError("credits.below_minimum"))).toBe("Too small to add.");
    expect(text(appError("credits.funding_insufficient", { kind: "duffs", needed: 200_000_000, available: 100_000_000 }))).toBe("Not enough Dash in your wallet: 2 tDASH needed with the fee, 1 tDASH available.");
  });

  it("has words for the too-many-coins and unfinished-add refusals", () => {
    expect(text(appError("credits.too_many_inputs", { kind: "number", value: 700 }))).toBe("That uses too many coins at once. Try a smaller amount.");
    expect(text(appError("credits.fund_pending", { kind: "txid", txid: "ab" }))).toBe("An earlier move to Platform is still pending.");
    expect(text(appError("platform.feature_off", { kind: "feature", feature: "platform" }))).toBe("Nothing was sent: Dash Platform is off until you next start DashPay Desktop, and this needs it.");
  });

  it("a refused Finish names its own lock only while it can still be finished", () => {
    const ended = ["platform.needs_grant", "platform.lease_revoked", "platform.lease_expired"] as const;
    const resume = { kind: "resume", txid: "lock1" } as const;
    const unknown = "This didn't finish. If Home shows it pending, finish it there. Otherwise, try again.";
    for (const code of ended) {
      const e = appError(code);
      expect(finishAfter(e, { request: resume, pending: [pendingFund({ txid: "lock1" })] })?.action).toBe("finish");
      for (const pending of [null, [], [pendingFund({ txid: "lock1", state: "tooSmall" })], [pendingFund({ txid: "other" })]]) {
        expect(finishAfter(e, { request: resume, pending })).toBeNull();
        expect(fundErrorText(e, credits, duffs, { request: resume, pending })).toBe(unknown);
      }
      expect(text(e)).toBe(unknown);
      expect(fundCanChange(e)).toBe(false);
    }
    expect(finishAfter(appError("platform.broadcast_unknown"), { request: resume, pending: [pendingFund({ txid: "lock1" })] })).toBeNull();
    expect(finishAfter(new Error("x"), { request: resume, pending: [pendingFund({ txid: "lock1" })] })).toBeNull();
  });

  it("a refused approval says nothing was locked for a new add, and that the lock still waits for a Finish", () => {
    const e = appError("platform.grant_invalid");
    expect(text(e)).toBe("The approval was not accepted, so nothing was locked. Try again.");
    expect(fundErrorText(e, credits, duffs, { request: { kind: "add", duffs: 50_000_000 } })).toBe("The approval was not accepted, so nothing was locked. Try again.");
    const resume = { request: { kind: "resume", txid: "lock1" } as const, pending: [pendingFund({ txid: "lock1" })] };
    expect(fundErrorText(e, credits, duffs, resume)).toBe("Not approved. Your Dash is still waiting: choose Finish again.");
    expect(finishAfter(e, resume)?.txid).toBe("lock1");
    for (const code of ["platform.needs_grant", "platform.lease_revoked", "platform.lease_expired", "platform.grant_invalid"] as const) expect(text(appError(code))).not.toContain(code);
  });

  it("a lock whose approval ended before its apply says it waits for Finish; other reasons keep their words", () => {
    for (const code of ["platform.needs_grant", "platform.lease_revoked", "platform.lease_expired", "platform.cancelled"]) {
      expect(endedBeforeApply(code, "0.5 tDASH")).toBe(
        "0.5 tDASH isn't added yet. Choose Finish: it adds the same Dash, not more.",
      );
      expect(endedBeforeApply(code, null)).toContain("isn't added yet");
    }
    expect(endedBeforeApply("platform.unavailable", "0.5 tDASH")).toBeNull();
  });

  it("takes a review back to the form for a changed balance, never for what only a smaller amount helps", () => {
    for (const code of ["credits.funding_insufficient", "platform.grant_exceeded", "credits.coins_changed"] as const) expect(fundMoved(appError(code))).toBe(true);
    for (const code of ["credits.below_minimum", "credits.too_many_inputs", "credits.coins_locked"] as const) expect(fundMoved(appError(code))).toBe(false);
  });

  it("offers Back for amount-related refusals only", () => {
    for (const code of ["credits.below_minimum", "credits.funding_insufficient", "platform.grant_exceeded", "credits.too_many_inputs"] as const) expect(fundCanChange(appError(code))).toBe(true);
    for (const code of ["credits.fund_pending", "platform.feature_off", "credits.coins_locked"] as const) expect(fundCanChange(appError(code))).toBe(false);
  });
});

describe("the actions of adds that are not applied", () => {
  const row = (state: PendingPlatformFund["state"], consumptionUnknown = false) => fundRowView({ duffs: 5_000, state, consumptionUnknown }, duffs);

  it("a lock that can be finished has Finish", () => {
    for (const state of ["ready", "confirming"] as const) expect(row(state)).toEqual({ kind: "pending", text: "", action: "finish" });
  });

  it("a lock that may already be applied has Check again", () => {
    expect(row("checking", true)).toMatchObject({ kind: "checking", action: "checkAgain" });
  });

  it("a lock below the Platform fee, or one this version can't finish, says why and has no button", () => {
    expect(row("tooSmall")).toEqual({ kind: "stuck", text: "0.00005 tDASH is worth less than the Platform fee, so it can't be added.", action: null });
    expect(row("unsupported")).toEqual({ kind: "stuck", text: "0.00005 tDASH was locked to add to Platform, and this version can't finish it.", action: null });
  });
});

describe("Add from Dash wallet refused by a network flag", () => {
  const n = (v: unknown) => String(v);
  const off = (feature: string) => appError("platform.feature_off", { kind: "feature", feature });

  it("says Platform addresses are turned off for the addresses' own flag, and not active below their protocol version", () => {
    expect(fundErrorText(off("platform_address_sends"), n, n)).toBe("Platform addresses are turned off.");
    expect(fundErrorText(off("platform_addresses"), n, n)).toBe("Platform addresses are not active on this network yet.");
  });
});
describe("the wallet's own finish of an add (finishQuietly)", () => {
  it("applies the lock with no sheet, no prompt and no unseen result", async () => {
    const { flow, calls } = setup();
    expect(await flow.finishQuietly("lock1")).toEqual({ kind: "ran", outcome: APPLIED });
    expect(calls).toEqual(["resume lock1 grant-1"]);
    expect([flow.open, flow.step, flow.unseen, flow.grants.pending, flow.running]).toEqual([false, "form", false, null, false]);
  });

  it("calls nothing where the vault would ask for a credential", async () => {
    const { flow, api } = setup({ encrypted: true });
    expect(await flow.finishQuietly("lock1")).toEqual({ kind: "needsUser" });
    expect([api.resumePlatformFund.mock.calls.length, flow.grants.pending]).toEqual([0, null]);
  });

  it("revokes the grant of a refused call", async () => {
    const { flow, api, vault } = setup();
    api.resumePlatformFund.mockRejectedValueOnce(appError("platform.broadcast_unknown"));
    expect((await flow.finishQuietly("lock1")).kind).toBe("refused");
    expect(vault.calls.revoked).toEqual(["grant-1"]);
  });
});
