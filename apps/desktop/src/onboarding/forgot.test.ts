// Forgot passphrase (IOS-014): the Swift `WalletsSecurityAndHomeTests` IOS-014 tests, ported by
// parity ID, plus the D11 warning about the other wallets.

import { describe, expect, it } from "vitest";
import { ForgotPassphraseModel, ForgotText, opensWithTyped } from "./forgot";
import { PassphraseText } from "./passphrase";
import { appError, FakeWorld, PHRASE, status, summary, WALLET_A, WALLET_B } from "./testWorld";
import { DEVICE_CREDENTIAL } from "../app/deviceUnlock";
import { pinCredential } from "../app/pin";

function world(walletsWithSecrets = [WALLET_A, WALLET_B]): FakeWorld {
  const w = new FakeWorld();
  w.status = status({ state: "locked", walletsWithSecrets });
  w.wallets = [summary(WALLET_A, "Main"), summary(WALLET_B, "Savings")];
  w.phrases.set(WALLET_A, PHRASE);
  w.phrases.set(WALLET_B, "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong");
  return w;
}

async function loaded(w: FakeWorld) {
  const model = new ForgotPassphraseModel(w);
  await model.load();
  return model;
}

describe("forgot passphrase view model", () => {
  it("IOS014_forgotPassphraseChecksThePhraseThenReplacesTheVault", async () => {
    const w = world();
    const model = await loaded(w);
    expect(model.step).toBe("wallet");
    expect(model.wallets.map((x) => x.name)).toEqual(["Main", "Savings"]);
    model.chooseWallet(WALLET_A);
    // D11: the other wallet loses its keys, and the user is told before anything else.
    expect(model.step).toBe("consequences");
    expect(model.others).toEqual(["Savings"]);
    model.acceptConsequences();
    expect(model.step).toBe("phrase");
    await model.updatePhrase("bad phrase");
    expect(model.entry.problem).not.toBeNull();
    model.continuePhrase();
    expect(model.step).toBe("phrase");
    await model.updatePhrase(`  Abandon ${PHRASE.split(" ").slice(1).join(" ")} `);
    model.continuePhrase();
    expect(model.step).toBe("newPassphrase");
    await model.submitNewPassphrase("new", "nope");
    expect(model.error).toBe(PassphraseText.mismatch);
    await model.submitNewPassphrase("new", "new");
    expect(model.step).toBe("done");
    expect(w.recoveries).toEqual([{ walletId: WALLET_A, mnemonic: PHRASE, bip39Passphrase: "", newPassphrase: "new" }]);
    expect(model.walletsWithoutSecrets).toEqual(["Savings"]);
    expect(ForgotText.walletsWithoutSecrets(model.walletsWithoutSecrets)).toContain("Savings");
  });

  it("isolates each name of the list, so a bidi override in one cannot reorder the next", () => {
    expect(ForgotText.consequences(["\u202Eelbat", "Savings"])).toMatch(/\u2068\u202Eelbat\u2069 \S+ Savings/);
    expect(ForgotText.walletsWithoutSecrets(["Main", "Savings"])).toMatch(/: Main \S+ Savings\./);
  });

  it("only a vault that opened with a typed passphrase can be opened after the reset", () => {
    expect(opensWithTyped(null, false)).toBe(true);
    expect(opensWithTyped({ pin: false, protected: false }, true)).toBe(true);
    expect(opensWithTyped({ pin: true, protected: false }, true)).toBe(false);
    expect(opensWithTyped({ pin: false, protected: true }, true)).toBe(false);
    expect(opensWithTyped(null, true), "the phone has not answered").toBe(false);
  });

  it("a phone-lock recovery sends the device marker, and a closed prompt goes back to the phrase", async () => {
    const w = world([WALLET_A]);
    const model = await loaded(w);
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    expect(model.step).toBe("newPassphrase");
    w.recoverErrors.push(appError("app.device_unlock_cancelled"));
    await model.useDeviceLock();
    expect(model.step).toBe("phrase");
    expect(model.error).not.toBeNull();
    expect(model.entry.phrase).toBeFalsy();
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    await model.useDeviceLock();
    expect(model.step).toBe("done");
    expect(w.recoveries.map((r) => r.newPassphrase)).toEqual([DEVICE_CREDENTIAL, DEVICE_CREDENTIAL]);
    expect(model.oldVaultStays).toBe(true);
  });

  it("a phone-lock recovery that needs a restart first says so, and does not send the user back to the phrase", async () => {
    const w = world([WALLET_A]);
    const model = await loaded(w);
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    expect(model.step).toBe("newPassphrase");
    w.recoverErrors.push(appError("app.device_unlock_restart"));
    await model.useDeviceLock();
    expect(model.step).toBe("failed");
    expect(model.entry.phrase).toBeFalsy();
  });

  it("a PIN recovery sends the PIN's marker, then turns the biometric on with it; a refused biometric leaves the PIN", async () => {
    const enrolled: [string, boolean][] = [];
    const w = world([WALLET_A]);
    const model = new ForgotPassphraseModel(
      Object.assign(Object.create(w) as FakeWorld, {
        setPinBiometric: async (pin: string, on: boolean) => {
          enrolled.push([pin, on]);
          throw appError("app.device_unlock_cancelled");
        },
      }),
    );
    await model.load();
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    await model.usePin("246810", true);
    expect(model.step).toBe("done");
    expect(w.recoveries.map((r) => r.newPassphrase)).toEqual([pinCredential("246810")]);
    expect(enrolled).toEqual([[pinCredential("246810"), true]]);
    expect(model.entry.phrase).toBeFalsy();
  });

  it("a PIN recovery without the biometric asks nothing more; a mismatch goes back to the phrase", async () => {
    const enrolled: unknown[] = [];
    const w = world([WALLET_A]);
    const model = new ForgotPassphraseModel(Object.assign(Object.create(w) as FakeWorld, { setPinBiometric: async (...a: unknown[]) => (enrolled.push(a), null as never) }));
    await model.load();
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    w.recoverErrors.push(appError("vault.recovery_mismatch"));
    await model.usePin("246810", false);
    expect(model.step).toBe("phrase");
    expect(model.error).not.toBeNull();
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    await model.usePin("246810", false);
    expect(model.step).toBe("done");
    expect(enrolled).toEqual([]);
  });

  it("IOS014_aPhraseOfAnotherWalletIsAMismatch", async () => {
    const w = world([WALLET_A]);
    const model = await loaded(w);
    // One wallet with secrets: no choice and nothing else to lose.
    expect(model.step).toBe("phrase");
    await model.updatePhrase("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about");
    model.continuePhrase();
    await model.submitNewPassphrase("new", "new");
    expect(model.step).toBe("phrase");
    expect(model.error).toBe("This recovery phrase does not belong to the selected wallet.");
    expect(w.passphrase).toBe("right");
  });

  it("IOS014_thePhraseIsDroppedWhateverTheOutcome", async () => {
    const w = world([WALLET_A]);
    const model = await loaded(w);
    await model.updatePhrase("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about");
    model.continuePhrase();
    await model.submitNewPassphrase("new", "new");
    expect(model.entry.phrase).toBeNull();
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    await model.submitNewPassphrase("new", "new");
    expect(model.step).toBe("done");
    expect(model.entry.phrase).toBeNull();
    expect(model.walletsWithoutSecrets).toEqual([]);
  });

  it("IOS014_theBip39PassphraseIsPassedOn", async () => {
    const w = world([WALLET_A]);
    const model = await loaded(w);
    await model.updatePhrase(PHRASE);
    model.setBip39Passphrase("25th word");
    model.continuePhrase();
    await model.submitNewPassphrase("new", "new");
    expect(w.recoveries[0].bip39Passphrase).toBe("25th word");
  });

  it("IOS014_nothingToRecoverWithoutSecrets", async () => {
    const model = await loaded(world([]));
    expect(model.step).toBe("unavailable");
  });

  it("aWalletWithoutASummaryIsNamedByItsId", async () => {
    const w = world();
    w.wallets = [summary(WALLET_A, "Main")];
    const model = await loaded(w);
    expect(model.wallets.map((x) => x.name)).toEqual(["Main", `Wallet ${WALLET_B.slice(0, 8)}`]);
  });
  it("continueWaitsForTheNewestCheck", async () => {
    // Review r2 #5: Continue on the last answer while a newer edit was still being checked.
    const w = world([WALLET_A]);
    const model = await loaded(w);
    await model.updatePhrase(PHRASE);
    expect(model.entry.valid).toBe(true);
    let open!: () => void;
    const typo = `${PHRASE} zzzz`;
    w.held.set(typo, new Promise((r) => (open = r)));
    const check = model.updatePhrase(typo);
    expect(model.entry.valid).toBe(false);
    model.continuePhrase();
    expect(model.step).toBe("phrase");
    open();
    await check;
    expect(model.entry.valid).toBe(false);
    expect(model.entry.problem).not.toBeNull();
  });

  it("back from the new passphrase keeps the phrase as typed; back from the phrase drops it", async () => {
    const model = await loaded(world([WALLET_A]));
    await model.updatePhrase(PHRASE);
    model.continuePhrase();
    expect(model.step).toBe("newPassphrase");
    model.back();
    expect(model.step).toBe("phrase");
    expect(model.entry.phrase).toBe(PHRASE);
    expect(model.entry.valid).toBe(true);
    model.continuePhrase();
    expect(model.step).toBe("newPassphrase");
    model.back();
    model.back();
    expect(model.entry.phrase).toBeNull();
  });

  it("backAfterALoadFailureLoadsAgain", async () => {
    // Review r1 #9: Back used to leave the sheet on "Loading…".
    const w = world();
    const listWallets = w.listWallets;
    w.listWallets = async () => {
      throw appError("storage");
    };
    const model = await loaded(w);
    expect(model.step).toBe("failed");
    w.listWallets = listWallets;
    model.back();
    await new Promise((r) => setTimeout(r, 0));
    expect(model.step).toBe("wallet");
  });
});
