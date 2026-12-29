import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetHomeCardHint, keepHomeCardHint, readHomeCardHint } from "./homeCardHint";
import { forgetWalletLocalState } from "./walletLocalState";

describe("home card hint", () => {
  const store = new Map<string, string>();
  const all = () => Object.fromEntries(store);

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

  it("keeps one word per network and wallet, and nothing else", () => {
    expect(readHomeCardHint("testnet", "w-1")).toBeNull();
    keepHomeCardHint("testnet", "w-1", "none");
    keepHomeCardHint("mainnet", "w-1", "card");
    keepHomeCardHint("testnet", "w-2", "join");
    expect(readHomeCardHint("testnet", "w-1")).toBe("none");
    expect(readHomeCardHint("mainnet", "w-1")).toBe("card");
    expect(readHomeCardHint("testnet", "w-2")).toBe("join");
    expect(all()).toEqual({
      "dashpay.home.card:testnet:w-1": "none",
      "dashpay.home.card:mainnet:w-1": "card",
      "dashpay.home.card:testnet:w-2": "join",
    });
  });

  it("reads anything else as nothing kept", () => {
    localStorage.setItem("dashpay.home.card:testnet:w-1", "registered");
    expect(readHomeCardHint("testnet", "w-1")).toBeNull();
  });

  it("goes with the wallet on every network, and leaves other wallets", () => {
    keepHomeCardHint("testnet", "w-1", "none");
    keepHomeCardHint("mainnet", "w-1", "card");
    keepHomeCardHint("testnet", "w-11", "none");
    forgetWalletLocalState("w-1");
    expect(readHomeCardHint("testnet", "w-1")).toBeNull();
    expect(readHomeCardHint("mainnet", "w-1")).toBeNull();
    expect(readHomeCardHint("testnet", "w-11")).toBe("none");
    forgetHomeCardHint("w-11", [...store.keys()]);
    expect(all()).toEqual({});
  });
});
