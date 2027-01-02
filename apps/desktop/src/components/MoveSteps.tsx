import type { ReactNode } from "react";
import { stoppedText } from "../api/stoppedText";
import { useT } from "../i18n";
import type { MoveStep } from "../transfer/progress";
import { VisuallyHidden } from "./basics";

const marks = { done: "✓", current: "●", upcoming: "○", waiting: "…", failed: "×" };

export function MoveSteps({ steps, testId, refusal }: { steps: readonly MoveStep[]; testId: string; refusal?: { text: ReactNode; testId: string; id?: string } }) {
  const tr = useT();
  if (!steps.length) return null;
  return (
    <ol role="list" aria-label={tr("transfer.shielded.progress.label")} aria-live="polite" className="move-steps" data-testid={testId}>
      {steps.map((step) => (
        <li key={step.stage} data-stage={step.stage} data-state={step.state} aria-current={step.state === "current" ? "step" : undefined}>
          <span className="move-step-mark" aria-hidden="true">{marks[step.state]}</span>
          <div>
            <span>{tr(`transfer.shielded.progress.stage.${step.stage}`)}</span>
            <VisuallyHidden>{tr(`transfer.shielded.progress.state.${step.state}`)}</VisuallyHidden>
            {step.state === "failed" && (refusal || step.code) && (
              <p className="form-problem" role="alert" id={refusal?.id} data-testid={refusal?.testId}>
                {refusal?.text ?? stoppedText("transfer.shielded.progress.errorCode", step.code ?? "")}
              </p>
            )}
          </div>
        </li>
      ))}
    </ol>
  );
}
