// The top-up flow (DP1-10), by parity ID: IOS-069 (the top-up sheet: DASHPAY F8's IOS-131
// presets, confirm, outcome; Android's AND-078 confirm copy; pending top-ups: Finish, "Credits
// arrived").

import { afterEach, describe, expect, it, vi } from "vitest";
import type { IncomingTransfer, PlatformActivity, PlatformAddressBalance, PlatformAddressRow, ShieldedSpendOutcome, TopUpFromPlatformOutcome, TopUpIntent, TopUpOutcome, UnshieldToPlatformOutcome, WithdrawAmount } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { fakeVault } from "../tools/testApi";
import { amountCanChange, FINISH_GRANT, identityShortfall, minTopUp, onTopUpSettled, openMove, outcomeText, PRESETS, resetTopUps, routesToRepair, topUpCredits, topUpDuffs, topUpErrorText, topUpFor, TopUpFlow, unshieldCreditsFor } from "./topup";
import { fromPlatformErrorText } from "./topupSource";
import { outsideShieldedSpend, resetShielded, shieldedEstimate, shieldedFor } from "../shielded/flow";
import { nextMillisecond } from "../shielded/testClock";

it("prefills enough to cover a proved shortfall and the Platform fee, rounded up", () => {
  const costs = { creditsPerDuff: 1_000, topUpFee: "50000000", topUpMinDuffs: 1_000_000 };
  const data = { kind: "credits", needed: "2000000001", available: "4000000" } as const;
  expect(identityShortfall(appError("connect.credits", data))).toBe(1_996_000_001n);
  expect(identityShortfall(appError("platform.insufficient_credits", data))).toBe(1_996_000_001n);
  expect(identityShortfall(appError("platform.insufficient_credits"))).toBeNull();
  expect(identityShortfall(appError("platform.grant_exceeded", data))).toBeNull();
  expect(topUpDuffs(1_996_000_001n, costs)).toBe(2_046_001);
  expect(topUpDuffs(1n, costs)).toBe(1_000_000);
});

const amount = (duffs: number) => `${duffs / 1e8} tDASH`;

function setup(lock = { encrypted: false }) {
  const vault = fakeVault(lock);
  const calls: string[] = [];
  let resolveTopUp: ((o: TopUpOutcome) => void) | null = null;
  const unshieldOutcome: UnshieldToPlatformOutcome = { credits: "9004000000", balance: "115996000000", to: "tdash1recv", state: "done", unresolved: null, pendingReason: null, record: "from-shielded-1" };
  const api = {
    ...vault.api,
    creditsTopUp: vi.fn(
      (_walletId: string, identity: string, duffs: number, grant: string) =>
        new Promise<TopUpOutcome>((resolve) => {
          calls.push(`topUp ${identity} ${duffs} ${grant}`);
          resolveTopUp = resolve;
        }),
    ),
    creditsResumeTopUp: vi.fn(async (_walletId: string, txid: string, grant: string): Promise<TopUpOutcome> => {
      calls.push(`resume ${txid} ${grant}`);
      return { txid, state: { kind: "applied", creditsAdded: "5", balance: "10" } };
    }),
    creditsResolveTopUp: vi.fn(async (_walletId: string, txid: string) => (calls.push(`resolve ${txid}`), null)),
    creditsTopUpFromPlatform: vi.fn(async (_walletId: string, identity: string, amount: WithdrawAmount, feeInput: PlatformAddressRow | null, grant: string): Promise<TopUpFromPlatformOutcome> => {
      calls.push(`fromPlatform ${identity} ${JSON.stringify(amount)} fee ${feeInput?.address}:${feeInput?.credits} ${grant}`);
      return { id: "ti-1", credits: amount.kind === "all" ? "9" : amount.credits, feeCredits: "1000000", state: "done", mayLand: false, balance: "10" };
    }),
    unshieldToPlatformQuote: vi.fn(async () => ({ credits: "9004000000", feeCredits: "500000", totalCredits: "9004500000", expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: "9004500000" }, transitions: 1 })),
    unshieldToPlatform: vi.fn(async (_walletId: string, _credits: string, _to: string | null, grant: string, _confirm: boolean, _progressId?: number, _topUp?: TopUpIntent): Promise<UnshieldToPlatformOutcome> => {
      calls.push(`unshield ${grant}`);
      return unshieldOutcome;
    }),
    platformActivity: vi.fn(async (): Promise<PlatformActivity[] | null> => []),
    incomingTransfers: vi.fn(async (): Promise<IncomingTransfer[]> => []),
    platformAddressesSync: vi.fn(async (): Promise<PlatformAddressBalance> => ({ credits: "9004000000", movableCredits: "9004000000", duffs: 9_004_000, addresses: [{ address: "tdash1recv", credits: "9004000000" }], syncedAt: null, syncing: false, sendsActive: true, sendsOff: null, oldRecipientsRefused: false })),
  };
  const flow = new TopUpFlow(api, WALLET_A);
  return { flow, api, vault, calls, finishTopUp: (o: TopUpOutcome) => resolveTopUp!(o) };
}

const applied: TopUpOutcome = { txid: "aa", state: { kind: "applied", creditsAdded: "4950000000", balance: "189450000000" } };
const pending = { txid: "bb", identity: "A", identityIndex: 0, duffs: 5_000_000, proved: true, consumptionUnknown: false };

const INPUT_0 = { address: "tdash1a", credits: "4999999999" };

afterEach(() => resetTopUps());

