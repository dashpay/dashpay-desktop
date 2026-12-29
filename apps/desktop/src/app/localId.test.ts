import { afterEach, describe, expect, it, vi } from "vitest";

async function freshLocalId() {
  vi.resetModules();
  return (await import("./localId")).localId;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("localId", () => {
  it("gives distinct ids with randomUUID deleted", async () => {
    const real = globalThis.crypto;
    vi.stubGlobal("crypto", { getRandomValues: real.getRandomValues.bind(real) });
    expect("randomUUID" in globalThis.crypto).toBe(false);
    const localId = await freshLocalId();
    const ids = Array.from({ length: 1000 }, () => localId());
    expect(new Set(ids).size).toBe(1000);
    for (const id of ids) {
      expect(id.trim()).not.toBe("");
      expect(id.length).toBeLessThanOrEqual(64);
    }
  });

  it("gives distinct ids with crypto absent", async () => {
    vi.stubGlobal("crypto", undefined);
    const localId = await freshLocalId();
    const ids = Array.from({ length: 1000 }, () => localId());
    expect(new Set(ids).size).toBe(1000);
    expect(ids.every((id) => id.length <= 64)).toBe(true);
  });

  it("differs between page loads", async () => {
    const first = (await freshLocalId())();
    const second = (await freshLocalId())();
    expect(first).not.toBe(second);
  });
});
