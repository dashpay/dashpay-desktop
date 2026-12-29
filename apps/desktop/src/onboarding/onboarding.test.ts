// Create and restore (QT-102…105, QT-111, IOS-002…007, IOS-010, review H-5): the Swift
// `OnboardingViewModelTests`, ported by parity ID, in U-02's order (D2: create asks for the vault
// passphrase first and adds the wallet at the last correct chip).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import { guardWhileLocked, resetWalletGate } from "../api/lockGate";
import { effectiveDashPayStatus, isCreatedWallet, noteCreatedWallet } from "../app/createdWallet";
import { failureText } from "./model";
import { birthHeightFor, checkpointTime } from "./birthHeight";
import { OnboardingModel, OnboardingText } from "./onboarding";
import { passphraseStrength, PassphraseText } from "./passphrase";
import { PhraseText } from "./phraseEntry";
import { appError, FakeWorld, NEXT_WALLET, PHRASE, PHRASE_24, seeded, status, WALLET_A } from "./testWorld";

const WORDS = PHRASE.split(" ");
const WORDS_24 = PHRASE_24.split(" ");

function make(world: FakeWorld, network: "mainnet" | "testnet" | "regtest" = "testnet") {
  return new OnboardingModel(world, network, { random: seeded(42n), now: () => new Date(world.clock) });
}

/** A world whose vault exists and is unlocked (a second wallet). */
function unlockedWorld(): FakeWorld {
  const world = new FakeWorld();
  world.status = status({ walletsWithSecrets: [WALLET_A] });
  return world;
}

/** Picks the right chips for the whole challenge. */
async function solve(model: OnboardingModel, words: readonly string[] = WORDS) {
  for (const position of model.verifyChallenge.slice(model.verifiedCount)) {
    const chip = model.verifyChips.find((c) => c.word === words[position] && !c.used)!;
    await model.select(chip.id);
  }
}

describe("hardware onboarding", () => {
  it("does not import a wallet when the device rejects the address", async () => {
    const device = {
      trezorAccount: vi.fn().mockRejectedValue({ code: "hardware", message: "", data: { kind: "hardware", reason: "mismatch" } }),
      importTrezorAccount: vi.fn(),
    };
    const model = new OnboardingModel(unlockedWorld(), "testnet", { device });
    model.startHardware();
    await model.connectHardware();
    expect(model.account).toBeNull();
    expect(model.failure).toContain("does not match");
    expect(device.importTrezorAccount).not.toHaveBeenCalled();
  });

  it("says what to do about a Trezor account DashPay already has", async () => {
    const device = {
      trezorAccount: vi.fn(async () => ({ xpub: "tpub", firstAddress: "address" })),
      importTrezorAccount: vi.fn().mockRejectedValue(appError("wallet_already_exists")),
    };
    const model = new OnboardingModel(unlockedWorld(), "testnet", { device });
    model.startHardware();
    await model.connectHardware();
    expect(model.step).toBe("failed");
    expect(model.failure).toBe("This account is already in DashPay. If it's a watch-only wallet, remove it in Settings, then add it from your Trezor.");
  });

  it("imports the public account once the device confirms the address", async () => {
    const world = unlockedWorld();
    const device = {
      trezorAccount: vi.fn(async () => ({ xpub: "tpub", firstAddress: "address" })),
      importTrezorAccount: vi.fn(async () => NEXT_WALLET),
    };
    const model = new OnboardingModel(world, "testnet", { device });
    model.startHardware();
    await model.connectHardware();
    expect(device.trezorAccount).toHaveBeenCalledWith("m/44'/1'/0'");
    expect(device.importTrezorAccount).toHaveBeenCalledWith("tpub");
    expect(model.walletId).toBe(NEXT_WALLET);
    expect(model.step).toBe("done");
    expect(model.account).toBeNull();
    expect(new OnboardingModel(world, "regtest", { device }).device).toBeUndefined();
  });

  it("asks the device for the account or path chosen, and for nothing while that is none", async () => {
    const device = {
      trezorAccount: vi.fn().mockRejectedValue({ code: "hardware", message: "", data: { kind: "hardware", reason: "forbiddenPath" } }),
      importTrezorAccount: vi.fn(),
    };
    const model = new OnboardingModel(unlockedWorld(), "mainnet", { device });
    model.startHardware();
    model.setTrezorAccount({ trezorAccountText: "0" });
    await model.connectHardware();
    expect(model.trezorProblem).toBe("Enter an account number from 1 to 101.");
    model.setTrezorAccount({ trezorBy: "path" });
    expect(model.trezorProblem).toBeNull();
    await model.connectHardware();
    expect(model.trezorProblem).toContain("such as m/44'/5'/0'");
    expect(device.trezorAccount).not.toHaveBeenCalled();

    model.setTrezorAccount({ trezorPathText: "0h" });
    await model.connectHardware();
    expect(device.trezorAccount).toHaveBeenLastCalledWith("m/0'");
    expect(model.failure).toContain("strict safety checks");
    expect(model.trezorPathText).toBe("0h");
    model.setTrezorAccount({ trezorBy: "account", trezorAccountText: "3" });
    await model.connectHardware();
    expect(device.trezorAccount).toHaveBeenLastCalledWith("m/44'/5'/2'");
  });
});

