import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { DeviceUnlockStatus, PinProbeStatus } from "../api/generated/types";
import { BackendContext } from "../api/queries";
import { device, installDeviceBridge, webDeviceInfo } from "./device";
import { ONBOARDING_PIN_WAIT_MS, PIN_LENGTH_READS, PIN_OFFER_WAIT_MS, rereadPinLength, useDeviceUnlock, usePinAvailable, usePinOffer, usePinOfferDecided } from "./useDeviceUnlock";

// Whether a new PIN is offered: only once the PIN probe has answered (its own request, never a
// status), and only where it can be kept; after a bounded wait with no answer, none. Every render is
// recorded, so no frame may offer a PIN before the answer.

type Frame = { available: boolean; offer: boolean | "waiting" | "gaveUp"; decided: boolean | "gaveUp" | null };
let frames: Frame[] = [];
let root: Root;
let client: QueryClient;
let waitMs = PIN_OFFER_WAIT_MS;
const desktop = device.info;

const STATUS: PinProbeStatus = { pinUnknown: false };
const CANNOT: PinProbeStatus = { pinReason: "noHardware", pinUnknown: false };
const UNKNOWN: PinProbeStatus = { pinUnknown: true };
/** A status that says nothing of a new PIN yet, as every status before the probe has answered. */
const PROMPT_STATUS: DeviceUnlockStatus = {
  available: true,
  reason: null,
  biometrics: false,
  protected: false,
  keyLost: false,
  biometricUnlock: false,
  pin: false,
  pinWaitSecs: null,
  pinAttemptsLeft: null,
  pinUnknown: true,
};

function held<T = PinProbeStatus>() {
  let answer!: (value: T) => void;
  const promise = new Promise<T>((resolve) => (answer = resolve));
  return { promise, answer };
}

function backend(
  probe: (() => Promise<PinProbeStatus>) | undefined,
  pinSupported = true,
  status: () => Promise<DeviceUnlockStatus> = async () => PROMPT_STATUS,
): Backend {
  return {
    pinSupported,
    lockStatus: async () => ({ state: "unlocked", encrypted: true, walletsWithSecrets: [] }),
    deviceUnlockStatus: probe ? status : undefined,
    deviceUnlockPinProbe: probe,
  } as unknown as Backend;
}

function Probe() {
  // As Security does: the status read beside the offer.
  useDeviceUnlock();
  frames.push({ available: usePinAvailable(), offer: usePinOffer(waitMs), decided: usePinOfferDecided(waitMs) });
  return null;
}

const mount = (b: Backend) =>
  act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: b }, createElement(Probe)))));

/** Lets an answer already given reach the render. */
const settled = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
/** Until the last render no longer waits (an answer given has reached it), at most 50 turns. */
async function answered() {
  for (let i = 0; i < 50 && frames.at(-1)?.offer === "waiting"; i++) await settled();
}
/** Page time passes. */
const elapse = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

const phone = () => installDeviceBridge({ info: webDeviceInfo("", "?device=android") });

beforeEach(() => {
  frames = [];
  waitMs = PIN_OFFER_WAIT_MS;
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  const noop = () => {};
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
});

afterEach(async () => {
  await act(async () => root.unmount());
  client.clear();
  installDeviceBridge({ info: desktop });
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("a PIN's length is read again only for answers in a row that lack it, a bounded number of times", () => {
  const pin: DeviceUnlockStatus = { ...PROMPT_STATUS, protected: true, pin: true };
  const query = { state: { data: undefined, dataUpdateCount: 0, errorUpdateCount: 0 } } as unknown as Parameters<typeof rereadPinLength>[0];
  const read = (data: DeviceUnlockStatus) => {
    Object.assign(query.state, { data, dataUpdateCount: query.state.dataUpdateCount + 1 });
    return rereadPinLength(query);
  };
  const failed = () => {
    Object.assign(query.state, { errorUpdateCount: query.state.errorUpdateCount + 1 });
    return rereadPinLength(query);
  };
  expect(rereadPinLength(query)).toBe(false);
  for (let i = 0; i < 25; i++) expect(read({ ...pin, pinLength: 4 })).toBe(false);
  expect(read(pin)).toBe(true);
  expect(read({ ...pin, pinLength: 4 })).toBe(false);
  // The whole number again, failed reads counted, then no more until a length was read.
  for (let i = 1; i < PIN_LENGTH_READS; i++) expect(i % 2 ? read(pin) : failed()).toBe(true);
  expect(failed()).toBe(false);
  expect(read(pin)).toBe(false);
  expect(read({ ...pin, pinLength: 4 })).toBe(false);
  expect(read(pin)).toBe(true);
  // A PIN that is gone has no pad to draw.
  expect(read({ ...pin, keyLost: true })).toBe(false);
});

it("a phone whose probe has not answered offers no PIN and waits; once it answers that it can, the PIN is offered", async () => {
  phone();
  const status = held();
  await mount(backend(() => status.promise));
  expect(frames.length).toBeGreaterThan(0);
  expect(frames.every((f) => !f.available && f.offer === "waiting" && f.decided === null)).toBe(true);
  await act(async () => status.answer(STATUS));
  await answered();
  expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: true });
});

