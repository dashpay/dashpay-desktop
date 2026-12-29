import { describe, expect, it } from "vitest";
import { quietPools } from "./quietPools";

describe("a phone's quiet pools (W4)", () => {
  const none = { platform: 0, shielded: 0, identity: false, shieldedUsed: false } as const;

  it("a window lists every pool", () => {
    expect(quietPools(none, false)).toEqual({ platform: false, shielded: false });
  });

  it("a phone leaves out zero balances that say nothing", () => {
    expect(quietPools(none, true)).toEqual({ platform: true, shielded: true });
    expect(quietPools({ ...none, identity: undefined, shieldedUsed: undefined }, true)).toEqual({ platform: true, shielded: true });
  });

  it("an identity keeps Platform, use keeps Shielded, and any balance keeps its pool", () => {
    expect(quietPools({ ...none, identity: true, shieldedUsed: true }, true)).toEqual({ platform: false, shielded: false });
    expect(quietPools({ ...none, platform: 40_000_000, shielded: 1 }, true)).toEqual({ platform: false, shielded: false });
  });

  it("a balance not read yet, failed or absent is never left out", () => {
    for (const r of ["loading", "failed", "absent"] as const) expect(quietPools({ ...none, platform: r, shielded: r }, true)).toEqual({ platform: false, shielded: false });
  });
});
