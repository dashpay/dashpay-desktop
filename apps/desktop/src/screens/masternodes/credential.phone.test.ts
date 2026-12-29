// The masternode credential on a phone (screens/masternodes/credential.tsx): no passphrase field while
// the phone has not said whether the wallet is device-protected, and the status read again when the
// engine answers that the wallet unlocks with the phone.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, createElement, useLayoutEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { CredentialSpec } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { device, installDeviceBridge, webDeviceInfo } from "../../app/device";
import { DEVICE_CREDENTIAL } from "../../app/deviceUnlock";
import { pinCredential } from "../../app/pin";
import { useCredential, type Credential } from "./credential";

let calls: string[];
let deviceAnswer: Promise<unknown> | null;
let authorizeAnswer: Promise<unknown> | null;
let submitted: CredentialSpec[];
const backend = new Proxy({} as Backend, {
  get: (_, name: string) => (...args: unknown[]) => {
    calls.push(name);
    if (name === "lockStatus") return Promise.resolve({ encrypted: true, locked: false, retryAfterSecs: null });
    if (name === "paymentAuthentication") return Promise.resolve(true);
    if (name === "deviceUnlockStatus" && deviceAnswer) return deviceAnswer;
    if (name === "authorize") {
      submitted.push(args[2] as CredentialSpec);
      return authorizeAnswer ?? Promise.resolve(null);
    }
    return Promise.resolve(null);
  },
});
let root: Root;
let client: QueryClient;
let seen: Credential | null;
let firstProtectedCommit: Pick<Credential, "device" | "pin" | "passphrase"> | null;
function Probe({ active }: { active: boolean }) {
  const credential = useCredential("w", "ask", 1000, active);
  seen = credential;
  useLayoutEffect(() => {
    const { device, pin, passphrase } = credential;
    if (device || pin) firstProtectedCommit ??= { device, pin, passphrase };
  }, [credential]);
  return null;
}
const tick = () => act(() => new Promise((r) => setTimeout(r, 0)));
const show = (active: boolean) =>
  act(async () => {
    root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Probe, { active }))));
  });