describe("onboarding view model: create", () => {
  it("IOS002_createShowsAFreshPhraseAndStoresNothing", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    expect(model.step).toBe("showPhrase");
    expect(model.flow).toBe("create");
    expect(model.phraseWords).toEqual(WORDS);
    expect(world.generateCalls).toEqual([12]);
    expect(world.creates).toEqual([]);
    expect(world.imports).toEqual([]);
  });

  it("IOS002_firstWalletAsksForThePassphraseBeforeThePhrase", async () => {
    const world = new FakeWorld();
    const model = make(world);
    await model.startCreate();
    expect(model.step).toBe("choosePassphrase");
    expect(world.generateCalls).toEqual([]);
    expect(await model.submitPassphrase("vault pass", "vault pass")).toBe(true);
    expect(model.step).toBe("showPhrase");
    // The vault is created only with the wallet, after the verify step (D2).
    expect(world.creates).toEqual([]);
  });

  it("IOS002_offers12And24Words", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.setWordCount(15);
    expect(model.wordCount).toBe(12);
    await model.setWordCount(24);
    await model.startCreate();
    expect(world.generateCalls).toEqual([24]);
    expect(model.phraseWords).toEqual(WORDS_24);
  });

  it("regenerates the phrase when wordCount changes on showPhrase and drops the previous check", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    expect(model.step).toBe("showPhrase");
    expect(model.phraseWords).toEqual(WORDS);
    const initialGen = model.phraseGeneration;
    const initialTickets = [...world.phraseTickets.keys()];
    expect(initialTickets).toHaveLength(1);

    // Same size is a no-op.
    await model.setWordCount(12);
    expect(world.generateCalls).toEqual([12]);
    expect(model.phraseGeneration).toBe(initialGen);

    // Switching to 24 words regenerates, drops the old check ticket, and keeps the BIP39 passphrase.
    model.setBip39Passphrase("25th word");
    await model.setWordCount(24);
    expect(model.step).toBe("showPhrase");
    expect(model.wordCount).toBe(24);
    expect(model.phraseWords).toEqual(WORDS_24);
    expect(model.phraseGeneration).toBe(initialGen + 1);
    expect(world.generateCalls).toEqual([12, 24]);
    expect(world.phraseTickets.has(initialTickets[0])).toBe(false);
    expect(world.phraseTickets.size).toBe(1);
    expect(model.bip39Passphrase).toBe("25th word");

    // Switching back to 12 words regenerates again.
    await model.setWordCount(12);
    expect(model.wordCount).toBe(12);
    expect(model.phraseWords).toEqual(WORDS);
    expect(model.phraseGeneration).toBe(initialGen + 2);
    expect(world.generateCalls).toEqual([12, 24, 12]);

    // Switching to 24 words and completing verifies and imports the 24-word phrase.
    await model.setWordCount(24);
    model.confirmWrittenDown();
    await solve(model, WORDS_24);
    expect(model.step).toBe("done");
    expect(world.imports).toEqual([
      { mnemonic: PHRASE_24, bip39Passphrase: "25th word", options: { name: null, birthHeight: null, coreCompat: false, lookahead: null } },
    ]);
    // Completing resets wordCount to the 12-word default for the next wallet.
    expect(model.wordCount).toBe(12);
  });

  it("keeps the existing phrase and vault choice when regeneration fails on showPhrase", async () => {
    const world = new FakeWorld();
    const model = make(world);
    await model.startCreate();
    await model.submitPassphrase("vault pass", "vault pass");
    expect(model.step).toBe("showPhrase");
    const gen = model.phraseGeneration;
    world.generateErrors = [appError("io")];
    await model.setWordCount(24);
    expect(model.step).toBe("showPhrase");
    expect(model.wordCount).toBe(12);
    expect(model.phraseWords).toEqual(WORDS);
    expect(model.phraseGeneration).toBe(gen);
    expect(model.wordCountError).toBeTruthy();
    expect(model.failure).toBeNull();
    expect(model.keepsVaultChoice).toBe(true);
    // Proceeding with the existing phrase clears the error and finishes normally.
    model.confirmWrittenDown();
    expect(model.wordCountError).toBeNull();
    await solve(model);
    expect(model.step).toBe("done");
    expect(world.imports[0].mnemonic).toBe(PHRASE);
  });

  it("clears a failed import's error on Back to showPhrase and ignores off-step setWordCount", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    model.confirmWrittenDown();
    // Changing wordCount off showPhrase during an active create flow does nothing.
    await model.setWordCount(24);
    expect(model.wordCount).toBe(12);
    expect(world.generateCalls).toEqual([12]);
    world.importErrors = [appError("io")];
    await solve(model);
    expect(model.step).toBe("failed");
    expect(model.failure).toBeTruthy();
    model.back();
    expect(model.step).toBe("showPhrase");
    expect(model.failure).toBeNull();
    expect(model.wordCountError).toBeNull();
  });

  it("stays on showPhrase when regenerating on a phone, and cancel resets wordCount to 12", async () => {
    const world = unlockedWorld();
    const model = make(world);
    model.phone = true;
    await model.startCreate();
    expect(model.step).toBe("backupOffer");
    // Changing wordCount on backupOffer (mid-create) does nothing.
    await model.setWordCount(24);
    expect(model.wordCount).toBe(12);
    model.backUpNow();
    expect(model.step).toBe("showPhrase");
    await model.setWordCount(24);
    expect(model.step).toBe("showPhrase");
    expect(model.phraseWords).toEqual(WORDS_24);
    model.cancel();
    expect(model.wordCount).toBe(12);
  });

  it("IOS006_theWordsAreOnScreenOnlyOnThePhraseStep", async () => {
    // The window's content protection covers the whole flow (D15, e2e/onboarding.spec.ts); the
    // model keeps the word list only while the phrase step shows.
    const model = make(unlockedWorld());
    expect(model.phraseWords).toEqual([]);
    await model.startCreate();
    expect(model.phraseWords).toEqual(WORDS);
    model.confirmWrittenDown();
    expect(model.phraseWords).toEqual([]);
    await solve(model);
    expect(model.step).toBe("done");
    expect(model.phraseWords).toEqual([]);
    expect(model.verifiedWords).toEqual([]);
    expect(model.verifyChips).toEqual([]);
  });

  it("IOS004_verifyChallengeNeedsTheRightWordsInOrder", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    model.confirmWrittenDown();
    expect(model.step).toBe("verifyPhrase");
    expect(model.verifyChallenge).toHaveLength(4);
    expect(model.verifyChallenge).toEqual(model.verifyChallenge.toSorted((a, b) => a - b));
    expect(model.verifyChips).toHaveLength(6);
    // The chips are the four asked words and two other words of the phrase.
    expect(new Set(model.verifyChips.map((c) => c.word)).size).toBe(6);
    for (const p of model.verifyChallenge) expect(model.verifyChips.map((c) => c.word)).toContain(WORDS[p]);
    for (const c of model.verifyChips) expect(WORDS).toContain(c.word);
    // A word that is not the next one is a mistake and does not advance.
    const wrong = model.verifyChips.find((c) => c.word !== WORDS[model.verifyChallenge[0]])!;
    await model.select(wrong.id);
    expect(model.verifyMistake).toBe(true);
    expect(model.verifiedCount).toBe(0);
    const first = model.verifyChips.find((c) => c.word === WORDS[model.verifyChallenge[0]])!;
    await model.select(first.id);
    expect(model.verifiedWords).toEqual([first.word]);
    expect(model.verifyMistake).toBe(false);
    await solve(model);
    expect(model.isVerified).toBe(false); // cleared with the phrase once the wallet is added
    expect(model.step).toBe("done");
    expect(world.imports).toHaveLength(1);
  });

  it("IOS004_verifyWordChecksPositions", async () => {
    const model = make(unlockedWorld());
    await model.startCreate();
    expect(model.verify("abandon", 0)).toBe(true);
    expect(model.verify("ability", 0)).toBe(false);
    expect(model.verify("abandon", 99)).toBe(false);
  });

  it("IOS004_thePhraseIsDroppedOnceTheWalletIsAdded", async () => {
    const model = make(unlockedWorld());
    await model.startCreate();
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(model.walletId).toBe(NEXT_WALLET);
    expect(model.verify("abandon", 0)).toBe(false);
    expect(model.phraseWords).toEqual([]);
    expect(model.verifyChips).toEqual([]);
    expect(model.verifyChallenge).toEqual([]);
  });

  it("QT111_passphraseRules", async () => {
    const model = make(new FakeWorld());
    await model.startCreate();
    expect(await model.submitPassphrase("", "")).toBe(false);
    expect(model.passphraseError).toBe(PassphraseText.empty);
    expect(await model.submitPassphrase("one", "two")).toBe(false);
    expect(model.passphraseError).toBe(PassphraseText.mismatch);
    const long = "x".repeat(1025);
    expect(await model.submitPassphrase(long, long)).toBe(false);
    expect(model.passphraseError).toBe(PassphraseText.tooLong);
    model.passphraseEdited();
    expect(model.passphraseError).toBeNull();
    expect(["good", "strong"]).toContain(passphraseStrength("Tr0ub4dor&3xyz"));
    const max = "x".repeat(1024);
    expect(await model.submitPassphrase(max, max)).toBe(true);
    expect(model.passphraseError).toBeNull();
  });

  it("IOS010_createEncryptsTheNewVaultAndImportsAsANewWallet", async () => {
    const world = new FakeWorld();
    const model = make(world);
    await model.startCreate();
    await model.submitPassphrase("vault pass", "vault pass");
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(model.walletId).toBe(NEXT_WALLET);
    expect(world.creates).toEqual(["vault pass"]);
    expect(world.imports).toEqual([
      // H-5: a new wallet lets the engine start at its tip.
      { mnemonic: PHRASE, bip39Passphrase: null, options: { name: null, birthHeight: null, coreCompat: false, lookahead: null } },
    ]);
    // A wallet made here holds nothing in Shielded or Platform: Home counts them as zero at once.
    expect(world.homePools).toEqual([{ walletId: NEXT_WALLET, pools: { shielded: 0, platform: 0 } }]);
  });

  it("createAddsTheOptionalBIP39PassphraseThroughRestoresImport", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    model.setBip39Passphrase("25th word");
    model.confirmWrittenDown();
    model.back();
    expect(model.step).toBe("showPhrase");
    expect(model.bip39Passphrase).toBe("25th word");
    model.confirmWrittenDown();
    await solve(model);
    expect(world.imports).toEqual([
      { mnemonic: PHRASE, bip39Passphrase: "25th word", options: { name: null, birthHeight: null, coreCompat: false, lookahead: null } },
    ]);
    expect(model.bip39Passphrase).toBe("");
    expect(model.step).toBe("done");
    expect(model.withBip39Passphrase).toBe(true);
    await model.startCreate();
    expect(model.withBip39Passphrase).toBe(false);
  });

  it("createKeepsTheBIP39PassphraseThroughARefusedVaultPassphrase", async () => {
    const world = new FakeWorld();
    world.createErrors = [appError("vault.os_store_unavailable")];
    const model = make(world);
    await model.startCreate();
    await model.skipEncryption();
    model.setBip39Passphrase("25th word");
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("choosePassphrase");
    expect(await model.submitPassphrase("Fixture pass 42!", "Fixture pass 42!")).toBe(true);
    expect(world.imports.map((i) => [i.mnemonic, i.bip39Passphrase])).toEqual([[PHRASE, "25th word"]]);
  });

  it("cancellingCreateDropsTheBIP39Passphrase", async () => {
    const model = make(unlockedWorld());
    await model.startCreate();
    model.setBip39Passphrase("25th word");
    model.cancel();
    expect(model.bip39Passphrase).toBe("");
    await model.startRestore();
    expect(model.bip39Passphrase).toBe("");
  });

  it("createWithARemovedBIP39PassphraseImportsWithout", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    model.setBip39Passphrase("25th word");
    model.setBip39Passphrase("");
    model.confirmWrittenDown();
    await solve(model);
    expect(world.imports.map((i) => i.bip39Passphrase)).toEqual([null]);
    expect(model.withBip39Passphrase).toBe(false);
  });

  it("IOS010_skippingEncryptionCreatesAnUnencryptedVault", async () => {
    const world = new FakeWorld();
    const model = make(world);
    await model.startCreate();
    await model.skipEncryption();
    model.confirmWrittenDown();
    await solve(model);
    expect(world.creates).toEqual([null]);
    expect(model.step).toBe("done");
  });

  it("secondWalletSkipsVaultCreation", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startCreate();
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(world.creates).toEqual([]);
  });

  it("abandoningCreateStoresNothing", async () => {
    const world = new FakeWorld();
    const model = make(world);
    await model.startCreate();
    await model.submitPassphrase("vault pass", "vault pass");
    model.confirmWrittenDown();
    model.back();
    expect(model.step).toBe("showPhrase");
    model.back();
    expect(model.step).toBe("welcome");
    expect(model.flow).toBeNull();
    expect(model.verify("abandon", 0)).toBe(false);
    expect(world.creates).toEqual([]);
    expect(world.imports).toEqual([]);
  });

  it("D16_failuresShowCopyByCodeNeverTheEngineMessage", async () => {
    const world = unlockedWorld();
    world.importErrors = [appError("invalid_mnemonic", null, "unknown word: abandon")];
    const model = make(world);
    await model.startCreate();
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("failed");
    expect(model.failure).toBe(PhraseText.invalid);
    world.importErrors = [appError("storage", null, "disk said abandon")];
    model.back();
    model.confirmWrittenDown();
    await solve(model);
    expect(model.failure).toBe(
      "DashPay Desktop could not read or write its data folder. Check that the disk has free space, then try again or restart DashPay Desktop.",
    );
  });

  it("aSecondClickWhileACallRunsIsIgnored", async () => {
    // Review r1 #3: a double click must not generate twice (the phrase on screen would change).
    const world = unlockedWorld();
    let open!: () => void;
    world.generateGate = new Promise((r) => (open = r));
    const model = make(world);
    const first = model.startCreate();
    await Promise.resolve();
    expect(model.busy).toBe(true);
    await model.startCreate();
    await model.startRestore();
    open();
    await first;
    expect(world.generateCalls).toEqual([12]);
    expect(model.step).toBe("showPhrase");
    expect(model.flow).toBe("create");
    expect(model.busy).toBe(false);
  });

  it("aPhraseThatArrivesAfterTheScreenClosedIsDropped", async () => {
    const world = unlockedWorld();
    let open!: () => void;
    world.generateGate = new Promise((r) => (open = r));
    const model = make(world);
    const start = model.startCreate();
    await Promise.resolve();
    model.dispose();
    open();
    await start;
    expect(model.phraseWords).toEqual([]);
    expect(model.step).not.toBe("showPhrase");
  });

  it("backWhileAPhraseIsGeneratedIsIgnored", async () => {
    // Review r2 #1: Back used to drop the chosen passphrase while the phrase arrived anyway, and
    // the wallet was then added to a vault without one.
    const world = new FakeWorld();
    let open!: () => void;
    world.generateGate = new Promise((r) => (open = r));
    const model = make(world);
    await model.startCreate();
    const submit = model.submitPassphrase("Correct horse 9!", "Correct horse 9!");
    model.back();
    expect(model.step).toBe("choosePassphrase");
    open();
    await submit;
    expect(model.step).toBe("showPhrase");
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("done");
    expect(world.creates).toEqual(["Correct horse 9!"]);
  });

  it("aFailedPhraseDropsTheChosenVaultPassphrase", async () => {
    // Review r1-Sol minor 2: Failed kept the passphrase although nothing would use it.
    const world = new FakeWorld();
    world.generateErrors = [appError("storage")];
    const model = make(world);
    await model.startCreate();
    expect(await model.submitPassphrase("Correct horse 9!", "Correct horse 9!")).toBe(true);
    expect(model.step).toBe("failed");
    expect(model.keepsVaultChoice).toBe(false);
    model.back();
    expect(model.step).toBe("welcome");
    world.generateErrors = [appError("storage")];
    await model.startCreate();
    await model.skipEncryption();
    expect(model.step).toBe("failed");
    expect(model.keepsVaultChoice).toBe(false);
    expect(world.creates).toEqual([]);
  });

  it("aVaultStateThatArrivesAfterTheScreenClosedIsDropped", async () => {
    // Review r1-Sol minor 3.
    const world = new FakeWorld();
    let open!: () => void;
    world.statusGate = new Promise((r) => (open = r));
    const model = make(world);
    const start = model.startCreate();
    await Promise.resolve();
    model.dispose();
    open();
    await start;
    expect(model.vaultState).toBeNull();
    expect(model.step).toBe("welcome");
  });

  it("anImportThatSettlesAfterTheScreenClosedIsDropped", async () => {
    // Review r1-Sol minor 3: neither the wallet nor a failure lands on a closed screen.
    for (const error of [null, appError("storage"), appError("vault.locked")]) {
      const world = unlockedWorld();
      if (error) world.importErrors = [error];
      let open!: () => void;
      world.importGate = new Promise((r) => (open = r));
      const model = make(world);
      await model.startCreate();
      model.confirmWrittenDown();
      const finish = solve(model);
      await vi.waitFor(() => expect(world.imports).toHaveLength(1));
      model.dispose();
      open();
      await finish;
      expect(model.walletId).toBeNull();
      expect(model.failure).toBeNull();
      expect(model.step).toBe("working");
      expect(world.unlockCalls).toEqual([]);
    }
  });

  it("aModelMountedAgainStillWorks", async () => {
    // Review r2 #2: StrictMode disposes and mounts the same model; a flag left it dropping
    // every phrase.
    const model = make(unlockedWorld());
    model.dispose();
    await model.startCreate();
    expect(model.step).toBe("showPhrase");
    expect(model.phraseWords).toEqual(WORDS);
  });

  it("aRefusedVaultPassphraseCanBeReplacedWithoutANewPhrase", async () => {
    // Review r1 #6: the vault refuses the passphrase at the last chip; another one is chosen and
    // the verified phrase is added, with no second phrase and no passphrase kept meanwhile.
    const world = new FakeWorld();
    world.createErrors = [appError("vault.os_store_unavailable")];
    const model = make(world);
    await model.startCreate();
    await model.skipEncryption();
    model.confirmWrittenDown();
    await solve(model);
    expect(model.step).toBe("choosePassphrase");
    expect(model.passphraseError).toContain("no secret store");
    expect(await model.submitPassphrase("Fixture pass 42!", "Fixture pass 42!")).toBe(true);
    expect(world.generateCalls).toEqual([12]);
    expect(world.creates).toEqual([null, "Fixture pass 42!"]);
    expect(world.imports.map((i) => i.mnemonic)).toEqual([PHRASE]);
    expect(model.step).toBe("done");
  });

  it("everyWrongChipIsAnnounced", async () => {
    const model = make(unlockedWorld());
    await model.startCreate();
    model.confirmWrittenDown();
    const wrong = model.verifyChips.find((c) => c.word !== WORDS[model.verifyChallenge[0]])!;
    await model.select(wrong.id);
    await model.select(wrong.id);
    expect(model.verifyMistakes).toBe(2);
  });
});

