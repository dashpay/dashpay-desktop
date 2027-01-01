// "Move to Dash wallet": everything moves (`all`) under the quote's platformOp grant; the sheet
// can close while the call runs and reopens to its result; refusals say what to do.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { MoveToCoreOutcome, PlatformActivity, WithdrawAmount } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { fakeVault } from "../tools/testApi";
import { exitLinkOf, exitUnresolved, hasPendingMove, hasUnansweredOp, heldExitOp, heldExitOps, sendHolds, invalidArgumentText, moveBlock, moveCanRetry, moveErrorText, moveExit, moveFor, moveOutcomeCopy, MOVE_COPY, onMoveSettled, PlatformMoveFlow, resetPlatformMoves } from "./move";

const TO = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const OUTCOME: MoveToCoreOutcome = { id: "pm-1", credits: "40000000000", expectedDuffs: 39_998_000, to: TO, state: "done", feeCredits: "2000000" };
const GRANT = { maxDuffs: 0, maxCredits: "40000000000" };
const QUOTE = { grant: GRANT, to: TO, exitOf: null, credits: "40000000000", feeCredits: "2000000", withdrawalCredits: "39998000000" };
const EXIT = { ...QUOTE, exitOf: "move-7-0" };
const credits = (c: string) => `${Number(BigInt(c) / 1000n) / 1e8} tDASH`;

function setup(lock = { encrypted: false }) {
  const vault = fakeVault(lock);
  const calls: string[] = [];
  let answer: ((o: MoveToCoreOutcome) => void) | null = null;
  const api = {
    ...vault.api,
    platformMoveToCore: vi.fn(
      (_walletId: string, amount: WithdrawAmount, to: string, exitOf: string | null, grant: string) =>
        new Promise<MoveToCoreOutcome>((resolve) => {
          calls.push(`move ${amount.kind === "credits" ? amount.credits : amount.kind} ${to}${exitOf === null ? "" : ` exit of ${exitOf}`} ${grant}`);
          answer = resolve;
        }),
    ),
  };
  const flow = new PlatformMoveFlow(api, WALLET_A);
  return { flow, api, vault, calls, answer: (o: MoveToCoreOutcome) => answer!(o) };
}

afterEach(() => resetPlatformMoves());

describe("a pre-check refusal of a held top-up's exit", () => {
  it("keeps the exit it refused, and the next move replaces it", async () => {
    const { flow, api } = setup();
    api.platformMoveToCore.mockImplementationOnce(() => Promise.reject(appError("credits.preflight_refused")));
    flow.begin();
    await flow.move(EXIT);
    expect([flow.step, flow.exitOf]).toEqual(["refused", "move-7-0"]);
    expect(moveErrorText(flow.error, credits, [], flow.exitOf)).toContain("Your earlier top-up may still go through");
    flow.back();
    api.platformMoveToCore.mockImplementationOnce(() => Promise.reject(appError("credits.preflight_refused")));
    await flow.move(QUOTE);
    expect([flow.step, flow.exitOf]).toEqual(["refused", null]);
    expect(moveErrorText(flow.error, credits, [], flow.exitOf)).toContain("so nothing was sent");
  });
});

