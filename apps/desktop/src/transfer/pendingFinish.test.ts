import { afterEach, describe, expect, it, vi } from "vitest";
import type { PendingPlatformFund, PendingShield, PlatformFundOutcome, ShieldOutcome } from "../api/generated/types";
import { forgetShieldMoves, shieldArrivals } from "../shielded/arrivals";
import type { QuietFinish } from "../shielded/flow";
import { inFlightDuffs, LATE_MS, listedInFlight, MAX_TRIES, NEEDS_USER_RECHECK_MS, PendingFinisher, pendingFinisherFor, resetPendingFinishers, RETRY_MS, type PendingInputs, type QuietFinisher, type SeenStore } from "./pendingFinish";

const appError = (code: string) => Object.assign(new Error(code), { code, data: null, __appError: true });

function fakeFlow<T>(answer: (txid: string) => QuietFinish<T>) {
  const flow = {
    quietBlocked: false,
    calls: [] as string[],
    finishQuietly: vi.fn(async (txid: string) => {
      flow.calls.push(txid);
      return answer(txid);
    }),
  };
  return flow satisfies QuietFinisher<T>;
}

const applied: QuietFinish<ShieldOutcome> = { kind: "ran", outcome: { txid: "a", state: { kind: "applied", balance: "1" } } };
const fundApplied: QuietFinish<PlatformFundOutcome> = { kind: "ran", outcome: { txid: "f", state: { kind: "applied", credits: "1" } } as PlatformFundOutcome };
const shield = (o: Partial<PendingShield> = {}): PendingShield => ({ txid: "a", duffs: 100_000_000, proved: true, consumptionUnknown: false, ...o });
const fund = (o: Partial<PendingPlatformFund> = {}): PendingPlatformFund => ({ txid: "f", duffs: 50_000_000, proved: true, consumptionUnknown: false, state: "ready", ...o });

const made: PendingFinisher[] = [];
afterEach(() => {
  for (const f of made.splice(0)) f.dispose();
  vi.useRealTimers();
});

function memoryStore(seen: Record<string, number> = {}): SeenStore & { seen: Record<string, number> } {
  return { seen, load: () => ({ ...seen }), save: (s) => Object.assign(seen, s) };
}

function setup(shieldAnswer: (txid: string) => QuietFinish<ShieldOutcome> = () => applied, fundAnswer: (txid: string) => QuietFinish<PlatformFundOutcome> = () => fundApplied, store: SeenStore = memoryStore()) {
  let now = 1_000_000;
  const shielded = fakeFlow(shieldAnswer);
  const platform = fakeFlow(fundAnswer);
  const finisher = new PendingFinisher({ shielded, platform }, () => now, store);
  made.push(finisher);
  const update = async (i: Partial<PendingInputs>) => {
    finisher.update({ shields: [], funds: [], shieldReady: true, ...i });
    await vi.waitFor(() => undefined);
    await new Promise((r) => setTimeout(r, 0));
  };
  return { finisher, shielded, platform, update, advance: (ms: number) => (now += ms) };
}

describe("a payment nothing confirms", () => {
  it("is unconfirmed, whatever else its lock says, and never tried or counted as the wallet's", async () => {
    const { finisher, shielded } = setup();
    const used = shield({ used: true, consumptionUnknown: false, recipient: "tdash1z" });
    finisher.update({ shields: [used], funds: [], shieldReady: true });
    await Promise.resolve();
    expect(finisher.transfers.map((p) => p.state)).toEqual(["unconfirmed"]);
    expect(shielded.calls).toEqual([]);
    expect(inFlightDuffs(finisher.transfers, [])).toBe(0);
  });
});

describe("a pending transfer finishes by itself", () => {
  it("finishes a proved shield once Shielded is ready, with no button", async () => {
    const { shielded, update } = setup();
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
  });

  it("waits for the lock's proof, then finishes when a later read has it", async () => {
    const { shielded, update, finisher } = setup();
    await update({ shields: [shield({ proved: false })] });
    expect(shielded.calls).toEqual([]);
    expect(finisher.transfers.map((t) => t.state)).toEqual(["pending"]);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
  });

  it("waits while Shielded syncs, then finishes", async () => {
    const { shielded, update } = setup();
    await update({ shields: [shield()], shieldReady: false });
    expect(shielded.calls).toEqual([]);
    await update({ shields: [shield()], shieldReady: true });
    expect(shielded.calls).toEqual(["a"]);
  });

  it("finishes a proved add to Platform, never one still confirming", async () => {
    const { platform, update } = setup();
    await update({ funds: [fund({ txid: "c", proved: false, state: "confirming" })] });
    expect(platform.calls).toEqual([]);
    await update({ funds: [fund()] });
    expect(platform.calls).toEqual(["f"]);
  });

  it("resumes after a relaunch: a fresh finisher finishes what the engine still lists", async () => {
    const first = setup(() => ({ kind: "needsUser" }));
    await first.update({ shields: [shield()] });
    const relaunched = setup();
    await relaunched.update({ shields: [shield()] });
    expect(relaunched.shielded.calls).toEqual(["a"]);
  });
});

