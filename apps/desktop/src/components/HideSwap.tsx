import type { ReactNode } from "react";
import { useClosing } from "./sheetExit";

/** A phone's figures as its balances are hidden or shown (Home's card): the one leaving fades out over
 * the one arriving, both in one box as wide as the wider, so nothing moves while they cross. Once the
 * fade ends the box is the arriving figure's own: a folded strip's cell, sized by its figure, follows
 * it. The leaving one is out of the accessibility tree and gone at its end, or at once if its fade is
 * cancelled (it is invisible without it); one drawn hidden from the start never draws the other. Lock,
 * leaving the app, reduced motion and a page change swap at once (`useClosing`).
 * `layer` is each layer's own class, for the layout its parent gives its content. */
export function HideSwap({ hidden, shown, masked, layer }: { hidden: boolean; shown: ReactNode; masked: ReactNode; layer?: string }) {
  const figures = useClosing(!hidden, true);
  const mask = useClosing(hidden, true);
  const fading = figures.closing || mask.closing;
  const draw = (key: string, state: ReturnType<typeof useClosing>, content: ReactNode) =>
    state.shown && (
      <span
        key={key}
        className={["hide-layer", layer, state.closing ? "hide-layer-out" : fading ? "hide-layer-in" : ""].filter(Boolean).join(" ")}
        aria-hidden={state.closing || undefined}
        inert={state.closing || undefined}
        data-testid={state.closing ? "hide-leaving" : undefined}
        onAnimationEnd={(e) => {
          if (state.closing && e.target === e.currentTarget && e.animationName === "hide-layer-out") state.end();
        }}
        ref={(el) => {
          if (!el) return;
          // A copy shown again (a press in the frame its fade was cancelled) fades as any other.
          if (!state.closing) {
            el.style.animation = "";
            return;
          }
          // A cancelled fade out (reduced motion turned on, a hidden ancestor) may not start again: the
          // layer stays at its own opacity 0 until it is gone. The arrival a reversed press cancels is
          // not it: the copy fades out from there.
          const cancelled = (e: AnimationEvent) => {
            if (e.target !== el || e.animationName !== "hide-layer-out") return;
            el.style.animation = "none";
            state.end();
          };
          el.addEventListener("animationcancel", cancelled);
          return () => el.removeEventListener("animationcancel", cancelled);
        }}
      >
        {content}
      </span>
    );
  return (
    <span className="hide-swap" data-fading={fading || undefined}>
      {draw("figures", figures, shown)}
      {draw("mask", mask, masked)}
    </span>
  );
}