describe("Move to Dash wallet", () => {
  it("an approval that ran out as the move started says so, and the next one asks again and uses a new one", async () => {
    const { flow, api, vault, answer } = setup({ encrypted: true });
    vault.api.paymentAuthentication.mockResolvedValueOnce(false);
    api.platformMoveToCore.mockImplementationOnce(() => Promise.reject(appError("platform.grant_invalid")));
    flow.begin();
    await flow.move(QUOTE);
    expect(flow.step).toBe("refused");
    expect(moveErrorText(flow.error, credits)).toBe("The authorization expired. Try again.");
    expect([vault.calls.revoked, flow.grants.pending]).toEqual([["grant-1"], null]);
    flow.close();
    flow.begin();
    const going = flow.move(QUOTE);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    expect(api.platformMoveToCore).toHaveBeenCalledTimes(1);
    await flow.grants.submit("pw");
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(api.platformMoveToCore.mock.calls.map((c) => c[4])).toEqual(["grant-1", "grant-2"]);
    answer(OUTCOME);
    await going;
    expect(flow.step).toBe("done");
  });

  it("moves everything under the quote's platformOp grant, and keeps the result while the sheet is closed", async () => {
    const { flow, api, vault, calls, answer } = setup();
    const settled = vi.fn();
    const stop = onMoveSettled(settled);
    flow.begin();
    expect([flow.open, flow.step]).toEqual([true, "confirm"]);
    const going = flow.move(QUOTE);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "40000000000" }, walletId: WALLET_A });
    // The user's own: it goes with the sync off too.
    expect(api.platformMoveToCore.mock.calls[0].at(-1)).toBe("own");
    // One call at a time.
    await flow.move(QUOTE);
    // Everything as the quote showed it: another figure by the signature is the engine's refusal.
    expect(calls).toEqual([`move quotedAll ${TO} grant-1`]);
    expect(api.platformMoveToCore.mock.calls[0][1]).toEqual({ kind: "quotedAll", credits: QUOTE.withdrawalCredits, maxCredits: GRANT.maxCredits });
    flow.close();
    expect(flow.unseen).toBe(false);
    answer(OUTCOME);
    await going;
    await Promise.resolve();
    expect(settled).toHaveBeenCalledTimes(1);
    expect(flow.unseen).toBe(true);
    flow.begin();
    expect([flow.step, flow.outcome]).toEqual(["done", OUTCOME]);
    flow.close();
    flow.begin();
    expect([flow.step, flow.outcome]).toEqual(["confirm", null]);
    stop();
  });

  it("closes on a pending result and keeps the hold until Activity shows the move settled", async () => {
    const { flow, answer } = setup();
    const row = (state: PlatformActivity["state"]): PlatformActivity => ({ id: OUTCOME.id, kind: "moveToCore", state, credits: OUTCOME.credits, address: null, to: TO, expectedDuffs: OUTCOME.expectedDuffs, feeCredits: null, at: 1, mayLand: state === "pending", estimated: false });
    flow.begin();
    const going = flow.move(QUOTE);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    answer({ ...OUTCOME, state: "pending" });
    await going;
    expect(flow.open).toBe(false);
    expect([flow.step, flow.outcome?.state, flow.pending, flow.unseen]).toEqual(["done", "pending", true, false]);
    // Activity still has it pending, or does not list it yet: it stays.
    flow.settle([row("pending")]);
    flow.settle([]);
    flow.settle(null);
    expect(flow.pending).toBe(true);
    flow.settle([row("done")]);
    expect([flow.step, flow.outcome, flow.pending]).toEqual(["confirm", null, false]);
  });

  it("reads a pending move off Activity's rows", () => {
    const base = { id: "pm-1", credits: "1", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 1, mayLand: false, estimated: false } as const;
    expect(hasPendingMove([{ ...base, kind: "moveToCore", state: "pending" }])).toBe(true);
    expect(hasPendingMove([{ ...base, kind: "moveToCore", state: "done" }, { ...base, kind: "incoming", state: "pending" }])).toBe(false);
    // A send shares the hold: a pending one holds a move too.
    expect(hasPendingMove([{ ...base, kind: "send", state: "pending" }])).toBe(true);
    expect(hasPendingMove(null)).toBe(false);
  });

  it("names the held item whose exit Move offers: the newest move, send, contact payment or top-up that may still land, never a cancel or a pending one", () => {
    const base = { credits: "1", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 1, estimated: false } as const;
    const older = { ...base, id: "pm-1", kind: "moveToCore", state: "failed", mayLand: true } as const;
    const newer = { ...base, id: "pm-2", kind: "toIdentity", state: "failed", mayLand: true } as const;
    expect(heldExitOp([newer, older])?.id).toBe("pm-2");
    // A hold of two records is one exit, counted.
    expect(heldExitOps([newer, older, { ...base, id: "ps-1", kind: "send", state: "failed", mayLand: true }]).map((a) => a.id)).toEqual(["pm-2", "pm-1", "ps-1"]);
    expect(heldExitOp([{ ...base, id: "ps-1", kind: "send", state: "failed", mayLand: true }])?.id).toBe("ps-1");
    // A cancel is settled by its move or payment's document: no exit of its own.
    expect(heldExitOp([{ ...base, id: "pc-1", kind: "send", state: "failed", mayLand: true, cancels: "pm-1" }])).toBeNull();
    expect(heldExitOp([{ ...older, state: "done", mayLand: false }, { ...base, id: "pm-3", kind: "contactPayment", state: "failed", mayLand: true }])?.id).toBe("pm-3");
    // A pending one is no exit: Platform has not answered it yet.
    expect(heldExitOp([{ ...base, id: "pm-4", kind: "contactPayment", state: "pending", mayLand: false }])).toBeNull();
    // Once it settles there is none, and the screen falls back to the balance's line.
    expect(heldExitOp([{ ...older, state: "failed", mayLand: false }])).toBeNull();
    expect(heldExitOp(undefined)).toBeNull();
  });

  it("ignores an add from the Dash wallet: it holds neither a move nor a send", () => {
    const base = { id: "fund-1", credits: "1", address: "tdash1a", to: null, expectedDuffs: null, feeCredits: null, at: 1, mayLand: false, estimated: true } as const;
    expect(hasPendingMove([{ ...base, kind: "fromCore", state: "pending" }])).toBe(false);
    expect(hasPendingMove([{ ...base, kind: "fromCore", state: "pending", mayLand: true }])).toBe(false);
    expect(hasUnansweredOp([{ ...base, kind: "fromCore", state: "pending" }])).toBe(false);
    expect(sendHolds([{ ...base, kind: "fromCore", state: "pending" }])).toBe(false);
  });

  it("counts a failed move or send that may still land as holding, and one that never will as not", () => {
    const base = { id: "ps-1", credits: "1", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 1, estimated: false } as const;
    expect(hasPendingMove([{ ...base, kind: "send", state: "failed", mayLand: true }])).toBe(true);
    expect(hasPendingMove([{ ...base, kind: "moveToCore", state: "failed", mayLand: true }])).toBe(true);
    expect(hasPendingMove([{ ...base, kind: "send", state: "failed", mayLand: false }])).toBe(false);
    expect(hasPendingMove([{ ...base, kind: "send", state: "replaced", mayLand: false }])).toBe(false);
    expect(hasPendingMove([{ ...base, kind: "incoming", state: "failed", mayLand: true }])).toBe(false);
    // Only a `pending` one is unanswered: a failed one that may land can still be retried.
    expect(hasUnansweredOp([{ ...base, kind: "send", state: "failed", mayLand: true }])).toBe(false);
    expect(hasUnansweredOp([{ ...base, kind: "send", state: "pending", mayLand: true }])).toBe(true);
  });

  it("the Move card waits only for an unanswered op: a held move (failed by height) leaves Move offered, a held send is named", () => {
    const base = { id: "x-1", credits: "1", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 1, estimated: false } as const;
    const heldMove = { ...base, kind: "moveToCore", state: "failed", mayLand: true } as const;
    const heldSend = { ...base, kind: "send", state: "failed", mayLand: true } as const;
    // The card gates Move on hasUnansweredOp: a failed op that may land does not hide Move.
    expect([hasUnansweredOp([heldMove]), hasUnansweredOp([heldSend]), hasUnansweredOp([{ ...heldMove, state: "pending" }])]).toEqual([false, false, true]);
    expect([sendHolds([heldSend]), sendHolds([{ ...heldSend, state: "pending" }])]).toEqual([true, true]);
    expect([sendHolds([heldMove]), sendHolds([heldMove, heldSend]), sendHolds([{ ...heldSend, mayLand: false }]), sendHolds(null)]).toEqual([false, false, false, false]);
    expect(MOVE_COPY.waiting.sendHeld).toBe("A payment from Platform may still go through. Moving waits until it settles.");
  });

  it("names the held one in a refused move", () => {
    const base = { id: "x-1", credits: "1", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 1, estimated: false } as const;
    const heldMove = { ...base, kind: "moveToCore", state: "failed", mayLand: true } as const;
    const heldSend = { ...base, kind: "send", state: "failed", mayLand: true } as const;
    const held = appError("credits.move_pending", { kind: "artifact", artifact: heldSend.id });
    expect(moveErrorText(held, credits)).toBe("An earlier payment or move from Platform may still go through. Wait for it, then move again.");
    expect(moveErrorText(held, credits, [heldMove])).toBe("An earlier payment or move from Platform may still go through. Wait for it, then move again.");
    // A held payment's way out is this move, from its row in Activity.
    expect(moveErrorText(held, credits, [heldSend])).toBe(
      "An earlier payment from Platform may still go through. Wait for it, or open it in Activity and move the funds to your Dash wallet instead; then that payment isn't made.",
    );
    // A cancel is no payment to move instead of.
    expect(moveErrorText(held, credits, [{ ...heldSend, cancels: "pm-1" }])).toBe("An earlier payment or move from Platform may still go through. Wait for it, then move again.");
  });

  it("a cancelled passphrase ran nothing: back at the quote, nothing read again", async () => {
    const { flow, api } = setup({ encrypted: true });
    const settled = vi.fn();
    const stop = onMoveSettled(settled);
    flow.begin();
    const going = flow.move(QUOTE);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await going;
    await Promise.resolve();
    expect([flow.step, api.platformMoveToCore.mock.calls.length, settled.mock.calls.length]).toEqual(["confirm", 0, 0]);
    stop();
  });

  it("passes the quote's exitOf back with its planned withdrawal, and a refusal for a changed quote offers Back", async () => {
    const { flow, api, calls, answer } = setup();
    flow.begin();
    const going = flow.move(EXIT);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(calls).toEqual([`move 39998000000 ${TO} exit of move-7-0 grant-1`]);
    answer(OUTCOME);
    await going;
    api.platformMoveToCore.mockRejectedValueOnce(appError("credits.quote_changed"));
    flow.back();
    flow.close();
    flow.begin();
    await flow.move(EXIT);
    expect([flow.step, flow.notice, flow.error]).toEqual(["confirm", "changed", null]);
    expect(moveErrorText(appError("credits.quote_changed"), credits)).toBe("What you can move changed. Review it again.");
  });

  it("a refusal keeps its error; Back only when a new quote may pass", async () => {
    const { flow, api } = setup();
    api.platformMoveToCore.mockRejectedValueOnce(appError("platform.grant_exceeded"));
    flow.begin();
    await flow.move(QUOTE);
    expect([flow.step, flow.notice, flow.error]).toEqual(["confirm", "changed", null]);
    api.platformMoveToCore.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "x" }));
    await flow.move(QUOTE);
    // An unknown outcome is never offered again from here: the move could happen twice.
    expect([flow.step, moveCanRetry(flow.error)]).toEqual(["refused", false]);
  });

  it("names a refusal by its code", () => {
    expect(moveErrorText(appError("platform.insufficient_credits", { kind: "credits", needed: "2000000", available: "1000000" }), credits)).toContain("0.00002 tDASH needed with the fee, 0.00001 tDASH available");
    expect(moveErrorText(appError("platform.broadcast_unknown"), credits)).toContain("Check Activity");
    expect(moveErrorText(appError("platform.unavailable"), credits)).toBe("Dash Platform did not answer. Try again.");
    expect(moveErrorText(appError("platform.feature_off"), credits)).toContain("turned off");
    expect(moveErrorText(new Error("x"), credits)).toBe("Something went wrong.");
  });

  it("keeps one flow per wallet while the app runs", () => {
    const { api } = setup();
    expect(moveFor(api, WALLET_A)).toBe(moveFor(api, WALLET_A));
    expect(moveFor(api, "other")).not.toBe(moveFor(api, WALLET_A));
  });
});

