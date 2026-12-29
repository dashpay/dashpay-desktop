import { expect, test, type Locator, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl } from "./helpers";

// In a window, a figure in a unit smaller than a whole Dash names its unit in visible text, never
// with the Dash glyph: Coin selection's coins and group totals in a window narrowed to the phone
// layout (a wide window's table draws neither), and the vote sheet's ask, in mDASH, μDASH and duffs.

const UNITS = [
  { unit: "milliDash", name: "mtDASH" },
  { unit: "microDash", name: "μtDASH" },
  { unit: "duffs", name: "tduffs" },
] as const;

/** Opens `scenario` and picks the display unit in Settings ▸ General. */
async function openIn(page: Page, scenario: string, unit: string) {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId(`settings-unit-${unit}`).click();
  await expect(page.getByTestId(`settings-unit-${unit}`)).toHaveAttribute("aria-pressed", "true");
}

/** More ▸ (Advanced ▸) Tools ▸ `tool`, as a phone reaches it, in a window narrowed to its layout. */
async function moreTool(page: Page, tool: string) {
  await page.getByTestId("tab-more").click();
  const advanced = page.getByTestId("more-advanced");
  if (await advanced.isVisible()) await advanced.click();
  await page.getByTestId("more-tools").click();
  await page.getByTestId(`more-tools-${tool}`).click();
}

async function namesUnit(amount: Locator, name: string) {
  await expect(amount.locator(".glyph")).toHaveCount(0);
  const unit = amount.locator(".amount-unit");
  await expect(unit).toBeVisible();
  expect((await unit.innerText()).trim()).toBe(name);
  expect(await unit.evaluate((e) => parseFloat(getComputedStyle(e).fontSize))).toBeGreaterThanOrEqual(11);
}

for (const { unit, name } of UNITS) {
  test(`a window narrowed to the phone layout: Coin selection's coins and group totals in ${name} write ${name}, no glyph`, async ({ page }) => {
    await openIn(page, "funded", unit);
    // Home first: Settings in the phone layout is a pushed page, without the tab bar.
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
    await page.setViewportSize({ width: 400, height: 820 });
    await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
    await expect(page.getByTestId("tab-more")).toBeVisible();
    await moreTool(page, "coinSelection");
    await page.getByTestId("coin-table").first().waitFor();
    const coins = page.getByTestId("coin-table").locator(".data-list-title .amount");
    expect(await coins.count()).toBeGreaterThan(2);
    for (const coin of await coins.all()) await namesUnit(coin, name);
    await page.getByTestId("coins-mode-tree").click();
    const totals = page.locator(".coin-group-total .amount");
    await expect(totals.first()).toBeVisible();
    for (const total of await totals.all()) await namesUnit(total, name);
  });

  test(`the vote sheet's ask in ${name} writes ${name}, no glyph`, async ({ page }) => {
    await openIn(page, "governance", unit);
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("proposal-row-dash-incubator-nov").click();
    await page.getByTestId("proposal-vote").click();
    const sheet = page.getByTestId("vote-sheet");
    await sheet.waitFor();
    await namesUnit(sheet.locator(".amount").first(), name);
  });
}
