import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import type { GiftCardProduct } from "../src/api/generated/types";
import { fixtureUrl, THEMES, type Theme } from "./helpers";
import { expectLanguagesFit } from "./languageFit";

// Several PiggyCards cards of one value in one order, with one payment. DW_SEVERAL_SHOTS=<dir>
// writes <dir>/<theme>/window-NN-name.png.

const OUT = process.env.DW_SEVERAL_SHOTS;

async function shot(page: Page, theme: Theme, name: string) {
  if (!OUT) return;
  const dir = join(OUT, theme);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `window-${name}.png`), animations: "disabled" });
}

/** Hudson Market's card open to buy, signed in to PiggyCards; `products`: what it sells there, and CTX any amount. */
async function openCard(page: Page, theme: Theme, products?: GiftCardProduct[], others: string[] = []) {
  await page.setViewportSize({ width: 1280, height: 1000 });
  await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("checkbox", { name: "PiggyCards", exact: true }).check();
  for (const name of others) await page.getByRole("checkbox", { name, exact: true }).check();
  if (products) {
    await page.getByRole("checkbox", { name: "CTX", exact: true }).check();
    await page.evaluate((p) => void (window.__dwFixture!.world.giftCardProducts = p), products);
  }
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("gift-accounts-toggle").click();
  await page.getByTestId("piggy-account-panel").getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await page.getByLabel("I accept the PiggyCards terms and conditions").check();
  await page.getByTestId("piggy-account-panel").getByRole("button", { name: "Send email code" }).click();
  await page.getByLabel("Email code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify email" }).click();
  await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).click();
  await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("explore-scope-all").click();
  await page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]').click();
  const pane = page.getByTestId("gift-purchase-pane");
  const buy = page.getByTestId("explore-buy-gift-card");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) await buy.click();
  await expect(pane).toBeVisible();
}

/** A DASH price of its own, which the order and its review show their amounts at. */
async function pricesOn(page: Page, price: string) {
  await page.evaluate((price) => {
    const f = window.__dwFixture!;
    f.world.rates.settings = { enabled: true, currency: "USD", disclosed: true };
    f.world.rates.cached = [{ code: "USD", price, rateAt: Math.floor(Date.now() / 1000), source: "ctx" }];
    f.emit({ kind: "rates" });
  }, price);
}

async function pay(page: Page) {
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  if (await passphrase.isVisible()) await passphrase.fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("pay-confirm-send").click();
}

const ordersMade = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "gift_card_create_order").length);

async function fits(page: Page) {
  await expectLanguagesFit(page);
  await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
}