describe("onboarding view model: unlock before adding", () => {
  it("IOS013_lockedVaultIsUnlockedBeforeAddingAWallet", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "locked", walletsWithSecrets: [WALLET_A] });
    const model = make(world);
    await model.startRestore();
    expect(model.step).toBe("unlockVault");
    await model.unlockVault("wrong");
    expect(model.step).toBe("unlockVault");
    // The lock screen's policy and copy (D12): the count of attempts left.
    expect(model.lock.message).toBe("Wrong passphrase. 7 attempts remaining");
    await model.unlockVault("right");
    expect(world.unlockCalls).toEqual([
      { passphrase: "wrong", mixingOnly: false },
      { passphrase: "right", mixingOnly: false },
    ]);
    expect(model.step).toBe("restorePhrase");
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("done");
  });

  it("aMixingOnlyVaultIsUnlockedFullyBeforeCreating", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "unlockedMixingOnly", walletsWithSecrets: [WALLET_A] });
    const model = make(world);
    await model.startCreate();
    expect(model.step).toBe("unlockVault");
    await model.unlockVault("right");
    expect(world.unlockCalls.at(-1)?.mixingOnly).toBe(false);
    expect(model.step).toBe("showPhrase");
  });

  it("importRefusedAsLockedAsksForTheVaultPassphrase", async () => {
    const world = unlockedWorld();
    world.importErrors = [appError("vault.locked")];
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("unlockVault");
    await model.unlockVault("right");
    expect(model.step).toBe("done");
    expect(world.imports).toHaveLength(2);
  });

  it("failureAfterUnlockReturnsToTheStepBeforeIt", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "locked", walletsWithSecrets: [WALLET_A] });
    world.importErrors = [appError("wallet_already_exists")];
    const model = make(world);
    await model.startRestore();
    await model.unlockVault("right");
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("failed");
    expect(model.failure).toBe("This wallet has already been added.");
    model.back();
    expect(model.step).toBe("restorePhrase");
  });

  it("emptyUnlockPassphraseIsNotSent", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "locked" });
    const model = make(world);
    await model.startCreate();
    await model.unlockVault("");
    expect(world.unlockCalls).toEqual([]);
    expect(model.lock.message).toBe("Enter your wallet passphrase.");
  });
  it("backWhileUnlockingIsIgnored", async () => {
    // Review r2 #4: Back during the unlock left the restore going on with no flow.
    const world = unlockedWorld();
    world.status = status({ state: "locked", walletsWithSecrets: [WALLET_A] });
    const model = make(world);
    await model.startRestore();
    expect(model.step).toBe("unlockVault");
    const unlock = model.unlockVault("right");
    model.back();
    await unlock;
    expect(model.step).toBe("restorePhrase");
    expect(model.flow).toBe("restore");
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("done");
    expect(world.imports).toHaveLength(1);
  });
});

