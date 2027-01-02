// Settings ▸ Wallets' view models (QT-101, QT-114, IOS-110, IOS-111): the Swift
// `WalletManagementViewModel` tests, ported by parity ID, over the fixture backend.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IpcBackend } from "../api/tauri";
import { installFixture, type FixtureHandle } from "../fixture";
import { FIXTURE_PASSPHRASE as PASS, FIXTURE_WALLET_ID as A, SECOND_WALLET_ID as B, type ScenarioName } from "../fixture/scenarios";
import { noteFunded } from "../app/backupReminder";
import { legacyNote } from "../history/notes";
import { t } from "../i18n";
import { en } from "../i18n/en";
import { TRANSLATED } from "../i18n/testing";
import { failureText, WRONG_PASSPHRASE } from "../onboarding/model";
import { appError } from "../onboarding/testWorld";
import { needsItsKeys } from "../app/needsItsKeys";
import { AddAccountModel, canHaveAccounts, RemoveWalletModel, removeFundedKey, removeQuestionKey, walletName, WalletsModel, WalletsText, WatchOnlyModel } from "./wallets";

let fixture: FixtureHandle;
let b: IpcBackend;
function install(scenario: ScenarioName) {
  fixture = installFixture({ scenario });
  b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
}
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  install("two-wallets");
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("wallets list", () => {
  it("QT101_closeKeepsDataAndLeavesLoadOnStartup", async () => {
    const model = new WalletsModel(b);
    await model.load();
    expect(model.rows.map((r) => [r.name, r.loaded, r.loadOnStartup])).toEqual([
      ["Main", true, true],
      ["Savings", true, true],
    ]);
    expect(await model.close(B)).toBe(true);
    expect(model.rows[1]).toMatchObject({ walletId: B, loaded: false, loadOnStartup: false, hasMnemonic: null });
    expect((await b.listWallets()).map((w) => w.walletId)).toEqual([A]);
    // Its data stays: opening it again brings it back, on the startup list too.
    await model.open(B);
    expect(model.rows[1]).toMatchObject({ loaded: true, loadOnStartup: true, hasMnemonic: true });
  });

  it("E1_closeWalletSaysAShieldedPaymentIsStillBeingConfirmed", () => {
    // DEC-1046: the engine refuses Close Wallet while a shielded payment's result is unknown.
    const refused = { code: "shielded_spend_unresolved", message: "refused", data: null };
    expect(failureText(refused)).toBe("DashPay Desktop doesn't know yet whether a Shielded payment from this wallet went through, so closing the wallet now would lose track of it. This usually clears on its own once the payment is confirmed. You can still quit DashPay Desktop.");
  });

  it("a refused Close keeps its reason after the list is read again", async () => {
    const model = new WalletsModel(b);
    await model.load();
    fixture.world.settings.unloadRefusal = "unresolved";
    expect(await model.close(B)).toBe(false);
    expect(model.error).toBe("DashPay Desktop doesn't know yet whether a Shielded payment from this wallet went through, so closing the wallet now would lose track of it. This usually clears on its own once the payment is confirmed. You can still quit DashPay Desktop.");
    expect(model.rows[1].loaded).toBe(true);
    fixture.world.settings.unloadRefusal = "opening";
    expect(await model.close(B)).toBe(false);
    expect(model.error).toBe("A wallet is still opening. Try again once it opens.");
    // The next call that works clears it.
    fixture.world.settings.unloadRefusal = null;
    expect(await model.close(B)).toBe(true);
    expect(model.error).toBeNull();
  });

  it("a refusal or a guard message is not cleared by a later read, even after a failed one", async () => {
    let fails = 1;
    const api = {
      walletLoadStates: () => b.walletLoadStates(),
      listWallets: async () => {
        if (fails-- > 0) throw appError("internal" as never);
        return b.listWallets();
      },
      loadWallet: (id: string) => b.loadWallet(id),
      unloadWallet: (id: string) => b.unloadWallet(id),
      setLoadOnStartup: (id: string, on: boolean) => b.setLoadOnStartup(id, on),
      accountXpub: (id: string, account: number) => b.accountXpub(id, account),
      renameWallet: (id: string, name: string) => b.renameWallet(id, name),
    };
    const model = new WalletsModel(api);
    await model.load();
    expect(model.error).not.toBeNull(); // the failed read's own error
    await model.rename(A, "x".repeat(65)); // a guard message of the model's own
    expect(model.error).toBe(WalletsText.nameRule);
    await model.load(); // a read that works, as every wallet event brings
    expect(model.error).toBe(WalletsText.nameRule);
    // The next action clears it.
    await model.rename(A, "Main");
    expect(model.error).toBeNull();
  });

  it("Rename refuses a name with a bidi override before the engine sees it", async () => {
    const model = new WalletsModel(b);
    await model.load();
    expect(await model.rename(A, "\u202Eelbat")).toBe(false);
    expect(model.error).toBe(WalletsText.nameCharacters);
    expect(model.error).toBe("A wallet name can't contain control characters or text direction marks.");
    expect(fixture.calls).not.toContain("rename_wallet");
    expect(model.rows[0].name).toBe("Main");
    expect(walletName("  Main\u2067 ")).toBeNull();
    expect(walletName("محفظة")).toBe("محفظة");
  });

  it("QT101_theLastOpenWalletCannotBeClosed", async () => {
    const model = new WalletsModel(b);
    await model.load();
    await model.close(B);
    expect(model.canClose(model.rows[0])).toBe(false);
    expect(await model.close(A)).toBe(false);
    expect(model.error).toBe(WalletsText.openAnotherFirst);
    expect(fixture.calls.filter((c) => c === "unload_wallet")).toHaveLength(1);
  });

  it("QT101_theLastOpenWalletCannotBeRemovedWhileAnotherIsClosed", async () => {
    const model = new WalletsModel(b);
    await model.load();
    expect(model.canRemove(model.rows[0])).toBe(true);
    await model.close(B);
    // Removing A would leave only a closed wallet: onboarding, with no way back to B (D26).
    expect(model.canRemove(model.rows[0])).toBe(false);
    expect(model.canRemove(model.rows[1])).toBe(false);
    await model.open(B);
    expect(model.canRemove(model.rows[0])).toBe(true);
  });

  it("QT101_theStartupListIsSetAlone", async () => {
    const model = new WalletsModel(b);
    await model.load();
    await model.setStartup(B, false);
    expect(model.rows[1]).toMatchObject({ loaded: true, loadOnStartup: false });
  });

  it("#113 the last wallet on the startup list cannot be unticked", async () => {
    const model = new WalletsModel(b);
    await model.load();
    expect(model.rows.map((r) => model.canUntickStartup(r))).toEqual([true, true]);
    await model.setStartup(B, false);
    expect(model.rows.map((r) => model.canUntickStartup(r))).toEqual([false, true]);
    // A refusal from the backend (another window, the CLI) is said, and nothing changes.
    expect(await model.setStartup(A, false)).toBe(false);
    expect(model.error).toBe(WalletsText.oneOpensAtStart);
    expect(failureText(appError("last_startup_wallet"))).toBe(WalletsText.oneOpensAtStart);
    expect(model.rows.map((r) => r.loadOnStartup)).toEqual([true, false]);
  });

  it("#113 closing the last wallet on the startup list hands it to the open one", async () => {
    const model = new WalletsModel(b);
    await model.load();
    await model.setStartup(B, false);
    expect(await model.close(A)).toBe(true);
    expect(model.rows.map((r) => [r.loaded, r.loadOnStartup])).toEqual([
      [false, false],
      [true, true],
    ]);
  });

  it("IOS110_listFallsBackToLoadedWalletsWhileLoadStatesAreNotImplemented", async () => {
    fixture.fail("wallet_load_states", "call");
    const model = new WalletsModel(b);
    await model.load();
    expect(model.fallback).toBe(true);
    expect(model.rows.map((r) => r.name)).toEqual(["Main", "Savings"]);
    expect(model.canClose(model.rows[0])).toBe(false);
  });

  it("the list without load states still says where a Trezor keeps its account, unless that can't be read", async () => {
    install("trezor");
    const id = fixture.world.wallets[0].summary.walletId;
    fixture.world.settings.trezorPaths = { [id]: "m/0'/7" };
    fixture.fail("wallet_load_states", "call");
    const model = new WalletsModel(b);
    await model.load();
    expect(model.fallback).toBe(true);
    expect(model.rows[0]).toMatchObject({ trezor: true, trezorPath: "m/0'/7" });
    fixture.fail("account_xpub", "call");
    await model.load();
    expect(model.rows[0]).toMatchObject({ trezor: true, trezorPath: null });
  });

  it("IOS110_renameTrimsAndClears", async () => {
    const model = new WalletsModel(b);
    await model.load();
    expect(await model.rename(A, "   ")).toBe(true);
    expect(await model.rename(A, "  Everyday ")).toBe(true);
    expect(model.rows[0].name).toBe("Everyday");
    expect(walletName("   ")).toBe("");
    expect(walletName("x".repeat(64))).toBe("x".repeat(64));
    expect(walletName("x".repeat(65))).toBeNull();
  });
});

