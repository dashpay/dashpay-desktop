// The fixture's username registration (DP1-09) over the real IPC path: the start's refusals, a
// run step by step, a relaunch that keeps the row and drops the run, and a resume that sends no
// second asset lock; names from credits; the name checks; an invitation's claim (DP5-03 D17).

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import { coreRequest, invitationRequest, platformRequest, shieldedRequest } from "../dashpay/wizard";
import { IDENTITY } from "./dashpay";
import { installFixture, type FixtureHandle } from "./index";
import { checkUsername, NAME_CREDITS, NEW_IDENTITY } from "./registration";
import { FIXTURE_WALLET_ID, SCENARIO_NAMES, buildWorld, type ScenarioName } from "./scenarios";

const W = FIXTURE_WALLET_ID;
const LABEL = "alice-77";

/** A tab's sessionStorage, which `relaunch` writes and the next install reads. */
function fakeSession() {
  const items = new Map<string, string>();
  return {
    getItem: (k: string) => items.get(k) ?? null,
    setItem: (k: string, v: string) => void items.set(k, v),
    removeItem: (k: string) => void items.delete(k),
  };
}

beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("sessionStorage", fakeSession());
  vi.stubGlobal("location", { reload: () => undefined });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const install = (scenario: ScenarioName = "dashpay-no-identity"): FixtureHandle => installFixture({ scenario });

async function grant(maxDuffs = 3_041_201, maxCredits = "2000000000") {
  return (await cmd.authorize({ kind: "platformOp", maxDuffs, maxCredits }, W, { kind: "passphrase", passphrase: "demo" })).id;
}

const rowOf = async (draft: string) => (await cmd.registrations(W)).find((r) => r.draft === draft)!;

/** Quits and relaunches: the next install reads the world `relaunch` left. */
function relaunch(f: FixtureHandle): FixtureHandle {
  f.relaunch();
  clearMocks();
  return install();
}

describe("start_registration", () => {
  it("writes a funded row, broadcasts one asset lock and says so; the status is registering", async () => {
    const f = install();
    const quote = await cmd.registrationQuote(W, coreRequest(LABEL));
    expect(quote).toMatchObject({ contested: false, totalDuffs: 3_041_200, grant: { maxDuffs: 3_041_201 } });
    expect(quote.availableDuffs).toBeGreaterThan(quote.totalDuffs);
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    expect(await rowOf(draft)).toMatchObject({ phase: "fundingSent", label: LABEL, waiting: "instantSend", holdsKey: false, running: true, fundsCommitted: true });
    expect(f.world.dashpay.assetLocks).toBe(1);
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "registering", draft });
    expect((await cmd.leases()).filter((l) => l.flow === "registration")).toHaveLength(1);
  });

  it("funds a username from free coins while a different coin is locked", async () => {
    const f = install();
    const locked = f.world.wallets[0].coins.find((coin) => coin.spendable)!;
    locked.userLocked = true;
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    expect(draft).toBeTruthy();
    expect(locked.userLocked).toBe(true);
  });

  it("refuses before any row: a bad label, a small grant, too few coins, another registration", async () => {
    const f = install();
    await expect(cmd.startRegistration(W, coreRequest("a"), await grant())).rejects.toMatchObject({ code: "name.invalid", data: { rules: ["minLength"] } });
    await expect(cmd.startRegistration(W, coreRequest(LABEL), await grant(1))).rejects.toMatchObject({ code: "platform.grant_exceeded" });
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    await expect(cmd.startRegistration(W, coreRequest("bob-77"), await grant())).rejects.toMatchObject({ code: "registration.in_progress", data: { draft } });
    expect(f.world.dashpay.assetLocks).toBe(1);

    install("empty");
    await expect(cmd.startRegistration(W, coreRequest(LABEL), await grant())).rejects.toMatchObject({
      code: "registration.funding_insufficient",
      data: { kind: "duffs", needed: 3_041_200, available: 0 },
    });
    expect((await cmd.registrationQuote(W, coreRequest(LABEL))).availableDuffs).toBe(0);
  });

  it("gives no costs beside a masternode's coin that something unfinished holds, as the start then refuses", async () => {
    const w = install().world.wallets[0];
    const coin = w.coins.find((c) => c.spendable && c.coinjoinRounds === null)!;
    w.coins.push({ ...coin, amount: 100_000_000_000, outpoint: { ...coin.outpoint, vout: 88 }, reserved: true, spendable: false });
    await expect(cmd.registrationQuote(W, coreRequest(LABEL))).rejects.toMatchObject({ code: "registration.coins_locked" });
    await expect(cmd.startRegistration(W, coreRequest(LABEL), await grant())).rejects.toMatchObject({ code: "registration.coins_locked" });
    expect(await cmd.registrationQuote(W, platformRequest(LABEL))).toBeTruthy();
  });

  it("starts past a registration whose funding is unknown only when told to", async () => {
    install("tools-stuck-funding");
    await expect(cmd.startRegistration(W, coreRequest(LABEL), await grant())).rejects.toMatchObject({ code: "registration.in_progress", data: { draft: "reg-1" } });
    const draft = await cmd.startRegistrationPastUnknownFunding(W, coreRequest(LABEL), await grant(), ["reg-1"]);
    expect(draft).not.toBe("reg-1");
  });
});

