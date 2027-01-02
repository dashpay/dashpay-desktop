import { expect, test, vi } from "vitest";
import type { MoveStage } from "../api/generated/types";
import { DIRECT_STEPS, FUNDED_STEPS, reached, recordSendProgress, span, WAITING_STEPS, waitsForDash, watchSendSteps, type SendStep } from "./sendSteps";

const told = (progressId: number, stage: MoveStage) => recordSendProgress({ kind: "moveProgress", network: "testnet", walletId: "w", progressId, stage, status: { kind: "running" }, canCancel: false });

test("a payment never goes back a step, nor to one it does not have", () => {
  const at = { steps: DIRECT_STEPS, at: "prepare" as const };
  expect(reached(at, "confirm").at).toBe("confirm");
  expect(reached(at, "check")).toBe(at);
  expect(reached(at, "arrive")).toBe(at);
});

test("a send is told its own steps, until it ends", () => {
  const onStep = vi.fn<(step: SendStep) => void>();
  const { id, end } = watchSendSteps(onStep);
  told(id, "checkTransfer");
  told(id, "shieldedProof");
  told(id + 1, "platformSubmission");
  waitsForDash(undefined);
  expect(onStep.mock.calls.flat()).toEqual(["check", "prepare"]);
  told(id, "platformSubmission");
  waitsForDash(id);
  expect(onStep.mock.calls.flat()).toEqual(["check", "prepare", "confirm", "arrive"]);
  end();
  told(id, "platformSubmission");
  waitsForDash(id);
  expect(onStep).toHaveBeenCalledTimes(4);
});

test("a move handed over is not yet Dash waited for", () => {
  const at = { steps: FUNDED_STEPS, at: "prepare" as const };
  expect(reached(at, "confirm")).toBe(at);
  expect(reached(at, "arrive").at).toBe("arrive");
});

test("the steps' parts follow each other and fill the bar", () => {
  for (const steps of [DIRECT_STEPS, FUNDED_STEPS, WAITING_STEPS]) {
    const spans = steps.map((at) => span({ steps, at }));
    expect(spans[0].from).toBe(0);
    expect(spans.at(-1)!.to).toBe(1);
    spans.slice(1).forEach((s, i) => expect(s.from).toBe(spans[i].to));
  }
});