describe("safety", () => {
  it("never tries a lock whose apply may already have run (Checking): it asks for attention", async () => {
    const { shielded, update, finisher } = setup();
    await update({ shields: [shield({ consumptionUnknown: true })], funds: [fund({ consumptionUnknown: true, state: "checking" })] });
    expect(shielded.calls).toEqual([]);
    expect(finisher.transfers.map((t) => t.state)).toEqual(["checking", "checking"]);
  });

  it("never tries a lock again after a Checking outcome", async () => {
    const { shielded, update, advance } = setup(() => ({ kind: "ran", outcome: { txid: "a", state: { kind: "consumptionUnknown" } } }));
    await update({ shields: [shield()] });
    advance(RETRY_MS * 10);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
  });

  it("never asks for a credential: where the vault would ask, the transfer waits for the user", async () => {
    const { shielded, update, advance, finisher } = setup(() => ({ kind: "needsUser" }));
    await update({ shields: [shield()] });
    advance(RETRY_MS);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
    expect(finisher.transfers[0].state).toBe("needsUser");
  });

  it("checks again now and then whether the vault would now issue a grant (a signing window opened), spending no try", async () => {
    let answer: QuietFinish<ShieldOutcome> = { kind: "needsUser" };
    const { shielded, update, advance } = setup(() => answer);
    await update({ shields: [shield()] });
    for (let i = 0; i < MAX_TRIES + 1; i++) {
      advance(NEEDS_USER_RECHECK_MS);
      await update({ shields: [shield()] });
    }
    expect(shielded.calls).toHaveLength(MAX_TRIES + 2);
    answer = applied;
    advance(NEEDS_USER_RECHECK_MS);
    await update({ shields: [shield()] });
    expect(shielded.calls).toHaveLength(MAX_TRIES + 3);
  });

  it("shows a refusal as failed and never retries it by itself", async () => {
    const { shielded, update, advance, finisher } = setup(() => ({ kind: "ran", outcome: { txid: "a", state: { kind: "notApplied", error: "platform.trust_mismatch" } } }));
    await update({ shields: [shield()] });
    advance(RETRY_MS * 10);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
    expect(finisher.transfers[0]).toMatchObject({ state: "failed", error: "platform.trust_mismatch" });
  });

  it("never retries an unknown broadcast outcome", async () => {
    const { platform, update, advance, finisher } = setup(undefined, () => ({ kind: "refused", error: appError("platform.broadcast_unknown"), ran: true }));
    await update({ funds: [fund()] });
    advance(RETRY_MS * 10);
    await update({ funds: [fund()] });
    expect(platform.calls).toEqual(["f"]);
    expect(finisher.transfers[0].state).toBe("failed");
  });

  it("tries a lock still waiting for its proof again only after a pause, and at most a few times", async () => {
    const { shielded, update, advance } = setup(() => ({ kind: "ran", outcome: { txid: "a", state: { kind: "proofWaiting" } } }));
    await update({ shields: [shield()] });
    await update({ shields: [shield()] });
    expect(shielded.calls).toHaveLength(1);
    for (let i = 0; i < MAX_TRIES + 2; i++) {
      advance(RETRY_MS);
      await update({ shields: [shield()] });
    }
    expect(shielded.calls).toHaveLength(MAX_TRIES);
  });

  it("never runs while the flow runs another call (one lock is never applied twice at once)", async () => {
    const { shielded, update } = setup();
    shielded.quietBlocked = true;
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual([]);
  });

  it("runs one finish at a time", async () => {
    let release: () => void = () => undefined;
    const { shielded, platform, finisher } = setup();
    shielded.finishQuietly.mockImplementationOnce(() => new Promise((r) => (release = () => r(applied))));
    finisher.update({ shields: [shield()], funds: [fund()], shieldReady: true });
    finisher.update({ shields: [shield()], funds: [fund()], shieldReady: true });
    await new Promise((r) => setTimeout(r, 0));
    expect(shielded.finishQuietly).toHaveBeenCalledTimes(1);
    expect(platform.calls).toEqual([]);
    release();
    await vi.waitFor(() => expect(platform.calls).toEqual(["f"]));
  });

  it("never hides a transfer as pending forever: past its time it asks for attention", async () => {
    const { update, advance, finisher } = setup();
    await update({ shields: [shield({ proved: false })] });
    advance(LATE_MS);
    expect(finisher.transfers[0].state).toBe("late");
  });

  it("counts its time from when this device first saw it, across a restart", async () => {
    const store = memoryStore();
    const first = setup(undefined, undefined, store);
    await first.update({ shields: [shield({ proved: false })] });
    const relaunched = new PendingFinisher({ shielded: fakeFlow(() => applied), platform: fakeFlow(() => fundApplied) }, () => 1_000_000 + LATE_MS, store);
    made.push(relaunched);
    relaunched.update({ shields: [shield({ proved: false })], funds: [], shieldReady: true });
    expect(relaunched.transfers[0].state).toBe("late");
  });

  it("keeps what it knew when a list reads empty for a while (the engine loading its journal)", async () => {
    const { shielded, update, advance, finisher } = setup(() => ({ kind: "ran", outcome: { txid: "a", state: { kind: "notApplied", error: "x" } } }));
    await update({ shields: [shield()] });
    await update({ shields: [] });
    advance(RETRY_MS * 10);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
    expect(finisher.transfers[0].state).toBe("failed");
  });

  it("tries again when its time comes, with no new read (a refetch can hand back the same list)", async () => {
    vi.useFakeTimers();
    const shielded = fakeFlow<ShieldOutcome>(() => ({ kind: "ran", outcome: { txid: "a", state: { kind: "proofWaiting" } } }));
    const finisher = new PendingFinisher({ shielded, platform: fakeFlow(() => fundApplied) }, () => Date.now());
    made.push(finisher);
    const same = { shields: [shield()], funds: [], shieldReady: true };
    finisher.update(same);
    await vi.advanceTimersByTimeAsync(0);
    expect(shielded.calls).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(RETRY_MS);
    expect(shielded.calls).toHaveLength(2);
  });

  it("tells of each finish of a move into Shielded, its own and the user's: the amount before it, then what it came to", async () => {
    const told: string[] = [];
    let answer: QuietFinish<ShieldOutcome> = applied;
    const flow = fakeFlow<ShieldOutcome>(() => {
      // The list drops the lock before the call returns.
      finisher.update({ shields: [], funds: [], shieldReady: true });
      return answer;
    });
    const finisher: PendingFinisher = new PendingFinisher({ shielded: flow, platform: fakeFlow(() => fundApplied) }, () => 1, memoryStore(), (lock) => {
      told.push(`${lock.txid} ${lock.duffs} ${lock.waits} ${lock.checking}`);
      return (came) => told.push(`${lock.txid} ${came}`);
    });
    made.push(finisher);
    const list = async (...shields: PendingShield[]) => {
      finisher.update({ shields, funds: [fund()], shieldReady: true });
      await new Promise((r) => setTimeout(r, 0));
      return told.splice(0);
    };
    expect(await list(shield())).toEqual(["a 100000000 true false", "a applied"]);
    answer = { kind: "refused", error: appError("x"), ran: true };
    expect(await list(shield({ txid: "b" }))).toEqual(["b 100000000 true false", "b null"]);
    for (const [txid, state] of [["p", { kind: "proofWaiting" }], ["n", { kind: "notApplied", error: "x" }]] as const) {
      answer = { kind: "ran", outcome: { txid, state } };
      expect(await list(shield({ txid }))).toEqual([`${txid} 100000000 true false`, `${txid} ${state.kind}`]);
    }
    expect(await list(shield({ txid: "c", consumptionUnknown: true }), shield({ txid: "d", recipient: "tdash1z" }))).toEqual([]);
    await finisher.byUser("shielded", "d", async () => applied as never);
    await finisher.byUser("shielded", "c", async () => applied as never);
    expect(told).toEqual(["c 100000000 false true", "c applied"]);
  });

  it("the wallet's own finisher keeps each on its record, from before its call to after it", async () => {
    resetPendingFinishers();
    forgetShieldMoves();
    const kept = () => shieldArrivals("w").moves.map(({ txid, duffs, state }) => ({ txid, duffs, state }));
    const during: ReturnType<typeof kept>[] = [];
    const flow = fakeFlow<ShieldOutcome>(() => (during.push(kept()), applied));
    const finisher = pendingFinisherFor("w", { shielded: flow, platform: fakeFlow(() => fundApplied) });
    made.push(finisher);
    // 0.05 Dash, enough for a username with room for a fee it was not told.
    finisher.update({ shields: [shield({ duffs: 5_000_000 })], funds: [], shieldReady: true });
    await vi.waitFor(() => expect(kept()).toEqual([{ txid: "a", duffs: 4_700_000, state: "landed" }]));
    expect(during).toEqual([[{ txid: "a", duffs: 4_700_000, state: "running" }]]);
    resetPendingFinishers();
    forgetShieldMoves();
  });

  it("turns late when its time passes, with no new read", async () => {
    vi.useFakeTimers();
    const finisher = new PendingFinisher({ shielded: fakeFlow(() => applied), platform: fakeFlow(() => fundApplied) }, () => Date.now());
    made.push(finisher);
    const seen = vi.fn();
    finisher.subscribe(seen);
    finisher.update({ shields: [shield({ proved: false })], funds: [], shieldReady: true });
    seen.mockClear();
    await vi.advanceTimersByTimeAsync(LATE_MS);
    expect(seen).toHaveBeenCalled();
    expect(finisher.transfers[0].state).toBe("late");
  });

  it("a flow the user holds never starves the other flow's finish", async () => {
    const { shielded, platform, update } = setup();
    shielded.quietBlocked = true;
    await update({ shields: [shield()], funds: [fund()] });
    expect(shielded.calls).toEqual([]);
    expect(platform.calls).toEqual(["f"]);
  });

  it("keeps a failed manual try as failed, and never tries again by itself", async () => {
    const { shielded, update, advance, finisher } = setup(() => ({ kind: "needsUser" }));
    await update({ shields: [shield()] });
    await finisher.byUser("shielded", "a", async () => ({ kind: "refused", error: appError("platform.trust_mismatch"), ran: true }));
    expect(finisher.transfers[0].state).toBe("failed");
    advance(RETRY_MS * 10);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
  });

  it("never takes a refusal after the call ran for one that can pass later", async () => {
    const { shielded, update, advance, finisher } = setup(() => ({ kind: "refused", error: appError("platform.unavailable"), ran: true }));
    await update({ shields: [shield()] });
    advance(RETRY_MS * 10);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
    expect(finisher.transfers[0].state).toBe("failed");
  });

  it("keeps the tries when a list read fails (no reset into a retry loop)", async () => {
    const { shielded, update, advance } = setup(() => ({ kind: "ran", outcome: { txid: "a", state: { kind: "notApplied", error: "x" } } }));
    await update({ shields: [shield()] });
    await update({ shields: null });
    advance(RETRY_MS);
    await update({ shields: [shield()] });
    expect(shielded.calls).toEqual(["a"]);
  });

  it("shows no add this version can't finish, or Platform refused, as pending", async () => {
    const { update, finisher, platform } = setup();
    await update({ funds: [fund({ state: "tooSmall" }), fund({ txid: "u", state: "unsupported" }), fund({ txid: "r", state: "recoverable" }), fund({ txid: "n", state: "notActive" })] });
    expect(finisher.transfers).toEqual([]);
    expect(platform.calls).toEqual([]);
  });
});