describe("onboarding view model: restore", () => {
  it("QT104_restoreDefaultsScanFromGenesisWithoutLookahead", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startRestore();
    expect(model.step).toBe("restorePhrase");
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(world.imports).toEqual([
      { mnemonic: PHRASE, bip39Passphrase: null, options: { name: null, birthHeight: 0, coreCompat: false, lookahead: null } },
    ]);
  });

  it("IOS007_liveValidationAndSuggestions", async () => {
    const model = make(unlockedWorld());
    await model.startRestore();
    await model.updateRestoreText("aban");
    expect(model.entry.suggestions).toEqual(["abandon"]);
    await model.updateRestoreText("abandon ");
    expect(model.entry.suggestions).toEqual([]);
    expect(model.entry.problem).toBe(PhraseText.wordCount);
    expect(model.entry.valid).toBe(false);
    await model.updateRestoreText(`  ABANDON   ${WORDS.slice(1).join(" ")} `);
    expect(model.entry.check?.wordCount).toBe(12);
    expect(model.entry.problem).toBeNull();
    expect(model.entry.valid).toBe(true);
    expect(model.canContinueRestore).toBe(true);
  });

  it("IOS007_unknownWordsAndBadChecksumAreReported", async () => {
    const world = unlockedWorld();
    const unknown = "abandon xyzzy able about above absent absorb abstract absurd abuse access accident";
    const badSum = Array(12).fill("abandon").join(" ");
    world.checks.set(unknown, { wordCount: 12, unknownWordIndices: [1], language: null, checksum: "invalid" });
    world.checks.set(badSum, { wordCount: 12, unknownWordIndices: [], language: "english", checksum: "invalid" });
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(unknown);
    expect(model.entry.problem).toBe("“xyzzy” isn't in the word list.");
    // While the last word is typed, only an earlier unknown word is worth saying.
    expect(model.entry.shownProblem(true)).toBe("“xyzzy” isn't in the word list.");
    const two = "abandon xyzzy able about above absent absorb abstract absurd abuse access plugh";
    world.checks.set(two, { wordCount: 12, unknownWordIndices: [1, 11], language: null, checksum: "invalid" });
    await model.updateRestoreText(two);
    expect(model.entry.problem).toBe("2 words aren't in the word list.");
    expect(model.entry.shownProblem(true)).toBe("“xyzzy” isn't in the word list.");
    await model.updateRestoreText(badSum);
    expect(model.entry.problem).toBe(PhraseText.invalid);
    expect(model.entry.shownProblem(true)).toBeNull();
    expect(model.entry.shownProblem(false)).toBe(PhraseText.invalid);
    world.checks.set("abandon abil", { wordCount: 2, unknownWordIndices: [1], language: null, checksum: "invalid" });
    await model.updateRestoreText("abandon abil");
    expect(model.entry.shownProblem(true)).toBeNull();
    expect(model.entry.valid).toBe(false);
  });

  it("IOS007_aLateCheckDoesNotOverwriteANewerOne", async () => {
    const world = unlockedWorld();
    let release!: () => void;
    world.held.set("abandon", new Promise<void>((r) => (release = r)));
    const model = make(world);
    await model.startRestore();
    const slow = model.updateRestoreText("abandon");
    await model.updateRestoreText(PHRASE);
    expect(model.entry.valid).toBe(true);
    release();
    await slow;
    expect(model.entry.check?.wordCount).toBe(12);
    expect(model.entry.valid).toBe(true);
  });

  it("QT104_coreOnlyChecksumForcesCoreCompatibility", async () => {
    const world = unlockedWorld();
    world.checks.set(PHRASE, { wordCount: 12, unknownWordIndices: [], language: "english", checksum: "coreOnly" });
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    expect(model.entry.coreOnly).toBe(true);
    expect(model.options.coreCompat).toBe(true);
    expect(model.entry.valid).toBe(true);
    model.setCoreCompatible(false);
    expect(model.options.coreCompat).toBe(true);
  });

  it("a phrase that passes only Dash Core's checksum waits for the user to say it came from Dash Core", async () => {
    const world = unlockedWorld();
    world.checks.set(PHRASE, { wordCount: 12, unknownWordIndices: [], language: "english", checksum: "coreOnly" });
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    expect(model.canContinueRestore).toBe(false);
    await model.finishRestore();
    expect(model.step).toBe("restorePhrase");
    model.setCoreConfirmed(true);
    expect(model.canContinueRestore).toBe(true);
    await model.updateRestoreText(`${PHRASE} `);
    expect(model.coreConfirmed).toBe(false);
    expect(model.canContinueRestore).toBe(false);
    model.setCoreConfirmed(true);
    await model.finishRestore();
    expect(world.imports.map((i) => i.options.coreCompat)).toEqual([true]);
  });

  it("correcting a Dash Core-only phrase drops the forced Dash Core compatibility, but keeps the user's own choice", async () => {
    const world = unlockedWorld();
    world.checks.set("core only words", { wordCount: 12, unknownWordIndices: [], language: "english", checksum: "coreOnly" });
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText("core only words");
    expect(model.options.coreCompat).toBe(true);
    await model.updateRestoreText(PHRASE);
    expect(model.entry.coreOnly).toBe(false);
    expect(model.options.coreCompat).toBe(false);
    expect(model.canContinueRestore).toBe(true);
    model.setCoreCompatible(true);
    await model.updateRestoreText("core only words");
    await model.updateRestoreText(PHRASE);
    expect(model.options.coreCompat).toBe(true);
  });

  it("QT104_restoreWithBIP39PassphraseCoreCompatAndBirthHeight", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "unencrypted", encrypted: false });
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    model.setBip39Passphrase("25th word");
    model.setCoreCompatible(true);
    model.setBirthHeight(1_000_000);
    await model.finishRestore();
    expect(world.imports).toEqual([
      { mnemonic: PHRASE, bip39Passphrase: "25th word", options: { name: null, birthHeight: 1_000_000, coreCompat: true, lookahead: null } },
    ]);
    expect(model.step).toBe("done");
  });

  it("IOS010_restoreAsksForThePassphraseLastWhenThereIsNoVault", async () => {
    const world = new FakeWorld();
    const model = make(world);
    await model.startRestore();
    expect(model.step).toBe("restorePhrase");
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("choosePassphrase");
    model.back();
    expect(model.step).toBe("restorePhrase");
    await model.finishRestore();
    await model.submitPassphrase("vault pass", "vault pass");
    expect(world.creates).toEqual(["vault pass"]);
    expect(world.imports[0].mnemonic).toBe(PHRASE);
    expect(model.step).toBe("done");
    // A restored wallet may hold Shielded or Platform money: Home reads them, nothing is kept for it.
    expect(world.homePools).toEqual([]);
  });

  it("QT105_birthDateBecomesAConservativeHeight", async () => {
    const world = unlockedWorld();
    const model = make(world, "mainnet");
    await model.startRestore();
    model.setBirthDate(new Date(world.clock + 86_400_000));
    expect(model.birthDateError).toBe(OnboardingText.birthDateInFuture);
    const genesis = new Date(checkpointTime(0, "mainnet")! * 1000);
    model.setBirthDate(new Date(genesis.getFullYear(), genesis.getMonth(), genesis.getDate() - 1));
    expect(model.birthDateError).toBe(OnboardingText.birthDateBeforeGenesis);
    expect(model.options.birthHeight).toBe(0);
    model.setBirthDate(new Date(genesis.getFullYear(), genesis.getMonth(), genesis.getDate()));
    expect(model.birthDateError).toBeNull();
    const date = new Date(1_700_000_000_000 - 86_400_000);
    model.setBirthDate(date);
    expect(model.birthDateError).toBeNull();
    expect(model.options.birthHeight).toBe(birthHeightFor(date, "mainnet"));
    model.setBirthDate(null);
    expect(model.options.birthHeight).toBe(0);
    model.setBirthHeight(null);
    expect(model.options.birthHeight).toBe(0);
    // Never NaN (it would reach the engine as `null`: the tip, a scan that misses everything).
    for (const bad of [Number.NaN, -5, 1.5, Infinity]) {
      model.setBirthHeight(bad);
      expect(model.options.birthHeight).toBe(0);
    }
    model.setBirthHeight(1_234);
    model.setBirthDate(new Date(Number.NaN));
    expect(model.options.birthHeight).toBe(0);
  });

  it("theScanStartSurvivesGoingBackAndForth", async () => {
    const model = make(new FakeWorld());
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    model.setScanStart("height");
    model.setScanHeight("1234");
    model.setBip39Passphrase("25th word");
    await model.finishRestore();
    expect(model.step).toBe("choosePassphrase");
    model.back();
    expect(model.step).toBe("restorePhrase");
    expect(model.scanStart).toBe("height");
    expect(model.scanHeight).toBe("1234");
    expect(model.options.birthHeight).toBe(1234);
    expect(model.bip39Passphrase).toBe("25th word");
    // Anything but a whole, non-negative number scans from genesis (D7, Sol r1 minor 1).
    for (const bad of ["abc", "1234.7", "-5", "Infinity", "1e400", " "]) {
      model.setScanHeight(bad);
      expect(model.options.birthHeight).toBe(0);
    }
    model.setScanStart("genesis");
    expect(model.options.birthHeight).toBe(0);
  });

  it("todayIsNotInTheFuture", async () => {
    // Review r1 #14: the date field's text is a local date; `valueAsDate` (UTC midnight) made
    // today "future" east of UTC early in the day.
    const world = unlockedWorld();
    const now = new Date(2026, 9, 14, 0, 30); // 00:30 local
    const model = new OnboardingModel(world, "mainnet", { random: seeded(42n), now: () => now });
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    model.setScanStart("date");
    model.setScanDate("2026-10-14");
    expect(model.birthDateError).toBeNull();
    model.setScanDate("2026-10-15");
    expect(model.birthDateError).not.toBeNull();
    model.setScanDate("");
    expect(model.birthDateError).toBe(OnboardingText.birthDateMissing);
    expect(model.options.birthHeight).toBe(0);
  });

  it("refusesAnEmptyOrImpossibleDateAndKeepsAValidOne", async () => {
    // #686: the date option with no date, or a day the month does not have, scanned from the
    // first block without saying so (2023-02-31 rolled over to 2023-03-03).
    const world = unlockedWorld();
    const now = new Date(2026, 9, 14, 12, 0);
    const model = new OnboardingModel(world, "mainnet", { random: seeded(42n), now: () => now });
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    model.setScanStart("date");
    expect(model.birthDateError).toBe(OnboardingText.birthDateMissing);
    await model.finishRestore();
    expect(model.step).toBe("restorePhrase");

    model.setScanDate("0018-03-03");
    expect(model.birthDateError).toBeNull();
    expect(model.birthDateValid).toBe(true);
    expect(model.canContinueRestore).toBe(true);
    expect(model.options.birthHeight).toBe(birthHeightFor(new Date(2018, 2, 3), "mainnet"));
    model.leftScanDate();
    expect(model.birthDateError).toBeNull();

    // Typing 2018 passes 0002 and 0201, refused without a word until the field is left (0020 reads as 2020).
    for (const typed of ["0002-03-03", "0201-03-03"]) {
      model.setScanDate(typed);
      expect(model.birthDateError).toBeNull();
      expect(model.canContinueRestore).toBe(false);
      model.leftScanDate();
      expect(model.birthDateError).toBe(OnboardingText.birthDateBeforeGenesis);
    }

    model.setScanDate("2013-01-01");
    expect(model.birthDateError).toBe(OnboardingText.birthDateBeforeGenesis);
    model.setScanDate("2099-01-01");
    expect(model.birthDateError).toBe(OnboardingText.birthDateInFuture);
    model.setScanDate("0099-01-01");
    expect(model.birthDateError).toBeNull();
    model.leftScanDate();
    expect(model.birthDateError).toBe(OnboardingText.birthDateInFuture);

    model.setScanDate("2023-02-31");
    expect(model.birthDateError).toBe(OnboardingText.birthDateMissing);
    expect(model.options.birthHeight).toBe(0);

    model.setScanDate("2023-02-28");
    expect(model.birthDateError).toBeNull();
    expect(model.options.birthHeight).toBe(birthHeightFor(new Date(2023, 1, 28), "mainnet"));

    model.setScanStart("genesis");
    expect(model.birthDateError).toBeNull();
    expect(model.options.birthHeight).toBe(0);
  });

  it("does not let a date blur restore a cleared or height-based scan", async () => {
    const model = make(unlockedWorld(), "mainnet");
    await model.startRestore();
    await model.updateRestoreText(PHRASE);

    model.setScanStart("date");
    model.setScanDate("2018-03-03");
    model.setScanStart("genesis");
    model.leftScanDate();
    expect(model.scanStart).toBe("genesis");
    expect(model.options.birthHeight).toBe(0);
    expect(model.birthDateError).toBeNull();

    model.setScanStart("date");
    model.setScanDate("");
    model.setScanStart("genesis");
    model.leftScanDate();
    expect(model.options.birthHeight).toBe(0);
    expect(model.birthDateError).toBeNull();

    model.setScanStart("height");
    model.setScanHeight("1234");
    model.leftScanDate();
    expect(model.options.birthHeight).toBe(1234);
    expect(model.birthDateError).toBeNull();
  });

  it("birthHeightEstimateIsBelowTheRealHeight", () => {
    // A real checkpoint mined at least a week before the date, never an extrapolation (review r1
    // #1). Mainnet 1,900,000 was mined at 1_688_744_911 (2023-07-07).
    const day = 24 * 3600 * 1000;
    expect(birthHeightFor(new Date(1_688_744_911_000 + 8 * day), "mainnet")).toBe(1_900_000);
    expect(birthHeightFor(new Date(1_688_744_911_000 + 1 * day), "mainnet")).toBe(1_850_000);
    expect(birthHeightFor(new Date(0), "mainnet")).toBe(0);
    // Testnet's block rate varied by years. Testnet 1,000,000 was mined at 1_712_086_681.
    expect(birthHeightFor(new Date(1_712_086_681_000 + 8 * day), "testnet")).toBe(1_000_000);
    expect(birthHeightFor(new Date(1_712_086_681_000 + 6 * day), "testnet")).toBe(950_000);
    // Testnet stood near 941,877 on 2024-01-01 and 1,506,112 on 2026-07-01 (its headers).
    expect(birthHeightFor(new Date("2024-01-01"), "testnet")).toBeLessThanOrEqual(941_877);
    expect(birthHeightFor(new Date("2026-07-01"), "testnet")).toBeLessThanOrEqual(1_506_112);
    // After the last checkpoint: that checkpoint, not a guess.
    expect(birthHeightFor(new Date("2030-01-01"), "testnet")).toBe(1_500_000);
    expect(birthHeightFor(new Date(), "regtest")).toBe(0);
    expect(birthHeightFor(new Date(), "devnet")).toBe(0);
  });

  it("importFailureCanBeRetriedFromTheSameStep", async () => {
    const world = new FakeWorld();
    world.status = status({ state: "unencrypted", encrypted: false });
    world.importErrors = [appError("wallet_already_exists")];
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("failed");
    model.back();
    expect(model.step).toBe("restorePhrase");
    await model.finishRestore();
    expect(model.step).toBe("done");
  });

  it("createAfterAbandonedRestoreUsesNewWalletOptions", async () => {
    const model = make(unlockedWorld());
    await model.startRestore();
    model.setBirthHeight(5);
    model.back();
    expect(model.step).toBe("welcome");
    await model.startCreate();
    expect(model.options.birthHeight).toBeNull();
  });

  it("passphraseStrengthScale", () => {
    expect(passphraseStrength("")).toBe("none");
    expect(passphraseStrength("short")).toBe("weak");
    expect(passphraseStrength("lowercase")).toBe("weak");
    expect(passphraseStrength("Lower1234")).toBe("fair");
    expect(passphraseStrength("Correct-Horse-Battery-9-Staple")).toBe("strong");
  });
});

