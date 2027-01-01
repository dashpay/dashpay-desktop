// What is asked of Platform right after a start, such as a username search: until the sync runs, the
// engine can check no answer and refuses every question at once. Such a refusal is not the answer: it is
// marked, and whichever screen shows it asks again once the app is ready.

import { useEffect, useRef } from "react";

import { hasCode } from "../api/backend";

/** `none`: the app can't check Platform's answers yet. `live`: it can, and the sync has peers. */
export type Reach = "none" | "ready" | "live";

/** `early`: got no answer, and the app was not ready as it was asked or refused: the search goes on.
 * `away`: it was asked, refused or shown without peers: due again once they are back. */
export interface Mark {
  readonly early: boolean;
  away: boolean;
  /** The search was asked again for it. */
  asked: boolean;
}

const UNANSWERED = ["platform.context_unavailable", "platform.unavailable", "platform.timeout"] as const;
const marks = new WeakMap<object, Mark>();

/** `ask`, whose failure is marked by how the network was as it began and as it ended. So is an answer that says itself
 * that it couldn't be read (`unread`). */
export async function marked<T>(ask: () => Promise<T>, reach: () => Reach, unread: (answer: T) => boolean = () => false): Promise<T> {
  const began = reach();
  const mark = (of: unknown, refused: boolean) => {
    const seen = [began, reach()];
    if (typeof of === "object" && of !== null) marks.set(of, { early: seen.includes("none") && refused, away: seen.some((r) => r !== "live"), asked: false });
  };
  try {
    const answer = await ask();
    if (unread(answer)) mark(answer, true);
    return answer;
  } catch (e) {
    mark(e, UNANSWERED.some((code) => hasCode(e, code)));
    throw e;
  }
}

/** What stands for the failure `error` on a screen carries its mark. */
export function markedAs<T extends object>(answer: T, error: unknown): T {
  const mark = markOf(error);
  if (mark) marks.set(answer, mark);
  return answer;
}

export const markOf = (error: unknown): Mark | null => (typeof error === "object" && error !== null ? (marks.get(error) ?? null) : null);

/** Whether what failed is asked again now: `true` once for each failure. */
export function due(mark: Mark, reach: Reach): boolean {
  if (reach !== "live") mark.away = true;
  if (mark.asked || !(mark.early ? reach !== "none" : mark.away && reach === "live")) return false;
  mark.asked = true;
  return true;
}

/** Asks again what Platform gave no answer to (`marked`), by itself: once the app is ready, or the network is back.
 * `failed`: what says so, an error or an answer that stands for one; `null` while there is none, or it is being asked. */
export function useAskedAgain(failed: unknown, reach: Reach, ask: () => unknown): Mark | null {
  const mark = markOf(failed);
  const again = useRef(ask);
  again.current = ask;
  useEffect(() => {
    if (mark && due(mark, reach)) void again.current();
  }, [mark, reach]);
  return mark;
}
