// An unfinished move out of Shielded finishes by itself, quietly; where the vault would ask, Home
// offers Finish; a stop says what moved once.

import { describe, expect, it, vi } from "vitest";
import type { ShieldedMoveOutcome } from "../api/generated/types";
import { moveView } from "../shielded/testNotes";
import type { QuietFinish } from "../shielded/flow";
import { MoveFinisher } from "./moveFinish";
import { MAX_TRIES, RETRY_MS } from "./pendingFinish";

const unfinished = moveView({ id: "m1", credits: "749000000000", movedCredits: "599000000000", leftCredits: "150000300000", remainingCredits: "150000300000", transitions: 2, doneTransitions: 1, state: "unfinished", canFinish: true, address: "yOwnReceive" });
const outcome = (state: "done" | "unfinished" | "stopped", left = "150000300000"): ShieldedMoveOutcome => ({ view: { ...unfinished, state, movedCredits: state === "done" ? "749000000000" : "599000000000", leftCredits: state === "done" ? "0" : left }, balance: "0", stopped: null, unresolved: null, pendingReason: null, record: null });

function setup(answers: QuietFinish<ShieldedMoveOutcome>[]) {
  let now = 1_000_000;
  const flow = { quietBlocked: false, finishMove: vi.fn(async (_id: string, _rest: string, _quiet: boolean) => answers.shift() ?? { kind: "busy" as const }), dismissMove: vi.fn(async (_id: string) => null) };
  const f = new MoveFinisher(flow, () => now);
  return { f, flow, tick: (ms: number) => (now += ms) };
}

