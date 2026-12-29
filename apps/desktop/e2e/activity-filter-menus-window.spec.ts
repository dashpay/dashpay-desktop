import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady } from "./helpers";

// Activity's window filter row: the date and tax menus open inside the row at every window width the app allows,
// with the default values and with chosen ones (the trigger's width follows its value, and the row wraps), so the
// page never scrolls sideways. Each list is drawn on its final side from its first frame (components/Dropdown.tsx,
// side()). English, the two languages with the longest tax labels (fr, es), and Arabic (right to left).

test.describe.configure({ timeout: 180_000 });

const WIDTHS = [920, 1000, 1080, 1280];

async function openActivity(page: Page, lang: string) {
  await page.setViewportSize({ width: 1280, height: 760 });
  await page.goto(fixtureUrl("funded", "light", `&lang=${lang}`));
  await page.getByTestId("hero").waitFor();
  await fontsReady(page);
  await page.getByTestId("sidebar-activity").click();
  await page.locator("[data-txid]").first().waitFor();
}

async function choose(page: Page, trigger: string, value: string) {
  await page.getByTestId(trigger).click();
  await page.getByTestId(`${trigger}-menu`).locator(`[role="option"][data-value="${value}"]`).click();
  await page.getByTestId(`${trigger}-menu`).waitFor({ state: "detached" });
}

/** Each value's words, measured in its own list. */
async function values(page: Page, trigger: string) {
  await page.getByTestId(trigger).click();
  const menu = page.getByTestId(`${trigger}-menu`);
  const got = await menu.locator('[role="option"]').evaluateAll((os) =>
    os.map((o) => {
      const r = document.createRange();
      r.selectNodeContents(o.querySelector(".dropdown-option-body")!);
      return { value: o.getAttribute("data-value")!, width: r.getBoundingClientRect().width };
    }),
  );
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  return got;
}

/** Opens the menu from a click, sampling its left edge in every frame from the click on: the box against the filter
 * bar's, how far the page's scroller then scrolls sideways, and every left edge drawn. */
async function opened(page: Page, trigger: string) {
  await page.evaluate((trigger) => {
    const w = window as unknown as { __lefts: number[]; __on: boolean };
    w.__lefts = [];
    w.__on = true;
    const tick = () => {
      if (!w.__on) return;
      const menu = document.querySelector(`[data-testid="${trigger}-menu"]`);
      if (menu) w.__lefts.push(Math.round(menu.getBoundingClientRect().left));
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, trigger);
  await page.getByTestId(trigger).click();
  const menu = page.getByTestId(`${trigger}-menu`);
  await menu.waitFor();
  await page.waitForTimeout(250);
  const got = await page.evaluate((trigger) => {
    const w = window as unknown as { __lefts: number[]; __on: boolean };
    w.__on = false;
    const box = (s: string) => document.querySelector(s)!.getBoundingClientRect();
    const menu = box(`[data-testid="${trigger}-menu"]`);
    const bar = box('[data-testid="tx-filter-bar"]');
    const scroller = document.querySelector<HTMLElement>("main.page") ?? document.documentElement;
    return { pastStart: Math.round(bar.left - menu.left), pastEnd: Math.round(menu.right - bar.right), sideways: scroller.scrollWidth - scroller.clientWidth, lefts: [...new Set(w.__lefts)] };
  }, trigger);
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  return got;
}

async function expectInside(page: Page, width: number, triggers: readonly string[], state: string) {
  await page.setViewportSize({ width, height: 760 });
  for (const trigger of triggers) {
    const got = await opened(page, trigger);
    const say = `${trigger} at ${width} px, ${state}`;
    expect(got.sideways, `${say}: the page scrolls sideways`).toBe(0);
    expect(got.pastStart, `${say}: past the row's start`).toBeLessThanOrEqual(0);
    expect(got.pastEnd, `${say}: past the row's end`).toBeLessThanOrEqual(0);
    expect(got.lefts, `${say}: drawn at one place from its first frame`).toHaveLength(1);
  }
}

for (const lang of ["en", "fr", "es", "ar"])
  test(`the date and tax menus open inside Activity's filter row at 920–1280 px, ${lang}`, async ({ page }) => {
    await openActivity(page, lang);
    for (const width of WIDTHS) await expectInside(page, width, ["tx-date", "tx-tax"], "default values");
  });

// Spanish at 920 px: Tax is first on the row's second line, so a short tax value makes its trigger narrow.
for (const [date, tax] of [["thisMonth", "internal"], ["all", "expense"]] as const)
  test(`es at 920 px with date ${date} and tax ${tax}: both menus open inside the row`, async ({ page }) => {
    await openActivity(page, "es");
    await choose(page, "tx-date", date);
    await choose(page, "tx-tax", tax);
    await expectInside(page, 920, ["tx-date", "tx-tax"], `date ${date}, tax ${tax}`);
  });

// Each language's longest date value with its shortest tax value, and every tax value in Arabic, at every width.
for (const lang of ["en", "fr", "es", "ar"])
  test(`${lang}: the longest date value with the shortest tax value, both menus inside the row at 920–1280 px`, async ({ page }) => {
    await openActivity(page, lang);
    const longestDate = (await values(page, "tx-date")).sort((a, b) => b.width - a.width)[0].value;
    const shortestTax = (await values(page, "tx-tax")).sort((a, b) => a.width - b.width)[0].value;
    await choose(page, "tx-date", longestDate);
    await choose(page, "tx-tax", shortestTax);
    for (const width of WIDTHS) await expectInside(page, width, ["tx-date", "tx-tax"], `date ${longestDate}, tax ${shortestTax}`);
  });

test("ar: every tax value, both menus inside the row at 920–1280 px", async ({ page }) => {
  await openActivity(page, "ar");
  for (const { value } of await values(page, "tx-tax")) {
    await page.setViewportSize({ width: 1280, height: 760 });
    await choose(page, "tx-tax", value);
    for (const width of WIDTHS) await expectInside(page, width, ["tx-date", "tx-tax"], `tax ${value}`);
  }
});
