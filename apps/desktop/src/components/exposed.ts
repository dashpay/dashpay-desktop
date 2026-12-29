import { useEffect, useState } from "react";

/** Whether `el` is on screen for someone right now: connected, with no `inert` ancestor (the shell is
 * inert behind a sheet, a dialog, onboarding; a lock unmounts it) and in no sheet that another one covers.
 * Read from the DOM at the moment of asking, never from a state an observer updates later: a row and a
 * covering sheet can commit in one React batch, before the observer has run. */
export function exposedNow(el: Pick<Element, "isConnected" | "closest"> | null): boolean {
  return el !== null && el.isConnected && el.closest(COVERED) === null;
}

const COVERED = "[inert], [data-covered]";

/** [exposedNow], following the attributes as they change. */
export function useExposed(el: HTMLElement | null): boolean {
  const [exposed, setExposed] = useState(false);
  useEffect(() => {
    if (!el) {
      setExposed(false);
      return;
    }
    const check = () => setExposed(exposedNow(el));
    check();
    const watch = new MutationObserver(check);
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ["inert", "data-covered"], subtree: true });
    return () => watch.disconnect();
  }, [el]);
  return exposed;
}
