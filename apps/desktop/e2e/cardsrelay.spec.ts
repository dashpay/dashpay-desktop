import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, THEMES, type Theme } from "./helpers";

const cardsrelayToggle = (page: Page) => page.getByRole("checkbox", { name: "CardsRelay", exact: true });

/** A merchant's row in Stores, by its gift card key. */
const giftRow = (page: Page, key: string) => page.locator(`[data-testid="explore-merchant-row"][data-gift-key="${key}"]`);

/** A testnet window with CardsRelay turned on in Settings, on Spend & buy ▸ Stores. */
async function openCardsRelay(page: Page, theme: Theme) {
  await page.goto(fixtureUrl("funded", theme, "&network=testnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await expect(cardsrelayToggle(page)).not.toBeChecked();
  await cardsrelayToggle(page).check({ timeout: 3000 });
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await expect(giftRow(page, "fixture barcode")).toBeVisible();
}

/** A merchant's purchase pane, from its Stores row. */
async function openGift(page: Page, key: string) {
  await giftRow(page, key).click();
  const buy = page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) await buy.click();
  await expect(pane).toBeVisible();
}

/** The country gift cards are listed for, in the Stores filters. */
async function pickCountry(page: Page, code: string) {
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("gift-country-select").click();
  await page.getByTestId(`gift-country-select-${code}`).click();
  await page.getByTestId("explore-filter-apply").click();
}

/** An order's row in My gift cards. */
async function openOrder(page: Page, id: string) {
  await page.getByTestId("sidebar-explore").click();
  if (!(await page.getByTestId("explore-my-cards-back").isVisible())) await page.getByTestId("explore-my-cards").click();
  await page.getByTestId(`gift-order-${id}`).click();
}

async function signInInline(page: Page) {
  const panel = page.getByTestId("cardsrelay-account-panel");
  await expect(panel).toBeVisible();
  await panel.getByLabel("Email", { exact: true }).fill("buyer@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await expect(panel).toContainText("buyer@example.invalid");
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(panel).toHaveCount(0);
}

async function pay(page: Page) {
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.12345678");
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

for (const theme of THEMES) {
  test(`a CardsRelay card is bought on testnet and shows its number, PIN and barcode (${theme})`, async ({ page }) => {
    await openCardsRelay(page, theme);
    await openGift(page, "fixture barcode");
    await expect(page.getByTestId("gift-purchase-pane").getByTestId("gift-provider-cardsrelay")).toContainText("CardsRelay");
    await page.getByTestId("gift-amount-2500").click();
    await expect(page.getByTestId("gift-summary-provider")).toHaveAttribute("data-provider", "cardsrelay");
    await expect(page.getByTestId("gift-summary")).toContainText("$24.83");

    await page.getByTestId("gift-quote-submit").click();
    await signInInline(page);
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("gift-order-pane")).toBeVisible();
    await expect(page.getByTestId("cardsrelay-refund-address")).toContainText("yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV");
    await pay(page);

    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible();
    await expect(page.getByText("4821", { exact: true })).toBeVisible();
    await expect(page.getByTestId("gift-barcode")).toBeVisible();
    await expect(page.getByTestId("gift-barcode-value")).toHaveText("4006381333931");
    const bars = await page.getByTestId("gift-barcode").locator("path").getAttribute("d");
    expect(bars?.match(/M/g)?.length).toBeGreaterThan(20);
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls.filter((c) => c === "cardsrelay_gift_card_broadcast")).toHaveLength(1);

    await page.getByTestId("sidebar-explore").click();
    if (!(await page.getByTestId("explore-my-cards-back").isVisible())) await page.getByTestId("explore-my-cards").click();
    await expect(page.getByTestId("gift-order-cr-order-1")).toBeVisible();
  });
}

for (const theme of THEMES) {
  test(`cards of the UK and Italy are listed for their country only and bought in pounds and euros (${theme})`, async ({ page }) => {
    await openCardsRelay(page, theme);
    await expect(giftRow(page, "fixture bookshop")).toHaveCount(0);

    await pickCountry(page, "GB");
    await expect(giftRow(page, "fixture bookshop")).toContainText("United Kingdom");
    await expect(giftRow(page, "fixture trattoria")).toHaveCount(0);
    await expect(giftRow(page, "fixture groceries")).toHaveCount(0);

    // Sold worldwide in dollars and in pounds: a card each, told apart.
    const pounds = page.locator('[data-testid="explore-merchant-row"][data-gift-key="fixture barcode#cardsrelay:GBP"]');
    await expect(giftRow(page, "fixture barcode")).toContainText("Worldwide · USD");
    await expect(pounds).toContainText("Worldwide");
    await expect(pounds).not.toContainText("USD");
    await openGift(page, "fixture barcode");
    await page.getByTestId("gift-amount-2500").click();
    await expect(page.getByTestId("gift-summary")).toContainText("$24.83");
    await openGift(page, "fixture barcode#cardsrelay:GBP");
    await page.getByTestId("gift-purchase-pane").getByLabel("Card value (GBP)").fill("30");
    await expect(page.getByTestId("gift-summary")).toContainText("£29.10");

    await openGift(page, "fixture bookshop");
    await page.getByTestId("gift-amount-5000").click();
    await expect(page.getByTestId("gift-summary")).toContainText("£47.50");
    await expect(page.getByTestId("gift-purchase-pane")).not.toContainText("$");
    await page.getByTestId("gift-quote-submit").click();
    await signInInline(page);
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("gift-order-pane")).toContainText("£50.00");
    await pay(page);
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible();
    await expect(page.getByTestId("gift-order-pane")).toContainText("£50.00");
    await page.getByTestId("sidebar-explore").click();
    if (!(await page.getByTestId("explore-my-cards-back").isVisible())) await page.getByTestId("explore-my-cards").click();
    await expect(page.getByTestId("gift-order-cr-order-1")).toContainText("£50.00");
    await page.getByTestId("explore-my-cards-back").click();

    await pickCountry(page, "IT");
    await expect(giftRow(page, "fixture bookshop")).toHaveCount(0);
    await openGift(page, "fixture trattoria");
    await page.getByTestId("gift-amount-1000").click();
    await expect(page.getByTestId("gift-summary")).toContainText("€9.60");
  });
}

