import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { device, installDeviceBridge, webDeviceInfo } from "../app/device";
import { BIOMETRIC_CREDENTIAL, DEVICE_CREDENTIAL, pinCredential } from "../app/deviceUnlock";
import { IpcBackend } from "./tauri";

// The device and biometric markers stand for the phone's prompt (docs/design/MOBILE-UNLOCK.md):
// each maps to its own command, and no command ever receives one as a typed passphrase.
describe("device credential markers", () => {
  let calls: { cmd: string; args: unknown }[];
  beforeEach(() => {
    vi.stubGlobal("window", globalThis);
    calls = [];
    mockIPC((cmd, args) => {
      calls.push({ cmd, args });
      return cmd.startsWith("authorize") ? { id: "g", purpose: { kind: "revealSecret" }, walletId: null, expiresAt: 0, singleUse: true } : null;
    });
  });
  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  const markerSent = () => ["dw:device-lock", "dw:biometric", "dw:pin"].some((m) => JSON.stringify(calls).includes(m));

  it("routes each marker to the prompt's command", async () => {
    const b = new IpcBackend("tauri");
    await b.unlock(DEVICE_CREDENTIAL);
    await b.unlockMixingOnly(DEVICE_CREDENTIAL);
    await b.unlock(BIOMETRIC_CREDENTIAL);
    await b.createVault(DEVICE_CREDENTIAL);
    await b.changePassphrase(DEVICE_CREDENTIAL, "typed");
    await b.recoverWithMnemonic("aa", "phrase", "", DEVICE_CREDENTIAL);
    expect(calls.map((c) => c.cmd)).toEqual([
      "unlock_with_device",
      "unlock_with_device",
      "unlock_with_biometrics",
      "create_vault_with_device",
      "add_passphrase",
      "recover_with_device",
    ]);
    expect(markerSent()).toBe(false);
  });

  it("sends a device credential, not the marker, to every grant", async () => {
    const b = new IpcBackend("tauri");
    const credential = { kind: "passphrase" as const, passphrase: DEVICE_CREDENTIAL };
    await b.authorize({ kind: "revealSecret" }, "aa", credential);
    await b.authorizeSet([{ kind: "revealSecret" }], "aa", credential).catch(() => undefined);
    await b.destroyVault(credential);
    expect(calls.map((c) => (c.args as { credential?: { kind: string } }).credential?.kind)).toEqual(["device", "device", "device"]);
    expect(markerSent()).toBe(false);
  });

  it("routes a PIN to the PIN commands, with the digits alone, on a phone only", async () => {
    const desktop = device.info;
    expect(new IpcBackend("tauri").pinSupported).toBe(false);
    await expect(new IpcBackend("tauri").unlock(pinCredential("482916"))).rejects.toMatchObject({ code: "app.pin_unavailable" });
    expect(calls).toEqual([]);
    installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36", "") });
    onTestFinished(() => installDeviceBridge({ info: desktop }));
    const b = new IpcBackend("tauri");
    expect(b.pinSupported).toBe(true);
    const pin = pinCredential("482916");
    const next = pinCredential("000000");
    await b.unlock(pin);
    await b.unlockMixingOnly(pin);
    await b.createVault(pin);
    await b.recoverWithMnemonic("aa", "phrase", "", pin);
    await b.changePassphrase(pin, next);
    await b.changePassphrase(DEVICE_CREDENTIAL, next);
    await b.changePassphrase("typed", next);
    await b.changePassphrase(pin, "typed");
    await b.setPinBiometric(pin, true);
    await b.authorize({ kind: "revealSecret" }, "aa", { kind: "passphrase", passphrase: pin });
    await b.destroyVault({ kind: "passphrase", passphrase: pin });
    expect(calls.map((c) => c.cmd)).toEqual([
      "unlock_with_pin",
      "unlock_with_pin",
      "create_vault_with_pin",
      "recover_with_pin",
      "change_pin",
      "lock_status",
      "device_to_pin",
      "lock_status",
      "passphrase_to_pin",
      "pin_to_passphrase",
      "set_pin_biometric",
      "authorize",
      "destroy_vault",
    ]);
    expect(calls[0].args).toEqual({ pin: "482916", mixingOnly: false });
    expect(calls[1].args).toEqual({ pin: "482916", mixingOnly: true });
    expect(calls[4].args).toEqual({ oldPin: "482916", newPin: "000000" });
    expect(calls[8].args).toEqual({ passphrase: "typed", newPin: "000000" });
    expect(calls[9].args).toEqual({ pin: "482916", newPassphrase: "typed" });
    expect((calls[11].args as { credential: unknown }).credential).toEqual({ kind: "pin", pin: "482916" });
    expect((calls[12].args as { credential: unknown }).credential).toEqual({ kind: "pin", pin: "482916" });
    expect(markerSent()).toBe(false);
  });

  it("a PIN change that went through stays done when the status cannot be read after it", async () => {
    const desktop = device.info;
    installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36", "") });
    onTestFinished(() => installDeviceBridge({ info: desktop }));
    mockIPC((cmd) => {
      calls.push({ cmd, args: null });
      if (cmd === "lock_status") throw { code: "app.network_not_open", message: "no session", data: null };
      return null;
    });
    const b = new IpcBackend("tauri");
    await expect(b.changePassphrase(pinCredential("482916"), pinCredential("000000"))).resolves.toBeNull();
    await expect(b.changePassphrase(DEVICE_CREDENTIAL, pinCredential("000000"))).resolves.toBeNull();
    expect(calls.map((c) => c.cmd)).toEqual(["change_pin", "lock_status", "device_to_pin", "lock_status"]);
  });

  it("never sends a marker as a new passphrase: a routing slip is refused before any call", async () => {
    const desktop = device.info;
    installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36", "") });
    onTestFinished(() => installDeviceBridge({ info: desktop }));
    const b = new IpcBackend("tauri");
    const refusals = [
      b.createVault(BIOMETRIC_CREDENTIAL),
      b.changePassphrase("typed", DEVICE_CREDENTIAL),
      b.changePassphrase(DEVICE_CREDENTIAL, BIOMETRIC_CREDENTIAL),
      b.changePassphrase(pinCredential("482916"), DEVICE_CREDENTIAL),
      b.recoverWithMnemonic("aa", "phrase", "", BIOMETRIC_CREDENTIAL),
      b.encryptVault(DEVICE_CREDENTIAL, "g"),
    ];
    for (const refused of refusals) await expect(refused).rejects.toMatchObject({ code: "invalid_argument" });
    expect(calls).toEqual([]);
  });

  it("passes a typed passphrase through unchanged", async () => {
    const b = new IpcBackend("tauri");
    await b.unlock("typed");
    expect(calls).toEqual([{ cmd: "unlock", args: { passphrase: "typed" } }]);
  });
});
