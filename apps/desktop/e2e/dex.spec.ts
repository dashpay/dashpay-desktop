import { expect, test, type Locator, type Page } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import type { DexOrder, DexProvider } from "../src/api/generated/types";
import { seriousAxeViolations } from "./axe";
import { chooseCoin, expectNoCreateUnsigned, expectWatchOnlyPayment, fixtureUrl, selectWallet, FUNCTIONAL_THEMES } from "./helpers";

const SHOTS_DIR = process.env.DW_DEX_SHOTS_DIR || "";

async function shot(page: Page, name: string) {
  if (!SHOTS_DIR) return;
  mkdirSync(SHOTS_DIR, { recursive: true });
  await page.screenshot({ path: join(SHOTS_DIR, `${name}.png`) });
}

async function openSwapConfirmation(page: Page, theme: "light" | "dark" = "light") {
  await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await page.getByTestId("dex-sell-next-review").click();
  await page.getByTestId("dex-sell-confirm").click();
}

const emitHistory = (page: Page) =>
  page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    emit({ kind: "historyChanged", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, txids: [] });
  });

test("#2377 a swap stops asking to send when the wallet becomes watch-only", async ({ page }) => {
  await openSwapConfirmation(page);
  await expectWatchOnlyPayment(page);
});

for (const lock of [false, true]) {
  const title = lock ? "Lock revokes a dismissed Swap authorization before it can broadcast"
    : "returning to Swap during authorization cannot start another deposit";
  test(title, async ({ page }) => {
    await openSwapConfirmation(page);
    const calls = (command: string) => page.evaluate((name) => window.__dwFixture!.calls.filter((c) => c === name).length, command);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    const sheet = page.getByTestId("pay-confirm");
    await sheet.getByTestId("pay-confirm-passphrase").fill("demo");
    await sheet.getByTestId("pay-confirm-send").click();
    await expect.poll(() => calls("authorize")).toBe(1);
    await sheet.getByRole("button", { name: "Close", exact: true }).click();
    await expect(sheet).toHaveCount(0);
    await page.getByTestId("sidebar-home").click();
    if (lock) {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      const unlock = page.getByTestId("lock-field");
      await unlock.fill("demo");
      await unlock.press("Enter");
      await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    }
    await page.getByTestId("sidebar-swap").click();
    await expect(page.getByTestId("dex-start-sell")).toBeDisabled({ timeout: 3000 });
    expect(await calls("dex_sell_broadcast")).toBe(0);

    await release.evaluate((resume) => resume());
    if (lock) await expect.poll(() => calls("revoke_grant")).toBeGreaterThan(0);
    else await expect(page.locator(".dex-order-row").filter({ hasText: "1.5 DASH" })).toHaveCount(1);
    await expect(page.getByTestId("dex-start-sell")).toBeEnabled();
    expect(await calls("dex_sell_broadcast")).toBe(lock ? 0 : 1);
  });
}

