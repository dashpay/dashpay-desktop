// The two-step payment in the fixture, through IpcBackend as Pay calls it: the quote's fee sides,
// step 1 under its grant, one open route at a time, finish only once ready, cancel and dismiss.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { listen } from "@tauri-apps/api/event";
import { ENGINE_EVENT, type AppEvent } from "../api/generated/commands";
import { IpcBackend } from "../api/tauri";
import { installFixture, type FixtureHandle } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W, type ScenarioName } from "./scenarios";
import { ROUTE_STEP2_FEE } from "./sendRoute";

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

let fixture: FixtureHandle;
let backend: IpcBackend;
const install = (scenario: ScenarioName) => {
  fixture = installFixture({ scenario });
  backend = new IpcBackend("fixture");
};
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  const stored = new Map<string, string>();
  vi.stubGlobal("sessionStorage", { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => stored.set(k, v), removeItem: (k: string) => stored.delete(k) });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const passphrase = { kind: "passphrase" as const, passphrase: FIXTURE_PASSPHRASE };
const refusal = (reason: string) => expect.objectContaining({ code: "send.route_refused", data: { kind: "reason", reason } });

describe("fixture two-step payment", () => {
  it("hands a refusal that came while the answer was held to its caller alone", async () => {
    install("two-step-unknown");
    const stray = vi.fn();
    process.on("unhandledRejection", stray);
    try {
      const release = fixture.hold("send_route_cancel");
      const cancelled = backend.sendRouteCancel(W, "route-1", "another").catch((e: unknown) => e);
      await new Promise((later) => setTimeout(later, 20));
      release();
      expect(await cancelled).toEqual(refusal("unsure"));
      expect(stray).not.toHaveBeenCalled();
    } finally {
      process.off("unhandledRejection", stray);
    }
  });

  it("pays a started payment a moment later as the engine does, with its history event, and leaves a seeded one as it is", async () => {
    vi.useFakeTimers();
    try {
      install("funded");
      const events: string[] = [];
      await listen<AppEvent>(ENGINE_EVENT, (e) => events.push(e.payload.kind));
      const q = await backend.sendRouteQuote(W, "shielded", PAYEE, 10_000_000);
      const grant = await backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: q.grant.maxCredits }, W, passphrase);
      const approval = await backend.authorize({ kind: "payment", maxDuffs: 10_000_000 + ROUTE_STEP2_FEE, to: { kind: "address", address: PAYEE, amountDuffs: 10_000_000, receivedDuffs: null } }, W, passphrase);
      const started = await backend.sendRouteStart(W, "shielded", PAYEE, 10_000_000, q.step1Credits, approval.id, grant.id, false, []);
      expect(started).toMatchObject({ state: { kind: "moving" }, auto: { kind: "armed" } });
      const first = (await backend.sendRoutes(W))![0];
      expect(first.state.kind).toBe("moving");
      await vi.advanceTimersByTimeAsync(5_000);
      const paid = (await backend.sendRoutes(W))![0];
      expect(paid).toMatchObject({ id: started.id, state: { kind: "sent" }, auto: { kind: "off" } });
      // A read handed out earlier keeps saying what it said.
      expect(first.state.kind).toBe("moving");
      expect(events).toContain("historyChanged");
      expect(fixture.payRoute(started.id)).toBe(false);

      install("two-step-moving");
      await vi.advanceTimersByTimeAsync(5_000);
      expect((await backend.sendRoutes(W))![0].state.kind).toBe("moving");
      expect(fixture.payRoute("route-1")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a started payment on its way until it is paid by hand when the scenario says so", async () => {
    vi.useFakeTimers();
    try {
      install("funded");
      fixture.world.sendRoutePaysAfterMs = null;
      const q = await backend.sendRouteQuote(W, "platform", PAYEE, 10_000_000);
      const grant = await backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: q.grant.maxCredits }, W, passphrase);
      const approval = await backend.authorize({ kind: "payment", maxDuffs: 10_000_000 + ROUTE_STEP2_FEE, to: { kind: "address", address: PAYEE, amountDuffs: 10_000_000, receivedDuffs: null } }, W, passphrase);
      const started = await backend.sendRouteStart(W, "platform", PAYEE, 10_000_000, q.step1Credits, approval.id, grant.id, false, []);
      await vi.advanceTimersByTimeAsync(60_000);
      expect((await backend.sendRoutes(W))![0].state.kind).toBe("moving");
      expect(fixture.payRoute(started.id)).toBe(true);
      expect((await backend.sendRoutes(W))![0].state.kind).toBe("sent");
    } finally {
      vi.useRealTimers();
    }
  });

  it("quotes step 1 to cover the amount and step 2's fee, the recipient getting exactly the amount", async () => {
    install("funded");
    const q = await backend.sendRouteQuote(W, "platform", PAYEE, 10_000_000);
    expect(q).toMatchObject({ source: "platform", recipient: PAYEE, amountDuffs: 10_000_000, step2FeeDuffs: ROUTE_STEP2_FEE, grant: { maxDuffs: 0, maxCredits: q.step1Credits } });
    expect(q.step1ExpectedDuffs).toBeGreaterThanOrEqual(10_000_000 + ROUTE_STEP2_FEE);
    expect(q.leftOverDuffs).toBe(q.step1ExpectedDuffs - 10_000_000 - ROUTE_STEP2_FEE);
  });

  it("starts step 1 under a platformOp grant, then holds a second route while it is open", async () => {
    install("funded");
    const before = fixture.world.pending.platform!.activity.length;
    const q = await backend.sendRouteQuote(W, "platform", PAYEE, 10_000_000);
    const grant = await backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: q.grant.maxCredits }, W, passphrase);
    const approval = await backend.authorize({ kind: "payment", maxDuffs: 10_000_000 + ROUTE_STEP2_FEE, to: { kind: "address", address: PAYEE, amountDuffs: 10_000_000, receivedDuffs: null } }, W, passphrase);
    const v = await backend.sendRouteStart(W, "platform", PAYEE, 10_000_000, q.step1Credits, approval.id, grant.id, false, []);
    expect(v).toMatchObject({ recipient: PAYEE, amountDuffs: 10_000_000, state: { kind: "moving" } });
    expect(fixture.world.pending.platform!.activity.length).toBe(before + 1);
    expect(await backend.sendRoutes(W)).toEqual([v]);
    const again = await backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: q.grant.maxCredits }, W, passphrase);
    await expect(backend.sendRouteStart(W, "platform", PAYEE, 10_000_000, q.step1Credits, approval.id, again.id, false, [])).rejects.toEqual(refusal("open"));
    // Step 2 waits for step 1's funds.
    const spend = await backend.authorize({ kind: "spend", maxDuffs: 20_000_000 }, W, passphrase);
    await expect(backend.sendRouteFinish(W, v.id, spend.id, [])).rejects.toEqual(refusal("moving"));
  });

  it("refuses a start whose step 1 now costs more than was confirmed", async () => {
    install("funded");
    const q = await backend.sendRouteQuote(W, "platform", PAYEE, 10_000_000);
    const grant = await backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: q.grant.maxCredits }, W, passphrase);
    const less = String(BigInt(q.step1Credits) - 1n);
    await expect(backend.sendRouteStart(W, "platform", PAYEE, 10_000_000, less, "unused", grant.id, false, [])).rejects.toEqual(refusal("changed"));
    expect(await backend.sendRoutes(W)).toEqual([]);
  });

  it("finishes a ready route once, then lets it be dismissed", async () => {
    install("two-step-ready");
    const [v] = (await backend.sendRoutes(W))!;
    expect(v.state).toEqual({ kind: "ready" });
    await expect(backend.sendRouteDismiss(W, v.id)).rejects.toEqual(refusal("open"));
    const spend = await backend.authorize({ kind: "payment", maxDuffs: v.amountDuffs + ROUTE_STEP2_FEE, to: { kind: "address", address: v.recipient, amountDuffs: v.amountDuffs, receivedDuffs: null } }, W, passphrase);
    const sent = await backend.sendRouteFinish(W, v.id, spend.id, []);
    expect(sent.state.kind).toBe("sent");
    const second = await backend.authorize({ kind: "payment", maxDuffs: v.amountDuffs + ROUTE_STEP2_FEE, to: { kind: "address", address: v.recipient, amountDuffs: v.amountDuffs, receivedDuffs: null } }, W, passphrase);
    await expect(backend.sendRouteFinish(W, v.id, second.id, [])).rejects.toEqual(refusal("sent"));
    await expect(backend.sendRouteCancel(W, v.id, null)).rejects.toEqual(refusal("sent"));
    await backend.sendRouteDismiss(W, v.id);
    expect(await backend.sendRoutes(W)).toEqual([]);
  });

  it("cancels a route whose funds moved: they stay in the Dash wallet", async () => {
    install("two-step-moving");
    const [v] = (await backend.sendRoutes(W))!;
    expect(await backend.sendRouteCancel(W, v.id, null)).toMatchObject({ state: { kind: "cancelled", moved: true } });
  });
});