describe("the top-up sheet (IOS-069, AND-078)", () => {
  it("D5: the presets and the floor; what a top-up buys", () => {
    expect(minTopUp(undefined)).toBe(1_000_000);
    expect(minTopUp({ topUpMinDuffs: 2_000_000 })).toBe(2_000_000);
    expect(topUpCredits(5_000_000, { creditsPerDuff: 1000, topUpFee: "50000000" })).toBe(4_950_000_000n);
    expect(topUpCredits(10, { creditsPerDuff: 1000, topUpFee: "50000000" })).toBe(0n);
  });

  it("the choice before Other amount outlives Confirm, and a fresh top-up starts from the first preset", () => {
    const { flow } = setup();
    flow.begin("A");
    flow.choose({ kind: "preset", duffs: PRESETS[1] });
    flow.choose({ kind: "other", text: "" });
    flow.choose({ kind: "other", text: "0.5" });
    flow.next(50_000_000);
    flow.back();
    expect(flow.beforeOther).toEqual({ kind: "preset", duffs: PRESETS[1] });
    flow.chooseSource("platform");
    flow.choose({ kind: "max" });
    flow.choose({ kind: "other", text: "" });
    expect(flow.beforeOther).toEqual({ kind: "max" });
    flow.chooseSource("core");
    expect(flow.beforeOther).toEqual({ kind: "preset", duffs: PRESETS[0] });
    flow.close();
    flow.begin("A");
    expect(flow.beforeOther).toEqual({ kind: "preset", duffs: PRESETS[0] });
  });

  it("T1 → T2 → T3 → T4: pays under the quote's platformOp grant; one call at a time (D14)", async () => {
    const { flow, vault, calls, finishTopUp } = setup();
    flow.begin("A");
    expect([flow.open, flow.step]).toEqual([true, "amount"]);
    flow.next(5_000_000);
    expect(flow.step).toBe("confirm");
    const paying = flow.pay({ maxDuffs: 5_002_260, maxCredits: "0" });
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 5_002_260, maxCredits: "0" }, walletId: WALLET_A });
    // A second Confirm while it runs does nothing.
    await flow.pay({ maxDuffs: 5_002_260, maxCredits: "0" });
    expect(calls).toEqual(["topUp A 5000000 grant-1"]);
    // Closed while it runs, reopened to its result, which the page offers meanwhile.
    flow.close();
    expect([flow.open, flow.unseenFor("A")]).toEqual([false, false]);
    finishTopUp(applied);
    await paying;
    expect(flow.unseenFor("A")).toBe(true);
    flow.begin("A");
    expect(flow.unseenFor("A")).toBe(false);
    expect([flow.open, flow.step, flow.outcome]).toEqual([true, "done", applied]);
    flow.close();
    flow.begin("A");
    expect(flow.step).toBe("amount");
  });

  it("T8: a refusal keeps its error; Back when another amount may pass, Repair for an unknown funding", async () => {
    const { flow, api } = setup();
    api.creditsTopUp.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "topup/0-1/funding" }));
    flow.begin("A");
    flow.next(5_000_000);
    await flow.pay({ maxDuffs: 1, maxCredits: "0" });
    expect(flow.step).toBe("refused");
    expect(routesToRepair(flow.error)).toBe(true);
    expect(amountCanChange(flow.error)).toBe(false);
    expect(amountCanChange(appError("credits.funding_insufficient", { kind: "duffs", needed: 2, available: 1 }))).toBe(true);
    flow.back();
    expect([flow.step, flow.error]).toEqual(["amount", null]);
  });

  it("a cancelled passphrase returns to the confirm step and pays nothing", async () => {
    const { flow, calls } = setup({ encrypted: true });
    const settled = vi.fn();
    const stop = onTopUpSettled(settled);
    flow.begin("A");
    flow.next(5_000_000);
    const paying = flow.pay({ maxDuffs: 1, maxCredits: "0" });
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await paying;
    await Promise.resolve();
    expect([flow.step, calls]).toEqual(["confirm", []]);
    // Nothing ran, so nothing is read again.
    expect(settled).not.toHaveBeenCalled();
    stop();
  });

  it("T4–T7: the outcome screens", () => {
    const balance = (c: string) => `${c} cr`;
    expect(outcomeText(applied, balance)).toEqual({ title: "Funds added", text: "+4950000. Your balance is 189450000000 cr." });
    expect(outcomeText({ txid: "a", state: { kind: "proofWaiting" } }, balance).title).toBe("Payment sent");
    expect(outcomeText({ txid: "a", state: { kind: "notApplied", error: "x" } }, balance).title).toBe("The funds were not added yet");
    expect(outcomeText({ txid: "a", state: { kind: "consumptionUnknown", balance: null } }, balance).title).toBe("Check your DashPay balance");
  });

  it("shows the network unit and masks the held amount on a top-up", () => {
    const display = { chain: "test" as const, masked: () => "••••" };
    expect(topUpErrorText(appError("credits.coins_locked"), amount, true, display)).toContain("1,000 or 4,000 tDASH");
    const short = appError("credits.funding_insufficient", { kind: "duffs", needed: 5_002_260, available: 1_000_000, held: 50_000, heldReason: "unavailable" });
    expect(topUpErrorText(short, amount, true, display)).toBe("Not enough Dash: 0.0500226 tDASH needed. Another •••• isn't available yet. Try again later.");
  });

  it("D17: refusal copy by code, DP3-04's gate codes included; discreet hides what is available", () => {
    const insufficient = appError("credits.funding_insufficient", { kind: "duffs", needed: 5_002_260, available: 1_000_000 });
    expect(topUpErrorText(insufficient, amount)).toBe("Not enough Dash: 0.0500226 tDASH needed, 0.01 tDASH available.");
    expect(topUpErrorText(insufficient, amount, true)).toBe("Not enough Dash: 0.0500226 tDASH needed.");
    expect(topUpErrorText(appError("credits.below_minimum", { kind: "limit", duffs: 1_000_000 }), amount)).toBe("The smallest top-up is 0.01 tDASH.");
    expect(topUpErrorText(appError("platform.context_unavailable"), amount)).toBe("Still syncing. Try again shortly.");
    expect(topUpErrorText(appError("platform.trust_mismatch"), amount)).toBe("Couldn't verify with the network. Nothing was paid.");
    expect(topUpErrorText(appError("platform.will_be_sent"), amount)).toBe("The payment is still being sent. Try again in a minute.");
    expect(topUpErrorText(appError("rescan_interrupted"), amount)).toBe("The last check was interrupted. Finish it in Repair ▸ Rescan before sending.");
  });

  it("review r3 R3-m2: a refusal with a detail says what to do (combine the coins first)", () => {
    // The engine's message for 51 coins, as lock_inputs_tests.rs pins it.
    const tooMany = appError(
      "invalid_argument",
      null,
      "invalid argument: this payment would use 51 coins and at most 50 can be used: send Dash to your own wallet first to combine them, then try again",
    );
    expect(topUpErrorText(tooMany, amount)).toBe(
      "This payment would use too many coins at once. Send Dash to your own wallet first to combine them, then try again.",
    );
    expect(topUpErrorText(appError("invalid_argument"), amount)).toBe("It stopped with invalid_argument.");
  });

  it("D14: an unseen result is dropped once a row's call or Repair overtakes it", async () => {
    const { flow, finishTopUp } = setup();
    flow.begin("A");
    flow.next(5_000_000);
    const paying = flow.pay({ maxDuffs: 5_002_260, maxCredits: "0" });
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    flow.close();
    finishTopUp({ txid: "bb", state: { kind: "proofWaiting" } });
    await paying;
    expect(flow.unseenFor("A")).toBe(true);
    await flow.finish(pending);
    expect(flow.unseenFor("A")).toBe(false);
    flow.begin("A");
    expect(flow.step).toBe("amount");
    flow.close();
    // Repair's resolution (`forget`) drops one too; an open sheet keeps what it shows.
    flow.step = "refused";
    flow.forget();
    expect(flow.step).toBe("amount");
    flow.open = true;
    flow.step = "done";
    flow.forget();
    expect(flow.step).toBe("done");
  });

  it("D31: a result is offered only on the page of the identity it belongs to", async () => {
    const { flow, finishTopUp } = setup();
    flow.begin("A");
    flow.next(5_000_000);
    const paying = flow.pay({ maxDuffs: 5_002_260, maxCredits: "0" });
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    flow.close();
    finishTopUp(applied);
    await paying;
    // The main identity changes to B while the sheet is closed: B's page does not offer A's result.
    expect([flow.unseenFor("A"), flow.unseenFor("B")]).toEqual([true, false]);
    // B's Top up starts afresh (and drops A's result, which B's page never offered).
    flow.begin("B");
    expect([flow.identity, flow.step]).toEqual(["B", "amount"]);
    flow.close();
    expect(flow.unseenFor("A")).toBe(false);
  });

  it("D22: every call that ends tells the settle listeners", async () => {
    const { flow, finishTopUp } = setup();
    const settled = vi.fn();
    const stop = onTopUpSettled(settled);
    flow.begin("A");
    flow.next(5_000_000);
    const paying = flow.pay({ maxDuffs: 5_002_260, maxCredits: "0" });
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(settled).not.toHaveBeenCalled();
    finishTopUp(applied);
    await paying;
    await flow.finish(pending);
    await vi.waitFor(() => expect(settled).toHaveBeenCalledTimes(2));
    stop();
    await flow.finish(pending);
    await Promise.resolve();
    expect(settled).toHaveBeenCalledTimes(2);
  });

  it("D14: one flow per wallet, kept while the app runs", () => {
    const { api } = setup();
    expect(topUpFor(api, WALLET_A)).toBe(topUpFor(api, WALLET_A));
    expect(topUpFor(api, WALLET_A)).not.toBe(topUpFor(api, "other"));
  });
});

