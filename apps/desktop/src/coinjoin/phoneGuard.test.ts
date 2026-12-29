import { describe, expect, it, vi } from "vitest";
import type { CoinJoinSettings, CoinJoinStatus, WalletSummary } from "../api/generated/types";
import { PHONE_START_GRACE_MS, phoneGuardWork, runPhoneGuard, turnOffWhenQuiet, type PhoneGuardApi } from "./phoneGuard";

const COIN = 100_000_000;
const settings = (enabled: boolean): CoinJoinSettings => ({ enabled, multiSession: false, maxSessions: 4, rounds: 4, targetAmountDash: 3, denomsGoal: 50, denomsHardCap: 300 });
const status = (walletId: string, state: CoinJoinStatus["state"], fullyMixed = 0, target = 3 * COIN, sessions = 0) =>
  ({
    walletId,
    state,
    stopReason: null,
    unavailable: null,
    balances: { fullyMixed },
    amountAndRounds: { amount: target, rounds: 4, insufficientInputs: false },
    sessions: Array.from({ length: sessions }, () => ({})),
  }) as unknown as CoinJoinStatus;

const NOW = 1_000_000;
const LONG_AGO = NOW - PHONE_START_GRACE_MS - 1;

describe("a phone's mixing guard: on only while a Mix press's run goes, and only up to its amount", () => {
  it("stops a run that reached its target, and turns CoinJoin off with it", () => {
    expect(phoneGuardWork(settings(true), [status("a", "mixing", 3 * COIN)], NOW, LONG_AGO)).toEqual({ stop: ["a"], turnOff: true, heldUntil: null });
    // Within a Mix press's grace too: a reached run is not a start on its way.
    expect(phoneGuardWork(settings(true), [status("a", "mixing", 3 * COIN)], NOW, NOW)).toMatchObject({ stop: ["a"], turnOff: true });
  });

  it("leaves a run short of its target alone", () => {
    expect(phoneGuardWork(settings(true), [status("a", "mixing", 2 * COIN)], NOW, LONG_AGO)).toEqual({ stop: [], turnOff: false, heldUntil: null });
  });

  it("turns off CoinJoin that is on with nothing running and nothing in a session (a stop, a lock, a killed start, a desktop's restore)", () => {
    expect(phoneGuardWork(settings(true), [status("a", "idle"), status("b", "idle")], NOW, LONG_AGO)).toEqual({ stop: [], turnOff: true, heldUntil: null });
  });

  it("waits while a session is still open, a wallet still stops, or a Mix press's start is on its way", () => {
    expect(phoneGuardWork(settings(true), [status("a", "idle", 0, 3 * COIN, 1)], NOW, LONG_AGO).turnOff).toBe(false);
    expect(phoneGuardWork(settings(true), [status("a", "stopping")], NOW, LONG_AGO).turnOff).toBe(false);
    expect(phoneGuardWork(settings(true), [status("a", "idle")], NOW, NOW - 1000)).toEqual({ stop: [], turnOff: false, heldUntil: NOW - 1000 + PHONE_START_GRACE_MS });
  });

  it("does nothing while CoinJoin is off", () => {
    expect(phoneGuardWork(settings(false), [status("a", "idle")], NOW, LONG_AGO)).toEqual({ stop: [], turnOff: false, heldUntil: null });
  });

  const api = (stored: CoinJoinSettings, statuses: CoinJoinStatus[]) => {
    const fake = {
      coinjoinSettings: vi.fn(async () => stored),
      setCoinjoinSettings: vi.fn(async (next: CoinJoinSettings) => ((stored = next), null)),
      coinjoinStatus: vi.fn(async (id: string) => statuses.find((s) => s.walletId === id)!),
      stopMixing: vi.fn(async (id: string) => ((statuses = statuses.map((s) => (s.walletId === id ? { ...s, state: "idle" as const } : s))), null)),
      listWallets: vi.fn(async () => statuses.map((s) => ({ walletId: s.walletId, watchOnly: false }) as WalletSummary)),
    } satisfies PhoneGuardApi;
    return { fake, read: () => stored };
  };

  it("a pass stops the reached run, then turns off on a fresh read keeping every other value", async () => {
    const { fake, read } = api(settings(true), [status("a", "mixing", 3 * COIN)]);
    await expect(runPhoneGuard(fake, Date.now() + PHONE_START_GRACE_MS + 1)).resolves.toBe(true);
    expect(fake.stopMixing).toHaveBeenCalledWith("a");
    expect(read()).toEqual({ ...settings(true), enabled: false });
  });

  it("a wallet whose status did not answer holds the turn-off back, never another wallet's stop", () => {
    expect(phoneGuardWork(settings(true), [status("a", "idle")], NOW, LONG_AGO, 1)).toMatchObject({ stop: [], turnOff: false });
    expect(phoneGuardWork(settings(true), [status("a", "mixing", 3 * COIN)], NOW, LONG_AGO, 1)).toMatchObject({ stop: ["a"], turnOff: false });
  });

  it("a pass whose read or write fails says so, so the guard tries again; the reached run is still stopped", async () => {
    const { fake } = api(settings(true), [status("a", "mixing", 3 * COIN), status("b", "idle")]);
    const read = fake.coinjoinStatus.getMockImplementation()!;
    fake.coinjoinStatus.mockImplementation(async (id: string) => (id === "b" ? Promise.reject(new Error("no")) : read(id)));
    await expect(runPhoneGuard(fake)).resolves.toBe(false);
    expect(fake.stopMixing).toHaveBeenCalledWith("a");
    expect(fake.setCoinjoinSettings).not.toHaveBeenCalled();
    const off = api(settings(true), [status("a", "idle")]);
    off.fake.setCoinjoinSettings.mockImplementation(async () => Promise.reject(new Error("locked")));
    await expect(runPhoneGuard(off.fake)).resolves.toBe(false);
  });

  it("never turns off under another wallet that still mixes", async () => {
    const { fake, read } = api(settings(true), [status("a", "idle"), status("b", "mixing", COIN)]);
    await turnOffWhenQuiet(fake, ["a"]);
    expect(fake.setCoinjoinSettings).not.toHaveBeenCalled();
    expect(read().enabled).toBe(true);
  });
});
