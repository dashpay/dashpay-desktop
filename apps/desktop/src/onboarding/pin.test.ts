// The app PIN (briefs/pin-unlock.md): the seam's marker, the lock model's PIN wording, the confirm
// sheet's refusal for a PIN, and onboarding's Set PIN and "Use Face ID?".

import { describe, expect, it } from "vitest";
import { isPinCredential, isPinWallet, isWellFormedPin, PIN_LENGTH, pinCredential, pinLengthOf, wrongPinText } from "../app/pin";
import { authRefusal } from "../screens/pay/model";
import type { DeviceInfo } from "../app/device";
import { BIOMETRIC_CREDENTIAL, biometricIcon, devicePrompt, engineCredential } from "../app/deviceUnlock";
import { waitText } from "../components/PinPad";
import { t } from "../i18n";
import { LockModel } from "./lock";
import { OnboardingModel } from "./onboarding";
import { appError, FakeWorld, PHRASE, seeded, status, WALLET_A } from "./testWorld";

const PIN = "123456";
const WORDS = PHRASE.split(" ");

describe("the PIN's credential marker", () => {
  it("is six digits or four, and only the marker reads as one", () => {
    expect(PIN_LENGTH).toBe(6);
    const marker = pinCredential(PIN);
    expect(isPinCredential(marker)).toBe(true);
    expect(isPinCredential(PIN)).toBe(false);
    expect(isPinCredential(null)).toBe(false);
    expect(isWellFormedPin(PIN)).toBe(true);
    expect(isWellFormedPin("1234")).toBe(true);
    for (const bad of ["12345", "1234567", "123", "12a456", "12a4", ""]) expect(isWellFormedPin(bad)).toBe(false);
  });

  it("a PIN wallet is the status's `pin`", () => {
    const status = { available: true, reason: null, biometrics: true, protected: true, keyLost: false, biometricUnlock: true, pin: true, pinWaitSecs: null, pinAttemptsLeft: null, pinUnknown: false };
    expect(isPinWallet(null)).toBe(false);
    expect(isPinWallet(status)).toBe(true);
    expect(isPinWallet({ ...status, pin: false })).toBe(false);
    expect(pinLengthOf({ ...status, pinLength: 4 })).toBe(4);
    expect(pinLengthOf({ ...status, pinLength: 6 })).toBe(6);
    // Not known yet, or not a length this build knows: a new PIN's.
    for (const unknown of [null, status, { ...status, pinLength: 5 }]) expect(pinLengthOf(unknown)).toBe(PIN_LENGTH);
  });
});

function lockedWorld(): FakeWorld {
  const world = new FakeWorld();
  world.passphrase = pinCredential(PIN);
  world.status = status({ state: "locked", walletsWithSecrets: [WALLET_A] });
  return world;
}

async function lockModel(world: FakeWorld) {
  const model = new LockModel(world, world.now);
  await model.load();
  return model;
}

describe("the lock model with a PIN (docs/design/MOBILE-UNLOCK.md, App PIN error codes)", () => {
  it("a wrong PIN says nothing while attempts are many", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    world.unlockErrors = [appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: null })];
    expect(await model.unlock(pinCredential("000000"), false)).toBe(false);
    expect(model.pin).toBe(true);
    expect(model.message).toBeNull();
  });

  it("says Wrong PIN alone, and what the last try does once only a few remain", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    world.unlockErrors = [appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: 9 })];
    expect(await model.unlock(pinCredential("000000"), false)).toBe(false);
    expect(model.message).toBe("Wrong PIN");
    world.unlockErrors = [appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: 2 })];
    expect(await model.unlock(pinCredential("000000"), false)).toBe(false);
    expect(model.message).toBe("2 tries, then you need your phrase");
  });

  it("reading the vault again takes its wait, and drops one it no longer has", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "locked", walletsWithSecrets: [WALLET_A], failedAttempts: 4 });
    world.lastFailureAt = world.clock;
    const model = await lockModel(world);
    expect(model.message).toBe("Too many attempts. Try again in 6 minutes.");
    world.status = status({ state: "locked", walletsWithSecrets: [WALLET_A], failedAttempts: 0 });
    world.lastFailureAt = null;
    await model.load();
    expect(model.retryAt).toBeNull();
    expect(model.message).toBeNull();
  });

  it("a wait is no sentence: the screen counts it down", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    world.unlockErrors = [appError("app.pin_wait", { kind: "retryAfter", secs: 60 })];
    expect(await model.unlock(pinCredential(PIN), false)).toBe(false);
    expect(model.retryAt).not.toBeNull();
    expect(model.blocked).toBe(true);
    expect(model.message).toBeNull();
  });

  it("a destroyed PIN leaves only the recovery phrase", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    world.unlockErrors = [appError("app.pin_destroyed")];
    expect(await model.unlock(pinCredential("000000"), false)).toBe(false);
    expect(model.disabled).toBe(true);
    expect(model.message).toBeNull();
    // Reading the vault again (the page shown again) keeps it so.
    await model.load();
    expect(model.disabled).toBe(true);
  });

  it("a PIN the phone dropped for good says so: not a wrong PIN, nothing counted", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    world.unlockErrors = [appError("app.pin_invalidated")];
    expect(await model.unlock(pinCredential(PIN), false)).toBe(false);
    expect(model.code).toBe("app.pin_invalidated");
    expect(model.message).toBe("This phone's security changed, so the PIN no longer opens this wallet.");
    expect(model.disabled).toBe(false);
    expect(model.retryAt).toBeNull();
  });

  it("the right PIN opens the vault", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    expect(await model.unlock(pinCredential(PIN), false)).toBe(true);
  });

  it("a typed passphrase still reads as before", async () => {
    const world = lockedWorld();
    const model = await lockModel(world);
    expect(await model.unlock("wrong", false)).toBe(false);
    expect(model.pin).toBe(false);
    expect(model.message).toMatch(/^Wrong passphrase\./);
  });
});

