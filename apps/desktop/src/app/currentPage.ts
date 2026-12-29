import { takesText } from "./userGesture";

/** The shown page's `<main>`: the only page in the document (app/KeptPage.tsx). */
export function currentPage(): HTMLElement | null {
  return document.querySelector<HTMLElement>(".app-pages main");
}

/** A page's initial focus and a closing sheet's return to its opener are not user moves.
 * Mark just the synchronous focus call, so a later visit to the same field still counts. */
let placing: HTMLElement | null = null;

export function placePageFocus(target: HTMLElement | null, options?: FocusOptions) {
  const previous = placing;
  placing = target;
  try {
    target?.focus(options);
  } finally {
    placing = previous;
  }
}

export function directlyFocusedField(): Element | null {
  const active = document.activeElement;
  return active && active !== placing && takesText(active) ? active : null;
}
