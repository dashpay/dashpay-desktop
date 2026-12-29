// A move out of Shielded of several transitions (dw-engine `shielded_move`) that stopped part way with
// the rest still to run is pending: the wallet finishes it by itself, under a grant the vault issues
// with no credential for exactly what is left of the reviewed total, at most `MAX_TRIES` times a
// session. Where the vault would ask, or once those tries are spent, Home's line offers Finish, which asks. A move that stopped for
// good says once what moved and what stays in Shielded. Every line's figures are the engine's at the
// read: what the move's transitions delivered, and what of its notes is still in Shielded; a move with
// nothing left in Shielded has no line. Dismissing one stops the move: what is left stays in Shielded.

import type { ShieldedMoveView } from "../api/generated/types";
import { Model } from "../onboarding/model";
import type { StepSummary } from "../components/stepSummary";
import { namedElsewhere, type NamedRequest } from "../tools/grant";
import type { QuietFinish } from "../shielded/flow";
import type { ShieldedMoveOutcome } from "../api/generated/types";
import { MAX_TRIES, NEEDS_USER_RECHECK_MS, RETRY_MS } from "./pendingFinish";

export interface MoveFinishing {
  readonly quietBlocked: boolean;
  /** Called when the flow changes: a finish waiting on it may run once it is free. */
  subscribe?(listener: () => void): () => void;
  /** `to`: where the rest goes, shown in the prompt when it asks. */
  finishMove(id: string, remainingCredits: string, quiet: boolean, to?: string, named?: NamedRequest): Promise<QuietFinish<ShieldedMoveOutcome>>;
  dismissMove(id: string): Promise<unknown>;
}

/** A move Home names: `needsUser`, only the user's Finish runs the rest; `waiting`, nothing runs it while
 * a payment of unknown outcome lost its record (the engine refuses a finish then); `stalled`, a note
 * received since takes its notes' place, so a finish would refuse until that note is spent: no Finish
 * until it can work; `stopped`, it ended part way; `unreadable`, another version of the app wrote it
 * and this one never runs it. */
export interface MoveLine {
  id: string;
  kind: "needsUser" | "waiting" | "stalled" | "stopped" | "unreadable";
  moved: string;
  left: string;
  remaining: string;
  /** The move's own address: where the rest goes. */
  address: string;
  /** A `stalled` move waits for its address to be the wallet's again, which a sync resolves: it reads as
   * syncing, not as something to act on. */
  syncing: boolean;
}

const lineOf = (m: ShieldedMoveView, kind: MoveLine["kind"], remaining: string): MoveLine => ({ id: m.id!, kind, moved: m.movedCredits, left: m.leftCredits, remaining, address: m.address, syncing: kind === "stalled" && m.resolving });

interface Entry {
  tries: number;
  lastTry: number;
  needsUser: boolean;
}

export class MoveFinisher extends Model {
  private readonly entries = new Map<string, Entry>();
  private readonly stopped = new Map<string, MoveLine>();
  private moves: readonly ShieldedMoveView[] = [];
  private unrecorded = false;
  private ready = false;
  private running: string | null = null;
  /** The words of a move's own Finish, for the PIN step it may ask (set by the screen that shows it). */
  describe: ((m: ShieldedMoveView) => StepSummary) | null = null;