describe("a registration from the Platform balance (C-funding F4, F9, F10, F22)", () => {
  const FIRST = "tdash1kxk5g3wz9mqhz0pnr8x0a2nxzv3xwq7kp6yvr9h5q9u8fz4d7lqsr8a2cd";
  const credits = (f: FixtureHandle) => Object.fromEntries(f.world.pending.platform!.addresses.map((a) => [a.address, a.credits]));

  /** The quote, then a start under its grant. */
  async function start() {
    const q = await cmd.registrationQuote(W, platformRequest(LABEL));
    return cmd.startRegistration(W, platformRequest(LABEL, q.platform!), await grant(q.grant.maxDuffs, q.grant.maxCredits));
  }

  it("writes a row that commits nothing and sends no asset lock; its create debits the planned input once", async () => {
    const f = install();
    const before = credits(f);
    const draft = await start();
    expect(await rowOf(draft)).toMatchObject({ phase: "draft", fromPlatform: true, fundsCommitted: false, txid: null, running: true, label: LABEL });
    expect(f.world.dashpay.assetLocks).toBe(0);
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "registering", draft });
    const phases: string[] = [];
    let started: string | null = null;
    while (f.advanceRegistration(draft)) {
      phases.push((await rowOf(draft)).phase);
      started ??= f.world.dashpay.identities[0]?.balance ?? null;
    }
    expect(phases).toEqual(["keysPrepared", "identityRegistered", "nameRequested", "nameRegistered", "done"]);
    expect(await rowOf(draft)).toMatchObject({ identity: NEW_IDENTITY, fundsCommitted: true });
    // Input 0 gives the funding and the fee; the identity starts with the funding, which pays the name.
    expect(BigInt(credits(f)[FIRST])).toBe(BigInt(before[FIRST]) - NAME_CREDITS - 41_500_000n);
    expect(started).toBe(String(NAME_CREDITS));
    expect(f.world.dashpay.identities[0].balance).toBe("0");
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "ready", main: NEW_IDENTITY });
  });

  it("a voted name with an instant name beside it is priced with both and the vote's fund: quote, plan and resume agree", async () => {
    const f = install();
    const addresses = f.world.pending.platform!.addresses;
    f.world.pending.platform!.addresses = addresses.map((a, i) => (i === 0 ? { ...a, credits: "100000000000" } : a));
    const alone = await cmd.registrationQuote(W, platformRequest("alice"));
    const both = await cmd.registrationQuote(W, platformRequest("alice", undefined, "alice2"));
    expect(alone.writesCredits).toBe("22000000000");
    expect(both).toMatchObject({ contested: true, writesCredits: "24000000000", platform: { fundingCredits: "24000000000" } });
    const draft = await cmd.startRegistration(W, platformRequest("alice", both.platform!, "alice2"), await grant(0, both.grant.maxCredits));
    expect(String(f.world.dashpay.platformPlans![draft].funding)).toBe(both.platform!.fundingCredits);
    expect(await cmd.registrationResumeGrant(W, draft)).toEqual(both.grant);
    while ((await rowOf(draft)).phase !== "identityRegistered") f.advanceRegistration(draft);
    expect(await cmd.registrationResumeGrant(W, draft)).toEqual({ maxDuffs: 0, maxCredits: both.writesCredits });
  });

  it("F5: a grant with duffs, or one short of the debit, is refused before any row", async () => {
    install();
    const q = await cmd.registrationQuote(W, platformRequest(LABEL));
    const request = platformRequest(LABEL, q.platform!);
    await expect(cmd.startRegistration(W, request, await grant(1, q.grant.maxCredits))).rejects.toMatchObject({ code: "platform.grant_invalid" });
    await expect(cmd.startRegistration(W, request, await grant(0, "1"))).rejects.toMatchObject({ code: "platform.grant_exceeded" });
    expect(await cmd.registrations(W)).toEqual([]);
  });

  it("plans several addresses when none alone pays, and input 0 is the first above the reserve", async () => {
    const f = install();
    const [a, b] = f.world.pending.platform!.addresses;
    f.world.pending.platform!.addresses = [
      { ...a, credits: "1200000000" },
      { ...b, credits: "1200000000" },
    ];
    // Two inputs: input 0 keeps three fees for two (3 × 42,000,000); the grant covers the create's fee bound for
    // two inputs, and the name is paid out of the funding.
    const q = await cmd.registrationQuote(W, platformRequest(LABEL));
    expect(q.platform).toEqual({ fundingCredits: "2000000000", feeCredits: "42000000", feeReserveCredits: "513000000", debitCredits: "2513000000" });
    expect(q.grant).toEqual({ maxDuffs: 0, maxCredits: "2513000000" });
    const draft = await start();
    expect(f.world.dashpay.platformPlans![draft].inputs).toEqual([
      { address: a.address, claim: 1_074_000_000n },
      { address: b.address, claim: 926_000_000n },
    ]);
    f.advanceRegistration(draft);
    f.advanceRegistration(draft);
    expect(credits(f)).toEqual({ [a.address]: "84000000", [b.address]: "274000000" });
    // Dust first: input 0 is the next address, alone.
    clearMocks();
    const g = install();
    g.world.pending.platform!.addresses = [
      { ...a, credits: "50000000" },
      { ...b, credits: "3000000000" },
    ];
    expect((await cmd.registrationQuote(W, platformRequest(LABEL))).platform).toMatchObject({ fundingCredits: "2000000000", feeReserveCredits: "481500000" });
    // Too little in all: refused with the debit it needs.
    g.world.pending.platform!.addresses = [
      { ...a, credits: "1000000000" },
      { ...b, credits: "1000000000" },
    ];
    await expect(cmd.registrationQuote(W, platformRequest(LABEL))).rejects.toMatchObject({ code: "platform.insufficient_credits", data: { kind: "credits", needed: "2481500000" } });
    // Input 0 above one input's reserve but not two's: planned again from the next address, alone.
    g.world.pending.platform!.addresses = [
      { ...a, credits: "125000000" },
      { ...b, credits: "5000000000" },
    ];
    expect((await cmd.registrationQuote(W, platformRequest(LABEL))).platform).toEqual({
      fundingCredits: "2000000000",
      feeCredits: "41500000",
      feeReserveCredits: "481500000",
      debitCredits: "2481500000",
    });
  });

  it("an unknown answer waits and reads again; a held one parks, and Continue signs the stored plan once", async () => {
    const f = install();
    f.world.dashpay.platformCreates = ["unknown", "held"];
    const before = credits(f);
    const draft = await start();
    f.advanceRegistration(draft);
    f.advanceRegistration(draft);
    expect(await rowOf(draft)).toMatchObject({ phase: "keysPrepared", waiting: "paymentUnknown", running: true, fundsCommitted: true });
    await expect(cmd.discardRegistration(W, draft)).rejects.toMatchObject({ code: "invalid_argument" });
    // F9: the create holds the addresses; the next Platform quote names it.
    await expect(cmd.registrationQuote(W, platformRequest(LABEL))).rejects.toMatchObject({ code: "credits.move_pending", data: { kind: "artifact", artifact: draft } });
    f.advanceRegistration(draft);
    expect(await rowOf(draft)).toMatchObject({ phase: "keysPrepared", waiting: "paymentHeld", running: false });
    expect(f.advanceRegistration(draft)).toBe(false);
    expect(credits(f)).toEqual(before);
    const own = await cmd.registrationResumeGrant(W, draft);
    // The create alone: the name is paid out of the funding.
    expect(own).toEqual({ maxDuffs: 0, maxCredits: String(NAME_CREDITS + 481_500_000n) });
    await cmd.resumeRegistration(W, draft, await grant(0, own.maxCredits));
    f.advanceRegistration(draft);
    expect(await rowOf(draft)).toMatchObject({ phase: "identityRegistered", identity: NEW_IDENTITY });
    expect(BigInt(credits(f)[FIRST])).toBe(BigInt(before[FIRST]) - NAME_CREDITS - 41_500_000n);
  });

  it("F10: a create that fails in a block keeps the fee, clears the row with registration.refunded and frees the balance", async () => {
    const f = install();
    f.world.dashpay.platformCreates = ["paidFailure"];
    const before = credits(f);
    const draft = await start();
    f.advanceRegistration(draft);
    f.advanceRegistration(draft);
    expect(await rowOf(draft)).toMatchObject({
      phase: "failed",
      fundsCommitted: false,
      running: false,
      identity: null,
      failure: { code: "registration.refunded", retryable: false },
    });
    expect(f.advanceRegistration(draft)).toBe(false);
    expect(BigInt(credits(f)[FIRST])).toBe(BigInt(before[FIRST]) - 41_500_000n);
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "noIdentity", reason: null });
    // Nothing holds the addresses: the next Platform quote plans.
    expect((await cmd.registrationQuote(W, platformRequest(LABEL))).platform).not.toBeNull();
  });

  it("a re-plan that no longer gives the quoted numbers fails with registration.quote_changed and takes nothing", async () => {
    const f = install();
    f.world.dashpay.platformCreates = ["replanRefused"];
    const before = credits(f);
    const draft = await start();
    f.advanceRegistration(draft);
    f.advanceRegistration(draft);
    expect(await rowOf(draft)).toMatchObject({ phase: "failed", fundsCommitted: false, running: false, failure: { code: "registration.quote_changed", retryable: false } });
    expect(credits(f)).toEqual(before);
    await cmd.discardRegistration(W, draft);
    expect((await cmd.registrationQuote(W, platformRequest(LABEL))).platform).not.toBeNull();
  });
});