for (const theme of THEMES) {
  test(`three $50 cards are one order and one payment, and each arrives with its own code (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await pricesOn(page, "391");
    await page.getByTestId("gift-amount-5000").click();
    const count = page.getByTestId("gift-quantity-value");
    const summary = page.getByTestId("gift-summary");
    await expect(count).toHaveText("1");
    await expect(page.getByTestId("gift-quantity-less")).toBeDisabled();
    await expect(summary).toContainText("$48.25");
    await shot(page, theme, "01-one-card");

    await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quantity-more").click();
    await expect(count).toHaveText("3");
    await expect(summary).toContainText("3 × $50.00");
    await expect(summary).toContainText("$5.25");
    await expect(summary).toContainText("$144.75");
    await shot(page, theme, "02-three-cards");

    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("gift-order-amount")).toHaveText("3 × $50.00");
    await expect(page.locator(".gift-checkout")).toContainText("0.37037034");
    await expect(page.getByTestId("gift-market-price")).toContainText("$144.81");
    await shot(page, theme, "03-order");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.37037034");
    await expect(page.getByTestId("pay-confirm-buys")).toContainText("3 × $50.00");
    await expect(page.getByTestId("pay-confirm-total")).toContainText("$144.9");
    await shot(page, theme, "04-review");
    await page.getByTestId("pay-confirm").getByRole("button", { name: "Cancel" }).click();
    await pay(page);

    for (const [i, code] of ["FIXTURE-GIFT-CODE", "FIXTURE-GIFT-CODE-2", "FIXTURE-GIFT-CODE-3"].entries()) {
      const card = page.getByTestId(`gift-card-${i}`);
      await expect(card).toContainText(`Card ${i + 1} of 3`);
      await expect(card.getByTestId("gift-redeem-number")).toContainText(code);
    }
    await expect(page.getByTestId("gift-cards-to-come")).toHaveCount(0);
    expect(await ordersMade(page)).toBe(1);
    await shot(page, theme, "05-cards");
  });

  test(`cards that are not there yet are counted, looked for again, and appear (${theme})`, async ({ page }) => {
    // The app looks again every 10 s.
    test.slow();
    await openCard(page, theme);
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = 0));
    await page.getByTestId("gift-amount-2500").click();
    await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quote-submit").click();
    await pay(page);
    await expect(page.getByTestId("gift-cards-to-come")).toContainText("Cards here: 0 of 2");
    await expect(page.getByTestId("gift-order-pane")).toContainText("contact support@piggy.cards with order fixture-order-1.");
    await shot(page, theme, "13-none-yet");
    await expect(page.getByTestId("gift-order-delete")).toHaveCount(0);
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = 1));
    await page.getByRole("button", { name: "Refresh order" }).click();
    await expect(page.getByTestId("gift-card-0")).toContainText("Card 1 of 2");
    await expect(page.getByTestId("gift-cards-to-come")).toContainText("Cards here: 1 of 2");
    await expect(page.locator(".gift-status-badge")).toHaveText("Processing");
    await expect(page.getByTestId("gift-order-pane")).not.toContainText("Check your order email");
    await expect(page.getByTestId("gift-order-pane")).toContainText("Your order email may have the missing cards.");
    await expect(page.getByRole("button", { name: "Refresh order" })).toBeVisible();
    await shot(page, theme, "06-one-missing");
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = undefined));
    await expect(page.getByTestId("gift-card-1")).toContainText("Card 2 of 2", { timeout: 30_000 });
    await expect(page.getByTestId("gift-cards-to-come")).toHaveCount(0);
    await page.getByTestId("gift-order-details").click();
    await expect(page.getByTestId("gift-order-delete")).toBeVisible();
  });

  test(`an order cancelled after some of its cards says how many came, and keeps their codes until they are saved (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await page.evaluate(() => Object.assign(window.__dwFixture!.world, { giftCardsSent: 2, giftCardCancelled: true }));
    await page.getByTestId("gift-amount-2500").click();
    for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quote-submit").click();
    await pay(page);
    await expect(page.getByTestId("gift-cards-cut-short")).toContainText("Cards here: 2 of 3. PiggyCards cancelled the rest of the order, so they won't come. Contact support@piggy.cards with order fixture-order-1.");
    await expect(page.getByTestId("gift-order-pane")).not.toContainText("Your payment may have been sent");
    await expect(page.getByTestId("gift-card-1")).toContainText("FIXTURE-GIFT-CODE-2");
    await expect(page.getByTestId("gift-cards-to-come")).toHaveCount(0);
    await expect(page.locator(".gift-status-badge")).toHaveText("Cancelled");
    await expect(page.getByTestId("gift-order-delete")).toHaveCount(0);
    await shot(page, theme, "09-cancelled-with-two");
    await page.getByTestId("gift-order-details").click();
    await page.getByTestId("gift-order-delete").click();
    await expect(page.getByTestId("gift-order-delete-confirm-box")).toContainText("Save every code and PIN first.");
    await expect(page.getByTestId("gift-card-1")).toHaveCount(1);
    await shot(page, theme, "10-delete-with-codes");
  });

  test(`$150 is offered as three $50 cards when they cost less (${theme})`, async ({ page }) => {
    const card = { name: "Hudson Market", min: null, max: null, maxQuantity: 5, instantDelivery: true };
    await openCard(page, theme, [
      { ...card, id: 31, values: [5000], discountBps: 1050 },
      { ...card, id: 32, values: [15_000], discountBps: 60 },
    ]);
    await page.getByTestId("gift-mode-custom").click();
    await page.getByTestId("gift-custom-input").fill("150");
    await expect(page.getByTestId("gift-summary")).toContainText("$149.10");
    const several = page.getByTestId("gift-buy-several");
    await expect(several).toHaveText("Buy 3 × $50.00 for about $134.25");
    await shot(page, theme, "07-typed-150");
    await several.click();
    await expect(page.getByTestId("gift-summary-provider")).toHaveAttribute("data-provider", "piggy");
    await expect(page.getByTestId("gift-quantity-value")).toHaveText("3");
    await expect(page.getByTestId("gift-summary")).toContainText("3 × $50.00");
    await expect(page.getByTestId("gift-summary")).toContainText("$134.25");
    await expect(several).toHaveCount(0);
    await shot(page, theme, "08-as-three");
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("gift-order-amount")).toHaveText("3 × $50.00");
  });
}