  /** Whether a finish or a × of the finisher's own is running. */
  get busy(): boolean {
    return this.running !== null;
  }
  #timer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly flow: MoveFinishing,
    private readonly now: () => number = Date.now,
  ) {
    super();
    // The flow the user was using is free again: a finish waiting on it may run.
    flow.subscribe?.(() => !flow.quietBlocked && this.#next());
  }

  /** The lines Home shows. */
  get lines(): MoveLine[] {
    const open = this.moves
      .filter((m) => m.id !== null && m.state === "unfinished" && BigInt(m.leftCredits) > 0n && (this.unrecorded || !m.canFinish || this.asksUser(m.id)))
      .map((m) => lineOf(m, this.unrecorded ? "waiting" : m.canFinish ? "needsUser" : "stalled", m.remainingCredits));
    const other = this.moves.filter((m) => m.id !== null && m.state === "unreadable").map((m) => lineOf(m, "unreadable", "0"));
    return [...open, ...this.stopped.values(), ...other];
  }

  /** Only the user's Finish runs `id` now: the vault would ask, or the quiet finishes this session gave up. */
  private asksUser(id: string) {
    const e = this.entries.get(id);
    return e !== undefined && (e.needsUser || e.tries >= MAX_TRIES);
  }

  /** A new read of the moves: an unfinished one is finished quietly when its turn comes. */
  update(moves: readonly ShieldedMoveView[] | null | undefined, ready: boolean, unrecorded = false) {
    this.moves = moves ?? [];
    this.unrecorded = unrecorded;
    this.ready = ready;
    this.changed();
    this.#next();
  }

  /** Tests: stop the wake-up timer. */
  dispose() {
    if (this.#timer) clearTimeout(this.#timer);
    this.#timer = null;
  }

  /** When `e`'s move may be tried next (ms), or `null` for never by itself. */
  #nextTry(e: Entry): number | null {
    if (e.tries >= MAX_TRIES) return null;
    return e.lastTry === 0 ? 0 : e.lastTry + (e.needsUser ? NEEDS_USER_RECHECK_MS : RETRY_MS);
  }

  /** The moves a quiet finish may run, in order, with when each may be tried next. */
  #candidates(): { m: ShieldedMoveView; e: Entry; at: number }[] {
    if (!this.ready || this.unrecorded) return [];
    return this.moves.flatMap((m) => {
      if (m.id === null || m.state !== "unfinished" || !m.canFinish) return [];
      const e = this.entries.get(m.id) ?? { tries: 0, lastTry: 0, needsUser: false };
      const at = this.#nextTry(e);
      return at === null ? [] : [{ m, e, at }];
    });
  }

  /** Runs the first move due while the flow is free; else wakes when the next one falls due. */
  #next() {
    if (this.running !== null) return;
    const now = this.now();
    const due = this.flow.quietBlocked ? undefined : this.#candidates().find((c) => c.at <= now);
    if (due) {
      void this.run(due.m, due.e, true).then((ran) => (ran ? this.#next() : this.#wake(this.now() + RETRY_MS)));
      return;
    }
    this.#wake(Math.min(...this.#candidates().map((c) => c.at).filter((t) => t > now)));
  }

  /** Runs `#next` at `at` (ms), in place of any wake-up set before. A busy flow's freeing runs it sooner. */
  #wake(at: number) {
    if (this.#timer) clearTimeout(this.#timer);
    this.#timer = null;
    const now = this.now();
    if (!Number.isFinite(at)) return;
    this.#timer = setTimeout(() => {
      this.#timer = null;
      this.#next();
    }, at - now);
  }

  /** The user's Finish of `id`: it asks. */
  async byUser(id: string) {
    const m = this.moves.find((x) => x.id === id);
    if (!m || !m.canFinish || this.unrecorded || this.running !== null) return;
    await this.run(m, this.entries.get(id) ?? { tries: 0, lastTry: 0, needsUser: true }, false);
    // A quiet try that fell due meanwhile found the finisher running: it runs now.
    this.#next();
  }

  /** The user has seen that `id` stopped part way. */
  seen(id: string) {
    if (this.stopped.delete(id)) this.changed();
  }

  /** The user's ×: a stopped line is seen; any other stops the move, what is left staying in Shielded. */
  async dismiss(id: string) {
    if (this.stopped.has(id)) return this.seen(id);
    if (this.running !== null) return;
    this.running = id;
    this.changed();
    try {
      await this.flow.dismissMove(id);
      this.moves = this.moves.filter((m) => m.id !== id);
      this.entries.delete(id);
    } catch {
      // The line stays, and the move waits for the user's Finish or × again: no quiet finish runs it.
      const e = this.entries.get(id) ?? { tries: 0, lastTry: 0, needsUser: false };
      this.entries.set(id, { ...e, needsUser: true, tries: Math.max(e.tries, MAX_TRIES), lastTry: this.now() });
    } finally {
      this.running = null;
      this.changed();
      this.#next();
    }
  }

  /** Whether the flow ran the finish (`false`: it was busy). */
  private async run(m: ShieldedMoveView, e: Entry, quiet: boolean): Promise<boolean> {
    const id = m.id!;
    this.running = id;
    this.entries.set(id, { ...e, lastTry: this.now() });
    try {
      const said = quiet ? undefined : this.describe?.(m);
      const got = said ? await this.flow.finishMove(id, m.remainingCredits, quiet, m.address, namedElsewhere(said)) : await this.flow.finishMove(id, m.remainingCredits, quiet, m.address);
      const entry = this.entries.get(id)!;
      // Nothing ran: no try is spent, and the flow's being free again runs it.
      if (got.kind === "busy") {
        entry.lastTry = e.lastTry;
        return false;
      }
      // A try counts from when it ended: a user's Finish may have waited on the passphrase for long.
      entry.lastTry = this.now();
      if (got.kind === "needsUser") entry.needsUser = true;
      else if (got.kind === "refused") entry.tries += 1;
      else {
        entry.needsUser = false;
        const v = got.outcome.view;
        if (v.state === "stopped" && BigInt(v.leftCredits) > 0n) this.stopped.set(id, lineOf(v, "stopped", "0"));
        else if (v.state === "unfinished") entry.tries += 1;
      }
      return true;
    } finally {
      this.running = null;
      this.changed();
    }
  }
}

const finishers = new Map<string, MoveFinisher>();

/** The wallet's finisher, kept while the app runs. */
export function moveFinisherFor(walletId: string, flow: MoveFinishing): MoveFinisher {
  let f = finishers.get(walletId);
  if (!f) {
    f = new MoveFinisher(flow);
    finishers.set(walletId, f);
  }
  return f;
}

/** Tests: forget every finisher. */
export function resetMoveFinishers() {
  finishers.clear();
}
