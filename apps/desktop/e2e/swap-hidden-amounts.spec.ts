import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { amountsOn, expectSwapPagesHidden, FROM, PAGE_GROUPS, seedSwaps, SWAPS, TO } from "./hiddenSwaps";

// With balances hidden a swap's amounts are hidden wherever they show, as every other amount is.
const MASK = "#.##";

async function open(page: Page, hidden = true) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").waitFor();
  await seedSwaps(page);
  if (hidden) await page.getByTestId("toolbar-discreet").click();
}

test("hidden balances hide the amounts under Recent swaps", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-swap").click();
  await expect(page.locator(".dex-order-row")).toHaveCount(SWAPS.length);
  await expect(page.locator(".dex-order-row", { hasText: MASK })).toHaveCount(SWAPS.length);
  expect(await amountsOn(page)).toEqual([]);
  await page.getByTestId("toolbar-discreet").click();
  await expect(page.locator(".dex-order-row", { hasText: MASK })).toHaveCount(0);
  expect(await amountsOn(page)).toEqual([FROM, ...TO]);
});

for (const { swaps, name } of PAGE_GROUPS) {
  test(`hidden balances hide the amounts on a swap's page, except what a purchase still has to send: ${name}`, async ({ page }) => {
    await open(page);
    await page.getByTestId("sidebar-swap").click();
    await expectSwapPagesHidden(page, MASK, swaps);
  });
}

test("hidden balances hide a swap's amount in Activity and in its transaction's details", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator("button.tx-row", { hasText: `Swap DASH → ${MASK} BTC` });
  await expect(row).toBeVisible();
  expect(await amountsOn(page)).toEqual([]);
  await row.click();
  await expect(page.getByTestId("tx-detail-swap")).toContainText(`${MASK} DASH → ${MASK} BTC`);
  await expect(page.getByTestId("tx-detail-title")).toHaveText(`Swap DASH → ${MASK} BTC`);
  expect(await amountsOn(page)).toEqual([]);
});

test("hidden balances hide a swap's amount in Home's history", async ({ page }) => {
  await open(page, false);
  await expect(page.locator("button.tx-row", { hasText: TO[0] })).toBeVisible();
  await page.getByTestId("toolbar-discreet").click();
  await expect(page.locator("button.tx-row", { hasText: `Swap DASH → ${MASK} BTC` })).toBeVisible();
  await expect.poll(() => amountsOn(page)).toEqual([]);
});
