import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, openPaySection, trackPageErrors, sendFromDash } from "./helpers";

// No mixing session running, a normal payment may spend the CoinJoin denominations after the ordinary coins
// (not fully mixed, then fully mixed): Send's Dash wallet holds what Max sends, the engine's maxSpendable.

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const digits = (s: string) => Math.round(Number(s.replace(/[^\d.]/g, "")) * 1e8);

/** What the wallet's ordinary (non-CoinJoin) coins hold, in duffs. */
const plainCoins = (page: Page) =>
  page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.filter((c) => c.spendable && !c.reserved && !c.userLocked && !c.coinjoinDenominated && c.coinjoinRounds === null).reduce((sum, c) => sum + c.amount, 0));

async function stopMixing(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
  await page.getByTestId("coinjoin-action").click();
  await page.getByTestId("coinjoin-stop-confirm").click();
  await expect(page.locator("[data-testid=coinjoin-status]")).toHaveAttribute("data-state", "off");
}

test("stopped mixing: From, Available and Max agree, and a payment above the plain coins goes through", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("shortcut-send").waitFor();
  await stopMixing(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  const from = page.getByTestId("pay-from-core-balance");
  await expect(from).toHaveText(/\d/);
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).not.toHaveValue("");
  const max = digits(await page.getByTestId("pay-amount").inputValue());
  const available = digits(await page.getByTestId("pay-available").innerText());
  const shown = digits(await from.innerText());
  expect(shown).toBe(available);
  // Both read cut down to two decimals.
  expect(Math.floor(max / 1_000_000) * 1_000_000).toBe(available);
  const plain = await plainCoins(page);
  expect(max).toBeGreaterThan(plain);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  if (await page.getByTestId("pay-confirm-passphrase").count()) await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

test("while mixing, the Dash wallet leaves the CoinJoin coins alone", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  const plain = await plainCoins(page);
  await expect(page.getByTestId("pay-from-core-balance")).toHaveText(/\d/);
  expect(digits(await page.getByTestId("pay-from-core-balance").innerText())).toBeLessThanOrEqual(plain);
});

test("stopped mixing: a payment over everything is refused with no mixing advice", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("shortcut-send").waitFor();
  await stopMixing(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("100000");
  await expect(page.locator(".field-error")).toHaveText("The amount exceeds your balance.");
  await expect(page.getByTestId("pay-problem")).not.toContainText(/Fully mixed|Selected coins|mixing/);
});

test("stopping with a session still winding down: the CoinJoin coins stay apart and the advice still shows", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("shortcut-send").waitFor();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const walletId = f.world.wallets[0].summary.walletId;
    f.world.coinjoin.mixers[walletId] = { ...f.world.coinjoin.mixers[walletId], state: "idle", status: { kind: "idle" } };
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId });
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-address").fill(PAYEE);
  const ordinary = await page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.filter((c) => !c.coinjoinDenominated && c.coinjoinRounds === null).reduce((sum, c) => sum + c.amount, 0));
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill(((ordinary + 1_000_000) / 1e8).toFixed(8));
  await expect(page.locator(".field-error")).toContainText("Fully mixed funds only");
  expect(digits(await page.getByTestId("pay-from-core-balance").innerText())).toBeLessThanOrEqual(ordinary);
});

test("stopped mixing: a review that spends fully mixed coins says so; one that spends plain coins does not", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("shortcut-send").waitFor();
  await stopMixing(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-fully-mixed")).toHaveCount(0);
  await page.getByTestId("pay-confirm-cancel").click();
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).not.toHaveValue("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-fully-mixed")).toHaveText("This payment also spends fully mixed coins.");
  // More than the plain coins hold: whether it spends any of them is not known here, so no "not mixed" advice.
  await expect(page.getByTestId("pay-confirm-unmixed")).toHaveCount(0);
});

// Only a restored BIP44 denomination can be picked by hand and be fully mixed (dw-engine coins.rs).
test("hand-picked fully mixed coins (restored denominations): the review says so as well", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("shortcut-send").waitFor();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c) => ({ ...c, coinjoinDenominated: true, coinjoinRounds: 16 }));
    f.world.coinjoin.restoredOutpoints = w.coins.map((c) => `${c.outpoint.txid}:${c.outpoint.vout}`);
    f.emit({ kind: "balances", walletId: w.summary.walletId, network: f.world.launch.network.dirName, balances: w.summary.balances! });
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.01");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  await page.getByTestId("coin-table").locator("tbody tr").nth(0).locator("input").check();
  await page.getByTestId("coins-done").click();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-fully-mixed")).toHaveText("This payment also spends fully mixed coins.");
  await expect(page.getByTestId("pay-confirm-unmixed")).toHaveCount(0);
});
