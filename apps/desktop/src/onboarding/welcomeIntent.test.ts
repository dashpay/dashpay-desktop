import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearWelcomeIntent, saveWelcomeIntent, takeWelcomeIntent } from "./welcomeIntent";

describe("the Welcome action a first run goes on with", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("sessionStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("goes on once, on the network it was saved for", () => {
    for (const flow of ["create", "restore", "file", "hardware"] as const) {
      saveWelcomeIntent(flow, "mainnet");
      expect(takeWelcomeIntent("mainnet")).toBe(flow);
      expect(takeWelcomeIntent("mainnet")).toBeNull();
    }
  });

  it("is dropped on another network, and never comes back", () => {
    for (const other of ["testnet", null]) {
      saveWelcomeIntent("create", "mainnet");
      expect(takeWelcomeIntent(other)).toBeNull();
      expect(takeWelcomeIntent("mainnet")).toBeNull();
    }
  });

  it("ignores a cleared or an unknown value", () => {
    saveWelcomeIntent("restore", "testnet");
    clearWelcomeIntent();
    expect(takeWelcomeIntent("testnet")).toBeNull();
    for (const bad of ["create", "mainnet:", "mainnet:wipe"]) {
      store.set("dw-onboarding-intent", bad);
      expect(takeWelcomeIntent("mainnet")).toBeNull();
    }
  });

  it("goes without storage", () => {
    vi.stubGlobal("sessionStorage", undefined);
    expect(() => saveWelcomeIntent("create", "mainnet")).not.toThrow();
    expect(() => clearWelcomeIntent()).not.toThrow();
    expect(takeWelcomeIntent("mainnet")).toBeNull();
  });
});
