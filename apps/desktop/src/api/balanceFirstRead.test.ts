// The first balance read of a wallet while the balance changes under it: Home shows the newer balance.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import type { AppEvent } from "./generated/commands";
import type { Balances } from "./generated/types";
import { bridgeEvents } from "./events";
import { closeWalletGate, guardWhileLocked, resetWalletGate } from "./lockGate";
import { BackendContext, keys, useBalance } from "./queries";
import { QUERY_DEFAULTS } from "./queryDefaults";

interface Read {
  walletId: string;
  land: () => void;
  fail: () => void;
}

let root: Root;
let client: QueryClient;
let backend: Backend;
let send: (event: AppEvent) => void;
let stop: () => void;
let engine: Record<string, number>;
let reads: Read[];
let shown: number | null | undefined;

function Probe({ walletId }: { walletId: string }) {
  shown = useBalance(walletId).data?.total;
  return null;
}

const settle = () => act(async () => new Promise((r) => setTimeout(r, 15)));
const show = async (walletId: string | null) => {
  await act(async () =>
    root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, walletId && createElement(Probe, { walletId })))),
  );
  await settle();
};
const changed = async (walletId: string, total: number) => {
  engine[walletId] = total;
  await act(async () => send({ kind: "balances", network: "regtest", walletId, balances: { total } as Balances }));
  await settle();
};
const land = async (i: number) => {
  await act(async () => reads[i].land());
  await settle();
};

beforeEach(async () => {
  const noop = () => {};
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("HTMLIFrameElement", class {});
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  resetWalletGate();
  engine = { w1: 0, w2: 7 };
  reads = [];
  shown = undefined;
  client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
  backend = guardWhileLocked({
    onEvent: async (handler: (event: AppEvent) => void) => {
      send = handler;
      return () => undefined;
    },
    balance: (walletId: string) => {
      const total = engine[walletId];
      return new Promise<Balances>((resolve, reject) => reads.push({ walletId, land: () => resolve({ total } as Balances), fail: () => reject(new Error("unreadable")) }));
    },
  } as unknown as Backend);
  stop = await bridgeEvents(backend, client, "regtest");
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
});
afterEach(async () => {
  await act(async () => root.unmount());
  stop();
  client.clear();
  resetWalletGate();
  // A query's last answer is told in a timer, also after the page is gone, and React then reads `window`.
  await new Promise((done) => setTimeout(done));
  vi.unstubAllGlobals();
});

describe("a balance that changes during its first read", () => {
  it("is read once more after that read lands, however many changes came", async () => {
    await show("w1");
    for (const total of [50, 100, 150]) await changed("w1", total);
    expect(reads).toHaveLength(1);
    await land(0);
    expect(reads).toHaveLength(2);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(2);
  });

  it("is read again when it changes during that second read too", async () => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    await changed("w1", 150);
    await land(2);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(3);
  });

  it("is not read a third time when it changes again just after the first read landed", async () => {
    await show("w1");
    await changed("w1", 50);
    await act(async () => {
      reads[0].land();
      while (client.getQueryData(keys.balance("w1")) === undefined) await Promise.resolve();
      engine.w1 = 150;
      send({ kind: "balances", network: "regtest", walletId: "w1", balances: null });
    });
    await settle();
    expect(reads).toHaveLength(2);
    await land(1);
    expect(shown).toBe(150);
  });

  it("is read once more by a page with a backend of its own, as Swap's preview has", async () => {
    backend = new Proxy(backend, {});
    await show("w1");
    await changed("w1", 150);
    await land(0);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(2);
  });

  it.each([true, false])("is read again when it changes during that second read and nothing shows it (it lands before the return: %s)", async (landsFirst) => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    await show(null);
    await changed("w1", 150);
    if (landsFirst) await land(1);
    await show("w1");
    if (!landsFirst) await land(1);
    await land(2);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(3);
  });

  it("is not read again with no change, for a sync event, or for another wallet's change", async () => {
    await show("w1");
    await act(async () => send({ kind: "sync", network: "regtest", status: { running: true, phases: [], caughtUp: false, connectedPeers: 1 } } as unknown as AppEvent));
    await changed("w2", 9);
    await land(0);
    expect(shown).toBe(0);
    expect(reads).toHaveLength(1);
  });

  it("is read once more after a session opens, which makes every read stale", async () => {
    await show("w1");
    engine.w1 = 150;
    await act(async () => send({ kind: "sessionOpened", network: "regtest" }));
    await land(0);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(2);
  });

  it("stays failed when the first read fails", async () => {
    await show("w1");
    await changed("w1", 150);
    await act(async () => reads[0].fail());
    await settle();
    expect(client.getQueryState(keys.balance("w1"))?.status).toBe("error");
    expect(reads).toHaveLength(1);
  });

  it("is not read for a wallet that locked meanwhile", async () => {
    await show("w1");
    await changed("w1", 150);
    await act(async () => closeWalletGate(client, undefined, true));
    await show(null);
    await land(0);
    expect(reads).toHaveLength(1);
    expect(client.getQueryData(keys.balance("w1"))).toBeUndefined();
  });

  it("is read when its wallet is shown again, after a switch to another", async () => {
    await show("w1");
    await changed("w1", 150);
    await show("w2");
    await land(0);
    expect(reads.map((r) => r.walletId)).toEqual(["w1", "w2"]);
    await land(1);
    expect(shown).toBe(7);
    await show("w1");
    expect(reads.map((r) => r.walletId)).toEqual(["w1", "w2", "w1"]);
    await land(2);
    expect(shown).toBe(150);
  });
});
