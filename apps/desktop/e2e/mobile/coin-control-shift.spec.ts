import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { openPhone, settle } from "./phone";

// Send ▸ Options ▸ Advanced on a phone: three rows (Send with, Fee, Change address), each opening its
// own sheet; the coins a full-height sheet with Done. Choosing moves nothing: the amount, the
// recipient, Review and the Options sheet's header keep their places before, during and after.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const IDS = ["pay-address", "pay-amount", "pay-continue", "pay-options-fold-sheet-header", "coin-choice-row", "coin-choose", "fee-row", "change-row"];
const boxes = (page: Page) => Promise.all(IDS.map((id) => page.getByTestId(id).boundingBox()));

test("Advanced is rows that open their own sheets; nothing moves", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "fiat-testnet-dashpay", "light", "", os);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await expect(page.getByTestId("fee-row")).toBeVisible();
  await settle(page);
  const rows = () => boxes(page);
  const before = await rows();
  expect(before.every((b) => b !== null)).toBe(true);
  // Nothing of Advanced is laid out in place: no coin table, no rate field.
  await expect(page.getByTestId("coin-table")).toHaveCount(0);
  await expect(page.getByTestId("fee-rate")).toHaveCount(0);

  // Fee: its own sheet, a custom rate, Done; the row says it.
  await page.getByTestId("fee-row").tap();
  await expect(page.getByTestId("fee-sheet")).toBeVisible();
  await page.getByTestId("fee-custom").check();
  await page.getByTestId("fee-rate").fill("0.0001");
  await expect(page.getByTestId("fee-done")).toBeEnabled();
  expect(await rows()).toEqual(before);
  await page.getByTestId("fee-done").tap();
  await expect(page.getByTestId("fee-sheet")).toHaveCount(0);
  await expect(page.getByTestId("fee-row")).toContainText("0.0001");
  await settle(page);
  expect(await rows()).toEqual(before);

  // Send with ▸ Selected coins opens the coins, full height, with Done.
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  const coins = page.getByTestId("coins-sheet");
  await expect(coins).toBeVisible();
  await page.getByTestId("coin-table").locator("input[type=checkbox]").first().check();
  expect(await rows()).toEqual(before);
  await page.getByTestId("coins-done").tap();
  await expect(coins).toHaveCount(0);
  await expect(page.getByTestId("coin-choose")).toContainText(/1 coin · /);
  await settle(page);
  expect(await rows()).toEqual(before);

  // Change address: its own sheet; the row shows the address on one line.
  await page.getByTestId("change-row").tap();
  await page.getByTestId("change-custom").check();
  await page.getByTestId("change-address").fill(ADDRESS);
  await page.getByTestId("change-done").tap();
  await expect(page.getByTestId("change-row").locator(".address-line")).toHaveText(ADDRESS);
  const row = (await page.getByTestId("change-row").boundingBox())!;
  expect(row.height).toBeLessThanOrEqual(56);
  await settle(page);
  expect(await rows()).toEqual(before);
});

test("Done stays where it is when the coins' problem takes fewer lines", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "funded", "light", "", os);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-amount").fill("0.000006");
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-options-subtract-fee").check();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  await settle(page);
  const done = page.getByTestId("coins-done");
  const place = await done.boundingBox();
  const problem = page.getByTestId("coin-insufficient");
  await expect(problem).toBeHidden();
  await page.getByTestId("coin-table").locator("input[type=checkbox]").first().check();
  await expect(problem).toHaveText("The amount is too small to pay its share of the fee.");
  await expect(problem).toBeVisible();
  expect(await done.boundingBox()).toEqual(place);
});

test("a chosen coin locked meanwhile counts neither in the list nor in the form's row", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "funded", "light", "", os);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  for (const amount of ["0.19698287", "2.50"]) await page.getByTestId("coin-table").locator("li").filter({ hasText: amount }).first().locator("input").check();
  const quantity = page.getByTestId("coin-summary").locator("dd").first();
  await expect(quantity).toHaveText("2");
  const lock = (on: boolean) =>
    page.evaluate((on) => {
      const f = window.__dwFixture!;
      const wallet = f.world.wallets[0];
      Object.assign(wallet.coins.find((c) => c.amount === 19_698_287)!, { userLocked: on, spendable: !on });
      f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
    }, on);
  await lock(true);
  await expect(quantity).toHaveText("1");
  await expect(page.getByTestId("coin-insufficient")).toBeVisible();
  await page.getByTestId("coins-done").tap();
  await expect(page.getByTestId("coin-choose")).toContainText(/1 coin · 2\.50/);
  await lock(false);
  await expect(page.getByTestId("coin-choose")).toContainText(/2 coins · 2\.69/);
});

// The Dash wallet can't pay their Platform address, though the Platform balance holds funds.
test("a username paid from chosen coins that are all held opens the form on their Dash address, with the coins and the reason", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "dashpay-registered", "light", "", os);
  await page.evaluate((id) => {
    const f = window.__dwFixture!;
    const w = f.world;
    w.dashpay.tips![id] = { ...w.dashpay.tips![id], shielded: null };
    w.pending.shielded!.balance = "0";
    f.emit({ kind: "platform", network: "testnet", walletId: w.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, IDENTITY.mallory);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  const advanced = async () => {
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-more-options-toggle").tap();
  };
  // Options and Advanced, the upper one first.
  const closeSheets = async () => {
    const close = page.locator('.sheet:not(:has([data-testid="pay-amount"])) .sheet-close');
    for (let open = await close.count(); open > 0; open--) {
      await close.last().tap();
      await expect(close).toHaveCount(open - 1);
    }
  };
  await page.getByTestId("pay-address").fill(ADDRESS);
  await advanced();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  await page.getByTestId("coin-table").locator("input[type=checkbox]:enabled").first().check();
  await page.getByTestId("coins-done").tap();
  await expect(page.getByTestId("coins-sheet")).toHaveCount(0);
  const hold = (on: boolean) =>
    page.evaluate((on) => {
      const f = window.__dwFixture!;
      const wallet = f.world.wallets[0];
      for (const coin of wallet.coins) Object.assign(coin, { userLocked: on, spendable: !on });
      f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
    }, on);
  await hold(true);
  await expect(page.getByTestId("coin-choose")).toContainText(/0 coins/);
  await closeSheets();
  await page.getByTestId("pay-recipient-clear").tap();
  await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toHaveText(/^@mallory receives this at a public Dash address/);
  await page.getByTestId("pay-amount").fill("0.01");
  await expect(page.getByTestId("pay-continue")).toBeVisible();
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await expect(page.getByText("A selected coin is no longer available. Choose the coins again.").first()).toBeVisible();
  await advanced();
  await expect(page.getByTestId("coin-choose")).toContainText(/0 coins/);
  await hold(false);
  await expect(page.getByTestId("coin-choose")).toContainText(/1 coin/);
  await closeSheets();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("Choose coins sorts by amount from the phone sheet", async ({ page }) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "", "android");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  const list = page.getByTestId("coin-table");
  const amounts = () => list.locator(".data-list-title").allInnerTexts();
  const before = await amounts();
  await page.getByTestId("coin-table-sort").tap();
  await page.getByTestId("coin-table-sort-sheet").getByTestId("coin-sort-amount").tap();
  await page.goBack();
  await expect.poll(amounts).toEqual([...before].reverse());
});
