// After an unlock the lock screen stays drawn, its controls off, while the wallet's views mount under
// it unseen, until Home is drawn (another page on top: once the wallet is read) or `UNLOCK_COVER_MS`
// has passed (app/App.tsx). It begins only once the engine said the vault opened.

import { useEffect, useSyncExternalStore } from "react";

export const UNLOCK_COVER_MS = 1_500;

/** What Home waits for before it counts as drawn: its total's figures and its history's first read. */
type Part = "figures" | "history";
const ready: Record<Part, boolean> = { figures: false, history: false };
let drawnAt = -1;
const listeners = new Set<() => void>();

/** A part of Home says whether it is drawn; Home is drawn once every part is. */
export function useHomeReady(part: Part, shown: boolean) {
  useEffect(() => {
    ready[part] = shown;
    if (ready.figures && ready.history) {
      drawnAt = performance.now();
      listeners.forEach((l) => l());
    }
    return () => {
      ready[part] = false;
    };
  }, [part, shown]);
}

/** When Home was last drawn, on `performance.now()`'s clock. */
export function useHomeDrawnAt(): number {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => drawnAt,
  );
}