describe("a run, step by step", () => {
  it("non-contested: identity, name requested, name registered, done; the status ends ready with the name", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    const phases: string[] = [];
    while (f.advanceRegistration(draft)) phases.push((await rowOf(draft)).phase);
    expect(phases).toEqual(["proofWaiting", "identityRegistered", "nameRequested", "nameRegistered", "done"]);
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "ready", main: IDENTITY.alice });
    expect((await cmd.identities(W))[0]).toMatchObject({ names: [LABEL], mainName: LABEL });
    expect((await cmd.leases()).filter((l) => l.flow === "registration" && l.state.kind === "active")).toEqual([]);
  });

  it("needs the identity step's duff past the total, and says too many coins only of those that pay", async () => {
    const f = install();
    expect(await cmd.startRegistration(W, coreRequest(LABEL), await grant(3_041_200)).catch((e: { code: string }) => e.code)).toBe("platform.grant_exceeded");
    const w = f.world.wallets[0];
    const of = (count: number) => (w.coins = Array.from({ length: count }, (_, vout) => ({ ...w.coins[0], outpoint: { ...w.coins[0].outpoint, vout }, amount: 60_000 })));
    of(51);
    const short = await cmd.registrationQuote(W, coreRequest(LABEL));
    expect(short).toMatchObject({ tooManyCoins: false, availableDuffs: 3_060_000 });
    expect(short.totalDuffs).toBeGreaterThan(short.availableDuffs);
    of(120);
    const many = await cmd.registrationQuote(W, coreRequest(LABEL));
    expect(many).toMatchObject({ tooManyCoins: true, grant: { maxDuffs: many.totalDuffs + 1 } });
    await expect(cmd.startRegistration(W, coreRequest(LABEL), await grant(many.grant.maxDuffs))).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("contested: the vote starts and the row ends done; the status is contestPending", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, coreRequest("alice"), await grant(25_041_201));
    while (f.advanceRegistration(draft));
    expect(await rowOf(draft)).toMatchObject({ phase: "done", contestEndsAt: expect.any(Number) });
    expect(await cmd.dashpayStatus(W)).toMatchObject({ kind: "contestPending", label: "alice" });
  });

  it.each(["core", "platform", "shielded"] as const)("from %s, the new identity keeps what the quote said stays: its names are paid once, a refused one not", async (source) => {
    for (const [label, temp, refused] of [[LABEL, null, false], ["alice", null, false], ["alice", "alice2", false], ["alice", "alice2", true]] as const) {
      clearMocks();
      const f = install();
      f.world.dashpay.temporaryRefused = refused;
      const p = f.world.pending;
      if (source === "platform") p.platform!.addresses = p.platform!.addresses.map((a, i) => (i === 0 ? { ...a, credits: "100000000000" } : a));
      const request = (q?: Awaited<ReturnType<typeof cmd.registrationQuote>>) =>
        source === "core" ? coreRequest(label, temp) : source === "platform" ? platformRequest(label, q?.platform ?? undefined, temp) : shieldedRequest(label, q?.readiness?.denomination ?? undefined, temp);
      const quote = await cmd.registrationQuote(W, request());
      const draft = await cmd.startRegistration(W, request(quote), await grant(quote.grant.maxDuffs, quote.grant.maxCredits));
      while (f.advanceRegistration(draft));
      expect(await rowOf(draft)).toMatchObject({ phase: "done", failure: null });
      const kept = BigInt(quote.remainingCredits) + (refused ? NAME_CREDITS : 0n);
      expect((await cmd.identities(W))[0].balance, `${label} ${temp} ${refused}`).toBe(String(kept));
    }
  });

  it("a name refused after the identity ends done with nameFailure; a retryable failure keeps the row for Continue", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    f.advanceRegistration(draft);
    f.advanceRegistration(draft);
    f.failRegistration(draft, "name.taken", false);
    expect(await rowOf(draft)).toMatchObject({ phase: "done", nameFailure: "name.taken", identity: IDENTITY.alice });

    const g = install();
    const second = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    g.failRegistration(second, "platform.unavailable", true);
    expect(await rowOf(second)).toMatchObject({ phase: "failed", failure: { phase: "fundingSent", retryable: true }, waiting: null });
    await cmd.resumeRegistration(W, second, await grant());
    expect(await rowOf(second)).toMatchObject({ phase: "fundingSent", failure: null, waiting: "instantSend" });
    expect(g.world.dashpay.assetLocks).toBe(1);
  });

  it("a failed row keeps the wait of a funding step it still owns, as the engine's Awaiting row (Sol r1 P2)", async () => {
    const f = install("dashpay-registration-failed-unknown");
    const [row] = await cmd.registrations(W);
    expect(row).toMatchObject({ phase: "failed", waiting: "fundingUnknown", failure: { retryable: true }, running: false, fundsCommitted: true });
    for (const [kept, reads] of [["chainLock", "chainLock"], ["network", "network"], ["authorize", null], ["instantSend", null]] as const) {
      f.world.dashpay.registrations[0].waiting = kept;
      expect((await rowOf(row.draft)).waiting, kept).toBe(reads);
    }
  });
});