test("another wallet shown, even briefly, cancels a dismissed Swap authorization before it can broadcast", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await page.getByTestId("dex-sell-next-review").click();
  await page.getByTestId("dex-sell-confirm").click();
  const calls = (command: string) => page.evaluate((name) => window.__dwFixture!.calls.filter((c) => c === name).length, command);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
  const sheet = page.getByTestId("pay-confirm");
  const pass = sheet.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  await sheet.getByTestId("pay-confirm-send").click();
  await expect.poll(() => calls("authorize")).toBe(1);
  await sheet.getByRole("button", { name: "Close", exact: true }).click();
  await expect(sheet).toHaveCount(0);
  await selectWallet(page, { index: 1 });
  await selectWallet(page, { index: 0 });
  await release.evaluate((resume) => resume());
  await page.getByTestId("sidebar-swap").click();
  await expect(page.getByTestId("dex-start-sell")).toBeEnabled();
  expect(await calls("dex_sell_broadcast")).toBe(0);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`Swap portal, Sell flow, and Buy deposit QR work cleanly (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await expect(page.getByTestId("sidebar-swap")).toBeVisible();
    await page.getByTestId("sidebar-swap").click();

    await expect(page.getByTestId("dex-portal")).toBeVisible();
    await expect(page.getByTestId("dex-start-buy")).toBeEnabled();
    await expect(page.getByTestId("dex-start-sell")).toBeEnabled();
    await shot(page, `dex-portal-${theme}`);

    // Sell Dash step 1: amount & asset picker (no layout shift when quote loads, leading-decimal ".1", proper asset+network icons)
    await page.getByTestId("dex-start-sell").click();
    await expect(page.getByTestId("dex-sell-flow")).toBeVisible();
    await expect(page.getByTestId("dex-selected-asset")).toBeVisible();
    const sellNext = page.getByTestId("dex-sell-next-dest");
    const sellNextTopBefore = (await sellNext.boundingBox())!.y;
    await page.getByTestId("dex-sell-amount").fill(".1");
    await expect(page.getByTestId("dex-sell-amount")).toHaveAttribute("aria-invalid", "false");
    await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
    const sellNextTopAfter = (await sellNext.boundingBox())!.y;
    expect(Math.abs(sellNextTopAfter - sellNextTopBefore)).toBeLessThanOrEqual(2);
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
    await expect(page.getByTestId("dex-selected-asset").locator('[data-asset-symbol="BTC"][data-asset-chain="BTC"]')).toBeVisible();
    await shot(page, `dex-sell-amount-${theme}`);

    // Sell Dash step 2 & 3 -> Confirm & broadcast
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1.5 DASH");
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    // Refreshing the quote keeps the review stable and re-enables Confirm & send cleanly
    await page.getByRole("button", { name: "Refresh quote" }).click();
    await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1.5 DASH");
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await expect(page.getByTestId("dex-sell-review")).not.toContainText("The swap draft is not ready.");
    await shot(page, `dex-sell-review-${theme}`);

    await page.getByTestId("dex-sell-confirm").click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expectNoCreateUnsigned(page);
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();

    // Transitions directly into the unified 3-stage Sell progress card (no redundant Sent modal)
    await expect(page.getByTestId("dex-order-detail")).toBeVisible();
    await expect(page.getByTestId("dex-sell-progress")).toBeVisible();
    await expect(page.getByTestId("dex-order-detail")).toHaveAttribute("data-status", "pending");
    const sellTrackTopBefore = (await page.getByTestId("dex-sell-progress").boundingBox())!.y;
    await shot(page, `dex-sell-pending-${theme}`);

    // Advance pending -> swapping -> completed with zero layout shift on the progress track
    await page.getByTestId("dex-order-refresh").click();
    await expect(page.getByTestId("dex-order-detail")).toHaveAttribute("data-status", "swapping");
    await expect(page.getByTestId("dex-order-detail")).toContainText("Expected");
    const sellTrackTopSwapping = (await page.getByTestId("dex-sell-progress").boundingBox())!.y;
    expect(Math.abs(sellTrackTopSwapping - sellTrackTopBefore)).toBeLessThanOrEqual(2);
    await shot(page, `dex-sell-swapping-${theme}`);

    await page.getByTestId("dex-order-refresh").click();
    await expect(page.getByTestId("dex-order-detail")).toHaveAttribute("data-status", "completed");
    await expect(page.getByTestId("dex-sell-completed")).toBeVisible();
    await expect(page.getByTestId("dex-order-detail")).toContainText("Delivered");
    const sellTrackTopDone = (await page.getByTestId("dex-sell-progress").boundingBox())!.y;
    expect(Math.abs(sellTrackTopDone - sellTrackTopBefore)).toBeLessThanOrEqual(2);
    await shot(page, `dex-sell-completed-${theme}`);

    // Buy Dash: searching "btc" finds BTC, no layout shift when quote loads, and creates cohesive deposit progress
    await page.getByRole("button", { name: "Back" }).click();
    await page.getByTestId("dex-start-buy").click();
    await expect(page.getByTestId("dex-buy-flow")).toBeVisible();
    await chooseCoin(page, "dex-asset-BTC.BTC", "btc");
    const buyNext = page.getByTestId("dex-buy-next-refund");
    const buyNextTopBefore = (await buyNext.boundingBox())!.y;
    await page.getByTestId("dex-buy-amount").fill("0.01");
    await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
    const buyNextTopAfter = (await buyNext.boundingBox())!.y;
    expect(Math.abs(buyNextTopAfter - buyNextTopBefore)).toBeLessThanOrEqual(2);
    await shot(page, `dex-buy-amount-${theme}`);

    await page.getByTestId("dex-buy-next-refund").click();
    await page.getByTestId("dex-buy-refund").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-buy-create-order").click();
    await expect(page.getByTestId("dex-buy-deposit")).toBeVisible();
    await expect(page.getByTestId("dex-buy-progress")).toBeVisible();
    await expect(page.getByTestId("dex-buy-qr")).toBeVisible();
    await shot(page, `dex-buy-deposit-${theme}`);

    // Receiving the Dash payout via InstantSend triggers historyChanged and marks the Buy order Completed automatically
    await page.evaluate(() => {
      const f = (window as unknown as { __dwFixture: { receivePayment: (duffs: number, walletId?: string, to?: string) => string } }).__dwFixture;
      // 0.01 BTC at $95,000 / $32.50 * 0.994 ≈ 29.055385 DASH
      f.receivePayment(2_905_538_500, undefined, "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T");
    });
    await expect(page.getByTestId("dex-buy-deposit")).toHaveCount(0);
    await expect(page.getByTestId("dex-order-detail")).toBeVisible();
    await expect(page.getByTestId("dex-buy-progress")).toBeVisible();
    await expect(page.getByTestId("dex-buy-completed")).toBeVisible();
    await expect(page.getByTestId("dex-order-detail")).toContainText("Completed");
    await expect(page.getByTestId("dex-order-detail")).toContainText("29.055385 DASH");

    // Activity links both the Buy receive row and the Sell send row to their Swaps and opens via "View swap"
    await page.getByTestId("sidebar-activity").click();
    const linkedSellRow = page.locator("button.tx-row", { hasText: "Swapped DASH →" }).first();
    await expect(linkedSellRow).toBeVisible();
    await expect(linkedSellRow).toContainText("Swap");
    const linkedRow = page.locator("button.tx-row", { hasText: "Swapped 0.01 BTC → DASH" }).first();
    await expect(linkedRow).toBeVisible();
    await expect(linkedRow).toContainText("Swap");
    await linkedRow.click();
    await expect(page.getByTestId("tx-detail-swap")).toBeVisible();
    await expect(page.getByTestId("tx-detail-swap")).toContainText("0.01 BTC → 29.055385 DASH");
    await page.getByTestId("tx-detail-view-swap").click();
    await expect(page.getByTestId("dex-order-detail")).toBeVisible();
    await expect(page.getByTestId("dex-buy-completed")).toBeVisible();
  });

  test(`A Buy deposit screen stops asking for a deposit once its window closes (${theme})`, async ({ page }) => {
    await page.clock.install();
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-buy").click();
    await chooseCoin(page, "dex-asset-BTC.BTC", "btc");
    await page.getByTestId("dex-buy-amount").fill("0.01");
    await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
    await page.getByTestId("dex-buy-next-refund").click();
    await page.getByTestId("dex-buy-refund").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-buy-create-order").click();
    await expect(page.getByTestId("dex-buy-qr")).toBeVisible();
    // The provider has not reported the window closed: the order on disk still awaits its deposit.
    await page.evaluate(() => window.__dwFixture!.fail("dex_refresh_order", "none"));
    await page.clock.fastForward("30:01");

    await expect(page.getByTestId("dex-order-detail")).toHaveAttribute("data-status", "expired");
    await expect(page.getByTestId("dex-buy-deposit")).toHaveCount(0);
    await expect(page.getByTestId("dex-buy-qr")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Copy address" })).toHaveCount(0);
    await expect(page.getByTestId("dex-order-detail")).toContainText("This deposit address expired.");
    await expect(page.getByTestId("dex-order-detail").getByText("Deposit address", { exact: true })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Refresh status" })).toBeVisible();
    await shot(page, `dex-buy-deposit-expired-${theme}`);

    await page.getByRole("button", { name: "Back" }).click();
    await expect(page.getByTestId("dex-portal")).toBeVisible();
    await expect(page.locator(".dex-order-row").first()).toContainText("Expired");
  });

  test(`A swap page that can't be opened says so, for Buy and for Sell (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.evaluate(() => window.__dwFixture!.fail("dex_open_explorer", "none"));
    await page.getByTestId("dex-start-buy").click();
    await chooseCoin(page, "dex-asset-BTC.BTC", "btc");
    await page.getByTestId("dex-buy-amount").fill("0.01");
    await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
    await page.getByTestId("dex-buy-next-refund").click();
    await page.getByTestId("dex-buy-refund").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-buy-create-order").click();
    const open = page.getByRole("button", { name: "View on explorer" });
    const problem = page.getByText("Could not open the explorer.");
    await open.click();
    await expect(problem).toBeVisible();
    await expect(problem).toHaveCount(0, { timeout: 15_000 });

    await page.getByRole("button", { name: "Back" }).click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("dex-sell-progress")).toBeVisible();
    await open.click();
    await expect(problem).toBeVisible();
    await shot(page, `dex-explorer-failed-${theme}`);
  });

  test(`Buy refund field rejects a Bitcoin address with a mistyped character (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-buy").click();
    await chooseCoin(page, "dex-asset-BTC.BTC", "btc");
    await page.getByTestId("dex-buy-amount").fill("0.0002");
    await page.getByTestId("dex-buy-next-refund").click();
    await page.getByTestId("dex-buy-refund").fill("bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdx");
    await expect(page.getByText("This Bitcoin address has a typo. Check it and try again.")).toBeVisible();
    await expect(page.getByTestId("dex-buy-create-order")).toBeDisabled();
    await shot(page, `dex-buy-refund-typo-${theme}`);

    await page.getByTestId("dex-buy-refund").fill("bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq");
    await expect(page.getByText("This Bitcoin address has a typo. Check it and try again.")).toHaveCount(0);
    await expect(page.getByTestId("dex-buy-create-order")).toBeEnabled();
  });

  test(`Pay detects external crypto address and hands off pre-filled into Swap (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await expect(page.getByTestId("pay-recipient-note")).toContainText("delivers BTC to this address");
    await expect(page.getByTestId("pay-from")).toContainText("Dash wallet");
    // The wallet's own choice, Shielded or the Dash wallet; Platform can't pay a swap.
    await expect(page.getByTestId("pay-from").getByRole("radio")).toHaveCount(3);
    await expect(page.getByTestId("pay-from-platform")).toHaveCount(0);

    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
    await shot(page, `pay-external-handoff-${theme}`);

    await page.getByTestId("pay-continue-dex").click();
    await expect(page.getByTestId("dex-sell-review")).toBeVisible();
    await expect(page.getByTestId("dex-prefill-banner")).toBeVisible();
    await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await expect(page.getByTestId("dex-sell-summary-line")).toContainText("0.5 DASH");
  });

  test(`Pay external crypto screen supports DASH, USD, and destination asset denominations (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill("0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA");
    await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
    await page.getByTestId("pay-external-evm-select").click();
    await page.getByTestId("pay-external-evm-select-ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831").click();

    await expect(page.getByTestId("pay-unit-dash")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("pay-unit-fiat")).toBeEnabled();
    await expect(page.getByTestId("pay-unit-asset")).toBeEnabled();
    await expect(page.getByTestId("pay-unit-asset")).toHaveText("USDC");
    await expect(page.getByTestId("pay-subtract-fee")).toHaveCount(0);

    await page.getByTestId("pay-unit-asset").click();
    await expect(page.getByTestId("pay-unit-asset")).toHaveAttribute("aria-pressed", "true");
    const ctaBoxBefore = (await page.getByTestId("pay-continue-dex").boundingBox())!;
    await page.getByTestId("pay-amount").fill("32.5");
    await expect(page.getByTestId("pay-amount-other")).toContainText("1.02 DASH");
    await expect(page.getByTestId("pay-external-available")).toContainText("USDC");
    await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
    const ctaBoxAfter = (await page.getByTestId("pay-continue-dex").boundingBox())!;
    expect(Math.abs(ctaBoxAfter.x - ctaBoxBefore.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(ctaBoxAfter.y - ctaBoxBefore.y)).toBeLessThanOrEqual(1);
    await shot(page, `pay-external-usdc-${theme}`);

    // Switch to USD without losing precision
    await page.getByTestId("pay-unit-fiat").click();
    await expect(page.getByTestId("pay-unit-fiat")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("pay-amount")).toHaveValue("33.35");
    await expect(page.getByTestId("pay-amount-other")).toContainText("1.02 DASH");
    await expect(page.getByTestId("pay-amount-other")).toContainText("USDC");

    await page.getByTestId("pay-unit-asset").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue("32.5");
    await page.getByTestId("pay-unit-fiat").click();
    await page.getByTestId("pay-amount").fill("32.50");
    await page.getByTestId("pay-unit-asset").click();
    await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
    await page.getByTestId("pay-unit-dash").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue("1.00");
    await page.getByTestId("pay-continue-dex").click();
    await expect(page.getByTestId("dex-sell-review")).toBeVisible();
    await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText("0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA");
    await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1 DASH");
    await expect(page.getByTestId("dex-sell-summary-line")).toContainText("USDC");
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Sell shows an estimate for an amount above the balance and keeps Continue disabled (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await expect(page.getByTestId("dex-sell-flow")).toBeVisible();

    await page.getByTestId("dex-sell-amount").fill("100000");
    await expect(page.getByTestId("dex-sell-amount")).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByTestId("dex-sell-flow")).toContainText("More than your available balance.");
    await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
    await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("BTC");
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
    await shot(page, `dex-sell-over-balance-${theme}`);

    await page.getByTestId("dex-sell-amount").fill("abc");
    await expect(page.getByTestId("dex-sell-quote-slot")).toBeVisible();
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  });
}

test("Pay names the network a token link or a Gnosis link pays on", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("ethereum:0xaf88d065e77c8cc2239327c5edb3a432268e5831@42161/transfer?address=0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("Arbitrum address");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("delivers USDC to this address");
  await page.getByTestId("pay-recipient-clear").click();
  await page.getByTestId("pay-address").fill("ethereum:0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA@100");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("Gnosis address");
  await expect(page.getByTestId("pay-external-evm-select")).toContainText("xDAI (Gnosis)");
});

test("Pay preserves payment URI amount after DEX catalog loads", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "dark", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-recipient").locator("input").fill("bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4?amount=0.001");
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await expect(page.getByTestId("pay-unit-asset")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.001");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-review")).toBeVisible();
  await expect(page.getByTestId("dex-sell-requested-from-pay")).toHaveText("0.001 BTC");
  await expect(page.getByTestId("dex-sell-summary-line")).toHaveText("2.99953568 DASH → 0.001 BTC");
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`A swap whose app stops while its deposit is sent is listed at the next start, as maybe sent (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "unknown"));

    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-unknown")).toBeVisible();

    await page.evaluate(() => window.__dwFixture!.relaunch());
    await page.getByTestId("lock-field").fill("demo");
    await page.keyboard.press("Enter");
    await page.getByTestId("sidebar-swap").click();
    const row = page.locator(".dex-order-row");
    await expect(row).toHaveCount(1);
    await expect(row).toContainText("1.5 DASH");
    await expect(row).toContainText("Swap may have been sent");
    await expect(row).not.toContainText("Awaiting deposit");
    await shot(page, `dex-list-maybe-sent-${theme}`);
    await row.click();

    const order = page.getByTestId("dex-order-detail");
    await expect(order).toHaveAttribute("data-status", "awaitingDeposit");
    await expect(order.getByRole("heading")).toHaveText("Swap may have been sent");
    await expect(order).toContainText("We couldn't confirm your Dash was sent.");
    await expect(order).not.toContainText("Awaiting deposit");
    await expect(order).toContainText("You send (DASH)");
    await expect(order).toContainText("Refund address");
    await expect(order).not.toContainText("Swapping 1.5 DASH");
    await shot(page, `dex-sell-maybe-sent-${theme}`);

    // The provider sees the deposit: the order goes on as any other.
    await page.getByTestId("dex-order-refresh").click();
    await expect(order).toHaveAttribute("data-status", "pending");
    await expect(order.getByRole("heading")).toHaveText("Swapping 1.5 DASH → BTC");

    // No sign of it an hour after its quote ended.
    await page.evaluate(() => {
      for (const o of Object.values(window.__dwFixture!.world.swapOrders!).flat()) o.status = "expired";
    });
    await order.getByRole("button", { name: "Back" }).click();
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect(row).toContainText("Swap may have been sent");
    await row.click();
    await expect(order).toHaveAttribute("data-status", "expired");
    await expect(order).toContainText("We couldn't confirm your Dash was sent.");
    await expect(order).toContainText("You send (DASH)");
    await shot(page, `dex-sell-expired-${theme}`);
  });

  test(`A swap sent on Try again opens as sent, before its list is read again (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "unknown"));
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dex_orders").length);
    const before = await reads();
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
    await expect.poll(reads, "the list was read while the deposit was unconfirmed").toBeGreaterThan(before);

    const release = await page.evaluateHandle(() => {
      window.__dwFixture!.world.send.broadcast = "ok";
      return window.__dwFixture!.hold("dex_orders", undefined, true);
    });
    await page.getByTestId("pay-result-retry").click();
    const order = page.getByTestId("dex-order-detail");
    await expect(order.getByRole("heading")).toHaveText("Swapping 1.5 DASH → BTC");
    await expect(order).toHaveAttribute("data-status", "pending");
    await release.evaluate((r) => r());
    await expect(order).toHaveAttribute("data-status", "pending");
  });

  test(`A swap left while it was being sent is never listed as maybe sent once it went out (${theme})`, async ({ page }) => {
    await openSwapConfirmation(page, theme);
    const releaseSend = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_sell_broadcast"));
    const setStatus = (status: "awaitingDeposit" | "pending") => page.evaluate((next) => {
      for (const o of Object.values(window.__dwFixture!.world.swapOrders!).flat()) o.status = next;
    }, status);
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dex_orders").length);
    const sheet = page.getByTestId("pay-confirm");
    await sheet.getByTestId("pay-confirm-passphrase").fill("demo");
    await sheet.getByTestId("pay-confirm-send").click();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("dex_sell_broadcast"))).toBe(true);
    // The app saved the swap and is still sending: the list is read with it waiting.
    await setStatus("awaitingDeposit");
    await sheet.getByRole("button", { name: "Close", exact: true }).click();
    await expect(sheet).toHaveCount(0);
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("sidebar-swap").click();
    await expect(page.getByTestId("dex-sell-sent-unknown")).toBeVisible();
    const before = await reads();
    await emitHistory(page);
    await expect.poll(reads).toBeGreaterThan(before);

    // The network takes it, and the next read of the list is slow.
    await setStatus("pending");
    const releaseList = await page.evaluateHandle(() => {
      const maybe = { shown: false };
      const look = () => {
        if ([...document.querySelectorAll(".dex-order-row")].some((r) => r.textContent!.includes("may have been sent"))) maybe.shown = true;
        requestAnimationFrame(look);
      };
      look();
      return { maybe, resume: window.__dwFixture!.hold("dex_orders", undefined, true) };
    });
    await releaseSend.evaluate((r) => r());
    const row = page.locator(".dex-order-row");
    await expect(row).toContainText("Pending");
    await releaseList.evaluate((l) => l.resume());
    await expect(row).toContainText("Pending");
    expect(await releaseList.evaluate((l) => l.maybe.shown)).toBe(false);
  });

  test(`Transaction details of a swap that may have been sent never ask for a deposit (${theme})`, async ({ page }) => {
    await openSwapConfirmation(page, theme);
    const sheet = page.getByTestId("pay-confirm");
    await sheet.getByTestId("pay-confirm-passphrase").fill("demo");
    await sheet.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("dex-order-detail")).toBeVisible();
    await page.evaluate(() => {
      for (const o of Object.values(window.__dwFixture!.world.swapOrders!).flat()) o.status = "awaitingDeposit";
    });
    await emitHistory(page);
    await expect(page.getByTestId("dex-order-detail")).toHaveAttribute("data-status", "awaitingDeposit");
    await page.getByTestId("sidebar-activity").click();
    await page.locator("button.tx-row", { hasText: "Swap DASH →" }).first().click();
    const swap = page.getByTestId("tx-detail-swap");
    await expect(swap).toContainText("Swap may have been sent");
    await expect(swap).not.toContainText("Awaiting deposit");
    await shot(page, `dex-tx-detail-maybe-sent-${theme}`);
  });

  test(`A swap whose deposit never left is not listed (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "rejected"));
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-failed")).toBeVisible();
    await page.getByTestId("pay-result-back").click();
    await expect(page.getByTestId("dex-sell-review")).toBeVisible();
    await page.getByRole("button", { name: "All swaps" }).first().click();
    await expect(page.getByTestId("dex-portal")).toBeVisible();
    await expect(page.locator(".dex-order-row")).toHaveCount(0);
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`A swap whose broadcast outcome is unknown leaves Review and offers no new quote (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "unknown"));

    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
    await page.getByTestId("pay-result-close").click();

    await expect(page.getByTestId("dex-sell-sent-unknown")).toBeVisible();
    await expect(page.getByTestId("dex-sell-sent-txid")).toHaveText(/^[0-9a-f]{64}$/);
    await expect(page.getByTestId("dex-sell-review")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Refresh quote" })).toHaveCount(0);
    await shot(page, `dex-sell-sent-unknown-${theme}`);

    await page.getByTestId("dex-sell-sent-back").click();
    await expect(page.getByTestId("dex-portal")).toBeVisible();
  });

  test(`A swap confirmation shows the recipient amount first and the debit once (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await page.getByTestId("dex-sell-confirm").click();
    const sheet = page.getByTestId("pay-confirm");
    await expect(sheet.locator(".confirm-amount")).toContainText("1.50");
    const debit = await sheet.getByTestId("pay-confirm-total").locator(".amount-number").textContent();
    expect(debit).not.toBe("1.50");
    expect((await sheet.innerText()).split(debit!)).toHaveLength(2);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_sell_broadcast"));
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(sheet.getByRole("status").filter({ hasText: "Sending…" })).toBeVisible();
    await sheet.getByRole("button", { name: "Close", exact: true }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
    await release.evaluate((resume) => resume());
    await expect(page.getByTestId("dex-order-detail")).toContainText("1.5 DASH");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dex_sell_broadcast"))).toHaveLength(1);
  });

  test(`A lock while a swap deposit is broadcasting opens Swap on it after unlock, and no new swap starts (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_sell_broadcast"));
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Sending…" })).toBeVisible();

    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await expect(page.getByTestId("lock-field")).toBeVisible();
    await page.getByTestId("lock-field").fill("demo");
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await page.getByTestId("sidebar-swap").click();
    await expect(page.getByTestId("dex-sell-sent-unknown")).toBeVisible();
    await expect(page.getByTestId("dex-portal")).toHaveCount(0);
    await expect(page.getByTestId("dex-start-sell")).toHaveCount(0);
    // While the network has not answered, Back stays shut.
    await expect(page.getByTestId("dex-sell-sent-in-flight")).toBeVisible();
    await expect(page.getByTestId("dex-sell-sent-back")).toBeDisabled();
    const txid = await page.getByTestId("dex-sell-sent-txid").innerText();
    await shot(page, `dex-sell-sent-in-flight-${theme}`);

    // The broadcast lands and its order is saved: the swap is listed, and the portal is back.
    await release.evaluate((r) => r());
    await expect(page.getByTestId("dex-portal")).toBeVisible();
    await expect(page.getByTestId("dex-sell-sent-unknown")).toHaveCount(0);
    const orderRow = page.locator(".dex-order-row").first();
    await expect(orderRow).toContainText("1.5 DASH");
    await orderRow.click();
    const details = page.getByTestId("dex-order-detail");
    await expect(details).toContainText(txid);
    await page.getByTestId("dex-order-refresh").click();
    await expect(details).toHaveAttribute("data-status", "swapping");
  });

  test(`A Pay hand-off while a swap's outcome is unread says why it was dropped (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "unknown"));
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
    await page.getByTestId("pay-result-close").click();
    await expect(page.getByTestId("dex-sell-sent-unknown")).toBeVisible();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "ok"));

    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("pay-amount").fill("0.5");
    await page.getByTestId("pay-continue-dex").click();

    await expect(page.getByTestId("toast")).toContainText("A swap may already be sent.");
    await expect(page.getByTestId("dex-sell-sent-unknown")).toBeVisible();
    await expect(page.getByTestId("dex-sell-review")).toHaveCount(0);
    await shot(page, `dex-handoff-dropped-${theme}`);
  });

  test(`A lock while a swap's unknown outcome is shown still opens Swap on it after unlock (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "unknown"));
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-unknown")).toBeVisible();

    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await expect(page.getByTestId("lock-field")).toBeVisible();
    await page.getByTestId("lock-field").fill("demo");
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await page.getByTestId("sidebar-swap").click();

    await expect(page.getByTestId("dex-sell-sent-unknown")).toBeVisible();
    await expect(page.getByTestId("dex-portal")).toHaveCount(0);
    await page.getByTestId("dex-sell-sent-back").click();
    await expect(page.getByTestId("dex-portal")).toBeVisible();
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Buy below the swap minimum shows it in BTC and keeps Continue off (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-buy").click();
    await chooseCoin(page, "dex-asset-BTC.BTC", "btc");

    await page.getByTestId("dex-buy-amount").fill("0.00001");
    await expect(page.getByTestId("dex-buy-quote-slot").getByRole("alert")).toHaveText("The minimum for this swap is 0.000083 BTC.");
    await expect(page.getByTestId("dex-buy-next-refund")).toBeDisabled();
    await shot(page, `dex-buy-below-min-${theme}`);

    await page.getByTestId("dex-buy-amount").fill("0.0001");
    await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
    await expect(page.getByTestId("dex-buy-next-refund")).toBeEnabled();

    await page.getByTestId("dex-buy-next-refund").click();
    await page.getByTestId("dex-buy-refund").fill("0x1234");
    await page.getByRole("button", { name: "Back", exact: true }).click();
    await page.getByTestId("dex-buy-amount").fill("0.0002");
    await expect(page.getByTestId("dex-buy-dry-quote")).toContainText("≈ 0.581108 DASH");
    await expect(page.getByTestId("dex-buy-next-refund")).toBeEnabled();
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Sell keeps Continue off while the quote for the amount fails (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 1360 });
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.evaluate(() => window.__dwFixture!.fail("dex_quote", "none"));
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await expect(page.getByTestId("dex-sell-quote-slot").getByRole("alert")).toBeVisible();
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
    await shot(page, `dex-sell-quote-failed-${theme}`);

    await page.evaluate(() => window.__dwFixture!.fail("dex_quote", null));
    await page.getByTestId("dex-sell-quote-slot").getByRole("button", { name: "Try again" }).click();
    await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
    await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  });
}

const refusedBitcoin = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb";
const bitcoinTypo = "That Bitcoin address has a typo. Check it and try again.";

for (const side of ["sell", "buy"] as const) {
  const refusals = side === "sell" ? ["submission", "dry estimate", "Max"] : ["submission", "dry estimate"];
  for (const refusal of refusals) {
    test(`A refused ${side} address stays out of estimates after a refusal from ${refusal}`, async ({ page }) => {
      await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
      await page.getByTestId("sidebar-swap").click();
      await page.getByTestId(`dex-start-${side}`).click();
      const sell = side === "sell";
      if (!sell) await chooseCoin(page, "dex-asset-BTC.BTC", "btc");
      const next = page.getByTestId(sell ? "dex-sell-next-dest" : "dex-buy-next-refund");
      const address = page.getByTestId(sell ? "dex-sell-address" : "dex-buy-refund");
      const submitAddress = page.getByTestId(sell ? "dex-sell-next-review" : "dex-buy-create-order");
      const back = page.getByTestId(`dex-${side}-flow`).getByRole("button", { name: "Back", exact: true });
      const estimate = page.getByTestId(`dex-${side}-dry-quote`);
      await page.getByTestId(`dex-${side}-amount`).fill(sell ? "1.5" : "0.0001");
      await expect(estimate).toContainText("≈");
      await next.click();
      await address.fill(refusedBitcoin);
      if (refusal === "submission") {
        await submitAddress.click();
        await expect(page.getByText(bitcoinTypo, { exact: true })).toBeVisible();
        if (sell) await back.click();
        await expect(submitAddress).toBeDisabled();
        await back.click();
      } else {
        const calls = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "dex_quote").length);
        const before = await calls();
        const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_quote"));
        await back.click();
        await expect.poll(calls).toBe(before + 1);
        if (refusal === "Max") {
          await page.getByTestId("dex-sell-max").click();
          await expect(page.getByText(bitcoinTypo, { exact: true })).toBeVisible();
        }
        await release.evaluate((done) => done());
        await release.dispose();
      }
      await expect(estimate).toContainText("≈");
      await expect(estimate).not.toHaveClass(/is-loading/);
      await expect(next).toBeEnabled();
      await next.click();
      await expect(page.getByText(bitcoinTypo, { exact: true })).toBeVisible();
      await expect(submitAddress).toBeDisabled();
      if (refusal === "Max") {
        await back.click();
        await expect(estimate).toContainText("≈");
        await expect(page.getByText(bitcoinTypo)).toHaveCount(0);
        await next.click();
      }
      await address.fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
      await expect(submitAddress).toBeEnabled();
      await address.fill(refusedBitcoin);
      await expect(submitAddress).toBeEnabled();
      await submitAddress.click();
      await expect(page.getByText(bitcoinTypo, { exact: true })).toBeVisible();
      if (sell) await back.click();
      await expect(submitAddress).toBeDisabled();
    });
  }
}

const stellarAccount = "GA7QYNF7SOWQ3GLR2BGMZEHXAVIRZA4KVWLTJJFC7MGXUA74P7UJVSGZ";

async function openStellarSell(page: Page) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-swap")).toBeVisible();
  await page.evaluate(() => {
    window.__dwFixture!.world.dexAssets = [{
      id: "STELLAR.USDC", chain: "STELLAR", chainName: "Stellar", symbol: "USDC", name: "USDC",
      decimals: 7, priceUsd: 1, nearAssetId: "nep245:stellar-usdc", mayaAssetId: null,
      supportsBuy: false, supportsSell: true, halted: false, exampleAddress: null,
    }];
  });
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await chooseCoin(page, "dex-asset-STELLAR.USDC");
}

async function expectDestinationPrompt(page: Page, unit = "USDC") {
  const slot = page.getByTestId("dex-sell-quote-slot");
  await expect(slot.getByRole("status")).toHaveText("Enter a destination address.");
  await expect(slot).not.toHaveClass(/is-loading/);
  await expect(slot.locator(".dex-quote-big")).toHaveText(`— ${unit}`);
  await expect(slot.locator("button, [role=alert]")).toHaveCount(0);
  await expect(page.getByTestId("dex-sell-max")).toBeDisabled();
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
}

test("every sellable catalog asset reaches its destination step with and without an example address", async ({ page }) => {
  test.setTimeout(600_000);
  page.setDefaultTimeout(8_000);
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.dexAssets?.length ?? 0)).toBeGreaterThan(0);
  const base = await page.evaluate(() => window.__dwFixture!.world.dexAssets!.map((asset) => ({ ...asset })));
  const syntheticUnknown = {
    id: "UNKNOWN.UNKNOWN",
    symbol: "UNK",
    name: "Unknown chain coin",
    chain: "UNKNOWN",
    chainName: "Unknown",
    decimals: 8,
    priceUsd: 1,
    nearAssetId: "nep141:unknown.fixture",
    mayaAssetId: null,
    supportsBuy: false,
    supportsSell: true,
    halted: false,
    exampleAddress: null,
  };
  const all = [...base.filter((asset) => asset.supportsSell && !asset.halted).map((asset) => asset.id), syntheticUnknown.id];
  const chooseAllCoin = async (id: string) => {
    await page.getByTestId("dex-asset-fold").click();
    const showAll = page.getByTestId("dex-picker-show-all");
    if (await showAll.count()) await showAll.click();
    await page.getByTestId("dex-asset-popover").getByTestId(`dex-asset-${id}`).click();
  };
  const failures: string[] = [];
  for (const withExample of [true, false]) {
    await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
    await expect(page.getByTestId("sidebar-swap")).toBeVisible();
    await page.evaluate(({ base, syntheticUnknown, withExample }) => {
      window.__dwFixture!.world.dexAssets = [...base, syntheticUnknown].map((asset) => ({
        ...asset,
        exampleAddress: withExample ? asset.exampleAddress : null,
      }));
    }, { base, syntheticUnknown, withExample });
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    for (const id of all) {
      try {
        await chooseAllCoin(id);
        await page.getByTestId("dex-sell-amount").fill("0.1");
        const slot = page.getByTestId("dex-sell-quote-slot");
        const estimate = page.getByTestId("dex-sell-dry-quote");
        if (withExample && base.find((asset) => asset.id === id)?.exampleAddress) await expect(estimate).toContainText("≈", { timeout: 5_000 });
        else {
          await expect(slot.getByRole("status")).toHaveText("Enter a destination address.", { timeout: 5_000 });
          await expect(slot.locator(".dex-quote-big")).toHaveText(/— \S+/, { timeout: 5_000 });
        }
        await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled({ timeout: 5_000 });
        await page.getByTestId("dex-sell-next-dest").click();
        await page.getByTestId("dex-sell-flow").getByRole("button", { name: "Back", exact: true }).click();
        await expect(page.getByTestId("dex-sell-amount")).toHaveValue("0.1");
      } catch (error) {
        failures.push(`${id} (${withExample ? "example" : "no example"}): ${error instanceof Error ? error.message : String(error)}`);
        if (await page.getByTestId("dex-sell-flow").count()) {
          await page.getByTestId("dex-sell-flow").getByRole("button", { name: "Back", exact: true }).click().catch(() => undefined);
        }
      }
    }
  }
  expect(failures, failures.join(", ")).toEqual([]);
});

test("Stellar USDC waits for a destination, then quotes the amount and address on Review", async ({ page }) => {
  await openStellarSell(page);
  const amount = page.getByTestId("dex-sell-amount");
  const next = page.getByTestId("dex-sell-next-dest");
  const send = page.getByTestId("dex-sell-confirm");
  const summary = page.getByTestId("dex-sell-summary-line");
  await amount.fill("0");
  await expect(next).toBeDisabled();
  await amount.fill("100000");
  await expect(next).toBeDisabled();
  await amount.fill("1.5");
  await expectDestinationPrompt(page);
  await next.click();
  await expect(page.getByTestId("dex-sell-next-review")).toBeDisabled();
  await page.getByTestId("dex-sell-address").fill(stellarAccount);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(summary).toContainText("1.5 DASH");
  await expect(send).toBeEnabled();

  await page.getByTestId("dex-sell-review").getByRole("button", { name: "Amount", exact: true }).click();
  await expect(amount).toHaveValue("1.5");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
  await expect(page.getByTestId("dex-sell-max")).toBeEnabled();
  await amount.fill("1.25");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("≈");
  await next.click();
  await page.getByTestId("dex-sell-address").fill("GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_quote"));
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-quoting")).toBeVisible();
  await expect(summary).toHaveCount(0);
  await expect(send).toBeDisabled();
  await release.evaluate((done) => done());
  await release.dispose();
  await expect(summary).toContainText("1.25 DASH");
  await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText("GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN");
  await expect(send).toBeEnabled();
});

test("Stellar USDC checks a fixed receive amount against the balance on Review", async ({ page }) => {
  await openStellarSell(page);
  await page.getByTestId("dex-sell-unit-asset").click();
  await page.getByTestId("dex-sell-amount").fill("100000");
  await expectDestinationPrompt(page, "DASH");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(stellarAccount);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("100000 USDC");
  await expect(page.getByTestId("dex-sell-review").getByRole("alert")).toContainText(/balance|insufficient funds/i);
  await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
});

test("Stellar USDC shows a live minimum and lets the user correct the amount", async ({ page }) => {
  await openStellarSell(page);
  await page.getByTestId("dex-sell-amount").fill("0.001");
  await expectDestinationPrompt(page);
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(stellarAccount);
  await page.evaluate(() => window.__dwFixture!.fail("dex_quote", "dexSellLimit"));
  await page.getByTestId("dex-sell-next-review").click();
  const review = page.getByTestId("dex-sell-review");
  await expect(review.getByRole("alert")).toContainText(/swap minimum is 0\.0020* DASH/);
  await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.fail("dex_quote", null));
  await review.getByRole("button", { name: "Amount", exact: true }).click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("0.001");
  await page.getByTestId("dex-sell-amount").fill("1");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
});

for (const chain of ["XRP", "STELLAR"] as const) {
  test(`A ${chain} destination can get a fresh quote without retyping`, async ({ page }) => {
    const xrp = chain === "XRP";
    const address = xrp ? "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh" : stellarAccount;
    const reason = xrp ? "No quote for this XRP address. It may need a destination tag, which swaps can't send."
      : "This Stellar address can't receive USDC yet. Add USDC in its wallet first.";
    const warning = page.getByText(xrp ? "This XRP address may need a destination tag, which swaps can't send." : reason, { exact: true });
    if (xrp) {
      await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
      await page.getByTestId("sidebar-swap").click();
      await page.getByTestId("dex-start-sell").click();
      await chooseCoin(page, "dex-asset-XRP.XRP");
    } else await openStellarSell(page);
    const next = page.getByTestId("dex-sell-next-dest");
    const review = page.getByTestId("dex-sell-next-review");
    const back = page.getByTestId("dex-sell-flow").getByRole("button", { name: "Back", exact: true });
    const estimate = page.getByTestId("dex-sell-dry-quote");
    await page.getByTestId("dex-sell-amount").fill("1.5");
    if (xrp) await expect(estimate).toContainText("≈");
    await next.click();
    await page.getByTestId("dex-sell-address").fill(address);
    await page.evaluate((text) => { window.__dwFixture!.world.dexAddressRefusal = text; }, reason);
    if (xrp) {
      await back.click();
      await expect(estimate).toContainText("≈");
      await next.click();
    } else {
      await review.click();
      await expect(warning).toBeVisible();
      await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
      await back.click();
      await back.click();
      await expect(page.getByTestId("dex-sell-amount")).toHaveValue("1.5");
      await expectDestinationPrompt(page);
      await next.click();
      await expect(page.getByTestId("dex-sell-address")).toHaveValue(address);
    }
    await expect(warning).toBeVisible();
    await expect(review).toBeEnabled();
    await page.evaluate(() => { delete window.__dwFixture!.world.dexAddressRefusal; });
    await review.click();
    await expect(page.getByTestId("dex-sell-summary-line")).toBeVisible();
    await back.click();
    await expect(page.getByTestId("dex-sell-address")).toHaveValue(address);
    await expect(warning).toHaveCount(0);
  });
}

test("Buy retries the same refund address and clears its refusal on a coin change", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-buy").click();
  await chooseCoin(page, ETH_USDC, "usdc");
  const address = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
  const create = page.getByTestId("dex-buy-create-order");
  const next = page.getByTestId("dex-buy-next-refund");
  const warning = page.getByText("The refund address isn't a valid Ethereum address. Check it and try again.", { exact: true });
  await page.getByTestId("dex-buy-amount").fill("5");
  await next.click();
  await page.getByTestId("dex-buy-refund").fill(address);
  await page.evaluate(() => {
    window.__dwFixture!.world.dexAddressRefusal = "That refund address isn't a valid Ethereum address. Check it and try again.";
  });
  for (let attempt = 0; attempt < 2; attempt++) {
    const calls = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dex_quote").length);
    const before = await calls();
    await create.click();
    await expect.poll(calls).toBe(before + 1);
    await expect(warning).toBeVisible();
    await expect(create).toBeEnabled();
  }
  await page.getByTestId("dex-buy-flow").getByRole("button", { name: "Back", exact: true }).click();
  await expect(page.getByTestId("dex-buy-dry-quote")).toContainText("≈");
  await page.evaluate(() => { delete window.__dwFixture!.world.dexAddressRefusal; });
  await chooseCoin(page, ARB_USDC, "usdc");
  await page.getByTestId("dex-buy-amount").fill("5");
  await next.click();
  await expect(page.getByTestId("dex-buy-refund")).toHaveValue(address);
  await expect(warning).toHaveCount(0);
  await create.click();
  await expect(page.getByTestId("dex-buy-deposit")).toBeVisible();
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`A failed status refresh clears once a later status check succeeds (${theme})`, async ({ page }) => {
    await page.clock.install();
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("1.5");
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await page.getByTestId("dex-sell-confirm").click();
    const pass = page.getByTestId("pay-confirm-passphrase");
    if (await pass.isVisible()) await pass.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("dex-sell-progress")).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.fail("dex_refresh_order", "none"));

    const detail = page.getByTestId("dex-order-detail");
    const status = await detail.getAttribute("data-status");
    await page.getByTestId("dex-order-refresh").click();
    const refreshError = detail.getByRole("alert").filter({ hasText: "Could not read how this swap is doing. Look again later." });
    await expect(refreshError).toBeVisible();
    await shot(page, `dex-order-refresh-failed-${theme}`);

    await page.evaluate(() => window.__dwFixture!.fail("dex_refresh_order", null));
    await page.clock.runFor(5_000);
    await expect(detail).not.toHaveAttribute("data-status", status!);
    await expect(refreshError).toHaveCount(0);
    await shot(page, `dex-order-refresh-recovered-${theme}`);
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Swap amount fields say what is wrong with the amount (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    const sellAmount = page.getByTestId("dex-sell-amount");
    const sellNext = page.getByTestId("dex-sell-next-dest");
    await expect(sellNext).toBeAttached();
    const sellNextTop = (await sellNext.boundingBox())!.y;
    const sellError = page.getByTestId("dex-sell-flow").locator(".field-error");

    await sellAmount.fill("1,000");
    await expect(sellError).toHaveText("Use a dot (.) for decimals.");
    await expect(sellAmount).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
    expect(Math.abs((await sellNext.boundingBox())!.y - sellNextTop)).toBeLessThanOrEqual(2);
    await shot(page, `dex-sell-amount-comma-${theme}`);

    await sellAmount.fill("0.000000001");
    await expect(sellError).toHaveText("DASH has at most 8 decimal places.");
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
    await expect(page.getByTestId("dex-sell-quote-slot")).toBeVisible();
    expect(Math.abs((await sellNext.boundingBox())!.y - sellNextTop)).toBeLessThanOrEqual(2);
    await shot(page, `dex-sell-amount-decimals-${theme}`);

    await sellAmount.fill("abc");
    await expect(sellError).toHaveText("Enter a number.");
    await sellAmount.fill("0");
    await expect(sellError).toHaveText("Enter an amount greater than 0.");

    await page.getByTestId("dex-sell-flow").getByRole("button", { name: "Back", exact: true }).click();
    await page.getByTestId("dex-start-buy").click();
    await chooseCoin(page, ARB_USDC, "usdc");
    const buyAmount = page.getByTestId("dex-buy-amount");
    await buyAmount.fill("5.1234567");
    const buyError = page.getByTestId("dex-buy-flow").locator(".field-error");
    await expect(buyError).toHaveText("USDC has at most 6 decimal places.");
    await expect(buyAmount).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByTestId("dex-buy-next-refund")).toBeDisabled();
    await page.waitForTimeout(500);
    await expect(page.getByTestId("dex-buy-quote-slot")).toBeVisible();
    await shot(page, `dex-buy-amount-decimals-${theme}`);

    await buyAmount.fill("abc");
    await expect(buyError).toHaveText("Enter a number.");
    await buyAmount.fill("5.123456");
    await expect(buyError).toHaveCount(0);
    await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
    await expect(page.getByTestId("dex-buy-next-refund")).toBeEnabled();
  });
}

const ETH_USDC = "dex-asset-ETH.USDC-0XA0B86991C6218B36C1D19D4A2E9EB0CE3606EB48";
const ARB_USDC = "dex-asset-ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831";
const LAUSDC = "dex-asset-ETH.LAUSDC-0x000000000000000000000000000000000000f1c1";
const BASE_LOOKALIKE = "dex-asset-BASE.USDC-0x000000000000000000000000000000000000f1c2";
const GTUSDCP = "dex-asset-ETH.GTUSDCP-0x000000000000000000000000000000000000f1c3";

const top = async (l: Locator) => (await l.boundingBox())!.y;

for (const theme of FUNCTIONAL_THEMES) {
  test(`Swap step 1 picks the token first, names the amount by it, and marks lookalike tokens (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-buy").click();
    const buy = page.getByTestId("dex-buy-flow");
    const coin = page.getByTestId("dex-asset-fold");
    const search = page.getByLabel("Search coins");
    const buyAmount = page.getByTestId("dex-buy-amount");
    await expect(page.getByTestId("dex-selected-asset")).toContainText("BTC");
    await expect(buy.getByText("You send (BTC)", { exact: true })).toBeVisible();
    expect(await top(coin)).toBeLessThan(await top(buyAmount));
    expect(await top(buyAmount)).toBeLessThan(await top(page.getByTestId("dex-buy-quote-slot")));

    // The picker hides the unpriced lookalike, lists canonical USDC first and marks the rest Unverified.
    await coin.click();
    await expect(search).toBeFocused();
    await search.fill("usdc");
    const rows = page.getByRole("listbox", { name: "Pay with" }).getByRole("option");
    await expect(rows).toHaveCount(4);
    expect(await rows.evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")))).toEqual([ETH_USDC, ARB_USDC, LAUSDC, BASE_LOOKALIKE]);
    for (const id of [ETH_USDC, ARB_USDC]) await expect(page.getByTestId(id).getByTestId("dex-asset-unverified")).toHaveCount(0);
    for (const id of [LAUSDC, BASE_LOOKALIKE]) await expect(page.getByTestId(id).getByTestId("dex-asset-unverified")).toHaveText("Unverified");
    await expect(page.getByTestId(GTUSDCP)).toHaveCount(0);
    await shot(page, `dex-picker-usdc-${theme}`);
    await page.getByRole("button", { name: "Show 1 more without a price" }).click();
    await expect(page.getByTestId(GTUSDCP).getByTestId("dex-asset-unverified")).toBeVisible();
    await expect(rows.last()).toHaveAttribute("data-canonical", "false");
    await page.getByRole("button", { name: "Hide coins without a price" }).click();
    await expect(page.getByTestId(GTUSDCP)).toHaveCount(0);

    // A lookalike stays marked where the order is placed, with its full contract.
    await page.getByTestId(LAUSDC).click();
    await expect(page.getByTestId("dex-asset-popover")).toHaveCount(0);
    await expect(buyAmount).toBeFocused();
    await expect(page.getByTestId("dex-selected-asset").getByTestId("dex-asset-unverified")).toBeVisible();
    await expect(buy.getByText("You send (LAUSDC)", { exact: true })).toBeVisible();
    await buyAmount.fill("5");
    await page.getByTestId("dex-buy-next-refund").click();
    await expect(page.getByTestId("dex-unverified-notice")).toContainText("0x000000000000000000000000000000000000f1c1");
    await buy.getByRole("button", { name: "Back", exact: true }).click();
    await expect(buyAmount).toHaveValue("5");

    // A new token clears Buy's amount: the label never names the old token, and no old quote stays.
    await chooseCoin(page, ARB_USDC);
    await expect(buy.getByText("You send (USDC)", { exact: true })).toBeVisible();
    await buyAmount.fill("5");
    await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
    await chooseCoin(page, "dex-asset-BTC.BTC", "btc");
    await expect(buyAmount).toHaveValue("");
    await expect(buy.getByText("You send (BTC)", { exact: true })).toBeVisible();
    await expect(page.getByTestId("dex-buy-quote-slot")).toBeVisible();
    await expect(page.getByTestId("dex-buy-next-refund")).toBeDisabled();

    await buy.getByRole("button", { name: "Back", exact: true }).click();
    await page.getByTestId("dex-start-sell").click();
    const sell = page.getByTestId("dex-sell-flow");
    const sellAmount = page.getByTestId("dex-sell-amount");
    expect(await top(coin)).toBeLessThan(await top(sellAmount));
    expect(await top(sellAmount)).toBeLessThan(await top(page.getByTestId("dex-sell-quote-slot")));
    await expect(sell.getByRole("button", { name: "Max", exact: true })).toBeVisible();
    await sellAmount.fill("1.5");
    await expect(sell.getByTestId("dex-sell-unit-asset")).toHaveText("BTC");
    await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("BTC");
    await chooseCoin(page, ETH_USDC, "usdc");
    await expect(sellAmount).toHaveValue("1.5");
    await expect(sell.getByTestId("dex-sell-unit-asset")).toHaveText("USDC");
    await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
    await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Swap step 1 collapses the coin list to the coin on a pick and asks for the amount (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-swap").click();
    for (const [side, next] of [["sell", "dex-sell-next-dest"], ["buy", "dex-buy-next-refund"]] as const) {
      await page.getByTestId(`dex-start-${side}`).click();
      const coin = page.getByTestId("dex-asset-fold");
      const list = page.getByTestId("dex-asset-popover");
      const search = page.getByLabel("Search coins");
      const amount = page.getByTestId(`dex-${side}-amount`);
      const go = page.getByTestId(next);
      const slot = page.getByTestId(`dex-${side}-quote-slot`);
      await expect(slot).toContainText("Enter an amount to get a quote.");
      await expect(go).toBeDisabled();
      await expect(go).toHaveAccessibleDescription("Enter an amount to get a quote.");
      await shot(page, `dex-${side}-choose-closed-${theme}`);

      const goTop = await top(go);
      const rowBox = (await coin.boundingBox())!;
      await coin.click();
      await expect(search).toBeFocused();
      await expect(list).toBeVisible();
      expect(Math.abs((await top(go)) - goTop)).toBeLessThanOrEqual(1);
      await shot(page, `dex-${side}-choose-open-${theme}`);
      await search.fill("zzzz");
      await expect(list.getByText("No matching assets.")).toBeVisible();
      await expect(search).toHaveAttribute("aria-expanded", "false");
      expect(await seriousAxeViolations(page)).toEqual([]);
      // Enter never picks an unverified token no one highlighted.
      await search.fill("lausdc");
      await expect(list.getByRole("option")).toHaveCount(1);
      await page.keyboard.press("Enter");
      await expect(list).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(list).toHaveCount(0);
      await expect(coin).toBeFocused();
      expect(await coin.boundingBox()).toEqual(rowBox);

      // A press anywhere else closes it too, and the arrow keys pick.
      await coin.click();
      await page.getByRole("heading", { name: side === "sell" ? "Sell Dash" : "Buy Dash" }).click();
      await expect(list).toHaveCount(0);
      await coin.click();
      await page.locator(".dex-asset-search .search-icon").click();
      await expect(search).toBeFocused();
      await page.keyboard.type("eth");
      await page.keyboard.press("ArrowDown");
      await expect(list.locator(".is-active")).toHaveCount(1);
      await page.keyboard.press("Enter");
      await expect(list).toHaveCount(0);
      await expect(amount).toBeFocused();

      await chooseCoin(page, ETH_USDC, "usdc");
      await expect(coin).toContainText("USDC");
      await expect(coin).toContainText("Ethereum");
      await expect(amount).toBeFocused();
      await shot(page, `dex-${side}-choose-picked-${theme}`);
      await page.keyboard.type("1");
      await expect(page.getByTestId(`dex-${side}-dry-quote`)).toBeVisible();
      await expect(go).toBeEnabled();
      expect(Math.abs((await top(go)) - goTop)).toBeLessThanOrEqual(1);
      await page.getByRole("button", { name: "Back", exact: true }).click();
    }
  });
}

const SELL_DESTINATION = "0x000000000000000000000000000000000000f1c4";

/** Sell USDC on Arbitrum from the Dash wallet alone: nothing in Shielded, which a swap also counts on. */
async function openArbitrumSell(page: Page, scenario = "funded") {
  await page.goto(fixtureUrl(scenario, "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").waitFor();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.balance = "0";
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
  });
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await chooseCoin(page, ARB_USDC);
}