it("a phone that answers it can't keep a PIN never offers one, before or after the answer", async () => {
  phone();
  const status = held();
  await mount(backend(() => status.promise));
  await act(async () => status.answer(CANNOT));
  await answered();
  expect(frames.some((f) => f.available || f.offer === true || f.decided === true)).toBe(false);
  expect(frames.at(-1)).toEqual({ available: false, offer: false, decided: false });
});

// The 1 s re-read while `pinUnknown` is React Query's interval, which this harness cannot run
// (it decides "server" before `window` is stubbed): e2e pin-availability.spec.ts `pinUnknown=2`.
it("a probe still out (`pinUnknown`) is neither can nor cannot: the phone waits, and offers the PIN once a read says it can", async () => {
  phone();
  const answers = [UNKNOWN, UNKNOWN, STATUS];
  const read = vi.fn(async () => answers.shift() ?? STATUS);
  await mount(backend(read));
  for (let i = 0; i < 5; i++) await settled();
  for (let i = 0; i < 4 && frames.at(-1)?.offer === "waiting"; i++) {
    expect(frames.at(-1)).toEqual({ available: false, offer: "waiting", decided: null });
    await act(async () => void (await client.refetchQueries({ queryKey: ["pinProbe"] })));
    for (let j = 0; j < 5; j++) await settled();
  }
  const first = frames.findIndex((f) => f.offer !== "waiting");
  expect(first).toBeGreaterThan(0);
  expect(frames.slice(first).every((f) => f.available && f.offer === true)).toBe(true);
  expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: true });
});

for (const [name, ms] of [
  ["Security and the reset", PIN_OFFER_WAIT_MS],
  ["onboarding's protect step", ONBOARDING_PIN_WAIT_MS],
] as const) {
  it(`${name}: a phone that never answers waits ${ms / 1000} s, then offers no PIN, for good once decided`, async () => {
    phone();
    waitMs = ms;
    const status = held();
    await mount(backend(() => status.promise));
    await elapse(ms - 100);
    expect(frames.at(-1)).toEqual({ available: false, offer: "waiting", decided: null });
    await elapse(100);
    expect(frames.at(-1)).toEqual({ available: false, offer: "gaveUp", decided: "gaveUp" });
    // A late answer may add an offer where a screen allows it; a decided flow keeps its kind.
    await act(async () => status.answer(STATUS));
    for (let i = 0; i < 50 && frames.at(-1)?.offer !== true; i++) await settled();
    expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: "gaveUp" });
  });

  it(`${name}: an answer before ${ms / 1000} s is never the fallback`, async () => {
    phone();
    waitMs = ms;
    const status = held();
    await mount(backend(() => status.promise));
    await elapse(ms - 500);
    await act(async () => status.answer(STATUS));
    await answered();
    await elapse(ms);
    expect(frames.some((f) => f.offer === "gaveUp" || f.decided === "gaveUp")).toBe(false);
    expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: true });
  });
}

it("a computer offers no PIN and never waits", async () => {
  await mount(backend(undefined));
  await settled();
  expect(frames.length).toBeGreaterThan(0);
  expect(frames.every((f) => !f.available && f.offer === false && f.decided === false)).toBe(true);
});

it("a build that makes no PIN wallets offers none on a phone that could keep one", async () => {
  phone();
  await mount(backend(async () => STATUS, false));
  await answered();
  expect(frames.at(-1)).toEqual({ available: false, offer: false, decided: false });
});

it("only the probe's own answer offers a PIN: a status, prompt or held, never does", async () => {
  phone();
  const probe = held();
  const status = held<DeviceUnlockStatus>();
  await mount(backend(() => probe.promise, true, () => status.promise));
  await act(async () => status.answer({ ...PROMPT_STATUS, pinUnknown: false }));
  for (let i = 0; i < 5; i++) await settled();
  expect(frames.every((f) => !f.available && f.offer === "waiting" && f.decided === null)).toBe(true);
  await act(async () => probe.answer(STATUS));
  await answered();
  expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: true });
});

it("a status that never answers holds up no PIN offer: the probe's answer alone decides it", async () => {
  phone();
  await mount(backend(async () => STATUS, true, () => new Promise<DeviceUnlockStatus>(() => {})));
  await answered();
  expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: true });
});

it("a status read again for a new vault state (a credential change, a lock), and held, never takes the offer back to waiting", async () => {
  phone();
  let wallets: string[] = [];
  let statuses = 0;
  const b = {
    pinSupported: true,
    lockStatus: async () => ({ state: "unlocked", encrypted: true, walletsWithSecrets: wallets }),
    deviceUnlockStatus: () => (++statuses === 1 ? Promise.resolve(PROMPT_STATUS) : new Promise<DeviceUnlockStatus>(() => {})),
    deviceUnlockPinProbe: async () => STATUS,
  } as unknown as Backend;
  await mount(b);
  await answered();
  expect(frames.at(-1)).toEqual({ available: true, offer: true, decided: true });
  const from = frames.length;
  wallets = ["a"];
  await act(async () => void (await client.refetchQueries({ queryKey: ["lockStatus"] })));
  for (let i = 0; i < 5; i++) await settled();
  expect(statuses).toBeGreaterThan(1);
  expect(frames.slice(from).every((f) => f.offer === true && f.available)).toBe(true);
});