test("a card in pounds that is gone leads to another of its name in pounds, not in dollars", async ({ page }) => {
  await openCardsRelay(page, "light");
  await pickCountry(page, "GB");
  await openGift(page, "fixture barcode#cardsrelay:GBP");
  await page.getByTestId("gift-custom-input").fill("30");
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await page.evaluate(() => {
    Object.assign(window.__dwFixture!.world, { cardsrelayListingGone: true, cardsrelayPriceChanged: true });
  });
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(page.getByTestId("cardsrelay-new-price")).toHaveText("Get a new price");
  await page.getByTestId("cardsrelay-new-price").click();
  await expect(page.getByTestId("gift-purchase-pane").getByLabel("Card value (GBP)")).toBeVisible();
});

test("an expired CTX order in dollars leads to Stores when its name is sold in pounds only", async ({ page }) => {
  await openCardsRelay(page, "light");
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const order = {
      id: "ctx-order-1", walletId: world.wallets[0].summary.walletId, merchantName: "Fixture Barcode", cents: 2500, status: "unpaid",
      invoice: { address: "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", duffs: 12_345_678 }, request: null, txid: null, paymentUnknown: false,
      createdAt: 1_700_000_000, expiresAt: 1_700_000_120, paid: false, redeemHost: null,
    } as NonNullable<typeof world.ctxGiftCards>["orders"][number];
    world.ctxGiftCards = { account: { kind: "signedIn", email: "ctx@example.invalid" }, pendingEmail: null, orders: [order], nextOrderId: 2 };
  });
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("checkbox", { name: "CTX", exact: true }).check({ timeout: 3000 });
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await pickCountry(page, "GB");
  await expect(giftRow(page, "fixture barcode")).toContainText("Worldwide · USD");

  // Sold in both: again in dollars.
  await openOrder(page, "ctx-order-1");
  await page.getByRole("button", { name: "Buy again" }).click();
  await page.getByTestId("gift-amount-2500").click();
  await expect(page.getByTestId("gift-summary")).toContainText("$24.83");

  // An order of a brand sold here in pounds only: the way on is Stores, not that card.
  await page.evaluate(() => void (window.__dwFixture!.world.ctxGiftCards!.orders[0].merchantName = "Fixture Bookshop"));
  await page.getByTestId("gift-purchase-pane").locator(".gift-close").click();
  await openOrder(page, "ctx-order-1");
  await expect(page.getByTestId("gift-order-pane")).toContainText("Fixture Bookshop");
  await expect(page.getByTestId("gift-order-pane")).toContainText("$25.00");
  await expect(page.getByRole("button", { name: "Buy again" })).toHaveCount(0);
  await page.getByTestId("gift-other-store").click();
  await expect(page.getByTestId("gift-cards")).toHaveCount(0);
  await expect(page.getByTestId("explore-search")).toHaveValue("");
});