describe("a sheet's refusal of a PIN", () => {
  it("says Wrong PIN, and what the last try does for the last few; silent where no try destroys the PIN", () => {
    expect(authRefusal(appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: null }))).toEqual({ kind: "wrongPassphrase", text: "", waitSecs: 0 });
    expect(authRefusal(appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: 7 }))).toEqual({ kind: "wrongPassphrase", text: "Wrong PIN", waitSecs: 0 });
    expect(authRefusal(appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: 1 }))).toEqual({ kind: "wrongPassphrase", text: "Last try, then you need your phrase", waitSecs: 0 });
  });

  it("a wait is its seconds, not a sentence", () => {
    expect(authRefusal(appError("app.pin_wait", { kind: "retryAfter", secs: 360 }))).toEqual({ kind: "wrongPassphrase", text: "", waitSecs: 360 });
  });

  it("a biometric the operation cannot take leaves the pad, silent", () => {
    for (const code of ["app.pin_required", "app.pin_biometric_changed", "app.pin_biometric_unavailable"] as const)
      expect(authRefusal(appError(code))).toEqual({ kind: "wrongPassphrase", text: "", waitSecs: 0 });
  });

  it("a passphrase's refusal reads as before", () => {
    expect(authRefusal(appError("vault.wrong_passphrase", { kind: "wrongPassphrase", failedAttempts: 1, retryAfterSecs: null }))).toMatchObject({ text: expect.stringMatching(/passphrase/i) });
  });
});

/** A phone with no vault yet, whose backend turns a PIN wallet's biometric on (`setPinBiometric`). */
function phoneWorld() {
  const world = new FakeWorld();
  const enrolled: string[] = [];
  const api = Object.assign(world, {
    setPinBiometric: async (pin: string, on: boolean) => {
      if (on) enrolled.push(pin);
      return { available: true, reason: null, biometrics: true, protected: true, keyLost: false, biometricUnlock: on, pin: true, pinWaitSecs: null, pinAttemptsLeft: null, pinUnknown: false };
    },
  });
  return { world, api, enrolled };
}

async function solve(model: OnboardingModel) {
  for (const position of model.verifyChallenge.slice(model.verifiedCount)) {
    const chip = model.verifyChips.find((c) => c.word === WORDS[position] && !c.used)!;
    await model.select(chip.id);
  }
}

