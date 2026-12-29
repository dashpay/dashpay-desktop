// Platform activity is read again while a move or send is held.

import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import type { NetworkChoiceView, Balances, PlatformActivity, ShieldedStatus } from "./generated/types";
import { isFirstRun, keys, networkOpenAllowed, PENDING_MOVE_REFETCH_MS, platformActivityRefetchMs, poolReading, readShieldedHistory, restoredQuery, scanHeightFetcher, scanHeightsStale, seedRestored, settledBalance, shieldedHold, shieldedReading, uniqueIncoming } from "./queries";
import { newShieldedWorld } from "../fixture/shielded";

describe("readShieldedHistory", () => {
  const [receipt, sent] = newShieldedWorld().activity;
  const first = Array.from({ length: 500 }, (_, index) => ({ ...sent, id: String(index) }));

  it("keeps one row per id when a new row shifts the page boundary", async () => {
    const rows = await readShieldedHistory({
      shieldedHistory: async (wallet, offset, limit) => {
        expect([wallet, limit]).toEqual(["wallet", 500]);
        return offset === 0 ? first : [first.at(-1)!, receipt];
      },
    }, "wallet", new AbortController().signal);
    expect(rows).toEqual([...first, receipt]);
  });

  it("stops on cancellation between pages and preserves an absent source", async () => {
    const controller = new AbortController();
    await expect(readShieldedHistory({ shieldedHistory: async () => null }, "wallet", controller.signal)).resolves.toBeNull();
    const read = readShieldedHistory({ shieldedHistory: async () => first }, "wallet", controller.signal);
    controller.abort();
    await expect(read).rejects.toMatchObject({ name: "AbortError" });
  });
});

const row = (over: Partial<PlatformActivity>): PlatformActivity => ({
  id: "r",
  kind: "send",
  state: "done",
  credits: "1",
  address: null,
  to: null,
  expectedDuffs: null,
  feeCredits: null,
  at: 1,
  mayLand: false,
  estimated: false,
  ...over,
});

describe("platformActivityRefetchMs", () => {
  it("keeps reading while a move or send is pending or has mayLand", () => {
    expect(platformActivityRefetchMs([row({ state: "pending", mayLand: true })])).toBe(PENDING_MOVE_REFETCH_MS);
    expect(platformActivityRefetchMs([row({ kind: "moveToCore", state: "pending", mayLand: true })])).toBe(PENDING_MOVE_REFETCH_MS);
    expect(platformActivityRefetchMs([row({ state: "failed", mayLand: true })])).toBe(PENDING_MOVE_REFETCH_MS);
  });

  it.each(["fromCore", "fromShielded", "recovered", "registrationRefund"] as const)("refreshes pending %s credits until settlement", (kind) => {
    expect(platformActivityRefetchMs([row({ kind, state: "pending" })])).toBe(PENDING_MOVE_REFETCH_MS);
    expect(platformActivityRefetchMs([row({ kind, state: "done" })])).toBe(false);
  });

  it("stops when nothing can still land", () => {
    expect(platformActivityRefetchMs([row({ state: "failed" }), row({ state: "replaced" }), row({ kind: "incoming" }), row({})])).toBe(false);
    expect(platformActivityRefetchMs([])).toBe(false);
    expect(platformActivityRefetchMs(null)).toBe(false);
    expect(platformActivityRefetchMs(undefined)).toBe(false);
  });
});


