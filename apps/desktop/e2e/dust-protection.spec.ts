import { expect, test, type Page } from "@playwright/test";

import { fixtureUrl, openToolsTab } from "./helpers";

/** One coin of 0.5 DASH, and one of 900 duffs that someone sent. */
async function open(page: Page) {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const w = world.wallets[0];
    const free = w.coins.find((c) => c.spendable && !c.userLocked && !c.reserved && c.excluded === null && !c.coinjoinDenominated)!;
    const small = { ...free, amount: 900, outpoint: { ...free.outpoint, vout: 77 }, userLocked: true, smallReceived: true, dustLocked: true };
    w.coins = [{ ...free, amount: 50_000_000 }, small];
    world.settings.dust = 1_000;
    // Said as the engine says it: the page may have read the coins it opened with.
    emit({ kind: "balances", network: world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances! });
  });
}

async function limit(page: Page, duffs: number | null) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-tabs-general").click();
  const on = page.getByTestId("settings-dust-on");
  if (duffs === null) await on.uncheck();
  else {
    if (!(await on.isChecked())) await on.check();
    await page.getByTestId("settings-dust-threshold").fill(String(duffs));
    await page.getByTestId("settings-dust-save").click();
  }
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.settings.dust)).toBe(duffs);
}

test("a changed limit locks and frees small coins at once, in Coin selection and in Send", async ({ page }) => {
  await open(page);
  const shows = async (locked: boolean) => {
    await openToolsTab(page, "coinSelection");
    await expect(page.getByTestId("coin-table").locator("tbody tr")).toHaveCount(2);
    if (locked) await expect(page.getByTestId("coins-locked")).toContainText("1 locked");
    else await expect(page.getByTestId("coins-locked")).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-from-core").locator("input").check({ force: true });
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(locked ? /^0\.50*$/ : "0.500009");
  };
  await shows(true);
  await limit(page, 899);
  await shows(false);
  await limit(page, 900);
  await shows(true);
  await limit(page, null);
  await shows(false);
});
