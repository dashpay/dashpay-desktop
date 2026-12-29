import { afterEach, describe, expect, it, vi } from "vitest";
import { askScanned, forgetScanned, noteScanned, readScanned } from "./walletScanned";

const sync = (caughtUp: boolean, tipHeight: number | null) => ({ caughtUp, tipHeight });
/** An engine whose sync and scan heights a test sets. */
function engine(at: { caughtUp: boolean; tip: number | null; heights: Record<string, number | null> }) {
  return { at, syncStatus: vi.fn(async () => sync(at.caughtUp, at.tip)), walletScanHeight: vi.fn(async (id: string) => at.heights[id]) } as unknown as Parameters<typeof readScanned>[0] & { at: typeof at };
}
const read = async (caughtUp: boolean, tip: number | null, height: number | null, walletId = "a") => readScanned(engine({ caughtUp, tip, heights: { [walletId]: height } }), walletId);

describe("whether a wallet's scan has reached the tip", () => {
  afterEach(() => forgetScanned());

  it("only once the network is caught up and this wallet's own scan is there too", async () => {
    expect(await read(true, null, 100)).toBe(false);
    expect(await read(true, 100, null)).toBe(false);
    // Headers that have only begun: the tip is no higher than where a restored wallet starts.
    expect(await read(false, 100, 100)).toBe(false);
    expect(await read(true, 2_100, 100)).toBe(false);
    expect(await read(true, 101, 100)).toBe(false);
    expect(await read(true, 100, 100)).toBe(true);
  });

  it("stays so for a new block, a sync that stops, and another wallet's long scan", async () => {
    await read(true, 100, 100);
    expect(await read(true, 101, 100)).toBe(true);
    expect(await read(false, 140, 100)).toBe(true);
    expect(await read(false, null, 100)).toBe(true);
    expect(await read(false, 140, 100, "b")).toBe(false);
  });

  it("ends where the wallet is scanned again from further back, by one block too, until it is at the tip", async () => {
    for (const from of [1_000, 4_998, 4_999]) {
      await read(true, 5_000, 5_000);
      expect(await read(true, 5_000, from), `from ${from}`).toBe(false);
      // Back past where it was, with the tip ahead by now: the engine still refuses to sign.
      expect(await read(false, 5_100, 4_999)).toBe(false);
      expect(await read(false, 5_100, 5_050)).toBe(false);
      expect(await read(true, 5_100, 5_099)).toBe(false);
      expect(await read(true, 5_100, 5_100)).toBe(true);
      forgetScanned();
    }
  });

  it("knows a rescan from the highest height it saw, not from where it was first at the tip", async () => {
    await read(true, 5_000, 5_000);
    await read(true, 5_050, 5_050);
    expect(await read(false, 5_050, 5_020)).toBe(false);
  });

  it("sees a rescan while no payment is open: each sync event reads every wallet, once at a time", async () => {
    const e = engine({ caughtUp: true, tip: 100, heights: { a: 100, b: 5 } });
    const wallets = [{ walletId: "a" }, { walletId: "b" }];
    const event = async () => {
      noteScanned(e, sync(e.at.caughtUp, e.at.tip), wallets);
      noteScanned(e, sync(e.at.caughtUp, e.at.tip), wallets);
      await new Promise((r) => setTimeout(r));
    };
    await event();
    expect(e.walletScanHeight).toHaveBeenCalledTimes(2);
    Object.assign(e.at, { caughtUp: false, heights: { a: 40, b: 5 } });
    await event();
    Object.assign(e.at, { tip: 150, heights: { a: 120, b: 5 } });
    expect([await readScanned(e, "a"), await readScanned(e, "b")]).toEqual([false, false]);
  });

  it("goes by the read that began last, whichever answers first", async () => {
    await read(true, 100, 100);
    let answer!: (h: number) => void;
    const slow = readScanned({ syncStatus: async () => sync(true, 100) as never, walletScanHeight: () => new Promise<number>((r) => (answer = r)) }, "a");
    expect(await read(true, 101, 101)).toBe(true);
    answer(100);
    expect(await slow).toBe(true);
    expect(await read(false, 102, 101)).toBe(true);
  });

  it("takes nothing from a read that began before the wallet was forgotten", async () => {
    let answer!: (h: number) => void;
    const slow = readScanned({ syncStatus: async () => sync(true, 100) as never, walletScanHeight: () => new Promise<number>((r) => (answer = r)) }, "a");
    forgetScanned("a");
    answer(100);
    expect(await slow).toBe(false);
    expect(await read(false, 100, 100)).toBe(false);
  });

  it("is not known while either read fails", async () => {
    const offline = () => Promise.reject(new Error("offline"));
    const e = engine({ caughtUp: true, tip: 100, heights: { a: 100 } });
    expect(await readScanned({ ...e, syncStatus: offline }, "a")).toBe(false);
    await expect(askScanned({ ...e, walletScanHeight: offline }, "a")).rejects.toThrow("offline");
    expect(await readScanned(e, "a")).toBe(true);
    expect(await readScanned({ ...e, walletScanHeight: offline }, "a")).toBe(false);
  });
});
