import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady } from "../helpers";

async function open(page: Page) {
  await page.goto(fixtureUrl("dashpay-history-contacts", "light"));
  await page.getByTestId("hero").waitFor();
  await fontsReady(page);
}

test("phone Home discreet history keeps rows, amounts masked and geometry stable", async ({ page }) => {
  await open(page);
  const rows = page.getByTestId("page-home").locator("button.tx-row");
  const count = await rows.count();
  const before = await rows.evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return [r.top, r.height]; }));
  await page.getByTestId("compact-discreet").tap();
  await expect(page.getByTestId("overview-group-0")).toBeVisible();
  await expect(rows).toHaveCount(count);
  const after = await rows.evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return [r.top, r.height]; }));
  expect(after).toEqual(before);
  await expect(rows.locator(".tx-row-amount")).toHaveText(Array(count).fill("#.##"));
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
  await rows.first().tap();
  await expect(page.getByTestId("tx-detail")).toBeVisible();
});

test("phone Home discreet history keeps See all usable", async ({ page }) => {
  await open(page);
  await page.getByTestId("compact-discreet").tap();
  await page.getByTestId("history-see-all").tap();
  await expect(page.getByTestId("page-activity")).toBeVisible();
});
