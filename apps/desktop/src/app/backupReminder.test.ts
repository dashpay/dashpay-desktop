import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FakeWorld, PHRASE, seeded, status, WALLET_A } from "../onboarding/testWorld";
import { OnboardingModel } from "../onboarding/onboarding";
import { backupReminder, dismissBackupReminder, forgetBackupReminder, noteFunded, snoozeBackupReminder } from "./backupReminder";

let values: Map<string, string>;
beforeEach(() => {
  values = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
    removeItem: (key: string) => values.delete(key),
  });
});
afterEach(() => vi.unstubAllGlobals());

describe("backup reminder", () => {
  it("waits 24 hours after the first funded read", () => {
    expect(backupReminder("wallet", 100, true)).toBeNull();
    expect(backupReminder("wallet", 100 + 86_399, true)).toBeNull();
    expect(backupReminder("wallet", 100 + 86_400, true)).toMatchObject({ fundedAt: 100 });
  });

  it("persists snooze and dismissal", () => {
    noteFunded("wallet", 100);
    snoozeBackupReminder("wallet", 100 + 86_400);
    expect(backupReminder("wallet", 100 + 86_401, true)).toBeNull();
    dismissBackupReminder("wallet", 100 + 2 * 86_400);
    expect(backupReminder("wallet", 100 + 3 * 86_400, true)).toBeNull();
  });

  it("tolerates corrupt stored values without throwing on forget", () => {
    for (const raw of ["null", "42", '"bad"', "[]", "{bad"]) {
      values.set("dashwallet.backup-reminders", raw);
      expect(() => forgetBackupReminder("wallet")).not.toThrow();
    }
  });
});

describe("backup reminder after onboarding", () => {
  const make = (world: FakeWorld) => new OnboardingModel(world, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
  const unlocked = () => {
    const world = new FakeWorld();
    world.status = status({ walletsWithSecrets: [WALLET_A] });
    return world;
  };
  const later = (world: FakeWorld) => Math.floor(world.clock / 1000) + 3 * 86_400;

  it("never shows for a wallet restored from its phrase: the user typed it in", async () => {
    const world = unlocked();
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("done");
    noteFunded(model.walletId!, Math.floor(world.clock / 1000));
    expect(backupReminder(model.walletId!, later(world), true)).toBeNull();
  });

  it("still shows for a wallet made here", async () => {
    const world = unlocked();
    const model = make(world);
    await model.startCreate();
    model.confirmWrittenDown();
    const words = PHRASE.split(" ");
    for (const position of model.verifyChallenge) await model.select(model.verifyChips.find((c) => c.word === words[position] && !c.used)!.id);
    expect(model.step).toBe("done");
    noteFunded(model.walletId!, Math.floor(world.clock / 1000));
    expect(backupReminder(model.walletId!, later(world), true)).not.toBeNull();
  });
});
