import { expect, test } from "./base";
import { horizontalOverflow, openPhone, settle } from "./phone";

// Accounts under a wallet on a phone (docs/design/ACCOUNTS.md): the switcher's sheet nests them, each row still a
// whole tap target with its own balance.

test("the switcher nests a wallet's accounts and switches to one", async ({ page }) => {
  await openPhone(page, "accounts");
  await page.getByTestId("toolbar-wallet-picker").tap();
  const menu = page.getByTestId("toolbar-wallet-menu");
  const accounts = menu.getByRole("group", { name: "Wallet 1" }).getByRole("menuitemradio");
  await expect(accounts).toHaveCount(3);
  await expect(accounts.nth(1)).toContainText("Work");
  await expect(accounts.nth(1)).toContainText("4.2");
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
  for (const row of await accounts.all()) expect((await row.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  if (process.env.DW_VISUAL) await page.screenshot({ path: `.e2e-cache/shots/phone-menu-${test.info().project.name}.png` });
  await accounts.nth(1).tap();
  await expect(menu).toHaveCount(0);
  await expect(page.getByTestId("toolbar-wallet-picker")).toContainText("Work");
});

test("Settings ▸ Wallets lists the wallet, then each account", async ({ page }) => {
  await openPhone(page, "accounts");
  await page.getByTestId("toolbar-wallet-picker").tap();
  await page.getByTestId("toolbar-menu-manage-wallets").tap();
  await expect(page.getByTestId("settings-group-a1a1a1a1-phrase")).toBeVisible();
  await expect(page.getByTestId("settings-wallet-01aca1a1-balance")).toContainText("4.2");
  await expect(page.getByTestId("settings-wallet-01aca1a1-remove")).toContainText("Remove account");
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
  if (process.env.DW_VISUAL) await page.screenshot({ path: `.e2e-cache/shots/phone-settings-${test.info().project.name}.png` });
  await page.getByTestId("settings-add-account").tap();
  await expect(page.getByRole("dialog", { name: "Add account" })).toBeVisible();
  await settle(page);
  if (process.env.DW_VISUAL) await page.screenshot({ path: `.e2e-cache/shots/phone-add-${test.info().project.name}.png` });
});
