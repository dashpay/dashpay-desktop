import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CoinJoinStatus, TxCategoryName } from "../api/generated/types";
import { hasMixed, ownShieldedRows, typesSeen, useOfferedTypes } from "./activityTypes";

const rows = (...categories: TxCategoryName[]) => categories.map((category) => ({ category }));

const status = (over: { state?: CoinJoinStatus["state"]; averageRounds?: number } & Partial<CoinJoinStatus["balances"]> = {}): CoinJoinStatus => {
  const { state = "idle", averageRounds = 0, ...balances } = over;
  return {
    state,
    progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds },
    balances: { anonymizable: 0, denominated: 0, normalizedAnonymized: 0, fullyMixed: 0, poolBalance: 0, mixedBalance: 0, mixingBalance: 0, used: false, mixableUnfinished: 0, coinjoinAccount: 0, coinjoinMovable: 0, heldFromMixing: 0, heldReturnable: 0, plainMixable: 0, ...balances },
  } as CoinJoinStatus;
};

function nodeRoot() {
  const doc = { nodeType: 9, addEventListener() {}, removeEventListener() {} };
  vi.stubGlobal("window", { event: undefined, document: doc, HTMLIFrameElement: class {}, addEventListener() {}, removeEventListener() {} });
  vi.stubGlobal("document", doc);
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  return createRoot({ nodeType: 1, nodeName: "DIV", tagName: "DIV", ownerDocument: doc, addEventListener() {}, removeEventListener() {} } as unknown as Element);
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("Activity's offered types", () => {
  it("a wallet with plain Core rows only has none of the conditional types", () => {
    expect([...typesSeen(rows("sent", "received", "internalTransfer", "platform"), [], status())]).toEqual([]);
    expect([...typesSeen([], [], undefined)]).toEqual([]);
  });

  it("any Shielded record gives Shielded, whichever way it went", () => {
    expect([...typesSeen([], rows("platform"), null)]).toEqual(["shielded"]);
    expect([...typesSeen([], rows("sent"), null)]).toEqual(["shielded"]);
    expect([...typesSeen([], rows("received", "platform"), null)]).toEqual(["shielded"]);
    expect([...typesSeen(rows("sent", "received"), [], null)]).toEqual([]);
  });

  it("CoinJoin and Rewards come from a loaded row of the kind", () => {
    expect([...typesSeen(rows("coinJoin"), [], null)]).toEqual(["mixing"]);
    expect([...typesSeen(rows("reward"), [], null)]).toEqual(["rewards"]);
  });

  it("CoinJoin comes from the status once mixing has run, with no row loaded", () => {
    expect(hasMixed(status())).toBe(false);
    expect(hasMixed(status({ anonymizable: 5, plainMixable: 5, poolBalance: 0 }))).toBe(false);
    for (const over of [{ state: "mixing" as const }, { state: "stopping" as const }, { used: true }, { mixedBalance: 1 }, { mixingBalance: 1 }, { coinjoinAccount: 1, coinjoinMovable: 1 }, { denominated: 1 }, { fullyMixed: 1 }, { averageRounds: 0.5 }]) {
      expect(hasMixed(status(over)), JSON.stringify(over)).toBe(true);
      expect([...typesSeen([], [], status(over))]).toEqual(["mixing"]);
    }
  });

  it("Shielded's own rows leave out each payment the Dash wallet made to a Shielded address, by its record alone", () => {
    const records = [{}, { paidFromCore: true }, { paidFromCore: false }, {}];
    expect(ownShieldedRows(records, ["in", "paid", "own", "add"])).toEqual(["in", "own", "add"]);
    expect(ownShieldedRows([], [])).toEqual([]);
  });

  it("once offered, a type stays offered for the visit", async () => {
    let offered: string[] = [];
    function Activity({ seen }: { seen: ReadonlySet<string> }) {
      offered = [...useOfferedTypes(seen)];
      return null;
    }
    const root = nodeRoot();
    await act(async () => root.render(createElement(Activity, { seen: new Set<string>() })));
    expect(offered).toEqual(["all", "sent", "received"]);
    await act(async () => root.render(createElement(Activity, { seen: new Set(["shielded", "mixing"]) })));
    expect(offered).toEqual(["all", "sent", "received", "shielded", "mixing"]);
    await act(async () => root.render(createElement(Activity, { seen: new Set<string>() })));
    expect(offered).toEqual(["all", "sent", "received", "shielded", "mixing"]);
    await act(async () => root.unmount());
  });
});
