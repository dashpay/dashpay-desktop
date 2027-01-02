// The fixture's credits top-up and contest read (DP1-10) over the real IPC path: the quote's
// refusals in the engine's order, a top-up applied or left pending, Finish and "Credits arrived",
// a stuck funding that Repair resolves, `contest_status`, and DP6-02's withdrawals.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import type { PlatformPaymentTarget, WithdrawAmount, WithdrawQuote } from "../api/generated/types";
import { IDENTITY } from "./dashpay";
import { installFixture } from "./index";
import { FIXTURE_WALLET_ID, type ScenarioName } from "./scenarios";
import { quotedAmount } from "../platform/quotedAmount";
import { FROM_PLATFORM_RULES, topUpStep, WITHDRAW_RULES, withdrawalId } from "./topup";
import { LOCK_FEE_DUFFS } from "./wallet";

const W = FIXTURE_WALLET_ID;
const A = IDENTITY.alice;

beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("sessionStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
  vi.stubGlobal("location", { reload: () => undefined });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const install = (scenario: ScenarioName) => installFixture({ scenario });

async function grant(kind: "platformOp" | "spend", maxDuffs: number) {
  const purpose = kind === "spend" ? ({ kind, maxDuffs } as const) : ({ kind, maxDuffs, maxCredits: "0" } as const);
  return (await cmd.authorize(purpose, W, { kind: "passphrase", passphrase: "demo" })).id;
}

const code = (p: Promise<unknown>) => p.then(() => null, (e: { code: string }) => e.code);

describe("credits top-up (DP1-06's calls, DP1-10)", () => {
  it("refuses a top-up that needs more than 50 coins, with the advice to combine them", async () => {
    const f = install("dashpay-registered");
    const w = f.world.wallets[0];
    w.coins = Array.from({ length: 120 }, (_, vout) => ({ ...w.coins[0], outpoint: { ...w.coins[0].outpoint, vout }, amount: 60_000 }));
    await expect(cmd.creditsTopUpQuote(W, A, 3_000_000)).rejects.toMatchObject({ code: "invalid_argument", message: expect.stringContaining("combine them") });
  });

  it("quotes, applies under the quote's grant, and adds the credits", async () => {
    install("dashpay-registered");
    const quote = await cmd.creditsTopUpQuote(W, A, 5_000_000);
    expect(quote).toEqual({ feeDuffs: LOCK_FEE_DUFFS, totalDuffs: 5_000_000 + LOCK_FEE_DUFFS, credits: "4950000000", grant: { maxDuffs: 5_041_200, maxCredits: "0" } });
    expect(await code(cmd.creditsTopUp(W, A, 5_000_000, await grant("platformOp", 1)))).toBe("platform.grant_exceeded");
    const outcome = await cmd.creditsTopUp(W, A, 5_000_000, await grant("platformOp", quote.totalDuffs));
    expect(outcome.state).toEqual({ kind: "applied", creditsAdded: "4950000000", balance: "189450000000" });
    expect((await cmd.identities(W))[0].balance).toBe("189450000000");
    expect(await cmd.creditsPendingTopUps(W)).toEqual([]);
  });

  it("refuses below the minimum and past the wallet's coins", async () => {
    install("dashpay-registered");
    expect(await code(cmd.creditsTopUpQuote(W, A, 10))).toBe("credits.below_minimum");
    expect(await code(cmd.creditsTopUpQuote(W, A, 1e15))).toBe("credits.funding_insufficient");
  });

  it("uses free coins when another funding coin is locked", async () => {
    const { world } = install("dashpay-registered");
    const locked = world.wallets[0].coins.find((coin) => coin.spendable)!;
    locked.userLocked = true;
    const quote = await cmd.creditsTopUpQuote(W, A, 5_000_000);
    expect(quote.totalDuffs).toBe(5_041_200);
    await cmd.creditsTopUp(W, A, 5_000_000, await grant("platformOp", quote.totalDuffs));
    expect(locked.userLocked).toBe(true);
  });

  it("a pending lock refuses the next top-up; Finish applies it and Credits arrived needs a proof", async () => {
    install("dashpay-top-up-pending");
    const [row] = await cmd.creditsPendingTopUps(W);
    expect(await code(cmd.creditsTopUpQuote(W, A, 5_000_000))).toBe("credits.top_up_pending");
    expect(await code(cmd.creditsResolveTopUp(W, row.txid))).toBe("invalid_argument");
    const outcome = await cmd.creditsResumeTopUp(W, row.txid, await grant("platformOp", 1));
    expect(outcome.state.kind).toBe("applied");
    expect(await cmd.creditsPendingTopUps(W)).toEqual([]);
  });

  it("a proved lock with its consumption unknown resolves without a grant", async () => {
    install("dashpay-top-up-unknown");
    const [row] = await cmd.creditsPendingTopUps(W);
    await cmd.creditsResolveTopUp(W, row.txid);
    expect(await cmd.creditsPendingTopUps(W)).toEqual([]);
  });

  it("one Platform shows unused, or does not answer for, keeps pending", async () => {
    const { world } = install("dashpay-top-up-unused");
    const [row] = await cmd.creditsPendingTopUps(W);
    const credits = world.dashpay!.credits!;
    credits.proves = "nothing";
    expect(await code(cmd.creditsResolveTopUp(W, row.txid))).toBe("platform.unavailable");
    expect(await cmd.creditsPendingTopUps(W)).toEqual([row]);
    credits.proves = "unused";
    expect(await code(cmd.creditsResolveTopUp(W, row.txid))).toBe("credits.top_up_pending");
    expect(await cmd.creditsPendingTopUps(W)).toEqual([{ ...row, consumptionUnknown: false }]);
  });

  it("D16: a stuck funding refuses the identity's top-ups, before the grant, until Repair resolves its step", async () => {
    install("dashpay-top-up-stuck");
    const step = topUpStep(0, 1);
    expect(await cmd.creditsStuckTopUpFundings(W)).toEqual([{ step, identityIndex: 0, identity: A, state: "maybeSent", workedOn: null, running: false }]);
    // The quote does not look at the funding steps (m4 §2.8); `top_up` refuses and keeps the grant.
    expect((await cmd.creditsTopUpQuote(W, A, 5_000_000)).totalDuffs).toBe(5_041_200);
    const g = await grant("platformOp", 5_041_200);
    expect(await code(cmd.creditsTopUp(W, A, 5_000_000, g))).toBe("platform.broadcast_unknown");
    await cmd.resolveStuckFunding(W, step, await grant("spend", 10_000_000));
    expect(await cmd.creditsStuckTopUpFundings(W)).toEqual([]);
    expect((await cmd.creditsTopUp(W, A, 5_000_000, g)).state.kind).toBe("applied");
  });

  it("T8: a funding left unknown refuses with its step and lists it stuck", async () => {
    install("dashpay-top-up-lost");
    const e = await cmd.creditsTopUp(W, A, 5_000_000, await grant("platformOp", 5_041_200)).catch((x: { code: string; data: unknown }) => x);
    expect(e).toMatchObject({ code: "platform.broadcast_unknown", data: { kind: "artifact", artifact: topUpStep(0, 1) } });
    expect(await cmd.creditsStuckTopUpFundings(W)).toEqual([{ step: topUpStep(0, 1), identityIndex: 0, identity: A, state: "maybeSent", workedOn: null, running: false }]);
  });
});

describe("contest_status (DP1-04's call, DP1-10 R1–R5)", () => {
  it("reads the status's own contest, or the one a scenario set", async () => {
    install("dashpay-contest-pending");
    expect(await cmd.contestStatus(W, A, "alice")).toMatchObject({ label: "alice", state: { kind: "open" }, endsAt: 1_900_000_000 });
    expect(await code(cmd.contestStatus(W, A, "bob"))).toBe("invalid_argument");
    install("dashpay-contest-lost");
    expect((await cmd.contestStatus(W, A, "alice")).state).toEqual({ kind: "lost", winner: IDENTITY.mallory });
  });
});

describe("credits withdrawal (DP6-02)", () => {
  const TO = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
  const named = (amount: WithdrawAmount, to = TO): PlatformPaymentTarget => ({ kind: "withdrawal", identity: A, to, amount });
  const all = (q: WithdrawQuote) => quotedAmount({ kind: "all" }, q.credits, q.grant);
  async function credits(maxCredits: string, to?: PlatformPaymentTarget) {
    return (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits, ...(to && { to }) }, W, { kind: "passphrase", passphrase: "demo" })).id;
  }

  it("pays only under a grant issued for this withdrawal", async () => {
    install("dashpay-registered");
    const quote = await cmd.creditsWithdrawQuote(W, A, { kind: "all" });
    const { grant } = quote;
    const plain = (await cmd.authorize({ kind: "platformOp", ...grant }, W, { kind: "passphrase", passphrase: "demo" })).id;
    const others = [plain];
    for (const to of [named(all(quote), "other"), named({ kind: "all" }), named({ kind: "credits", credits: quote.credits })]) others.push(await credits(grant.maxCredits, to));
    for (const id of others) expect(await code(cmd.creditsWithdraw(W, A, TO, all(quote), id))).toBe("platform.grant_invalid");
  });

  it("Max keeps the fee in reserve in whole duffs; withdraws under the quote's grant and lists the document", async () => {
    install("dashpay-registered");
    const balance = BigInt((await cmd.identities(W))[0].balance!);
    const quote = await cmd.creditsWithdrawQuote(W, A, { kind: "all" });
    expect(BigInt(quote.credits)).toBe(balance - WITHDRAW_RULES.fee - ((balance - WITHDRAW_RULES.fee) % 1000n));
    expect(quote.grant).toEqual({ maxDuffs: 0, maxCredits: String(BigInt(quote.credits) + WITHDRAW_RULES.fee) });
    expect(await code(cmd.creditsWithdraw(W, A, TO, all(quote), await credits("1", named(all(quote)))))).toBe("platform.grant_exceeded");
    // Everything without its figures, or with others than it comes to now: refused before the grant.
    for (const other of [{ kind: "all" } as const, quotedAmount({ kind: "all" }, String(BigInt(quote.credits) - 1000n), quote.grant)])
      expect(await code(cmd.creditsWithdraw(W, A, TO, other, await credits(quote.grant.maxCredits, named(other))))).toBe("credits.quote_changed");
    const outcome = await cmd.creditsWithdraw(W, A, TO, all(quote), await credits(quote.grant.maxCredits, named(all(quote))));
    expect(outcome).toMatchObject({ credits: quote.credits, expectedDuffs: quote.expectedDuffs, withdrawal: withdrawalId(1) });
    expect(BigInt(outcome.remainingCredits!)).toBe(balance - BigInt(quote.credits) - WITHDRAW_RULES.fee);
    expect((await cmd.identities(W))[0].balance).toBe(outcome.remainingCredits);
    expect(await cmd.creditsWithdrawals(W, A)).toMatchObject([{ id: withdrawalId(1), status: "queued", to: TO, credits: quote.credits }]);
  });

  it("refuses outside the range, past the balance, and to an address that is not Dash's", async () => {
    install("dashpay-registered");
    expect(await code(cmd.creditsWithdrawQuote(W, A, { kind: "credits", credits: "1000" }))).toBe("credits.withdrawal_out_of_range");
    expect(await code(cmd.creditsWithdrawQuote(W, A, { kind: "credits", credits: "50000000000001" }))).toBe("credits.withdrawal_out_of_range");
    expect(await code(cmd.creditsWithdrawQuote(W, A, { kind: "credits", credits: "184400000000" }))).toBe("platform.insufficient_credits");
    const amount = { kind: "credits", credits: "1000000000" } as const;
    expect(await code(cmd.creditsWithdraw(W, A, "Xmainnet", amount, await credits("1", named(amount, "Xmainnet"))))).toBe("invalid_argument");
    install("dashpay-low-credits");
    expect(await code(cmd.creditsWithdrawQuote(W, A, { kind: "all" }))).toBe("platform.insufficient_credits");
  });

  it("an unanswered broadcast: unknown when its document is not found, landed when it is", async () => {
    install("dashpay-withdraw-lost");
    const q = await cmd.creditsWithdrawQuote(W, A, { kind: "all" });
    expect(await code(cmd.creditsWithdraw(W, A, TO, all(q), await credits(q.grant.maxCredits, named(all(q)))))).toBe("platform.broadcast_unknown");
    install("dashpay-withdraw-landed");
    const landed = await cmd.creditsWithdraw(W, A, TO, all(q), await credits(q.grant.maxCredits, named(all(q))));
    expect(landed.remainingCredits).toBeNull();
  });

  it("the withdrawals scenario lists one document per status, newest first", async () => {
    install("dashpay-withdrawals");
    const list = await cmd.creditsWithdrawals(W, A);
    expect(list.map((w) => w.status)).toEqual(["queued", "expired", "complete", "failed"]);
    expect(list.map((w) => w.updatedAt)).toEqual([...list.map((w) => w.updatedAt)].sort((a, b) => b! - a!));
  });
});

