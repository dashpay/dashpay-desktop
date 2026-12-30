import { expect, test } from "@playwright/test";
import { giveAways, openGroups, openHome, places, SCENARIOS } from "./hiddenHistory";

for (const scenario of SCENARIOS)
  test(`hidden balances: Home lists the same payments in place, without an amount or a name (${scenario})`, async ({ page }) => {
    const errors = await openHome(page, scenario);
    const shown = await places(page);
    expect(shown.length).toBeGreaterThan(0);
    expect(await giveAways(page)).not.toEqual([]);
    await page.getByTestId("toolbar-discreet").click();
    await expect(page.getByTestId("hero-amount")).toContainText("#.##");
    expect(await giveAways(page)).toEqual([]);
    expect(await places(page)).toEqual(shown);
    await openGroups(page);
    expect(await giveAways(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

test("hidden balances: a row says what kind of payment it is and opens its own details", async ({ page }) => {
  await openHome(page, "dashpay-history-contacts");
  await page.getByTestId("toolbar-discreet").click();
  const row = page.locator(".page-overview button.tx-row").first();
  await expect(row.locator(".tx-row-title")).toHaveText("Received");
  await row.click();
  await expect(page.getByTestId("tx-detail-contact")).toContainText("Marta");
  await expect(page.getByTestId("tx-detail-amount")).toContainText("#.##");
});

test("hidden balances: See all leads to Activity, and the strip of frequent contacts stays away", async ({ page }) => {
  await openHome(page, "dashpay-history-contacts");
  await expect(page.getByTestId("home-frequent")).toBeVisible();
  await page.getByTestId("toolbar-discreet").click();
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
  await page.getByTestId("see-all").getByRole("button").click();
  await expect(page.getByTestId("page-activity")).toBeVisible();
});