describe("failureText: Close Wallet and the network close (DEC-1046)", () => {
  it("names an unresolved shielded payment, and gives the same retry advice for structured and legacy wallet-opening errors", () => {
    expect(failureText(appError("shielded_spend_unresolved"))).toBe("DashPay Desktop doesn't know yet whether a Shielded payment from this wallet went through, so closing the wallet now would lose track of it. This usually clears on its own once the payment is confirmed. You can still quit DashPay Desktop.");
    const opening = "A wallet is still opening. Try again once it opens.";
    expect(failureText({ code: "wallet", message: "busy", data: { kind: "networkCloseRefused", reason: "walletOpening" } })).toBe(opening);
    expect(failureText({ code: "wallet", message: "a wallet is still opening; close the network once it is open", data: null })).toBe(opening);
    expect(failureText({ code: "wallet", message: "still opening", data: { kind: "networkCloseRefused", reason: "transferPreparing" } })).toBe("Something went wrong (wallet).");
    // Any other `wallet` failure stays generic: the code is shared.
    expect(failureText({ code: "wallet", message: "disk full", data: null })).toBe("Something went wrong (wallet).");
  });

  it("says a storage failure is the data folder's, and how to get past it", () => {
    expect(failureText(appError("storage"))).toBe(
      "DashPay Desktop could not read or write its data folder. Check that the disk has free space, then try again or restart DashPay Desktop.",
    );
  });
});

