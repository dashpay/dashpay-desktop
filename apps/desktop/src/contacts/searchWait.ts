// A username search asked right after a start: until the sync runs, the engine can check no answer
// from Platform and refuses every search at once. Such a refusal is not the search's result: it is
// marked, and whichever screen shows the search asks it again once the app is ready.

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

/** `search`, whose failure is marked by how the network was as it began and as it ended. */
export async function marked<T>(search: () => Promise<T>, reach: () => Reach): Promise<T> {
  const began = reach();
  try {
    return await search();
  } catch (e) {
    const seen = [began, reach()];
    if (typeof e === "object" && e !== null)
      marks.set(e, { early: seen.includes("none") && UNANSWERED.some((code) => hasCode(e, code)), away: seen.some((r) => r !== "live"), asked: false });
    throw e;
  }
}

export const markOf = (error: unknown): Mark | null => (typeof error === "object" && error !== null ? (marks.get(error) ?? null) : null);

/** Whether the search that failed is asked again now: `true` once for each failure. */
export function due(mark: Mark, reach: Reach): boolean {
  if (reach !== "live") mark.away = true;
  if (mark.asked || !(mark.early ? reach !== "none" : mark.away && reach === "live")) return false;
  mark.asked = true;
  return true;
}
