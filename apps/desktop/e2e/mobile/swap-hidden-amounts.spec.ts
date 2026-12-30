import { amountsOn, expectSwapPagesHidden, FROM, PAGE_GROUPS, seedSwaps, SWAPS, TO } from "../hiddenSwaps";
import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";

// With balances hidden a swap's amounts are hidden wherever they show, as every other amount is.
const MASK = "••••";

async function open(page: Page) {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await seedSwaps(page);
}

async function openSwaps(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await expect(page.locator(".dex-order-row")).toHaveCount(SWAPS.length);
}

for (const { swaps, name } of PAGE_GROUPS) {
  test(`hidden balances hide the amounts under Recent swaps and on a swap's page, except what a purchase still has to send: ${name}`, async ({ page }) => {
    await open(page);
    await page.getByTestId("compact-discreet").tap();
    await openSwaps(page);
    await expect(page.locator(".dex-order-row", { hasText: MASK })).toHaveCount(SWAPS.length);
    expect(await amountsOn(page)).toEqual([]);
    await expectSwapPagesHidden(page, MASK, swaps);
  });
}

test("shown balances show the amounts under Recent swaps", async ({ page }) => {
  await open(page);
  await openSwaps(page);
  expect(await amountsOn(page)).toEqual([FROM, ...TO]);
});

test("hidden balances hide a swap's amount on Home, in Activity and in its transaction's details", async ({ page }) => {
  await open(page);
  await expect(page.locator("button.tx-row", { hasText: TO[0] })).toBeVisible();
  await page.getByTestId("compact-discreet").tap();
  await expect(page.locator(".page-overview button.tx-row", { hasText: `Swap DASH → ${MASK} BTC` })).toBeVisible();
  await expect.poll(() => amountsOn(page)).toEqual([]);
  await page.getByTestId("tab-activity").tap();
  const row = page.locator("button.tx-row", { hasText: `Swap DASH → ${MASK} BTC` });
  await expect(row).toBeVisible();
  expect(await amountsOn(page)).toEqual([]);
  await row.tap();
  await expect(page.getByTestId("tx-detail-swap")).toContainText(`${MASK} DASH → ${MASK} BTC`);
  await expect(page.getByTestId("tx-detail-title")).toHaveText(`Swap DASH → ${MASK} BTC`);
  expect(await amountsOn(page)).toEqual([]);
});
