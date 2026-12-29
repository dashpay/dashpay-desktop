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

/** The steps an engine stage may be: which one is the payment's own to say. */
const STAGES: Partial<Record<MoveStage, readonly SendStep[]>> = {
  checkTransfer: ["check"],
  shieldedProof: ["prepare"],
  platformSubmission: ["confirm", "arrive"],
};

const watched = new Map<number, (stage: MoveStage) => void>();

/** Calls `onStep` as the engine reaches a step of `steps`, for the send given `id`, until `end`. */
export function watchSendSteps(steps: readonly SendStep[], onStep: (step: SendStep) => void): { id: number; end: () => void } {
  const id = crypto.getRandomValues(new Uint32Array(1))[0];
  watched.set(id, (stage) => {
    const step = STAGES[stage]?.find((s) => steps.includes(s));
    if (step) onStep(step);
  });
  return { id, end: () => void watched.delete(id) };
}

export function recordSendProgress(event: Extract<AppEvent, { kind: "moveProgress" }>) {
  watched.get(event.progressId)?.(event.stage);
}
