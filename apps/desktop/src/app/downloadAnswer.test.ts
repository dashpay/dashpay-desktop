import { afterEach, describe, expect, it, vi } from "vitest";
import type { NetworkInfo } from "../api/generated/types";
import { resetWalletGate } from "../api/lockGate";
import { answerPending, askDownload, downloadFailureText, importAfterQuestion, pendingDownload, pendingHolds, type DownloadApi } from "./downloadAnswer";
import { device } from "./device";

const NOW = new Date("2026-12-21T00:00:00Z");

function setup(metered: boolean | null, extra: Partial<DownloadApi> = {}, kind: NetworkInfo["kind"] = "mainnet") {
  resetWalletGate(false);
  vi.spyOn(device, "info", "get").mockReturnValue({ ...device.info, mobile: true });
  vi.spyOn(device, "metered").mockResolvedValue(metered);
  const order: string[] = [];
  const api = {
    activeNetwork: async () => ({ kind }) as NetworkInfo,
    syncWait: async () => ({ number: 1, waits: false, paused: false, waitsLater: false }),
    answerWifi: vi.fn(async (answer: string) => (order.push(answer), 7)),
    wifiImportEnded: vi.fn(async () => null),
    now: () => NOW,
    ...extra,
  };
  const go = vi.fn(async () => (order.push("go"), true));
  return { api, go, order };
}
const asked = () => vi.waitFor(() => expect(pendingDownload()).toBeGreaterThan(1.4e9));

afterEach(() => {
  answerPending(null);
  resetWalletGate(false);
  vi.restoreAllMocks();
});

describe("a large download outside the first screens", () => {
  it("stores the answer before it begins, and says how an import ended", async () => {
    const { api, go, order } = setup(true);
    const run = importAfterQuestion(api, go);
    await asked();
    expect(go).not.toHaveBeenCalled();
    answerPending("wait");
    expect(await run).toBe(true);
    expect(order).toEqual(["wait", "go"]);
    expect(api.wifiImportEnded).toHaveBeenCalledExactlyOnceWith(7, false);

    go.mockRejectedValueOnce(new Error("no"));
    const failing = importAfterQuestion(api, go);
    await asked();
    answerPending("now");
    await expect(failing).rejects.toThrow("no");
    expect(api.wifiImportEnded).toHaveBeenLastCalledWith(7, true);
  });

  it("does nothing when the question is closed or a lock takes it away", async () => {
    const { api, go } = setup(true);
    const run = importAfterQuestion(api, go);
    await asked();
    answerPending(null);
    expect(await run).toBe(false);
    expect(go).not.toHaveBeenCalled();
    expect(api.answerWifi).not.toHaveBeenCalled();
  });

  it("does nothing when the wallet locked before the question could appear", async () => {
    const { api, go } = setup(true);
    resetWalletGate(true);
    expect(await importAfterQuestion(api, go)).toBe(false);
    expect([pendingDownload(), go.mock.calls]).toEqual([null, []]);
  });

  it("does not begin with an answer that could not be stored, and says so", async () => {
    const { api, go } = setup(null, { answerWifi: vi.fn(async () => Promise.reject(new Error("full"))) });
    const failed = await importAfterQuestion(api, go).catch((e: unknown) => downloadFailureText(e));
    expect(failed).toBe("Your choice couldn't be saved, so nothing was done. Try again.");
    expect(go).not.toHaveBeenCalled();
  });

  it("asks without a connection too where wallets that are there can't send meanwhile, and says that", async () => {
    const { api } = setup(null);
    const run = askDownload(api, { holds: true });
    await asked();
    expect(pendingHolds()).toBe(true);
    answerPending("wait");
    expect(await run).toBe("wait");
    const { api: charged } = setup(true);
    void askDownload(charged);
    await asked();
    expect(pendingHolds()).toBe(false);
  });

  it("counts only the blocks from the height on", async () => {
    const { api } = setup(null);
    expect([await askDownload(api, { height: 900_000 }), await askDownload(api, { height: 2_490_000 })]).toEqual(["wait", null]);
  });

  it("waits unasked without a connection", async () => {
    const { api, go, order } = setup(null);
    await importAfterQuestion(api, go);
    expect(order).toEqual(["wait", "go"]);
  });

  it("asks nothing on a free connection, while the sync waits already, or on a network of little data", async () => {
    const waits = { syncWait: async () => ({ number: 1, waits: true, paused: false, waitsLater: false }) };
    for (const args of [[false], [true, waits], [true, {}, "regtest"]] as const) {
      const { api, go, order } = setup(args[0], args[1], args[2]);
      expect(await importAfterQuestion(api, go)).toBe(true);
      expect(order).toEqual(["go"]);
    }
  });
});
