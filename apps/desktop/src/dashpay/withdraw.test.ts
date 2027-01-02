// The withdraw flow (DP6-02): Max sends `all` so the engine keeps the fee in reserve, an explicit
// amount in credits, the form → confirm → running → done path under the quote's grant, refusals,
// and My Profile's recent withdrawals with their status and polling.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { Withdrawal, WithdrawOutcome } from "../api/generated/types";
import { guardWhileLocked, resetWalletGate } from "../api/lockGate";
import { appError, WALLET_A, WALLET_B } from "../onboarding/testWorld";
import { fakeVault } from "../tools/testApi";
import {
  amountCanChange,
  amountKey,
  onWithdrawSettled,
  PENDING_POLL_MS,
  pollWhilePending,
  refusalDocument,
  RECENT_SHOWN,
  resetWithdrawals,
  statusText,
  unconfirmedIn,
  unknownDocument,
  withdrawalRows,
  withdrawAmount,
  withdrawErrorText,
  withdrawFor,
  WithdrawFlow,
} from "./withdraw";

const TO = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const COSTS = { creditsPerDuff: 1000 };
const amount = (duffs: number) => `${duffs / 1e8} tDASH`;
const credits = (c: string) => amount(Number(BigInt(c) / 1000n));

function setup(lock = { encrypted: false }) {
  const vault = fakeVault(lock);
  const calls: string[] = [];
  let answer: ((o: WithdrawOutcome) => void) | null = null;
  const api = {
    ...vault.api,
    creditsWithdraw: vi.fn(
      (_walletId: string, identity: string, to: string, a: { kind: string; credits?: string; maxCredits?: string }, grant: string) =>
        new Promise<WithdrawOutcome>((resolve) => {
          calls.push(`withdraw ${identity} ${to} ${a.kind === "credits" ? a.credits : `${a.kind} ${a.credits}/${a.maxCredits}`} ${grant}`);
          answer = resolve;
        }),
    ),
    creditsWithdrawalReceived: vi.fn(async (_walletId: string, receipt: string): Promise<null> => (calls.push(`received ${receipt}`), null)),
  };
  const flow = new WithdrawFlow(api, WALLET_A);
  return { flow, api, vault, calls, answer: (o: WithdrawOutcome) => answer!(o) };
}

const OUTCOME: WithdrawOutcome = { credits: "184099000000", expectedDuffs: 184_098_810, remainingCredits: "1000000", withdrawal: "Wd", receipt: "me/5/Wd" };
const QUOTE = { credits: "184099000000", grant: { maxDuffs: 0, maxCredits: "184499000000" } };

const doc = (id: string, status: Withdrawal["status"], patch: Partial<Withdrawal> = {}): Withdrawal => ({
  id,
  credits: "50000000000",
  expectedDuffs: 49_999_810,
  to: TO,
  status,
  createdAt: 1_000_000,
  updatedAt: 2_000_000,
  ...patch,
});

beforeEach(() => resetWalletGate(false));
afterEach(() => resetWithdrawals());

