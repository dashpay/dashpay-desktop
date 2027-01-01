import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";

import type { ShieldedStatus, ShieldedSyncInfo, SyncStatus } from "../../api/generated/types";
import { shieldedSettled } from "../../shielded/flow";
import { PayFundingUnread } from "./model";
import { refuseAtStart, refuseWhileBack, saysNo, ShieldedComes, useAskAgain } from "./shieldedComes";

const status = (over: Partial<ShieldedStatus>) => ({ active: true, ready: true, spendsAvailable: true, balance: "0", unseen: "0", ...over }) as ShieldedStatus;
const info = (over: Partial<ShieldedSyncInfo>) => ({ active: true, account: "bound", established: false, used: true, spendsAvailable: true, ...over }) as ShieldedSyncInfo;
const api = (s: ShieldedStatus | null | Error, i: ShieldedSyncInfo | null | Error = info({ established: true }), scanned = true) => ({
  syncStatus: async () => ({ caughtUp: true, tipHeight: scanned ? 10 : 11 }) as SyncStatus,
  walletScanHeight: async () => 10,
  shieldedStatus: async () => (s instanceof Error ? Promise.reject(s) : s),
  shieldedSyncInfo: async () => (i instanceof Error ? Promise.reject(i) : i),
});
const waits = async (asked: Promise<unknown>) => asked.then(() => null, (e: unknown) => (e instanceof ShieldedComes ? e.wait : Promise.reject(e)));

describe("the start", () => {
  const start = (i: ShieldedSyncInfo | null | Error, s: ShieldedStatus | Error = status({ ready: false }), scanned = true, duffs = 50_000, first = false) => {
    const wallet = `w${++wallets}`;
    return waits(refuseAtStart(api(s, i, scanned), wallet, duffs, first).then((held) => (got = held)));
  };
  let got: number | null | undefined;
  let wallets = 0;

  it("waits only for a balance this device knows of, until it is read once", async () => {
    expect(await start(info({}))).toBe("start");
    expect(await start(info({ used: null }))).toBe("start");
    for (const none of [info({ used: false }), info({ active: false }), info({ account: "watchOnly" }), info({ spendsAvailable: false }), null])
      expect(await start(none)).toBeNull();
  });

  it("waits for the first look where a payment needs it, whatever this device found before", async () => {
    const first = (i: ShieldedSyncInfo | null, s?: ShieldedStatus | Error) => start(i, s, true, 50_000, true);
    expect(await first(info({ used: false }))).toBe("start");
    expect(await first(info({ used: false, lastPassFailed: true }))).toBe("start");
    expect(await first(info({ used: false, lookedBefore: false }))).toBe("start");
    expect(await first(info({ used: false, lookedBefore: true }))).toBeNull();
    for (const used of [true, null]) expect(await first(info({ used, lookedBefore: true }))).toBe("start");
    expect(await first(info({ used: false, established: true }))).toBe("start");
    expect(await first(info({ used: false, established: true }), new Error("unread"))).toBe("unread");
    for (const none of [info({ used: false, active: false }), info({ used: false, account: "watchOnly" }), info({ used: false, spendsAvailable: false }), null])
      expect(await first(none)).toBeNull();
    expect(await first(info({ used: false, established: true }), status({}))).toBeNull();
    expect(got).toBeNull();
    expect(await first(info({ used: false, established: true }), status({ balance: "200000000" }))).toBeNull();
    expect(got).toBe(200_000);
  });

  it("is over once the balance itself is read, not once the engine has it", async () => {
    expect(await start(info({ established: true }))).toBe("start");
    expect(await start(info({ established: true }), new Error("unread"))).toBe("unread");
    expect(await start(info({ established: true }), status({ balance: "200000000" }))).toBeNull();
    expect(got).toBe(200_000);
    expect(await start(info({ used: false }))).toBeNull();
    expect(got).toBeNull();
  });

  it("is not over before the wallet's own scan of the Dash chain has reached the tip", async () => {
    expect(await start(info({ established: true }), status({ balance: "200000000" }), false)).toBe("start");
  });

  it("waits for a balance read here, also where no use of it is recorded yet", async () => {
    const seen = info({ established: true, used: false });
    expect(await start(seen, status({ balance: "200000000" }), false)).toBe("start");
    expect(await start(seen, status({ balance: "200000000" }))).toBeNull();
    expect(got).toBe(200_000);
    for (const none of [status({}), status({ balance: "100000000" }), status({ ready: false, balance: "200000000" }), new Error("unread")]) {
      expect(await start(seen, none, false)).toBeNull();
      expect(got).toBeNull();
    }
  });

  it("doesn't wait for that scan with more than Shielded holds, what comes back and the least fee counted", async () => {
    const holds = status({ balance: "200000000", unseen: "50000000" });
    expect(await start(info({ established: true }), holds, false, 149_999)).toBe("start");
    expect(await start(info({ established: true }), holds, false, 150_000)).toBeNull();
    expect(got).toBeNull();
    expect(await start(info({}), holds, false, 150_000)).toBe("start");
  });

  it("is over at once where Shielded holds less than a payment's fee and nothing comes back", async () => {
    for (const balance of ["0", "100000000"]) expect(await start(info({ established: true }), status({ balance }), false)).toBeNull();
    expect(got).toBeNull();
    expect(await start(info({ established: true }), status({ balance: "100001000" }), false, 0)).toBe("start");
    expect(await start(info({ established: true }), status({ unseen: "200000000" }), false)).toBe("start");
    expect(await start(info({ established: true }), status({ unseen: null }), false)).toBe("start");
  });

  it("is not over while nothing says so", async () => {
    expect(await start(new Error("unread"))).toBe("unread");
    expect(await start(new Error("unread"), new Error("unread"))).toBe("unread");
    expect(await start(new Error("unread"), status({}))).toBeNull();
  });
});

