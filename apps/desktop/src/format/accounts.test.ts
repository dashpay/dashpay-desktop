import { afterEach, describe, expect, it } from "vitest";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { loadLanguage } from "../i18n";
import { accountLetters, accountName, groupName, phraseWallet, shownName, walletGroups } from "./accounts";

const wallet = (walletId: string, over: Partial<Parameters<typeof accountName>[0]> = {}) => ({ walletId, name: "Wallet 1", customName: null, dpnsUsername: null, account: null, ...over });
const account = (walletId: string, of: string, index: number, over: Partial<Parameters<typeof accountName>[0]> = {}) => wallet(walletId, { name: `Account ${index + 1}`, account: { walletId: of, index, walletName: "Wallet 1" }, ...over });

describe("walletGroups", () => {
  it("nests accounts by number under their wallet, and keeps the wallets' order", () => {
    const all = [account("a3", "a", 3), wallet("b"), wallet("a"), account("a1", "a", 1)];
    expect(walletGroups(all).map((g) => [g.wallet.walletId, g.accounts.map((w) => w.walletId)])).toEqual([
      ["b", ["b"]],
      ["a", ["a", "a1", "a3"]],
    ]);
  });

  it("shows an account whose wallet isn't listed on its own, never leaves it out", () => {
    const all = [account("x1", "gone", 1), wallet("b")];
    expect(walletGroups(all).map((g) => g.wallet.walletId)).toEqual(["x1", "b"]);
  });
});

describe("names", () => {
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  it("numbers an account in the app's language wherever it is named", async () => {
    ui.set({ prefs: { ...DEFAULT_PREFS, language: "de" } });
    await loadLanguage();
    const second = account("a1", "a", 1);
    expect(accountName(second)).toBe("Konto 2");
    expect(shownName(second, [second])).toBe("Wallet 1 · Konto 2");
    expect(accountLetters(second, shownName(second, [second]))).toBe("2");
  });

  it("gives the wallet the user's name and its first account the username", () => {
    const first = wallet("a", { customName: "Savings", dpnsUsername: "ada" });
    expect(groupName(first)).toBe("Savings");
    expect(accountName(first)).toBe("ada.dash");
    expect(accountName({ ...first, dpnsUsername: null })).toBe("Account 1");
    expect(accountName(account("a1", "a", 1, { customName: "Work", dpnsUsername: "ada2" }))).toBe("Work");
    expect(accountName(account("a1", "a", 1))).toBe("Account 2");
  });

  it("names the wallet with the account only where there are several", () => {
    const first = wallet("a", { customName: "Savings" });
    expect(shownName(first, [first])).toBe("Savings");
    expect(shownName(first, [first, account("a1", "a", 1)])).toBe("Savings · Account 1");
    expect(shownName(account("a1", "a", 1), [first])).toBe("Wallet 1 · Account 2");
    expect(shownName(first, [first, account("a1", "a", 1)], "ada")).toBe("ada.dash");
  });

  it("marks an account without a name by its number", () => {
    expect(accountLetters(wallet("a"), "Account 1")).toBe("1");
    expect(accountLetters(account("a11", "a", 11), "Account 12")).toBe("12");
    expect(accountLetters(account("a1", "a", 1, { customName: "Work" }), "Work")).toBe("W");
  });

  it("finds the phrase of an account in its wallet", () => {
    expect(phraseWallet(account("a1", "a", 1))).toBe("a");
    expect(phraseWallet(wallet("a"))).toBe("a");
  });
});
