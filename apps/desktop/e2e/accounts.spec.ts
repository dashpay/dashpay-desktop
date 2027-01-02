import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// Accounts under a wallet (docs/design/ACCOUNTS.md): nested where wallets are listed, never added up.

const menu = (page: Page) => page.getByTestId("toolbar-wallet-menu");
const openMenu = async (page: Page) => {
  await page.getByTestId("toolbar-wallet-picker").click();
  await expect(menu(page)).toBeVisible();
};
const openWallets = async (page: Page) => {
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-wallets").click();
};

test("a wallet with one account is listed as before", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await openMenu(page);
  await expect(menu(page).getByRole("group")).toHaveCount(0);
  await expect(menu(page).getByRole("menuitemradio")).toHaveText([/^M?Main/, /Savings/]);
});

test("the switcher nests a wallet's accounts, each with its own balance", async ({ page }) => {
  await page.goto(fixtureUrl("accounts", "light"));
  await openMenu(page);
  const group = menu(page).getByRole("group", { name: "Wallet 1" });
  const accounts = group.getByRole("menuitemradio");
  await expect(accounts).toHaveCount(3);
  await expect(accounts.nth(0)).toContainText("Account 1");
  await expect(accounts.nth(1)).toContainText("Work");
  await expect(accounts.nth(1).getByTestId("toolbar-wallet-balance")).toContainText("4.2");
  await expect(accounts.nth(2)).toContainText("Account 3");
  await expect(menu(page).getByRole("menuitemradio")).toHaveCount(4);
  await accounts.nth(1).click();
  await expect(page.getByTestId("toolbar-wallet-picker")).toContainText("Work");
  await openMenu(page);
  await accounts.nth(0).click();
  await expect(page.getByTestId("toolbar-wallet-picker")).toContainText("Wallet 1 · Account 1");
});

test("the menu counts what Home counts: Dash on its way to Shielded too", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-spends-off-pending", "light"));
  const hero = page.getByTestId("hero-amount");
  await expect(hero).not.toHaveAttribute("data-settling");
  const home = (await hero.innerText()).match(/[\d.,]+/)![0];
  await openMenu(page);
  await expect(menu(page).getByTestId("toolbar-wallet-balance")).toContainText(home);
});

test("a watch-only wallet has its balance in the menu", async ({ page }) => {
  await page.goto(fixtureUrl("watch-only", "light"));
  await openMenu(page);
  await expect(menu(page).getByTestId("toolbar-wallet-balance").first()).toBeVisible();
});

test("Add account adds one to the wallet shown and switches to it", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await openWallets(page);
  await page.getByTestId("settings-add-account").click();
  const sheet = page.getByTestId("settings-account-sheet");
  await expect(sheet).toContainText("the same recovery phrase");
  await expect(sheet).toContainText("Other wallet apps show only the first account");
  await sheet.getByTestId("settings-account-name").fill("Work");
  await sheet.getByTestId("settings-account-add").click();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("settings-wallets-notice")).toContainText("Work was added");
  await expect(page.getByTestId("toolbar-wallet-picker")).toContainText("Work");
  await expect(page.locator(".settings-wallet-group")).toHaveCount(1);
});

test("a fourth empty account is refused in words", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await openWallets(page);
  for (let i = 0; i < 3; i++) {
    await page.getByTestId("settings-add-account").click();
    await page.getByTestId("settings-account-add").click();
    await expect(page.getByTestId("settings-account-sheet")).toHaveCount(0);
  }
  await page.getByTestId("settings-add-account").click();
  await page.getByTestId("settings-account-add").click();
  await expect(page.getByTestId("settings-account-error")).toContainText("has a confirmed payment or a username yet");
});

