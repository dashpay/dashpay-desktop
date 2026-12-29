// Activity's count footer across a new block: the tip moves past the wallet's scan height while
// the scan-height read that the block started is still out. The footer keeps its count through
// that read and follows the read that lands; a first read, a real catch-up, a failed read and
// another wallet's checkpoint show no count.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import type { SyncStatus } from "./generated/types";
import { BackendContext, keys, scanHeightsStale, useWalletCatchUp } from "./queries";
import { feedSync } from "./syncDisplay";
import { listDisplay, listShowsCount } from "../components/emptyStates";

const status = (tip: number, caughtUp: boolean, filters = tip): SyncStatus => ({
  running: true,
  phases: [
    { phase: "headers", currentHeight: tip, targetHeight: tip, done: true },
    { phase: "filters", currentHeight: filters, targetHeight: tip, done: filters >= tip },
  ],
  scan: null,
  activePhase: caughtUp ? null : "filters",
  tipHeight: tip,
  tipTime: null,
  chainlockHeight: null,
  connectedPeers: 8,
  caughtUp,
  secondsSinceProgress: null,
} as SyncStatus);

type Held = { resolve: (n: number) => void; reject: (e: unknown) => void };

let root: Root;
let client: QueryClient;
let backend: Backend;
let engine: SyncStatus;
let scan: Record<string, number>;
let held: Record<string, Held[]>;
let holding: Set<string>;
/** Whether the footer showed its count, one entry per render. */
let shown: boolean[];

function Probe({ walletId }: { walletId: string }) {
  const { arrival, settled } = useWalletCatchUp(walletId);
  shown.push(listShowsCount(listDisplay({ rowCount: 64, pending: false, failed: false, hasSnapshot: true, arrival, settled }), false));
  return null;
}

const render = (walletId = "w1") =>
  act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Probe, { walletId })))));
const ticks = async (n = 20) => {
  for (let i = 0; i < n; i++) await act(async () => new Promise((r) => setTimeout(r, 5)));
};
/** A `sync` event as api/events.ts applies it: the display store, then the reads it makes stale. */
const block = async (next: SyncStatus) => {
  engine = next;
  await act(async () => {
    feedSync(backend, next);
    scanHeightsStale(backend);
    void client.invalidateQueries({ queryKey: keys.sync });
    void client.invalidateQueries({ queryKey: keys.scanHeightAll });
  });
  await ticks();
};
const release = async (walletId: string, height: number | Error) => {
  holding.delete(walletId);
  await act(async () => {
    for (const h of held[walletId]?.splice(0) ?? []) {
      if (height instanceof Error) h.reject(height);
      else h.resolve(height);
    }
  });
  await ticks();
};
const last = () => shown[shown.length - 1];

describe("Activity count across a new block (useWalletCatchUp)", () => {
  beforeEach(() => {
    const noop = () => {};
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    client = new QueryClient();
    engine = status(100, true);
    scan = { w1: 100, w2: 100 };
    held = {};
    holding = new Set();
    shown = [];
    backend = {
      syncStatus: async () => engine,
      walletScanHeight: (walletId: string) =>
        holding.has(walletId)
          ? new Promise<number>((resolve, reject) => (held[walletId] ??= []).push({ resolve, reject }))
          : Promise.resolve(scan[walletId]),
    } as unknown as Backend;
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    client.clear();
    // A query's last answer is told in a timer, also after the page is gone, and React then reads `window`.
    await new Promise((done) => setTimeout(done));
    vi.unstubAllGlobals();
  });

  it("keeps the count while a one-block tip advance's scan-height read is out, and follows the read that lands", async () => {
    await render();
    await ticks();
    expect(last()).toBe(true);

    // The engine reports the new block one block short (the status bar holds "Synced").
    holding.add("w1");
    let from = shown.length;
    await block(status(101, false, 100));
    expect(held.w1?.length).toBeGreaterThan(0);
    expect(shown.slice(from)).not.toContain(false);
    // Then caught up at the new tip, the read still out.
    await block(status(101, true));
    expect(shown.slice(from)).not.toContain(false);
    await release("w1", 101);
    expect(shown.slice(from)).not.toContain(false);
    expect(last()).toBe(true);

    // The engine reports caught up at the new tip straight away.
    holding.add("w1");
    from = shown.length;
    await block(status(102, true));
    expect(shown.slice(from)).not.toContain(false);
    await release("w1", 102);
    expect(shown.slice(from)).not.toContain(false);
  });

  it("drops the count when the read lands behind the tip, or fails", async () => {
    await render();
    await ticks();
    expect(last()).toBe(true);
    holding.add("w1");
    await block(status(101, true));
    expect(last()).toBe(true);
    await release("w1", 100);
    expect(last()).toBe(false);

    scan.w1 = 101;
    await act(async () => void client.invalidateQueries({ queryKey: keys.scanHeight("w1") }));
    await ticks();
    expect(last()).toBe(true);
    holding.add("w1");
    await block(status(102, true));
    expect(last()).toBe(true);
    await release("w1", new Error("unreadable"));
    expect(last()).toBe(false);
  });

  it("shows no count before the first scan-height read, or across a real catch-up", async () => {
    holding.add("w1");
    await render();
    await ticks();
    expect(shown).not.toContain(true);
    await release("w1", 100);
    expect(last()).toBe(true);

    holding.add("w1");
    await block(status(110, true));
    expect(last()).toBe(false);
  });

  it("does not carry one wallet's count to another wallet's checkpoint", async () => {
    await render("w1");
    await ticks();
    expect(last()).toBe(true);
    holding.add("w1");
    holding.add("w2");
    await block(status(101, true));
    expect(last()).toBe(true);
    await act(async () => void client.setQueryData(keys.scanHeight("w2"), 100));
    const from = shown.length;
    await render("w2");
    await ticks();
    expect(shown.slice(from)).not.toContain(true);
  });
});