async function enterArbitrumReview(page: Page) {
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(SELL_DESTINATION);
  await page.getByTestId("dex-sell-next-review").click();
}

async function reviewArbitrumSell(page: Page) {
  await enterArbitrumReview(page);
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
}

async function setSellProvider(page: Page, provider: DexProvider) {
  await page.evaluate((p) => {
    window.__dwFixture!.world.dexSellProvider = p;
  }, provider);
}

test("A fixed USDC payment uses the quoted DASH deposit through refresh and send", async ({ page }) => {
  await openArbitrumSell(page);
  await setSellProvider(page, "maya");
  await page.getByTestId("dex-sell-unit-asset").click();
  const receive = page.getByTestId("dex-sell-amount");
  await expect(receive).toHaveAccessibleName("Amount (USDC)");
  await receive.fill("10.0000001");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await expect(page.getByRole("alert")).toContainText("USDC has at most 6 decimal places.");
  await receive.fill("10");
  await expect(page.getByTestId("dex-sell-amount-other")).toContainText("0.3157 DASH");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("NEAR Intents");
  await reviewArbitrumSell(page);
  await page.getByRole("button", { name: "Refresh quote" }).click();
  await expect(page.getByTestId("dex-sell-summary-line")).toHaveText("0.3157406 DASH → 10 USDC");
  await expect(page.locator(".detail-row").filter({ hasText: "Minimum received" })).toContainText("10 USDC");
  await page.getByTestId("dex-sell-confirm").click();
  const pass = page.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("dex-order-detail")).toContainText("0.3157406 DASH");
  await expect(page.getByTestId("dex-order-detail")).toContainText("10 USDC");
});