describe("network launch gating (#1867)", () => {
  const view = (saved: boolean, forcedByFlag = false, earlierData = false): NetworkChoiceView => ({
    chosen: "mainnet",
    saved,
    active: { kind: "mainnet", dirName: "mainnet", unitName: "DASH" },
    forcedByFlag,
    firstRun: !saved && !forcedByFlag && !earlierData,
  });
  it("opens no network on a first run until its choice is saved", () => {
    expect(isFirstRun({ status: "success", data: view(false) })).toBe(true);
    expect(networkOpenAllowed({ status: "success", data: view(false) })).toBe(false);
    expect(networkOpenAllowed({ status: "pending" })).toBe(false);
  });
  it("opens the network as before once a choice is saved, a flag pins it, or dw-app has no choice", () => {
    expect(networkOpenAllowed({ status: "success", data: view(true) })).toBe(true);
    expect(networkOpenAllowed({ status: "success", data: view(false, true) })).toBe(true);
    expect(networkOpenAllowed({ status: "success", data: null })).toBe(true);
    expect(isFirstRun({ status: "success", data: view(false, true) })).toBe(false);
  });
  it("opens the network as before for a returning user whose build saved no choice", () => {
    expect(isFirstRun({ status: "success", data: view(false, false, true) })).toBe(false);
    expect(networkOpenAllowed({ status: "success", data: view(false, false, true) })).toBe(true);
  });
  it("opens the network as before when the choice could not be read", () => {
    expect(networkOpenAllowed({ status: "error" })).toBe(true);
    expect(isFirstRun({ status: "error" })).toBe(false);
  });
});

describe("Home's reading of a pool query", () => {
  const duffs = (n: number | null) => n ?? ("absent" as const);

  it("tells loading, failed, absent and a known balance apart", () => {
    expect(poolReading({ data: undefined, isError: false }, duffs)).toBe("loading");
    expect(poolReading({ data: undefined, isError: true }, duffs)).toBe("failed");
    expect(poolReading({ data: null, isError: false }, duffs)).toBe("absent");
    expect(poolReading({ data: 0, isError: false }, duffs)).toBe(0);
    expect(poolReading({ data: 40_000_000, isError: false }, duffs)).toBe(40_000_000);
  });

  it("keeps the last good reading when a refetch fails", () => {
    expect(poolReading({ data: 40_000_000, isError: true }, duffs)).toBe(40_000_000);
    expect(poolReading({ data: 0, isError: true }, duffs)).toBe(0);
  });

  it("reads Shielded as absent when inactive, loading until ready, then its balance", () => {
    const status = { active: true, ready: true, balance: "125000000000" } as ShieldedStatus;
    expect(shieldedReading(null)).toBe("absent");
    expect(shieldedReading({ ...status, active: false })).toBe("absent");
    expect(shieldedReading({ ...status, ready: false })).toBe("loading");
    expect(shieldedReading(status)).toBe(125_000_000);
    expect(shieldedReading({ ...status, balance: "0" })).toBe(0);
  });
});

describe("the wallet balance the screens read", () => {
  const known: Balances = { confirmed: 5, unconfirmed: 1, restoreHeld: 0, immature: 0, locked: 0, total: 6, coinjoin: 0, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false };

  it("is withheld while the wallet is catching up, and passed on once it is not", () => {
    expect(settledBalance({ ...known, catchingUp: true })).toBeNull();
    expect(settledBalance(known)).toBe(known);
    expect(settledBalance(null)).toBeNull();
  });
});

describe("restored: absent is not known yet", () => {
  const NETWORK = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
  const client = () => new QueryClient({ defaultOptions: { queries: { retry: false } } });

  async function read(activeNetwork: () => Promise<unknown>): Promise<boolean | undefined> {
    const observer = new QueryObserver(client(), restoredQuery({ activeNetwork } as unknown as Backend));
    const stop = observer.subscribe(() => undefined);
    try {
      await expect.poll(() => observer.getCurrentResult().isFetching).toBe(false);
      return observer.getCurrentResult().data;
    } finally {
      stop();
    }
  }

  it("reads an absent restored as undefined, false as false and true as true", async () => {
    expect(await read(async () => NETWORK)).toBeUndefined();
    expect(await read(async () => ({ ...NETWORK, restored: null }))).toBeUndefined();
    expect(await read(async () => null)).toBeUndefined();
    expect(await read(async () => "testnet")).toBeUndefined();
    expect(await read(async () => ({ ...NETWORK, restored: false }))).toBe(false);
    expect(await read(async () => ({ ...NETWORK, restored: true }))).toBe(true);
  });

  it("keeps a failed read undefined", async () => {
    expect(await read(() => Promise.reject(new Error("engine gone")))).toBeUndefined();
  });

  it("seeds only a known value from the open", () => {
    for (const [network, seeded] of [
      [NETWORK, undefined],
      ["testnet", undefined],
      [{ ...NETWORK, restored: false }, false],
      [{ ...NETWORK, restored: true }, true],
    ] as const) {
      const c = client();
      seedRestored(c, network);
      expect(c.getQueryData(keys.restored), JSON.stringify(network)).toBe(seeded);
      expect(c.getQueryState(keys.restored) === undefined, JSON.stringify(network)).toBe(seeded === undefined);
    }
  });
});


