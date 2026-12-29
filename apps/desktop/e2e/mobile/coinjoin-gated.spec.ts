import { expect, test, type Page } from "./base";
import { fromMore, openPhone, horizontalOverflow, settle } from "./phone";

// On a phone: Transfer offers Mixing, and Send's Advanced offers Fully mixed funds only, to a wallet that asked
// for CoinJoin (app/coinJoinAsked.ts); Restore defaults asks first, as its own text says what it ends.

async function transferTo(page: Page) {
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-to").tap();
  await expect(page.getByTestId("transfer-picker")).toBeVisible();
  return page.getByTestId("transfer-picker");
}

async function payWith(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await settle(page);
}

test("Transfer: no Mixing for a wallet that never asked for CoinJoin", async ({ page }) => {
  await openPhone(page);
  const list = await transferTo(page);
  await expect(list.getByTestId("transfer-picker-shielded").or(list.getByTestId("transfer-picker-platform")).first()).toBeVisible();
  await expect(list.getByTestId("transfer-picker-mixing")).toHaveCount(0);
});

test("Transfer: a mixing wallet keeps Mixing", async ({ page }) => {
  await openPhone(page, "coinjoin-mixing", "light", "&coinjoin=on");
  const list = await transferTo(page);
  await expect(list.getByTestId("transfer-picker-mixing")).toBeVisible();
});

test("Send ▸ Advanced: no Fully mixed funds only for a wallet that never asked for CoinJoin", async ({ page }) => {
  await openPhone(page);
  await payWith(page);
  await expect(page.getByTestId("coin-choice-any")).toBeVisible();
  await expect(page.getByTestId("coin-choice-mixed")).toHaveCount(0);
});

test("Send ▸ Advanced: a wallet holding CoinJoin coins keeps Fully mixed funds only", async ({ page }) => {
  await openPhone(page, "tools-coinjoin");
  await payWith(page);
  await expect(page.getByTestId("coin-choice-mixed")).toBeVisible();
  // Its coins on the CoinJoin account can't be picked by hand: the payment refuses them. The row says so.
  await page.getByTestId("coin-choice-selected").tap();
  const joined = page.getByTestId(/^coin-[0-9a-f]{8}-\d+$/).filter({ hasText: "CoinJoin coin" });
  await expect(joined).toHaveCount(3);
  await expect(joined.locator("input:disabled")).toHaveCount(3);
  await expect(page.getByTestId("coin-table").locator("input:enabled")).toHaveCount(5);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("Restore defaults asks first: Close keeps every setting and mixing goes on; Restore restores them", async ({ page }) => {
  await openPhone(page, "coinjoin-mixing", "light", "&coinjoin=on");
  const before = await page.evaluate(() => JSON.stringify(window.__dwFixture!.world.coinjoin.settings));
  await fromMore(page, "settings-coinjoin");
  await page.getByTestId("settings-coinjoin-restore").tap();
  const sheet = page.getByTestId("settings-coinjoin-restore-sheet");
  await expect(sheet).toContainText("Mixing stops in every wallet on this network.");
  await sheet.getByRole("button", { name: "Close", exact: true }).tap();
  await expect(sheet).toHaveCount(0);
  expect(await page.evaluate(() => JSON.stringify(window.__dwFixture!.world.coinjoin.settings))).toBe(before);
  expect(await page.evaluate(() => Object.values(window.__dwFixture!.world.coinjoin.mixers).map((m) => m.state))).toContain("mixing");
  await page.getByTestId("settings-coinjoin-restore").tap();
  await page.getByTestId("settings-coinjoin-restore-confirm").tap();
  await expect(page.getByTestId("settings-coinjoin-done")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.enabled)).toBe(false);
});
