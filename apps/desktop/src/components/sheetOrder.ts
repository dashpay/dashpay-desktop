// Every sheet, in place or in the layer, numbered as it opens. A toast alert hides under a sheet
// opened after it (toast.tsx). No imports: toast.tsx is reached from e2e helpers, which load no
// assets.

let seq = 0;
/** Each open sheet's number and its panel. */
const open = new Map<number, Element | null>();
const watchers = new Set<() => void>();
const changed = () => watchers.forEach((w) => w());

/** Numbers a sheet as it opens; the returned function closes it. */
export function sheetOpened(panel: Element | null = null): () => void {
  const id = ++seq;
  open.set(id, panel);
  changed();
  return () => {
    open.delete(id);
    changed();
  };
}

/** The number the newest sheet opened so far was given (0: none yet). */
export const lastSheetOpened = () => seq;

/** The number of the newest sheet open now (0: none open). */
export const newestOpenSheet = () => (open.size ? Math.max(...open.keys()) : 0);

/** Whether another open sheet covers sheet `id`: one drawn inside it, or one opened after it that it is not
 * drawn inside. By place first, as React numbers the inner sheet first when both open in one render. */
export function sheetCovered(id: number, panel: Element | null): boolean {
  if (id === 0) return false;
  for (const [n, at] of open) {
    if (n === id) continue;
    if (at && panel) {
      if (panel.contains(at)) return true;
      if (at.contains(panel)) continue;
    }
    if (n > id) return true;
  }
  return false;
}

export function watchSheets(w: () => void) {
  watchers.add(w);
  return () => void watchers.delete(w);
}