describe("masternode credential on a phone", () => {
  const desktop = device.info;
  const status = { available: true, reason: null, biometrics: true, protected: true, pin: false, biometricUnlock: false };
  beforeEach(() => {
    const noop = () => {};
    calls = [];
    deviceAnswer = null;
    authorizeAnswer = null;
    submitted = [];
    seen = null;
    firstProtectedCommit = null;
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    vi.stubGlobal("window", { HTMLIFrameElement: class {}, setInterval, clearInterval });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    client.clear();
    // A query's last answer is told in a timer, also after the page is gone, and React then reads `window`.
    await new Promise((done) => setTimeout(done));
    vi.unstubAllGlobals();
    installDeviceBridge({ info: desktop });
  });

  it("is never ready (no passphrase field) while the device status is unknown", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    let answer: (v: unknown) => void = () => {};
    deviceAnswer = new Promise((r) => (answer = r));
    await show(true);
    await tick();
    expect(seen?.device).toBe(false);
    expect(seen?.prompt).toBe("passphrase");
    expect(seen?.ready).toBe(false);
    await act(async () => answer(status));
    await tick();
    expect(seen?.device).toBe(true);
  });

  it("reads the device status again when the engine says the wallet unlocks with the device", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    deviceAnswer = Promise.resolve({ ...status, protected: false });
    authorizeAnswer = Promise.reject({ code: "app.device_unlock_required", message: "this wallet unlocks with the device lock", data: null });
    authorizeAnswer.catch(() => {});
    await show(true);
    await tick();
    const reads = calls.filter((c) => c === "deviceUnlockStatus").length;
    await act(async () => seen!.setPassphrase("typed"));
    await act(async () => {
      await seen!.authorize({ kind: "spend" } as never);
    });
    await tick();
    expect(calls).toContain("authorize");
    expect(calls.filter((c) => c === "deviceUnlockStatus").length).toBeGreaterThan(reads);
  });

  it.each([
    ["device-protected", { ...status, protected: true, pin: false }],
    ["PIN", { ...status, protected: true, pin: true }],
  ])("clears the passphrase in the first committed render for a %s wallet (#2431)", async (_, answerStatus) => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    let answer: (v: unknown) => void = () => {};
    deviceAnswer = new Promise((r) => (answer = r));
    await show(true);
    await tick();
    await act(async () => seen!.setPassphrase("secret-pass"));
    expect(seen?.passphrase).toBe("secret-pass");
    expect(firstProtectedCommit).toBeNull();
    const authorizeBeforeSwitch = seen!.authorize;
    await act(async () => answer(answerStatus));
    await tick();
    await tick();
    expect(firstProtectedCommit).toEqual({ device: answerStatus.protected, pin: answerStatus.pin, passphrase: "" });
    await act(async () => {
      await authorizeBeforeSwitch({ kind: "governance" });
    });
    expect(submitted).toEqual([]);
    const marker = answerStatus.pin ? pinCredential("123456") : DEVICE_CREDENTIAL;
    if (answerStatus.pin) {
      // A PIN wallet takes its PIN in the step its press opens: a field that can draw it, the press, the PIN.
      const nothing = { head: "", tail: "" };
      await act(async () => void seen!.claimStep({ read: () => ({ place: { height: null, scroll: null }, line: { label: "", figure: "", text: "" }, title: "", summary: nothing, held: { summary: nothing, total: "" } }) }));
      let pressed: Promise<unknown> = Promise.resolve();
      await act(async () => void (pressed = seen!.authorize({ kind: "governance" })));
      await act(async () => seen!.answerStep({ kind: "pin", marker, verdict: () => undefined }));
      await act(async () => void (await pressed));
    } else
      await act(async () => {
        await seen!.authorize({ kind: "governance" });
      });
    expect(submitted).toEqual([{ kind: "passphrase", passphrase: marker }]);
  });

  it("returns no grant, and revokes it, once the sheet its step named changed while the PIN was checked", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    deviceAnswer = Promise.resolve({ ...status, protected: true, pin: true });
    authorizeAnswer = Promise.resolve({ id: "grant-7" });
    await show(true);
    await tick();
    await tick();
    const nothing = { head: "", tail: "" };
    await act(async () => void seen!.claimStep({ read: () => ({ place: { height: null, scroll: null }, line: { label: "", figure: "", text: "" }, title: "", summary: nothing, held: { summary: nothing, total: "" } }) }));
    let holds = true;
    await act(async () => seen!.holdStep(() => holds));
    let pressed: Promise<unknown> = Promise.resolve();
    await act(async () => void (pressed = seen!.authorize({ kind: "governance" })));
    let result: unknown = "unsettled";
    await act(async () => {
      seen!.answerStep({ kind: "pin", marker: pinCredential("123456"), verdict: () => undefined });
      // The sheet says something else while the PIN is checked.
      holds = false;
      result = await pressed;
    });
    expect(result).toBeNull();
    expect(submitted).toHaveLength(1);
    expect(calls).toContain("revokeGrant");
  });

  it("sends no PIN entered in the step once the cache says the wallet no longer takes one", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    deviceAnswer = Promise.resolve({ ...status, protected: true, pin: true });
    await show(true);
    await tick();
    await tick();
    expect(seen?.pin).toBe(true);
    const nothing = { head: "", tail: "" };
    await act(async () => void seen!.claimStep({ read: () => ({ place: { height: null, scroll: null }, line: { label: "", figure: "", text: "" }, title: "", summary: nothing, held: { summary: nothing, total: "" } }) }));
    let pressed: Promise<unknown> = Promise.resolve();
    await act(async () => void (pressed = seen!.authorize({ kind: "governance" })));
    expect(seen?.stepOpen).toBe(true);
    const unlockQuery = client.getQueryCache().findAll({ queryKey: keys.deviceUnlock }).find((query) => query.isActive());
    let result: unknown = "unsettled";
    await act(async () => {
      client.setQueryData(unlockQuery!.queryKey, { ...status, protected: true, pin: false });
      seen!.answerStep({ kind: "pin", marker: pinCredential("123456"), verdict: () => undefined });
      result = await pressed;
    });
    expect(result).toBeNull();
    expect(submitted).toEqual([]);
  });

  it("refuses a delayed passphrase submission once the cache switches to device authorization", async () => {
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    deviceAnswer = Promise.resolve({ ...status, protected: false });
    await show(true);
    await tick();
    await act(async () => seen!.setPassphrase("secret-pass"));
    const authorizeBeforeSwitch = seen!.authorize;
    const unlockQuery = client.getQueryCache().findAll({ queryKey: keys.deviceUnlock }).find((query) => query.isActive());
    expect(unlockQuery).toBeDefined();
    await act(async () => {
      client.setQueryData(unlockQuery!.queryKey, status);
      expect(firstProtectedCommit).toBeNull();
      await authorizeBeforeSwitch({ kind: "governance" });
    });
    await tick();
    expect(submitted).toEqual([]);
  });
});
