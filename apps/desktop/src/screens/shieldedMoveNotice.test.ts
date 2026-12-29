import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { NetworkInfo } from "../api/generated/types";
import type { ShieldedFlow } from "../shielded/flow";
import type { MoveFinisher, MoveLine } from "../transfer/moveFinish";
import { ShieldedMoveNotices } from "./ShieldedMoveNotice";

const NETWORK: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const LINE: MoveLine = { id: "m1", kind: "needsUser", moved: "100000000000", left: "50000000000", remaining: "50000000000", address: "y".repeat(34), syncing: false };
const model = { subscribe: () => () => undefined, version: () => 0 };

const render = (finisherBusy: boolean, keyless = false) => {
  const mover = { ...model, lines: [LINE], busy: finisherBusy, byUser: async () => undefined, dismiss: async () => undefined } as unknown as MoveFinisher;
  const flow = { ...model, running: false, quietRunning: false } as unknown as ShieldedFlow;
  return renderToStaticMarkup(createElement(ShieldedMoveNotices, { mover, flow, network: NETWORK, keyless }));
};
const button = (html: string, testId: string) => new RegExp(`<button[^>]*data-testid="${testId}"[^>]*>`).exec(html)?.[0] ?? "";
const disabled = (html: string, testId: string) => / disabled=""/.test(button(html, testId));
/** Off but focusable: a keyboard user's focus stays on it. */
const off = (html: string, testId: string) => / aria-disabled="true"/.test(button(html, testId)) && !disabled(html, testId);

describe("Home's line for a move that stopped part way", () => {
  it("offers neither Finish nor × while the finisher's own finish or × runs", () => {
    const idle = render(false);
    expect(disabled(idle, "shielded-move-needsUser-action")).toBe(false);
    expect(off(idle, "shielded-move-needsUser-dismiss")).toBe(false);
    const busy = render(true);
    expect(disabled(busy, "shielded-move-needsUser-action")).toBe(true);
    expect(off(busy, "shielded-move-needsUser-dismiss")).toBe(true);
  });

  it("without the wallet's keys Finish is off and says why; × still works", () => {
    const html = render(false, true);
    expect(disabled(html, "shielded-move-needsUser-action")).toBe(true);
    expect(html).toContain("Add this wallet&#x27;s keys first.");
    expect(render(false)).toContain(LINE.address);
    expect(html).not.toContain(LINE.address);
    expect(off(html, "shielded-move-needsUser-dismiss")).toBe(false);
  });
});
