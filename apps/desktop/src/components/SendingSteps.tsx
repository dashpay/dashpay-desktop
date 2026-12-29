import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { span, STEP_SECS, type SendProgress } from "../payments/sendSteps";
import { VisuallyHidden } from "./basics";
import { VectorIcon } from "./icons/vector";

const LONG_MS = 60_000;

/** The bar's exponential curve: drawn as this many lines, over this many times the step's usual length. */
const SAMPLES = 60;
const LIVES = 6;

/** A payment under way: a bar and its steps. The steps are what happened. Within one the bar goes on by the clock alone,
 * exponentially slower towards the step's end, and never reaches it; a step done sooner has it catch up. `room`: the height it takes at least, in px. */
export function SendingSteps({ progress, room }: { progress: SendProgress; room: number }) {
  const t = useT();
  const { steps, at } = progress;
  const now = steps.indexOf(at);
  const block = useRef<HTMLDivElement>(null);
  const fill = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    block.current?.scrollIntoView({ block: "nearest" });
  }, []);
  useLayoutEffect(() => {
    const bar = fill.current;
    if (!bar) return;
    const { from, to } = span(progress);
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
      bar.style.transform = `scaleX(${(from + to) / 2})`;
      return;
    }
    const start = new DOMMatrix(getComputedStyle(bar).transform).a;
    const end = from + (to - from) * 0.95;
    const curve = Array.from({ length: SAMPLES + 1 }, (_, i) => ({ transform: `scaleX(${i === 0 ? start : end - (end - from) * Math.exp((-LIVES * i) / SAMPLES)})` }));
    bar.style.transform = curve[SAMPLES].transform;
    const run = bar.animate(curve, { duration: STEP_SECS[at] * 1000 * LIVES });
    return () => {
      bar.style.transform = getComputedStyle(bar).transform;
      run.cancel();
    };
  }, [progress, at]);
  const [long, setLong] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setLong(true), LONG_MS);
    return () => window.clearTimeout(timer);
  }, []);
  return (
    <div ref={block} className="sending-steps" style={{ minHeight: room || undefined }} data-testid="pay-sending-steps">
      <div className="sending-bar" aria-hidden="true">
        <div ref={fill} className="sending-bar-fill" />
      </div>
      <ol role="list" aria-label={t("pay.confirm.steps.label")}>
        {steps.map((step, i) => {
          const state = i < now ? "done" : i === now ? "current" : "upcoming";
          return (
            <li key={step} data-step={step} data-state={state} aria-current={state === "current" ? "step" : undefined}>
              <span className="sending-mark" aria-hidden="true">
                {state === "done" ? <VectorIcon name="check" size={16} /> : state === "current" ? <span className="spinner" /> : null}
              </span>
              <span>{t(`pay.confirm.steps.${step}`)}</span>
              {state === "done" && <VisuallyHidden>{t("transfer.shielded.progress.state.done")}</VisuallyHidden>}
            </li>
          );
        })}
      </ol>
      <p className="sending-hint" role="status" data-testid="pay-sending-hint">{t(long ? "pay.confirm.steps.long" : "pay.confirm.steps.usual")}</p>
    </div>
  );
}