describe("the move's result sheet", () => {
  const credits = (c: string) => `${c} credits`;
  const amount = (d: number) => `${d} duffs`;
  it("says a group's debit left for this move or another when nothing names the winner", () => {
    expect(moveOutcomeCopy({ ...OUTCOME, expectedDuffs: null, feeCredits: null, winnerKnown: false }, false, credits, amount)).toEqual({
      title: "Settled with another payment or move",
      text: "40000000000 credits left your Platform balance, for this move or another one from the same addresses. If it was this move, it shows in Activity once it arrives.",
    });
    expect(moveOutcomeCopy({ ...OUTCOME, state: "replaced", winnerKnown: false }, false, credits, amount)).toEqual({ title: "Settled with another payment or move", text: "Only one of this move and another one from the same Platform addresses went through. Check your Platform balance and Dash wallet before moving again." });
  });

  it("keeps the debit-only and replaced lines when the group names its winner", () => {
    expect(moveOutcomeCopy({ ...OUTCOME, expectedDuffs: null }, false, credits, amount)).toEqual({ title: "Withdrawn", text: "40000000000 credits left your Platform addresses. Activity shows what arrives in your Dash wallet." });
    expect(moveOutcomeCopy({ ...OUTCOME, state: "replaced" }, false, credits, amount)).toEqual({ title: MOVE_COPY.replaced.title, text: MOVE_COPY.replaced.text });
    expect(moveOutcomeCopy(OUTCOME, false, credits, amount).title).toBe("Withdrawn");
    expect(moveOutcomeCopy({ ...OUTCOME, state: "failed" }, true, credits, amount)).toEqual({ title: MOVE_COPY.failed.title, text: MOVE_COPY.failed.text });
  });
});

