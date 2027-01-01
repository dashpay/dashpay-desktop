import { useEffect, useRef } from "react";

/** A review stands only as long as its figures do. `figures`: what it asks to approve, as last read (`null`: none yet, or
 * being read). Once they differ from the first ones shown for `request`, or the read says that the amount can't be moved
 * any more (`refused`), `back` takes the user to the form. Not while the move runs: the engine checks it again itself. */
export function useReviewHolds(request: unknown, figures: string | null, refused: boolean, running: boolean, back: () => void) {
  const shown = useRef<{ request: unknown; figures: string } | null>(null);
  if (shown.current?.request !== request) shown.current = null;
  if (shown.current === null && figures !== null) shown.current = { request, figures };
  const changed = shown.current !== null && !running && (refused || (figures !== null && figures !== shown.current.figures));
  const leave = useRef(back);
  leave.current = back;
  useEffect(() => {
    if (changed) leave.current();
  }, [changed]);
}
