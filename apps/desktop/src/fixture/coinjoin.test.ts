// The fixture's CoinJoin (coinjoin.ts, U-06) through the generated commands, as the CoinJoin
// surfaces call them: the engine's start, stop and halt rules, its codes and its signal.

import { clearMocks } from "@tauri-apps/api/mocks";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import type { AppEvent } from "../api/generated/commands";
import { coinjoinView, resumeView } from "../coinjoin/model";
import { corePools } from "../format/homeBalance";
import { COINJOIN_LIMITS, coinjoinStatusOf, mixedMoveBrings } from "./coinjoin";
import { installFixture, type FixtureHandle } from "./index";
import { restarted } from "./registration";
import { buildWorld, FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W, type ScenarioName } from "./scenarios";

let fixture: FixtureHandle;
const install = (scenario: ScenarioName) => (fixture = installFixture({ scenario }));
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  install("funded");
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

async function events() {
  const seen: AppEvent[] = [];
  await listen<AppEvent>(cmd.ENGINE_EVENT, (e) => void seen.push(e.payload));
  return seen;
}

const coinJoinEvents = (seen: AppEvent[]) => seen.filter((e) => e.kind === "coinJoin").map((e) => (e.kind === "coinJoin" ? e.walletId : null));

describe("fixture CoinJoin", () => {
  it("prices a move to Shielded as the engine does: more coins than one lock takes are combined first", () => {
    const coin = fixture.world.wallets[0].coins[0];
    const fee = (n: number) => n * 1_000_010 - (mixedMoveBrings(Array.from({ length: n }, () => ({ ...coin, amount: 1_000_010 }))) ?? 0);
    expect([0, 1, 50, 51, 120, 501].map(fee)).toEqual([0, 23_000, 753_100, 782_200, 1_803_400, 7_461_500]);
    // 51 coins of 15,300 are combined for 759,200 duffs, and the 21,100 left pay for no lock.
    const small = (amount: number) => mixedMoveBrings(Array.from({ length: 51 }, () => ({ ...coin, amount })));
    expect([15_300, 15_533, 15_534].map(small)).toEqual([null, null, 10_034]);
    // What the lock leaves out isn't combined for it either: no second transaction.
    const big = Array.from({ length: 500 }, () => ({ ...coin, amount: 1_000_010 }));
    expect(mixedMoveBrings([...big, { ...coin, amount: 14_900 }])).toBe(mixedMoveBrings(big));
  });

  it("answers dw-coinjoin's limits and defaults", async () => {
    expect(await cmd.coinjoinLimits()).toEqual(COINJOIN_LIMITS);
    expect(await cmd.coinjoinSettings()).toEqual(COINJOIN_LIMITS.defaults);
    expect(COINJOIN_LIMITS.defaults.enabled).toBe(false);
    await expect(cmd.startMixing(W)).rejects.toMatchObject({ code: "coinjoin.disabled" });
  });

  it("starts and stops a wallet's mixer, with the engine's signal", async () => {
    await cmd.setCoinjoinSettings({ ...COINJOIN_LIMITS.defaults, enabled: true });
    const seen = await events();
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "idle", stopReason: null, unavailable: null, status: { kind: "idle" } });
    await cmd.startMixing(W);
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "mixing", stopReason: null });
    // A second start is a no-op, as the engine's.
    await cmd.startMixing(W);
    await cmd.stopMixing(W);
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "idle", stopReason: "userRequested" });
    // Stopping a stopped wallet changes nothing and says nothing.
    await cmd.stopMixing(W);
    expect(coinJoinEvents(seen)).toEqual([W, W]);
  });

  it("refuses to start with the engine's codes", async () => {
    install("coinjoin-empty");
    await expect(cmd.startMixing(W)).rejects.toMatchObject({
      code: "coinjoin.insufficient_funds",
      data: { kind: "limit", duffs: COINJOIN_LIMITS.minMixingBalance },
    });
    expect((await cmd.coinjoinStatus(W)).unavailable).toEqual({ kind: "insufficientFunds", minDuffs: COINJOIN_LIMITS.minMixingBalance });
    install("coinjoin-watch-only");
    await expect(cmd.startMixing(W)).rejects.toMatchObject({ code: "coinjoin.watch_only" });
    install("coinjoin-disabled");
    await expect(cmd.startMixing(W)).rejects.toMatchObject({ code: "coinjoin.disabled" });
    expect((await cmd.coinjoinStatus(W)).unavailable).toEqual({ kind: "disabled" });
  });

  it("refuses to start while a move of mixed coins runs, as the engine does", async () => {
    install("coinjoin-resume");
    fixture.world.coinjoin.sweeping = [W];
    await expect(cmd.startMixing(W)).rejects.toMatchObject({ code: "coinjoin.move_running" });
    fixture.world.coinjoin.sweeping = [];
    await cmd.startMixing(W);
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "mixing" });
  });

  it("stops mixing when the vault locks, and starts unlocked for mixing only", async () => {
    install("coinjoin-mixing");
    await cmd.lock();
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "idle", stopReason: "vaultLocked", sessions: [] });
    await expect(cmd.startMixing(W)).rejects.toMatchObject({ code: "coinjoin.vault_locked" });
    await cmd.unlockMixingOnly(FIXTURE_PASSPHRASE);
    await cmd.startMixing(W);
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "mixing", stopReason: null });
  });

  it("checks the settings' ranges, and turning CoinJoin off stops every wallet", async () => {
    install("coinjoin-mixing");
    const current = await cmd.coinjoinSettings();
    for (const bad of [{ rounds: 1 }, { rounds: 17 }, { maxSessions: 0 }, { targetAmountDash: 1 }, { denomsGoal: 301 }, { denomsHardCap: 9 }])
      await expect(cmd.setCoinjoinSettings({ ...current, ...bad })).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.setCoinjoinSettings({ ...current, maxSessions: 0 })).rejects.toMatchObject({ message: "max_sessions = 0 is outside 1..=10" });
    await expect(cmd.setCoinjoinSettings({ ...current, denomsGoal: 301 })).rejects.toMatchObject({ message: "denoms_goal = 301 is outside 10..=300" });
    expect(await cmd.coinjoinSettings()).toEqual(current);
    const seen = await events();
    await cmd.setCoinjoinSettings({ ...current, rounds: 8 });
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "mixing", amountAndRounds: { rounds: 8 } });
    await cmd.setCoinjoinSettings({ ...current, enabled: false });
    expect(await cmd.coinjoinStatus(W)).toMatchObject({ state: "idle", stopReason: "disabled", unavailable: { kind: "disabled" } });
    expect(coinJoinEvents(seen)).toContain(W);
  });

  it("forgets the mixers when dw-app restarts, as the engine keeps them in memory (D5)", () => {
    install("coinjoin-mixing");
    expect(restarted(structuredClone(fixture.world)).coinjoin.mixers).toEqual({});
  });

  it("derives mixed of total from the mixer's progress and the target", async () => {
    install("coinjoin-mixing");
    const s = await cmd.coinjoinStatus(W);
    const confirmed = fixture.world.wallets[0].summary.balances!.confirmed;
    expect(s.amountAndRounds.amount).toBe(Math.min(confirmed, COINJOIN_LIMITS.defaults.targetAmountDash * 100_000_000));
    expect(s.balances.fullyMixed).toBe(Math.floor((s.amountAndRounds.amount * s.progress.mixedPercent) / 100));
    expect(s.submittedDenominations).toEqual([100_001_000]);
  });
});

