// The one more read of a new move that no answer names, and what the move's row says meanwhile.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider, QueryObserver, type QueryKey } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { TxRow } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { QUERY_DEFAULTS } from "../api/queryDefaults";
import { rereadNewMoves, useArrivalReads, useNewMoveReread } from "./arrivals";
import { useShieldLocks } from "./shieldLocks";
import { mergeActivity, type ArrivalGap } from "./sourceRows";

const WALLET = "w1";
const FUNDS = keys.pendingPlatformFunds(WALLET);
const ACTIVITY = keys.platformActivity(WALLET);
const clients: QueryClient[] = [];

function client() {
  const made = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  clients.push(made);
  return made;
}
async function shown(on: QueryClient, queryKey: QueryKey, queryFn: () => Promise<unknown>) {
  const close = new QueryObserver(on, { queryKey, queryFn }).subscribe(() => undefined);
  await vi.waitFor(() => expect(on.getQueryState(queryKey)!.fetchStatus).toBe("idle"));
  return close;
}
const marks = (on: QueryClient) => on.getQueryData(keys.newMoves(WALLET));

afterEach(() => clients.splice(0).forEach((made) => made.clear()));

describe("asking again about a new move", () => {
  it("marks the move once both reads answered, also when one failed", async () => {
    const on = client();
    const funds = vi.fn(async () => []);
    const activity = vi.fn().mockResolvedValueOnce([]).mockRejectedValue(new Error("offline"));
    await shown(on, FUNDS, funds);
    await shown(on, ACTIVITY, activity);
    await rereadNewMoves(on, WALLET, ["m1"], [FUNDS, ACTIVITY], () => new Set());
    expect([funds.mock.calls.length, activity.mock.calls.length]).toEqual([2, 2]);
    expect(marks(on)).toEqual({ m1: "unnamed" });
  });

  it("marks nothing while a read has not answered: the screen that showed it closed", async () => {
    const on = client();
    await shown(on, FUNDS, async () => []);
    (await shown(on, ACTIVITY, async () => []))();
    await rereadNewMoves(on, WALLET, ["m1"], [FUNDS, ACTIVITY], () => new Set());
    expect(marks(on)).toBeUndefined();
  });

  it("keeps a move that a read named as on its way", async () => {
    const on = client();
    await shown(on, FUNDS, async () => []);
    on.setQueryData(keys.newMoves(WALLET), { m1: "onTheWay" });
    await rereadNewMoves(on, WALLET, ["m1", "m2"], [FUNDS], () => new Set());
    expect(marks(on)).toEqual({ m1: "onTheWay", m2: "unnamed" });
    await rereadNewMoves(on, WALLET, ["m2", "m3"], [FUNDS], () => new Set(["m2"]));
    expect(marks(on)).toEqual({ m1: "onTheWay", m2: "onTheWay", m3: "unnamed" });
  });
});

describe("a new move's row while it is asked about", () => {
  const after = <T,>(ms: number, answer: () => T): Promise<T> => new Promise((resolve, reject) => setTimeout(() => {
    try { resolve(answer()); } catch (e) { reject(e); }
  }, ms));
  const refused = () => { throw new Error("unreadable"); };
  const pendingShield = { pendingShields: [{ txid: "m1", duffs: 1 }] };
  const noShield = { pendingShields: [] };
  let root: Root;
  let on: QueryClient;
  let gaps: (ArrivalGap | undefined)[];
  let calls: Record<string, number>;

  /** Shows a move of `kind` made just now, with `engine`'s answers (each told how many times it was asked before). */
  async function show(kind: "shield" | "platformTopUp", engine: Record<string, (asked: number) => Promise<unknown>>) {
    const row = {
      txid: "m1", txType: "assetLock", category: "platform", amount: -1_000, fee: 1, timestamp: 1, purpose: { kind }, ownMove: true,
      status: { kind: "confirming", confirmations: 1, instantLocked: true, chainLocked: false, maturesIn: null },
    } as unknown as TxRow;
    const backend = new Proxy({}, {
      get: (_, name: string) => () => {
        const asked = calls[name] ?? 0;
        calls[name] = asked + 1;
        return engine[name]?.(asked) ?? Promise.resolve(name === "shieldedStatus" ? noShield : []);
      },
    }) as Backend;
    function Row() {
      const reads = useArrivalReads(WALLET, useShieldLocks(WALLET));
      const rows = mergeActivity([row], false, [], [], true, reads);
      useNewMoveReread(WALLET, rows, reads);
      gaps.push(rows[0].arrivalGap);
      return null;
    }
    await act(async () => root.render(createElement(QueryClientProvider, { client: on }, createElement(BackendContext.Provider, { value: backend }, createElement(Row)))));
  }
  const shows = (gap: ArrivalGap | undefined) => vi.waitFor(async () => {
    await act(async () => after(5, () => undefined));
    expect(gaps.at(-1)).toBe(gap);
  });

  beforeEach(() => {
    const noop = () => {};
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("HTMLIFrameElement", class {});
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    gaps = [];
    calls = {};
    on = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
    clients.push(on);
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    await new Promise((done) => setTimeout(done));
    vi.unstubAllGlobals();
  });

  it("reads twice at most when one read keeps failing before the other answers", async () => {
    await show("platformTopUp", { pendingPlatformFunds: () => after(5, refused), platformActivity: () => after(60, () => []) });
    await shows("unknown");
    await act(async () => after(150, () => undefined));
    expect(gaps.at(-1)).toBe("unknown");
    expect(calls).toMatchObject({ pendingPlatformFunds: 2, platformActivity: 2 });
  });

  it("asks again after a first read that began before the move and did not name it", async () => {
    await show("shield", { shieldedStatus: (asked) => after(30, () => (asked === 0 ? noShield : pendingShield)) });
    expect(gaps.at(-1)).toBe("reading");
    await shows(undefined);
    expect(gaps).not.toContain("unknown");
  });

  it("waits for the amount of a move that left the reads, once they named it", async () => {
    await show("shield", { shieldedStatus: async (asked) => (asked === 0 ? pendingShield : noShield) });
    await shows(undefined);
    await act(async () => on.invalidateQueries({ queryKey: keys.shieldedStatus(WALLET) }));
    await shows("reading");
    await act(async () => after(50, () => undefined));
    expect(gaps).not.toContain("unknown");
  });
});
