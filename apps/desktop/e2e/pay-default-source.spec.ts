import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { noShielded } from "./mobile/fixtureCoins";

// Pay ▸ From: the source a form starts on (screens/pay/defaultSource.ts) where Shielded holds nothing, so that it is not
// left to the wallet's own choice (send-funds.spec.ts), as Pay wires it: a funded
// source when the Dash wallet is empty, said under the list while that source can pay; a contact
// starting on Platform; an amount typed before the balances are read keeping the Dash wallet; and
// a start that never moves when the balances change.

const fx = (page: Page, script: string) => page.evaluate(`(() => { const f = window.__dwFixture; const w = f.world; const wallet = w.wallets[0]; ${script} })()`);
const radio = (page: Page, name: RegExp) => page.getByTestId("pay-from").getByRole("radio", { name });
const NOTE = "Selected because Mixed has funds that can pay this recipient.";

/** Every coin the mixer fully mixed goes, and the wallet hears of it. */
const emptyMixed = (page: Page) =>
  fx(page, `wallet.coins = wallet.coins.filter((c) => !c.coinjoinDenominated);
    f.emit({ kind: "coinJoin", network: w.launch.network.dirName, walletId: wallet.summary.walletId });
    f.emit({ kind: "balances", network: w.launch.network.dirName, walletId: wallet.summary.walletId, balances: null });`);

test("an empty Dash wallet starts on the funded Mixed source and says so; the note goes when Mixed runs out, the choice stays", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("hero").waitFor();
  await noShielded(page);
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-core-balance")).toHaveText("0.00 tDASH");
  await expect(radio(page, /Mixed/)).toBeChecked();
  await expect(page.getByTestId("pay-from-chosen")).toHaveText(NOTE);
  await emptyMixed(page);
  await expect(page.getByTestId("pay-from-mixed-reason")).toBeVisible();
  await expect(page.getByTestId("pay-from-chosen")).toHaveCount(0);
  // A balance read later never moves the start: it stays on Mixed, which now says why it cannot pay.
  await expect(radio(page, /Mixed/)).toBeChecked();
  expect(errors).toEqual([]);
});

test("an amount typed before the balances are read keeps the Dash wallet", async ({ page }) => {
  const errors = trackPageErrors(page);
  // The mixer's status is held from the start, so what Mixed can pay is unread when Pay opens.
  await page.goto(fixtureUrl("coinjoin-mixing", "light", "&hold=coinjoin_status"));
  await page.getByTestId("hero").waitFor();
  await noShielded(page);
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.evaluate(() => window.__dwFixture!.release("coinjoin_status"));
  await expect(page.getByTestId("pay-from-mixed-balance")).toHaveText("0.20 tDASH");
  // What Mixed can pay is read (its row gives no reason): without the typed amount this start is Mixed.
  await expect(page.getByTestId("pay-from-mixed-reason")).toHaveCount(0);
  await expect(radio(page, /Dash wallet/)).toBeChecked();
  await expect(page.getByTestId("pay-from-chosen")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a contact paid from a wallet whose Dash wallet is empty starts on the Platform balance (testnet)", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await noShielded(page);
  await fx(page, `wallet.coins = [];
    for (const k of Object.keys(wallet.summary.balances)) if (typeof wallet.summary.balances[k] === "number") wallet.summary.balances[k] = 0;
    f.emit({ kind: "balances", network: w.launch.network.dirName, walletId: wallet.summary.walletId, balances: null });`);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await expect(radio(page, /Platform balance/)).toBeChecked();
  await expect(page.getByTestId("pay-from-chosen")).toHaveText("Selected because Platform balance has funds that can pay this recipient.");
  // An explicit choice wins, and stays.
  await radio(page, /Dash wallet/).check();
  await expect(radio(page, /Dash wallet/)).toBeChecked();
  await expect(page.getByTestId("pay-from-chosen")).toHaveCount(0);
  await fx(page, `f.emit({ kind: "balances", network: w.launch.network.dirName, walletId: wallet.summary.walletId, balances: null });`);
  await page.waitForTimeout(500);
  await expect(radio(page, /Dash wallet/)).toBeChecked();
  expect(errors).toEqual([]);
});