describe("pending top-ups (IOS-069, D15)", () => {
  it("Finish resumes under a one-duff funding grant; Credits arrived resolves a proved lock only", async () => {
    const { flow, vault, calls } = setup();
    await flow.finish(pending);
    expect(vault.calls.authorize[0].purpose).toEqual({ kind: "platformOp", ...FINISH_GRANT });
    expect(flow.rowResult).toMatchObject({ txid: "bb", error: null, outcome: { state: { kind: "applied" } } });
    await flow.creditsArrived({ ...pending, proved: false });
    await flow.creditsArrived(pending);
    expect(calls).toEqual(["resume bb grant-1", "resolve bb"]);
  });

  it("D15: a call answered consumptionUnknown is remembered until Credits arrived resolves it", async () => {
    const { flow, api } = setup();
    api.creditsResumeTopUp.mockResolvedValueOnce({ txid: "bb", state: { kind: "consumptionUnknown", balance: null } });
    await flow.finish(pending);
    expect(flow.answeredUnknown.has("bb")).toBe(true);
    await flow.creditsArrived(pending);
    expect(flow.answeredUnknown.has("bb")).toBe(false);
  });

  it("one Platform proves unused no longer reads as used", async () => {
    const { flow, api } = setup();
    api.creditsResumeTopUp.mockResolvedValueOnce({ txid: "bb", state: { kind: "consumptionUnknown", balance: null } });
    await flow.finish(pending);
    api.creditsResolveTopUp.mockRejectedValueOnce(appError("platform.unavailable"));
    await flow.creditsArrived(pending);
    expect(flow.answeredUnknown.has("bb")).toBe(true);
    api.creditsResolveTopUp.mockRejectedValueOnce(appError("credits.top_up_pending"));
    await flow.creditsArrived(pending);
    expect(flow.answeredUnknown.has("bb")).toBe(false);
    expect(flow.rowResult).toMatchObject({ txid: "bb", outcome: null });
  });

  it("a row's refusal shows under the row", async () => {
    const { flow, api } = setup();
    api.creditsResolveTopUp.mockRejectedValueOnce(appError("invalid_argument"));
    await flow.creditsArrived(pending);
    expect(flow.rowResult).toMatchObject({ txid: "bb", outcome: null });
    expect(flow.rowRunning).toBeNull();
  });
});

