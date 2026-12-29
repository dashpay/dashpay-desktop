import { describe, expect, it, vi } from "vitest";
import type { ScannerStart } from "../api/generated/types";
import { NativeScanModel, REJECT_COOLDOWN_MS } from "./nativeScan";

function setup(startResult: ScannerStart = { kind: "live", torch: true }) {
  let time = 1000;
  const start = vi.fn(async () => startResult);
  const stop = vi.fn(async () => undefined);
  const torch = vi.fn(async (on: boolean) => on);
  const painted: (() => void)[] = [];
  const env = { start, stop, torch, now: () => time, afterPaint: (then: () => void) => void painted.push(then) };
  const paint = () => painted.splice(0).forEach((then) => then());
  return { model: new NativeScanModel(env), env, start, stop, torch, paint, advance: (ms: number) => (time += ms) };
}

/** Until the shell has the start: it waits out the stop before it. */
const asked = (start: ReturnType<typeof vi.fn>, times = 1) => vi.waitFor(() => expect(start).toHaveBeenCalledTimes(times));

describe("NativeScanModel", () => {
  it("transitions starting -> live, reports torch capability, and toggles torch", async () => {
    const { model, torch } = setup({ kind: "live", torch: true });
    expect(model.state).toEqual({ kind: "starting" });
    await model.start();
    expect(model.state).toEqual({ kind: "live", cameras: [], deviceId: null });
    expect(model.hasTorch).toBe(true);
    expect(model.torchOn).toBe(false);

    await model.toggleTorch();
    expect(torch).toHaveBeenCalledWith(true);
    expect(model.torchOn).toBe(true);

    await model.toggleTorch();
    expect(torch).toHaveBeenLastCalledWith(false);
    expect(model.torchOn).toBe(false);
  });

  it("maps denied, noCamera, unavailable, and start failures to CameraState", async () => {
    for (const kind of ["denied", "noCamera", "unavailable"] as const) {
      const { model } = setup({ kind });
      await model.start();
      expect(model.state).toEqual({ kind });
      expect(model.hasTorch).toBe(false);
    }
    const model = new NativeScanModel({
      start: async () => Promise.reject(new Error("boom")),
      stop: async () => undefined,
      torch: async () => false,
    });
    await model.start();
    expect(model.state).toEqual({ kind: "unavailable" });
  });

  it("keeps the preview until the page has painted over it, then stops the camera", async () => {
    const { model, stop, paint } = setup();
    await model.start();
    model.close();
    expect(model.state).toEqual({ kind: "closed" });
    expect(stop).not.toHaveBeenCalled();
    paint();
    expect(stop).toHaveBeenCalledTimes(1);
  });

  it("a closing scanner leaves alone the camera the next one has started", async () => {
    const { model, env, stop, paint } = setup();
    await model.start();
    model.close();
    const next = new NativeScanModel(env);
    await next.start();
    paint();
    expect(stop).not.toHaveBeenCalled();
    expect(next.state.kind).toBe("live");
  });

  it("stops the native camera if closed while start is still pending", async () => {
    let finish!: (r: ScannerStart) => void;
    const start = vi.fn(() => new Promise<ScannerStart>((r) => (finish = r)));
    const stop = vi.fn(async () => undefined);
    const model = new NativeScanModel({ start, stop, torch: async () => false, afterPaint: (then) => then() });
    const pending = model.start();
    await asked(start);
    model.close();
    expect(model.state).toEqual({ kind: "closed" });
    expect(stop).toHaveBeenCalledTimes(1);
    finish({ kind: "live", torch: true });
    await pending;
    expect(model.state).toEqual({ kind: "closed" });
    expect(stop).toHaveBeenCalledTimes(2);
  });

  it("pauses and resumes cleanly without losing track of state", async () => {
    const { model, start, stop } = setup({ kind: "live", torch: true });
    await model.start();
    await model.toggleTorch();
    expect(model.torchOn).toBe(true);

    model.pause();
    expect(model.state).toEqual({ kind: "paused" });
    expect(model.torchOn).toBe(false);
    expect(stop).toHaveBeenCalledTimes(1);

    await model.resume();
    expect(start).toHaveBeenCalledTimes(2);
    expect(model.state).toEqual({ kind: "live", cameras: [], deviceId: null });
  });

  it("asks for the camera once: the permission prompt over the app is not leaving it", async () => {
    let answer!: (r: ScannerStart) => void;
    const start = vi.fn(() => new Promise<ScannerStart>((r) => (answer = r)));
    const stop = vi.fn(async () => undefined);
    const model = new NativeScanModel({ start, stop, torch: async () => false });
    const pending = model.start();
    await asked(start);
    model.pause();
    expect(model.state.kind).toBe("starting");
    answer({ kind: "denied" });
    await pending;
    await model.resume();
    expect(model.state).toEqual({ kind: "denied" });
    expect(start).toHaveBeenCalledTimes(1);
    expect(stop).not.toHaveBeenCalled();
  });

  it("a start that leaving the app broke off runs again on return, whichever comes first", async () => {
    for (const backFirst of [false, true]) {
      const answers: ((r: ScannerStart) => void)[] = [];
      const start = vi.fn(() => new Promise<ScannerStart>((r) => void answers.push(r)));
      const model = new NativeScanModel({ start, stop: async () => undefined, torch: async () => false });
      const pending = model.start();
      await asked(start);
      model.pause();
      if (backFirst) await model.resume();
      answers[0]!({ kind: "unavailable" });
      if (!backFirst) {
        await pending;
        void model.resume();
      }
      await asked(start, 2);
      answers[1]!({ kind: "unavailable" });
      await vi.waitFor(() => expect(model.state).toEqual({ kind: "unavailable" }));
      expect(start).toHaveBeenCalledTimes(2);
    }
  });

  it("a camera that comes on while the app is away waits for the return", async () => {
    let answer!: (r: ScannerStart) => void;
    const start = vi.fn(() => new Promise<ScannerStart>((r) => (answer = r)));
    const stop = vi.fn(async () => undefined);
    const model = new NativeScanModel({ start, stop, torch: async () => false });
    const pending = model.start();
    await asked(start);
    model.pause();
    answer({ kind: "live", torch: false });
    await pending;
    expect(model.state).toEqual({ kind: "paused" });
    expect(stop).toHaveBeenCalledTimes(1);
    void model.resume();
    await asked(start, 2);
  });

  it("starts again only once the stop before it has landed", async () => {
    const { model, start, stop } = setup();
    await model.start();
    let landed!: () => void;
    stop.mockImplementationOnce(() => new Promise<undefined>((r) => (landed = () => r(undefined))));
    model.pause();
    const back = model.resume();
    await new Promise((r) => setTimeout(r, 0));
    expect(model.state.kind).toBe("starting");
    expect(start).toHaveBeenCalledTimes(1);
    landed();
    await back;
    expect(start).toHaveBeenCalledTimes(2);
    expect(model.state.kind).toBe("live");
  });

  it("a camera the shell lost says so and can be tried again", async () => {
    const { model, stop } = setup();
    await model.start();
    model.lost();
    expect(model.state).toEqual({ kind: "unavailable" });
    expect(model.hasTorch).toBe(false);
    expect(stop).not.toHaveBeenCalled();
    await model.resume();
    expect(model.state).toEqual({ kind: "unavailable" });
    await model.start();
    expect(model.state.kind).toBe("live");
  });

  it("a camera lost before the start's answer arrived is not shown as live", async () => {
    let answer!: (r: ScannerStart) => void;
    const start = vi.fn(() => new Promise<ScannerStart>((r) => (answer = r)));
    const model = new NativeScanModel({ start, stop: async () => undefined, torch: async () => false });
    const pending = model.start();
    await asked(start);
    model.lost();
    answer({ kind: "live", torch: true });
    await pending;
    expect(model.state).toEqual({ kind: "unavailable" });
  });

  it("tries a refused code again only once it has been out of view, and a new one at once", async () => {
    const { model, advance } = setup({ kind: "live", torch: false });
    expect(model.shouldTakeCameraCode(["not-dash"])).toBe(false);
    await model.start();
    expect(model.shouldTakeCameraCode(["not-dash"])).toBe(true);
    model.noteRejected(["not-dash"]);

    for (let seen = 0; seen < 10; seen++) {
      advance(400);
      expect(model.shouldTakeCameraCode(["not-dash"])).toBe(false);
    }
    expect(model.shouldTakeCameraCode(["not-dash", "dash:Xvalid"])).toBe(true);
    model.noteRejected(["not-dash", "other"]);
    expect(model.shouldTakeCameraCode(["other", "not-dash"])).toBe(false);
    expect(model.shouldTakeCameraCode(["other"])).toBe(false);

    advance(REJECT_COOLDOWN_MS);
    expect(model.shouldTakeCameraCode(["not-dash"])).toBe(true);
  });
});
