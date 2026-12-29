import { expect, test, type Locator, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";

// A figure in a unit smaller than a whole Dash names its unit in visible text, never with the Dash
// glyph: Tools ▸ Coin selection and Send ▸ Coin control (each coin and each group's total) and the
// vote sheet's ask, in mDASH, μDASH and duffs.

const UNITS = [
  { unit: "milliDash", name: "mtDASH" },
  { unit: "microDash", name: "μtDASH" },
  { unit: "duffs", name: "tduffs" },
] as const;

/** Opens `scenario` with the display unit set in Settings, as the app reads it at launch. */
async function openIn(page: Page, scenario: string, unit: string, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", extra);
  await page.evaluate((unit) => {
    const f = window.__dwFixture!;
    f.world.settings.ui = { ...f.world.settings.ui, unit: unit as typeof f.world.settings.ui.unit };
    f.relaunch();
  }, unit);
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.locator('[data-testid="compact-topbar"]').first().waitFor();
}

/** `amount` (an AmountText) writes `name` as visible text of 11 px or more, and draws no glyph. */
async function namesUnit(amount: Locator, name: string) {
  await expect(amount.locator(".glyph")).toHaveCount(0);
  const unit = amount.locator(".amount-unit");
  await expect(unit).toBeVisible();
  expect((await unit.innerText()).trim()).toBe(name);
  expect(await unit.evaluate((e) => parseFloat(getComputedStyle(e).fontSize))).toBeGreaterThanOrEqual(11);
}

for (const { unit, name } of UNITS) {
  test(`Coin selection in ${name}: every coin and each group's total write ${name}, no glyph`, async ({ page }) => {
    await openIn(page, "funded", unit);
    await fromMore(page, "tools-coinSelection");
    await page.getByTestId("coin-table").first().waitFor();
    await settle(page);
    const coins = page.getByTestId("coin-table").locator(".data-list-title .amount");
    expect(await coins.count()).toBeGreaterThan(2);
    for (const coin of await coins.all()) await namesUnit(coin, name);
    await page.getByTestId("coins-mode-tree").tap();
    const totals = page.locator(".coin-group-total .amount");
    await expect(totals.first()).toBeVisible();
    for (const total of await totals.all()) await namesUnit(total, name);
  });

  test(`Send ▸ Coin control in ${name}: every coin writes ${name}, no glyph`, async ({ page }) => {
    await openIn(page, "fiat-testnet-dashpay", unit);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-more-options-toggle").tap();
    await page.getByTestId("coin-choice-row").tap();
    await page.getByTestId("coin-choice-selected").tap();
    await page.getByTestId("coins-sheet").waitFor();
    await settle(page);
    const coins = page.getByTestId("coins-sheet").locator(".data-list-title .amount");
    expect(await coins.count()).toBeGreaterThan(1);
    for (const coin of await coins.all()) await namesUnit(coin, name);
  });

  test(`the vote sheet's ask in ${name} writes ${name}, no glyph`, async ({ page }) => {
    await openIn(page, "governance", unit);
    await fromMore(page, "masternodes");
    await page.getByTestId("masternodes-tabs-governance").tap();
    await namesUnit(page.getByTestId("proposal-row-dash-incubator-nov").locator(".amount").first(), name);
    await page.getByTestId("proposal-row-dash-incubator-nov").tap();
    await page.getByTestId("proposal-vote").tap();
    await page.getByTestId("vote-sheet").waitFor();
    await namesUnit(page.locator(".mg-vote-amount .amount"), name);
  });
}

test("a whole Dash keeps its glyph: Coin selection in tDASH", async ({ page }) => {
  await openIn(page, "funded", "dash");
  await fromMore(page, "tools-coinSelection");
  await page.getByTestId("coin-table").first().waitFor();
  const coin = page.getByTestId("coin-table").locator(".data-list-title .amount").first();
  await expect(coin.locator(".glyph")).toHaveCount(1);
});
