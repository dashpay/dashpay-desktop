// A move out of Shielded of several transitions in the fixture, through IpcBackend as Transfer calls
// it: the plan's quote, one grant for the whole, the stop and the finish, the move's view.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SHIELDED_CODES } from "../api/pending";
import { IpcBackend } from "../api/tauri";
import { installFixture, type FixtureHandle } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W } from "./scenarios";
import { MOVE_CORE_MAX, movePlanAcross, protocolBaseFee, wholeAcross, WITHDRAWAL_DOCUMENT_FEE_CREDITS } from "./shielded";
import { WITHDRAW_RULES } from "./topup";

let fixture: FixtureHandle;
let backend: IpcBackend;
function start(scenario: "shielded-nine-notes" | "shielded-nine-notes-stops" | "shielded-many-notes" | "shielded-many-notes-own-key" | "shielded-tip-mixed" | "shielded-tip-mixed-many") {
  fixture = installFixture({ scenario });
  backend = new IpcBackend("fixture");
}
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
const opGrant = (maxCredits: string) => backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits }, W, passphrase);
const fee = (n: number) => protocolBaseFee(n) + WITHDRAWAL_DOCUMENT_FEE_CREDITS;
const WHOLE = 750_000_000_000n - fee(6) - fee(3);

describe("fixture move out of Shielded", () => {
  it("quotes every note less each transition's fee, and refuses more with the figures that give it", async () => {
    start("shielded-nine-notes");
    const q = await backend.shieldedMoveQuote(W, "core", String(WHOLE));
    expect(q).toMatchObject({ credits: String(WHOLE), feeCredits: String(fee(6) + fee(3)), totalCredits: "750000000000" });
    const most = await backend.shieldedMost(W, "core");
    expect(most).toMatchObject({ one: String(600_000_000_000n - fee(6)), oneEvery: false, whole: String(WHOLE), wholeEvery: true });
    const refused = await backend.shieldedMoveQuote(W, "core", "750000000000").catch((e) => e);
    expect(refused).toMatchObject({ code: SHIELDED_CODES.insufficientFunds });
    expect(BigInt(refused.data.available) - (BigInt(refused.data.needed) - 750_000_000_000n)).toBe(WHOLE);
    // At the one-transition cap: the ordinary quote, one fee.
    const one = await backend.shieldedMoveQuote(W, "core", String(600_000_000_000n - fee(6)));
    expect(one.feeCredits).toBe(String(fee(6)));
  });

  it("moves every note under one grant of the reviewed total; a grant short of it is refused", async () => {
    start("shielded-nine-notes");
    await expect(backend.shieldedMove(W, "core", String(WHOLE), (await opGrant("700000000000")).id, false)).rejects.toMatchObject({ code: "platform.grant_exceeded" });
    const o = await backend.shieldedMove(W, "core", String(WHOLE), (await opGrant("750000000000")).id, false);
    expect(o.view).toMatchObject({ state: "done", transitions: 2, doneTransitions: 2, movedCredits: String(WHOLE) });
    expect(fixture.world.pending.shielded!.balance).toBe("0");
    expect(await backend.shieldedMoves(W)).toMatchObject([{ state: "done", steps: [String(600_000_000_000n - fee(6)), String(150_000_000_000n - fee(3))] }]);
    // The move names its own transitions' rows, which History groups as one.
    const rows = (await backend.shieldedHistory(W, 0, 50))!.filter((a) => a.kind === "withdrawal");
    const [view] = (await backend.shieldedMoves(W))!;
    expect([...view.activities].sort()).toEqual(rows.map((a) => a.id).sort());
    expect(view.activities).toHaveLength(2);
  });

  it("signs only what the review showed: another fee, payout or number of steps is refused, the grant not used", async () => {
    start("shielded-nine-notes");
    const q = await backend.shieldedMoveQuote(W, "core", String(WHOLE));
    const shown = { totalCredits: q.totalCredits, expectedDuffs: q.expectedDuffs, transitions: q.transitions };
    const grant = (await opGrant("750000000000")).id;
    const go = (reviewed: typeof shown) => backend.shieldedMove(W, "core", String(WHOLE), grant, false, undefined, undefined, "own", reviewed);
    for (const other of [{ ...shown, totalCredits: String(BigInt(q.totalCredits) + 1n) }, { ...shown, expectedDuffs: q.expectedDuffs! - 1 }, { ...shown, transitions: q.transitions + 1 }])
      await expect(go(other)).rejects.toMatchObject({ code: SHIELDED_CODES.coinsChanged });
    expect((await go(shown)).view).toMatchObject({ state: "done", movedCredits: String(WHOLE) });
  });

  it("a stop after the first transition is unfinished; its finish takes a grant of exactly what is left", async () => {
    start("shielded-nine-notes-stops");
    const o = await backend.shieldedMove(W, "core", String(WHOLE), (await opGrant("750000000000")).id, false);
    expect(o.view).toMatchObject({ state: "unfinished", movedCredits: String(600_000_000_000n - fee(6)), remainingCredits: "150000000000" });
    const id = o.view.id!;
    await expect(backend.shieldedMoveFinish(W, id, (await opGrant("149999999999")).id)).rejects.toMatchObject({ code: "platform.grant_exceeded" });
    const done = await backend.shieldedMoveFinish(W, id, (await opGrant("150000000000")).id);
    expect(done.view).toMatchObject({ state: "done", movedCredits: String(WHOLE) });
  });

  it("finishing a move the user stopped runs nothing and closes no progress, as the engine; a refused finish closes on its code", async () => {
    start("shielded-nine-notes-stops");
    const o = await backend.shieldedMove(W, "core", String(WHOLE), (await opGrant("750000000000")).id, false);
    const id = o.view.id!;
    await backend.shieldedMoveDismiss(W, id);
    const seen: string[] = [];
    const stop = await backend.onEvent((e) => {
      if (e.kind === "moveProgress" && e.progressId === 7) seen.push(e.status.kind === "failed" ? `failed ${e.status.code}` : e.status.kind);
    });
    const done = await backend.shieldedMoveFinish(W, id, (await opGrant("150000000000")).id, 7);
    expect(done).toMatchObject({ view: { state: "stopped" }, stopped: null });
    await vi.waitFor(() => expect(seen.length).toBeGreaterThan(0));
    await new Promise((r) => setTimeout(r, 20));
    expect(seen.filter((k) => k !== "running")).toEqual([]);
    seen.length = 0;
    await expect(backend.shieldedMoveFinish(W, "no-such-move", (await opGrant("150000000000")).id, 7)).rejects.toMatchObject({ code: "invalid_argument" });
    await vi.waitFor(() => expect(seen.at(-1)).toBe("failed invalid_argument"));
    stop();
  });

  it("with a tip account, Max is every note of both less each transition's fee; account 0's transition runs first", async () => {
    start("shielded-tip-mixed");
    const whole = 1_050_000_000_000n - fee(3) - fee(6) - fee(3);
    expect(await backend.shieldedMost(W, "core")).toMatchObject({ one: String(600_000_000_000n - fee(6)), whole: String(whole), wholeEvery: true });
    const q = await backend.shieldedMoveQuote(W, "core", String(whole));
    expect(q).toMatchObject({ feeCredits: String(fee(3) + fee(6) + fee(3)), totalCredits: "1050000000000" });
    const o = await backend.shieldedMove(W, "core", String(whole), (await opGrant("1050000000000")).id, false);
    expect(o.view).toMatchObject({ state: "done", transitions: 3, steps: [String(300_000_000_000n - fee(3)), String(600_000_000_000n - fee(6)), String(150_000_000_000n - fee(3))] });
    expect(fixture.world.pending.shielded!).toMatchObject({ balance: "0", notes: [], tipNotes: [] });
  });

  it("on a lease's own key, with a tip account and more notes than five transitions take, Max is the five that move the most, and the rest is later moves'", async () => {
    start("shielded-tip-mixed-many");
    const most = await backend.shieldedMost(W, "core");
    const tip = 150_000_000_000n - fee(6);
    expect(most).toMatchObject({ whole: String(300_000_000_000n - fee(3) + 4n * tip), wholeEvery: false, rest: String(6n * tip) });
  });

  it("over sixty-six notes, more than eight transitions take, Max is every note less eleven transitions' fees, quoted as eleven, moved in one", async () => {
    start("shielded-many-notes");
    const one = 60_000_000_000n - fee(6);
    const most = await backend.shieldedMost(W, "core");
    expect(most).toMatchObject({ whole: String(11n * one), wholeEvery: true, rest: "0" });
    const q = await backend.shieldedMoveQuote(W, "core", most.whole);
    expect(q).toMatchObject({ credits: most.whole, feeCredits: String(11n * fee(6)), totalCredits: "660000000000", transitions: 11 });
    const o = await backend.shieldedMove(W, "core", most.whole, (await opGrant(q.totalCredits)).id, false);
    expect(o.view).toMatchObject({ state: "done", transitions: 11 });
    expect(fixture.world.pending.shielded!).toMatchObject({ balance: "0", notes: [] });
  });

  it("on a lease's own key, over the same notes, Max is five transitions' worth, the rest later moves', and more says move up to it first", async () => {
    start("shielded-many-notes-own-key");
    const one = 60_000_000_000n - fee(6);
    const most = await backend.shieldedMost(W, "core");
    expect(most).toMatchObject({ whole: String(5n * one), wholeEvery: false, rest: String(6n * one) });
    expect((await backend.shieldedMoveQuote(W, "core", most.whole)).transitions).toBe(5);
    await expect(backend.shieldedMoveQuote(W, "core", String(5n * one + 1n))).rejects.toMatchObject({ code: SHIELDED_CODES.tooManyNotes, data: { most: String(5n * one) } });
  });

  it("a quote of what one transition carries says one", async () => {
    start("shielded-nine-notes");
    expect((await backend.shieldedMoveQuote(W, "core", "10000000000")).transitions).toBe(1);
    expect((await backend.shieldedMoveQuote(W, "core", String(WHOLE))).transitions).toBe(2);
  });
});