async function setUsdPrice(page: Page, value: string) {
  await page.evaluate((price) => {
    const fixture = window.__dwFixture!;
    fixture.world.rates.cached = fixture.world.rates.cached.map((row) => row.code === "USD" ? { ...row, price } : row);
    fixture.emit({ kind: "rates" });
  }, value);
}

test("Swap keeps one duff in DASH when it would display as zero USD", async ({ page }) => {
  await openArbitrumSell(page, "fiat");
  const amount = page.getByTestId("dex-sell-amount");
  await amount.fill("0.00000001");
  await page.getByTestId("dex-sell-unit-fiat").click();
  await expect(amount).toHaveAccessibleName("Amount (DASH)");
  await expect(amount).toHaveValue("0.00000001");
});

test("A price update while Swap Max is pending does not cancel Max", async ({ page }) => {
  await openArbitrumSell(page, "fiat");
  const amount = page.getByTestId("dex-sell-amount");
  await page.getByTestId("dex-sell-unit-fiat").click();
  await amount.fill("20.00");
  await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_sell_max"));
  await page.getByTestId("dex-sell-max").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("dex_sell_max"))).toBe(true);
  await setUsdPrice(page, "20.00");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("32.305 USDC");
  await release.evaluate((reply) => reply());
  await expect(amount).toHaveAccessibleName("Amount (DASH)");
  await expect(amount).toHaveValue(/^30\.1963/);
});