describe("relaunch and resume (the acceptance: no second asset lock)", () => {
  it("the row survives with its funding; the run, grants and leases do not, and the vault opens locked", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    const g = relaunch(f);
    expect(g.world.lock.state).toBe("locked");
    expect(g.world.leases).toEqual([]);
    // No proof was recorded (the fixture models none): the engine's idle_wait says chainLock,
    // locked or not, and no key is held (D21).
    expect(await rowOf(draft)).toMatchObject({ phase: "fundingSent", waiting: "chainLock", holdsKey: false, running: false, fundsCommitted: true });
    expect(g.advanceRegistration(draft)).toBe(false);
    await cmd.unlock("demo");
    expect(await rowOf(draft)).toMatchObject({ waiting: "chainLock", holdsKey: false, running: false });
  });

  it("Continue resumes the same draft and lock, and the run completes", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    const g = relaunch(f);
    await cmd.unlock("demo");
    // No grant: only keyless waits, so it stays idle for the fixture (no proof comes).
    await cmd.resumeRegistration(W, draft, null);
    expect(await rowOf(draft)).toMatchObject({ waiting: "chainLock", holdsKey: false, running: false });
    await cmd.resumeRegistration(W, draft, await grant());
    expect(await rowOf(draft)).toMatchObject({ waiting: "instantSend", holdsKey: false, running: true });
    while (g.advanceRegistration(draft));
    expect(await rowOf(draft)).toMatchObject({ phase: "done" });
    expect(g.world.dashpay.assetLocks).toBe(1);
    expect(g.world.dashpay.registrations).toHaveLength(1);
  });

  // Every scenario's world is built: slow under the box's load, so its own timeout.
  it("every scenario's world survives the trip through JSON", { timeout: 30_000 }, () => {
    for (const name of SCENARIO_NAMES) {
      const w = buildWorld(name);
      expect(JSON.parse(JSON.stringify(w)), name).toEqual(w);
    }
  });
});

