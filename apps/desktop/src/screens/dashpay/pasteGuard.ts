// A Paste whose clipboard read answers late must not change a field the user has since edited. (A field
// that is gone takes no answer at all: PasteButton drops answers once it is unmounted.)

export interface PasteGuard {
  /** The Paste button was pressed (a click, however it came): its answer is for the field as it is now. */
  start(): void;
  /** The field was edited by hand: an answer still out is stale. */
  edit(): void;
  /** Whether an answer arriving now may fill the field; each start is answered once. */
  accept(): boolean;
}

export function pasteGuard(): PasteGuard {
  let generation = 0;
  let started: number | null = null;
  return {
    start: () => void (started = generation),
    edit: () => void generation++,
    accept: () => {
      const ok = started === null || started === generation;
      started = null;
      return ok;
    },
  };
}