describe("credits top-up from Platform (C-routes D-C3)", () => {
  const credits = (c: string) => ({ kind: "credits" as const, credits: c });
  const fromPlatformGrant = async (maxCredits: string) => (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits }, W, { kind: "passphrase", passphrase: "demo" })).id;

  it("quotes with the fee band on input 0, pays under the quote's grant, and debits the addresses", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    const first = [...p.addresses].sort((a, b) => (a.address < b.address ? -1 : 1))[0];
    const quote = await cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000"));
    // The debit the grant covers: the claim and the top-up's fee bound for one input (61,500,000).
    expect(quote).toEqual({ credits: "1000000000", feeCredits: "1000000", debitCredits: "1061500000", inputs: [{ address: first.address, credits: "1000000000" }], grant: { maxDuffs: 0, maxCredits: "1061500000" } });
    expect(await code(cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant("1")))).toBe("platform.grant_exceeded");
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant(quote.grant.maxCredits));
    expect([out.state, out.mayLand, out.feeCredits]).toEqual(["done", false, "1000000"]);
    expect(out.balance).not.toBeNull();
    expect(p.addresses.find((a) => a.address === first.address)?.credits).toBe(String(BigInt(first.credits) - 1_001_000_000n));
    expect(p.activity[0]).toMatchObject({ kind: "toIdentity", state: "done", to: A, credits: "1001000000" });
  });

  it("a two-input Max keeps the two-input fee bound on input 0 and takes no more than the addresses hold", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.addresses = [
      { address: "tdash1" + "a".repeat(56), credits: "100000000" },
      { address: "tdash1" + "b".repeat(56), credits: "100000000" },
    ];
    const quote = await cmd.creditsTopUpFromPlatformQuote(W, A, { kind: "all" });
    expect(quote.feeCredits).toBe("1500000");
    // Input 0 keeps the two-input bound (93,000,000), above the band of three fees.
    expect(quote.credits).toBe(String(200_000_000n - 93_000_000n));
    expect(quote.debitCredits).toBe("200000000");
    expect(quote.inputs).toHaveLength(2);
    expect(quote.inputs[0].address).toBe(p.addresses[0].address);
  });

  it("a skipped first candidate keeps the fee bound on the address that becomes input 0", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.addresses = [
      { address: "tdash1" + "a".repeat(56), credits: "1000000" },
      { address: "tdash1" + "b".repeat(56), credits: "100000000" },
      { address: "tdash1" + "c".repeat(56), credits: "100000000" },
    ];
    const quote = await cmd.creditsTopUpFromPlatformQuote(W, A, credits("8000000"));
    expect(quote.inputs[0].address).toBe(p.addresses[1].address);
    expect(BigInt(p.addresses[1].credits) - BigInt(quote.inputs[0].credits)).toBeGreaterThanOrEqual(BigInt(quote.debitCredits) - BigInt(quote.credits));
  });

  it("refuses a top-up whose fee input changed since its quote, its grant unused, and pays the new quote", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    const quote = await cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000"));
    const g = await fromPlatformGrant("40000000000");
    // An address before input 0 is funded: the plan's input 0 moves.
    const before = "tdash1" + "0".repeat(56);
    p.addresses = [...p.addresses, { address: before, credits: "20000000000" }];
    expect(await code(cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), quote.inputs[0], g))).toBe("credits.quote_changed");
    expect(fx.world.grants.find((x) => x.grant.id === g)?.used).toBe(false);
    expect(p.activity.some((a) => a.kind === "toIdentity")).toBe(false);
    const again = await cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000"));
    expect(again.inputs[0].address).toBe(before);
    expect((await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), again.inputs[0], g)).state).toBe("done");
  });

  it("refuses below the minimum, past what input 0 keeps, in a build that keeps the addresses off on mainnet, and while a move holds the addresses", async () => {
    const fx = install("dashpay-registered");
    expect(await code(cmd.creditsTopUpFromPlatformQuote(W, A, credits("199999")))).toBe("credits.send_out_of_range");
    expect(await code(cmd.creditsTopUpFromPlatformQuote(W, A, credits("39998000000")))).toBe("platform.insufficient_credits");
    // Max: what the two inputs hold less what input 0 keeps, the two-input fee bound (93,000,000).
    expect((await cmd.creditsTopUpFromPlatformQuote(W, A, { kind: "all" })).credits).toBe("39907000000");
    fx.world.pending.platform!.nextTopUp = "pending";
    const g = await fromPlatformGrant("40000000000");
    expect((await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, g)).state).toBe("pending");
    expect(await code(cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000")))).toBe("credits.move_pending");
    fx.world.pending.platform!.nextTopUp = "done";
    fx.world.pending.platform!.activity = fx.world.pending.platform!.activity.filter((a) => a.kind !== "toIdentity");
    // Below address funds, the quote and the top-up are refused, the grant unused.
    const q = await cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000"));
    fx.world.pending.platform!.sendsActive = false;
    const off = await fromPlatformGrant("40000000000");
    expect(await code(cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), q.inputs[0], off))).toBe("platform.feature_off");
    expect(fx.world.grants.find((x) => x.grant.id === off)?.used).toBe(false);
    expect(await code(cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000")))).toBe("platform.feature_off");
    fx.world.pending.platform!.sendsActive = true;
    // On mainnet as on test networks; a build that keeps the addresses' paths off refuses it there.
    fx.world.launch.network = { kind: "mainnet", dirName: "mainnet", unitName: "DASH" };
    expect((await cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000"))).credits).toBe("1000000000");
    fx.world.addressSendsOff = true;
    expect(await code(cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000")))).toBe("platform.feature_off");
  });

  it("a held top-up is freed by Move to Dash wallet: the exit executes, the top-up can no longer", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.nextTopUp = "held";
    const quoteInputs = (await cmd.creditsTopUpFromPlatformQuote(W, A, credits("1000000000"))).inputs.map((i) => i.address);
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant("40000000000"));
    expect([out.state, out.mayLand]).toEqual(["failed", true]);
    const move = await cmd.platformMoveToCoreQuote(W, { kind: "all" });
    expect(move.exitOf).toBe(out.id);
    const g = (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: move.credits }, W, { kind: "passphrase", passphrase: "demo" })).id;
    const others = p.addresses.filter((a) => a.address !== quoteInputs[0]);
    expect(others.length).toBeGreaterThan(0);
    expect(move.credits).toBe(p.addresses.find((a) => a.address === quoteInputs[0])!.credits);
    expect((await cmd.platformMoveToCore(W, quotedAmount({ kind: "all" }, move.withdrawalCredits, move.grant), move.to, move.exitOf, g, null, "own")).state).toBe("done");
    expect(p.activity.find((a) => a.id === out.id)).toMatchObject({ state: "failed", mayLand: false });
    // The exit took the top-up's inputs only.
    expect(p.addresses).toEqual(others);
  });

  it("the exit of a top-up that settled since its quote is refused, and moves nothing", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.nextTopUp = "held";
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant("40000000000"));
    const move = await cmd.platformMoveToCoreQuote(W, { kind: "all" });
    const g = (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: move.credits }, W, { kind: "passphrase", passphrase: "demo" })).id;
    p.activity = p.activity.map((a) => (a.id === out.id ? { ...a, state: "done" as const, mayLand: false } : a));
    const before = [...p.addresses];
    await expect(cmd.platformMoveToCore(W, quotedAmount({ kind: "all" }, move.withdrawalCredits, move.grant), move.to, move.exitOf, g, null, "own")).rejects.toMatchObject({ code: "credits.quote_changed" });
    expect(p.addresses).toEqual(before);
    expect(p.activity.some((a) => a.kind === "moveToCore")).toBe(false);
  });

  it("an exit moves its quoted amount, or nothing once its inputs no longer carry it", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.nextTopUp = "held";
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant("40000000000"));
    const move = await cmd.platformMoveToCoreQuote(W, { kind: "all" });
    const exact = credits(move.withdrawalCredits);
    const grant = async () => (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: move.credits }, W, { kind: "passphrase", passphrase: "demo" })).id;
    const inputs = p.heldInputs![out.id];
    const before = p.addresses;
    p.addresses = p.addresses.map((a) => (inputs.includes(a.address) ? { ...a, credits: String(BigInt(a.credits) / 2n) } : a));
    const g = await grant();
    await expect(cmd.platformMoveToCore(W, exact, move.to, move.exitOf, g, null, "own")).rejects.toMatchObject({ code: "credits.quote_changed" });
    expect(fx.world.grants.find((x) => x.grant.id === g)?.used).toBe(false);
    expect(p.activity.some((a) => a.kind === "moveToCore")).toBe(false);
    p.addresses = before;
    const moved = await cmd.platformMoveToCore(W, exact, move.to, move.exitOf, g, null, "own");
    expect(moved.state).toBe("done");
    expect([moved.credits, moved.expectedDuffs]).toEqual([move.credits, move.expectedDuffs]);
  });

  it("an exit its held top-up beat lands that top-up: the identity gets its credits, input 0 keeps the rest less the fee", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.nextTopUp = "held";
    const before = BigInt((await cmd.identities(W))[0].balance!);
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant("40000000000"));
    const [input0] = p.heldTopUps![out.id].inputs;
    const kept = BigInt(p.addresses.find((a) => a.address === input0.address)!.credits) - 1_000_000_000n - FROM_PLATFORM_RULES.fee;
    const move = await cmd.platformMoveToCoreQuote(W, { kind: "all" });
    const g = (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: move.credits }, W, { kind: "passphrase", passphrase: "demo" })).id;
    p.nextMove = "lost";
    expect((await cmd.platformMoveToCore(W, quotedAmount({ kind: "all" }, move.withdrawalCredits, move.grant), move.to, move.exitOf, g, null, "own")).state).toBe("failed");
    expect(p.activity.find((a) => a.id === out.id)).toMatchObject({ state: "done", mayLand: false, credits: String(1_000_000_000n + FROM_PLATFORM_RULES.fee), feeCredits: String(FROM_PLATFORM_RULES.fee) });
    expect(BigInt((await cmd.identities(W))[0].balance!)).toBe(before + 1_000_000_000n);
    expect(p.addresses.find((a) => a.address === input0.address)?.credits).toBe(String(kept));
  });

  it("an exit amount fewer of a two-input top-up's inputs carry is refused at the quote", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.nextTopUp = "held";
    const [first] = [...p.addresses].sort((a, b) => (a.address < b.address ? -1 : 1));
    const amount = BigInt(first.credits) - FROM_PLATFORM_RULES.band + 1_000_000_000n;
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits(String(amount)), null, await fromPlatformGrant("40000000000"));
    expect(p.heldInputs![out.id]).toHaveLength(2);
    expect(await code(cmd.platformMoveToCoreQuote(W, credits("100000000")))).toBe("credits.move_pending");
    expect((await cmd.platformMoveToCoreQuote(W, { kind: "all" })).exitOf).toBe(out.id);
  });

  it("a pending exit leaves the held top-up able to land", async () => {
    const fx = install("dashpay-registered");
    const p = fx.world.pending.platform!;
    p.nextTopUp = "held";
    const out = await cmd.creditsTopUpFromPlatform(W, A, credits("1000000000"), null, await fromPlatformGrant("40000000000"));
    p.nextMove = "pending";
    const move = await cmd.platformMoveToCoreQuote(W, { kind: "all" });
    const g = (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: move.credits }, W, { kind: "passphrase", passphrase: "demo" })).id;
    expect((await cmd.platformMoveToCore(W, quotedAmount({ kind: "all" }, move.withdrawalCredits, move.grant), move.to, move.exitOf, g, null, "own")).state).toBe("pending");
    expect(p.activity.find((a) => a.id === out.id)).toMatchObject({ state: "failed", mayLand: true });
  });
});