describe("a parked run (DP1-09 D14)", () => {
  it("a passphrase change revokes the run's lease: the row waits for Continue, which rebinds it", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant());
    f.world.leases = f.world.leases.map((l) => ({ ...l, state: { kind: "revoked", cause: "passphraseChange" } }));
    // The parked run has ended: Continue runs the row again under the grant (D26).
    expect(await rowOf(draft)).toMatchObject({ waiting: "authorize", holdsKey: false, running: false });
    expect(f.advanceRegistration(draft)).toBe(false);
    await cmd.resumeRegistration(W, draft, await grant());
    expect(await rowOf(draft)).toMatchObject({ waiting: "instantSend", holdsKey: false, running: true });
    expect(f.advanceRegistration(draft)).toBe(true);
    expect(f.world.dashpay.assetLocks).toBe(1);
  });
});

describe("discard and Finish transfers", () => {
  it("D7: an unfunded row is discarded; a funded one is refused", async () => {
    install("dashpay-registering-unlock");
    await cmd.discardRegistration(W, "reg-1");
    expect(await cmd.registrations(W)).toEqual([]);
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "noIdentity", reason: null });
    install("dashpay-registration-paused");
    await expect(cmd.discardRegistration(W, "reg-1")).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("F12: a reopened Shielded payment is checked again with no grant, spending nothing again", async () => {
    const f = install("dashpay-registering-shielded-recheck");
    const balance = f.world.pending.shielded?.balance;
    expect(await rowOf("reg-1")).toMatchObject({ waiting: "paymentUnknown", running: false, fromShielded: true });
    await cmd.resumeRegistration(W, "reg-1", null);
    expect(await rowOf("reg-1")).toMatchObject({ waiting: "paymentUnknown", running: true });
    f.advanceRegistration("reg-1");
    expect(await rowOf("reg-1")).toMatchObject({ phase: "identityRegistered", waiting: null });
    expect(f.world.pending.shielded?.balance).toBe(balance);
  });

  it("keeps an unnamed Shielded payment on hold if spends turn off before it resumes", async () => {
    const f = install("dashpay-registering-shielded-recheck");
    const row = f.world.dashpay.registrations[0];
    row.fundsCommitted = false;
    row.waiting = "authorize";
    const pool = f.world.pending.shielded!;
    pool.spendsAvailable = false;
    const balance = pool.balance;

    await cmd.resumeRegistration(W, "reg-1", await grant(0, "5000000000"));
    f.advanceRegistration("reg-1");

    expect(await rowOf("reg-1")).toMatchObject({ phase: "keysPrepared", identity: null, fundsCommitted: false });
    expect(pool.balance).toBe(balance);
  });

  it("D10: Finish transfers resumes the rows waiting for it", async () => {
    install("dashpay-registration-needs-finish");
    expect(await cmd.finishAssetLocks(W, await grant(1))).toEqual({ resumed: 1, completed: 0, stillPending: 0, alreadyUsed: 0, byKind: [], unread: [] });
    expect(await rowOf("reg-1")).toMatchObject({ waiting: "instantSend", holdsKey: false, running: true });
  });
});

describe("names", () => {
  it("check_username follows the engine's rules and contested set", () => {
    expect(checkUsername("alice")).toMatchObject({ valid: true, contested: true, normalized: "a11ce" });
    expect(checkUsername("alice-77")).toMatchObject({ valid: true, contested: false });
    expect(checkUsername("a".repeat(20))).toMatchObject({ valid: true, contested: false });
    expect(checkUsername("-a--b").rules.filter((r) => !r.passed).map((r) => r.rule)).toEqual(["noEdgeHyphen", "noDoubleHyphen"]);
    expect(checkUsername("x".repeat(24)).rules.find((r) => r.rule === "maxLength")?.passed).toBe(false);
  });

  it("name_availability: the network's names by homograph, the directory, unknown while offline", async () => {
    const f = install("dashpay-registered");
    expect(await cmd.nameAvailability(W, "B0B")).toEqual({ kind: "taken", owner: IDENTITY.bob });
    expect(await cmd.nameAvailability(W, "carol")).toMatchObject({ kind: "contestOpen" });
    expect(await cmd.nameAvailability(W, "zed-77")).toEqual({ kind: "available", contested: false, votePollMs: null });
    f.world.dashpay.searchOffline = true;
    expect(await cmd.nameAvailability(W, "zed-77")).toEqual({ kind: "unknown" });
  });

  it("records a successful temporary username retry on its completed request", async () => {
    install("dashpay-instant-failed");
    expect((await rowOf("reg-1")).temporaryNameOutcome).toBe("name.taken");
    const authority = await grant(0, "2000000000");
    await expect(cmd.registerName(W, IDENTITY.alice, "alice2", authority)).resolves.toEqual({ kind: "registered" });
    expect((await rowOf("reg-1")).temporaryNameOutcome).toBe("registered");
    expect(await cmd.dashpayStatus(W)).toMatchObject({ kind: "contestPending" });
  });

  it("D6: register_name from credits, under grant_request's caps", async () => {
    install("dashpay-no-username");
    const caps = await cmd.grantRequest(W, IDENTITY.alice, { kind: "registerName", label: LABEL });
    expect(caps).toEqual({ maxDuffs: 0, maxCredits: "2000000000" });
    expect(await cmd.registerName(W, IDENTITY.alice, LABEL, await grant(0))).toEqual({ kind: "registered" });
    expect(await cmd.dashpayStatus(W)).toEqual({ kind: "ready", main: IDENTITY.alice });
    await expect(cmd.registerName(W, IDENTITY.alice, "bob", await grant(0))).rejects.toMatchObject({ code: "name.taken" });
  });

  it("extra username on dashpay-one-username: plain and contested caps, credit deduction, primary preserved", async () => {
    const f = install("dashpay-one-username");
    const before = BigInt((await cmd.identities(W))[0].balance!);
    const locksBefore = f.world.dashpay.assetLocks;
    const plainCaps = await cmd.grantRequest(W, IDENTITY.alice, { kind: "registerName", label: "alice2" });
    expect(plainCaps).toEqual({ maxDuffs: 0, maxCredits: "2000000000" });
    const contestedCaps = await cmd.grantRequest(W, IDENTITY.alice, { kind: "registerName", label: "diana" });
    expect(contestedCaps).toEqual({ maxDuffs: 0, maxCredits: "22000000000" });

    expect(await cmd.registerName(W, IDENTITY.alice, "alice2", await grant(0, plainCaps.maxCredits))).toEqual({ kind: "registered" });
    expect(f.world.dashpay.assetLocks).toBe(locksBefore);
    const after = (await cmd.identities(W))[0];
    expect(after.names).toEqual(["alice", "alice2"]);
    expect(after.mainName).toBe("alice");
    expect(BigInt(after.balance!)).toBe(before - 2_000_000_000n);

    await cmd.setMainName(W, IDENTITY.alice, "alice2");
    expect((await cmd.identities(W))[0].mainName).toBe("alice2");
  });
});

