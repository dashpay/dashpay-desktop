// What the row of a new move between the wallet's own balances says while the app asks about it.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { TxRow } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { QUERY_DEFAULTS } from "../api/queryDefaults";
import { useArrivalReads } from "./arrivals";
import { useShieldLocks } from "./shieldLocks";
import { mergeActivity, type ArrivalGap } from "./sourceRows";

const WALLET = "w1";
const FUNDS = keys.pendingPlatformFunds(WALLET);
const ACTIVITY = keys.platformActivity(WALLET);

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
  let page: (views: number) => Promise<void>;

  /** Shows a move of `kind` made just now, with `engine`'s answers (each told how many times it was asked before). */
  async function show(kind: "shield" | "platformTopUp", engine: Record<string, (asked: number) => Promise<unknown>>, txids = ["m1"]) {
    const moves = txids.map((txid) => ({
      txid, txType: "assetLock", category: "platform", amount: -1_000, fee: 1, timestamp: 1, purpose: { kind }, ownMove: true,
      status: { kind: "confirming", confirmations: 1, instantLocked: true, chainLocked: false, maturesIn: null },
    })) as unknown as TxRow[];
    const backend = new Proxy({}, {
      get: (_, name: string) => () => {
        const asked = calls[name] ?? 0;
        calls[name] = asked + 1;
        return engine[name]?.(asked) ?? Promise.resolve(name === "shieldedStatus" ? noShield : []);
      },
    }) as Backend;
    function Row() {
      const reads = useArrivalReads(WALLET, useShieldLocks(WALLET), moves);
      const rows = mergeActivity(moves, false, [], [], true, reads);
      gaps.push(...rows.map((row) => row.arrivalGap));
      return null;
    }
    /** `views`: how many show the move, none once the page closed. */
    page = (views) => act(async () => root.render(createElement(QueryClientProvider, { client: on }, createElement(BackendContext.Provider, { value: backend }, ...Array.from({ length: views }, (_, key) => createElement(Row, { key }))))));
    await page(1);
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
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    on.clear();
    await new Promise((done) => setTimeout(done));
    vi.unstubAllGlobals();
  });

  const kinds = [
    { kind: "shield", name: "a Shield", read: "shieldedStatus", on: pendingShield, none: noShield, key: keys.shieldedStatus(WALLET), records: "shieldedHistory", recordsKey: keys.shieldedHistory(WALLET) },
    { kind: "platformTopUp", name: "a Top Up", read: "pendingPlatformFunds", on: [{ txid: "m1", duffs: 1, proved: true, consumptionUnknown: false, state: "ready" }], none: [], key: FUNDS, records: "platformActivity", recordsKey: ACTIVITY },
  ] as const;

  it.each(kinds)("asks again about $name listed while the first read is still out, and never says its amount isn't known", async ({ kind, read, on: named, none }) => {
    await show(kind, { [read]: (asked) => after(30, () => (asked === 0 ? none : named)) });
    expect(gaps.at(-1)).toBe("reading");
    await shows(undefined);
    expect(gaps).not.toContain("unknown");
    expect(calls[read]).toBe(2);
  });

  it.each(kinds)("says that the amount of $name still confirming isn't known, once the one more read answered without it", async ({ kind, read }) => {
    await show(kind, {});
    await shows("unknown");
    await act(async () => after(100, () => undefined));
    expect(gaps.at(-1)).toBe("unknown");
    expect(calls[read]).toBe(2);
  });

  it.each(kinds)("says so also when the one more read fails for $name", async ({ kind, read, none }) => {
    await show(kind, { [read]: (asked) => after(10, () => (asked === 0 ? none : refused())) });
    await shows("unknown");
    await act(async () => after(100, () => undefined));
    expect(gaps.at(-1)).toBe("unknown");
    expect(calls[read]).toBe(2);
  });

  it("reads twice at most when one read keeps failing before the other answers", async () => {
    await show("platformTopUp", { pendingPlatformFunds: () => after(5, refused), platformActivity: () => after(60, () => []) });
    await shows("unknown");
    await act(async () => after(150, () => undefined));
    expect(gaps.at(-1)).toBe("unknown");
    expect(calls).toMatchObject({ pendingPlatformFunds: 2, platformActivity: 2 });
  });

  it.each(kinds)("waits for the records of $name that left the reads, and says that its amount isn't known when they have none", async ({ kind, read, on: named, none, key, records, recordsKey }) => {
    await show(kind, { [read]: async (asked) => (asked === 0 ? named : none), [records]: (asked) => after(asked === 0 ? 0 : 60, () => []) });
    await shows(undefined);
    await act(async () => after(20, () => undefined));
    const before = gaps.length - 1;
    void on.invalidateQueries({ queryKey: key });
    void on.invalidateQueries({ queryKey: recordsKey });
    await act(async () => after(30, () => undefined));
    expect(gaps.at(-1)).toBe("reading");
    await shows("unknown");
    const seen = gaps.slice(before).filter((gap, i, all) => i === 0 || gap !== all[i - 1]);
    expect(seen).toEqual([undefined, "reading", "unknown"]);
    expect(calls[read]).toBe(2);
  });

  it.each(kinds)("asks once about $name for two views, and again about none when one opens later", async ({ kind, read }) => {
    await show(kind, {});
    await page(2);
    await shows("unknown");
    await page(3);
    await act(async () => after(50, () => undefined));
    expect(gaps.at(-1)).toBe("unknown");
    expect(calls[read]).toBe(2);
  });

  it.each(kinds)("asks about $name also when the last read failed and older data names it", async ({ kind, read, on: named, none, key }) => {
    on.setQueryData(key, named);
    await on.fetchQuery({ queryKey: key, queryFn: refused, staleTime: 0 }).catch(() => undefined);
    await show(kind, { [read]: async () => none });
    await shows("unknown");
  });

  it.each(kinds)("does not take a read that began before $name was listed for the one more", async ({ kind, read, on: named, none, key }) => {
    await on.fetchQuery({ queryKey: key, queryFn: refused }).catch(() => undefined);
    void on.fetchQuery({ queryKey: key, queryFn: () => after(30, () => none) });
    await show(kind, { [read]: async () => named });
    await shows(undefined);
    expect(gaps).not.toContain("unknown");
  });

  it.each(kinds)("doesn't leave $name waiting when its page closed while the reads were out", async ({ kind, read, records }) => {
    await show(kind, { [read]: () => after(20, () => (kind === "shield" ? noShield : [])), [records]: () => after(40, () => []) });
    await act(async () => after(10, () => undefined));
    await page(0);
    await act(async () => after(15, () => undefined));
    await page(1);
    await shows("unknown");
  });

  it.each(kinds)("asks about $name once, also when everything is read again", async ({ kind, read }) => {
    await show(kind, {});
    await shows("unknown");
    await act(async () => on.invalidateQueries());
    await act(async () => after(50, () => undefined));
    expect(gaps.at(-1)).toBe("unknown");
    expect(calls[read]).toBe(3);
  });

  it("waits for the read made again when a Shielded call settles during the one more", async () => {
    const both = { pendingShields: ["m1", "m2"].map((txid) => ({ txid, duffs: 1 })) };
    const key = keys.shieldedStatus(WALLET);
    on.setQueryData(key, noShield);
    await show("shield", { shieldedStatus: () => after(20, () => both) }, ["m1", "m2"]);
    await act(async () => after(8, () => undefined));
    // As `onShieldedSettled` does (api/events.ts).
    void on.cancelQueries({ queryKey: key });
    on.setQueryData(key, { ...noShield });
    void on.invalidateQueries({ queryKey: key });
    await shows(undefined);
    expect(gaps).not.toContain("unknown");
  });

  it.each(kinds)("does not wait for the other balance's reads with $name that has no record", async ({ kind, read, on: named, none, key }) => {
    const other = kinds.find((k) => k.kind !== kind)!;
    await show(kind, { [read]: async (asked) => (asked === 0 ? named : none), [other.read]: (asked) => after(asked === 0 ? 0 : 40, () => other.none) });
    await shows(undefined);
    await act(async () => on.invalidateQueries({ queryKey: key }));
    await shows("unknown");
    const before = gaps.length;
    await act(async () => on.invalidateQueries({ queryKey: other.key }));
    expect(gaps.slice(before)).not.toContain("reading");
  });
});