test("an expired order in pounds can be bought again, or leads to Stores where such cards are not sold", async ({ page }) => {
  await openCardsRelay(page, "light");
  await pickCountry(page, "GB");
  await openGift(page, "fixture bookshop");
  await page.getByTestId("gift-amount-5000").click();
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await page.clock.setSystemTime(Date.now() + 31 * 60_000);

  await openOrder(page, "cr-order-1");
  await page.getByRole("button", { name: "Buy again" }).click();
  await page.getByTestId("gift-amount-5000").click();
  await expect(page.getByTestId("gift-summary")).toContainText("£47.50");

  await page.getByTestId("gift-purchase-pane").locator(".gift-close").click();
  await page.getByTestId("explore-my-cards-back").click();
  await pickCountry(page, "US");
  await openOrder(page, "cr-order-1");
  await expect(page.getByTestId("gift-order-pane")).toContainText("This price expired");
  await expect(page.getByRole("button", { name: "Buy again" })).toHaveCount(0);
  await page.getByTestId("gift-other-store").click();
  await expect(page.getByTestId("gift-cards")).toHaveCount(0);
});

test("a new price for a card in pounds never opens the card of that name in dollars", async ({ page }) => {
  await openCardsRelay(page, "light");
  await pickCountry(page, "GB");
  await openGift(page, "fixture barcode#cardsrelay:GBP");
  await page.getByTestId("gift-custom-input").fill("30");
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await page.evaluate(() => void (window.__dwFixture!.world.cardsrelayPriceChanged = true));
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(page.getByTestId("cardsrelay-new-price")).toHaveText("Get a new price");
  await page.getByTestId("cardsrelay-new-price").click();
  await expect(page.getByTestId("gift-purchase-pane").getByLabel("Card value (GBP)")).toBeVisible();

  await page.getByTestId("sidebar-explore").click();
  await pickCountry(page, "US");
  await openOrder(page, "cr-order-1");
  await expect(page.getByTestId("gift-order-pane")).toContainText("£30.00");
  await expect(page.getByRole("button", { name: "Choose another store" })).toBeVisible();
  await expect(page.getByTestId("cardsrelay-new-price")).toHaveCount(0);
});

test("a card sold above face value says so before the quote", async ({ page }) => {
  await openCardsRelay(page, "light");
  await openGift(page, "fixture premium");
  await page.getByTestId("gift-amount-1000").click();
  await expect(page.getByTestId("gift-fee-row")).toContainText("Provider fee (+1.5%)");
  await expect(page.getByTestId("gift-summary")).toContainText("$10.15");
});

test("a card whose saving depends on the amount quotes each amount with its own", async ({ page }) => {
  await openCardsRelay(page, "light");
  await openGift(page, "fixture groceries");
  await expect(page.getByTestId("gift-detail-discount")).toHaveText("Save up to 4%");
  await page.getByTestId("gift-custom-input").fill("50");
  await expect(page.getByTestId("gift-fee-row")).toContainText("Provider fee (+1.5%)");
  await expect(page.getByTestId("gift-summary")).toContainText("$50.75");
  await page.getByTestId("gift-custom-input").fill("100");
  await expect(page.getByTestId("gift-fee-row")).toHaveCount(0);
  await expect(page.getByTestId("gift-summary")).toContainText("$96.00");
});

test("a price that got worse since it was shown places no order, and the new one is read", async ({ page }) => {
  await openCardsRelay(page, "light");
  await openGift(page, "fixture groceries");
  await page.getByTestId("gift-custom-input").fill("100");
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await expect(page.getByTestId("gift-summary")).toContainText("$96.00");
  await page.evaluate(() => void (window.__dwFixture!.world.cardsrelayDearerBps = 300));
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("alert")).toContainText("The price changed. Check the new price before you buy.");
  await expect(page.getByTestId("gift-summary")).toContainText("$99.00");
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("gift-order-pane")).toBeVisible();
});