test("Swap reprices typed fiat but keeps the reviewed deposit and switched DASH amount", async ({ page }) => {
  await openArbitrumSell(page, "fiat");
  const amount = page.getByTestId("dex-sell-amount");
  await amount.fill("1");
  await page.getByTestId("dex-sell-unit-fiat").click();
  await setUsdPrice(page, "40.00");
  await expect(amount).toHaveValue("40.00");
  await amount.fill("20.00");
  const quote = page.getByTestId("dex-sell-dry-quote");
  await expect(quote).toContainText("16.1525 USDC");
  await setUsdPrice(page, "20.00");
  await expect(quote).toContainText("32.305 USDC");
  await expect(amount).toHaveValue("20.00");
  await reviewArbitrumSell(page);
  await setUsdPrice(page, "10.00");
  await page.getByRole("button", { name: "Refresh quote" }).click();
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1 DASH →");
  await page.getByRole("button", { name: "Amount", exact: true }).click();
  await expect(quote).toContainText("64.61 USDC");
});

test("Switching the fixed side requotes, and changing tokens drops a receive target", async ({ page }) => {
  await openArbitrumSell(page);
  const amount = page.getByTestId("dex-sell-amount");
  const token = page.getByTestId("dex-sell-unit-asset");
  await page.getByTestId("dex-sell-unit-fiat").click();
  await expect(amount).toHaveAccessibleName("Amount (USD)");
  await amount.fill("32.50");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("32.305 USDC");
  await page.getByTestId("dex-sell-unit-dash").click();
  await expect(amount).toHaveValue("1");
  await token.click();
  await expect(amount).toHaveValue("32.305");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("1.02 DASH");
  await page.getByTestId("dex-sell-unit-dash").click();
  await expect(amount).toHaveValue("1");
  await token.click();
  await amount.fill("10");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("0.3157406 DASH");
  await page.getByTestId("dex-sell-unit-dash").click();
  await expect(amount).toHaveValue("0.3157406");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
  await token.click();
  await expect(amount).toHaveValue("10");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  await amount.fill("1000");
  await expect(page.getByTestId("dex-sell-flow")).toContainText("More than your available balance.");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await chooseCoin(page, "dex-asset-MAYA.CACAO");
  await expect(token).toBeDisabled();
  await expect(amount).toHaveValue("");
  await expect(amount).toHaveAccessibleName("Amount (DASH)");
});

