import { useLayoutEffect, type RefObject } from "react";

/** A review row's figure: an amount and its unit, set on one line (compact-polish.css). */
export const FIGURES = ':is(.confirm, .review-summary, .review-rows) .detail-value > :is(.amount, bdi[dir="ltr"])';

/** The figure's type a size smaller, then another, then its label's room given to it (the label may take two
 * lines); only past the last does its unit take the next line. */
export const FIT_STEPS = ["1", "2", "label", "wrap"] as const;

/** Steps `figure`'s type down while it runs past its value cell, from its own size. */
export function fitFigure(figure: HTMLElement) {
  figure.removeAttribute("data-fit");
  const cell = figure.parentElement;
  if (!cell) return;
  for (const step of FIT_STEPS) {
    if (figure.getBoundingClientRect().width <= cell.clientWidth + 0.5) return;
    figure.setAttribute("data-fit", step);
  }
}

/** On a phone, every review figure under `root` keeps its figure and unit on one line: while one runs past its cell
 * its type steps down, never cut. Each step is taken before the frame that would show the figure otherwise is
 * painted: as the sheet first lays out, as its rows change (a mutation is seen before the next paint), as <html>
 * changes (its text size) or resizes (the window's width; as the shallowest box, the boxes a fit resizes after it
 * are delivered again in the same frame, so no ResizeObserver loop), and as fonts load. */
export function useFitFigures(root: RefObject<HTMLElement | null>, on: boolean) {
  useLayoutEffect(() => {
    const el = root.current;
    if (!on || !el) return;
    const fitAll = () => el.querySelectorAll<HTMLElement>(FIGURES).forEach(fitFigure);
    fitAll();
    const viewport = document.documentElement;
    let width = viewport.clientWidth;
    const sized = new ResizeObserver(() => {
      if (viewport.clientWidth === width) return;
      width = viewport.clientWidth;
      fitAll();
    });
    sized.observe(viewport);
    const changed = new MutationObserver(fitAll);
    changed.observe(el, { subtree: true, childList: true, characterData: true });
    changed.observe(viewport, { attributes: true });
    document.fonts?.addEventListener("loadingdone", fitAll);
    return () => {
      sized.disconnect();
      changed.disconnect();
      document.fonts?.removeEventListener("loadingdone", fitAll);
    };
  }, [root, on]);
}