test("a card's instructions and terms can be read before it is paid", async ({ page }) => {
  await openCardsRelay(page, "light");
  await openGift(page, "fixture groceries");
  await page.getByTestId("gift-buy-how").click();
  await expect(page.getByTestId("gift-buy-how-sheet")).toContainText("Show the card's barcode at the till");
  await page.keyboard.press("Escape");
  await page.getByTestId("gift-buy-terms").click();
  await expect(page.getByTestId("gift-buy-terms-sheet")).toContainText("redeemable in the U.S. only");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("gift-buy-terms-sheet")).toHaveCount(0);
  // Terms that are only an address open in the browser, as does one inside a text.
  const opened = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "gift_card_open_link").length);
  await openGift(page, "fixture premium");
  await page.getByTestId("gift-buy-terms").click();
  await page.getByRole("link", { name: "https://www.fixture-premium.example/terms" }).click();
  await expect.poll(opened).toBe(1);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await openGift(page, "fixture groceries");
  await page.getByTestId("gift-buy-how").click();
  await page.getByRole("link", { name: "www.fixture-groceries.example/help" }).press("Enter");
  await expect.poll(opened).toBe(2);
  await page.keyboard.press("Escape");
  // A card without them shows no empty rows.
  await openGift(page, "fixture barcode");
  await page.getByTestId("gift-amount-1000").click();
  await expect(page.getByTestId("gift-card-texts")).toHaveCount(0);
});

test("a redemption page opens on its own host and shows the code to enter", async ({ page }) => {
  await openCardsRelay(page, "dark");
  await openGift(page, "fixture groceries");
  await page.getByTestId("gift-custom-input").fill("25");
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await page.getByTestId("gift-quote-submit").click();
  await pay(page);
  await expect(page.getByText("9034", { exact: true })).toBeVisible();
  const redeem = page.getByTestId("gift-redeem-online");
  await expect(redeem).toHaveAttribute("title", "redeem.fixture.invalid");
  await redeem.click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.giftClaimOpened)).toBe("redeem.fixture.invalid");
});

test("a refund CardsRelay sent shows its transaction even without an amount", async ({ page }) => {
  await openCardsRelay(page, "light");
  await openGift(page, "fixture barcode");
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await page.evaluate(() => {
    window.__dwFixture!.world.cardsrelayRefund = { sent: true, txid: "3f2a".repeat(16), duffs: null, address: null, cards: null };
  });
  await openOrder(page, "cr-order-1");
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(page.getByTestId("cardsrelay-reason")).toContainText("CardsRelay refunded this order");
  await expect(page.getByTestId("cardsrelay-refund-sent")).toContainText("3f2a3f2a");
});

test("an order CardsRelay now asks more for offers no Pay, a new price, and Delete", async ({ page }) => {
  await openCardsRelay(page, "light");
  await openGift(page, "fixture barcode");
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await signInInline(page);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await page.evaluate(() => {
    window.__dwFixture!.world.cardsrelayPriceChanged = true;
  });
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(page.getByTestId("cardsrelay-invoice-unverifiable")).toContainText("CardsRelay changed this order's price.");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await expect(page.getByTestId("gift-order-delete")).toBeEnabled();
  await page.getByTestId("cardsrelay-new-price").click();
  await expect(page.getByTestId("gift-purchase-pane")).toBeVisible();
});

test("on mainnet CardsRelay turns on with the others the first time Stores opens, and stays off once turned off", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await expect(cardsrelayToggle(page)).toBeVisible();
  await expect(cardsrelayToggle(page)).not.toBeChecked();
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await expect(giftRow(page, "fixture barcode")).toHaveCount(1);
  await page.getByTestId("sidebar-settings").click();
  await expect(cardsrelayToggle(page)).toBeChecked();
  await cardsrelayToggle(page).uncheck();
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await expect(page.getByTestId("explore-merchants")).toBeVisible();
  await expect(giftRow(page, "fixture barcode")).toHaveCount(0);
});

test("devnet and regtest offer no CardsRelay setting", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=regtest"));
  await page.getByTestId("sidebar-settings").click();
  await expect(page.getByRole("checkbox", { name: "CTX", exact: true })).toBeVisible();
  await expect(cardsrelayToggle(page)).toHaveCount(0);
});
