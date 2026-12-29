import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";

/** Opens Swap; a DASH is worth `usd` at the wallet's own price, or it has none. */
async function openSwap(page: Page, usd: string | null, payout?: number) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").click();
  await page.evaluate(([price, share]) => {
    const f = window.__dwFixture!;
    f.world.rates.settings = { enabled: price !== null, currency: "USD", disclosed: true };
    f.world.rates.cached = price === null ? [] : [{ code: "USD", price: price as string, rateAt: Math.floor(Date.now() / 1000), source: "ctx" }];
    if (share !== null) f.world.dexPayoutShare = share as number;
    f.emit({ kind: "rates" });
  }, [usd, payout ?? null] as const);
}

async function reviewSell(page: Page) {
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-amount").fill("1");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(BTC);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
}

test("Review shows what is sent and received, and what the swap keeps", async ({ page }) => {
  await openSwap(page, "32.5");
  await reviewSell(page);
  await expect(page.getByTestId("dex-sell-value-sent")).toContainText("$32.50");
  await expect(page.getByTestId("dex-sell-value-received")).toContainText("≈ $32.30");
  await expect(page.getByTestId("dex-sell-swap-fee")).toContainText("BTC");
  const note = page.getByTestId("dex-sell-value-note");
  await expect(note).toHaveText("You get about 1% less than you send.");
  await expect(note).toHaveClass("field-hint");
});

test("Review warns when a swap loses more than 5%", async ({ page }) => {
  await openSwap(page, "32.5", 0.84);
  await reviewSell(page);
  await expect(page.getByTestId("dex-sell-value-received")).toContainText("≈ $27.27");
  const note = page.getByTestId("dex-sell-value-note");
  await expect(note).toHaveText("You get about 16% less than you send.");
  await expect(note).toHaveAttribute("role", "alert");
  await expect(note).toHaveClass("fee-warning");
});

test("Review says the value could not be checked when the wallet has no price", async ({ page }) => {
  await openSwap(page, null, 0.5);
  await reviewSell(page);
  await expect(page.getByTestId("dex-sell-value-note")).toHaveText("The value of this swap could not be checked.");
  await expect(page.getByTestId("dex-sell-value-sent")).toHaveCount(0);
  await expect(page.getByTestId("dex-sell-value-received")).toHaveCount(0);
});

test("a deposit that was too small says it will be refunded, never that Dash is coming", async ({ page }) => {
  await openSwap(page, "32.5");
  await page.evaluate(() => (window.__dwFixture!.world.dexShortDeposit = true));
  await page.getByTestId("dex-start-buy").click();
  await page.getByTestId("dex-buy-amount").fill("0.001");
  await page.getByTestId("dex-buy-next-refund").click();
  await page.getByTestId("dex-buy-refund").fill(BTC);
  await page.getByTestId("dex-buy-create-order").click();
  await expect(page.getByTestId("dex-buy-exact")).toHaveText("Exactly 0.001 BTC must arrive, after your exchange's fee.");

  await page.getByRole("button", { name: "Refresh status" }).click();
  const card = page.getByTestId("dex-order-detail");
  await expect(card).toHaveAttribute("data-status", "incomplete");
  await expect(card).toContainText("Not enough arrived. It will be refunded to your refund address, less a fee.");
  // The pill and the sentence, no more.
  await expect(card.getByText("Not enough arrived")).toHaveCount(2);
  await expect(card).not.toContainText("arrives here automatically");
  await expect(card).not.toContainText("Deposit address");
  await expect(card).not.toContainText("Expected");

  await page.getByRole("button", { name: "Refresh status" }).click();
  await expect(card).toHaveAttribute("data-status", "refunded");
  await expect(card.getByText("Not enough arrived")).toHaveCount(1);
  await expect(card.getByText("Refunded", { exact: true })).toHaveCount(1);
  await expect(card).not.toContainText("PARTIAL_DEPOSIT");
  await expect(card).not.toContainText("0.001 BTC");
  await expect(card).not.toContainText("Expected");
});
