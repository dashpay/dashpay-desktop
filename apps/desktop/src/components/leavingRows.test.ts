import { afterEach, describe, expect, it } from "vitest";
import { isMarkedRemoved, markRemoved, nextSeen, unmarkRemoved, withKept, type Mark, type Seen } from "./leavingRows";

const L = "rows";
const own = (_: string, key: string): readonly Mark[] => [[L, key]];
const yes = () => true;
const start = (keys: string[]): Seen<string> => ({ sig: keys.join("\u0001"), kept: [], renewed: {}, used: [] });

/** One data change: `from` drawn as `order`, now `to`. */
const step = (seen: Seen<string>, from: string[], order: string[], to: string[], marks = own, may = yes) => nextSeen(seen, { rows: from, order }, to, (k) => k, marks, may);
/** The keys as drawn from `seen` over `rows`, leaving ones marked with a star. */
const drawn = (seen: Seen<string>, rows: string[]) => withKept(rows.map((key) => ({ row: key, key, leaving: false })), seen.kept).map((s) => (s.leaving ? `${s.key}*` : s.key));

afterEach(() => {
  for (const k of ["a", "b", "c", "d", "e"]) unmarkRemoved(L, k);
});

describe("rows the user removed", () => {
  it("keeps a removed row in its place and lets a row gone for another reason go", () => {
    markRemoved(L, "b");
    const s = step(start(["a", "b", "c", "d"]), ["a", "b", "c", "d"], ["a", "b", "c", "d"], ["a", "d"]);
    expect(drawn(s, ["a", "d"])).toEqual(["a", "b*", "d"]);
    expect(s.used).toEqual([
      [L, "b"],
      [L, "c"],
    ]);
  });

  it("keeps its place when the row it stood before leaves too, by another way", () => {
    markRemoved(L, "b");
    const first = step(start(["a", "b", "c", "d"]), ["a", "b", "c", "d"], ["a", "b", "c", "d"], ["a", "c", "d"]);
    expect(drawn(first, ["a", "c", "d"])).toEqual(["a", "b*", "c", "d"]);
    const then = step(first, ["a", "c", "d"], ["a", "b", "c", "d"], ["a", "d"]);
    expect(drawn(then, ["a", "d"])).toEqual(["a", "b*", "d"]);
    const last = step(then, ["a", "d"], ["a", "b", "d"], ["a"]);
    expect(drawn(last, ["a"])).toEqual(["a", "b*"]);
  });

  it("keeps two removed rows in their order, the second one's place kept as the first goes", () => {
    markRemoved(L, "b");
    markRemoved(L, "d");
    const s = step(start(["a", "b", "c", "d", "e"]), ["a", "b", "c", "d", "e"], ["a", "b", "c", "d", "e"], ["a", "c", "e"]);
    expect(drawn(s, ["a", "c", "e"])).toEqual(["a", "b*", "c", "d*", "e"]);
    const both = step(s, ["a", "c", "e"], ["a", "b", "c", "d", "e"], ["a"]);
    expect(drawn(both, ["a"])).toEqual(["a", "b*", "d*"]);
  });

  it("keeps a removed row first when it had nothing before it and something new comes in after", () => {
    markRemoved(L, "a");
    const s = step(start(["a"]), ["a"], ["a"], ["x"]);
    expect(drawn(s, ["x"])).toEqual(["a*", "x"]);
    markRemoved(L, "c");
    const mid = step(start(["b", "c"]), ["b", "c"], ["b", "c"], ["b", "x"]);
    expect(drawn(mid, ["b", "x"])).toEqual(["b", "c*", "x"]);
  });

  it("uses up a group's marks when the group leaves, collapsing or not", () => {
    const group = (_: string, key: string): readonly Mark[] => (key === "g" ? [[L, "a"], [L, "b"]] : []);
    markRemoved(L, "a");
    markRemoved(L, "b");
    const s = step(start(["g", "h"]), ["g", "h"], ["g", "h"], ["h"], group);
    expect(drawn(s, ["h"])).toEqual(["g*", "h"]);
    expect(s.used).toEqual([
      [L, "a"],
      [L, "b"],
    ]);
    unmarkRemoved(L, "b");
    expect(step(start(["g"]), ["g"], ["g"], [], group).kept).toEqual([]);
  });

  it("collapses nothing that may not, or that has no marks", () => {
    markRemoved(L, "a");
    expect(step(start(["a"]), ["a"], ["a"], [], own, () => false).kept).toEqual([]);
    expect(step(start(["a"]), ["a"], ["a"], [], () => []).kept).toEqual([]);
    expect(isMarkedRemoved(L, "a")).toBe(true);
  });

  it("draws a row anew when it comes back while it was leaving", () => {
    markRemoved(L, "b");
    const gone = step(start(["a", "b"]), ["a", "b"], ["a", "b"], ["a"]);
    unmarkRemoved(L, "b");
    const back = step(gone, ["a"], ["a", "b"], ["a", "b"]);
    expect(back.kept).toEqual([]);
    expect(back.renewed).toEqual({ b: 1 });
    expect(step(back, ["a", "b"], ["a", "b"], ["a"]).renewed).toEqual({ b: 1 });
  });
});
