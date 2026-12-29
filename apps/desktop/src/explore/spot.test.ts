import { afterEach, describe, expect, it, vi } from "vitest";
import type { DeviceBridge, DeviceOs, Located } from "../app/device";

function bridgeFor(os: DeviceOs, locate?: (fresh: boolean) => Promise<Located>): DeviceBridge {
  const mobile = os === "ios" || os === "android";
  return {
    info: {
      os,
      mobile,
      capabilities: {
        haptics: mobile,
        share: mobile,
        nativeScan: mobile,
        biometrics: mobile,
        systemBack: mobile,
        screenCapture: !mobile,
        pasteText: true,
        fileManager: !mobile,
        launchAtLogin: !mobile,
        selfUpdate: !mobile,
        screenProtection: mobile,
        notifications: mobile,
        maps: mobile,
        locate: locate !== undefined,
        appSettings: mobile,
        locationSettings: os === "android",
      },
    },
    ...(locate ? { locate } : {}),
  };
}

async function loadSpot(os: DeviceOs, locate?: (fresh: boolean) => Promise<Located>) {
  vi.resetModules();
  const deviceMod = await import("../app/device");
  deviceMod.installDeviceBridge(bridgeFor(os, locate));
  return import("./spot");
}

describe("explore auto-locate", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it("enables auto-locate on iOS and Android with native locate, never on desktop", async () => {
    const ios = await loadSpot("ios", async () => ({ kind: "denied" }));
    expect(ios.canAutoLocateExplore()).toBe(true);
    expect(ios.shouldAutoLocateExplore()).toBe(true);

    const android = await loadSpot("android", async () => ({ kind: "denied" }));
    expect(android.canAutoLocateExplore()).toBe(true);
    expect(android.shouldAutoLocateExplore()).toBe(true);

    const mac = await loadSpot("macos", async () => ({ kind: "found", at: { lat: 40, lon: -74 } }));
    expect(mac.canAutoLocateExplore()).toBe(false);
    expect(mac.shouldAutoLocateExplore()).toBe(false);

    const mobileNoLocate = await loadSpot("ios");
    expect(mobileNoLocate.canAutoLocateExplore()).toBe(false);
  });

  it("auto-locates once per run and deduplicates concurrent locate calls", async () => {
    let resolveLocate!: (value: Located) => void;
    const locate = vi.fn(() => new Promise<Located>((resolve) => void (resolveLocate = resolve)));
    const s = await loadSpot("ios", locate);

    s.autoLocateExploreSpot();
    s.autoLocateExploreSpot();
    const explicit = s.locateExploreSpot();

    expect(locate).toHaveBeenCalledTimes(1);
    expect(s.getExploreLocating()).toBe(true);
    expect(s.shouldAutoLocateExplore()).toBe(false);

    resolveLocate({ kind: "denied" });
    await expect(explicit).resolves.toEqual({ kind: "denied" });
    expect(s.getExploreLocating()).toBe(false);
    expect(s.getExploreLocateFailure()).toBe("denied");

    // Refused once: auto-locate does not fire again, while explicit presses still ask the OS.
    s.autoLocateExploreSpot();
    expect(locate).toHaveBeenCalledTimes(1);

    const retry = s.locateExploreSpot();
    expect(locate).toHaveBeenCalledTimes(2);
    resolveLocate({ kind: "found", at: { lat: 40.75, lon: -73.98 } });
    await expect(retry).resolves.toEqual({ kind: "found", at: { lat: 40.75, lon: -73.98 } });
    expect(s.getExploreLocateFailure()).toBeNull();
    expect(s.getExploreSpot()).toEqual({ at: { lat: 40.75, lon: -73.98 }, label: null });
  });

  it("ignores a late auto-locate result or failure when a manual city was chosen meanwhile", async () => {
    let resolveLocate!: (value: Located) => void;
    const locate = vi.fn(() => new Promise<Located>((resolve) => void (resolveLocate = resolve)));
    const s = await loadSpot("android", locate);

    s.autoLocateExploreSpot();
    const pending = s.pendingExploreLocate()!;
    const manual = { at: { lat: 41.88, lon: -87.63 }, label: "Chicago, Illinois" };
    s.setExploreSpot(manual);

    resolveLocate({ kind: "found", at: { lat: 40.75, lon: -73.98 } });
    await pending;

    expect(s.getExploreSpot()).toEqual(manual);
    expect(s.getExploreLocateFailure()).toBeNull();

    // A late failure after a manual pick also does not set locateFailure.
    const next = s.locateExploreSpot();
    s.setExploreSpot(manual);
    resolveLocate({ kind: "denied" });
    await next;
    expect(s.getExploreSpot()).toEqual(manual);
    expect(s.getExploreLocateFailure()).toBeNull();
  });

  it("refreshes a recent fix in the background unless a manual pick or newer locate is in flight", async () => {
    let resolveFresh!: (value: Located) => void;
    let resolveExplicit!: (value: Located) => void;
    let calls = 0;
    const locate = vi.fn((fresh: boolean) => {
      calls += 1;
      if (calls === 1) return Promise.resolve<Located>({ kind: "found", at: { lat: 40.76, lon: -73.98 }, recent: true });
      if (fresh) return new Promise<Located>((resolve) => void (resolveFresh = resolve));
      return new Promise<Located>((resolve) => void (resolveExplicit = resolve));
    });
    const s = await loadSpot("android", locate);

    await s.locateExploreSpot();
    expect(s.getExploreSpot()).toEqual({ at: { lat: 40.76, lon: -73.98 }, label: null });
    expect(locate).toHaveBeenNthCalledWith(2, true);

    // Start an explicit locate before the older background fresh fix lands.
    const explicit = s.locateExploreSpot();
    resolveFresh({ kind: "found", at: { lat: 40.77, lon: -73.99 } });
    await Promise.resolve();
    // Background fresh fix did not bump spotVersion or overwrite while explicit locate is active.
    expect(s.getExploreSpot()).toEqual({ at: { lat: 40.76, lon: -73.98 }, label: null });

    resolveExplicit({ kind: "found", at: { lat: 40.75, lon: -73.98 } });
    await explicit;
    expect(s.getExploreSpot()).toEqual({ at: { lat: 40.75, lon: -73.98 }, label: null });
  });

  it("arms and consumes a single retry on return from OS settings, cleared by manual place", async () => {
    const s = await loadSpot("android", async () => ({ kind: "off" }));
    expect(s.consumeLocateOnReturn()).toBe(false);
    s.armLocateOnReturn();
    expect(s.consumeLocateOnReturn()).toBe(true);
    expect(s.consumeLocateOnReturn()).toBe(false);

    s.armLocateOnReturn();
    s.setExploreSpot({ at: { lat: 40.71, lon: -74.0 }, label: "New York, New York" });
    expect(s.consumeLocateOnReturn()).toBe(false);
  });

  it("skips auto-locate when a manual city is saved in localStorage", async () => {
    const saved = JSON.stringify({ at: { lat: 40.71, lon: -74.0 }, label: "New York, New York" });
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => (key === "dw-explore-place" ? saved : null),
      setItem: () => undefined,
      removeItem: () => undefined,
    });
    const locate = vi.fn(async (): Promise<Located> => ({ kind: "found", at: { lat: 1, lon: 2 } }));
    const s = await loadSpot("ios", locate);

    expect(s.shouldAutoLocateExplore()).toBe(false);
    s.autoLocateExploreSpot();
    expect(locate).not.toHaveBeenCalled();
  });
});