describe("the top-up from Platform (C-routes D-C3, C3-8)", () => {
  it("Pay with is the Dash wallet every time the sheet opens; Max is Platform's alone", () => {
    const { flow } = setup();
    flow.begin("A");
    expect(flow.source).toBe("core");
    flow.chooseSource("platform");
    flow.choose({ kind: "max" });
    flow.chooseSource("core");
    expect(flow.choice).toEqual({ kind: "preset", duffs: 5_000_000 });
    flow.chooseSource("platform");
    flow.close();
    flow.begin("A");
    expect(flow.source).toBe("core");
  });

  it("pays from Platform under the quote's grant, the quoted credits, Max included, with the quote's input 0", async () => {
    const { flow, vault, calls } = setup();
    flow.begin("A");
    flow.chooseSource("platform");
    flow.next(5_000_000);
    await flow.payFromPlatform({ credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "5003000000" }, inputs: [INPUT_0, { address: "tdash1b", credits: "1" }] });
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "5003000000" } });
    expect(calls).toEqual(['fromPlatform A {"kind":"credits","credits":"5000000000"} fee tdash1a:4999999999 grant-1']);
    expect([flow.step, flow.platformOutcome?.state, flow.outcome]).toEqual(["done", "done", null]);
    flow.close();
    flow.begin("A");
    flow.chooseSource("platform");
    flow.next(null);
    // Max: what Confirm showed, never "everything" read again after the click.
    await flow.payFromPlatform({ credits: "39997000000", grant: { maxDuffs: 0, maxCredits: "40000000000" }, inputs: [INPUT_0] });
    expect(calls[1]).toBe('fromPlatform A {"kind":"quotedAll","credits":"39997000000","maxCredits":"40000000000"} fee tdash1a:4999999999 grant-2');
  });

  it("Confirm & pay of the Dash wallet never pays from Platform, nor the reverse", async () => {
    const { flow, calls } = setup();
    flow.begin("A");
    flow.chooseSource("platform");
    flow.next(5_000_000);
    await flow.pay({ maxDuffs: 5_002_260, maxCredits: "0" });
    flow.chooseSource("core");
    await flow.payFromPlatform({ credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "1" }, inputs: [INPUT_0] });
    expect(calls).toEqual([]);
  });

  it("a refusal from Platform is the sheet's refused step, with the grant asked once", async () => {
    const { flow, api } = setup();
    api.creditsTopUpFromPlatform.mockRejectedValueOnce(appError("credits.move_pending", { kind: "artifact", artifact: "ti-1" }));
    flow.begin("A");
    flow.chooseSource("platform");
    flow.next(5_000_000);
    await flow.payFromPlatform({ credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "1" }, inputs: [INPUT_0] });
    expect(flow.step).toBe("refused");
    expect(api.creditsTopUpFromPlatform).toHaveBeenCalledTimes(1);
  });

  it("a top-up whose fee input changed since its quote says so and offers Back to a new quote", async () => {
    const { flow, api } = setup();
    api.creditsTopUpFromPlatform.mockRejectedValueOnce(appError("credits.quote_changed"));
    flow.begin("A");
    flow.chooseSource("platform");
    flow.next(5_000_000);
    await flow.payFromPlatform({ credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "5003000000" }, inputs: [INPUT_0] });
    expect([flow.step, amountCanChange(flow.error)]).toEqual(["refused", true]);
    expect(fromPlatformErrorText(flow.error, (d) => `${d}`)).toBe("What you can pay from Platform changed. Review it again.");
    flow.back();
    expect([flow.step, flow.error]).toEqual(["amount", null]);
  });

  it("a top-up whose fee or coins changed since its review offers Back to a new one", async () => {
    for (const [code, text] of [
      ["credits.coins_changed", "Your Dash wallet changed since this was worked out. Review the amount again."],
      ["platform.grant_exceeded", "The fee went above what you approved."],
    ] as const) {
      const { flow, api } = setup();
      api.creditsTopUp.mockRejectedValueOnce(appError(code));
      flow.begin("A");
      flow.next(5_000_000);
      await flow.pay({ maxDuffs: 5_041_200, maxCredits: "0" });
      expect([flow.step, amountCanChange(flow.error)], code).toEqual(["refused", true]);
      expect(topUpErrorText(flow.error, (d) => `${d}`)).toBe(text);
      flow.back();
      expect([flow.step, flow.error]).toEqual(["amount", null]);
    }
  });
});

describe("the top-up from Shielded (#735)", () => {
  /** Step 1's quote for 0.05. */
  const MOVE = { credits: "5060424880", grant: { maxDuffs: 0, maxCredits: "9004500000" } };

  it("step 1 moves the amount and the engine's reserve for step 2's fee", () => {
    expect(unshieldCreditsFor(5_000_000, { platformTopUpReserve: "60424880" })).toBe(MOVE.credits);
    expect(unshieldCreditsFor(1_000_000, { platformTopUpReserve: "70000000" })).toBe("1070000000");
  });

  it("step 1 unshields to Platform, step 2 tops up from Platform, with separate grants", async () => {
    const { flow, calls, api } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    expect([flow.source, flow.shieldedPhase]).toEqual(["shielded", null]);
    flow.next(5_000_000);
    expect(flow.step).toBe("confirm");
    await flow.payFromShielded(MOVE);
    expect(calls).toEqual(["unshield grant-1"]);
    expect(api.unshieldToPlatform).toHaveBeenCalledWith(WALLET_A, MOVE.credits, null, "grant-1", false, undefined, { identity: "A", credits: "5000000000" });
    expect(api.platformAddressesSync).toHaveBeenCalled();
    expect([flow.shieldedPhase, flow.step]).toEqual(["platformTopUp", "confirm"]);
    await flow.payFromPlatform({ credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "5003000000" }, inputs: [INPUT_0] });
    expect(calls[1]).toMatch(/^fromPlatform A/);
    expect([flow.step, flow.shieldedPhase, flow.platformOutcome?.state]).toEqual(["done", null, "done"]);
  });

  it("the sheet can close between steps and reopen at step 2", async () => {
    const { flow } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect(flow.shieldedPhase).toBe("platformTopUp");
    flow.close();
    expect(flow.open).toBe(false);
    expect(flow.shieldedPhase).toBe("platformTopUp");
    expect(flow.unseenFor("A")).toBe(true);
    flow.begin("A");
    expect([flow.open, flow.shieldedPhase, flow.step]).toEqual([true, "platformTopUp", "confirm"]);
  });

  it("Back from step 2 goes to the amount step and clears the shielded state", async () => {
    const { flow } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect(flow.shieldedPhase).toBe("platformTopUp");
    flow.back();
    expect([flow.step, flow.shieldedPhase, flow.unshieldOutcome]).toEqual(["amount", null, null]);
  });

  it("another try after step 2 failed pays from Platform, never from Shielded again", async () => {
    const { flow, calls, api } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    api.creditsTopUpFromPlatform.mockRejectedValueOnce(appError("credits.quote_changed"));
    const top = { credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "5060424880" }, inputs: [INPUT_0] };
    await flow.payFromPlatform(top);
    expect([flow.step, flow.shieldedPhase]).toEqual(["refused", "platformTopUp"]);
    // Closed on the refusal, the sheet reopens at step 2's review.
    flow.close();
    flow.begin("A");
    expect([flow.step, flow.shieldedPhase, flow.error]).toEqual(["confirm", "platformTopUp", null]);
    flow.back();
    expect([flow.step, flow.source, flow.choice]).toEqual(["amount", "platform", { kind: "preset", duffs: 5_000_000 }]);
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    await flow.payFromPlatform(top);
    expect(flow.step).toBe("done");
    expect(calls.filter((c) => c.startsWith("unshield"))).toHaveLength(1);
  });

  it("a cancelled passphrase on the unshield stays at step 1 confirm", async () => {
    const { flow, calls } = setup({ encrypted: true });
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    const paying = flow.payFromShielded(MOVE);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await paying;
    expect([flow.step, flow.shieldedPhase, calls.length]).toEqual(["confirm", "unshield", 0]);
  });

  it("an unshield refusal shows the refused step", async () => {
    const { flow, api } = setup();
    api.unshieldToPlatform.mockRejectedValueOnce(appError("shielded.insufficient_funds", { kind: "credits", needed: "10000", available: "1000" }));
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect(flow.step).toBe("refused");
  });

  it("Confirm & pay from Shielded does nothing when source is not shielded", async () => {
    const { flow, calls } = setup();
    flow.begin("A");
    flow.chooseSource("core");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect(calls).toEqual([]);
  });

  it("chooseSource clears the shielded state", () => {
    const { flow } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.shieldedPhase = "platformTopUp";
    flow.chooseSource("core");
    expect([flow.shieldedPhase, flow.unshieldOutcome]).toEqual([null, null]);
  });
});