test("A late receive quote cannot replace the same number entered in DASH", async ({ page }) => {
  await openArbitrumSell(page);
  const amount = page.getByTestId("dex-sell-amount");
  const quotes = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "dex_quote").length);
  const before = await quotes();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_quote"));
  await page.getByTestId("dex-sell-unit-asset").click();
  await amount.fill("10");
  await expect.poll(quotes).toBe(before + 1);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await page.getByTestId("dex-sell-unit-dash").click();
  await expect(amount).toHaveValue("");
  await amount.fill("10");
  await release.evaluate((done) => done());
  await release.dispose();
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("323.05 USDC");
  await reviewArbitrumSell(page);
  await expect(page.getByTestId("dex-sell-summary-line")).toHaveText("10 DASH → ≈ 323.05 USDC");
});

test("Sell shows the current provider while the estimate and Review change routes", async ({ page }) => {
  const pauseTime = new Date("2026-01-01T12:00:00Z");
  await page.clock.install({ time: pauseTime.getTime() - 60_000 });
  await openArbitrumSell(page);
  await setSellProvider(page, "maya");
  const amount = page.getByTestId("dex-sell-amount");
  const estimate = page.getByTestId("dex-sell-dry-quote");
  await amount.fill("1");
  await expect(estimate).toContainText("Maya Protocol");

  await setSellProvider(page, "near");
  await page.clock.pauseAt(pauseTime);
  await amount.fill("2");
  expect(await page.getByTestId("dex-sell-flow").getByText("Maya Protocol · ~2 min", { exact: true }).count()).toBe(0);
  await page.clock.resume();
  await expect(estimate).toContainText("NEAR Intents");
  await expect(estimate).not.toContainText("Maya Protocol");

  await reviewArbitrumSell(page);
  const review = page.getByTestId("dex-sell-review");
  await expect(review.getByText("NEAR Intents", { exact: true })).toBeVisible();

  await setSellProvider(page, "maya");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_quote"));
  await review.getByRole("button", { name: "Refresh quote" }).click();
  await expect(review.getByText("NEAR Intents", { exact: true })).toHaveCount(0);
  await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
  await release.evaluate((done) => done());
  await release.dispose();
  await expect(review.getByText("Maya Protocol", { exact: true })).toBeVisible();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

test("Sell sends and records the reviewed quote without requoting on reconnect", async ({ page }) => {
  await openArbitrumSell(page);
  await page.getByTestId("dex-sell-amount").fill("1");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("NEAR Intents");
  await setSellProvider(page, "maya");
  await reviewArbitrumSell(page);

  const review = page.getByTestId("dex-sell-review");
  await expect(review.getByText("Maya Protocol", { exact: true })).toBeVisible();
  const deposit = await review.getByTestId("dex-sell-deposit-shown").innerText();
  const memo = await review.locator(".detail-row").filter({ hasText: "Swap memo" }).locator(".dex-mono").innerText();
  const summary = await review.getByTestId("dex-sell-summary-line").innerText();
  const quoteCalls = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dex_quote").length);
  const reviewedCalls = await quoteCalls();

  await page.getByTestId("dex-sell-confirm").click();
  await expect(page.getByTestId("pay-confirm")).toContainText(deposit);
  await setSellProvider(page, "near");
  await page.evaluate(() => {
    window.dispatchEvent(new Event("offline"));
    window.dispatchEvent(new Event("online"));
  });

  const pass = page.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  const orderDetail = page.getByTestId("dex-order-detail");
  await expect(orderDetail).toHaveAttribute("data-status", "pending");
  const order = await page.evaluate(async () => {
    const { invoke } = (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<DexOrder[]> } }).__TAURI_INTERNALS__;
    const walletId = window.__dwFixture!.world.wallets[0]!.summary.walletId;
    return (await invoke("dex_orders", { walletId }))[0]!;
  });
  expect(order).toMatchObject({
    provider: "maya",
    fromAmount: "1",
    depositAddress: deposit,
    depositMemo: memo,
    toAddress: SELL_DESTINATION,
  });
  expect(summary).toBe(`${order.fromAmount} DASH → ≈ ${order.expectedToAmount} USDC`);
  expect(order.explorerUrl).toBe(`https://www.mayascan.org/tx/${order.dashTxid!.toUpperCase()}`);
  await orderDetail.getByTestId("dex-order-refresh").click();
  await expect(orderDetail).toHaveAttribute("data-status", "swapping");
  await expect(orderDetail.getByText("Maya Protocol", { exact: true })).toBeVisible();
  expect(await quoteCalls()).toBe(reviewedCalls);
});