describe("a restore's large download", () => {
  beforeEach(() => resetWalletGate(false));
  afterEach(() => resetWalletGate(false));
  const phone = (metered: boolean | null, network: "mainnet" | "regtest" = "mainnet") => {
    const world = unlockedWorld();
    const order: string[] = [];
    const wait = vi.fn(async (answer: string, _forImport: boolean) => (order.push(answer), 7));
    const ended = vi.fn(async (_answer: number, _failed: boolean) => null);
    const importing = world.importWallet.bind(world);
    world.importWallet = async (...args) => (order.push("import"), importing(...args));
    const api = guardWhileLocked(Object.assign(world, { answerWifi: wait, wifiImportEnded: ended }) as unknown as Backend) as unknown as typeof world;
    const model = new OnboardingModel(api, network, { random: seeded(42n), now: () => new Date("2026-12-21T00:00:00Z"), metered: async () => metered });
    model.phone = true;
    return { world, wait, ended, order, model };
  };
  const typed = async (model: OnboardingModel) => {
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
  };

  it("is asked about once, before anything is imported, and closing it answers nothing", async () => {
    const { world, wait, ended, order, model } = phone(true);
    await typed(model);
    await model.finishRestore();
    expect(model.download).toBeGreaterThan(1.4e9);
    expect([model.step, world.imports.length]).toEqual(["restorePhrase", 0]);
    model.dismissDownload();
    await model.finishRestore();
    expect(model.download).not.toBeNull();
    await model.answerDownload("wait");
    expect(model.step).toBe("done");
    expect(wait.mock.calls).toEqual([["wait", true]]);
    expect([order, ended.mock.calls]).toEqual([["wait", "import"], [[7, false]]]);
  });

  it("takes the answer back when the import fails, and asks again when it could not be kept", async () => {
    const { world, wait, ended, model } = phone(true);
    await typed(model);
    await model.finishRestore();
    world.importWallet = async () => Promise.reject(appError("storage"));
    await model.answerDownload("wait");
    expect([model.step, ended.mock.calls]).toEqual(["failed", [[7, true]]]);

    const full = phone(true);
    full.wait.mockRejectedValueOnce(appError("io"));
    await typed(full.model);
    await full.model.finishRestore();
    await full.model.answerDownload("wait");
    expect([full.model.step, full.world.imports.length, full.ended.mock.calls]).toEqual(["failed", 0, []]);
    expect(full.model.failure).toBe("Your choice couldn't be saved, so nothing was done. Try again.");
    full.model.back();
    await full.model.finishRestore();
    expect(full.model.download).not.toBeNull();
    expect(wait).toHaveBeenCalledTimes(1);
  });

  it("Download now also ends an earlier wallet's wait", async () => {
    const { wait, model } = phone(true);
    await typed(model);
    await model.finishRestore();
    await model.answerDownload("now");
    expect(model.step).toBe("done");
    expect(wait.mock.calls).toEqual([["downloadNow", true]]);
  });

  it("keeps the answer when the screen goes while the wallet is added", async () => {
    const { world, wait, model } = phone(true);
    await typed(model);
    await model.finishRestore();
    const importing = world.importWallet.bind(world);
    world.importWallet = async (...args) => {
      model.dispose();
      resetWalletGate(true);
      return importing(...args);
    };
    await model.answerDownload("wait");
    expect(wait.mock.calls).toEqual([["wait", true]]);
  });

  it("forgets the answer once a date makes the download small", async () => {
    const world = new FakeWorld();
    const wait = vi.fn(async () => 7);
    const model = new OnboardingModel(Object.assign(world, { answerWifi: wait }), "mainnet", { random: seeded(42n), now: () => new Date("2026-12-21T00:00:00Z"), metered: async () => true });
    model.phone = true;
    await typed(model);
    await model.finishRestore();
    await model.answerDownload("wait");
    expect(model.step).toBe("choosePassphrase");
    model.back();
    model.setScanDate("2026-12-01");
    model.setScanStart("date");
    await model.finishRestore();
    expect(model.step).toBe("choosePassphrase");
    expect(await model.submitPassphrase("vault pass", "vault pass")).toBe(true);
    expect(model.step).toBe("done");
    expect(wait).not.toHaveBeenCalled();
  });

  it("waits unasked without a connection, whose next one may charge", async () => {
    const { wait, model } = phone(null);
    await typed(model);
    await model.finishRestore();
    expect([model.download, model.step]).toEqual([null, "done"]);
    expect(wait.mock.calls).toEqual([["wait", true]]);
  });

  it("waits unasked if Wi-Fi goes while the PIN is chosen, and only then", async () => {
    for (const [after, day] of [[true, ""], [null, ""], [false, ""], [true, "2026-12-01"]] as const) {
      const world = new FakeWorld();
      const wait = vi.fn(async () => 7);
      let metered: boolean | null = false;
      const model = new OnboardingModel(Object.assign(world, { answerWifi: wait }), "mainnet", { random: seeded(42n), now: () => new Date("2026-12-21T00:00:00Z"), metered: async () => metered });
      model.phone = true;
      await typed(model);
      if (day) {
        model.setScanDate(day);
        model.setScanStart("date");
      }
      await model.finishRestore();
      expect([model.download, model.step]).toEqual([null, "choosePassphrase"]);
      metered = after;
      expect(await model.submitPassphrase("vault pass", "vault pass")).toBe(true);
      expect(model.step).toBe("done");
      expect(wait.mock.calls, `${after} ${day}`).toEqual(after !== false && !day ? [["wait", true]] : []);
    }
  });

  it("asks nothing on a free connection, for a recent wallet, or on a network of little data", async () => {
    for (const [metered, network, day] of [[false, "mainnet", ""], [true, "mainnet", "2026-12-01"], [true, "regtest", ""]] as const) {
      const { wait, model } = phone(metered, network);
      await typed(model);
      if (day) {
        model.setScanDate(day);
        model.setScanStart("date");
      }
      await model.finishRestore();
      expect([model.download, model.step]).toEqual([null, "done"]);
      expect(wait).not.toHaveBeenCalled();
    }
  });
});