describe("a top-up from Shielded goes on with the move it already made (#2701)", () => {
  const AT = 1_790_000_000;
  const row = (more: Partial<PlatformActivity>): PlatformActivity => ({ id: "from-shielded-1", kind: "fromShielded", state: "done", credits: "5060424880", address: "tdash1recv", to: null, expectedDuffs: null, feeCredits: null, at: AT, mayLand: false, estimated: false, topUp: { identity: "A", credits: "5000000000" }, ...more });
  const topUpRow = (more: Partial<PlatformActivity> = {}): PlatformActivity => ({ ...row({ id: "ti-1", kind: "toIdentity", to: "A", address: null, at: AT + 60, ...more }), topUp: undefined });
  const MOVE = { credits: "5060424880", grant: { maxDuffs: 0, maxCredits: "9004500000" } };
  const TOP = { credits: "5000000000", grant: { maxDuffs: 0, maxCredits: "5060424880" }, inputs: [INPUT_0] };
  const HELD: PlatformAddressBalance = { credits: "5060424880", movableCredits: "0", duffs: 5_060_424, addresses: [], syncedAt: null, syncing: false, sendsActive: true, sendsOff: null, oldRecipientsRefused: false };
  const unshields = (calls: string[]) => calls.filter((c) => c.startsWith("unshield")).length;

  it("finds the identity's own move that no later top-up from Platform followed, a pending one first", () => {
    const open = { id: "from-shielded-1", state: "done", duffs: 5_000_000, credits: "5060424880", followed: false };
    expect(openMove([row({})], "A")).toEqual(open);
    expect(openMove([row({ state: "pending" })], "A")).toEqual({ ...open, state: "pending" });
    expect(openMove([row({ id: "newer" }), row({ state: "pending", at: AT - 60 })], "A")).toEqual({ ...open, state: "pending" });
    // Another identity's, a plain move, one that failed, and nothing read.
    expect(openMove([row({})], "B")).toBeNull();
    expect(openMove([row({ topUp: undefined }), row({ state: "failed" })], "A")).toBeNull();
    expect(openMove([], "A")).toBeNull();
    // The top-up went through, or may yet: the move served it, one never settled included. One that never can,
    // or one before it, did not.
    for (const state of ["done", "pending"] as const) for (const move of ["done", "pending"] as const) expect(openMove([topUpRow({ state }), row({ state: move })], "A")).toBeNull();
    expect(openMove([topUpRow({ state: "failed", mayLand: true }), row({})], "A")).toBeNull();
    expect(openMove([topUpRow({ state: "failed" }), row({})], "A")).toEqual(open);
    expect(openMove([topUpRow({ at: AT }), row({})], "A")).toBeNull();
    expect(openMove([row({}), topUpRow({ at: AT - 60 })], "A")).toEqual(open);
    expect(openMove([topUpRow({ to: "B" }), row({})], "A")).toEqual(open);
  });

  it("a sheet opens on it while it is on its way, and once it arrived for as long as Platform holds it", () => {
    const step = (rows: PlatformActivity[], platform: PlatformAddressBalance | null | undefined) => {
      const { flow } = setup();
      flow.begin("A");
      flow.resume(rows, platform);
      return flow.step;
    };
    expect(step([row({})], HELD)).toBe("confirm");
    for (const platform of [{ ...HELD, credits: "5060424879" }, null, undefined]) {
      expect(step([row({})], platform)).toBe("amount");
      expect(step([row({ state: "pending" })], platform)).toBe("confirm");
    }
  });

  it.each(["pending", "done"] as const)("a smaller top-up from Platform after a move (%s) leaves it open: the sheet waits, Shielded goes on with it", async (state) => {
    const { flow, api, calls } = setup();
    const rows = [topUpRow({ credits: "4999999999" }), row({ state })];
    api.platformActivity.mockResolvedValue(rows);
    flow.begin("A");
    flow.resume(rows, HELD);
    expect([flow.step, flow.openMove(rows)?.state]).toEqual(["amount", state]);
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.shieldedPhase, unshields(calls)]).toEqual(["platformTopUp", 0]);
  });

  it("an arrived move the balance does not show yet is gone on with", async () => {
    const { flow, api, calls } = setup();
    api.platformActivity.mockResolvedValue([row({})]);
    api.incomingTransfers.mockResolvedValue([{ id: "from-shielded-1", from: "shielded", to: "platform", credits: "5060424880", duffs: 5_060_424, since: AT }]);
    // A later pass, not in the balance this one answers, shows the move meanwhile: it is listed no more.
    api.platformAddressesSync.mockImplementationOnce(async () => (api.incomingTransfers.mockResolvedValue([]), { ...HELD, credits: "0" }));
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.shieldedPhase, unshields(calls)]).toEqual(["platformTopUp", 0]);
  });

  it("a top-up that failed for good leaves its move open again", async () => {
    const { flow, api } = setup();
    api.creditsTopUpFromPlatform.mockResolvedValueOnce({ id: "ti-1", credits: "5000000000", feeCredits: null, state: "pending", mayLand: true, balance: null });
    flow.begin("A");
    flow.resume([row({})], HELD);
    await flow.payFromPlatform(TOP);
    expect(flow.openMove([row({})])).toBeNull();
    expect(flow.openMove([topUpRow({ state: "failed" }), row({})])?.id).toBe("from-shielded-1");
  });

  it("a move read after the user started choosing takes nothing over until the sheet opens anew", () => {
    const { flow } = setup();
    const rows = [row({})];
    for (const start of [() => flow.choose({ kind: "other", text: "0.3" }), () => flow.chooseSource("platform")]) {
      flow.begin("A");
      start();
      flow.resume(rows, HELD);
      expect(flow.step).toBe("amount");
      flow.close();
    }
    flow.begin("A");
    flow.resume(rows, HELD);
    expect([flow.step, flow.shieldedPhase]).toEqual(["confirm", "platformTopUp"]);
  });

  it("after a restart opens at the second step, and never moves again", async () => {
    const { flow, calls } = setup();
    flow.begin("A");
    flow.resume([row({})], HELD);
    expect([flow.step, flow.source, flow.shieldedPhase, flow.duffs, flow.move]).toEqual(["confirm", "shielded", "platformTopUp", 5_000_000, "from-shielded-1"]);
    await flow.payFromPlatform(TOP);
    expect([flow.step, unshields(calls)]).toEqual(["done", 0]);
  });

  it.each(["pending", "done"] as const)("a move Activity only shows (%s) as Confirm is pressed is gone on with, before a grant is asked for", async (state) => {
    const { flow, api, vault, calls } = setup();
    api.platformActivity.mockResolvedValue([row({ state })]);
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(10_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.step, flow.shieldedPhase, flow.duffs, flow.running]).toEqual(["confirm", "platformTopUp", 5_000_000, false]);
    expect([unshields(calls), vault.calls.authorize.length]).toEqual([0, 0]);
  });

  it("Back while the move is on its way never makes another", async () => {
    const { flow, api, calls } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    api.platformActivity.mockResolvedValue([row({ state: "pending" })]);
    flow.back();
    // The sheet stays at the amount the user went back to.
    flow.resume([row({ state: "pending" })], HELD);
    expect([flow.step, flow.source]).toEqual(["amount", "platform"]);
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.step, flow.shieldedPhase, unshields(calls)]).toEqual(["confirm", "platformTopUp", 1]);
  });

  it("a move that arrives after Back is gone on with: once the sheet is opened again, or when Shielded is chosen", async () => {
    for (const reopened of [true, false]) {
      const { flow, api, calls } = setup();
      api.unshieldToPlatform.mockImplementationOnce(async () => (calls.push("unshield"), { credits: MOVE.credits, balance: "0", to: "tdash1recv", state: "pending", unresolved: null, pendingReason: null, record: "from-shielded-1" }));
      flow.begin("A");
      flow.chooseSource("shielded");
      flow.next(5_000_000);
      await flow.payFromShielded(MOVE);
      expect(flow.moveState).toBe("pending");
      flow.back();
      api.platformActivity.mockResolvedValue([row({})]);
      if (reopened) {
        flow.close();
        flow.begin("A");
        flow.resume([row({})], HELD);
      } else {
        flow.resume([row({})], HELD);
        expect(flow.step).toBe("amount");
        flow.chooseSource("shielded");
        flow.next(10_000_000);
        await flow.payFromShielded(MOVE);
      }
      expect([flow.step, flow.shieldedPhase, flow.duffs, unshields(calls)]).toEqual(["confirm", "platformTopUp", 5_000_000, 1]);
    }
  });

  it("a move the call said arrived pays on, whatever its row still says", async () => {
    const { flow } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    for (const state of ["pending", "failed"] as const) flow.moveRead(state);
    expect([flow.moveState, flow.shieldedPhase, flow.step]).toEqual(["done", "platformTopUp", "confirm"]);
  });

  it("a move on its way pays on once its row says it arrived", () => {
    const { flow } = setup();
    flow.begin("A");
    flow.resume([row({ state: "pending" })], HELD);
    flow.moveRead("pending");
    expect(flow.moveState).toBe("pending");
    flow.moveRead("done");
    expect([flow.moveState, flow.step, flow.shieldedPhase]).toEqual(["done", "confirm", "platformTopUp"]);
  });

  it("a move Platform no longer holds is not gone on with", async () => {
    const { flow, api, calls } = setup();
    api.platformActivity.mockResolvedValue([row({})]);
    api.platformAddressesSync.mockResolvedValueOnce({ ...(await api.platformAddressesSync()), credits: "5060424879" });
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(10_000_000);
    await flow.payFromShielded(MOVE);
    expect([unshields(calls), flow.duffs]).toEqual([1, 10_000_000]);
  });

  it("moves nothing while the Platform balance cannot be read beside an arrived move", async () => {
    const { flow, api, calls } = setup();
    api.platformActivity.mockResolvedValue([row({})]);
    api.platformAddressesSync.mockRejectedValueOnce(appError("platform.unavailable"));
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.step, unshields(calls)]).toEqual(["refused", 0]);
  });

  it.each(["read", "refused"] as const)("closed while Activity is read (%s), it asks for nothing and moves nothing", async (how) => {
    const { flow, api, vault, calls } = setup();
    let answer!: () => void;
    api.platformActivity.mockImplementationOnce(() => new Promise((resolve, reject) => (answer = () => (how === "read" ? resolve([]) : reject(appError("platform.unavailable"))))));
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    const going = flow.payFromShielded(MOVE);
    expect([flow.checking, flow.running]).toEqual([true, true]);
    flow.close();
    expect([flow.checking, flow.running, flow.unseenFor("A")]).toEqual([false, false, false]);
    // Opened for another identity meanwhile: the attempt's late answer changes nothing there.
    flow.begin("B");
    flow.next(10_000_000);
    answer();
    await going;
    expect([unshields(calls), vault.calls.authorize.length]).toEqual([0, 0]);
    expect([flow.identity, flow.step, flow.source, flow.shieldedPhase, flow.error, flow.running]).toEqual(["B", "confirm", "core", null, null, false]);
  });

  it("cancelled from elsewhere while Activity is read, it asks for nothing and stays at the review", async () => {
    const { flow, vault, calls } = setup();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    const going = flow.payFromShielded(MOVE);
    flow.grants.cancel();
    await going;
    expect([unshields(calls), vault.calls.authorize.length, flow.step, flow.running]).toEqual([0, 0, "confirm", false]);
  });

  it("a pending move no row was kept for is not waited for", async () => {
    const { flow, api } = setup();
    api.unshieldToPlatform.mockResolvedValueOnce({ credits: MOVE.credits, balance: "0", to: "tdash1recv", state: "pending", unresolved: null, pendingReason: null, record: null });
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.shieldedPhase, flow.moveState]).toEqual(["platformTopUp", null]);
  });

  it.each(["the second step", "Back and Platform"])("a move used by %s is not offered again before Activity says so", async (how) => {
    const { flow } = setup();
    const rows = [row({ state: "pending" })];
    flow.begin("A");
    flow.resume(rows, HELD);
    if (how === "Back and Platform") {
      flow.back();
      flow.next(5_000_000);
    }
    await flow.payFromPlatform(TOP);
    expect(flow.step).toBe("done");
    flow.close();
    flow.begin("A");
    flow.resume([row({})], HELD);
    expect(flow.step).toBe("amount");
  });

  it("a move after a top-up made here is open while Activity does not list that top-up", async () => {
    const { flow } = setup();
    flow.begin("A");
    flow.chooseSource("platform");
    flow.next(5_000_000);
    await flow.payFromPlatform(TOP);
    flow.close();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect(flow.openMove([row({ state: "pending" })])?.id).toBe("from-shielded-1");
  });

  it("an arrived move the user went Back from does not take the sheet over when it opens anew", () => {
    const { flow } = setup();
    flow.begin("A");
    flow.resume([row({})], HELD);
    flow.back();
    flow.close();
    flow.begin("A");
    flow.resume([row({})], HELD);
    expect(flow.step).toBe("amount");
  });

  it("Back from a move gone on with stays at the amount, showing the move's", () => {
    const { flow } = setup();
    const rows = [row({ state: "pending", topUp: { identity: "A", credits: "10000000000" } })];
    flow.begin("A");
    flow.resume(rows, HELD);
    flow.back();
    flow.resume(rows, HELD);
    expect([flow.step, flow.choice]).toEqual(["amount", { kind: "preset", duffs: 10_000_000 }]);
  });

  it("once the move arrived, Shielded chosen after Back moves anew", async () => {
    const { flow, api, calls } = setup();
    api.platformActivity.mockResolvedValue([row({})]);
    flow.begin("A");
    flow.resume([row({})], HELD);
    flow.back();
    flow.chooseSource("shielded");
    flow.next(10_000_000);
    await flow.payFromShielded(MOVE);
    expect(unshields(calls)).toBe(1);
  });

  it("moves nothing while Activity cannot be read", async () => {
    const { flow, api, calls } = setup();
    api.platformActivity.mockRejectedValueOnce(appError("platform.unavailable"));
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect([flow.step, unshields(calls)]).toEqual(["refused", 0]);
  });

  it("a move that can never land says so, and the next try starts from Shielded", async () => {
    const { flow, calls } = setup();
    flow.begin("A");
    flow.resume([row({ state: "pending" })], HELD);
    flow.moveRead("failed");
    expect([flow.step, flow.shieldedPhase, flow.move]).toEqual(["refused", "unshield", null]);
    flow.close();
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(5_000_000);
    await flow.payFromShielded(MOVE);
    expect(unshields(calls)).toBe(1);
  });

  it("the sheet goes on only from the amount step, never over a choice under way", () => {
    const { flow } = setup();
    const rows = [row({})];
    flow.resume(rows, HELD);
    expect(flow.step).toBe("amount");
    flow.begin("A");
    flow.next(5_000_000);
    flow.resume(rows, HELD);
    expect([flow.step, flow.source, flow.shieldedPhase]).toEqual(["confirm", "core", null]);
  });
});

