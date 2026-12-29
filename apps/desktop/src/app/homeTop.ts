// What Home's bar shows of the balance once the balance itself has scrolled under it: the total as
// Home draws it, and whether it is under the bar now. Overview writes it; the top bar reads it.

import { useSyncExternalStore } from "react";

export interface HomeTop {
  /** The total as the hero shows it (already masked in discreet mode); empty while there is none. */
  text: string;
  /** The wallet whose Home wrote `text`: the bar shows it only while that wallet is the one selected. */
  wallet: string;
  unit: string;
  /** The hero's total is under the bar. */
  mini: boolean;
}

let state: HomeTop = { text: "", unit: "", wallet: "", mini: false };
const listeners = new Set<() => void>();

function set(next: Partial<HomeTop>) {
  const merged = { ...state, ...next };
  if (merged.text === state.text && merged.unit === state.unit && merged.wallet === state.wallet && merged.mini === state.mini) return;
  state = merged;
  for (const listener of listeners) listener();
}

export const setHomeTotal = (text: string, unit: string, wallet: string) => set({ text, unit, wallet });
export const setHomeMini = (mini: boolean) => set({ mini });

/** What the bar shows for `wallet`, the one selected now: nothing of another wallet's Home, from the
 * first frame after a switch until the selected wallet's Home writes its own. */
export function useHomeTop(wallet: string | undefined): HomeTop {
  const top = useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
  return ownTop(top, wallet);
}

const NONE: HomeTop = { text: "", unit: "", wallet: "", mini: false };

/** `top` as the bar shows it for `wallet`: nothing when another wallet's Home wrote it. */
export const ownTop = (top: HomeTop, wallet: string | undefined): HomeTop => (top.wallet === wallet ? top : NONE);

/** What Home last wrote, whichever wallet's it was. */
export const homeTopNow = (): HomeTop => state;
