import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady } from "./helpers";
import { byLength, expectFits, fit, LANGS, longestRow, taxLabel, type Fit } from "./taxFit";

// The tax category labels in every language in a 920 px window: the filter row's choice set to the longest
// category and its list, and a transaction's picker with its longest "Automatic (…)" and its menu
// (e2e/mobile/tax-labels-fit.spec.ts measures the phone).

test.describe.configure({ timeout: 180_000 });

async function measure(page: Page, lang: string): Promise<Record<string, Fit>> {
  const got: Record<string, Fit> = {};
  await page.getByTestId("sidebar-activity").click();
  await page.locator("[data-txid]").first().waitFor();
  const filter = page.getByTestId("tx-tax");
  if (!(await filter.isVisible())) await page.getByTestId("tx-filter-more").click();
  await filter.click();
  const listed = page.getByTestId("tx-tax-menu").locator('[role="option"]');
  await expect(listed).toHaveCount(6);
  for (let i = 0; i < 6; i++) got[`filter:${i}`] = await fit(listed.nth(i));
  const longest = byLength(lang)[0];
  await listed.filter({ hasText: taxLabel(lang, longest) }).first().click();
  const chosen = filter.locator(".select-trigger-value");
  await expect(chosen).toHaveText(taxLabel(lang, longest));
  got.chosen = await fit(chosen);
  await filter.click();
  await page.getByTestId("tx-tax-menu").locator('[role="option"]').first().click();

  const { txid, c } = await longestRow(page, lang, "");
  await page.locator(`[data-txid="${txid}"]`).first().click();
  const trigger = page.getByTestId("tx-tax-select");
  await trigger.scrollIntoViewIfNeeded();
  const value = trigger.locator(".select-trigger-value");
  await expect(value).toContainText(taxLabel(lang, c));
  got.picker = await fit(value);
  await trigger.click();
  const options = page.getByTestId("tx-tax-select-menu").locator('[role="option"]');
  await expect(options).toHaveCount(5);
  for (let i = 0; i < 5; i++) got[`menu:${i}`] = await fit(options.nth(i));
  await page.keyboard.press("Escape");
  return got;
}

for (const theme of ["light", "dark"] as const)
  for (const lang of LANGS)
    test(`tax category labels in a window, ${lang}, ${theme}: one line where English is, nothing cut`, async ({ page }) => {
      await page.setViewportSize({ width: 920, height: 720 });
      const open = async (tag: string) => {
        await page.goto(fixtureUrl("funded", theme, `&lang=${tag}`));
        await page.getByTestId("hero").waitFor();
        await fontsReady(page);
      };
      await open("en");
      const english = await measure(page, "en");
      await open(lang);
      expectFits(lang, await measure(page, lang), english);
    });