describe("what payments that may still go through hold of Shielded", () => {
  const status = (held: string, credits: string[], active = true) =>
    ({ active, held, heldSpends: credits.map((c, i) => ({ activityId: `h${i}`, transition: "00", credits: c })) }) as unknown as ShieldedStatus;

  it("counts the spends that still hold notes, with the held total", () => {
    expect(shieldedHold(status("60000000000", ["30000000000", "30000000000"]))).toEqual({ count: 2, credits: "60000000000", duffs: 60_000_000 });
    expect(shieldedHold(status("30000000000", ["30000000000", "0"]))).toEqual({ count: 1, credits: "30000000000", duffs: 30_000_000 });
  });

  it("shows no hold when nothing is held, even while a spend is listed", () => {
    expect(shieldedHold(status("0", ["0"]))).toBeNull();
    expect(shieldedHold(status("0", []))).toBeNull();
    expect(shieldedHold(status("30000000000", ["30000000000"], false))).toBeNull();
    expect(shieldedHold(null)).toBeNull();
  });
});

describe("uniqueIncoming", () => {
  it("keeps one entry per source record", () => {
    const entry = (id: string, duffs: number) => ({ id, from: "platform" as const, to: "core" as const, credits: String(duffs * 1000), duffs, since: 1 });
    expect(uniqueIncoming([entry("a", 5), entry("b", 7), entry("a", 5)]).map((t) => t.id)).toEqual(["a", "b"]);
  });
});

describe("scanHeightFetcher trailing read (#64)", () => {
  it("invalidates once more after settling when a sync event overlaps the in-flight read", async () => {
    vi.useFakeTimers();
    try {
      let resolveHeight!: (n: number) => void;
      const b = { walletScanHeight: vi.fn(() => new Promise<number>((r) => (resolveHeight = r))) };
      const invalidate = vi.fn();
      const fetch = scanHeightFetcher(b, "w1", invalidate);
      const pending = fetch({});
      // A sync event arrives while the first scan-height read is still out.
      scanHeightsStale(b);
      resolveHeight(100);
      expect(await pending).toBe(100);
      expect(invalidate).not.toHaveBeenCalled();
      vi.runAllTimers();
      expect(invalidate).toHaveBeenCalledTimes(1);

      // A clean read with no overlapping event schedules no trailing invalidation.
      invalidate.mockClear();
      b.walletScanHeight.mockResolvedValueOnce(101);
      expect(await fetch({})).toBe(101);
      vi.runAllTimers();
      expect(invalidate).not.toHaveBeenCalled();

      // An aborted read schedules no trailing invalidation even if marked stale.
      let resolveAborted!: (n: number) => void;
      b.walletScanHeight.mockImplementationOnce(() => new Promise<number>((r) => (resolveAborted = r)));
      const ctrl = new AbortController();
      const aborted = fetch({ signal: ctrl.signal });
      scanHeightsStale(b);
      ctrl.abort();
      resolveAborted(102);
      await aborted;
      vi.runAllTimers();
      expect(invalidate).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});
