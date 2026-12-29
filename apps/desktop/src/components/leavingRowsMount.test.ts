import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("../app/layout", () => ({ useCompact: () => true }));
vi.mock("./sheetExit", () => ({ useClosing: (open: boolean) => ({ shown: true, closing: !open, end: () => {} }) }));

const { isMarkedRemoved, markRemoved, unmarkRemoved, useLeavingRows } = await import("./leavingRows");

const L = "owner-test";
let root: Root;
let drawn: { key: string; leaving: boolean }[][] = [];

function Owner({ rows }: { rows: string[] }) {
  const { shown } = useLeavingRows(L, rows, (r) => r);
  drawn.push(shown.map(({ key, leaving }) => ({ key, leaving })));
  return null;
}
const mount = (rows: string[]) => act(async () => root.render(createElement(Owner, { rows })));
const noop = () => {};
const newRoot = () => createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);

beforeEach(() => {
  drawn = [];
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  root = newRoot();
});

afterEach(async () => {
  await act(async () => root.unmount());
  for (const k of ["a", "b"]) unmarkRemoved(L, k);
  vi.unstubAllGlobals();
});

it("an owner that goes with a marked row still drawn takes the mark with it", async () => {
  await mount(["a", "b"]);
  markRemoved(L, "a");
  await act(async () => root.unmount());
  expect(isMarkedRemoved(L, "a")).toBe(false);
  root = newRoot();
});

it("a list drawn later does not collapse a row that then goes some other way", async () => {
  await mount(["a"]);
  markRemoved(L, "a");
  await act(async () => root.unmount());
  root = newRoot();
  drawn = [];
  await mount(["a"]);
  await mount([]);
  expect(drawn.flat().some((r) => r.leaving)).toBe(false);
});

it("a marked row that leaves while its list is drawn still collapses, and its mark is used up", async () => {
  await mount(["a", "b"]);
  markRemoved(L, "a");
  await mount(["b"]);
  expect(drawn.at(-1)).toEqual([
    { key: "a", leaving: true },
    { key: "b", leaving: false },
  ]);
  expect(isMarkedRemoved(L, "a")).toBe(false);
});
