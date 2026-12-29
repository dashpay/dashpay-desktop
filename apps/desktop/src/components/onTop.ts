/** Drawn over the page, but a press goes through it: a toast, and what is on its way out. */
const LETS_THROUGH = ".toast, .sheet-leaving, [data-closing]";

const holds = (r: DOMRect, x: number, y: number) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;

/** Whether a press at (`x`, `y`) would land on `el`, or in it, and the user sees that point. */
function topAt(el: Element, x: number, y: number): boolean {
  const view = window.visualViewport;
  const [left, top] = [view?.offsetLeft ?? 0, view?.offsetTop ?? 0];
  if (x < left || y < top || x > left + (view?.width ?? window.innerWidth) || y > top + (view?.height ?? window.innerHeight)) return false;
  const hit = document.elementFromPoint(x, y);
  return !!hit && el.contains(hit) && ![...document.querySelectorAll(LETS_THROUGH)].some((over) => holds(over.getBoundingClientRect(), x, y));
}

/** Which ends of the text in `el` the user sees right now, whatever lies over the page: the middle of its first and
 * of its last line is on screen, with nothing on top. Asked of the page itself, so that no list of what can cover it
 * is needed; onTop.test.ts knows the fixed layers that let presses through. */
export function linesOnTop(el: Element): { first: boolean; last: boolean } {
  const range = document.createRange();
  range.selectNodeContents(el);
  const lines = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0);
  if (lines.length === 0) return { first: false, last: false };
  const at = (r: DOMRect) => topAt(el, r.left + r.width / 2, r.top + r.height / 2);
  return {
    first: at(lines.reduce((a, b) => (b.top < a.top ? b : a))),
    last: at(lines.reduce((a, b) => (b.bottom > a.bottom ? b : a))),
  };
}
