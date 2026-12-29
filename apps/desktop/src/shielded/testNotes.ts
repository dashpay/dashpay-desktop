// Tests: a spend quote as the engine answers it over a set of notes (`send_quote` / `unshield_quote` →
// `select_notes_with_fee`), priced per action by the fixture's model of the library's note selection,
// and refused when the notes are more than one transition carries.

import type { ShieldedMoveOutcome, ShieldedMoveTo, ShieldedMoveView, ShieldedSpendOutcome, ShieldedSpendQuote } from "../api/generated/types";
import { SHIELDED_CODES } from "../api/pending";
import { MAX_SPEND_NOTES, mostInOneMove, movePlan, noteSelection, wholeMove } from "../fixture/shielded";
import { appError } from "../onboarding/testWorld";

/** The balance's notes, in credits, by how many there are: 1.25 tDASH each time. */
export const NOTE_SETS = {
  2: [100_000_000_000n, 25_000_000_000n],
  3: [100_000_000_000n, 20_000_000_000n, 5_000_000_000n],
  5: [60_000_000_000n, 30_000_000_000n, 20_000_000_000n, 10_000_000_000n, 5_000_000_000n],
} as const;

export const NOTES_BALANCE = 125_000_000_000n;

export function engineSpendQuote(notes: readonly bigint[], credits: string): ShieldedSpendQuote {
  const c = BigInt(credits);
  let fee: bigint;
  let taken: number;
  try {
    ({ fee, taken } = noteSelection(notes, c));
  } catch (e) {
    const available = String(notes.reduce((n, v) => n + v, 0n));
    throw appError(SHIELDED_CODES.insufficientFunds, { kind: "credits", needed: String((e as { needed: bigint }).needed), available });
  }
  if (taken > MAX_SPEND_NOTES) throw appError(SHIELDED_CODES.tooManyNotes, { kind: "spendNotes", notes: taken, max: MAX_SPEND_NOTES, most: String(mostInOneMove(notes, 0n)) });
  const total = String(c + fee);
  return { credits, feeCredits: String(fee), totalCredits: total, expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: total }, transitions: 1 };
}

/** Six notes of 1 and three of 0.5 (7.5 tDASH): one transition moves the six. */
export const NINE_NOTES: readonly bigint[] = [...Array<bigint>(6).fill(100_000_000_000n), ...Array<bigint>(3).fill(50_000_000_000n)];

/** A move's quote as the engine answers it (`shielded_move::move_plan`) over `notes`, priced at the
 * fixture's protocol: the plan's totals, or `insufficient_funds` whose figures give the most it moves. */
export function engineMoveQuote(notes: readonly bigint[], credits: string): ShieldedSpendQuote {
  const c = BigInt(credits);
  const whole = wholeMove(notes, 0n).credits;
  const free = notes.reduce((n, v) => n + v, 0n);
  if (c > whole) throw appError(SHIELDED_CODES.insufficientFunds, { kind: "credits", needed: String(c + free - whole), available: String(free) });
  const steps = movePlan(notes, c, 0n)!;
  const fee = steps.reduce((n, s) => n + s.fee, 0n);
  const total = String(c + fee);
  return { credits, feeCredits: String(fee), totalCredits: total, expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: total }, transitions: steps.length };
}

/** A move's view, one transition done unless `v` says otherwise. */
export function moveView(v: Partial<ShieldedMoveView>): ShieldedMoveView {
  return { id: null, to: "core", address: "", credits: "10000000000", feeCredits: "20000000", movedCredits: "10000000000", leftCredits: "0", remainingCredits: "0", expectedDuffs: null, transitions: 1, doneTransitions: 1, state: "done", createdAt: 0, steps: ["10000000000"], activities: [], canFinish: false, resolving: false, ...v };
}

/** A move of one transition as the engine answers it: the ordinary spend's outcome (`shielded_move::start`). */
export function moveOfSpend(to: ShieldedMoveTo, o: ShieldedSpendOutcome & { record?: string | null }): ShieldedMoveOutcome {
  const done = o.state === "done";
  return { view: moveView({ to, address: o.to, credits: o.credits, movedCredits: done ? o.credits : "0", doneTransitions: done ? 1 : 0, state: done ? "done" : "pending" }), balance: o.balance, stopped: null, ...(o.pendingDispatch ? { pendingDispatch: o.pendingDispatch } : {}), unresolved: o.unresolved, pendingReason: o.pendingReason, record: o.record ?? null };
}

/** `api.shieldedMove` as a move of one transition: the API's own `unshieldToCore` or `unshieldToPlatform`. */
export function moveThrough(api: { unshieldToCore: (...a: never[]) => Promise<ShieldedSpendOutcome>; unshieldToPlatform: (...a: never[]) => Promise<ShieldedSpendOutcome> }) {
  type Call = (w: string, c: string, to: string | null, g: string, confirm: boolean, progressId?: number) => Promise<ShieldedSpendOutcome>;
  return async (w: string, to: ShieldedMoveTo, c: string, g: string, confirm: boolean, progressId?: number): Promise<ShieldedMoveOutcome> =>
    moveOfSpend(to, await ((to === "core" ? api.unshieldToCore : api.unshieldToPlatform) as unknown as Call)(w, c, null, g, confirm, progressId));
}
