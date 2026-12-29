import { expect, test } from "./base";
import { fromMore, openPhone } from "./phone";

// Who sees what sits behind an ⓘ, one tap away, not as a paragraph under the control; rows that
// only say a feature is coming are gone.

test("Settings: the price lookups' privacy is one tap away, and the switch keeps its own name", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-currency");
  const card = page.getByTestId("settings-currency");
  await expect(card).not.toContainText("rates.ctx.com");
  const on = page.getByTestId("settings-currency-on");
  await expect(on).toHaveAccessibleName("Show values");
  const before = await on.isChecked();
  await page.getByTestId("settings-currency-privacy").tap();
  await expect(page.getByTestId("settings-currency-privacy-sheet")).toContainText("rates.ctx.com");
  expect(await on.isChecked()).toBe(before);
});

test("Explore: the directory downloads unasked, and its privacy note opens from the footer's ⓘ", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "explore-spend");
  const footer = page.getByTestId("explore-footer");
  await expect(footer).toBeVisible();
  await expect(page.getByTestId("explore-agree")).toHaveCount(0);
  await expect(footer).not.toContainText("Firebase");
  await page.getByTestId("explore-privacy").tap();
  await expect(page.getByTestId("explore-privacy-sheet")).toContainText("Firebase");
});

for (const row of ["settings-about", "tools-psbt"])
  test(`no row says a feature is coming soon: ${row}`, async ({ page }) => {
    await openPhone(page);
    await fromMore(page, row);
    await page.locator("main").first().waitFor();
    await expect(page.getByText(/coming soon|not available here yet/i)).toHaveCount(0);
  });
