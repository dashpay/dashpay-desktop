import type { UseQueryResult } from "@tanstack/react-query";
import { useEffect, useRef } from "react";

/** A review stands only as long as its figures do. `figures`: what it asks to approve, of `quote`'s answer. Once they
 * differ from the first ones shown for `request` (`null`: no review to hold), or the quote is refused because the amount
 * can't be moved any more (`moved`), `flow` goes back to the form. Not while the move runs: the engine checks it again
 * itself. */
export function useReviewHolds<Q>(
  request: unknown,
  quote: Pick<UseQueryResult<Q>, "data" | "error" | "isError" | "isFetching" | "isPlaceholderData">,
  figures: (quote: Q) => string,
  moved: (error: unknown) => boolean,
  flow: { running: boolean; sendBack(): void },
) {
  const answered = request !== null && !quote.isFetching;
  const now = answered && quote.data && !quote.isError && !quote.isPlaceholderData ? figures(quote.data) : null;
  const refused = answered && quote.isError && moved(quote.error);
  const shown = useRef<{ request: unknown; figures: string } | null>(null);
  if (shown.current?.request !== request) shown.current = null;
  if (shown.current === null && now !== null) shown.current = { request, figures: now };
  const changed = shown.current !== null && !flow.running && (refused || (now !== null && now !== shown.current.figures));
  useEffect(() => {
    if (changed) flow.sendBack();
  }, [changed, flow]);
}

/** Quotes a move `again` once `held`, the balance it is of (`undefined`: not read yet), has changed. While the move runs it is the engine's to
 * check; an approval given up since leaves the review to be read again. */
export function useQuoteAgain(held: string | undefined, running: boolean, again: () => unknown) {
  const quotedAt = useRef(held);
  useEffect(() => {
    if (running || held === undefined || quotedAt.current === held) return;
    const first = quotedAt.current === undefined;
    quotedAt.current = held;
    if (!first) void again();
  }, [held, running, again]);
}