describe("onboarding with a PIN", () => {
  it("Set PIN, then Use Face ID?, then the phrase; the vault is the PIN's, with the biometric on", async () => {
    const { world, api, enrolled } = phoneWorld();
    const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
    await model.startCreate();
    expect(model.step).toBe("choosePassphrase");
    await model.choosePin(PIN, true);
    expect(model.step).toBe("biometricOffer");
    expect(world.creates).toEqual([]);
    world.passphrase = pinCredential(PIN);
    await model.answerBiometric(true);
    expect(model.step).toBe("showPhrase");
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(world.creates).toEqual([pinCredential(PIN)]);
    expect(enrolled).toEqual([pinCredential(PIN)]);
    expect(model.keepsVaultChoice).toBe(false);
  });

  it("a Face ID asked for is turned on after the wallet is added, and also when adding it fails", async () => {
    for (const fails of [false, true]) {
      const { world, api, enrolled } = phoneWorld();
      const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
      await model.startCreate();
      await model.choosePin(PIN, true);
      world.passphrase = pinCredential(PIN);
      await model.answerBiometric(true);
      model.confirmWrittenDown();
      if (fails) world.importErrors = [appError("storage", null, "disk full")];
      await solve(model);
      expect(model.step).toBe(fails ? "failed" : "done");
      await new Promise((r) => setTimeout(r, 0));
      expect(enrolled).toEqual([pinCredential(PIN)]);
    }
  });

  it("Not now makes the wallet with the PIN alone", async () => {
    const { world, api, enrolled } = phoneWorld();
    const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
    await model.startCreate();
    await model.choosePin(PIN, true);
    await model.answerBiometric(false);
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(enrolled).toEqual([]);
  });

  it("a phone without a biometric goes straight to the phrase", async () => {
    const { world, api } = phoneWorld();
    const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
    await model.startCreate();
    await model.choosePin(PIN, false);
    expect(model.step).toBe("showPhrase");
  });

  it("a biometric that fails to turn on leaves the PIN wallet made", async () => {
    const { world, api } = phoneWorld();
    api.setPinBiometric = async () => {
      throw appError("app.device_unlock_cancelled");
    };
    world.passphrase = pinCredential(PIN);
    const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
    await model.startCreate();
    await model.choosePin(PIN, true);
    await model.answerBiometric(true);
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
  });

  it("Back from Use Face ID? drops the PIN and asks for it again", async () => {
    const { api, world } = phoneWorld();
    const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
    await model.startCreate();
    await model.choosePin(PIN, true);
    expect(model.keepsVaultChoice).toBe(true);
    model.back();
    expect(model.step).toBe("choosePassphrase");
    expect(model.keepsVaultChoice).toBe(false);
  });
});

describe("a phone's backup can wait (create's Later)", () => {
  const phone = () => {
    const { world, api, enrolled } = phoneWorld();
    world.passphrase = pinCredential(PIN);
    const model = new OnboardingModel(api, "testnet", { random: seeded(42n), now: () => new Date(world.clock) });
    model.phone = true;
    return { world, model, enrolled };
  };

  it("after the PIN and Face ID: Back up now or Later; Later makes the wallet with its backup pending", async () => {
    const { world, model, enrolled } = phone();
    await model.startCreate();
    await model.choosePin(PIN, true);
    await model.answerBiometric(true);
    expect(model.step).toBe("backupOffer");
    expect(model.phraseWords).toEqual([]);
    await model.backUpLater();
    expect(model.step).toBe("done");
    expect(world.imports).toHaveLength(1);
    expect(enrolled).toEqual([pinCredential(PIN)]);
    expect(world.backups.get(model.walletId!)).toBe("pending");
    expect(model.keepsVaultChoice).toBe(false);
  });

  it("Back up now shows the phrase; Back from it is the offer again; the checked wallet is backed up", async () => {
    const { world, model } = phone();
    await model.startCreate();
    await model.choosePin(PIN, false);
    expect(model.step).toBe("backupOffer");
    model.backUpNow();
    expect(model.step).toBe("showPhrase");
    expect(model.phraseWords).toHaveLength(12);
    model.back();
    expect(model.step).toBe("backupOffer");
    model.backUpNow();
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(world.backups.get(model.walletId!)).toBe("verified");
  });

  it("a vault that refuses the PIN after Later asks for the PIN again, then makes the wallet without the offer", async () => {
    const { world, model } = phone();
    world.createErrors = [appError("vault.passphrase_rejected")];
    await model.startCreate();
    await model.choosePin(PIN, false);
    await model.backUpLater();
    expect(model.step).toBe("choosePassphrase");
    await model.choosePin(PIN, false);
    expect(model.step).toBe("done");
    expect(world.backups.get(model.walletId!)).toBe("pending");
  });

  it("the desktop has no offer: the phrase comes straight after the passphrase", async () => {
    const { model } = phone();
    model.phone = false;
    await model.startCreate();
    await model.choosePin(PIN, false);
    expect(model.step).toBe("showPhrase");
  });

  it("restore on a phone asks Use Face ID? after the PIN, as create does", async () => {
    const { world, model, enrolled } = phone();
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("choosePassphrase");
    await model.choosePin(PIN, true);
    expect(model.step).toBe("biometricOffer");
    expect(enrolled).toEqual([]);
    await model.answerBiometric(true);
    expect(model.step).toBe("done");
    expect(enrolled).toEqual([pinCredential(PIN)]);
    expect(world.backups.get(model.walletId!)).toBe("verified");
  });

  it("restore: Not now makes the wallet with the PIN alone; no biometric on the phone, no question", async () => {
    const declined = phone();
    await declined.model.startRestore();
    await declined.model.updateRestoreText(PHRASE);
    await declined.model.finishRestore();
    await declined.model.choosePin(PIN, true);
    await declined.model.answerBiometric(false);
    expect(declined.model.step).toBe("done");
    expect(declined.enrolled).toEqual([]);
    const none = phone();
    await none.model.startRestore();
    await none.model.updateRestoreText(PHRASE);
    await none.model.finishRestore();
    await none.model.choosePin(PIN, false);
    expect(none.model.step).toBe("done");
    expect(none.enrolled).toEqual([]);
  });
});