test("Sell discards a queued balance estimate when Review refreshes to another provider", async ({ page }) => {
  await openArbitrumSell(page);
  await page.getByTestId("dex-sell-amount").fill("1");
  await reviewArbitrumSell(page);

  const review = page.getByTestId("dex-sell-review");
  await expect(review.getByText("NEAR Intents", { exact: true })).toBeVisible();
  const nearDeposit = await review.getByTestId("dex-sell-deposit-shown").innerText();
  const calls = (command: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((call) => call === c).length, command);
  const balanceUpdate = () => page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const { walletId, balances } = fixture.world.wallets[0]!.summary;
    fixture.emit({ kind: "balances", network: fixture.world.launch.network.dirName, walletId, balances });
  });
  const estimates = await calls("draft_estimate");
  const closes = await calls("close_draft");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_estimate"));
  await balanceUpdate();
  await expect.poll(() => calls("draft_estimate")).toBe(estimates + 1);

  const balances = await calls("balance");
  await balanceUpdate();
  await expect.poll(() => calls("balance")).toBeGreaterThan(balances);
  expect(await calls("draft_estimate")).toBe(estimates + 1);

  await setSellProvider(page, "maya");
  await review.getByRole("button", { name: "Refresh quote" }).click();
  await expect(review.getByText("Maya Protocol", { exact: true })).toBeVisible();
  const mayaDeposit = await review.getByTestId("dex-sell-deposit-shown").innerText();
  expect(mayaDeposit).not.toBe(nearDeposit);
  await expect.poll(() => calls("close_draft")).toBe(closes + 1);
  await release.evaluate((done) => done());
  await release.dispose();

  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  const draftAddresses = await page.evaluate(() =>
    Object.values(window.__dwFixture!.world.send.drafts).map((draft) => draft.recipients[0]?.address),
  );
  expect(draftAddresses).toEqual([mayaDeposit]);
  expect(await calls("draft_estimate")).toBe(estimates + 2);
});

