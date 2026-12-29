import { expect, test, type Page } from "./base";
import { byLength, CLASSES, expectFits, fit, LANGS, rowAs, taxLabel, type Fit, type TaxClass } from "../taxFit";
import { openActivity, openPhone, settle } from "./phone";

// The tax category labels in every language on a phone at 360 × 640 and 390 × 844, text ×1.0 and ×1.3: the filter
// sheet's choices, the active chip with the longest category, a transaction's picker with each category as its
// "Automatic (…)", and its menu. Each is drawn in as many lines as English draws it and nothing of it is cut.

test.describe.configure({ timeout: 180_000 });

async function measure(page: Page, lang: string): Promise<Record<string, Fit>> {
  const got: Record<string, Fit> = {};
  await openActivity(page);
  await page.getByTestId("tx-filter-open").tap();
  await page.getByTestId("tx-filter-sheet").waitFor();
  await settle(page);
  const more = page.getByTestId("tx-filter-more");
  if ((await more.getAttribute("aria-expanded")) !== "true") await more.tap();
  await settle(page);
  for (const id of ["all", ...CLASSES]) {
    const label = page.locator(`label.filter-sheet-option:has([data-testid="tx-filter-tax-${id}"]) > span`);
    await label.scrollIntoViewIfNeeded();
    got[`filter:${id}`] = await fit(label);
  }
  const longest = byLength(lang)[0];
  await page.getByTestId(`tx-filter-tax-${longest}`).check();
  await page.getByTestId("tx-filter-done").tap();
  await expect(page.getByTestId("tx-filter-sheet")).toHaveCount(0);
  const chip = page.getByTestId("tx-active-tax").locator(".active-filter-label");
  await expect(chip).toHaveText(taxLabel(lang, longest));
  got.chip = await fit(chip);
  await page.getByTestId("tx-active-tax").tap();
  await expect(page.getByTestId("tx-active-tax")).toHaveCount(0);

  const trigger = page.getByTestId("tx-tax-select");
  for (const c of CLASSES) {
    const txid = await rowAs(page, ".tx-row", c);
    await settle(page);
    await page.locator(`.tx-row[data-txid="${txid}"]`).first().tap();
    await page.getByTestId("tx-detail").waitFor();
    await trigger.scrollIntoViewIfNeeded();
    await settle(page);
    const value = trigger.locator(".select-trigger-value");
    await expect(value).toContainText(taxLabel(lang, c));
    got[`picker:${c}`] = await fit(value);
    if (c !== CLASSES.at(-1)) {
      await page.getByTestId("tx-detail").locator(".sheet-close").tap();
      await expect(page.getByTestId("tx-detail")).toHaveCount(0);
    }
  }
  await trigger.tap();
  const options = page.getByTestId("tx-tax-select-menu").locator('[role="option"]');
  await expect(options).toHaveCount(5);
  await settle(page);
  for (let i = 0; i < 5; i++) got[`menu:${i}`] = await fit(options.nth(i));
  await page.keyboard.press("Escape");
  return got;
}

const SIZES = [
  { width: 360, height: 640, scale: 1 },
  { width: 390, height: 844, scale: 1 },
  { width: 360, height: 640, scale: 1.3 },
];

for (const { width, height, scale } of SIZES)
  for (const theme of ["light", "dark"] as const)
    for (const lang of LANGS)
      test(`tax category labels, ${lang}, ${width}×${height} ×${scale}, ${theme}: one line where English is, nothing cut`, async ({ page }, info) => {
        test.skip(info.project.name !== "iphone-webkit", "measured on iPhone WebKit");
        await page.setViewportSize({ width, height });
        await openPhone(page, "funded", theme, `&lang=en&textScale=${scale}`);
        const english = await measure(page, "en");
        await openPhone(page, "funded", theme, `&lang=${lang}&textScale=${scale}`);
        expectFits(lang, await measure(page, lang), english);
      });

// A save that fails: its line keeps the row's gap above it, beside or under, as the label and note rows do.
const FAILED: { lang: string; width: number; c: TaxClass; form: "beside" | "under" }[] = [
  { lang: "en", width: 390, c: "income", form: "beside" },
  { lang: "en", width: 360, c: "transferOut", form: "under" },
  { lang: "ja", width: 360, c: "transferOut", form: "beside" },
  { lang: "de", width: 360, c: "transferIn", form: "under" },
];

for (const { lang, width, c, form } of FAILED)
  test(`a failed tax category save, ${lang}, ${width} ×1, ${form}: its line sits a row gap below, whole`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "measured on iPhone WebKit");
    await page.setViewportSize({ width, height: width === 390 ? 844 : 640 });
    await openPhone(page, "funded", "light", `&lang=${lang}&fail=set_tx_tax_category:notDispatched`);
    await openActivity(page);
    const txid = await rowAs(page, ".tx-row", c);
    await settle(page);
    await page.locator(`.tx-row[data-txid="${txid}"]`).first().tap();
    const row = page.getByTestId("tx-detail-tax");
    await row.scrollIntoViewIfNeeded();
    await page.getByTestId("tx-tax-select").tap();
    await page.getByTestId("tx-tax-select-expense").tap();
    const error = row.locator(".field-error");
    await expect(error).toBeVisible();
    await settle(page);
    const got = await row.evaluate((el) => {
      const box = (s: string) => el.querySelector(s)!.getBoundingClientRect();
      const label = box(":scope > label");
      const menu = box(".tx-tax-menu");
      return {
        under: menu.top >= label.bottom - 0.5,
        gap: box(".field-error").top - Math.max(label.bottom, menu.bottom),
        space: parseFloat(getComputedStyle(el).getPropertyValue("--dw-space-xs")),
      };
    });
    expect(got.under).toBe(form === "under");
    expect(got.gap).toBeCloseTo(got.space, 0);
    expect((await fit(error)).cut).toBe(false);
  });