for (const theme of THEMES) {
  test(`several cards come from the product that has enough of them left, at its price (${theme})`, async ({ page }) => {
    const fifty: GiftCardProduct = { id: 1, name: "Hudson Market $50", values: [5000], min: null, max: null, maxQuantity: 1, discountBps: 1100, instantDelivery: true };
    await openCard(page, theme, [fifty, { ...fifty, id: 2, maxQuantity: 4, discountBps: 1000 }]);
    await page.getByTestId("gift-amount-5000").click();
    const summary = page.getByTestId("gift-summary");
    await expect(summary).toContainText("$44.50");
    await shot(page, theme, "14-one-at-its-price");
    await expect(page.getByTestId("gift-purchase-pane")).toContainText("Up to 4 in one order");
    await page.getByTestId("gift-quantity-more").click();
    await expect(summary).toContainText("$90.00");
    await page.getByTestId("gift-provider-picker").click();
    await expect(page.getByTestId("gift-offer-piggy")).toContainText("About $45.00 per card");
    await expect(page.getByTestId("gift-offer-ctx")).toContainText("About $47.50 per card");
    await page.keyboard.press("Escape");
    await shot(page, theme, "15-two-at-theirs");
    await page.getByTestId("gift-quantity-less").click();
    await expect(summary).toContainText("$44.50");
    await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("gift-order-pane")).toBeVisible();
  });
}

test("PiggyCards failing with three cards chosen changes neither the seller nor the amount, and another seller picked stays at one", async ({ page }) => {
  await openCard(page, "light", undefined, ["Bitrefill"]);
  const picker = page.getByTestId("gift-provider-picker");
  const buy = page.getByTestId("gift-quote-submit");
  const summary = page.getByTestId("gift-summary");
  await page.getByTestId("gift-amount-5000").click();
  for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
  await expect(summary).toContainText("3 × $50.00");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.giftCardProducts = [{ id: 21, name: "Hudson Market", values: [2500, 5000], min: null, max: null, maxQuantity: 2, discountBps: 350, instantDelivery: true }];
    f.fail("gift_card_products", "none");
  });
  await buy.click();
  await expect(buy).toHaveText("Try again");
  await expect(picker).toHaveAttribute("data-provider", "piggy");
  await expect(picker).toContainText("Price unavailable");

  const late = await page.evaluateHandle(() => {
    const f = window.__dwFixture!;
    f.world.giftCardProducts = undefined;
    f.fail("gift_card_products", null);
    return f.hold("gift_card_products", undefined, true);
  });
  await buy.click();
  await expect(picker).toContainText("Checking price…");
  await expect(buy).toBeDisabled();
  await picker.click();
  await page.getByTestId("gift-offer-bitrefill").click();
  await expect(summary).toContainText("$52.50");
  await late.evaluate((release) => release());
  await expect(page.getByTestId("gift-buy-several")).toContainText("2 × $25.00");
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await expect(summary).toContainText("$52.50");
  await expect(summary).not.toContainText("×");
});

test("an amount stays while its seller fails, and one no longer sold leaves none chosen, not one typed before it", async ({ page }) => {
  const products = (maxQuantity: number, values = [2500, 5000]): GiftCardProduct[] => [{ id: 21, name: "Hudson Market", values, min: null, max: null, maxQuantity, discountBps: 350, instantDelivery: true }];
  await openCard(page, "light", products(5));
  const typed = page.getByTestId("gift-custom-input");
  const buy = page.getByTestId("gift-quote-submit");
  const summary = page.getByTestId("gift-summary");
  await page.getByTestId("gift-mode-custom").click();
  await typed.fill("50");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-2500").click();
  for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
  await expect(summary).toContainText("3 × $25.00");
  await page.evaluate((p) => {
    window.__dwFixture!.world.giftCardProducts = p;
    window.__dwFixture!.fail("gift_card_products", "none");
  }, products(2));
  await buy.click();
  await expect(buy).toHaveText("Try again");
  await expect(page.getByTestId("gift-amount-2500")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("gift-quantity-value")).toHaveText("3");

  await page.evaluate((p) => {
    window.__dwFixture!.world.giftCardProducts = p;
    window.__dwFixture!.fail("gift_card_products", null);
  }, products(5, [5000]));
  await buy.click();
  await expect(page.getByTestId("gift-amount-2500")).toHaveCount(0);
  await expect(page.getByTestId("gift-amount-5000")).toHaveAttribute("aria-pressed", "false");
  await expect(summary).toContainText("Estimated total—");
  await expect(buy).toBeDisabled();
  await page.getByTestId("gift-mode-custom").click();
  await expect(typed).toHaveValue("");
});