describe("remove wallet", () => {
  it("settings_removal_of_a_wallet_whose_held_coin_now_awaits_shows_the_waiting_text_before_confirming", async () => {
    const model = new RemoveWalletModel(b, B);
    await model.load();
    // heldAwaiting turns true after the sheet opened, right before the user confirms removal.
    fixture.world.wallets[1].summary.balances = {
      ...fixture.world.wallets[1].summary.balances!,
      heldUnfinished: 50_000_000,
      heldAwaiting: true,
    };
    await model.remove(PASS);
    expect(model.step).toBe("awaiting");
    expect(fixture.calls.indexOf("authorize")).toBeGreaterThan(-1);
    expect(fixture.calls.indexOf("balance")).toBeGreaterThan(fixture.calls.indexOf("authorize"));
    expect(fixture.calls).not.toContain("remove_wallet");
    expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A, B]);
    // Canceling from awaiting revokes the held wipe grant and leaves the wallet in place.
    model.cancel();
    await Promise.resolve();
    expect(fixture.calls).toContain("revoke_grant");
    expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A, B]);

    // Opening again and confirming "remove anyway" completes the removal using the authorized grant.
    const second = new RemoveWalletModel(b, B);
    await second.load();
    await second.remove(PASS);
    expect(second.step).toBe("awaiting");
    await second.removeAnyway();
    expect(second.step).toBe("done");
    expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A]);
  });

  it("IOS110_removeNeedsAWipeGrant", async () => {
    const model = new RemoveWalletModel(b, B);
    await model.load();
    await model.remove("wrong");
    expect(model.step).toBe("confirm");
    expect(model.message).toContain(WRONG_PASSPHRASE);
    expect(fixture.calls).not.toContain("remove_wallet");
    await model.remove(PASS);
    expect(model.step).toBe("done");
    expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A]);
    expect(fixture.world.lock.walletsWithSecrets).toEqual([A]);
  });

  it("#113 removing the only wallet on the startup list ticks the one shown next", async () => {
    await b.setLoadOnStartup(B, false);
    const model = new RemoveWalletModel(b, A);
    await model.load();
    await model.remove(PASS);
    expect(model.step).toBe("done");
    expect((await b.walletLoadStates()).map((w) => [w.walletId, w.loadOnStartup])).toEqual([[B, true]]);
  });

  it("IOS110_aClosedSheetRemovesNothing", async () => {
    const model = new RemoveWalletModel(b, B);
    await model.load();
    const release = fixture.hold("authorize");
    const removing = model.remove(PASS);
    await vi.waitFor(() => expect(fixture.calls).toContain("authorize"));
    // The sheet holds itself open meanwhile (D31); a sheet unmounted anyway cancels.
    expect(model.busy).toBe(true);
    model.cancel();
    release();
    await removing;
    expect(fixture.calls).not.toContain("remove_wallet");
    expect(fixture.calls).toContain("revoke_grant");
    expect(fixture.world.wallets).toHaveLength(2);
  });

  it("IOS110_aSheetMountedAgainStillRemoves", async () => {
    const model = new RemoveWalletModel(b, B);
    await model.load();
    // StrictMode runs the sheet's cleanup once and mounts the same model again (D37).
    model.cancel();
    await model.remove(PASS);
    expect(model.step).toBe("done");
    expect(fixture.calls).toContain("remove_wallet");
  });

  it("IOS110_theQuestionSaysHowTheWalletComesBack", async () => {
    const model = new WalletsModel(b);
    await model.load();
    const row = model.rows[0];
    expect(WalletsText.removeQuestion(row)).toMatch(/recovery phrase \(and BIP39 passphrase, if set\)/);
    for (const summary of [{ hasMnemonic: false, legacyIssued: false }, { hasMnemonic: true, legacyIssued: true }]) {
      const wallet = fixture.world.wallets.find((w) => w.summary.walletId === A)!;
      wallet.summary = { ...wallet.summary, ...summary };
      await model.load();
      const question = WalletsText.removeQuestion(model.rows[0]);
      expect(question).toContain("Only a backup made before removal, or the file or keys you added it with, can restore it.");
      expect(question).not.toMatch(/recovery phrase/);
    }
    const watch = WalletsText.removeQuestion({ ...row, watchOnly: true });
    expect(watch).toMatch(/add it again with its extended public key/);
    expect(watch).not.toMatch(/recovery phrase/);
  });

  it("names no backup where only this phone could open one, and only what brings the wallet back", () => {
    const row = { name: "Main", watchOnly: false, hasMnemonic: true, legacyIssued: false };
    const said = (over: object) => {
      const r = { ...row, ...over };
      return [removeQuestionKey(r, true), removeFundedKey(r, true)].map((key) => t(key, { name: "Main", amount: "1 DASH" }));
    };
    for (const over of [{}, { hasMnemonic: false }, { legacyIssued: true }, { hasMnemonic: null, legacyIssued: null }])
      for (const text of said(over)) expect(text).not.toMatch(/backup/i);
    for (const text of said({})) expect(text).toMatch(/Only its recovery phrase \(and extra recovery word, if you added one\) can bring it back\./);
    for (const over of [{ hasMnemonic: false }, { legacyIssued: true }])
      for (const text of said(over)) expect(text).toMatch(/Only the file or keys you added it with can bring all of it back\./);
    expect(said({ hasMnemonic: null, legacyIssued: null })[0]).toMatch(/Only its recovery phrase, or the file or keys you added it with, can bring it back\./);
    // Wipe names those keys too, and not for a wallet that holds none.
    expect([{}, { watchOnly: true, hasMnemonic: false }, { hasMnemonic: false }, { legacyIssued: true }].map((over) => needsItsKeys({ ...row, ...over }))).toEqual([false, false, true, true]);
    // A wallet with a typed passphrase, and one that signs elsewhere, keep their own words.
    expect(removeQuestionKey(row)).toBe("settings.wallets.removeQuestion");
    expect(removeQuestionKey({ ...row, watchOnly: true }, true)).toBe("settings.wallets.removeWatchOnlyQuestion");
    expect(removeQuestionKey({ ...row, trezor: true }, true)).toBe("settings.wallets.removeTrezorQuestion");
  });

  it("no text about deleting names an export for Dash Core as a way back: DashPay opens only some of them", () => {
    const { wallets, security } = en.settings;
    const ways = Object.entries({ ...wallets, ...security, ...en.dex.unfinished }).filter(([key]) => /^remove.*Question|^removeFunded|^wipe.*Message|^needs/.test(key));
    expect(ways.length).toBeGreaterThan(20);
    for (const [key, text] of [...ways, ["keysOnly", en.settings.backups.keysOnly] as const]) expect(text, key).not.toMatch(/export/i);
    for (const { tag, overrides } of TRANSLATED)
      for (const [key, text] of Object.entries(overrides))
        if (/^(settings\.(wallets\.remove|security\.wipe\w*Message|backups\.keysOnly$)|dex\.unfinished\.needs)/.test(key)) expect(JSON.stringify(text), `${tag} ${key}`).not.toContain("Dash Core");
  });

  it("Q-PURGE: the question no longer says a removal deletes a pending shielded record", () => {
    // A wallet holding a shielded payment is not removed at all (the refusals below).
    expect(WalletsText.removeQuestion({ name: "Main", watchOnly: false, hasMnemonic: true, legacyIssued: false })).not.toMatch(/shielded/i);
    expect(WalletsText.removeQuestion({ name: "Watcher", watchOnly: true, hasMnemonic: false, legacyIssued: false })).not.toMatch(/shielded/i);
  });

  const HELD = {
    inFlight: "A Shielded payment from this wallet is still going through, so nothing was removed. Try again once it's confirmed.",
    carriedOver:
      "An earlier Shielded payment from this wallet hasn't settled, so nothing was removed. You can keep using this wallet.",
  } as const;

  for (const reason of ["inFlight", "carriedOver"] as const) {
    it(`Q-PURGE: a removal refused (${reason}) says why, and removes nothing`, async () => {
      fixture.world.settings.removeRefusal = reason;
      const model = new RemoveWalletModel(b, B);
      await model.load();
      await model.remove(PASS);
      expect(model.step).toBe("held");
      expect(model.held).toBe(HELD[reason]);
      expect(model.error).toBeNull();
      expect(model.busy).toBe(false);
      expect(WalletsText.removeHeldTitle).toBe("This wallet can't be removed yet");
      expect(fixture.calls).toContain("remove_wallet");
      expect(fixture.calls).toContain("revoke_grant");
      expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A, B]);
      expect([...fixture.world.lock.walletsWithSecrets].sort()).toEqual([A, B].sort());
      expect(fixture.world.wallets).toHaveLength(2);
      // Once the payment is settled the removal goes through.
      fixture.world.settings.removeRefusal = null;
      const again = new RemoveWalletModel(b, B);
      await again.load();
      await again.remove(PASS);
      expect(again.step).toBe("done");
      expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A]);
    });
  }

  it("Q-PURGE: a refusal without a reason (the last check, the keys already deleted) says so", async () => {
    fixture.world.settings.removeRefusal = "keysRemoved";
    const model = new RemoveWalletModel(b, B);
    await model.load();
    await model.remove(PASS);
    expect(model.step).toBe("held");
    expect(model.held).toBe(
      "The keys were removed. The wallet stays listed until a Shielded payment from it settles. Try again later.",
    );
    expect((await b.walletLoadStates()).map((w) => w.walletId)).toEqual([A, B]);
  });

  it("IOS110_anUnencryptedVaultRemovesWithoutAPassphrase", async () => {
    install("unencrypted");
    const model = new RemoveWalletModel(b, A);
    await model.load();
    expect(model.encrypted).toBe(false);
    await model.remove("");
    expect(model.step).toBe("done");
    expect(fixture.world.wallets).toEqual([]);
  });

  it("IOS110_removingWalletPurgesOnlyItsLocalNotesAndMetadata", async () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      get length() {
        return store.size;
      },
      key: (i: number) => [...store.keys()][i] ?? null,
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
    localStorage.setItem(`dashpay.tx-note.${B}.tx-b`, "Remove me");
    localStorage.setItem(`dashpay.tx-note.${A}.tx-a`, "Keep me");
    noteFunded(B, 1000);
    noteFunded(A, 2000);
    localStorage.setItem(`dashpay.coinjoin.explainer.seen:${B}`, "1");
    localStorage.setItem("dashpay.last-wallet:testnet", B);

    const model = new RemoveWalletModel(b, B);
    await model.load();
    await model.remove(PASS);
    expect(model.step).toBe("done");
    expect(legacyNote(B, "tx-b")).toBeNull();
    expect(legacyNote(A, "tx-a")).toBe("Keep me");
    expect(JSON.parse(store.get("dashwallet.backup-reminders") ?? "{}")).toEqual({ [A]: { fundedAt: 2000 } });
    expect(store.has(`dashpay.coinjoin.explainer.seen:${B}`)).toBe(false);
    expect(store.has("dashpay.last-wallet:testnet")).toBe(false);
  });
});