// Home's Mixing tile, its info sheet and the Mixing card over the scenarios made for them: Resume
// mixing or why not, the masternode's line, and a percentage that is the amount mixed of the target.

const amount = (duffs: number) => `${(duffs / 1e8).toFixed(8)} tDASH`;

function read(name: ScenarioName) {
  const world = buildWorld(name);
  const wallet = world.wallets[0];
  const status = coinjoinStatusOf(world, wallet);
  const balances = wallet.summary.balances!;
  const view = coinjoinView({ status, readFailed: false, amount, masked: null, now: 0 });
  const resume = resumeView(status, { lock: world.lock.state, syncing: balances.catchingUp, amount, masked: null });
  return { status, view, resume, mixingTile: corePools(balances, status).mixing };
}

describe("stopped-mixing scenarios: Home's Mixing tile is there, and says Resume mixing or why not", () => {
  it.each([
    ["coinjoin-resume", "resume", null],
    ["coinjoin-resume-syncing", "resume", "Mixing resumes once the wallet has synced."],
    ["coinjoin-resume-disabled", "settings", "CoinJoin is turned off in Settings ▸ CoinJoin."],
    ["coinjoin-resume-too-little", "tooLittle", "You need at least 0.00162601 tDASH to mix."],
    [
      "coinjoin-resume-held",
      "held",
      "0.20000200 tDASH is held from an earlier round. Return it to your wallet on the CoinJoin page, then resume.",
    ],
  ] as const)("%s: %s", (name, kind, reason) => {
    const r = read(name);
    expect(r.status.state).toBe("idle");
    expect(r.mixingTile).toBeGreaterThan(0);
    expect(r.resume).toMatchObject({ kind, reason });
  });

  it("held coins beside coins mixing can use still resume (the Return to Core scenario)", () => {
    const r = read("coinjoin-held");
    expect(r.status.balances.heldFromMixing).toBeGreaterThan(0);
    expect(r.resume?.kind).toBe("resume");
  });
});

describe("the Mixing card's line and percentage", () => {
  it("no error from the masternode: no line", () => {
    expect(read("coinjoin-pool-ok").view).toMatchObject({ state: "mixing", line: null });
  });

  it("a session that ended unfinished: plain words, not Core's text", () => {
    expect(read("coinjoin-pool-problem").view.line).toBe("A mixing round ended early. Trying again.");
  });

  it("partly mixed coins and none fully mixed: 0 %, as the amount says, while dash-qt's completion is 14 %", () => {
    const r = read("coinjoin-partly-mixed");
    expect(r.status.progress.overallPercent).toBeCloseTo(14.3);
    expect(r.status.balances.fullyMixed).toBe(0);
    expect(r.view).toMatchObject({ state: "mixing", percent: 0, progressed: true });
    expect(r.view.mixed).toMatch(/^0\.00000000 tDASH of /);
  });

  it("partly and fully mixed: the percentage is the mixed amount of the target", () => {
    for (const name of ["coinjoin-mixing", "coinjoin-finished"] as const) {
      const { view, status } = read(name);
      const target = status.amountAndRounds.amount;
      expect(view.percent, name).toBe(Math.floor((Math.min(status.balances.fullyMixed, target) * 100) / target));
    }
    expect(read("coinjoin-finished").view.percent).toBe(100);
  });
});
