// The steps of a payment the Shielded balance makes or funds, as its confirm sheet shows them. The engine tells its own
// stages (`moveProgress` events) by the id the send was given; the steps after them are the sheet's.

import type { AppEvent, MoveStage } from "../api/generated/types";

export type SendStep = "check" | "prepare" | "confirm" | "arrive" | "send";

/** One send from Shielded pays it. */
export const DIRECT_STEPS = ["check", "prepare", "confirm"] as const satisfies readonly SendStep[];
/** Dash moves to the Dash wallet first, and the payment follows from there. */
export const FUNDED_STEPS = ["check", "prepare", "arrive", "send"] as const satisfies readonly SendStep[];
/** Dash already on its way pays it. */
export const WAITING_STEPS = ["arrive", "send"] as const satisfies readonly SendStep[];

/** Where a payment is: `at`, one of `steps`. */
export interface SendProgress {
  steps: readonly SendStep[];
  at: SendStep;
}

/** `progress` at `to`; itself where that is no step of it, or not a later one. */
export function reached(progress: SendProgress, to: SendStep): SendProgress {
  return progress.steps.indexOf(to) > progress.steps.indexOf(progress.at) ? { ...progress, at: to } : progress;
}

/** About how long each step takes, in seconds: a proof took 4 to 17 s on a computer, its confirmation 3 s. */
export const STEP_SECS: Record<SendStep, number> = { check: 2, prepare: 12, confirm: 5, arrive: 12, send: 3 };

/** The part of the whole the steps before `at` take, and `at`'s own, from 0 to 1. */
export function span({ steps, at }: SendProgress): { from: number; to: number } {
  const secs = (of: readonly SendStep[]) => of.reduce((sum, s) => sum + STEP_SECS[s], 0);
  const i = steps.indexOf(at);
  return { from: secs(steps.slice(0, i)) / secs(steps), to: secs(steps.slice(0, i + 1)) / secs(steps) };
}

/** The step each engine stage is. `reached` leaves out one the payment does not have. */
const STAGES: Partial<Record<MoveStage, SendStep>> = { checkTransfer: "check", shieldedProof: "prepare", platformSubmission: "confirm" };

const watched = new Map<number, (step: SendStep) => void>();

/** Calls `onStep` with each step told of the send given `id`, until `end`. */
export function watchSendSteps(onStep: (step: SendStep) => void): { id: number; end: () => void } {
  const id = crypto.getRandomValues(new Uint32Array(1))[0];
  watched.set(id, onStep);
  return { id, end: () => void watched.delete(id) };
}

/** The payment whose move was given `id` starts to wait for Dash that is not there yet, moved for it or before it. */
export function waitsForDash(id: number | undefined) {
  if (id !== undefined) watched.get(id)?.("arrive");
}

export function recordSendProgress({ progressId, stage }: Extract<AppEvent, { kind: "moveProgress" }>) {
  const step = STAGES[stage];
  if (step) watched.get(progressId)?.(step);
}
