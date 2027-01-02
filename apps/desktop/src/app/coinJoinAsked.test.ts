import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { CoinJoinStatus } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { coinJoinAsked, useCoinJoinAsked } from "./coinJoinAsked";

const status = (over: { state?: CoinJoinStatus["state"] } & Partial<CoinJoinStatus["balances"]> = {}): CoinJoinStatus => {
  const { state = "idle", ...balances } = over;
  return {
    state,
    progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 },
    balances: { anonymizable: 0, denominated: 0, normalizedAnonymized: 0, fullyMixed: 0, poolBalance: 0, mixedBalance: 0, mixingBalance: 0, used: false, mixableUnfinished: 0, coinjoinAccount: 0, coinjoinMovable: 0, heldFromMixing: 0, heldReturnable: 0, plainMixable: 0, ...balances },
  } as CoinJoinStatus;
};

describe("whether a wallet has asked for CoinJoin", () => {
  const store = new Map<string, string>();

  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", {
      get length() {
        return store.size;
      },
      key: (i: number) => [...store.keys()][i] ?? null,
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });

  afterEach(() => vi.unstubAllGlobals());

  it("a wallet that never mixed has not, while its status loads or once it is read", () => {
    expect(coinJoinAsked("never", undefined)).toBe(false);
    expect(coinJoinAsked("never", status({ anonymizable: 5, plainMixable: 5 }))).toBe(false);
  });

  it("a wallet mixing, holding CoinJoin coins or with CoinJoin history has", () => {
    expect(coinJoinAsked("mixing", status({ state: "mixing" }))).toBe(true);
    expect(coinJoinAsked("coins", status({ coinjoinAccount: 3, coinjoinMovable: 3 }))).toBe(true);
    expect(coinJoinAsked("history", status({ used: true }))).toBe(true);
  });

  it("once it has, it has for the session, per wallet, whatever a later read says, and nothing is stored", () => {
    expect(coinJoinAsked("session", status({ state: "mixing" }))).toBe(true);
    expect(coinJoinAsked("session", undefined)).toBe(true);
    expect(coinJoinAsked("session", status())).toBe(true);
    expect(coinJoinAsked("other", undefined)).toBe(false);
    expect(store.size).toBe(0);
  });

  it("a screen drawn before Home, More say, reads the status itself; no key is written", async () => {
    const noop = () => {};
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const reads: string[] = [];
    let answer = status({ state: "mixing" });
    const backend = { locale: "en-US", coinjoinStatus: async (id: string) => (reads.push(id), answer) } as unknown as Backend;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const seen: boolean[] = [];
    const Probe = () => (seen.push(useCoinJoinAsked("first")), null);
    const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    const settle = () => act(async () => new Promise((r) => setTimeout(r, 20)));
    await act(async () => root.render(createElement(BackendContext.Provider, { value: backend }, createElement(QueryClientProvider, { client }, createElement(Probe)))));
    await settle();
    expect(reads).toEqual(["first"]);
    expect(seen[0]).toBe(false);
    expect(seen.at(-1)).toBe(true);
    answer = status();
    await act(async () => void client.invalidateQueries({ queryKey: keys.coinjoinStatus("first") }));
    await settle();
    expect(reads).toEqual(["first", "first"]);
    expect(seen.at(-1)).toBe(true);
    expect([...store.keys()].filter((k) => k.includes("coinjoin"))).toEqual([]);
    await act(async () => root.unmount());
    client.clear();
  });
});
