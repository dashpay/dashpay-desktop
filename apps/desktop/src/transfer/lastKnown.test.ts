import { describe, expect, it } from "vitest";
import type { ShieldedStatus, ShieldedSyncInfo } from "../api/generated/types";
import { sourceBound } from "../screens/TransferSheet";
import { shieldedPool } from "./lastKnown";
import { defaultRoute, offeredAsSource, routeWaits, routeWhy, type Pools } from "./model";

const DASH = 100_000_000;
const read = (over: Partial<ShieldedStatus> = {}) => ({ data: { active: true, ready: true, spendsAvailable: true, balance: String(3 * DASH * 1000), account: "bound", ...over } as ShieldedStatus, isError: false, error: null });
const out = { data: undefined, isError: false, error: null };
const failed = (code = "internal") => ({ data: undefined, isError: true, error: { code, message: "", data: code === "shielded.store_closed" ? { reason: "damaged" } : null } });
const info = (over: Partial<ShieldedSyncInfo> = {}) => ({ active: true, established: false, spendsAvailable: true, account: "bound", syncing: true, ...over }) as ShieldedSyncInfo;
const kept = (shielded: number | null) => ({ shielded, platform: null });
const flows = { shielded: { running: false, unseen: false }, fund: {}, move: {}, platformShield: {} } as never;
const pools = (shielded: Pools["shielded"]): Pools => ({ core: DASH, coreBalance: DASH, shielded, platform: null });

describe("Shielded as Transfer shows it", () => {
  it("is what the status says once it is read, whatever was kept", () => {
    expect(shieldedPool(read(), info(), kept(8 * DASH))).toMatchObject({ duffs: 3 * DASH, updating: false, syncing: false });
    expect(shieldedPool(read({ balance: "0" }), info(), kept(8 * DASH))).toMatchObject({ duffs: 0, updating: false });
  });

  it("is the last figure read here while the status is out, failed or not ready", () => {
    for (const status of [out, failed(), read({ ready: false, balance: "0" })]) {
      const shielded = shieldedPool(status, info(), kept(8 * DASH));
      expect(shielded).toMatchObject({ active: true, duffs: 8 * DASH, updating: true, syncing: false, wait: null, failed: status.isError });
      const p = pools(shielded);
      expect([defaultRoute(p), routeWhy("shieldedToCore", p, flows), routeWhy("coreToShielded", p, flows)]).toEqual(["coreToShielded", null, null]);
    }
  });

  it("never bounds an amount with that figure", () => {
    expect(sourceBound("shielded", pools(shieldedPool(out, info(), kept(8 * DASH))))).toBeNull();
    expect(sourceBound("shielded", pools(shieldedPool(read(), info(), kept(8 * DASH))))).toBe(3 * DASH);
  });

  it("has no figure, which is not zero, where none was ever read here, and the other balances stay usable", () => {
    const p = pools(shieldedPool(out, info(), kept(null)));
    expect(p.shielded).toMatchObject({ active: true, duffs: null, updating: true, syncing: true, wait: "syncing" });
    expect(defaultRoute(p)).toBe("coreToShielded");
    expect(routeWhy("shieldedToCore", p, flows)).toBe("Shielded is still syncing. Try again when it finishes.");
    expect([routeWaits("shieldedToCore", p), routeWaits("coreToShielded", p)]).toEqual([true, true]);
    expect(routeWhy("coreToPlatform", { ...p, platform: { duffs: 0, dust: false, dustText: "", block: null, waitingText: "" } }, flows)).toBeNull();
  });

  it("waits for the read where the last figure is zero: Dash may have come since", () => {
    const p = pools(shieldedPool(out, info(), kept(0)));
    expect(p.shielded).toMatchObject({ duffs: 0, updating: true, syncing: true, wait: "syncing" });
    expect([routeWhy("shieldedToCore", p, flows), routeWaits("shieldedToCore", p), offeredAsSource("shielded", p)]).toEqual(["Shielded is still syncing. Try again when it finishes.", true, true]);
    expect(offeredAsSource("shielded", pools(shieldedPool(read({ balance: "0" }), info(), kept(0))))).toBe(false);
  });

  it("is the last known while the status is read again and takes its time, and bounds nothing then", () => {
    const p = pools(shieldedPool(read(), info(), kept(8 * DASH), { slow: true }));
    expect(p.shielded).toMatchObject({ duffs: 3 * DASH, updating: true, syncing: false });
    expect([sourceBound("shielded", p), routeWhy("shieldedToCore", p, flows)]).toEqual([null, null]);
  });

  it("is the balance as it was read, and bounds a move, while a sync that may change it goes on", () => {
    const p = pools(shieldedPool(read(), info(), kept(8 * DASH), { behind: true }));
    expect(p.shielded).toMatchObject({ duffs: 3 * DASH, updating: false, behind: true, syncing: false });
    expect([sourceBound("shielded", p), routeWhy("shieldedToCore", p, flows)]).toEqual([3 * DASH, null]);
  });

  it("says what only the user can end, and shows no old figure as if a read were coming", () => {
    for (const account of ["locked", "mixingOnly", "watchOnly"] as const)
      expect(shieldedPool(out, info({ account }), kept(8 * DASH))).toMatchObject({ duffs: null, updating: false, wait: account, syncing: true });
  });

  it("is absent where the network or this session has none", () => {
    expect(shieldedPool({ ...out, data: null }, info(), kept(8 * DASH))).toBeNull();
    expect(shieldedPool(out, null, kept(8 * DASH))).toBeNull();
    expect(shieldedPool(failed("shielded.store_closed"), info(), kept(8 * DASH))).toBeNull();
    expect(shieldedPool(out, info({ active: false }), kept(8 * DASH))).toMatchObject({ active: false, duffs: null });
    expect(shieldedPool(out, undefined, kept(8 * DASH))).toBeUndefined();
  });
});
