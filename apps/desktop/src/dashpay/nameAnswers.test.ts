// The newest question about a name that got an answer that can be read decides what every step shows of it, whatever
// order the answers come in.
import { describe, expect, it } from "vitest";
import type { AppError, NameAvailability } from "../api/generated/types";
import { NameAnswers, nameRefusal } from "./nameAnswers";
import { goneCode } from "./registration";

const contest = (joinable: boolean | null): NameAvailability => ({ kind: "contestOpen", endsAt: 1, contenders: 1, joinable });
const OPEN = { open: contest(true), available: { kind: "available", contested: true, votePollMs: 1 } } satisfies Record<string, NameAvailability>;
const GONE = { closed: contest(false), taken: { kind: "taken", owner: "A" }, blocked: { kind: "locked" } } satisfies Record<string, NameAvailability>;
const UNREAD = { unknown: { kind: "unknown" }, unreadVote: contest(null) } satisfies Record<string, NameAvailability>;
const READABLE = Object.entries({ ...OPEN, ...GONE });
const ALL = [...READABLE, ...Object.entries(UNREAD)];
const refusal = (code: AppError["code"]) => nameRefusal({ code, message: "", data: null })!;

describe("two questions about a name", () => {
  it("both answered: the newer one's answer is shown, whichever comes first", () => {
    for (const [older, first] of READABLE)
      for (const [newer, second] of READABLE)
        for (const inOrder of [true, false]) {
          const names = new NameAnswers();
          const [q1, q2] = [names.ask(), names.ask()];
          const what = `${older}, then ${newer}, ${inOrder ? "in order" : "the older one last"}`;
          const last = inOrder ? (names.heard("n", q1, first), names.heard("n", q2, second)) : (names.heard("n", q2, second), names.heard("n", q1, first));
          expect(last, what).toBe(second);
          // What a step still has from before never comes back either.
          for (const [had, stale] of READABLE) expect(names.shown("n", stale), `${what}, over ${had}`).toBe(second);
          expect(names.shown("n", undefined), `${what}, for a step that has no answer yet`).toBe(goneCode(second) === null ? undefined : second);
        }
  });

  it("one not read: that nobody gets the name stands, that it could be had does not", () => {
    for (const [known, first] of READABLE)
      for (const [unread, second] of Object.entries(UNREAD)) {
        const names = new NameAnswers();
        names.heard("n", names.ask(), first);
        const shown = names.heard("n", names.ask(), second);
        expect(shown, `${known}, then ${unread}`).toBe(goneCode(first) === null ? second : first);
        // The older question was answered; the newer one, unread, decides nothing.
        const late = new NameAnswers();
        const [q1, q2] = [late.ask(), late.ask()];
        expect(late.heard("n", q2, second), unread).toBe(second);
        expect(late.heard("n", q1, first), `${unread}, then a late ${known}`).toBe(first);
      }
  });

  it("another name, wallet or network knows nothing of it", () => {
    const names = new NameAnswers();
    names.heard("n", names.ask(), GONE.closed);
    for (const [, answer] of ALL) expect(names.shown("m", answer)).toBe(answer);
    expect(names.shown("m", undefined)).toBeUndefined();
  });
});

it("tells its readers of every answer that decides, one that reads as the one before included", () => {
  const names = new NameAnswers();
  let told = 0;
  const stop = names.subscribe(() => void told++);
  const again = () => names.heard("n", names.ask(), { ...OPEN.available });
  again();
  const before = names.newest("n");
  names.refused("n", refusal("name.taken"));
  again();
  expect(told).toBe(3);
  expect(names.newest("n")).toEqual(before);
  expect(names.newest("n")).not.toBe(before);
  names.heard("n", 0, GONE.closed);
  names.heard("n", names.ask(), UNREAD.unknown);
  expect(told).toBe(3);
  stop();
  again();
  expect(told).toBe(3);
});

describe("a refused start", () => {
  const CODES = ["name.contest_open", "name.taken", "name.locked"] as const;

  it("is known by its code, and no other error is one", () => {
    for (const code of CODES) expect(refusal(code)?.code).toBe(code);
    for (const e of [null, undefined, "name.taken", new Error("name.taken"), { code: "name.invalid" }, { code: "platform.unavailable" }, { code: "toString" }]) expect(nameRefusal(e)).toBeNull();
  });

  it("is the newest answer when it is given: over the answer a step still has, and over an older question's", () => {
    for (const code of CODES) {
      const names = new NameAnswers();
      names.heard("n", names.ask(), OPEN.open);
      const asked = names.ask();
      expect(names.refused("n", refusal(code))).toBe(true);
      expect(goneCode(names.shown("n", OPEN.open))).toBe(code);
      expect(goneCode(names.heard("n", asked, OPEN.open))).toBe(code);
      expect(goneCode(names.heard("n", names.ask(), UNREAD.unknown))).toBe(code);
    }
  });

  it("counts once: a newer answer is not undone by the same refusal seen again, only by another one", () => {
    const names = new NameAnswers();
    const once = refusal("name.contest_open");
    expect(names.counted(once)).toBe(false);
    names.refused("n", once);
    expect(names.counted(once)).toBe(true);
    names.heard("n", names.ask(), OPEN.open);
    expect(names.refused("n", once)).toBe(false);
    expect(names.shown("n", OPEN.open)).toBe(OPEN.open);
    expect(names.shown("n", undefined)).toBeUndefined();
    names.refused("n", refusal("name.contest_open"));
    expect(goneCode(names.shown("n", OPEN.open))).toBe("name.contest_open");
  });
});