describe("the withdraw sheet (DP6-02)", () => {
  it("D1, D10: Max is `all` for the engine to reserve the fee; an amount is credits at the table's rate", () => {
    // Mutant "Max without the reserve" in the UI: sending the balance as credits instead of `all`.
    expect(withdrawAmount(true, 5_000_000, COSTS)).toEqual({ kind: "all" });
    expect(withdrawAmount(true, null, undefined)).toEqual({ kind: "all" });
    expect(withdrawAmount(false, 5_000_000, COSTS)).toEqual({ kind: "credits", credits: "5000000000" });
    // Nothing to send without an amount, a positive one, or the rate.
    expect(withdrawAmount(false, null, COSTS)).toBeNull();
    expect(withdrawAmount(false, 0, COSTS)).toBeNull();
    expect(withdrawAmount(false, 5_000_000, undefined)).toBeNull();
    expect([amountKey({ kind: "all" }), amountKey({ kind: "credits", credits: "7" })]).toEqual(["all", "7"]);
  });

  it("form → confirm → running → done under the quote's platformOp grant; one call at a time", async () => {
    const { flow, vault, calls, answer } = setup();
    const settled = vi.fn();
    const stop = onWithdrawSettled(settled);
    flow.begin("A");
    expect([flow.open, flow.step, flow.max, flow.to]).toEqual([true, "form", true, null]);
    flow.setText("0.5");
    expect(flow.max).toBe(false);
    flow.setMax(true);
    flow.next({ kind: "all" }, TO);
    expect(flow.step).toBe("confirm");
    const going = flow.withdraw(QUOTE);
    await vi.waitFor(() => expect(flow.step).toBe("running"));
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "184499000000", to: { kind: "withdrawal", identity: "A", to: TO, amount: { kind: "quotedAll", credits: "184099000000", maxCredits: "184499000000" } } }, walletId: WALLET_A });
    await flow.withdraw(QUOTE);
    // Everything as the quote showed it, never planned anew after the approval.
    expect(calls).toEqual([`withdraw A ${TO} quotedAll 184099000000/184499000000 grant-1`]);
    // Closed while it runs, reopened to its result, which the page offers meanwhile.
    flow.close();
    expect([flow.open, flow.unseenFor("A")]).toEqual([false, false]);
    answer(OUTCOME);
    await going;
    await Promise.resolve();
    expect(settled).toHaveBeenCalledTimes(1);
    expect(flow.unseenFor("A")).toBe(true);
    expect(flow.unseenFor("B")).toBe(false);
    flow.begin("A");
    expect([flow.step, flow.outcome]).toEqual(["done", OUTCOME]);
    flow.close();
    flow.begin("A");
    expect([flow.step, flow.max, flow.destination]).toEqual(["form", true, null]);
    stop();
  });

  const asked = (flow: WithdrawFlow) => {
    flow.begin("A");
    flow.next({ kind: "all" }, TO);
    return flow.withdraw(QUOTE);
  };

  it("tells the engine that a success arrived, by its receipt, once it is kept here", async () => {
    const { flow, api, answer, calls } = setup();
    api.creditsWithdrawalReceived.mockImplementationOnce(async (_w, receipt) => {
      calls.push(`${flow.step} ${flow.outcome?.withdrawal} ${receipt}`);
      return null;
    });
    const run = asked(flow);
    await vi.waitFor(() => expect(api.creditsWithdraw).toHaveBeenCalledOnce());
    expect(api.creditsWithdrawalReceived).not.toHaveBeenCalled();
    answer(OUTCOME);
    await run;
    expect(api.creditsWithdrawalReceived.mock.calls).toEqual([[WALLET_A, "me/5/Wd"]]);
    expect(calls.at(-1)).toBe("done Wd me/5/Wd");
  });

  /** A withdrawal through the page's own backend and its wallet's flow, as far as the engine's answer. */
  async function underWay() {
    const world = setup();
    const api = guardWhileLocked(world.api as unknown as Backend);
    const flow = withdrawFor(api, WALLET_A);
    const run = asked(flow);
    await vi.waitFor(() => expect(world.api.creditsWithdraw).toHaveBeenCalledOnce());
    return { ...world, api, flow, received: world.api.creditsWithdrawalReceived, end: async () => (world.answer(OUTCOME), await run) };
  }

  /** The success is sent its receipt once, and the page offers it, then shows it. */
  function expectOffered(flow: WithdrawFlow, received: { mock: { calls: unknown[][] } }) {
    expect(received.mock.calls).toEqual([[WALLET_A, "me/5/Wd"]]);
    expect(flow.unseenFor("A")).toBe(true);
    flow.begin("A");
    expect([flow.open, flow.step, flow.outcome]).toEqual([true, "done", OUTCOME]);
  }

  it("sends the receipt of a success that came after the sheet was closed: the page offers it", async () => {
    const { flow, received, end } = await underWay();
    flow.close();
    expect(flow.unseenFor("A")).toBe(false);
    await end();
    expectOffered(flow, received);
  });

  it("sends it behind the lock screen too: the page offers the success after the unlock", async () => {
    const { api, flow, received, end } = await underWay();
    flow.close();
    resetWalletGate(true);
    await end();
    expect(received).toHaveBeenCalledOnce();
    resetWalletGate(false);
    expect(withdrawFor(api, WALLET_A)).toBe(flow);
    expectOffered(flow, received);
  });

  it("sends it while another wallet is shown, for its own wallet, whose page offers the success", async () => {
    const { api, flow, received, end } = await underWay();
    flow.close();
    const other = withdrawFor(api, WALLET_B);
    other.begin("you");
    await end();
    expect([other.step, other.outcome, other.unseenFor("you")]).toEqual(["form", null, false]);
    expect(withdrawFor(api, WALLET_A)).toBe(flow);
    expectOffered(flow, received);
  });

  it.each(["fails", "never answers"])("shows the success as ever where that call %s", async (how) => {
    const { flow, api, answer } = setup();
    api.creditsWithdrawalReceived.mockImplementationOnce(() => (how === "fails" ? Promise.reject(appError("storage")) : new Promise<null>(() => {})));
    const run = asked(flow);
    await vi.waitFor(() => expect(api.creditsWithdraw).toHaveBeenCalledOnce());
    answer(OUTCOME);
    await run;
    expect([flow.step, flow.outcome, flow.error, flow.running]).toEqual(["done", OUTCOME, null, false]);
  });

  it("sends none for one that was refused or whose result isn't known", async () => {
    for (const code of ["platform.broadcast_unknown", "credits.withdrawal_landed", "platform.unavailable"] as const) {
      const { flow, api } = setup();
      api.creditsWithdraw.mockRejectedValueOnce(appError(code));
      await asked(flow);
      expect(flow.step).toBe("refused");
      expect(api.creditsWithdrawalReceived).not.toHaveBeenCalled();
    }
  });

  it("sends nothing by itself once the wait for another change is over: the next try asks for an approval of its own", async () => {
    vi.useFakeTimers();
    try {
      const { flow, api, vault } = setup();
      const asks = () => [api.creditsWithdraw.mock.calls.length, vault.calls.authorize.length];
      api.creditsWithdraw.mockRejectedValueOnce(appError("credits.move_pending"));
      await asked(flow);
      expect(flow.step).toBe("refused");
      await vi.advanceTimersByTimeAsync(20 * 60_000);
      expect([flow.step, ...asks()]).toEqual(["refused", 1, 1]);
      api.creditsWithdraw.mockResolvedValueOnce(OUTCOME);
      flow.close();
      await asked(flow);
      expect([flow.step, ...asks()]).toEqual(["done", 2, 2]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("N5: a withdrawal that goes through clears its identity's unconfirmed one", async () => {
    const { flow, api } = setup();
    api.creditsWithdraw.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "Wd" }));
    flow.begin("A");
    flow.next({ kind: "credits", credits: "5000000000" }, TO);
    await flow.withdraw(QUOTE);
    expect(flow.unconfirmedFor("A")).toBe("Wd");
    // Another identity's success says nothing of A's.
    api.creditsWithdraw.mockResolvedValueOnce(OUTCOME);
    flow.close();
    flow.begin("B");
    flow.next({ kind: "credits", credits: "5000000000" }, TO);
    await flow.withdraw(QUOTE);
    expect([flow.step, flow.unconfirmedFor("A")]).toEqual(["done", "Wd"]);
    api.creditsWithdraw.mockResolvedValueOnce(OUTCOME);
    flow.close();
    flow.begin("A");
    flow.next({ kind: "credits", credits: "5000000000" }, TO);
    await flow.withdraw(QUOTE);
    expect([flow.step, flow.unconfirmedFor("A")]).toEqual(["done", null]);
  });

  it("a refusal keeps its error; Back when another amount or address may pass", async () => {
    const { flow, api } = setup();
    const settled = vi.fn();
    const stop = onWithdrawSettled(settled);
    api.creditsWithdraw.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "Wd" }));
    flow.begin("A");
    flow.next({ kind: "credits", credits: "5000000000" }, TO);
    await flow.withdraw(QUOTE);
    await Promise.resolve();
    expect(flow.step).toBe("refused");
    // An unknown outcome is never retried from here: a second withdrawal could double it (D7).
    expect(amountCanChange(flow.error)).toBe(false);
    expect(settled).toHaveBeenCalledTimes(1);
    // D23: its document is kept for the identity, past closing and reopening the sheet.
    expect([unknownDocument(flow.error), flow.unconfirmedFor("A"), flow.unconfirmedFor("B")]).toEqual(["Wd", "Wd", null]);
    flow.close();
    flow.begin("A");
    expect(flow.unconfirmedFor("A")).toBe("Wd");
    expect(unknownDocument(appError("platform.broadcast_unknown"))).toBeNull();
    expect(unknownDocument(appError("platform.timeout", { kind: "artifact", artifact: "Wd" }))).toBeNull();
    for (const c of ["credits.withdrawal_out_of_range", "platform.insufficient_credits", "platform.grant_exceeded", "credits.quote_changed", "invalid_argument"] as const)
      expect(amountCanChange(appError(c)), c).toBe(true);
    flow.next({ kind: "credits", credits: "5000000000" }, TO);
    api.creditsWithdraw.mockRejectedValueOnce(appError("platform.insufficient_credits"));
    await flow.withdraw(QUOTE);
    expect(flow.unconfirmedFor("A")).toBe("Wd");
    flow.back();
    expect([flow.step, flow.error]).toEqual(["form", null]);
    // D24: the next one found the unconfirmed one went through; nothing is pending any more.
    api.creditsWithdraw.mockRejectedValueOnce(appError("credits.withdrawal_landed", { kind: "artifact", artifact: "Wd" }));
    flow.next({ kind: "credits", credits: "5000000000" }, TO);
    await flow.withdraw(QUOTE);
    expect([flow.step, refusalDocument(flow.error), unknownDocument(flow.error), flow.unconfirmedFor("A")]).toEqual(["refused", "Wd", null, null]);
    expect(amountCanChange(flow.error)).toBe(false);
    expect(refusalDocument(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "Wu" }))).toBe("Wu");
    // One that can't be told can't go through any more either.
    for (const code of ["credits.earlier_withdrawal_unknown", "credits.earlier_unknown"] as const) {
      flow.close();
      flow.begin("A");
      api.creditsWithdraw.mockRejectedValueOnce(appError("platform.broadcast_unknown", { kind: "artifact", artifact: "Wx" }));
      flow.next({ kind: "credits", credits: "5000000000" }, TO);
      await flow.withdraw(QUOTE);
      expect(flow.unconfirmedFor("A")).toBe("Wx");
      flow.close();
      flow.begin("A");
      api.creditsWithdraw.mockRejectedValueOnce(appError(code));
      flow.next({ kind: "credits", credits: "5000000000" }, TO);
      await flow.withdraw(QUOTE);
      expect([flow.step, refusalDocument(flow.error), flow.unconfirmedFor("A")]).toEqual(["refused", null, null]);
    }
    stop();
  });

  it("a cancelled passphrase returns to the confirm step and withdraws nothing", async () => {
    const { flow, calls } = setup({ encrypted: true });
    const settled = vi.fn();
    const stop = onWithdrawSettled(settled);
    flow.begin("A");
    flow.next({ kind: "all" }, TO);
    const going = flow.withdraw(QUOTE);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await going;
    await Promise.resolve();
    expect([flow.step, calls]).toEqual(["confirm", []]);
    expect(settled).not.toHaveBeenCalled();
    stop();
  });

  it("refusal copy by code (§3), in Dash", () => {
    expect(withdrawErrorText(appError("credits.withdrawal_out_of_range", { kind: "creditRange", min: "1190000", max: "50000000000000" }), credits)).toBe(
      "Withdraw between 0.0000119 tDASH and 500 tDASH.",
    );
    expect(withdrawErrorText(appError("credits.quote_changed"), credits)).toBe("Your balance or the fee changed. Nothing was sent. Check the amount, then continue.");
    expect(withdrawErrorText(appError("credits.withdrawal_out_of_range"), credits)).toBe("Dash Platform does not take a withdrawal of this amount.");
    expect(withdrawErrorText(appError("platform.insufficient_credits", { kind: "credits", needed: "401190000", available: "4000000" }), credits)).toBe(
      "Not enough Dash: 0.0040119 tDASH needed with the fee, 0.00004 tDASH available.",
    );
    expect(withdrawErrorText(appError("identity.keys_missing", { kind: "keysMissing", purpose: "transfer" }), credits)).toBe(
      "This wallet can't withdraw from this account.",
    );
    expect(withdrawErrorText(appError("platform.broadcast_unknown"), credits)).toBe("It may have been sent. Check your withdrawals in My profile before trying again.");
    expect(withdrawErrorText(appError("credits.withdrawal_landed"), credits)).toBe(
      "Your last withdrawal went through after all, so this one didn't. Withdraw again only if you want a second one.",
    );
    expect(withdrawErrorText(appError("credits.earlier_withdrawal_unknown"), credits)).toBe(
      "Nothing was sent now. An earlier withdrawal may have gone through. Check your withdrawals in My profile, then try again.",
    );
    expect(withdrawErrorText(appError("credits.move_pending"), credits)).toBe("Another change hasn't finished yet. Wait for it, then try again.");
    expect(withdrawErrorText(appError("credits.earlier_unknown"), credits)).toBe(
      "Nothing was sent now. An earlier withdrawal or transfer may have gone through. Check your balances, then try again.",
    );
    expect(withdrawErrorText(appError("platform.trust_mismatch"), credits)).toBe("Couldn't verify with the network. Nothing was withdrawn.");
    expect(withdrawErrorText(appError("invalid_argument"), credits)).toBe("Enter a Dash address of this network.");
    expect(withdrawErrorText(appError("platform.grant_invalid"), credits)).toBe("The authorization expired. Try again.");
  });

  it("withdrawFor keeps one flow per wallet", () => {
    const { api } = setup();
    expect(withdrawFor(api, WALLET_A)).toBe(withdrawFor(api, WALLET_A));
    expect(withdrawFor(api, "other")).not.toBe(withdrawFor(api, WALLET_A));
  });
});

