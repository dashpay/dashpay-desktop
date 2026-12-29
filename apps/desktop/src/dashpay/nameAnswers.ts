// What the network said of a name, for every step that shows it. One rule: the newest question that got an answer that
// can be read decides. A start refused for the name counts as such an answer, once, when it was given.
import type { AppError, NameAvailability } from "../api/generated/types";
import { goneCode, voteEntry, type GoneCode } from "./registration";

const REFUSED: Record<GoneCode, NameAvailability> = {
  "name.contest_open": { kind: "contestOpen", endsAt: null, contenders: 0, joinable: false },
  "name.taken": { kind: "taken", owner: null },
  "name.locked": { kind: "locked" },
};

/** `e` where a start was refused because nobody new gets the name. */
export const nameRefusal = (e: unknown): (AppError & { code: GoneCode }) | null =>
  typeof e === "object" && e !== null && "code" in e && Object.hasOwn(REFUSED, String(e.code)) ? (e as AppError & { code: GoneCode }) : null;

const readable = (answer: NameAvailability) => voteEntry(answer, true) !== "unchecked";

/** Kept while the app runs, so it outlives the step that asked, and a lock. `name`: its network, wallet and label. */
export class NameAnswers {
  readonly #newest = new Map<string, { asked: number; answer: NameAvailability }>();
  readonly #refusals = new WeakSet<object>();
  readonly #readers = new Set<() => void>();
  #asked = 0;

  /** For `useSyncExternalStore`, with `newest`: an answer decides even where it reads as the one a step has. */
  readonly subscribe = (reader: () => void): (() => void) => {
    this.#readers.add(reader);
    return () => void this.#readers.delete(reader);
  };

  newest(name: string): NameAvailability | undefined {
    return this.#newest.get(name)?.answer;
  }

  /** The question put now: its place among all of them. */
  ask(): number {
    return ++this.#asked;
  }

  /** The answer to the question `asked` came in: what a step shows of the name now. */
  heard(name: string, asked: number, answer: NameAvailability): NameAvailability {
    if (readable(answer) && asked >= (this.#newest.get(name)?.asked ?? 0)) {
      this.#newest.set(name, { asked, answer });
      for (const reader of this.#readers) reader();
    }
    return this.shown(name, answer) ?? answer;
  }

  /** What a step shows that has `answer` (`undefined`: none yet). That nobody new gets the name stands until a newer answer
   * says otherwise; that it could be had stands for no answer, nor for one that could not be read. */
  shown(name: string, answer: NameAvailability | undefined): NameAvailability | undefined {
    const newest = this.newest(name);
    return newest !== undefined && (goneCode(newest) !== null || (answer !== undefined && readable(answer))) ? newest : answer;
  }

  /** A start for the name was refused. `false` where that was counted before. */
  refused(name: string, refusal: AppError & { code: GoneCode }): boolean {
    if (this.#refusals.has(refusal)) return false;
    this.#refusals.add(refusal);
    this.heard(name, this.ask(), REFUSED[refusal.code]);
    return true;
  }

  counted(refusal: AppError): boolean {
    return this.#refusals.has(refusal);
  }
}

export const nameAnswers = new NameAnswers();
