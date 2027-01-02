// The fixture's settings engine (settings.ts, U-04) and the vault's credential commands
// (handlers.ts), through the generated commands as Settings calls them.

import { clearMocks } from "@tauri-apps/api/mocks";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import type { AppEvent } from "../api/generated/commands";
import { installFixture, type FixtureHandle } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W, SECOND_WALLET_ID as W2, type ScenarioName } from "./scenarios";
import { CORE_WALLET_PASSPHRASE, DEFAULT_UI_SETTINGS, FIXTURE_BACKUP_DIR, FIXTURE_FILES, isLanguageTag } from "./settings";

const PASS = { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE } as const;
const OPTIONS = { name: null, birthHeight: null, coreCompat: false, lookahead: null };

let fixture: FixtureHandle;
const install = (scenario: ScenarioName) => (fixture = installFixture({ scenario }));
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  install("funded");
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

async function events() {
  const seen: AppEvent[] = [];
  await listen<AppEvent>(cmd.ENGINE_EVENT, (e) => void seen.push(e.payload));
  return seen;
}

describe("fixture settings engine", () => {
  it("keeps the display settings with dw-app's bounds", async () => {
    expect(await cmd.uiSettings()).toEqual(DEFAULT_UI_SETTINGS);
    const s = { ...DEFAULT_UI_SETTINGS, unit: "milliDash", decimalDigits: 8, autoLockSecs: 300, language: "pt-BR" } as const;
    expect(await cmd.setUiSettings(s)).toEqual(s);
    expect(await cmd.uiSettings()).toEqual(s);
    for (const bad of [{ decimalDigits: 1 }, { decimalDigits: 9 }, { autoLockSecs: 0 }, { autoLockSecs: 86_401 }, { language: "" }, { language: "en_US" }, { language: `en-${"a".repeat(40)}` }, { language: "en-u" }, { language: "en-x" }, { language: "x-wallet" }])
      await expect(cmd.setUiSettings({ ...s, ...bad })).rejects.toMatchObject({ code: "invalid_argument" });
    expect(await cmd.uiSettings()).toEqual(s);
  });

  it("closes a wallet without forgetting it and opens it again", async () => {
    install("two-wallets");
    const seen = await events();
    await cmd.unloadWallet(W2);
    expect((await cmd.listWallets()).map((w) => w.walletId)).toEqual([W]);
    await expect(cmd.balance(W2)).rejects.toMatchObject({ code: "wallet_not_found" });
    await cmd.setLoadOnStartup(W2, false);
    expect(await cmd.walletLoadStates()).toEqual([
      { walletId: W, name: "Main", customName: "Main", dpnsUsername: null, loaded: true, loadOnStartup: true, watchOnly: false, trezor: false, trezorPath: null, account: null },
      { walletId: W2, name: "Savings", customName: "Savings", dpnsUsername: null, loaded: false, loadOnStartup: false, watchOnly: false, trezor: false, trezorPath: null, account: null },
    ]);
    await cmd.loadWallet(W2);
    await cmd.loadWallet(W2);
    expect((await cmd.listWallets()).length).toBe(2);
    expect(seen.map((e) => e.kind === "walletLoadChanged" && e.loaded)).toEqual([false, true]);
  });

  it("removes a wallet only with its wipe grant", async () => {
    install("two-wallets");
    const reveal = await cmd.authorize({ kind: "revealSecret" }, W2, PASS);
    await expect(cmd.removeWallet(W2, reveal.id, [])).rejects.toMatchObject({ code: "vault.grant_invalid" });
    const wipeOfOther = await cmd.authorize({ kind: "wipe" }, W, PASS);
    await expect(cmd.removeWallet(W2, wipeOfOther.id, [])).rejects.toMatchObject({ code: "vault.grant_invalid" });
    const wipe = await cmd.authorize({ kind: "wipe" }, W2, PASS);
    await cmd.removeWallet(W2, wipe.id, []);
    expect((await cmd.walletLoadStates()).map((w) => w.walletId)).toEqual([W]);
    expect((await cmd.lockStatus()).walletsWithSecrets).toEqual([W]);
    await expect(cmd.removeWallet(W2, wipe.id, [])).rejects.toMatchObject({ code: "wallet_not_found" });
  });

  it("removes only a loaded wallet, as the engine's require_wallet", async () => {
    install("two-wallets");
    await cmd.unloadWallet(W2);
    const wipe = await cmd.authorize({ kind: "wipe" }, W2, PASS);
    await expect(cmd.removeWallet(W2, wipe.id, [])).rejects.toMatchObject({ code: "wallet_not_found" });
    await cmd.loadWallet(W2);
    await cmd.removeWallet(W2, wipe.id, []);
  });

  it("renames within 1 to 64 characters and clears on empty or whitespace", async () => {
    await cmd.renameWallet(W, "  Everyday  ");
    expect(await cmd.walletInfo(W)).toMatchObject({ name: "Everyday", customName: "Everyday" });
    await cmd.renameWallet(W, "   ");
    expect(await cmd.walletInfo(W)).toMatchObject({ name: "Wallet 1", customName: null });
    await expect(cmd.renameWallet(W, "x".repeat(65))).rejects.toMatchObject({ code: "invalid_argument" });
    await cmd.renameWallet(W, "💰".repeat(64)); // code points, not UTF-16 units
    expect((await cmd.walletInfo(W)).customName).toBe("💰".repeat(64));
  });

  it("adds a watch-only wallet from an account xpub", async () => {
    const { xpub, derivationPath } = await cmd.accountXpub(W, 0);
    expect(derivationPath).toBe("m/44'/1'/0'");
    await expect(cmd.importWatchOnly("xpub-not-a-key", { name: null, birthHeight: null, lookahead: null })).rejects.toMatchObject({ code: "invalid_xpub" });
    const id = await cmd.importWatchOnly(xpub, { name: "Cold", birthHeight: null, lookahead: null });
    expect(await cmd.walletInfo(id)).toMatchObject({ name: "Cold", watchOnly: true, hasMnemonic: false });
    await expect(cmd.importWatchOnly(xpub, { name: null, birthHeight: null, lookahead: null })).rejects.toMatchObject({ code: "wallet_already_exists" });
  });

  it("pairs a loaded account in place without replacing its name or adding keys", async () => {
    const account = cmd.trezorAccount("test", null);
    const prompt = await cmd.trezorPrompt("test");
    expect(prompt?.kind).toBe("pairAddress");
    await cmd.trezorReply("test", prompt!.promptId, "", null);
    const { xpub } = await account;
    const id = await cmd.importWatchOnly(xpub, { name: "Travel", birthHeight: null, lookahead: null });
    expect(await cmd.importTrezorAccount(xpub)).toBe(id);
    expect(await cmd.walletInfo(id)).toMatchObject({ name: "Travel", watchOnly: true, trezor: true, hasMnemonic: false });
    expect(await cmd.listWallets()).toHaveLength(2);
  });

  it("does not pair a watch-only wallet of a later account in place", async () => {
    const account = cmd.trezorAccount("test", "m/44'/1'/2'");
    const prompt = await cmd.trezorPrompt("test");
    await cmd.trezorReply("test", prompt!.promptId, "", null);
    const { xpub } = await account;
    const id = await cmd.importWatchOnly(xpub, { name: "Travel", birthHeight: null, lookahead: null });
    await expect(cmd.importTrezorAccount(xpub)).rejects.toMatchObject({ code: "wallet_already_exists" });
    expect(await cmd.walletInfo(id)).toMatchObject({ watchOnly: true, trezor: false });
  });

  it("takes the same bare file names as the backend", async () => {
    for (const bad of ["é".repeat(101), "x\u0085", "x\u0080y.dwbackup", "x\u3000", "\u2028x.dwbackup", "a:b.dwbackup", "a\\b.dwbackup"]) {
      await expect(cmd.backupWallet(W, bad, null)).rejects.toMatchObject({ code: "invalid_argument" });
    }
    for (const good of ["é".repeat(100), "\ufeffx.dwbackup"]) {
      expect(await cmd.backupWallet(W, good, null)).toMatchObject({ path: `${FIXTURE_BACKUP_DIR}/${good}` });
    }
  });

  it("backs up with the vault's passphrase and restores with it", async () => {
    const file = "Main-manual.dwbackup";
    const dest = `${FIXTURE_BACKUP_DIR}/${file}`;
    for (const bad of ["..", "../outside.dwbackup", "sub/nested.dwbackup", "/tmp/abs.dwbackup", dest]) {
      await expect(cmd.backupWallet(W, bad, null)).rejects.toMatchObject({ code: "invalid_argument" });
    }
    await expect(cmd.backupWallet(W, file, "extra")).rejects.toMatchObject({ code: "invalid_argument" });
    const summary = await cmd.backupWallet(W, file, null);
    expect(summary).toMatchObject({ path: dest, walletId: W, automatic: false });
    await expect(cmd.backupWallet(W, file, null)).rejects.toMatchObject({ code: "backup.destination_unwritable" });
    expect(await cmd.readBackupHeader(dest)).toMatchObject({ network: "testnet", walletIds: [W], automatic: false });
    expect(await cmd.inspectWalletFile(dest)).toMatchObject({ kind: "dwBackup", walletCount: 1 });
    await expect(cmd.restoreBackup(dest, "wrong")).rejects.toMatchObject({ code: "backup.wrong_passphrase" });
    await expect(cmd.restoreBackup(dest, FIXTURE_PASSPHRASE)).rejects.toMatchObject({ code: "backup.already_exists", data: { kind: "wallet", walletId: W } });
    const wipe = await cmd.authorize({ kind: "wipe" }, W, PASS);
    await cmd.removeWallet(W, wipe.id, []);
    expect(await cmd.restoreBackup(dest, FIXTURE_PASSPHRASE)).toEqual([W]);
    expect((await cmd.lockStatus()).walletsWithSecrets).toEqual([W]);
  });

  it("asks an unencrypted vault for a backup passphrase", async () => {
    install("unencrypted");
    const file = "Main.dwbackup";
    const dest = `${FIXTURE_BACKUP_DIR}/${file}`;
    await expect(cmd.backupWallet(W, file, null)).rejects.toMatchObject({ code: "backup.passphrase_required" });
    await expect(cmd.backupWallet(W, file, "")).rejects.toMatchObject({ code: "invalid_argument" });
    await cmd.backupWallet(W, file, "backup-pass");
    expect(fixture.world.settings.files[dest].passphrase).toBe("backup-pass");
  });

  it("lists automatic backups newest first and deletes none on a policy change", async () => {
    const all = await cmd.automaticBackups(null);
    expect(all.length).toBe(2);
    expect(all[0].createdAt).toBeGreaterThan(all[1].createdAt);
    expect(await cmd.automaticBackups(W2)).toEqual([]);
    expect(await cmd.backupPolicy()).toEqual({ keep: 5, directory: FIXTURE_BACKUP_DIR });
    await expect(cmd.setBackupPolicy(11)).rejects.toMatchObject({ code: "invalid_argument" });
    expect(await cmd.setBackupPolicy(1)).toEqual({ keep: 1, directory: FIXTURE_BACKUP_DIR });
    expect(await cmd.automaticBackups(W)).toEqual(all);
    expect(await cmd.setBackupPolicy(0)).toEqual({ keep: 0, directory: FIXTURE_BACKUP_DIR });
    expect(await cmd.automaticBackups(W)).toEqual(all);
    expect(fixture.world.settings.files[all[1].path]).toBeDefined();
    expect(await cmd.backupDirectory()).toBe(FIXTURE_BACKUP_DIR);
  });

  it("lists the wallets whose latest automatic backup failed, until backups are turned off", async () => {
    expect(await cmd.automaticBackupFailures()).toEqual([]);
    fixture.world.settings.backupFailures = [
      { walletId: W, failedAt: 1_800_000_000 },
      { walletId: "ff".repeat(32), failedAt: 1_800_000_001 },
    ];
    expect(await cmd.automaticBackupFailures()).toEqual([{ walletId: W, failedAt: 1_800_000_000 }]);
    await cmd.setBackupPolicy(3);
    expect(await cmd.automaticBackupFailures()).toHaveLength(1);
    await cmd.setBackupPolicy(0);
    expect(await cmd.automaticBackupFailures()).toEqual([]);
  });

  it("detects files by content and imports Dash Core wallets", async () => {
    const pick = async (path: string, purpose: "walletFile" | "walletBackup" = "walletFile") => {
      fixture.world.tools.files.open = { name: path, data: "" };
      const chosen = await cmd.chooseFilePath(purpose, false, path);
      expect(chosen).toBe(path);
    };

    // Unchosen paths are refused across restore, header, inspect and Core imports.
    await expect(cmd.readBackupHeader(FIXTURE_FILES.psbt)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.inspectWalletFile(FIXTURE_FILES.psbt)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.restoreBackup(FIXTURE_FILES.psbt, "pw")).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.importDumpWallet(FIXTURE_FILES.dumpwallet, OPTIONS)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.importWalletDat(FIXTURE_FILES.walletDat, null, OPTIONS)).rejects.toMatchObject({ code: "invalid_argument" });

    // A walletBackup open choice authorizes inspect/header/restore, not Core imports.
    await pick(FIXTURE_FILES.dumpwallet, "walletBackup");
    expect((await cmd.inspectWalletFile(FIXTURE_FILES.dumpwallet)).kind).toBe("dumpWallet");
    await expect(cmd.importDumpWallet(FIXTURE_FILES.dumpwallet, OPTIONS)).rejects.toMatchObject({ code: "invalid_argument" });

    await pick(FIXTURE_FILES.psbt);
    expect((await cmd.inspectWalletFile(FIXTURE_FILES.psbt)).kind).toBe("psbt");
    await pick(FIXTURE_FILES.unknown);
    expect((await cmd.inspectWalletFile(FIXTURE_FILES.unknown)).kind).toBe("unknown");
    await pick("/nowhere");
    await expect(cmd.inspectWalletFile("/nowhere")).rejects.toMatchObject({ code: "compat.file_unreadable" });
    await pick(FIXTURE_FILES.dumpwallet);
    const dump = await cmd.importDumpWallet(FIXTURE_FILES.dumpwallet, { ...OPTIONS, name: "From Core" });
    expect(dump).toMatchObject({ labelsImported: 3, keysNotImported: 2, coreCompatSeed: true });
    expect(await cmd.walletInfo(dump.walletId)).toMatchObject({ name: "From Core", watchOnly: false });
    await pick(FIXTURE_FILES.mainnetDump);
    await expect(cmd.importDumpWallet(FIXTURE_FILES.mainnetDump, OPTIONS)).rejects.toMatchObject({
      code: "compat.network_mismatch",
      data: { kind: "keysNetwork", mainnet: true },
    });
    await pick(FIXTURE_FILES.walletDatBdb);
    expect(await cmd.importWalletDat(FIXTURE_FILES.walletDatBdb, null, OPTIONS)).toMatchObject({ walletId: expect.any(String) });
    await pick(FIXTURE_FILES.walletDat);
    await expect(cmd.importWalletDat(FIXTURE_FILES.walletDat, null, OPTIONS)).rejects.toMatchObject({ code: "compat.passphrase_required" });
    await expect(cmd.importWalletDat(FIXTURE_FILES.walletDat, "nope", OPTIONS)).rejects.toMatchObject({ code: "compat.wrong_passphrase" });
    expect(await cmd.importWalletDat(FIXTURE_FILES.walletDat, CORE_WALLET_PASSPHRASE, OPTIONS)).toMatchObject({ scriptsNotImported: 1 });
  });

  it("imports key material only when it is well formed", async () => {
    await expect(cmd.importKeyMaterial({ kind: "hdSeed", seedHex: "abc" }, OPTIONS)).rejects.toMatchObject({ code: "compat.invalid_key_material" });
    await expect(cmd.importKeyMaterial({ kind: "descriptors", json: "{" }, OPTIONS)).rejects.toMatchObject({ code: "compat.invalid_key_material" });
    const seed = await cmd.importKeyMaterial({ kind: "hdSeed", seedHex: "0f".repeat(32) }, OPTIONS);
    expect((await cmd.walletInfo(seed.walletId)).watchOnly).toBe(false);
    await cmd.lock();
    await expect(cmd.importKeyMaterial({ kind: "hdSeed", seedHex: "1e".repeat(32) }, OPTIONS)).rejects.toMatchObject({ code: "vault.locked" });
  });

  it("exports for Dash Core with a reveal grant and reports the phrase warning", async () => {
    const file = "Main-dumpwallet.txt";
    const dest = `${FIXTURE_BACKUP_DIR}/${file}`;
    const wipe = await cmd.authorize({ kind: "wipe" }, W, PASS);
    await expect(cmd.exportForCore(W, "dumpWallet", file, wipe.id)).rejects.toMatchObject({ code: "vault.grant_invalid" });
    fixture.world.settings.coreIncompatible = [W];
    expect(await cmd.coreMnemonicCompatibility(W)).toEqual({ coreCompatible: false, warnings: ["mnemonicNotCoreCompatible"] });
    const grant = await cmd.authorize({ kind: "revealSecret" }, W, PASS);
    for (const bad of ["..", "../outside.txt", "sub/nested.txt", "/tmp/abs.txt", dest]) {
      await expect(cmd.exportForCore(W, "dumpWallet", bad, grant.id)).rejects.toMatchObject({ code: "invalid_argument" });
    }
    expect(await cmd.exportForCore(W, "dumpWallet", file, grant.id)).toMatchObject({ path: dest, keyCount: 62, warnings: ["mnemonicNotCoreCompatible"] });
    await expect(cmd.exportForCore(W, "dumpWallet", file, (await cmd.authorize({ kind: "revealSecret" }, W, PASS)).id)).rejects.toMatchObject({
      code: "compat.destination_unwritable",
    });
  });

  it("keeps dust protection between 1 and 1,000,000 duffs or off", async () => {
    expect(await cmd.dustProtection()).toBe(100);
    await cmd.setDustProtection(null);
    expect(await cmd.dustProtection()).toBeNull();
    await expect(cmd.setDustProtection(0)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(cmd.setDustProtection(1_000_001)).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("toggles spend unconfirmed change on and off (QT-065)", async () => {
    expect(await cmd.spendUnconfirmedChange()).toBe(true);
    await cmd.setSpendUnconfirmedChange(false);
    expect(await cmd.spendUnconfirmedChange()).toBe(false);
    await cmd.setSpendUnconfirmedChange(true);
    expect(await cmd.spendUnconfirmedChange()).toBe(true);
  });
});

describe("fixture vault credential", () => {
  it("encrypts an unencrypted vault with a changeCredential grant and leaves it locked", async () => {
    install("unencrypted");
    await expect(cmd.encryptVault("new-pass", "nope")).rejects.toMatchObject({ code: "vault.grant_invalid" });
    const g = await cmd.authorize({ kind: "changeCredential" }, null, { kind: "unencrypted" });
    expect(await cmd.encryptVault("new-pass", g.id)).toMatchObject({ state: "locked", encrypted: true });
    expect((await cmd.unlock("new-pass")).state).toBe("unlocked");
    const again = await cmd.authorize({ kind: "changeCredential" }, null, { kind: "passphrase", passphrase: "new-pass" });
    await expect(cmd.encryptVault("x", again.id)).rejects.toMatchObject({ code: "vault.already_encrypted" });
  });

  it("changes the passphrase; a wrong old one counts and changes nothing", async () => {
    await expect(cmd.changePassphrase("wrong", "next")).rejects.toMatchObject({ code: "vault.wrong_passphrase", data: { failedAttempts: 1 } });
    expect(fixture.world.passphrase).toBe(FIXTURE_PASSPHRASE);
    expect(await cmd.changePassphrase(FIXTURE_PASSPHRASE, "next")).toMatchObject({ state: "unlocked", failedAttempts: 0 });
    await cmd.lock();
    await expect(cmd.unlock(FIXTURE_PASSPHRASE)).rejects.toMatchObject({ code: "vault.wrong_passphrase" });
    expect((await cmd.unlock("next")).state).toBe("unlocked");
  });

  it("turns payment authentication off only with a changeCredential grant", async () => {
    const reveal = await cmd.authorize({ kind: "revealSecret" }, W, PASS);
    await expect(cmd.setPaymentAuthentication(false, reveal.id)).rejects.toMatchObject({ code: "vault.grant_invalid" });
    const g = await cmd.authorize({ kind: "changeCredential" }, null, PASS);
    await cmd.setPaymentAuthentication(false, g.id);
    expect(await cmd.paymentAuthentication()).toBe(false);
    install("unencrypted");
    const u = await cmd.authorize({ kind: "changeCredential" }, null, { kind: "unencrypted" });
    await expect(cmd.setPaymentAuthentication(false, u.id)).rejects.toMatchObject({ code: "vault.not_encrypted" });
  });

  it("destroys the vault only once it holds no secrets, with its passphrase", async () => {
    await expect(cmd.destroyVault(PASS)).rejects.toMatchObject({ code: "vault.not_empty" });
    const wipe = await cmd.authorize({ kind: "wipe" }, W, PASS);
    await cmd.removeWallet(W, wipe.id, []);
    await expect(cmd.destroyVault({ kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.credential_required" });
    await expect(cmd.destroyVault({ kind: "passphrase", passphrase: "wrong" })).rejects.toMatchObject({ code: "vault.wrong_passphrase" });
    expect(await cmd.destroyVault(PASS)).toMatchObject({ state: "noVault", encrypted: false, walletsWithSecrets: [] });
    expect((await cmd.destroyVault(PASS)).state).toBe("noVault");
  });

  it("accepts the same language tags as settings.rs", () => {
    for (const tag of ["en", "pt-BR", "zh-Hans", "ar-XB", "es-419", "de-u-co-phonebk", "en-x-wallet", "en-Latn-US"]) expect(isLanguageTag(tag), tag).toBe(true);
    for (const tag of ["", "e", "en_US", "en-u", "en-x", "en-u-x-ab", "x-wallet", "en-", `en-${"a".repeat(40)}`, "e".repeat(36)]) expect(isLanguageTag(tag), tag).toBe(false);
  });
});