describe("fixture payment without an answer", () => {
  it("is cancelled only for the transaction the user was asked about, and resumed to sent", async () => {
    install("two-step-unknown");
    const [v] = (await backend.sendRoutes(W))!;
    if (v.state.kind !== "unknown") throw new Error(v.state.kind);
    await expect(backend.sendRouteCancel(W, v.id, null)).rejects.toEqual(refusal("unsure"));
    expect((await backend.sendRoutes(W))![0].state.kind).toBe("unknown");
    expect((await backend.sendRouteResume(W, v.id)).state.kind).toBe("sending");
    await vi.waitFor(async () => expect((await backend.sendRoutes(W))![0].state.kind).toBe("sent"));
    install("two-step-unknown");
    expect(await backend.sendRouteCancel(W, v.id, v.state.txid)).toMatchObject({ state: { kind: "cancelled", moved: true } });
  });
});

describe("fixture coin control to a Shielded address", () => {
  const TO = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
  const AMOUNT = 1_000_000;
  const spendable = async () => (await backend.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null })).filter((u) => u.spendable && u.confirmations > 0 && !u.coinjoinDenominated);

  it("quotes from the chosen coins alone and binds the plan to them", async () => {
    install("shielded-empty");
    const [first, second] = await spendable();
    const any = await backend.shieldPaymentQuote(W, TO, AMOUNT, null);
    const one = await backend.shieldPaymentQuote(W, TO, AMOUNT, [first.outpoint]);
    const other = await backend.shieldPaymentQuote(W, TO, AMOUNT, [second.outpoint]);
    const both = await backend.shieldPaymentQuote(W, TO, AMOUNT, [second.outpoint, first.outpoint, second.outpoint]);
    expect(new Set([any.paymentPlan, one.paymentPlan, other.paymentPlan, both.paymentPlan]).size).toBe(4);
    expect(both.paymentPlan).toBe((await backend.shieldPaymentQuote(W, TO, AMOUNT, [first.outpoint, second.outpoint])).paymentPlan);
    expect(one.duffs).toBe(any.duffs);
    // One of them pays it; an amount neither pays alone takes both.
    expect(both.feeDuffs).toBe(one.feeDuffs);
    const more = Math.max(first.amount, second.amount) + 1_000_000;
    expect((await backend.shieldPaymentQuote(W, TO, more, [first.outpoint, second.outpoint])).feeDuffs).toBeGreaterThan(one.feeDuffs);
    expect(one.totalDuffs).toBe(one.duffs + one.feeDuffs);
  });

  it("refuses chosen coins that hold too little or cannot fund a lock, whatever else the wallet holds", async () => {
    install("shielded-empty");
    const [first] = await spendable();
    await expect(backend.shieldPaymentQuote(W, TO, first.amount, [first.outpoint])).rejects.toMatchObject({
      code: "shielded.funding_insufficient",
      data: { kind: "duffs", available: first.amount },
    });
    await expect(backend.shieldPaymentQuote(W, TO, AMOUNT, [first.outpoint, { txid: "00".repeat(32), vout: 0 }])).rejects.toMatchObject({ code: "shielded.coins_locked" });
    await backend.lockOutpoints(W, [first.outpoint]);
    await expect(backend.shieldPaymentQuote(W, TO, AMOUNT, [first.outpoint])).rejects.toMatchObject({ code: "shielded.coins_locked" });
  });

  it("quotes an automatic Shielded payment from the free coin alone beside a held coin", async () => {
    install("shielded-empty");
    const { world } = fixture;
    const [first, second] = await spendable();
    const quote = (amount = AMOUNT) => backend.shieldPaymentQuote(W, TO, amount, null);
    world.wallets[0].coins = [first, second];
    await expect(quote(first.amount)).resolves.toBeTruthy();
    for (const hold of [{ userLocked: true }, { reserved: true }]) {
      const held = { ...second, ...hold, spendable: false };
      world.wallets[0].coins = [first, held];
      await expect(quote()).resolves.toBeTruthy();
      await expect(quote(first.amount)).rejects.toMatchObject({
        code: "shielded.funding_insufficient",
        data: { available: first.amount, held: second.amount, heldReason: "userLocked" in hold ? "userLocked" : "reserved" },
      });
      Object.assign(held, { coinjoinDenominated: true, coinjoinRounds: 4 });
      await expect(quote()).resolves.toBeTruthy();
      world.coinjoin.restoredOutpoints = [`${second.outpoint.txid}:${second.outpoint.vout}`];
      await expect(quote()).resolves.toBeTruthy();
      world.coinjoin.restoredOutpoints = undefined;
    }
  });

  it("pays under the grant of the chosen quote, and not under another choice's", async () => {
    install("shielded-empty");
    const [first, second] = await spendable();
    const quote = await backend.shieldPaymentQuote(W, TO, AMOUNT, [first.outpoint]);
    const grant = async () => (await backend.authorize({ kind: "shieldPayment", maxDuffs: quote.totalDuffs, plan: quote.paymentPlan! }, W, passphrase)).id;
    await expect(backend.shieldPayment(W, TO, AMOUNT, await grant(), [second.outpoint], null)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    await expect(backend.shieldPayment(W, TO, AMOUNT, await grant(), null, null)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    expect((await backend.shieldPayment(W, TO, AMOUNT, await grant(), [first.outpoint], null)).state.kind).toBe("applied");
  });

  it("offers a username the Finish of the last open payment to them alone, and warns of the ones before", async () => {
    install("shielded-empty");
    const alice = { identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", username: "alice", dash: null };
    const open = (txid: string) => ({ txid, duffs: AMOUNT, proved: true, consumptionUnknown: true, recipient: TO, paymentPlan: `resume:${txid}`, recipientUser: { ...alice, displayName: null, avatarUrl: null } });
    fixture.world.pending.shielded!.pendingShields = [open("a1"), open("b2")];
    const states = async () => (await backend.earlierPayments(W, TO, alice)).map((p) => [p.txid, p.state]);
    expect(await states()).toEqual([["a1", "warn"], ["b2", "finish"]]);
    fixture.world.pending.shielded!.pendingShields = [open("a1")];
    expect(await states()).toEqual([["a1", "finish"]]);
  });

  it("says that they were paid since only of the payments before one that was recorded", async () => {
    install("shielded-empty");
    const pool = fixture.world.pending.shielded!;
    pool.pendingShields = [{ txid: "a1", duffs: AMOUNT, proved: true, consumptionUnknown: true, recipient: TO, paymentPlan: "resume:a1" }];
    pool.shield = "checking";
    const since = () => pool.pendingShields.map((p) => p.paidSince?.count ?? 0);
    const quote = await backend.shieldPaymentQuote(W, TO, AMOUNT, null);
    const pay = async (plan: string) => backend.shieldPayment(W, TO, AMOUNT, (await backend.authorize({ kind: "shieldPayment", maxDuffs: quote.totalDuffs, plan }, W, passphrase)).id, null, null, ["a1"]);
    await expect(pay("another")).rejects.toMatchObject({ code: "platform.grant_invalid" });
    expect(since()).toEqual([0]);
    await pay(quote.paymentPlan!);
    expect(since()).toEqual([1, 0]);
  });

  it("keeps the username a payment was sent to beside its pending lock and on its finished row, and refuses a malformed one", async () => {
    install("shielded-empty");
    const alice = { identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", username: "alice", dash: null };
    const pay = async (payee: typeof alice | null) => {
      const quote = await backend.shieldPaymentQuote(W, TO, AMOUNT, null);
      const grant = (await backend.authorize({ kind: "shieldPayment", maxDuffs: quote.totalDuffs, plan: quote.paymentPlan! }, W, passphrase)).id;
      // Of each earlier one to that address the user was warned.
      const open = fixture.world.pending.shielded!.pendingShields.map((p) => p.txid);
      return backend.shieldPayment(W, TO, AMOUNT, grant, null, payee, open);
    };
    const pool = fixture.world.pending.shielded!;
    pool.shield = "checking";
    const pending = await pay(alice);
    const named = { identity: alice.identity, username: alice.username, displayName: null, avatarUrl: null };
    expect((await backend.shieldedStatus(W))?.pendingShields.find((p) => p.txid === pending.txid)).toMatchObject({ recipient: TO, recipientUser: named });
    const plain = await pay(null);
    expect((await backend.shieldedStatus(W))?.pendingShields.find((p) => p.txid === plain.txid)?.recipientUser).toBeUndefined();
    await expect(pay({ ...alice, username: "a".repeat(64) })).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(pay({ ...alice, identity: "not an identity" })).rejects.toMatchObject({ code: "invalid_argument" });
    pool.shield = "applied";
    // A username waits for the Finish of the last one to them.
    await expect(pay(alice)).rejects.toMatchObject({ code: "shielded.earlier_open" });
    pool.pendingShields = [];
    expect((await pay(alice)).state.kind).toBe("applied");
    const row = (await backend.shieldedHistory(W, 0, 50))?.find((r) => r.paidFromCore && r.contact);
    expect(row).toMatchObject({ kind: "sent", paidFromCore: true, counterparty: TO, contact: named });
  });
});
