import { beforeEach, describe, expect, it, vi } from "vitest";
import { dropLegacyPools, forgetLegacyPools, nextPools, readLegacyPools } from "./lastPools";
import { forgetWalletLocalState } from "./walletLocalState";

describe("last pools", () => {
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

  it("keeps fresh figures, keeps a pool's last while it loads or fails, and drops one the wallet no longer has", () => {
    const none = { shielded: null, platform: null };
    expect(nextPools(none, { shielded: 125_000_000, platform: "loading" })).toEqual({ shielded: 125_000_000, platform: null });
    expect(nextPools({ shielded: 1, platform: 2 }, { shielded: "failed", platform: 40_000_000 })).toEqual({ shielded: 1, platform: 40_000_000 });
    expect(nextPools({ shielded: 1, platform: 2 }, { shielded: "absent", platform: "loading" })).toEqual({ shielded: null, platform: 2 });
  });

  it("an earlier build's figures are read, and deleted with every other network's once moved in", () => {
    store.set("dashpay.last-pools:testnet:w1", '{"shielded":125000000,"platform":40000000}');
    store.set("dashpay.last-pools:testnet:w2", '{"shielded":1}');
    store.set("dashpay.last-pools:mainnet:w1", '{"shielded":2}');
    expect(readLegacyPools("testnet", "w1")).toEqual({ shielded: 125_000_000, platform: 40_000_000 });
    expect(store.has("dashpay.last-pools:testnet:w1")).toBe(true);
    dropLegacyPools("testnet", "w1");
    expect([...store.keys()]).toEqual(["dashpay.last-pools:testnet:w2"]);
  });

  it("a damaged earlier entry moves nothing in", () => {
    store.set("dashpay.last-pools:testnet:w1", '{"shielded":-1,"platform":"x"}');
    expect(readLegacyPools("testnet", "w1")).toBeNull();
    store.set("dashpay.last-pools:testnet:w1", "not json");
    expect(readLegacyPools("testnet", "w1")).toBeNull();
  });

  it("an earlier build's entries go with the wallet, on every network, and only that wallet's", () => {
    store.set("dashpay.last-pools:testnet:w1", "{}");
    store.set("dashpay.last-pools:mainnet:w1", "{}");
    store.set("dashpay.last-pools:testnet:w2", "{}");
    forgetLegacyPools("w1", [...store.keys()]);
    expect([...store.keys()]).toEqual(["dashpay.last-pools:testnet:w2"]);
    forgetWalletLocalState("w2");
    expect(store.size).toBe(0);
  });
});