describe("accounts", () => {
  beforeEach(() => install("accounts"));
  const nested = async () => {
    const model = new WalletsModel(b);
    await model.load();
    const wallet = model.rows.find((r) => model.rows.some((a) => a.account?.walletId === r.walletId))!;
    return { model, wallet, accounts: model.rows.filter((r) => r.account?.walletId === wallet.walletId) };
  };

  it("only a wallet with its recovery phrase here, and no account, can have accounts", async () => {
    const { wallet, accounts } = await nested();
    expect(canHaveAccounts(wallet)).toBe(true);
    for (const a of accounts) expect(canHaveAccounts(a)).toBe(false);
    expect(canHaveAccounts({ ...wallet, loaded: false })).toBe(false);
    expect(canHaveAccounts({ ...wallet, canHaveAccounts: false })).toBe(false);
  });

  it("adds the next one and says in words when the last ones are still empty", async () => {
    const { wallet, accounts } = await nested();
    const before = accounts.length;
    const model = new AddAccountModel(b);
    await model.add(wallet.walletId, " Trips ");
    expect(model.error).toBeNull();
    const after = (await nested()).accounts;
    expect(after).toHaveLength(before + 1);
    expect(after.find((a) => a.walletId === model.added)?.customName).toBe("Trips");
    for (let i = 0; i < 5; i++) await model.add(wallet.walletId, "");
    expect(model.error).toBe(t("accounts.add.empty"));
  });

  it("says to wait, not that they are empty, while the last ones aren't synced", async () => {
    const { wallet } = await nested();
    const model = new AddAccountModel({ addAccount: () => Promise.reject(appError("accounts_not_synced")) });
    await model.add(wallet.walletId, "");
    expect(model.error).toBe(t("accounts.add.notSynced"));
  });

  it("a wallet is removed with its accounts, closed ones too, and its own account alone", async () => {
    const { model, wallet, accounts } = await nested();
    await model.close(accounts[0].walletId);
    const rows = (await nested()).accounts;
    const opened = vi.spyOn(b, "loadWallet");
    const remove = new RemoveWalletModel(b, wallet.walletId, true, rows);
    await remove.load();
    await remove.remove(PASS);
    expect(opened).toHaveBeenCalledWith(accounts[0].walletId);
    expect(remove.step).toBe("done");
    const left = new WalletsModel(b);
    await left.load();
    expect(left.rows.filter((r) => r.walletId === wallet.walletId || r.account?.walletId === wallet.walletId)).toEqual([]);

    install("accounts");
    const one = await nested();
    const alone = new RemoveWalletModel(b, one.accounts[0].walletId);
    await alone.load();
    await alone.remove(PASS);
    expect(alone.step).toBe("done");
    expect((await nested()).accounts).toHaveLength(one.accounts.length - 1);
  });

  it("removes nothing when an account appeared while the sheet was open", async () => {
    const { wallet, accounts } = await nested();
    const remove = new RemoveWalletModel(b, wallet.walletId, true, accounts.slice(1));
    await remove.load();
    await remove.remove(PASS);
    expect(remove.step).toBe("confirm");
    expect(remove.error).toBe(t("accounts.remove.changed"));
    expect((await nested()).accounts).toHaveLength(accounts.length);
  });

  it("counts a wallet's accounts as gone with it when asking what stays open", async () => {
    const { model, wallet, accounts } = await nested();
    const others = model.rows.filter((r) => r !== wallet && !accounts.includes(r));
    for (const o of others) await model.close(o.walletId);
    const row = (id: string) => model.rows.find((r) => r.walletId === id)!;
    expect(others.length).toBeGreaterThan(0);
    expect(model.canRemove(row(wallet.walletId))).toBe(false);
    expect(model.canRemove(row(accounts[0].walletId))).toBe(true);
  });
});

describe("watch-only and the account xpub", () => {
  it("QT114_watchOnlyWalletFromAnXpub", async () => {
    const xpub = (await b.accountXpub(A, 0)).xpub;
    const model = new WatchOnlyModel(b);
    await model.add("", "");
    expect(model.error).toBe("Paste an extended public key.");
    await model.add("xpub-garbage", "");
    expect(model.error).toBe("This is not an extended public key (tpub or xpub) of this network.");
    await model.add(`  ${xpub}\n`, " Cold storage ");
    expect(model.added).toMatchObject({ name: "Cold storage" });
    expect((await b.walletLoadStates()).find((w) => w.walletId === model.added!.walletId)).toMatchObject({ name: "Cold storage", watchOnly: true });
  });

  it("IOS111_xpubWithQRCode", async () => {
    const x = await b.accountXpub(A, 0);
    expect(x).toMatchObject({ account: 0, derivationPath: "m/44'/1'/0'" });
    expect(x.xpub.startsWith("tpub")).toBe(true);
    // The sheet's QR encodes exactly the key.
    expect((await b.qrMatrix(x.xpub)).size).toBeGreaterThan(0);
  });
});
