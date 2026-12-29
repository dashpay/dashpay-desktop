import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady } from "./helpers";

async function open(page: Page) {
  await page.goto(fixtureUrl("dashpay-history-contacts", "light"));
  await page.getByTestId("hero").waitFor();
  await fontsReady(page);
}

async function toggleHidden(page: Page) {
  await page.getByTestId("hero-amount").click();
  await expect(page.getByTestId("hero-amount")).toContainText("#.##");
  await expect(page.getByTestId("overview-group-0")).toBeVisible();
}

test("Home discreet history keeps rows and geometry while removing sensitive content", async ({ page }) => {
  await open(page);
  const rows = page.getByTestId("page-home").locator("button.tx-row");
  const count = await rows.count();
  const before = await rows.evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return [r.top, r.height]; }));
  const clear = await page.getByTestId("page-home").innerText();
  await toggleHidden(page);
  await expect(rows).toHaveCount(count);
  const after = await rows.evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return [r.top, r.height]; }));
  expect(after).toEqual(before);
  for (const value of ["Bob Builder", "@bob", "Coffee refund", "Marta", "@marta"]) {
    if (clear.includes(value)) expect(await page.getByTestId("page-home").innerText()).not.toContain(value);
  }
  for (const row of await rows.all()) {
    await expect(row).toHaveAttribute("data-txid");
    await expect(row.locator(".tx-row-amount")).toHaveText("#.##");
  }
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
});

test("Home discreet history keeps filter, See all and row activation usable", async ({ page }) => {
  await open(page);
  await toggleHidden(page);
  await page.getByTestId("history-see-all").click();
  await expect(page.getByTestId("page-activity")).toBeVisible();
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("overview-group-0").waitFor();
  await page.getByRole("button", { name: "Filter", exact: true }).click();
  await expect(page.getByTestId("tx-filter-bar")).toBeVisible();
  await page.getByTestId("overview-group-0").locator(".tx-row").first().click();
  await expect(page.getByTestId("tx-detail")).toBeVisible();
});