describe("a PIN wallet's system prompts say PIN, never passphrase", () => {
  it("its unlock, confirmation and enrolment prompts go back to the pad", () => {
    for (const kind of ["pinUnlock", "pinConfirm", "pinEnroll"] as const) {
      const p = devicePrompt(kind);
      expect(`${p.title} ${p.subtitle} ${p.cancel}`).not.toMatch(/passphrase/i);
    }
    expect(devicePrompt("pinUnlock").cancel).toBe("Use PIN");
    expect(devicePrompt("pinConfirm").cancel).toBe("Use PIN");
    expect(devicePrompt("pinConfirm").title).not.toMatch(/unlock/i);
    // A passphrase wallet's biometric still goes back to its passphrase.
    expect(devicePrompt("biometricUnlock").cancel).toBe("Use passphrase");
  });

  it("a biometric-only prompt names the phone's one sensor, and both when it has both or does not say", () => {
    const phone = (os: "ios" | "android", biometricKind?: "face" | "fingerprint"): DeviceInfo => ({ os, mobile: true, ...(biometricKind ? { biometricKind } : {}), capabilities: { biometrics: true } }) as DeviceInfo;
    const subtitles = (info: DeviceInfo) => (["biometricUnlock", "biometricEnroll", "pinUnlock", "pinConfirm", "pinEnroll"] as const).map((k) => devicePrompt(k, info).subtitle);
    expect(subtitles(phone("android", "fingerprint"))).toEqual(["Use your fingerprint to unlock the wallet.", "Confirm with your fingerprint. Your passphrase is not stored.", "Use your fingerprint to unlock the wallet.", "Use your fingerprint to continue", "Confirm with your fingerprint."]);
    expect(subtitles(phone("android", "face"))).toEqual(["Use your face to unlock the wallet.", "Confirm with your face. Your passphrase is not stored.", "Use your face to unlock the wallet.", "Use your face to continue", "Confirm with your face."]);
    expect(subtitles(phone("android"))).toEqual(["Use your fingerprint or face to unlock the wallet.", "Confirm with your fingerprint or face. Your passphrase is not stored.", "Use your fingerprint or face to unlock the wallet.", "Use your fingerprint or face to continue", "Confirm with your fingerprint or face."]);
    expect(devicePrompt("pinConfirm", phone("ios", "face")).subtitle).toBe("Use Face ID to continue");
    expect(devicePrompt("pinConfirm", phone("ios", "fingerprint")).subtitle).toBe("Use Touch ID to continue");
    // The screen lock's own prompts name every way it opens.
    expect(devicePrompt("confirm", phone("android", "fingerprint")).subtitle).toBe("Use your fingerprint, face or screen lock to continue");
    expect([phone("android", "face"), phone("android", "fingerprint"), phone("android"), phone("ios", "face"), phone("ios", "fingerprint")].map((p) => biometricIcon(p))).toEqual(["faceId", "fingerprint", "fingerprint", "faceId", "fingerprint"]);
  });

  it("a grant's biometric marker asks to confirm, not to unlock", () => {
    const spec = engineCredential({ kind: "passphrase", passphrase: BIOMETRIC_CREDENTIAL });
    expect(spec).toMatchObject({ kind: "biometric", prompt: devicePrompt("pinConfirm") });
  });
});

describe("a wait as a person reads it", () => {
  it("minutes and seconds below an hour; hours and minutes above", () => {
    expect(waitText(t, 59)).toBe("0:59");
    expect(waitText(t, 359)).toBe("5:59");
    expect(waitText(t, 3599)).toBe("59:59");
    expect(waitText(t, 21 * 3600 + 35 * 60 + 48)).toBe("21 h 35 min");
  });
});

describe("a wrong PIN's line", () => {
  it("says Wrong PIN alone while more than three tries remain", () => {
    for (const left of [9, 8, 7, 6, 5, 4]) expect(wrongPinText(t, left)).toBe("Wrong PIN");
  });

  it("says what the last try does for the last three", () => {
    expect(wrongPinText(t, 3)).toBe("3 tries, then you need your phrase");
    expect(wrongPinText(t, 2)).toBe("2 tries, then you need your phrase");
    expect(wrongPinText(t, 1)).toBe("Last try, then you need your phrase");
  });

  it("is what every pad's refusal says: Send, Change PIN, a vote (authRefusal)", () => {
    for (const [left, text] of [[9, "Wrong PIN"], [3, "3 tries, then you need your phrase"], [1, "Last try, then you need your phrase"]] as const)
      expect(authRefusal(appError("app.pin_wrong", { kind: "pinWrong", attemptsLeft: left }))).toEqual({ kind: "wrongPassphrase", text, waitSecs: 0 });
  });
});