describe("an invitation's claim (DP5-03 D17)", () => {
  const LABEL2 = "carol-77";
  const linkOf = (f: FixtureHandle) => f.world.stash[0].info.id;
  const claimGrant = async (credits: string) => grant(0, credits);

  it("quotes nothing in duffs, plans the request only when asked, and runs to Done with the link wiped", async () => {
    const f = installFixture({ scenario: "invitation-valid" });
    const linkId = linkOf(f);
    expect(await cmd.invitationStatus(linkId)).toMatchObject({ kind: "valid", inviter: { identity: IDENTITY.bob, username: "bob" } });
    const asked = await cmd.registrationQuote(W, invitationRequest(LABEL2, linkId, true));
    const alone = await cmd.registrationQuote(W, invitationRequest(LABEL2, linkId, false));
    expect(asked).toMatchObject({ totalDuffs: 0, availableDuffs: 0, grant: { maxDuffs: 0 } });
    expect(BigInt(asked.grant.maxCredits)).toBeGreaterThan(BigInt(alone.grant.maxCredits));
    await expect(cmd.startRegistration(W, invitationRequest(LABEL2, linkId, true), await grant(1, asked.grant.maxCredits))).rejects.toMatchObject({
      code: "platform.grant_invalid",
    });
    const draft = await cmd.startRegistration(W, invitationRequest(LABEL2, linkId, true), await claimGrant(asked.grant.maxCredits));
    expect(await rowOf(draft)).toMatchObject({ phase: "draft", fundsCommitted: false, invitation: { linkId, inviter: IDENTITY.bob, requestFailure: null } });
    expect(f.world.dashpay.assetLocks).toBe(0);
    expect(f.advanceRegistration(draft)).toBe(true);
    expect((await rowOf(draft)).phase).toBe("keysPrepared");
    expect(f.advanceRegistration(draft)).toBe(true);
    expect(await rowOf(draft)).toMatchObject({ phase: "identityRegistered", identity: IDENTITY.alice });
    expect(await cmd.invitationStatus(linkId)).toEqual({ kind: "expired" });
    // An identity and no name yet: not discarded.
    await expect(cmd.discardRegistration(W, draft)).rejects.toMatchObject({ code: "invalid_argument" });
    while (f.advanceRegistration(draft));
    expect(await rowOf(draft)).toMatchObject({ phase: "done", invitation: { requestFailure: null } });
  });

  it("the opt-out asks no one; a refused request is kept on the done row", async () => {
    let f = installFixture({ scenario: "invitation-valid" });
    let linkId = linkOf(f);
    const alone = await cmd.registrationQuote(W, invitationRequest(LABEL2, linkId, false));
    let draft = await cmd.startRegistration(W, invitationRequest(LABEL2, linkId, false), await claimGrant(alone.grant.maxCredits));
    while (f.advanceRegistration(draft));
    expect((await rowOf(draft)).invitation).toEqual({ linkId, inviter: null, requestFailure: null });

    clearMocks();
    f = installFixture({ scenario: "invitation-valid" });
    f.world.dashpay.requestRefusal = "contact.ineligible";
    linkId = linkOf(f);
    const asked = await cmd.registrationQuote(W, invitationRequest(LABEL2, linkId, true));
    draft = await cmd.startRegistration(W, invitationRequest(LABEL2, linkId, true), await claimGrant(asked.grant.maxCredits));
    while (f.advanceRegistration(draft));
    expect(await rowOf(draft)).toMatchObject({ phase: "done", invitation: { inviter: IDENTITY.bob, requestFailure: "contact.ineligible" } });
  });

  it("refuses what cannot be claimed: used, invalid, a contested name it cannot pay, a wallet with an identity", async () => {
    let f = installFixture({ scenario: "invitation-claimed" });
    await expect(cmd.registrationQuote(W, invitationRequest(LABEL2, linkOf(f), true))).rejects.toMatchObject({ code: "invitation.claimed" });
    clearMocks();
    f = installFixture({ scenario: "invitation-invalid" });
    await expect(cmd.registrationQuote(W, invitationRequest(LABEL2, linkOf(f), true))).rejects.toMatchObject({ code: "invitation.invalid" });
    clearMocks();
    f = installFixture({ scenario: "invitation-valid" });
    await expect(cmd.registrationQuote(W, invitationRequest("carol", linkOf(f), true))).rejects.toMatchObject({ code: "name.unavailable_for_invite" });
    clearMocks();
    f = installFixture({ scenario: "dashpay-registered" });
    const linkId = await cmd.stashInvitation("dashpay://invite?du=bob&assetlocktx=00&pk=x&islock=00");
    await expect(cmd.registrationQuote(W, invitationRequest(LABEL2, linkId, true))).rejects.toMatchObject({ code: "invitation.already_has_identity" });
    await expect(cmd.stashInvitation("dash:yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV")).rejects.toMatchObject({ code: "invitation.invalid" });
  });

  it("a claim stopped by a relaunch keeps its row and its link, and waits for Continue", async () => {
    const f = installFixture({ scenario: "invitation-claiming" });
    const row = (await cmd.registrations(W))[0];
    expect(row).toMatchObject({ draft: "claim-1", phase: "keysPrepared", running: false, waiting: "authorize", invitation: { linkId: linkOf(f) } });
    expect(await cmd.invitationStatus(linkOf(f))).toMatchObject({ kind: "valid" });
    // D12: an open claim's link is held; Remove is refused.
    await expect(cmd.dismissStashedLink(linkOf(f))).rejects.toMatchObject({ code: "invalid_argument" });
    expect(f.world.stash).toHaveLength(1);
  });

  it("D20: a claim row's resume grant is its own: no duffs, the credits of the steps left", async () => {
    const f = installFixture({ scenario: "invitation-valid" });
    const linkId = linkOf(f);
    const asked = await cmd.registrationQuote(W, invitationRequest(LABEL2, linkId, true));
    const draft = await cmd.startRegistration(W, invitationRequest(LABEL2, linkId, true), await claimGrant(asked.grant.maxCredits));
    // The start's quote and the row's grant agree.
    expect(await cmd.registrationResumeGrant(W, draft)).toEqual(asked.grant);
    f.advanceRegistration(draft);
    f.advanceRegistration(draft);
    // The identity registered (the link wiped: the invitation reads expired): the name and the request.
    const named = await cmd.registrationResumeGrant(W, draft);
    expect(named.maxDuffs).toBe(0);
    expect(BigInt(named.maxCredits)).toBeLessThan(BigInt(asked.grant.maxCredits));
    while (f.advanceRegistration(draft));
    expect(await cmd.registrationResumeGrant(W, draft)).toEqual({ maxDuffs: 0, maxCredits: "0" });
    // A Core row has none.
    clearMocks();
    install();
    const core = await cmd.registrationQuote(W, coreRequest(LABEL));
    const coreDraft = await cmd.startRegistration(W, coreRequest(LABEL), await grant(core.grant.maxDuffs, core.grant.maxCredits));
    await expect(cmd.registrationResumeGrant(W, coreDraft)).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("#685: a held Platform-funded row resumes under its own grant, which carries no duffs", async () => {
    const f = install();
    const quote = await cmd.registrationQuote(W, coreRequest(LABEL));
    const draft = await cmd.startRegistration(W, coreRequest(LABEL), await grant(quote.grant.maxDuffs, quote.grant.maxCredits));
    const dp = f.world.dashpay;
    Object.assign(dp.registrations.find((r) => r.draft === draft)!, { phase: "keysPrepared", waiting: "paymentHeld", running: false, fundsCommitted: true, fromPlatform: true });
    dp.runs = dp.runs.filter((d) => d !== draft);
    const own = await cmd.registrationResumeGrant(W, draft);
    expect(own.maxDuffs).toBe(0);
    expect(BigInt(own.maxCredits)).toBeGreaterThan(0n);
    await expect(cmd.resumeRegistration(W, draft, await grant(1, own.maxCredits))).rejects.toMatchObject({ code: "platform.grant_invalid" });
    expect(await rowOf(draft)).toMatchObject({ waiting: "paymentHeld", running: false });
    await cmd.resumeRegistration(W, draft, await grant(0, own.maxCredits));
    expect(await rowOf(draft)).toMatchObject({ running: true, fromPlatform: true });
  });
});

describe("a temporary name beside a contested label (DP1-09 D4 reversed)", () => {
  const contested = (temp: string | null) => coreRequest("alice", temp);

  it("the quote prices both names; the contested lock covers them, so the total does not move", async () => {
    install();
    const alone = await cmd.registrationQuote(W, contested(null));
    const both = await cmd.registrationQuote(W, contested("alice2"));
    // The vote's fund, too.
    expect(alone.grant.maxCredits).toBe("22000000000");
    expect(both.grant.maxCredits).toBe("24000000000");
    expect(both.totalDuffs).toBe(alone.totalDuffs);
    // A plain label takes none (registration.rs `plan`).
    expect((await cmd.registrationQuote(W, coreRequest(LABEL, "alice2"))).grant.maxCredits).toBe(String(NAME_CREDITS));
  });

  it("a contested temporary name is refused before any row", async () => {
    const f = install();
    await expect(cmd.registrationQuote(W, contested("bobby"))).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.startRegistration(W, contested("bobby"), await grant(25_041_201, String(2n * NAME_CREDITS)))).rejects.toMatchObject({ code: "invalid_argument" });
    expect(f.world.dashpay.assetLocks).toBe(0);
  });

  it("registered right after the contest starts: the identity's main name while the vote runs", async () => {
    const f = install();
    const draft = await cmd.startRegistration(W, contested("alice2"), await grant(25_041_201, String(2n * NAME_CREDITS)));
    expect((await rowOf(draft)).temporaryLabel).toBe("alice2");
    while (f.advanceRegistration(draft));
    expect(await rowOf(draft)).toMatchObject({ phase: "done", temporaryLabel: "alice2" });
    expect(await cmd.dashpayStatus(W)).toMatchObject({ kind: "contestPending", label: "alice" });
    expect((await cmd.identities(W))[0]).toMatchObject({ names: ["alice2"], mainName: "alice2" });
    expect(await cmd.nameAvailability(W, "alice2")).toEqual({ kind: "taken", owner: NEW_IDENTITY });
    expect((await cmd.contestStatus(W, NEW_IDENTITY, "alice")).temporaryName).toBe("alice2");
  });

  it("refused: the contest goes on and the identity holds no name (the engine only logs it)", async () => {
    const f = install();
    f.world.dashpay.temporaryRefused = true;
    const draft = await cmd.startRegistration(W, contested("alice2"), await grant(25_041_201, String(2n * NAME_CREDITS)));
    while (f.advanceRegistration(draft));
    expect(await cmd.dashpayStatus(W)).toMatchObject({ kind: "contestPending", label: "alice" });
    expect((await cmd.identities(W))[0]).toMatchObject({ names: [], mainName: null });
    expect((await cmd.contestStatus(W, NEW_IDENTITY, "alice")).temporaryName).toBeNull();
  });

  it("the scenarios: registered, refused, won and lost", async () => {
    for (const [scenario, names] of [
      ["dashpay-instant-ok", ["alice2"]],
      ["dashpay-instant-failed", []],
      ["dashpay-instant-won", ["alice", "alice2"]],
      ["dashpay-instant-won-picked", ["alice", "alice2"]],
      ["dashpay-instant-lost", ["alice2"]],
    ] as const) {
      clearMocks();
      install(scenario);
      expect(await cmd.dashpayStatus(W), scenario).toMatchObject({ kind: "contestPending", label: "alice" });
      expect((await cmd.registrations(W))[0], scenario).toMatchObject({ label: "alice", temporaryLabel: "alice2", phase: "done" });
      expect((await cmd.identities(W))[0].names, scenario).toEqual(names);
    }
    install("dashpay-instant-won");
    expect(await cmd.contestStatus(W, IDENTITY.alice, "alice")).toMatchObject({ state: { kind: "won" }, temporaryName: "alice2" });
    install("dashpay-instant-lost");
    expect(await cmd.contestStatus(W, IDENTITY.alice, "alice")).toMatchObject({ state: { kind: "lost" }, temporaryName: "alice2" });
    install("dashpay-contest-instant-short");
    expect(BigInt((await cmd.identities(W))[0].balance!)).toBeLessThan(NAME_CREDITS);
  });
});

describe("a vote that takes no one new", () => {
  it("name_availability: closed, over, an end that could not be read, and the wallet's own", async () => {
    install();
    expect(await cmd.nameAvailability(W, "nina")).toMatchObject({ kind: "contestOpen", joinable: false });
    expect(await cmd.nameAvailability(W, "peggy")).toMatchObject({ kind: "contestOpen", endsAt: null, joinable: false });
    expect(await cmd.nameAvailability(W, "oscar")).toMatchObject({ kind: "contestOpen", endsAt: null, joinable: null });
    install("dashpay-contest-pending");
    expect(await cmd.nameAvailability(W, "alice")).toMatchObject({ kind: "contestOpen", joinable: true });
  });

  it("refuses a start before anything is written or paid", async () => {
    for (const [label, code] of [["nina", "name.contest_open"], ["peggy", "name.contest_open"], ["oscar", "platform.unavailable"]]) {
      const f = install();
      await expect(cmd.startRegistration(W, coreRequest(label), await grant(26_000_000)), label).rejects.toMatchObject({ code });
      expect(f.world.dashpay).toMatchObject({ registrations: [], assetLocks: 0 });
    }
  });

  it("answers the wallet's own contest at no charge, and joins an open one", async () => {
    const f = install("dashpay-contest-pending");
    const before = (await cmd.identities(W))[0].balance;
    const own = f.world.dashpay.status as { label: string; identity: string };
    expect(await cmd.registerName(W, own.identity, own.label, await grant(0, "22000000000"))).toMatchObject({ kind: "contestStarted" });
    expect((await cmd.identities(W))[0].balance).toBe(before);
    install("dashpay-one-username");
    await expect(cmd.registerName(W, IDENTITY.alice, "nina", await grant(0, "22000000000"))).rejects.toMatchObject({ code: "name.contest_open" });
    expect(await cmd.registerName(W, IDENTITY.alice, "carol", await grant(0, "22000000000"))).toMatchObject({ kind: "contestStarted" });
  });

  it("stops a registration that has paid nothing yet, and leaves a paid one its identity", async () => {
    const f = install();
    const quote = await cmd.registrationQuote(W, shieldedRequest(LABEL));
    const unpaid = await cmd.startRegistration(W, shieldedRequest(LABEL, quote.readiness!.denomination!), await grant(0, quote.grant.maxCredits));
    f.failRegistration(unpaid, "name.contest_open", false);
    expect(await rowOf(unpaid)).toMatchObject({ phase: "failed", identity: null, fundsCommitted: false, failure: { code: "name.contest_open", retryable: false } });
  });
});