describe("a quote that failed", () => {
  it("says no only where Shielded answered", () => {
    const said = (code: string) => saysNo({ code, message: "", data: null });
    for (const code of ["shielded.insufficient_funds", "shielded.below_minimum", "shielded.too_many_notes", "shielded.pool_too_small", "shielded.not_active"]) expect(said(code)).toBeNull();
    for (const code of ["platform.unavailable", "platform.timeout", "shielded.not_synced", "shielded.store_closed", "shielded.unrecorded_spend", "shielded.nothing_to_move", "network_not_open", "internal", "storage", "a.new_code"]) expect(() => said(code)).toThrow(ShieldedComes);
    expect(() => saysNo(new Error("no answer"))).toThrow(ShieldedComes);
    const other = new PayFundingUnread("moves unread");
    expect(() => saysNo(other)).toThrow(other);
  });
});

describe("the change of the last payment", () => {
  const back = (over: Partial<ShieldedStatus>, duffs: number, more = 0) => waits(refuseWhileBack(api(status(over)), "w", duffs, null, more));

  it("is waited for as long as it may pay", async () => {
    const coming = { balance: "20000", unseen: "30000" };
    expect(await back(coming, 50)).toBe("back");
    expect(await back(coming, 51)).toBeNull();
    expect(await back(coming, 60, 10)).toBe("back");
    expect(await back({ balance: "20000" }, 50)).toBeNull();
    // Not known, with no payment made since the start: nothing to name.
    expect(await back({ unseen: null }, 1_000_000)).toBe("start");
    expect(await back({ ...coming, ready: false }, 50)).toBeNull();
  });

  it("is waited for where it came since the balance was asked", async () => {
    const since = (balance: string, duffs: number, held: number) => waits(refuseWhileBack(api(status({ balance })), "w", duffs, held));
    expect(await since("50000", 50, 20)).toBe("back");
    expect(await since("50000", 51, 20)).toBeNull();
    expect(await since("20000", 20, 20)).toBeNull();
  });

  it("isn't known while the balance can't be read, for someone who used it", async () => {
    const unread = (held: number | null) => waits(refuseWhileBack(api(new Error("unread")), "w", 50, held));
    expect(await unread(20)).toBe("unread");
    expect(await unread(null)).toBeNull();
  });
});

it("what comes back isn't known after a payment: it is that one's change", async () => {
  shieldedSettled();
  expect(await waits(refuseWhileBack(api(status({ unseen: null })), "w", 50, null))).toBe("back");
});

it("a read that failed is asked again by itself, later each time, and no more once it isn't wanted", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const refetch = vi.fn();
  function Asks({ failures, wanted }: { failures: number; wanted: boolean }) {
    useAskAgain({ isError: failures > 0, errorUpdateCount: failures, refetch }, wanted);
    return null;
  }
  const listens = { addEventListener: () => undefined, removeEventListener: () => undefined };
  const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: listens, ...listens } as unknown as Element);
  const render = (failures: number, wanted = true) => act(async () => root.render(createElement(Asks, { failures, wanted })));
  const asked = async (ms: number) => {
    refetch.mockClear();
    await act(async () => vi.advanceTimersByTime(ms));
    return refetch.mock.calls.length;
  };
  await render(0);
  expect(await asked(60_000)).toBe(0);
  await render(1);
  expect(await asked(1_999)).toBe(0);
  expect(await asked(1)).toBe(1);
  await render(2);
  expect(await asked(3_999)).toBe(0);
  expect(await asked(1)).toBe(1);
  await render(3);
  await render(3, false);
  expect(await asked(60_000)).toBe(0);
  await act(async () => root.unmount());
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