describe("My profile's recent withdrawals (D11)", () => {
  it("§3: Platform's statuses; an expired payout is re-signed, so it stays pending", () => {
    expect((["queued", "pooled", "broadcasted", "expired"] as const).map((s) => statusText(s))).toEqual(Array(4).fill({ text: "Pending", pending: true }));
    expect(statusText("complete")).toEqual({ text: "Sent", pending: false });
    expect(statusText("failed")).toEqual({ text: "Failed: the Dash was not returned", pending: false });
    expect(statusText("unknown")).toEqual({ text: "Status unknown", pending: false });
  });

  it("shows the newest five with their payout, else the credits", () => {
    const list = Array.from({ length: 7 }, (_, i) => doc(`w${i}`, "complete"));
    const rows = withdrawalRows(list, COSTS, amount);
    expect(rows.map((r) => r.id)).toEqual(["w0", "w1", "w2", "w3", "w4"]);
    expect(rows.length).toBe(RECENT_SHOWN);
    expect(rows[0]).toEqual({ id: "w0", title: "Withdrawal of 0.4999981 tDASH", status: "Sent", pending: false, to: TO, at: 2000 });
    expect(withdrawalRows([doc("x", "queued", { expectedDuffs: null, updatedAt: null })], COSTS, amount)[0]).toMatchObject({ title: "Withdrawal of 0.5 tDASH", at: 1000 });
    expect(withdrawalRows([doc("x", "queued", { expectedDuffs: null, createdAt: null, updatedAt: null })], undefined, amount)[0]).toMatchObject({
      title: "Withdrawal of 0.5 tDASH",
      at: null,
    });
    // n5: an amount that does not read is unknown, not 0.
    expect(withdrawalRows([doc("x", "queued", { credits: null, expectedDuffs: null })], COSTS, amount)[0]).toMatchObject({ title: "Withdrawal of an unknown amount" });
    expect(withdrawalRows(undefined, COSTS, amount)).toEqual([]);
  });

  it("D23: an unknown withdrawal stays unconfirmed, read every minute, until Platform lists it", () => {
    expect(unconfirmedIn(undefined, "Wd")).toBe("Wd");
    expect(unconfirmedIn([doc("a", "complete")], "Wd")).toBe("Wd");
    expect(unconfirmedIn([doc("Wd", "queued")], "Wd")).toBeNull();
    expect(unconfirmedIn([doc("a", "complete")], null)).toBeNull();
    expect(pollWhilePending([doc("a", "complete")], "Wd")).toBe(PENDING_POLL_MS);
    expect(pollWhilePending([doc("Wd", "complete")], "Wd")).toBe(false);
  });

  it("reads again every minute while a shown row is pending, else only on signals", () => {
    expect(pollWhilePending([doc("a", "complete"), doc("b", "broadcasted")])).toBe(PENDING_POLL_MS);
    expect(pollWhilePending([doc("a", "complete"), doc("b", "failed")])).toBe(false);
    expect(pollWhilePending(undefined)).toBe(false);
    // A pending row past the five shown does not keep the page polling.
    const old = [...Array.from({ length: 5 }, (_, i) => doc(`c${i}`, "complete")), doc("p", "queued")];
    expect(pollWhilePending(old)).toBe(false);
  });
});