describe("the Shielded estimate beside a top-up from Shielded", () => {
  afterEach(() => resetShielded());

  /** A sheet move of `kind` from a baseline of 1.0 (the engine's figure) whose call waits until `answer`. */
  function heldSheetMove(api: ReturnType<typeof setup>["api"], kind: "send" | "add", baselineReadAt?: number) {
    let answer!: () => void;
    const answered = new Promise<void>((resolve) => (answer = resolve));
    const sheetApi = {
      ...api,
      shieldedSend: vi.fn(async (): Promise<ShieldedSpendOutcome> => (await answered, { credits: "20000000000", balance: "0", to: "tdash1to", state: "done", unresolved: null, pendingReason: null })),
      shieldFromCore: vi.fn(async () => (await answered, { txid: "lock", state: { kind: "applied" as const, balance: "0" } })),
    };
    const sheet = shieldedFor(sheetApi as never, WALLET_A);
    sheet.begin(kind);
    if (kind === "send") sheet.next({ kind: "send", credits: "20000000000", to: "tdash1to", memo: null });
    else sheet.next({ kind: "add", duffs: 50_000_000 });
    const delta = kind === "send" ? -20_000_000 : 50_000_000;
    const going = sheet.run({ maxDuffs: kind === "add" ? 50_100_000 : 0, maxCredits: kind === "send" ? "20000000000" : "0" }, false, undefined, { deltaDuffs: delta, amountCredits: String(Math.abs(delta) * 1000), baselineDuffs: 100_000_000, baselineReadAt });
    const call = kind === "send" ? sheetApi.shieldedSend : sheetApi.shieldFromCore;
    return { call, finish: async () => (answer(), await going) };
  }

  async function topUp(api: ReturnType<typeof setup>["api"], flow: TopUpFlow) {
    api.unshieldToPlatform.mockResolvedValueOnce({ credits: "30004000000", balance: "0", to: "tdash1recv", state: "done", unresolved: null, pendingReason: null, record: null });
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(30_000_000);
    await flow.payFromShielded({ credits: "30060424880", grant: { maxDuffs: 0, maxCredits: "30064924880" } });
    expect(api.unshieldToPlatform).toHaveBeenCalledTimes(1);
  }

  for (const kind of ["send", "add"] as const) {
    it(`a sheet ${kind} that confirms after a top-up from Shielded began does not rebuild the estimate`, async () => {
      // 1.0 Shielded; a sheet ${kind} is running (hidden) when a 0.3 top-up from Shielded starts.
      const { flow, api } = setup();
      const sheet = heldSheetMove(api, kind);
      await vi.waitFor(() => expect(sheet.call).toHaveBeenCalledTimes(1));
      await topUp(api, flow);
      await sheet.finish();
      // Stacked on its 1.0 baseline it would read 0.8 (or 1.5) with the top-up's 0.3 already gone.
      expect(shieldedEstimate(WALLET_A)).toBeNull();
    });
  }

  it("a sheet move that starts while a top-up from Shielded runs drops instead of stacking; one after it stacks", async () => {
    const { flow, api } = setup();
    let answer!: () => void;
    const answered = new Promise<void>((resolve) => (answer = resolve));
    api.unshieldToPlatform.mockImplementationOnce(async () => (await answered, { credits: "30004000000", balance: "0", to: "tdash1recv", state: "done", unresolved: null, pendingReason: null, record: null }));
    flow.begin("A");
    flow.chooseSource("shielded");
    flow.next(30_000_000);
    const paying = flow.payFromShielded({ credits: "30060424880", grant: { maxDuffs: 0, maxCredits: "30064924880" } });
    await vi.waitFor(() => expect(api.unshieldToPlatform).toHaveBeenCalledTimes(1));
    const during = heldSheetMove(api, "send");
    await vi.waitFor(() => expect(during.call).toHaveBeenCalledTimes(1));
    answer();
    await paying;
    await during.finish();
    expect(shieldedEstimate(WALLET_A)).toBeNull();
    // A status read taken after the top-up ended counts its spend: a move on it stacks.
    await nextMillisecond();
    const after = heldSheetMove(api, "send", Date.now());
    await after.finish();
    expect(shieldedEstimate(WALLET_A)?.duffs).toBe(80_000_000);
  });

  it("a sheet move on a status read before a top-up from Shielded ended drops instead of stacking", async () => {
    const { flow, api } = setup();
    const readAt = Date.now();
    await nextMillisecond();
    await topUp(api, flow);
    // Go pressed on the cached status from before the top-up: its 1.0 still counts the 0.3 spent.
    await heldSheetMove(api, "send", readAt).finish();
    expect(shieldedEstimate(WALLET_A)).toBeNull();
  });

  it("a sheet move on a status read after a top-up from Shielded ended stacks", async () => {
    const { flow, api } = setup();
    await topUp(api, flow);
    await nextMillisecond();
    await heldSheetMove(api, "send", Date.now()).finish();
    expect(shieldedEstimate(WALLET_A)?.duffs).toBe(80_000_000);
  });

  it("an outside spend that throws at once still ends: a later sheet move stacks", async () => {
    const { api } = setup();
    await expect((async () => outsideShieldedSpend(WALLET_A, () => {
      throw new Error("refused before any call");
    }))()).rejects.toThrow("refused before any call");
    await nextMillisecond();
    await heldSheetMove(api, "send", Date.now()).finish();
    expect(shieldedEstimate(WALLET_A)?.duffs).toBe(80_000_000);
  });

  for (const state of ["done", "pending"] as const) {
    it(`drops the estimate once a top-up from Shielded runs, ending ${state}`, async () => {
      const { flow, api } = setup();
      // 1.0 in Shielded, then 0.5 added and confirmed: the estimate reads 1.5 until a pass ends.
      const sheetApi = { ...api, shieldedSend: vi.fn(async (): Promise<ShieldedSpendOutcome> => ({ credits: "50000000000", balance: "0", to: "tdash1to", state: "done", unresolved: null, pendingReason: null })) };
      const sheet = shieldedFor(sheetApi as never, WALLET_A);
      sheet.begin("send");
      sheet.next({ kind: "send", credits: "50000000000", to: "tdash1to", memo: null });
      await sheet.run({ maxDuffs: 0, maxCredits: "50000000000" }, false, undefined, { deltaDuffs: 50_000_000, amountCredits: "50000000000", baselineDuffs: 100_000_000 });
      expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
      // A 0.3 top-up from Shielded is in no estimate: Home must not keep showing 1.5.
      api.unshieldToPlatform.mockResolvedValueOnce({ credits: "30004000000", balance: "70000000000", to: "tdash1recv", state, unresolved: null, pendingReason: null, record: null });
      flow.begin("A");
      flow.chooseSource("shielded");
      flow.next(30_000_000);
      await flow.payFromShielded({ credits: "30060424880", grant: { maxDuffs: 0, maxCredits: "30064924880" } });
      expect(api.unshieldToPlatform).toHaveBeenCalledTimes(1);
      expect(shieldedEstimate(WALLET_A)).toBeNull();
    });
  }
});