// The fixture's move to the Dash wallet keeps one withdrawal's limit as the engine does (shielded_move.rs,
// `a_note_over_one_withdrawals_limit_moves_last_and_max_plans`): a note over it is one transition of the
// limit, counted once, laid out last.
const DASH = 100_000_000_000n;
const CAP = MOVE_CORE_MAX;
const MIN = 1_190_000n;
const flat = WITHDRAWAL_DOCUMENT_FEE_CREDITS;
const nine = [...Array(6).fill(DASH), ...Array(3).fill(DASH / 2n)] as bigint[];
const three = Array(3).fill(DASH) as bigint[];
const big = CAP + DASH;
const other = CAP + 2n * DASH;
const NINE_MOVES = 6n * DASH - fee(6) + (3n * DASH) / 2n - fee(3);

describe("fixture: one withdrawal's limit", () => {
  it("is the fixture's withdrawal limit", () => {
    expect(MOVE_CORE_MAX).toBe(WITHDRAW_RULES.max);
  });

  for (const [name, sources, max] of [
    ["big in account 0, tips", [[big], nine], CAP + NINE_MOVES],
    ["big in the tip account", [nine, [big]], CAP + NINE_MOVES],
    ["big and small in account 0, tips", [[big, ...three], nine], CAP + NINE_MOVES],
    ["big and small in account 0 alone", [[big, ...three], []], CAP],
    ["big in both", [[big], [other]], CAP],
  ] as const) {
    it(`Max and an amount over the limit plan with the over-limit transition last (${name})`, () => {
      const all = sources.map((s) => [...s]);
      const whole = wholeAcross(all, flat, 8, MIN, CAP);
      expect(whole).toEqual({ credits: max, every: false });
      const floored = max - (max % 1000n);
      for (const credits of [floored, (CAP + floored) / 2n]) {
        const steps = movePlanAcross(all, credits, flat, MIN, CAP);
        expect(steps, `${credits}`).not.toBeNull();
        expect(steps!.reduce((n, s) => n + s.credits, 0n)).toBe(credits);
        const last = steps!.at(-1)!;
        expect(last.credits <= CAP).toBe(true);
        for (const s of steps!.slice(0, -1)) expect(s.taken.reduce((n, v) => n + v, 0n)).toBe(s.credits + s.fee);
        if (credits > NINE_MOVES) expect([big, other]).toContain(last.taken[0]);
      }
    });
  }
});
