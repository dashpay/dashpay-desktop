import { describe, expect, it } from "vitest";
import type { RatesSettings } from "../api/generated/types";
import { defaultPending } from "./consent";

function memory(initial: Record<string, string> = {}) {
  const map = new Map(Object.entries(initial));
  return { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v), map };
}

const never: RatesSettings = { enabled: true, currency: null, disclosed: false };

describe("prices on by default, once per install", () => {
  it("is due where prices were never set", () => {
    expect(defaultPending(never, memory())).toBe(true);
  });

  it("is never due again once prices were on, even if the engine later reads them as never set", () => {
    const store = memory();
    expect(defaultPending({ enabled: true, currency: "USD", disclosed: true }, store)).toBe(false);
    expect(defaultPending(never, store)).toBe(false);
  });

  it("keeps an Off: a chosen Off marks it, and an Off never set is not turned on", () => {
    const store = memory();
    expect(defaultPending({ enabled: false, currency: "USD", disclosed: true }, store)).toBe(false);
    expect(defaultPending(never, store)).toBe(false);
    expect(defaultPending({ enabled: false, currency: null, disclosed: false }, memory())).toBe(false);
  });

  it("is never due without storage, or when storage throws", () => {
    expect(defaultPending(never, null)).toBe(false);
    const broken = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => undefined,
    };
    expect(defaultPending(never, broken)).toBe(false);
  });
});
