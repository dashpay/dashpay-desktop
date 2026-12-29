// A detail that a window shows beside its list (a contact's pane) and a phone pushes as a page of
// its own. In a regular window nothing changes. In the compact layout, while `open`, the pane takes
// the `pushed-pane` class (it covers the page between the top bar and the tab bar), the top bar
// shows back and `title`, back (the button, Android's back, iOS's swipe) runs `onBack`, the page
// under it is inert, and focus moves into it and back to where it was; closed, a phone shows
// nothing of it. The pane keeps its element across a layout change, so a rotation loses no input.
// Closed by back, it slides out to the end over the page, inert, as it slid in (`closing`); it goes in one
// frame when it holds a secret or a camera, and when a page change is already sliding (one slide a
// navigation; components/sheetExit.ts).

import { useEffect, useRef, type AnimationEvent } from "react";
import { useCompact } from "../app/layout";
import { useSubPage } from "../app/navigation";
import { SECRET_IN_VIEW, useClosing } from "./sheetExit";

/** Makes the page around `pane` inert, up to the page's <main>; returns the undo. */
export function holdPageUnder(pane: HTMLElement): () => void {
  const held: HTMLElement[] = [];
  for (let at = pane; at.parentElement && !at.matches(".app-page > main"); at = at.parentElement)
    for (const sibling of at.parentElement.children)
      if (sibling !== at && sibling instanceof HTMLElement && !sibling.inert) {
        sibling.inert = true;
        held.push(sibling);
      }
  return () => {
    for (const h of held) h.inert = false;
  };
}

export function usePushedPane<T extends HTMLElement>(open: boolean, title: string, onBack: () => void) {
  const compact = useCompact();
  const pushed = compact && open;
  useSubPage(pushed, title, onBack);
  const ref = useRef<T>(null);
  const exit = useClosing(open, compact && !ref.current?.querySelector(SECRET_IN_VIEW));
  const stillOpen = useRef(open);
  stillOpen.current = open;
  // What opened the pane, kept across layout changes while it stays open.
  const opener = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (open) opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }, [open]);
  useEffect(() => {
    const pane = ref.current;
    if (!pushed || !pane) return;
    const release = holdPageUnder(pane);
    pane.tabIndex = -1;
    if (!pane.contains(document.activeElement)) pane.focus({ preventScroll: true });
    return () => {
      release();
      pane.removeAttribute("tabindex");
      // Closed, not just laid out as a window now: focus goes back to what opened it.
      const back = opener.current;
      if (!stillOpen.current && back?.isConnected && !pane.contains(back) && !document.activeElement?.closest('[role="dialog"]')) back.focus({ preventScroll: true });
    };
  }, [pushed]);
  return {
    shown: !compact || open || exit.closing,
    closing: exit.closing,
    className: pushed || exit.closing ? " pushed-pane" : "",
    props: {
      "data-closing": exit.closing || undefined,
      inert: exit.closing,
      onAnimationEnd: (e: AnimationEvent) => exit.closing && e.target === e.currentTarget && exit.end(),
    },
    ref,
  };
}