test("Reopening Sell requests a fresh live quote while the previous visit's quote is pending", async ({ page }) => {
  await openArbitrumSell(page);
  const amount = page.getByTestId("dex-sell-amount");
  await amount.fill("1");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("NEAR Intents");
  const quotes = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "dex_quote").length);
  const beforeReview = await quotes();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_quote"));
  await enterArbitrumReview(page);
  await expect(page.getByTestId("dex-sell-quoting")).toBeVisible();
  await expect.poll(quotes).toBe(beforeReview + 1);
  await page.getByRole("button", { name: "All swaps", exact: true }).click();

  await setSellProvider(page, "maya");
  await page.getByTestId("dex-start-sell").click();
  await amount.fill("1");
  await enterArbitrumReview(page);
  const review = page.getByTestId("dex-sell-review");
  await expect(review).toBeVisible();
  await release.evaluate((done) => done());
  await release.dispose();

  await expect(review.getByText("Maya Protocol", { exact: true })).toBeVisible();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

test("Reopening Sell estimates its own draft when the new quote has identical terms", async ({ page }) => {
  await page.clock.setFixedTime(new Date());
  await openArbitrumSell(page);
  const amount = page.getByTestId("dex-sell-amount");
  await amount.fill("1");
  await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_prepare_sell_draft"));
  const calls = (command: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((call) => call === c).length, command);
  await enterArbitrumReview(page);
  const deposit = page.getByTestId("dex-sell-deposit-shown");
  const firstDeposit = await deposit.innerText();
  await expect.poll(() => calls("dex_prepare_sell_draft")).toBe(1);
  await page.getByRole("button", { name: "All swaps", exact: true }).click();

  await page.getByTestId("dex-start-sell").click();
  await amount.fill("1");
  await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
  const quotes = await calls("dex_quote");
  await enterArbitrumReview(page);
  await expect.poll(() => calls("dex_quote")).toBe(quotes + 1);
  await expect(deposit).toHaveText(firstDeposit);
  await release.evaluate((done) => done());
  await release.dispose();
  await expect.poll(() => calls("close_draft")).toBe(1);

  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  expect(await calls("dex_prepare_sell_draft")).toBe(2);
});

test("Reopening Sell does not show a payment result from a previous visit interrupted before broadcast", async ({ page }) => {
  await page.clock.setFixedTime(new Date());
  await openArbitrumSell(page);
  await page.getByTestId("dex-sell-amount").fill("1");
  await reviewArbitrumSell(page);
  const deposit = page.getByTestId("dex-sell-deposit-shown");
  const reviewedAddress = await deposit.innerText();
  const calls = (command: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((call) => call === c).length, command);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
  await page.getByTestId("dex-sell-confirm").click();
  const pass = page.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => calls("authorize")).toBe(1);

  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  const unlock = page.getByTestId("lock-field");
  await unlock.fill("demo");
  await unlock.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await chooseCoin(page, ARB_USDC);
  await page.getByTestId("dex-sell-amount").fill("1");
  await enterArbitrumReview(page);
  await expect(deposit).toHaveText(reviewedAddress);

  await release.evaluate((done) => done());
  await release.dispose();
  await expect.poll(() => calls("revoke_grant")).toBeGreaterThan(0);
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  await expect(page.getByTestId("pay-result-failed")).toHaveCount(0);
  expect(await calls("dex_sell_broadcast")).toBe(0);
});

test("on testnet Swap is a preview: the pair, live quotes and the review, its last step off with one line", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "dark", "&network=testnet"));
  await page.getByTestId("sidebar-swap").click();
  const calls = (command: string) => page.evaluate((name) => window.__dwFixture!.calls.filter((c) => c === name).length, command);
  await expect(page.getByTestId("dex-portal")).toBeVisible();
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1.5 DASH");
  await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
  await expect(page.getByTestId("dex-preview-note")).toHaveText("Swaps run on mainnet.");
  await expect(page.getByTestId("dex-sell-deposit-shown")).toHaveCount(0);
  // Only the preview's dry quotes: no live quote, no deposit, nothing prepared or kept.
  expect(await calls("dex_preview_quote")).toBeGreaterThan(0);
  for (const command of ["dex_quote", "dex_prepare_sell_draft", "dex_sell_broadcast"]) expect(await calls(command)).toBe(0);

  await page.getByRole("button", { name: "All swaps" }).first().click();
  await page.getByTestId("dex-start-buy").click();
  await page.getByTestId("dex-buy-amount").fill("0.01");
  await expect(page.getByTestId("dex-buy-dry-quote")).toBeVisible();
  await page.getByTestId("dex-buy-next-refund").click();
  await page.getByTestId("dex-buy-refund").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await expect(page.getByTestId("dex-buy-create-order")).toBeDisabled();
  await expect(page.getByTestId("dex-preview-note")).toHaveText("Swaps run on mainnet.");
  expect(await calls("dex_quote")).toBe(0);
});