describe("the one-screen restore (a phone's and, since main's, a computer's)", () => {
  it("goes from the phrase to the vault choice without an options step; Back returns to the phrase", async () => {
    const model = make(new FakeWorld());
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.step).toBe("choosePassphrase");
    model.back();
    expect(model.step).toBe("restorePhrase");
  });

  it("with a vault already open, adds the wallet straight from the phrase's screen", async () => {
    const world = unlockedWorld();
    const model = make(world);
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    const steps: string[] = [];
    model.subscribe(() => steps.push(model.step));
    await model.finishRestore();
    expect(steps).not.toContain("restoreOptions");
    expect(model.step).toBe("done");
  });
});

// Issue 2398: only a wallet made by Create skips the DashPay lookup during its first sync. A wallet
// id comes from the seed, so a restore of the same phrase gets the id a Create marked: the restore
// drops the mark and looks its identity up, never offering Join meanwhile.
describe("onboarding: the created-here mark", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("Create marks the new wallet; a Restore of the same phrase does not", async () => {
    const world = unlockedWorld();
    const create = make(world);
    await create.startCreate();
    create.confirmWrittenDown();
    await solve(create);
    expect(create.walletId).toBe(NEXT_WALLET);
    expect(isCreatedWallet(NEXT_WALLET)).toBe(true);
    const restore = make(world);
    await restore.startRestore();
    await restore.updateRestoreText(PHRASE);
    await restore.finishRestore();
    expect(restore.walletId).toBe(NEXT_WALLET);
    expect(isCreatedWallet(NEXT_WALLET)).toBe(false);
  });

  it("a phrase restore of a marked id drops the mark and never offers Join on a failed lookup", async () => {
    noteCreatedWallet(NEXT_WALLET);
    const model = make(unlockedWorld());
    await model.startRestore();
    await model.updateRestoreText(PHRASE);
    await model.finishRestore();
    expect(model.walletId).toBe(NEXT_WALLET);
    expect(isCreatedWallet(NEXT_WALLET)).toBe(false);
    for (const startup of ["discoveryFailed", "starting", "noIdentity"] as const) {
      expect(effectiveDashPayStatus(NEXT_WALLET, { kind: "startupIncomplete", startup }, { caughtUp: true })).toEqual({ kind: "startupIncomplete", startup });
    }
  });

  it("a hardware import of a marked id drops the mark", async () => {
    noteCreatedWallet(NEXT_WALLET);
    const device = { trezorAccount: vi.fn(async () => ({ xpub: "tpub", firstAddress: "address" })), importTrezorAccount: vi.fn(async () => NEXT_WALLET) };
    const model = new OnboardingModel(unlockedWorld(), "testnet", { device });
    model.startHardware();
    await model.connectHardware();
    expect(model.walletId).toBe(NEXT_WALLET);
    expect(isCreatedWallet(NEXT_WALLET)).toBe(false);
  });
});
