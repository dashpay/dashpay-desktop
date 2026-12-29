// The list More has pushed over its hub, apart from the More screen so the tab bar can reset it
// without loading that screen (app/lazyScreens.ts).

import { useSyncExternalStore } from "react";

/** The lists pushed over the hub. */
export type Section = "settings" | "tools" | "help" | "advanced" | "spend";

// The list the hub had open when a row on it opened a page: Back to the hub shows it again. A tab
// bar tap on More starts at the hub (resetMore).
let openSection: Section | null = null;
const sectionWatchers = new Set<() => void>();
export const setOpenSection = (s: Section | null) => {
  openSection = s;
  for (const w of sectionWatchers) w();
};

/** The More tab tapped: the hub, with no list pushed over it. */
export function resetMore() {
  if (openSection !== null) setOpenSection(null);
}

export function useOpenSection(): Section | null {
  return useSyncExternalStore(
    (w) => {
      sectionWatchers.add(w);
      return () => void sectionWatchers.delete(w);
    },
    () => openSection,
    () => null,
  );
}

