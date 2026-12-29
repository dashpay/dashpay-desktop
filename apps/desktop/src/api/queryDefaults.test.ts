import { MutationObserver, onlineManager, QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QUERY_DEFAULTS } from "./queryDefaults";

const settle = () => new Promise((r) => setTimeout(r, 20));

describe("reads and actions while the web view says offline", () => {
  let client: QueryClient;
  const stops: (() => void)[] = [];
  const watch = (key: string, queryFn: () => Promise<unknown>, more: object = {}) => {
    const observer = new QueryObserver(client, { queryKey: [key], queryFn, ...more });
    stops.push(observer.subscribe(() => {}));
    return observer;
  };

  beforeEach(() => {
    client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
    client.mount();
  });
  afterEach(() => {
    for (const stop of stops.splice(0)) stop();
    client.unmount();
    client.clear();
    onlineManager.setOnline(true);
  });

  it("a read is made at once, and one that succeeded is not made again when the network is back", async () => {
    onlineManager.setOnline(false);
    const read = vi.fn(async () => "locked");
    const observer = watch("lock", read);
    await settle();
    expect(observer.getCurrentResult()).toMatchObject({ data: "locked", fetchStatus: "idle" });
    await client.invalidateQueries({ queryKey: ["lock"] });
    expect(read).toHaveBeenCalledTimes(2);
    onlineManager.setOnline(true);
    await settle();
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("a read that failed says so, and is made again when the network is back, with or without older data", async () => {
    let up = true;
    const read = vi.fn(async () => {
      if (!up) throw new Error("no network");
      return "fresh";
    });
    const kept = watch("kept", read);
    await settle();
    up = false;
    onlineManager.setOnline(false);
    await client.invalidateQueries({ queryKey: ["kept"] });
    const first = watch("first", read);
    await settle();
    expect(kept.getCurrentResult()).toMatchObject({ status: "error", data: "fresh" });
    expect(first.getCurrentResult()).toMatchObject({ status: "error", data: undefined });
    up = true;
    onlineManager.setOnline(true);
    await settle();
    for (const o of [kept, first]) expect(o.getCurrentResult()).toMatchObject({ status: "success", data: "fresh" });
  });

  it("an action runs at once or not at all: one that failed offline does not run when the network is back", async () => {
    onlineManager.setOnline(false);
    const act = vi.fn(async () => {
      throw new Error("no network");
    });
    const action = new MutationObserver(client, { mutationFn: act });
    await expect(action.mutate()).rejects.toThrow("no network");
    expect(action.getCurrentResult()).toMatchObject({ status: "error", isPaused: false });
    onlineManager.setOnline(true);
    await settle();
    expect(act).toHaveBeenCalledTimes(1);
  });
});
