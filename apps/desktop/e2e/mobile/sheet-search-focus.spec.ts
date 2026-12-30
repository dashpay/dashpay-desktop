import { expect, test, type Locator } from "./base";
import { THEMES } from "../helpers";
import { fromMore, openActivity, openPhone, settle, tab } from "./phone";
import { osOf } from "./sheetGeometry";

type RingMetrics = {
  dataInput: string | null;
  outlineStyle: string;
  outlineWidth: number;
  outlineOffset: number;
  topClearance: number;
};

async function ringInSheet(sheet: Locator, controlSelector: string): Promise<RingMetrics> {
  return sheet.evaluate((panel, sel) => {
    const body = panel.querySelector<HTMLElement>(":scope > .sheet-body")!;
    const ctrl = panel.querySelector<HTMLElement>(sel)!;
    const br = body.getBoundingClientRect();
    const cr = ctrl.getBoundingClientRect();
    const cs = getComputedStyle(ctrl);
    const outlineWidth = cs.outlineStyle === "none" ? 0 : parseFloat(cs.outlineWidth);
    const outlineOffset = cs.outlineStyle === "none" ? 0 : parseFloat(cs.outlineOffset);
    return {
      dataInput: document.documentElement.dataset.input ?? null,
      outlineStyle: cs.outlineStyle,
      outlineWidth,
      outlineOffset,
      topClearance: Math.round((cr.top - outlineWidth - outlineOffset - br.top) * 10) / 10,
    };
  }, controlSelector);
}

async function outlineStyleOf(locator: Locator): Promise<string> {
  return locator.evaluate((el) => getComputedStyle(el).outlineStyle);
}

async function tabTo(page: import("@playwright/test").Page, target: Locator) {
  for (let i = 0; i < 10; i++) {
    await page.keyboard.press("Tab");
    if (await target.evaluate((el) => el === document.activeElement)) return;
  }
  await expect(target).toBeFocused();
}

for (const theme of THEMES) {
  test(`Swap coin picker sheet draws no ring on touch and keeps its keyboard focus ring unclipped (${theme})`, async ({ page }, info) => {
    await openPhone(page, "funded", theme, "&network=mainnet", osOf(info));
    await fromMore(page, "swap");
    await page.getByTestId("dex-start-sell").tap();
    await page.getByTestId("dex-asset-fold").tap();
    const sheet = page.getByTestId("dex-asset-fold-sheet");
    await sheet.waitFor();
    await settle(page);

    const input = sheet.getByLabel("Search coins");
    await input.tap();
    await expect(input).toBeFocused();
    const touch = await ringInSheet(sheet, ".search-field");
    expect(touch.dataInput).toBe("touch");
    expect(touch.outlineStyle).toBe("none");

    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    await expect(input).toBeFocused();
    const kb = await ringInSheet(sheet, ".search-field");
    expect(kb.dataInput).toBe("keyboard");
    expect(kb.outlineStyle).not.toBe("none");
    expect(kb.outlineWidth).toBeGreaterThan(0);
    expect(kb.topClearance, JSON.stringify(kb)).toBeGreaterThanOrEqual(0);
  });
}

test("Local currency sticky search sheet keeps its keyboard focus ring unclipped at top and when scrolled", async ({ page }, info) => {
  await openPhone(page, "fiat", "light", "", osOf(info));
  await fromMore(page, "settings-currency");
  await page.getByTestId("settings-currency-fold").tap();
  const sheet = page.getByTestId("settings-currency-fold-sheet");
  await sheet.waitFor();
  await settle(page);

  const input = sheet.locator(".ph-search-field");
  await input.tap();
  await expect(input).toBeFocused();
  const touch = await ringInSheet(sheet, ".ph-search-field");
  expect(touch.dataInput).toBe("touch");
  expect(touch.outlineStyle).toBe("none");

  await page.keyboard.press("Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(input).toBeFocused();
  const atTop = await ringInSheet(sheet, ".ph-search-field");
  expect(atTop.dataInput).toBe("keyboard");
  expect(atTop.outlineStyle).not.toBe("none");
  expect(atTop.topClearance, JSON.stringify(atTop)).toBeGreaterThanOrEqual(0);

  await sheet.locator(":scope > .sheet-body").evaluate((el) => {
    el.scrollTop = 120;
  });
  await settle(page);
  const scrolled = await ringInSheet(sheet, ".ph-search-field");
  expect(scrolled.outlineStyle).not.toBe("none");
  expect(scrolled.topClearance, JSON.stringify(scrolled)).toBeGreaterThanOrEqual(0);
});

test("Contacts search field draws no focus ring on touch and shows one for keyboard", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", osOf(info));
  await tab(page, "contacts");
  const field = page.getByTestId("contacts-search");
  await field.waitFor();
  await settle(page);

  const input = field.locator("input");
  await input.tap();
  await expect(input).toBeFocused();
  expect(await outlineStyleOf(field)).toBe("none");

  await page.keyboard.press("Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(input).toBeFocused();
  expect(await outlineStyleOf(field)).not.toBe("none");
});

test("Activity filter options draw no focus ring on touch and show one for keyboard", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", osOf(info));
  await openActivity(page);
  await page.getByTestId("tx-filter-open").tap();
  const sheet = page.getByTestId("tx-filter-sheet");
  await sheet.waitFor();
  await settle(page);

  const option = sheet.locator(".filter-sheet-option").first();
  await option.tap();
  await expect(option.locator("input")).toBeFocused();
  expect(await outlineStyleOf(option)).toBe("none");

  await page.keyboard.press("Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(option.locator("input")).toBeFocused();
  expect(await outlineStyleOf(option)).not.toBe("none");
});

test("Pay-from rows draw no focus ring on touch and show one for keyboard", async ({ page }, info) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "", osOf(info));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  // With a recipient, a tap on the balance already selected leaves the sheet open.
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("pay-from-fold").tap();
  const sheet = page.getByTestId("pay-from-fold-sheet");
  await sheet.waitFor();
  await settle(page);

  const row = sheet.locator(".pay-from-row:has(input:checked)");
  await row.tap();
  await expect(row.locator("input")).toBeFocused();
  expect(await outlineStyleOf(row)).toBe("none");

  await tabTo(page, row.locator("input"));
  expect(await outlineStyleOf(row)).not.toBe("none");
});
