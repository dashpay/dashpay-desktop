import { expect, it } from "vitest";
import { pinnedBars } from "./layout";

const el = (name: string) => ({ name }) as unknown as Element;

it("a reveal's pinned bars are a new list each frame: the shared stuck bars never grow", () => {
  const feet = Object.freeze([el("sheet-actions")]);
  const bar = el("action-bar");
  // A page's field: every frame of a reveal reads the same shared list; each gets it and the action bar once.
  for (let frame = 0; frame < 5; frame++) expect(pinnedBars(feet, [bar], false)).toEqual([feet[0], bar]);
  expect(feet).toHaveLength(1);
  // In a sheet, the page's action bar is not over the sheet's foot.
  expect(pinnedBars(feet, [bar], true)).toEqual([feet[0]]);
  expect(pinnedBars(feet, [bar], true)).not.toBe(feet);
});