for (const theme of THEMES) {
  test(`no more cards are offered than PiggyCards has, and fewer left than chosen says so before an order (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await page.getByTestId("gift-amount-2500").click();
    for (let i = 0; i < 4; i += 1) await page.getByTestId("gift-quantity-more").click();
    await expect(page.getByTestId("gift-quantity-more")).toBeDisabled();
    await page.getByTestId("gift-amount-5000").click();
    await expect(page.getByTestId("gift-quantity-value")).toHaveText("1");
    await page.getByTestId("gift-amount-2500").click();
    for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
    await page.evaluate(() => {
      window.__dwFixture!.world.giftCardProducts = [{ id: 21, name: "Hudson Market", values: [2500, 5000], min: null, max: null, maxQuantity: 2, discountBps: 350, instantDelivery: true }];
    });
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("gift-purchase-pane").getByRole("alert")).toHaveText("PiggyCards doesn't have that many of this card. Choose fewer.");
    await expect(page.getByTestId("gift-quantity-value")).toHaveText("2");
    await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
    await shot(page, theme, "11-fewer-left");
  });

  test(`another number of cards is another order, and only its own price is paid (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await page.getByTestId("gift-amount-2500").click();
    await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.locator(".gift-checkout")).toContainText("0.24691356");
    await page.getByTestId("gift-order-pane").getByRole("button", { name: "Close", exact: true }).click();
    await page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]').click();
    const buy = page.getByTestId("explore-buy-gift-card");
    const pane = page.getByTestId("gift-purchase-pane");
    await expect(pane.or(buy)).toBeVisible();
    if (!(await pane.isVisible())) await buy.click();
    await page.getByTestId("gift-amount-2500").click();
    for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.locator(".gift-checkout")).toContainText("0.37037034");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.37037034");
    await expect(page.getByTestId("pay-confirm-buys")).toContainText("3 × $25.00");
    await page.getByTestId("pay-confirm").getByRole("button", { name: "Cancel" }).click();
    await pay(page);
    await expect(page.getByTestId("gift-card-2")).toContainText("FIXTURE-GIFT-CODE-3");
    expect(await ordersMade(page)).toBe(2);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "gift_card_broadcast").length)).toBe(1);
  });
}

for (const theme of THEMES) {
  test(`an order of three cards shows its store, total and number of cards in Activity, and opens all three (${theme})`, async ({ page }) => {
    test.slow();
    await openCard(page, theme);
    await page.getByTestId("gift-amount-5000").click();
    for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
    await page.getByTestId("gift-quote-submit").click();
    await pay(page);
    await expect(page.getByTestId("gift-card-2")).toContainText("Card 3 of 3");
    await page.getByTestId("sidebar-activity").click();
    await page.locator("button.tx-row", { hasText: "Hudson Market" }).click();
    await expect(page.getByTestId("tx-detail-gift-card")).toContainText("$150.00 (3 × $50.00) · PiggyCards");
    await shot(page, theme, "16-activity");
    await page.getByTestId("tx-detail-view-gift-card").click();
    for (let i = 0; i < 3; i += 1) await expect(page.getByTestId(`gift-card-${i}`)).toContainText(`Card ${i + 1} of 3`);
  });
}

test("a missing card is looked for every ten seconds, however often the order was read before", async ({ page }) => {
  test.slow();
  await openCard(page, "light");
  await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = 1));
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quantity-more").click();
  await page.getByTestId("gift-quote-submit").click();
  await pay(page);
  await expect(page.getByTestId("gift-cards-to-come")).toContainText("Cards here: 1 of 2");
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "gift_card_details").length);
  for (let i = 0; i < 31; i += 1) {
    const before = await reads();
    await page.getByRole("button", { name: "Refresh order" }).click();
    await expect.poll(reads).toBeGreaterThan(before);
  }
  await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = undefined));
  await expect(page.getByTestId("gift-card-1")).toContainText("Card 2 of 2", { timeout: 40_000 });
});

test("the number of cards, the offer of several and their review fit in every language", async ({ page }) => {
  test.slow();
  const card = { name: "Hudson Market", min: null, max: null, maxQuantity: 5, instantDelivery: true };
  await openCard(page, "light", [
    { ...card, id: 31, values: [5000], discountBps: 1050 },
    { ...card, id: 32, values: [15_000], discountBps: 60 },
  ]);
  await page.getByTestId("gift-mode-custom").click();
  await page.getByTestId("gift-custom-input").fill("150");
  await expect(page.getByTestId("gift-buy-several")).toBeVisible();
  await fits(page);
  await page.getByTestId("gift-buy-several").click();
  await expect(page.getByTestId("gift-quantity-value")).toHaveText("3");
  await fits(page);
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-buys")).toBeVisible();
  await fits(page);
});

test("the missing cards, the cancelled ones and the delete warning fit in every language", async ({ page }) => {
  test.slow();
  await openCard(page, "light");
  await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = 1));
  await page.getByTestId("gift-amount-2500").click();
  for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-buys")).toBeVisible();
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("gift-cards-to-come")).toBeVisible();
  await fits(page);
  await page.evaluate(() => void (window.__dwFixture!.world.giftCardCancelled = true));
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(page.getByTestId("gift-cards-cut-short")).toBeVisible();
  await page.getByTestId("gift-order-details").click();
  await page.getByTestId("gift-order-delete").click();
  await expect(page.getByTestId("gift-order-delete-confirm-box")).toBeVisible();
  await fits(page);
});