describe("what Home's total keeps in flight", () => {
  const t = (state: "pending" | "needsUser" | "checking" | "failed" | "late", proved = true) => ({ duffs: 100, proved, state });
  it("keeps this device's proved locks in every state but checking", () => {
    expect(inFlightDuffs([t("pending"), t("needsUser"), t("late"), t("failed")], [])).toBe(400);
    expect(inFlightDuffs([t("checking")], [])).toBe(0);
  });
  it("leaves out a lock not proved yet: the Dash wallet still holds its coins", () => {
    expect(inFlightDuffs([t("pending", false), t("late", false)], [])).toBe(0);
  });
  it("keeps a restore's locks the chain shows ready or confirming, never one still being checked", () => {
    expect(inFlightDuffs([], [{ duffs: 7, state: "ready" }, { duffs: 5, state: "confirming" }, { duffs: 1_000, state: "checking" }])).toBe(12);
  });
  it("leaves out a Shielded payment to someone else, its recipient known or not", () => {
    expect(inFlightDuffs([{ ...t("pending"), recipient: "tdash1recipient" }, { ...t("needsUser"), recipientUnavailable: true }, t("pending")], [])).toBe(100);
  });
  it("counts the same from the lists themselves, for a wallet no finisher works for", () => {
    const shields = [shield({ txid: "a", duffs: 100, proved: true }), shield({ txid: "b", duffs: 10, proved: false }), shield({ txid: "c", duffs: 10, proved: true, consumptionUnknown: true }), shield({ txid: "d", duffs: 10, proved: true, recipient: "tdash1recipient" })];
    const funds = [fund({ txid: "e", duffs: 20, proved: true }), fund({ txid: "f", duffs: 10, proved: true, state: "recoverable" })];
    expect(listedInFlight(shields, funds, [{ duffs: 7, state: "ready" }])).toBe(127);
    expect(listedInFlight(null, undefined, [])).toBe(0);
  });
});