describe("MoveFinisher", () => {
  it("finishes an unfinished move quietly, for exactly what is left", async () => {
    const { f, flow } = setup([{ kind: "ran", outcome: outcome("done") }]);
    f.update([unfinished], true);
    await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledWith("m1", "150000300000", true, "yOwnReceive"));
    expect(f.lines).toEqual([]);
  });

  it("waits while Shielded is not ready", () => {
    const { f, flow } = setup([]);
    f.update([unfinished], false);
    expect(flow.finishMove).not.toHaveBeenCalled();
  });

  it("where the vault would ask, Home's Finish asks", async () => {
    const { f, flow } = setup([{ kind: "needsUser" }, { kind: "ran", outcome: outcome("done") }]);
    f.update([unfinished], true);
    await vi.waitFor(() => expect(f.lines).toMatchObject([{ id: "m1", kind: "needsUser", moved: "599000000000", left: "150000300000", address: "yOwnReceive" }]));
    await f.byUser("m1");
    expect(flow.finishMove).toHaveBeenLastCalledWith("m1", "150000300000", false, "yOwnReceive");
  });

  it("while a payment of unknown outcome lost its record: no finish, no prompt, a line that says why", async () => {
    const { f, flow } = setup([{ kind: "ran", outcome: outcome("done") }]);
    f.update([unfinished], true, true);
    expect(f.lines).toMatchObject([{ id: "m1", kind: "waiting" }]);
    await f.byUser("m1");
    expect(flow.finishMove).not.toHaveBeenCalled();
    f.update([unfinished], true, false);
    await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledWith("m1", "150000300000", true, "yOwnReceive"));
  });

  it("a stop says what moved once, until seen", async () => {
    const { f } = setup([{ kind: "ran", outcome: outcome("stopped") }]);
    f.update([unfinished], true);
    await vi.waitFor(() => expect(f.lines).toMatchObject([{ id: "m1", kind: "stopped" }]));
    f.seen("m1");
    f.update([{ ...unfinished, state: "stopped" }], true);
    expect(f.lines).toEqual([]);
  });

  it("while a received note takes the next transition's notes' place: the line says what moved and what stays, with no Finish, and nothing runs it", async () => {
    const { f, flow } = setup([{ kind: "ran", outcome: outcome("done") }]);
    const stalled = { ...unfinished, canFinish: false };
    f.update([stalled], true);
    expect(f.lines).toMatchObject([{ id: "m1", kind: "stalled", moved: "599000000000", left: "150000300000" }]);
    await f.byUser("m1");
    expect(flow.finishMove).not.toHaveBeenCalled();
    // Once the pick is its own again, it finishes by itself.
    f.update([unfinished], true);
    await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledWith("m1", "150000300000", true, "yOwnReceive"));
  });

  it("a move waiting for its address to resolve reads as syncing, one waiting on a received note does not; neither runs", async () => {
    const { f, flow } = setup([]);
    f.update([{ ...unfinished, canFinish: false, resolving: true }], true);
    expect(f.lines).toMatchObject([{ id: "m1", kind: "stalled", syncing: true }]);
    f.update([{ ...unfinished, canFinish: false }], true);
    expect(f.lines).toMatchObject([{ id: "m1", kind: "stalled", syncing: false }]);
    expect(flow.finishMove).not.toHaveBeenCalled();
  });

  it("a move with nothing left in Shielded has no line, whether it waits or stopped", async () => {
    const { f } = setup([{ kind: "needsUser" }, { kind: "ran", outcome: outcome("stopped", "0") }]);
    const empty = { ...unfinished, leftCredits: "0" };
    f.update([empty], true);
    await vi.waitFor(() => expect(f.lines).toEqual([]));
    await f.byUser("m1");
    expect(f.lines).toEqual([]);
  });

  it("× stops the move: the engine is told and the line goes", async () => {
    const { f, flow } = setup([{ kind: "needsUser" }]);
    f.update([unfinished], true);
    await vi.waitFor(() => expect(f.lines).toMatchObject([{ id: "m1", kind: "needsUser" }]));
    await f.dismiss("m1");
    expect(flow.dismissMove).toHaveBeenCalledWith("m1");
    expect(f.lines).toEqual([]);
  });

  it("a record of another version is named, never run, and × leaves it", async () => {
    const { f, flow } = setup([]);
    f.update([moveView({ id: "m9", state: "unreadable", transitions: 0, steps: [] })], true);
    expect(f.lines).toMatchObject([{ id: "m9", kind: "unreadable" }]);
    expect(flow.finishMove).not.toHaveBeenCalled();
    await f.dismiss("m9");
    expect(flow.dismissMove).toHaveBeenCalledWith("m9");
    expect(f.lines).toEqual([]);
  });

  it("tries at most MAX_TRIES times a session, RETRY_MS apart", async () => {
    const refused = { kind: "refused" as const, error: new Error("x"), ran: true };
    const { f, flow, tick } = setup(Array(MAX_TRIES + 2).fill(refused));
    for (let i = 0; i < MAX_TRIES + 2; i++) {
      f.update([unfinished], true);
      await vi.waitFor(() => expect(flow.finishMove.mock.calls.length).toBe(Math.min(i + 1, MAX_TRIES)));
      tick(RETRY_MS);
    }
    expect(flow.finishMove).toHaveBeenCalledTimes(MAX_TRIES);
    await vi.waitFor(() => expect(f.lines).toMatchObject([{ id: "m1", kind: "needsUser", left: "150000300000" }]));
  });

  it("once the quiet tries are spent, Home's Finish runs it, and asks", async () => {
    const refused = { kind: "refused" as const, error: new Error("x"), ran: true };
    const { f, flow, tick } = setup([...Array(MAX_TRIES).fill(refused), { kind: "ran", outcome: outcome("done") }]);
    for (let i = 0; i < MAX_TRIES; i++) {
      expect(f.lines).toEqual([]);
      f.update([unfinished], true);
      await vi.waitFor(() => expect(flow.finishMove.mock.calls.length).toBe(i + 1));
      tick(RETRY_MS);
    }
    f.update([unfinished], true);
    await vi.waitFor(() => expect(f.lines).toMatchObject([{ id: "m1", kind: "needsUser" }]));
    await f.byUser("m1");
    expect(flow.finishMove).toHaveBeenLastCalledWith("m1", "150000300000", false, "yOwnReceive");
  });

  describe("finishes by itself with no new read of the moves", () => {
    /** A flow whose quiet finishes are busy while `blocked` (its sheet open), and that says when it changes. */
    function blockable(answers: QuietFinish<ShieldedMoveOutcome>[]) {
      let now = 1_000_000;
      const listeners = new Set<() => void>();
      const flow = {
        quietBlocked: false,
        subscribe: (l: () => void) => (listeners.add(l), () => void listeners.delete(l)),
        finishMove: vi.fn(async (_id: string, _rest: string, quiet: boolean) => (quiet && flow.quietBlocked ? { kind: "busy" as const } : (answers.shift() ?? { kind: "busy" as const }))),
        dismissMove: vi.fn(async (_id: string) => null),
      };
      const f = new MoveFinisher(flow, () => now);
      const free = () => {
        flow.quietBlocked = false;
        for (const l of listeners) l();
      };
      const tick = async (ms: number) => {
        now += ms;
        await vi.advanceTimersByTimeAsync(ms);
      };
      return { f, flow, free, tick };
    }
    const refused = { kind: "refused" as const, error: new Error("x"), ran: true };
    const done = { kind: "ran" as const, outcome: outcome("done") };

    it("busy while the sheet is open spends no try; the sheet closing runs it", async () => {
      vi.useFakeTimers();
      try {
        const { f, flow, free } = blockable([done]);
        flow.quietBlocked = true;
        f.update([unfinished], true);
        await vi.advanceTimersByTimeAsync(0);
        expect(flow.finishMove).not.toHaveBeenCalled();
        free();
        await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledWith("m1", "150000300000", true, "yOwnReceive"));
        f.dispose();
      } finally {
        vi.useRealTimers();
      }
    });

    it("a quiet finish the flow turned away as busy keeps its last try's time, and runs once the flow is free", async () => {
      vi.useFakeTimers();
      try {
        const { f, flow, free } = blockable([done]);
        flow.finishMove.mockImplementationOnce(async () => ({ kind: "busy" as const }));
        f.update([unfinished], true);
        await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(1));
        free();
        await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(2));
        expect(flow.finishMove).toHaveBeenLastCalledWith("m1", "150000300000", true, "yOwnReceive");
        f.dispose();
      } finally {
        vi.useRealTimers();
      }
    });

    for (const [ended, answer] of [
      ["part way", { kind: "ran", outcome: outcome("unfinished", "50000000000") }],
      ["done", { kind: "ran", outcome: outcome("done") }],
    ] as const)
      it(`a user's Finish that takes longer than a retry and ends ${ended} starts no quiet finish of the move before a new read`, async () => {
        vi.useFakeTimers();
        try {
          const { f, flow, tick } = blockable([]);
          let asked!: (got: QuietFinish<ShieldedMoveOutcome>) => void;
          flow.finishMove.mockImplementation(async (_id: string, _rest: string, quiet: boolean) =>
            quiet ? { kind: "needsUser" as const } : new Promise<QuietFinish<ShieldedMoveOutcome>>((resolve) => (asked = resolve)),
          );
          f.update([unfinished], true);
          await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(1));
          await tick(0);
          const finishing = f.byUser("m1");
          await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(2));
          await tick(RETRY_MS + 10_000);
          asked(answer);
          await finishing;
          // The next try falls due a retry after the Finish ended, not when it began.
          await tick(RETRY_MS - 1);
          expect(flow.finishMove).toHaveBeenCalledTimes(2);
          f.dispose();
        } finally {
          vi.useRealTimers();
        }
      });

    it("a × that fails leaves the move to the user: no quiet finish runs it, and its line offers Finish and × again", async () => {
      vi.useFakeTimers();
      try {
        const { f, flow, tick } = blockable([refused]);
        let failed!: () => void;
        flow.dismissMove.mockImplementation(() => new Promise<null>((_resolve, reject) => (failed = () => reject(new Error("db")))));
        f.update([unfinished], true);
        await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(1));
        await tick(0);
        const leaving = f.dismiss("m1");
        await tick(RETRY_MS + 1);
        failed();
        await leaving;
        await tick(RETRY_MS * 10);
        expect(flow.finishMove).toHaveBeenCalledTimes(1);
        expect(f.lines.map((l) => [l.id, l.kind])).toEqual([["m1", "needsUser"]]);
        f.dispose();
      } finally {
        vi.useRealTimers();
      }
    });

    it("says it is busy while its own finish runs, and not once it ends", async () => {
      const { f, flow } = blockable([]);
      let asked!: (got: QuietFinish<ShieldedMoveOutcome>) => void;
      flow.finishMove.mockImplementation(() => new Promise<QuietFinish<ShieldedMoveOutcome>>((resolve) => (asked = resolve)));
      f.update([{ ...unfinished, canFinish: true }], false);
      expect(f.busy).toBe(false);
      const finishing = f.byUser("m1");
      await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(1));
      expect(f.busy).toBe(true);
      asked({ kind: "ran", outcome: outcome("done") });
      await finishing;
      expect(f.busy).toBe(false);
      f.dispose();
    });

    it("another move's retry falling due while a user's Finish asks still runs once that Finish ends", async () => {
      vi.useFakeTimers();
      try {
        const { f, flow, tick } = blockable([]);
        const second = { ...unfinished, id: "m2" };
        let asked!: (got: QuietFinish<ShieldedMoveOutcome>) => void;
        const tries: Record<string, number> = {};
        flow.finishMove.mockImplementation(async (id: string, _rest: string, quiet: boolean) => {
          tries[id] = (tries[id] ?? 0) + 1;
          if (id === "m1") return quiet ? { kind: "needsUser" as const } : new Promise<QuietFinish<ShieldedMoveOutcome>>((resolve) => (asked = resolve));
          return tries[id] === 1 ? refused : done;
        });
        f.update([unfinished, second], true);
        await vi.waitFor(() => expect(tries).toEqual({ m1: 1, m2: 1 }));
        const finishing = f.byUser("m1");
        await vi.waitFor(() => expect(tries.m1).toBe(2));
        // m2's retry falls due while m1's prompt is open.
        await tick(RETRY_MS);
        expect(tries.m2).toBe(1);
        asked({ kind: "needsUser" });
        await finishing;
        await tick(0);
        await vi.waitFor(() => expect(tries.m2).toBe(2));
        f.dispose();
      } finally {
        vi.useRealTimers();
      }
    });

    it("another move's retry falling due while a user's × runs still runs once that × ends", async () => {
      vi.useFakeTimers();
      try {
        const { f, flow, tick } = blockable([]);
        const second = { ...unfinished, id: "m2" };
        let stopped!: () => void;
        const tries: Record<string, number> = {};
        flow.finishMove.mockImplementation(async (id: string) => {
          tries[id] = (tries[id] ?? 0) + 1;
          return id === "m1" ? { kind: "needsUser" as const } : tries[id] === 1 ? refused : done;
        });
        flow.dismissMove.mockImplementation(() => new Promise<null>((resolve) => (stopped = () => resolve(null))));
        f.update([unfinished, second], true);
        await vi.waitFor(() => expect(tries).toEqual({ m1: 1, m2: 1 }));
        const leaving = f.dismiss("m1");
        // m2's retry falls due while m1's stop runs.
        await tick(RETRY_MS);
        expect(tries.m2).toBe(1);
        stopped();
        await leaving;
        await tick(0);
        await vi.waitFor(() => expect(tries.m2).toBe(2));
        f.dispose();
      } finally {
        vi.useRealTimers();
      }
    });

    it("refused, it runs again RETRY_MS later; a finishable move is never out of sight for longer without a try pending or its line", async () => {
      vi.useFakeTimers();
      try {
        const { f, flow, tick } = blockable(Array(MAX_TRIES).fill(refused));
        f.update([unfinished], true);
        for (let i = 1; i <= MAX_TRIES; i++) {
          await vi.waitFor(() => expect(flow.finishMove).toHaveBeenCalledTimes(i));
          await vi.advanceTimersByTimeAsync(0);
          const shown = f.lines.some((l) => l.id === "m1");
          expect(shown || vi.getTimerCount() > 0, `after try ${i}`).toBe(true);
          if (i < MAX_TRIES) {
            expect(shown).toBe(false);
            await tick(RETRY_MS);
          }
        }
        expect(f.lines).toMatchObject([{ id: "m1", kind: "needsUser" }]);
        await tick(10 * RETRY_MS);
        expect(flow.finishMove).toHaveBeenCalledTimes(MAX_TRIES);
        f.dispose();
      } finally {
        vi.useRealTimers();
      }
    });
  });
});
