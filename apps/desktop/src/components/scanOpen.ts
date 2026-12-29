// Whether a full-screen scanner is open, whichever page opened it. It is no sheet, and a live native camera hides
// what is under it: nothing may open there by itself.

import { useLayoutEffect, useSyncExternalStore } from "react";

let open = 0;
const listeners = new Set<() => void>();
const hold = (by: number) => {
  open += by;
  listeners.forEach((l) => l());
};

export function useHoldScan() {
  useLayoutEffect(() => {
    hold(1);
    return () => hold(-1);
  }, []);
}

export const useScanOpen = (): boolean =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => void listeners.delete(l);
    },
    () => open > 0,
  );