test("a restored wallet says how its earlier accounts come back", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await expect(page.getByTestId("toolbar-wallet-picker")).toBeVisible();
  await page.evaluate(() => {
    const first = window.__dwFixture!.world.wallets[0];
    first.summary = { ...first.summary, restored: true };
  });
  await openWallets(page);
  await expect(page.locator('[data-testid^="settings-wallet-"][data-testid$="-restored"]')).toHaveCount(1);
  await expect(page.getByText("Accounts this wallet had before don't come back by themselves.")).toBeVisible();
  await page.getByTestId("settings-add-account").click();
  await expect(page.getByTestId("settings-account-earlier")).toBeVisible();
  await page.getByTestId("settings-account-wallet").selectOption({ index: 1 });
  await expect(page.getByTestId("settings-account-earlier")).toHaveCount(0);
});

test("a watch-only or hardware wallet has no accounts to add", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await expect(page.getByTestId("toolbar-wallet-picker")).toBeVisible();
  await page.evaluate(() => {
    for (const w of window.__dwFixture!.world.wallets) w.summary = { ...w.summary, watchOnly: true, hasMnemonic: false };
  });
  await openWallets(page);
  await expect(page.getByTestId("settings-add-watch-only")).toBeVisible();
  await expect(page.getByTestId("settings-add-account")).toHaveCount(0);
});

test("removing a wallet names its accounts with their balances", async ({ page }) => {
  await page.goto(fixtureUrl("accounts", "light"));
  await openWallets(page);
  await page.getByTestId("settings-group-a1a1a1a1-remove").click();
  const list = page.getByTestId("settings-remove-accounts").getByRole("listitem");
  await expect(list).toHaveCount(3);
  await expect(list.nth(0)).toContainText("Account 1");
  await expect(list.nth(0)).toContainText("30.39");
  await expect(list.nth(1)).toContainText("Work");
  await expect(list.nth(1)).toContainText("4.2");
  await expect(list.nth(2)).toContainText("Account 3");
});

test("an account's recovery phrase is its wallet's", async ({ page }) => {
  await page.goto(fixtureUrl("accounts", "light"));
  await openWallets(page);
  await expect(page.getByTestId("settings-wallet-01aca1a1-phrase")).toHaveCount(0);
  await page.getByTestId("settings-group-a1a1a1a1-phrase").click();
  await expect(page.getByTestId("recovery-of")).toHaveText("Wallet 1");
  await expect(page.getByTestId("recovery-accounts")).toContainText("every account of Wallet 1");
});

test("sending to an account of the same wallet says that a public payment ties them together", async ({ page }) => {
  await page.goto(fixtureUrl("accounts", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-wallets").click();
  const rows = page.getByRole("group", { name: "My wallets" }).getByTestId("pay-wallet-row");
  await expect(rows).toHaveText([/Work/, /Wallet 1 · Account 3/, /Savings/]);
  await rows.nth(1).click();
  await expect(page.getByText("Both accounts are yours.")).toBeVisible();
  await page.getByTestId("pay-wallet-change").click();
  await page.getByTestId("pay-wallets").click();
  await rows.nth(2).click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await expect(page.getByText("Both accounts are yours.")).toHaveCount(0);
});

if (process.env.CI && process.env.DW_VISUAL) {
  for (const theme of ["light", "dark"] as const) {
    test(`shots ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("accounts", theme));
      await openMenu(page);
      await expect(menu(page).getByTestId("toolbar-wallet-balance")).toHaveCount(4);
      await page.screenshot({ path: `.e2e-cache/shots/accounts-menu-${theme}.png` });
      await page.keyboard.press("Escape");
      await openWallets(page);
      await page.screenshot({ path: `.e2e-cache/shots/accounts-settings-${theme}.png`, fullPage: true });
      await page.getByTestId("settings-group-a1a1a1a1-remove").click();
      await expect(page.getByTestId("settings-remove-accounts")).toBeVisible();
      await page.screenshot({ path: `.e2e-cache/shots/accounts-remove-${theme}.png` });
      await page.keyboard.press("Escape");
      await page.getByTestId("settings-add-account").click();
      await page.screenshot({ path: `.e2e-cache/shots/accounts-add-${theme}.png` });
    });
  }
}