describe("exitUnresolved", () => {
  const row = (id: string, kind: PlatformActivity["kind"], cancels?: string): PlatformActivity => ({ id, kind, state: "failed", credits: "1000", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 1, mayLand: true, estimated: false, ...(cancels ? { cancels } : {}) });
  const rows = [row("pt-held", "toIdentity"), row("pc-held", "send", "pm-held"), row("pm-held", "moveToCore")];

  it("holds Go only while the record the quote names has no row", () => {
    expect(exitUnresolved(rows, null)).toBe(false);
    expect(exitUnresolved(rows, "pc-held")).toBe(false);
    expect(exitUnresolved(rows, "pc-later")).toBe(true);
    expect(exitUnresolved(undefined, "pc-held")).toBe(true);
  });

  it("leaves a top-up's exit free though it gives no Confirm line", () => {
    expect(moveExit(rows, "pt-held")).toBeNull();
    expect(exitUnresolved(rows, "pt-held")).toBe(false);
  });
});

describe("exitLinkOf", () => {
  it("reads the record an exit is out of from its id, as the engine stores the link", () => {
    expect(exitLinkOf("exit-of-cancel-of-move-1-2-at-5-1-at-9-2")).toBe("cancel-of-move-1-2-at-5-1");
    expect(exitLinkOf("exit-of-ps-1-at-3")).toBe("ps-1");
    for (const id of ["pm-1", "cancel-of-move-1-at-5-1", "exit-of--at-3", "exit-of-ps-1"]) expect(exitLinkOf(id)).toBeNull();
  });
});

describe("moveBlock", () => {
  it("holds Move back while Activity is unread or failed, and names a pending move", () => {
    expect(moveBlock(false, { isPending: true, isError: false })).toBe("checking");
    expect(moveBlock(false, { isPending: false, isError: true })).toBe("failed");
    expect(moveBlock(true, { isPending: false, isError: false })).toBe("pending");
    expect(moveBlock(false, { isPending: false, isError: false })).toBeNull();
  });
});

describe("invalidArgumentText", () => {
  it("says what a person can mend, from the reason or the message, never the engine's words", () => {
    expect(invalidArgumentText({ message: "invalid argument: not a username" })).toBe("This isn't a username.");
    expect(invalidArgumentText({ message: "price overflow" })).toBe("That was not accepted.");
    expect(invalidArgumentText({ message: " " })).toBe("That was not accepted.");
  });
});
