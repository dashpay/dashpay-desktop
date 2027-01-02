import { expect, test, type Page } from "@playwright/test";
import type { Bip70Failure } from "../src/api/generated/types";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { chooseSeller } from "./giftCheckout";
import { expectNoCreateUnsigned, expectWatchOnlyPayment, expectWhole, fixtureUrl, FUNCTIONAL_THEMES, pauseSoon, SHELL_WIDTHS, selectWallet, THEMES, type Theme } from "./helpers";

const piggyToggle = (page: Page) => page.getByRole("checkbox", { name: "PiggyCards", exact: true });
const ctxToggle = (page: Page) => page.getByRole("checkbox", { name: "CTX", exact: true });
const bitrefillToggle = (page: Page) => page.getByRole("checkbox", { name: "Bitrefill", exact: true });


/** Spend & buy ▸ Stores, every scope: the one list gift card merchants are in. */
async function toStores(page: Page) {
  await page.getByTestId("sidebar-explore").click();
  const all = page.getByTestId("explore-scope-all");
  if (await page.getByTestId("explore-my-cards-back").isVisible()) await page.getByTestId("explore-my-cards-back").click();
  await all.click();
}

/** A merchant's row in Stores, by its gift card key. */
const giftRow = (page: Page, key: string) => page.locator(`[data-testid="explore-merchant-row"][data-gift-key="${key}"]`);

/** Starts buying a merchant's gift card: its row, then (for a directory merchant) its card's Buy. */
async function openGift(page: Page, key: string) {
  await giftRow(page, key).click();
  const buy = page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) {
    await expect(buy).toBeEnabled();
    await buy.click();
  }
  await expect(pane).toBeVisible();
}

/** My gift cards, from Stores. */
async function openMyCards(page: Page) {
  if (!(await page.getByTestId("explore-my-cards-back").isVisible())) await page.getByTestId("explore-my-cards").click();
  await expect(page.getByTestId("gift-cards")).toBeVisible();
}

/** The providers' accounts, behind My gift cards. */
async function openAccounts(page: Page) {
  await openMyCards(page);
  await page.getByTestId("gift-accounts-toggle").click();
}

/** Bitrefill's country, in the Stores filters. */
async function pickCountry(page: Page, code: string) {
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("gift-country-select").click();
  await page.getByTestId(`gift-country-select-${code}`).click();
  await page.getByTestId("explore-filter-apply").click();
}

/** PiggyCards' sign-up in its account panel. */
async function piggySignUp(page: Page, email = "fixture@example.invalid", checkDisabled = false) {
  await page.getByLabel("Email", { exact: true }).fill(email);
  if (checkDisabled) await expect(page.getByRole("button", { name: "Send email code" })).toBeDisabled();
  await page.getByLabel("I accept the PiggyCards terms and conditions").check();
  await page.getByRole("button", { name: "Send email code" }).click();
  await page.getByLabel("Email code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify email" }).click();
}

/** Signed in to PiggyCards, back on Stores. */
async function piggySignedIn(page: Page) {
  await toStores(page);
  await openAccounts(page);
  await piggySignUp(page, "fixture@example.invalid", true);
  await expect(page.getByTestId("piggy-account-panel").getByRole("button", { name: "Sign out" })).toBeVisible();
  await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).click();
  await toStores(page);
}

async function signIn(page: Page, theme: Theme) {
  await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await expect(page.getByTestId("sidebar-explore")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-subtract-fee").check();
  await piggyToggle(page).check({ timeout: 3000 });
  await piggySignedIn(page);
}

async function quote(page: Page, theme: Theme, cents = 2500) {
  await signIn(page, theme);
  await page.getByLabel("Search merchants").fill("Market");
  await expect(giftRow(page, "pagebound books")).toHaveCount(0);
  await expect(page.getByText("1 merchant", { exact: true })).toBeVisible();
  await openGift(page, "hudson market");
  await page.getByTestId(`gift-amount-${cents}`).click();
  await page.getByTestId("gift-quote-submit").click();
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`catalog distinguishes an empty merchant from stock (${theme})`, async ({ page }) => {
    await signIn(page, theme);
    const groceries = giftRow(page, "hudson market");
    const books = giftRow(page, "pagebound books");
    await page.getByLabel("Search merchants").fill("HUDSON-market");
    await expect(groceries).toBeVisible();
    await expect(books).toHaveCount(0);
    await page.getByLabel("Search merchants").fill("");
    const logo = groceries.locator("img:not(.gift-provider-logo)");
    await expect(logo).toHaveAttribute("src", /^data:image\/png;base64,/);
    await expect.poll(() => logo.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBeGreaterThan(0);
    await expect(books.locator("img:not(.gift-provider-logo)")).toHaveCount(0);
    const noStock = page.getByText("This merchant has no gift cards in stock right now.");
    await openGift(page, "hudson market");
    await expect(page.getByTestId("gift-fixed-chips").locator("button")).toHaveText(["$25", "$50", "$100"]);
    await expect(noStock).toHaveCount(0);
    await openGift(page, "pagebound books");
    await expect(noStock).toBeVisible();
    await expect(page.getByTestId("gift-fixed-chips")).toHaveCount(0);
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`the one CTX and PiggyCards list opens on the seller signed in to, and CTX's better discount is one choice away (${theme})`, async ({ page }) => {
    await signIn(page, theme);
    await page.getByTestId("sidebar-settings").click();
    await ctxToggle(page).check({ timeout: 3000 });
    await toStores(page);

    // Both providers appear in one unified merchant grid without duplicate Hudson Market.
    await expect(giftRow(page, "hudson market")).toHaveCount(1);
    await expect(giftRow(page, "corner roast coffee")).toBeVisible();
    await expect(giftRow(page, "hudson market")).toContainText("Save 5%");

    // Selecting merged merchant shows both Fixed and Custom amount modes.
    await openGift(page, "hudson market");
    await expect(page.getByTestId("gift-mode-fixed")).toBeVisible();
    await expect(page.getByTestId("gift-mode-custom")).toBeVisible();

    // PiggyCards is signed in, so it comes first; CTX's better discount (5% > 3.5%) is one choice away.
    await page.getByTestId("gift-mode-fixed").click();
    await page.getByTestId("gift-amount-2500").click();
    await expect(page.getByTestId("gift-provider-picker")).toHaveAttribute("data-provider", "piggy");
    await expect(page.getByTestId("gift-summary")).toContainText("3.5%");
    await expect(page.getByTestId("gift-quote-submit")).toHaveText("Buy");
    await chooseSeller(page, "ctx");
    await expect(page.getByTestId("gift-summary")).toContainText("Save 5%");
    await expect(page.getByTestId("gift-summary")).toContainText("−$1.25");
    await expect(page.getByTestId("gift-summary")).toContainText("$23.75");
    await expect(page.getByTestId("gift-provider-picker")).toHaveAttribute("data-provider", "ctx");

    // Not signed in to CTX yet: the button says so and asks for it.
    await expect(page.getByTestId("gift-quote-submit")).toHaveText("Sign in to CTX");
    await page.getByTestId("gift-quote-submit").click();
    await expect(page.getByTestId("ctx-account-panel")).toBeVisible();
    await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
    await page.getByRole("button", { name: "Send login code" }).click();
    await expect(page.getByLabel("Verification code", { exact: true })).toHaveValue("");
    await page.getByLabel("Verification code", { exact: true }).fill("123456");
    await page.getByRole("button", { name: "Start over" }).click();
    await expect(page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true })).toHaveValue("");
    await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
    await page.getByRole("button", { name: "Send login code" }).click();
    await page.getByLabel("Verification code", { exact: true }).fill("123456");
    await page.getByRole("button", { name: "Verify" }).click();
    await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);

    // Custom amount mode also works cleanly and transitions straight into fulfillment without a blocking ResultSheet.
    await page.getByTestId("gift-mode-custom").click();
    await expect(page.locator(".field-hint", { hasText: /^From \$5\.00 to \$250\.00$/ })).toBeVisible();
    await page.getByTestId("gift-custom-input").fill("3");
    await expect(page.getByText("The smallest amount is $5.00.", { exact: true })).toBeVisible();
    await page.getByTestId("gift-custom-input").fill("12.345");
    await expect(page.getByText("Use at most two decimal places.", { exact: true })).toBeVisible();
    await page.getByTestId("gift-custom-input").fill("37.50");
    await expect(page.getByTestId("gift-summary")).toContainText("$37.50");
    await page.getByTestId("gift-quote-submit").click();
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await send(page);
    await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
    await expect(page.getByTestId("gift-fulfilling")).toBeVisible();

    // Unified My gift cards tab shows the CTX order cleanly.
    await openMyCards(page);
    await expect(page.getByTestId("gift-order-ctx-order-1")).toBeVisible();

    // Stores leads with the merchant bought from lately, then with the favorites once there are any.
    await toStores(page);
    const pinned = page.getByTestId("explore-pinned");
    await expect(pinned.locator('[data-gift-key="hudson market"]')).toBeVisible();
    const coffee = page.getByRole("button", { name: "Favorite Corner Roast Coffee" });
    await coffee.click();
    await expect(page.getByTestId("gift-purchase-pane")).toHaveCount(0);
    await expect(pinned.locator("li")).toHaveCount(1);
    await expect(pinned.locator('[data-gift-key="corner roast coffee"]')).toBeVisible();
    await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="corner roast coffee"]')).toHaveCount(1);
    await page.getByTestId("sidebar-home").click();
    await toStores(page);
    await expect(coffee).toHaveAttribute("aria-pressed", "true");
    await page.getByTestId("explore-search").fill("hudson");
    await expect(pinned).toHaveCount(0);
    await expect(coffee).toHaveCount(0);
    await page.getByTestId("explore-search").clear();
    await coffee.press("Space");
    await expect(coffee).toBeFocused();
    await expect(coffee).toHaveAttribute("aria-pressed", "false");
    await expect(pinned.locator('[data-gift-key="hudson market"]')).toBeVisible();
  });
}

test("a favorite leads Stores though the directory lists it on a page not loaded yet", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-explore")).toBeVisible();
  await page.evaluate(() => (window.__dwFixture!.world.explorePageSize = 1));
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check();
  await toStores(page);
  const pinned = page.getByTestId("explore-pinned");
  const hudson = giftRow(page, "hudson market");
  await expect(page.getByTestId("explore-more")).toBeVisible();
  await page.getByTestId("explore-search").fill("hudson");
  await page.getByRole("button", { name: "Favorite Hudson Market" }).click();
  await page.getByTestId("explore-search").clear();
  await expect(pinned.locator("li")).toHaveCount(1);
  await expect(pinned.locator(hudson)).toBeVisible();
  await expect(page.getByTestId("explore-more")).toBeVisible();

  // In a region too, where the gift card sellers' own merchants don't join.
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-region").click();
  await page.getByTestId("explore-filter-region-New York").click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(pinned.locator(hudson)).toBeVisible();
  await expect(page.getByTestId("explore-merchants").locator("li")).toHaveCount(1);

  // Not among the places that take Dash.
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-payment").getByRole("button").nth(1).click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(page.getByTestId("explore-more")).toBeVisible();
  await expect(pinned).toHaveCount(0);
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-payment").getByRole("button").nth(0).click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(pinned.locator(hudson)).toBeVisible();

  // Every page loaded, it is still listed once.
  const more = page.getByTestId("explore-more");
  await expect(async () => {
    if (await more.isVisible()) await more.click({ timeout: 500 });
    await expect(more).toHaveCount(0, { timeout: 200 });
  }).toPass();
  await expect(hudson).toHaveCount(1);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`both providers' offers sit in one list, the one signed in to first, and the quote, order and confirmation name the provider paid (${theme})`, async ({ page }) => {
    await signIn(page, theme);
    await page.getByTestId("sidebar-settings").click();
    await ctxToggle(page).check({ timeout: 3000 });
    await toStores(page);

    await openGift(page, "hudson market");
    await expect(page.getByTestId("gift-provider-picker")).toHaveAttribute("data-provider", "piggy");

    const offers = page.getByTestId("gift-provider-offers");
    await page.getByTestId("gift-provider-picker").click();
    await expect(offers.getByTestId("gift-offer-ctx")).toContainText("Save 5%");
    await expect(offers.getByTestId("gift-offer-ctx")).toContainText("From $5.00 to $250.00");
    await expect(offers.getByTestId("gift-offer-piggy")).toContainText("Save 3.5%");
    await expect(offers.getByTestId("gift-offer-piggy")).toContainText("$25.00, $50.00, $100.00");
    await expect(offers.getByTestId("gift-offer-ctx")).toContainText("Sign-in needed");
    await expect(offers.getByRole("option", { selected: true })).toHaveAttribute("data-testid", "gift-offer-piggy");
    await offers.getByTestId("gift-offer-ctx").click();

    await page.getByTestId("gift-mode-fixed").click();
    await page.getByTestId("gift-amount-2500").click();
    await expect(page.getByTestId("gift-summary-provider")).toHaveAttribute("data-provider", "ctx");
    await expect(page.getByTestId("gift-summary")).toContainText("$23.75");

    await page.getByTestId("gift-provider-picker").click();
    await offers.getByTestId("gift-offer-piggy").click();
    await expect(page.getByTestId("gift-summary-provider")).toHaveAttribute("data-provider", "piggy");
    await expect(page.getByTestId("gift-summary")).toContainText("Pay to");
    await expect(page.getByTestId("gift-summary")).toContainText("$24.13");

    await page.getByTestId("gift-quote-submit").click();
    const order = page.getByTestId("gift-order-pane");
    await expect(order).toContainText("Sold by PiggyCards");
    await expect(order).toContainText("Payment goes to PiggyCards");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm-address")).toContainText("PiggyCards");
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls).toContain("gift_card_create_order");
    expect(calls).not.toContain("ctx_gift_card_purchase");
  });
}

async function openConfirmation(page: Page) {
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.12345678");
  await expectNoCreateUnsigned(page);
  const calls = await page.evaluate(() => window.__dwFixture!.calls);
  expect(calls).not.toContain("draft_prepare");
  expect(calls).not.toContain("gift_card_broadcast");
}

test("#2377 a gift card stops asking to send when the wallet becomes watch-only", async ({ page }) => {
  await quote(page, "light");
  await openConfirmation(page);
  await expectWatchOnlyPayment(page);
});

async function send(page: Page) {
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`gift cards are opt-in and use the normal Pay confirmation (${theme})`, async ({ page }) => {
    await quote(page, theme);
    await openConfirmation(page);
    await send(page);
    await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
    await expect(page.getByText("FIXTURE-GIFT-CODE")).toBeVisible();
    await expect(page.getByText("0000", { exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
    const paid = await page.evaluate(() => window.__dwFixture!.calls);
    expect(paid.filter((c) => c === "draft_prepare")).toHaveLength(1);
    expect(paid.filter((c) => c === "gift_card_broadcast")).toHaveLength(1);
  });
}

// The checkout labels its payment with the seller: Activity still says which store the card is for.
test("a card just bought is in Activity under its store, and a label of the user's own stays", async ({ page }) => {
  await quote(page, "light");
  await openConfirmation(page);
  await send(page);
  await expect(page.getByText("FIXTURE-GIFT-CODE")).toBeVisible();
  const paid = await page.evaluate(() => window.__dwFixture!.world.wallets[0].rows.find((r) => r.label === "PiggyCards")!.txid);
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator(`button.tx-row[data-txid="${paid}"]`);
  await expect(row.locator(".tx-row-title")).toHaveText("Hudson Market");
  await expect(row).toContainText("Gift card");
  await row.click();
  await expect(page.getByTestId("tx-detail-summary")).toContainText("Hudson Market");
  await expect(page.getByTestId("tx-detail-gift-card")).toContainText("$25.00 · PiggyCards");
  await page.getByTestId("tx-detail-view-gift-card").click();
  await expect(page.getByText("FIXTURE-GIFT-CODE")).toBeVisible();
  await page.evaluate((txid) => void (window.__dwFixture!.world.wallets[0].rows.find((r) => r.txid === txid)!.label = "Groceries"), paid);
  await page.getByTestId("sidebar-activity").click();
  await expect(row.locator(".tx-row-title")).toHaveText("Groceries");
  await expect(row).toContainText("Gift card");
});

for (const theme of THEMES) {
  test(`a paid card shows its barcode and a full-screen view for the cashier (${theme})`, async ({ page }, info) => {
    const shots = process.env.DW_EXPLORE_SHOTS && info.project.name === "chromium" ? `${process.env.DW_EXPLORE_SHOTS}/${theme}` : null;
    await quote(page, theme);
    await openConfirmation(page);
    await send(page);
    // The code first: PiggyCards names Code 128; the number and PIN one line each under it.
    const barcode = page.getByTestId("gift-redeem-code");
    await expect(barcode).toHaveAttribute("data-format", "code128");
    await expect(barcode.getByTestId("gift-barcode-bars")).toBeVisible();
    await expect(page.getByTestId("gift-redeem-switch")).toHaveCount(0);
    for (const row of ["gift-redeem-number", "gift-redeem-pin"]) {
      const box = (await page.getByTestId(row).boundingBox())!;
      expect(box.height).toBeLessThanOrEqual(48);
    }
    await expect(page.getByTestId("gift-copy-code")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Refresh order" })).toHaveCount(0);
    if (shots) await page.screenshot({ path: `${shots}/12-gift-card-barcode.png` });
    await barcode.click();
    const sheet = page.getByTestId("gift-cashier-sheet");
    await expect(sheet.getByTestId("gift-barcode-bars")).toBeVisible();
    if (shots) {
      await page.evaluate(() => Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))));
      await page.screenshot({ path: `${shots}/13-show-to-cashier.png` });
    }
    await expect(sheet.getByText("FIXTURE-GIFT-CODE", { exact: true })).toBeVisible();
    await expect(sheet.getByText("0000", { exact: true })).toBeVisible();
    const paper = await sheet.locator(".gift-barcode-paper").evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(paper).toBe("rgb(255, 255, 255)");
    await sheet.getByRole("button", { name: "Close" }).first().click();
    await expect(sheet).toHaveCount(0);
    // The order's id and Delete wait in Details.
    await page.getByTestId("gift-order-details").click();
    await expect(page.getByTestId("gift-order-details-sheet").getByTestId("gift-order-id")).toContainText("fixture-order-1");
    await expect(page.getByTestId("gift-order-details-sheet").getByTestId("gift-order-delete")).toBeVisible();
  });
}

/** The Dash wallet left one 0.05 DASH coin, below the fixture quote of 0.12345678 DASH. */
async function lowBalance(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c, i) =>
      i === 0 ? { ...c, amount: 5_000_000, spendable: true, reserved: false, userLocked: false } : { ...c, spendable: false },
    );
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
}

/** Prices on, with a fresh USD price. */
async function pricesOn(page: Page, price: string) {
  await page.evaluate((price) => {
    const f = window.__dwFixture!;
    f.world.rates.settings = { enabled: true, currency: "USD", disclosed: true };
    f.world.rates.cached = [{ code: "USD", price, rateAt: Math.floor(Date.now() / 1000), source: "ctx" }];
    f.emit({ kind: "rates" });
  }, price);
}

async function pickGroceries(page: Page, cents: number) {
  await page.getByLabel("Search merchants").fill("Market");
  await openGift(page, "hudson market");
  await page.getByTestId(`gift-amount-${cents}`).click();
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`a card the Dash wallet can't afford is refused before any order is placed (${theme})`, async ({ page }) => {
    await signIn(page, theme);
    await lowBalance(page);
    await pricesOn(page, "30");
    await pickGroceries(page, 10000);
    const short = page.getByTestId("gift-insufficient");
    await expect(short).toContainText("Not enough DASH in your Dash wallet for this card.");
    // $100 less 3.5% at $30: 3.21666667 DASH; the wallet can spend 0.05000000 DASH. The 0.20 still
    // confirming is someone else's payment, which no payment spends until it is locked or mined:
    // the estimate says what the quote's refusal says.
    await expect(short).toContainText("About 3.21666667 DASH needed");
    await expect(short).toContainText("your Dash wallet has 0.05 DASH");
    await expect(short).toContainText("Add about 3.16666667 DASH");
    await expect(page.getByTestId("gift-quote-submit")).toBeDisabled();
    await page.getByTestId("gift-quote-submit").click({ force: true });
    await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls).not.toContain("gift_card_create_order");
  });
}

test("without a price, a quote the Dash wallet can't pay with its fee is not kept and says so", async ({ page }) => {
  await signIn(page, "light");
  await lowBalance(page);
  // Nothing in Shielded to pay with either: gift-shielded.spec.ts buys with the balance that can.
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.balance = "0";
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
  });
  await pickGroceries(page, 10000);
  await expect(page.getByTestId("gift-insufficient")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  const short = page.getByTestId("gift-insufficient");
  // The fixture quote, 0.12345678 DASH, and its 22,600-duff network fee.
  await expect(short).toContainText("0.12368278 DASH needed with the network fee; you have 0.05 DASH");
  await expect(short).toContainText("Nothing was paid");
  await expect(short).toContainText("Add 0.07368278 DASH");
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await expect(page.getByText("PiggyCards hasn't confirmed this price", { exact: false })).toHaveCount(0);
  const calls = await page.evaluate(() => window.__dwFixture!.calls);
  expect(calls).toContain("gift_card_create_order");
  expect(calls).not.toContain("gift_card_delete_order");
  expect(calls).not.toContain("gift_card_draft");
  const kept = await page.evaluate(() =>
    (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<unknown[]> } }).__TAURI_INTERNALS__.invoke(
      "gift_card_orders",
      { walletId: window.__dwFixture!.world.wallets[0].summary.walletId },
    ),
  );
  expect(kept).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`an unconfirmed quote shows one Refresh and turns payable once PiggyCards confirms it (${theme})`, async ({ page }) => {
    await signIn(page, theme);
    await page.evaluate(() => (window.__dwFixture!.world.giftCardQuoteUnconfirmed = true));
    await pickGroceries(page, 2500);
    await page.getByTestId("gift-quote-submit").click();
    const order = page.getByTestId("gift-order-pane");
    await expect(order.getByTestId("gift-invoice-unverifiable")).toContainText("PiggyCards hasn't confirmed this price");
    await expect(order.getByRole("button", { name: "Refresh order" })).toHaveCount(1);
    await expect(order.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
    // Still confirming is no problem: no new price offered.
    await expect(order.getByRole("button", { name: "Get a new price" })).toHaveCount(0);
    await page.evaluate(() => (window.__dwFixture!.world.giftCardQuoteUnconfirmed = false));
    await expect(order.getByRole("button", { name: "Continue to Pay" })).toBeVisible({ timeout: 15_000 });
    await expect(order.getByTestId("gift-invoice-unverifiable")).toHaveCount(0);
    await expect(order.getByRole("button", { name: "Refresh order" })).toHaveCount(1);
  });
}

test("an order fulfilled only by a link can be redeemed", async ({ page }) => {
  await quote(page, "light", 5000);
  await openConfirmation(page);
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
  await expect(page.getByTestId("gift-redeem-online")).toHaveAttribute("title", "link-only.fixture.invalid");
  await page.getByRole("button", { name: "Redeem online" }).click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.giftClaimOpened)).toBe("link-only.fixture.invalid");
});

test("returning to an order with an unknown broadcast cannot start a second payment", async ({ page }) => {
  await page.clock.install();
  await quote(page, "light");
  await openConfirmation(page);
  await page.evaluate(() => { window.__dwFixture!.world.send.broadcast = "unknown"; });
  await send(page);
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await expect(page.getByTestId("pay-result-retry")).toBeVisible();
  const copy = page.getByRole("button", { name: "Copy transaction ID" });
  await copy.focus();
  // The quote window bounds signing only: the signed payment can still be relayed.
  await page.clock.fastForward(125_000);
  await expect(page.getByTestId("pay-result-retry")).toBeVisible();
  await expect(copy).toBeFocused();
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await page.getByTestId("pay-result-close").click();
  await page.getByTestId("sidebar-home").click();
  await toStores(page);
  await openMyCards(page);
  await page.getByTestId("gift-order-fixture-order-1").click();
  await expect(page.getByText(/contact support@piggy.cards with order fixture-order-1/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Resend original payment" })).toBeVisible();
});

test("an in-flight retry remains visible if its quote expires", async ({ page }) => {
  await page.clock.install();
  await quote(page, "light");
  await openConfirmation(page);
  await page.evaluate(() => { window.__dwFixture!.world.send.broadcast = "unknown"; });
  await send(page);
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("gift_card_broadcast"));
  const retry = page.getByTestId("pay-result-retry");
  await retry.click();
  await expect(retry).toBeHidden();
  await page.clock.fastForward(125_000);
  await expect(retry).toBeHidden();
  await expect(page.getByTestId("pay-result").getByRole("status")).toHaveText("The payment is being sent. Its result shows here.");
  await release.evaluate((settle) => settle());
  await release.dispose();
  // Still maybe sent, so the same payment can be relayed again.
  await expect(retry).toBeEnabled();
  await expect(page.getByTestId("pay-result-close")).toBeEnabled();
});

for (const network of ["testnet", "regtest"]) {
  test(`on ${network} PiggyCards and Bitrefill, which work on mainnet only, are not offered and never contacted`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light", `&network=${network}`));
    await expect(page.getByTestId("sidebar-home")).toBeVisible();
    await page.getByTestId("sidebar-settings").click();
    await expect(page.getByTestId("settings-gift-cards")).toBeVisible();
    await expect(piggyToggle(page)).toHaveCount(0);
    await expect(page.getByTestId("settings-gift-cards-bitrefill")).toHaveCount(0);
    await toStores(page);
    await expect(page.getByTestId("explore-merchants")).toBeVisible();
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls).not.toContain("gift_card_account");
    expect(calls.filter((c) => c.startsWith("bitrefill_gift"))).toEqual([]);
  });
}

test("an open gift card confirmation closes at the wallet quote deadline", async ({ page }) => {
  await page.clock.install();
  await quote(page, "light");
  await openConfirmation(page);
  await page.clock.fastForward(125_000);
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await expect(page.getByText(/This price expired/)).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("draft_prepare");
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`signing in with a password PiggyCards refuses asks for a new email code (${theme})`, async ({ page }) => {
    await signIn(page, theme);
    await openAccounts(page);
    const panel = page.getByTestId("piggy-account-panel");
    await panel.getByRole("button", { name: "Sign out" }).click();
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardPasswordRefused = true));
    await panel.getByRole("button", { name: "Sign in to PiggyCards" }).click();
    await expect(panel.getByText("Enter the code sent to fixture@example.invalid.")).toBeVisible();
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await panel.getByLabel("Email code", { exact: true }).fill("123456");
    await panel.getByRole("button", { name: "Verify email" }).click();
    await expect(panel.getByText("Signed in as fixture@example.invalid")).toBeVisible();
  });
}

test("a second account keeps the first one selectable, and each signup accepts the terms anew", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await piggyToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await openAccounts(page);
  const terms = page.getByLabel("I accept the PiggyCards terms and conditions");
  const signUp = async (email: string) => {
    await page.getByLabel("Email", { exact: true }).fill(email);
    await expect(terms).not.toBeChecked();
    await terms.check();
    await page.getByRole("button", { name: "Send email code" }).click();
    await page.getByLabel("Email code", { exact: true }).fill("123456");
    await page.getByRole("button", { name: "Verify email" }).click();
    await expect(page.getByText(`Signed in as ${email}`)).toBeVisible();
  };
  await signUp("first@example.invalid");
  await page.getByRole("button", { name: "Sign out" }).click();
  await page.getByRole("button", { name: "Use another account" }).click();
  await signUp("second@example.invalid");
  await page.getByRole("button", { name: "Sign out" }).click();
  await page.getByRole("button", { name: "Use another account" }).click();
  await page.getByRole("button", { name: "Sign in as first@example.invalid" }).click();
  await expect(page.getByText("Signed in as first@example.invalid")).toBeVisible();
});

test("expired unpaid orders delete in one click while paid orders ask for confirmation", async ({ page }) => {
  await page.clock.install();
  await quote(page, "light");
  // Let the unpaid quote expire, then delete it from My gift cards in one click.
  await page.clock.fastForward(125_000);
  await openMyCards(page);
  await expect(page.getByTestId("gift-order-fixture-order-1")).toBeVisible();
  await page.getByTestId("gift-order-fixture-order-1").click();
  await expect(page.getByText(/This price expired/)).toBeVisible();
  await page.getByTestId("gift-order-delete").click();
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await expect(page.getByTestId("gift-order-fixture-order-1")).toHaveCount(0);
  await expect(page.getByTestId("gift-orders-empty")).toBeVisible();

  // Create and pay a new order, then verify deletion requires confirmation with a warning.
  await toStores(page);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await openConfirmation(page);
  await send(page);
  await expect(page.getByText("FIXTURE-GIFT-CODE")).toBeVisible();

  // A card that arrived keeps Delete in Details.
  await page.getByTestId("gift-order-details").click();
  await page.getByTestId("gift-order-delete").click();
  await expect(page.getByTestId("gift-order-delete-confirm-box")).toContainText("Save any card code or PIN first.");
  await page.getByTestId("gift-order-delete-cancel").click();
  await expect(page.getByTestId("gift-order-delete-confirm-box")).toHaveCount(0);

  await page.getByTestId("gift-order-delete").click();
  await page.getByTestId("gift-order-delete-confirm").click();
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await openMyCards(page);
  await expect(page.getByTestId("gift-orders-empty")).toBeVisible();
});

test("CTX orders can be deleted from My gift cards", async ({ page }) => {
  await signIn(page, "dark");
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-custom").click();
  await page.getByTestId("gift-custom-input").fill("25");
  await chooseSeller(page, "ctx");
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("gift-order-pane")).toBeVisible();

  await openMyCards(page);
  await expect(page.getByTestId("gift-order-ctx-order-1")).toBeVisible();
  await page.getByTestId("gift-order-ctx-order-1").click();
  await page.getByTestId("gift-order-delete").click();
  await page.getByTestId("gift-order-delete-confirm").click();
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await expect(page.getByTestId("gift-order-ctx-order-1")).toHaveCount(0);
  await expect(page.getByTestId("gift-orders-empty")).toBeVisible();
});

test("an unpaid CTX order still offers Continue to Pay after a relaunch", async ({ page }) => {
  await signIn(page, "light");
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-custom").click();
  await page.getByTestId("gift-custom-input").fill("25");
  await chooseSeller(page, "ctx");
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();

  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await toStores(page);
  await openMyCards(page);
  await page.getByTestId("gift-order-ctx-order-1").click();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toHaveCount(0);

  // CTX re-quoted the order: no Pay, the reason, and a way to a new price.
  await page.evaluate(() => {
    window.__dwFixture!.world.ctxInvoiceProblem = "changed";
  });
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toContainText("CTX changed this order's price.");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await page.getByTestId("ctx-new-price").click();
  await expect(page.getByTestId("gift-purchase-pane")).toBeVisible();

  // The same problem on a merchant the catalog no longer has, though it has one whose name starts the same.
  await page.evaluate(() => {
    window.__dwFixture!.world.ctxGiftCards!.orders[0].merchantName = "Hudson Market Bakery";
  });
  await page.getByTestId("gift-purchase-pane").locator(".gift-close").click();
  await expect(page.getByTestId("gift-cards")).toBeVisible();
  await page.getByTestId("gift-order-ctx-order-1").click();
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toContainText("CTX changed this order's price.");
  await expect(page.getByTestId("ctx-new-price")).toHaveCount(0);
  // The way on is another store: Stores, every merchant, nothing typed.
  await page.getByTestId("gift-other-store").click();
  await expect(page.getByTestId("gift-cards")).toHaveCount(0);
  await expect(page.getByTestId("explore-search")).toHaveValue("");
  await expect(page.getByTestId("explore-scope-all")).toHaveAttribute("aria-pressed", "true");
});

/** Signs in to CTX and orders $25 at Hudson Market, CTX asking to be paid through a payment request. */
async function ctxRequestOrder(page: Page, ack: "acknowledged" | "notYetAcknowledged" | "notAcknowledged", failure?: Bip70Failure) {
  await signIn(page, "light");
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await page.evaluate(([a, f]) => {
    window.__dwFixture!.world.ctxPaymentRequest = a;
    if (f) window.__dwFixture!.world.ctxRequestFailure = f;
  }, [ack, failure ?? null] as const);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-custom").click();
  await page.getByTestId("gift-custom-input").fill("25");
  await chooseSeller(page, "ctx");
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
}

test("a CTX order paid through its payment request: the request's outputs are paid and CTX is told", async ({ page }) => {
  await ctxRequestOrder(page, "acknowledged");
  const checkout = page.getByTestId("ctx-request-checkout");
  await expect(checkout).toContainText("0.12345678");
  await checkout.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.12345678");
  // CTX's request is not signed: CTX asks, from CTX's own host, with no warning.
  await expect(page.getByTestId("pay-confirm-request-name")).toHaveText("CTX");
  await expect(page.getByTestId("pay-confirm-request-host")).toContainText("pay.ctx.com");
  await expect(page.getByTestId("pay-confirm-request-merchant")).not.toContainText("Not verified");
  await expect(page.getByTestId("pay-confirm-request-unverified")).toHaveCount(0);
  await send(page);
  await expect(page.getByTestId("ctx-request-checkout")).toHaveCount(0);
  await expect(page.getByTestId("gift-fulfilling")).toBeVisible();
  const order = await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0]);
  expect([order.status, order.txid !== null]).toEqual(["paid", true]);
});

test("a CTX payment request over the card's value warns before paying", async ({ page }) => {
  await ctxRequestOrder(page, "acknowledged");
  // 0.12345678 DASH for a $25 card.
  const note = page.getByTestId("ctx-request-checkout").getByTestId("gift-market-price");
  await pricesOn(page, "200");
  await expect(note).toHaveText("Estimated value at the wallet’s USD rate: $24.69");
  await expect(note).not.toHaveAttribute("role", "alert");
  await pricesOn(page, "250");
  await expect(note).toHaveText("About $30.86: more than 5% over the card value.");
  await expect(note).toHaveAttribute("role", "alert");
});

test("a CTX request payment CTX never acknowledges stays sent and names what to send support", async ({ page }) => {
  await ctxRequestOrder(page, "notAcknowledged");
  await page.getByTestId("ctx-request-checkout").getByRole("button", { name: "Continue to Pay" }).click();
  await send(page);
  const untold = page.getByTestId("ctx-payment-untold");
  await expect(untold).toContainText("support@ctx.com");
  await expect(untold).toContainText("ctx-order-1");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toHaveCount(0);
});

test("a CTX request payment CTX has not acknowledged yet reads as sent, never as unpaid", async ({ page }) => {
  await page.clock.install();
  await ctxRequestOrder(page, "notYetAcknowledged");
  await page.getByTestId("ctx-request-checkout").getByRole("button", { name: "Continue to Pay" }).click();
  await send(page);
  await page.clock.runFor(31_000);
  const pane = page.getByTestId("gift-order-pane");
  await expect(pane).toContainText("Your payment may have been sent and could still reach CTX.");
  await expect(pane).toContainText("ctx-order-1");
  await expect(pane).toContainText("Payment submitted");
  await expect(pane).not.toContainText("Awaiting payment");
  await expect(page.getByTestId("ctx-payment-untold")).toHaveCount(0);
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await expect(page.getByTestId("gift-order-delete")).toHaveCount(0);
  await openMyCards(page);
  const row = page.getByTestId("gift-order-ctx-order-1");
  await expect(row).toContainText("Payment submitted");
  await expect(row).not.toContainText("Awaiting payment");
  await row.click();
  await expect(pane).toContainText("Your payment may have been sent and could still reach CTX.");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await expect(page.getByTestId("gift-order-delete")).toHaveCount(0);
});

test("a CTX sign-in gone before signing reads as a sign-in, not as CTX out of reach, and nothing is paid", async ({ page }) => {
  await ctxRequestOrder(page, "acknowledged");
  await page.getByTestId("ctx-request-checkout").getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.evaluate(() => {
    const world = window.__dwFixture!.world;
    world.ctxPrepareRefusal = "Sign in to CTX first.";
    world.ctxGiftCards!.account = { kind: "signedOut" };
  });
  await send(page);
  // The account is read again: signed out, the order closes and CTX's sign-in is what is offered.
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await expect(page.getByText("Can't reach CTX")).toHaveCount(0);
  await openAccounts(page);
  await expect(page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true })).toBeVisible();
  const order = await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0]);
  expect([order.status, order.txid]).toEqual(["unpaid", null]);
});

test("a sent CTX order CTX was not told of yet moves on when My gift cards is read: the retry, not the list, tells CTX", async ({ page }) => {
  await page.clock.install();
  await ctxRequestOrder(page, "notYetAcknowledged");
  await page.getByTestId("ctx-request-checkout").getByRole("button", { name: "Continue to Pay" }).click();
  await send(page);
  await page.clock.runFor(31_000);
  await expect(async () => {
    await page.clock.runFor(200);
    await expect(page.getByTestId("gift-order-pane")).toContainText("Payment submitted", { timeout: 200 });
  }).toPass({ timeout: 10_000 });
  const before = await page.evaluate(() => window.__dwFixture!.world.ctxRetryCalls ?? 0);
  await page.evaluate(() => (window.__dwFixture!.world.ctxRetryAcknowledges = true));
  // Back to My gift cards from the order, well before the next timed retry (30 s): showing the list
  // runs the retry once, which alone moves the order on.
  await openMyCards(page);
  const row = page.getByTestId("gift-order-ctx-order-1");
  await expect(row).not.toContainText("Awaiting payment");
  const start = await page.evaluate(() => Date.now());
  await expect(async () => {
    await page.clock.runFor(200);
    await expect(row).toContainText("Processing", { timeout: 200 });
  }).toPass({ timeout: 15_000 });
  expect(await page.evaluate((t) => Date.now() - t, start)).toBeLessThan(25_000);
  await expect(row).not.toContainText("Awaiting payment");
  expect(await page.evaluate(() => window.__dwFixture!.world.ctxRetryCalls ?? 0)).toBeGreaterThan(before);
  expect(await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0].status)).toBe("paid");
});

test("a CTX request that expires before it is paid needs a new price", async ({ page }) => {
  await page.clock.install();
  await signIn(page, "light");
  await page.evaluate(() => (window.__dwFixture!.world.ctxRequestValidSecs = 5));
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await page.evaluate(() => (window.__dwFixture!.world.ctxPaymentRequest = "acknowledged"));
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-custom").click();
  await page.getByTestId("gift-custom-input").fill("25");
  await chooseSeller(page, "ctx");
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  const checkout = page.getByTestId("ctx-request-checkout");
  await expect(checkout.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await page.clock.runFor(6_000);
  await expect(checkout.getByTestId("ctx-new-price")).toHaveText("Get a new price");
  await expect(checkout.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
});

const REQUEST_EXITS: [Bip70Failure, string, string][] = [
  [{ kind: "fetchFailed" }, "ctx-request-retry", "Try again"],
  [{ kind: "expired" }, "ctx-new-price", "Get a new price"],
  [{ kind: "invalidAmount" }, "ctx-new-price", "Get a new price"],
  [{ kind: "badSignature" }, "gift-other-store", "Choose another store"],
  [{ kind: "insecureUrl" }, "gift-other-store", "Choose another store"],
  [{ kind: "noPaymentUrl" }, "gift-other-store", "Choose another store"],
];

for (const [reason, exit, label] of REQUEST_EXITS) {
  test(`a CTX request that does not open (${reason.kind}) offers "${label}"`, async ({ page }) => {
    await ctxRequestOrder(page, "acknowledged", reason);
    const checkout = page.getByTestId("ctx-request-checkout");
    const failed = checkout.getByTestId("ctx-request-failed");
    await expect(failed).toBeVisible();
    if (reason.kind === "invalidAmount") await expect(failed).toHaveText("CTX changed this order's price.");
    await expect(checkout.getByTestId(exit)).toHaveText(label);
    await expect(checkout.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  });
}

test("a CTX order this wallet can't pay says so, with no new price to buy", async ({ page }) => {
  await ctxRequestOrder(page, "acknowledged");
  await page.evaluate(() => (window.__dwFixture!.world.ctxInvoiceProblem = "unreadable"));
  await page.getByRole("button", { name: "Refresh order" }).click();
  const state = page.getByTestId("ctx-invoice-unverifiable");
  await expect(state).toContainText("CTX asks for a payment this wallet can't make. Nothing was paid.");
  await expect(page.getByTestId("ctx-new-price")).toHaveCount(0);
  await expect(state.getByTestId("gift-other-store")).toBeVisible();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
});

test("post-send shows exponential fulfillment progress for 30s before delayed fallback", async ({ page }) => {
  test.slow(); // the whole purchase comes first: up to 30 s in a busy WebKit
  await page.clock.install();
  await signIn(page, "dark");
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-custom").click();
  await page.getByTestId("gift-custom-input").fill("25");
  await chooseSeller(page, "ctx");
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await send(page);

  // Transitions immediately to fulfillment progress bar with no blocking "Payment sent" sheet.
  await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
  await expect(page.getByTestId("gift-fulfilling")).toBeVisible();
  await expect(page.getByTestId("gift-fulfilling")).toContainText("Payment sent — issuing your gift card");

  // At 7 seconds, progress bar reaches ~90%. The page's clock stands still meanwhile: running on, it left the 90 after 0.2 s.
  await pauseSoon(page);
  await page.clock.fastForward(7_000);
  const bar = async () => Number(await page.getByTestId("gift-fulfilling-bar").getAttribute("aria-valuenow"));
  await expect.poll(bar).toBeGreaterThanOrEqual(90);
  expect(await bar(), "not done yet").toBeLessThanOrEqual(98);

  // Past 30 seconds, the grace window finishes and shows the delayed processing follow-up.
  await page.clock.fastForward(24_000);
  await expect(page.getByTestId("gift-fulfilling")).toHaveCount(0);
  await expect(page.getByText(/Taking longer than usual/)).toBeVisible();
});

test("signing out of a provider hides an open completed voucher immediately", async ({ page }) => {
  await quote(page, "dark", 5000);
  await openConfirmation(page);
  await send(page);
  await expect(page.getByRole("button", { name: "Redeem online" })).toBeVisible();

  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await openMyCards(page);
  await page.getByTestId("gift-order-fixture-order-1").click();
  await expect(page.getByTestId("gift-order-pane")).toBeVisible();
  await expect(page.getByRole("button", { name: "Redeem online" })).toBeVisible();

  await openAccounts(page);
  await page.getByTestId("piggy-account-panel").getByRole("button", { name: "Sign out" }).click();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("gift-order-pane")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Redeem online" })).toHaveCount(0);
});

test("Bitrefill multi-country guest checkout works in EUR and shows provider fee and instructions", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await bitrefillToggle(page).check({ timeout: 3000 });
  await toStores(page);

  // US Bitrefill catalog loads immediately without login.
  await expect(giftRow(page, "pixel arcade")).toBeVisible();

  // Switch to Germany (EUR) — shows EUR catalog.
  await pickCountry(page, "DE");
  await expect(giftRow(page, "amazon de")).toBeVisible();
  await openGift(page, "amazon de");

  // How to use the card can be read before it is paid.
  await page.getByTestId("gift-buy-how").click();
  const opened = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "gift_card_open_link").length);
  await page.getByTestId("gift-buy-how-sheet").getByRole("link", { name: "amazon.de/einloesen" }).click();
  await expect.poll(opened).toBe(1);
  await page.keyboard.press("Escape");

  // Select €25 — shows €26.25 total (+5% provider fee); a guest is asked for the receipt's address on the way.
  await page.getByTestId("gift-amount-2500").click();
  await expect(page.getByTestId("gift-fee-row")).toContainText("+5%");
  await expect(page.getByTestId("gift-summary")).toContainText("€26.25");
  // The currency once, as the locale writes it: "€26.25", never "€26.25 EUR".
  await expect(page.getByTestId("gift-summary")).not.toContainText("EUR");

  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("bitrefill-guest-buy")).toBeDisabled();
  await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
  await page.getByTestId("bitrefill-guest-buy").click();

  // Standard Dash confirmation & fulfillment.
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
  await expect(page.getByText("FIXTURE-BITREFILL-CODE")).toBeVisible();
  await expect(page.getByText("4321", { exact: true })).toBeVisible();
  // Bitrefill names a QR code for this card: drawn as given, with no switch.
  await expect(page.getByTestId("gift-redeem-code")).toHaveAttribute("data-format", "qr");
  await expect(page.getByTestId("gift-barcode-qr")).toBeVisible();
  await expect(page.getByTestId("gift-redeem-switch")).toHaveCount(0);
  await page.getByTestId("gift-redeem-how").click();
  await page.getByTestId("gift-instructions").getByRole("link", { name: "amazon.de/einloesen" }).click();
  await expect.poll(opened).toBe(2);
  await expect(page.getByTestId("gift-instructions").getByRole("alert")).toHaveCount(0);
  await page.getByTestId("gift-instructions").getByRole("button", { name: "Close" }).first().click();

  // Unified My gift cards tab displays the EUR order cleanly.
  await openMyCards(page);
  await expect(page.getByTestId("gift-order-br-order-1")).toContainText("€25.00");
  await expect(page.getByTestId("gift-order-br-order-1")).not.toContainText("EUR");
});

test("a Bitrefill order whose payment request contradicts its quote says so and offers a new price", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await bitrefillToggle(page).check({ timeout: 3000 });
  await toStores(page);
  await page.evaluate(() => (window.__dwFixture!.world.giftCardQuoteUnconfirmed = true));
  await openGift(page, "pixel arcade");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-2000").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
  await page.getByTestId("bitrefill-guest-buy").click();
  const state = page.getByTestId("bitrefill-invoice-unverifiable");
  await expect(state).toContainText("Bitrefill's payment request doesn't match this price.");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  // The product is sold in another currency by now: not a card for this order.
  await page.evaluate(() => void (window.__dwFixture!.world.bitrefillOrderCurrency = "EUR"));
  await page.getByRole("button", { name: "Refresh order" }).click();
  await expect(state.getByTestId("gift-other-store")).toHaveText("Choose another store");
  await expect(state.getByRole("button", { name: "Get a new price" })).toHaveCount(0);
  await page.evaluate(() => void (window.__dwFixture!.world.bitrefillOrderCurrency = undefined));
  await page.getByRole("button", { name: "Refresh order" }).click();
  await state.getByRole("button", { name: "Get a new price" }).click();
  await expect(page.getByTestId("gift-purchase-pane")).toBeVisible();
});

for (const theme of FUNCTIONAL_THEMES)
  test(`a company's own reason stands beside the app's sentence, and is left out when it gave none (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet&lang=de"));
    await page.getByTestId("sidebar-settings").click();
    await bitrefillToggle(page).check({ timeout: 3000 });
    await toStores(page);
    await openGift(page, "pixel arcade");
    await page.getByTestId("gift-mode-fixed").click();
    await page.getByTestId("gift-amount-2000").click();
    const buy = async () => {
      await page.getByTestId("gift-quote-submit").click();
      await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
      await page.getByTestId("bitrefill-guest-buy").click();
    };
    const refuse = async (words: string) => {
      await page.evaluate((said) => void (window.__dwFixture!.world.bitrefillRefusal = said), words);
      await buy();
    };
    const why = page.getByTestId("gift-purchase-pane").getByRole("alert");
    await refuse("Out of stock until Monday");
    await expect(why).toHaveText("Bitrefill hat die Anfrage abgelehnt. Das Unternehmen meldet: “Out of stock until Monday”");
    await refuse("");
    await expect(why).toHaveText("Bitrefill hat die Anfrage abgelehnt. Prüfe die Angaben und versuche es erneut.");
    // The longest quotation, in one word: it wraps in its box.
    await refuse(`No ${"stock".repeat(31)}…`);
    await expect(why).toContainText("stockstock");
    expect(await why.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    // On an order, which may be paid by now, the company's words are not quoted.
    await page.evaluate(() => void delete window.__dwFixture!.world.bitrefillRefusal);
    await buy();
    const order = page.getByTestId("gift-order-pane");
    const refresh = order.getByRole("button", { name: "Bestellung aktualisieren" });
    await expect(refresh).toBeEnabled();
    await page.evaluate(() => void (window.__dwFixture!.world.bitrefillRefusal = "Please pay again"));
    await refresh.click();
    await expect(order.getByRole("alert")).toHaveText("Bitrefill konnte die Anfrage nicht abschließen. Versuche es erneut.");
  });

test("Bitrefill OAuth sign-in removes guest email prompt and merges with CTX in US", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "dark", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await bitrefillToggle(page).check({ timeout: 3000 });
  await toStores(page);

  // Hudson Market merges CTX + Bitrefill without duplication and picks CTX's 5% discount,
  // while still letting a signed-out user switch to Bitrefill guest checkout.
  await expect(giftRow(page, "hudson market")).toHaveCount(1);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-5000").click();
  const picker = page.getByTestId("gift-provider-picker");
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await picker.click();
  await page.getByTestId("gift-offer-bitrefill").click();
  await expect(page.getByTestId("gift-quote-submit")).toHaveText("Buy");
  await picker.click();
  await page.getByTestId("gift-offer-ctx").click();
  await expect(page.getByTestId("gift-quote-submit")).toHaveText("Sign in to CTX");

  // Switching to Japan preserves non-Latin merchants, formats ¥1,000 chips accurately, and avoids fake fee-free totals.
  await pickCountry(page, "JP");
  await expect(giftRow(page, "楽天ポイント")).toBeVisible();
  await openGift(page, "amazon co jp");
  await expect(page.getByTestId("gift-amount-100000")).toContainText("1,000");
  await page.getByTestId("gift-amount-100000").click();
  await expect(page.getByTestId("gift-estimate-unavailable")).toBeVisible();
  await pickCountry(page, "US");

  // Sign in with Bitrefill in one click directly from the purchase pane — guest email prompt disappears immediately.
  await openGift(page, "pixel arcade");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-2000").click();
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("bitrefill-guest-email")).toBeVisible();
  await page.getByTestId("bitrefill-inline-signin").click();
  await expect(page.getByTestId("bitrefill-guest-email")).toHaveCount(0);
  await expect(page.getByTestId("gift-quote-submit")).toBeEnabled();

  // Once signed in to Bitrefill, a merged merchant starts with it, though CTX saves more, and asks for no address.
  await openGift(page, "hudson market");
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-5000").click();
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await expect(page.getByTestId("gift-summary")).toContainText("$52.50");
  await picker.click();
  await expect(page.getByTestId("gift-offer-ctx")).toContainText("Save 5%");
  await page.keyboard.press("Escape");
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("gift-order-pane")).toContainText("Sold by Bitrefill");

  // Accounts modal also reflects the signed-in Bitrefill state.
  await openAccounts(page);
  await expect(page.getByTestId("bitrefill-sign-out")).toBeVisible();
});

test("gift-card confirmation sheet stays up when a quote expires mid-send and closes when idle", async ({ page }) => {
  // PiggyCards: quote expiring mid-send keeps ConfirmSheet open and hides the expired notice.
  await page.clock.install();
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&hold=draft_prepare"));
  await page.getByTestId("sidebar-settings").click();
  await piggyToggle(page).check({ timeout: 3000 });
  await piggySignedIn(page);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();

  await send(page);
  await page.waitForFunction(() => window.__dwFixture!.calls.includes("draft_prepare"));
  await page.clock.fastForward(125_000);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByText(/This price expired/)).toHaveCount(0);

  // Releasing the held send settles cleanly without leaving the user stranded.
  await page.evaluate(() => window.__dwFixture!.release("draft_prepare"));
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);

  // Control: an idle confirmation sheet (Send not pressed) still closes when its quote expires.
  await openGift(page, "hudson market");
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.clock.fastForward(125_000);
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await expect(page.getByText(/This price expired/)).toBeVisible();
});

test("CTX and Bitrefill confirmation sheets stay up when a quote expires mid-send", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check({ timeout: 3000 });
  await bitrefillToggle(page).check({ timeout: 3000 });
  await toStores(page);

  // CTX checkout: hold draft_prepare, press Send, expire the 120s quote.
  await openGift(page, "hudson market");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-5000").click();
  await chooseSeller(page, "ctx");
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();

  const ctxPrepareCount = await page.evaluate(() => {
    (window as unknown as { __release?: () => void }).__release = window.__dwFixture!.hold("draft_prepare");
    return window.__dwFixture!.calls.filter((c) => c === "draft_prepare").length;
  });
  await send(page);
  await page.waitForFunction((n) => window.__dwFixture!.calls.filter((c) => c === "draft_prepare").length > n, ctxPrepareCount);
  await page.clock.fastForward(125_000);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByText(/This price expired/)).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { __release?: () => void }).__release?.());
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);

  // Bitrefill checkout: hold draft_prepare, press Send, expire the 900s quote.
  await openGift(page, "pixel arcade");
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-2000").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("bitrefill-inline-signin").click();
  await expect(page.getByTestId("gift-seller-step")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();

  const bitrefillPrepareCount = await page.evaluate(() => {
    (window as unknown as { __release?: () => void }).__release = window.__dwFixture!.hold("draft_prepare");
    return window.__dwFixture!.calls.filter((c) => c === "draft_prepare").length;
  });
  await send(page);
  await page.waitForFunction((n) => window.__dwFixture!.calls.filter((c) => c === "draft_prepare").length > n, bitrefillPrepareCount);
  await page.clock.fastForward(905_000);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByText(/This price expired/)).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { __release?: () => void }).__release?.());
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
});

test("CTX offers stay visible when switching A to B and back", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check();
  await bitrefillToggle(page).check();
  await toStores(page);
  const picker = page.getByTestId("toolbar-wallet-picker");
  const row = giftRow(page, "hudson market");

  const assertProviders = async () => {
    await expect(row).toContainText("Gift card");
    await expect(giftRow(page, "corner roast coffee")).toBeVisible();
  };
  await assertProviders();
  await selectWallet(page, { index: 1 });
  await assertProviders();
  await selectWallet(page, { index: 0 });
  await assertProviders();
  await selectWallet(page, { index: 1 });
  const selected = await picker.getAttribute("data-wallet-id");
  await page.reload();
  await expect(picker).toHaveAttribute("data-wallet-id", selected!);
});

test("a $100 CTX amount can be quoted while Bitrefill details are loading", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).check();
  await bitrefillToggle(page).check();
  await toStores(page);
  await openAccounts(page);
  const ctx = page.getByTestId("ctx-account-panel");
  await ctx.getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await ctx.getByRole("button", { name: "Send login code" }).click();
  await ctx.getByLabel("Verification code", { exact: true }).fill("123456");
  await ctx.getByRole("button", { name: "Verify", exact: true }).click();
  await expect(ctx.getByRole("button", { name: "Sign out", exact: true })).toBeVisible();
  await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).click();
  await toStores(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("bitrefill_gift_card_merchant"));
  try {
    await openGift(page, "hudson market");
    await page.getByTestId("gift-custom-input").fill("100");
    await expect(page.getByTestId("gift-summary")).toContainText("$100.00");
    await page.getByTestId("gift-provider-picker").click();
    await expect(page.getByTestId("gift-offer-bitrefill")).toContainText("Checking price…");
    await page.keyboard.press("Escape");
    await page.getByTestId("gift-quote-submit").click();
    const order = page.getByTestId("gift-order-pane");
    await expect(order).toContainText("Sold by CTX");
    await expect(order).toContainText("$100.00");
    await expect(order.getByRole("button", { name: "Continue to Pay" })).toBeEnabled();
  } finally {
    await release.evaluate((done) => done());
  }
});

for (const [size, viewport] of [["default", SHELL_WIDTHS.default], ["minimum", SHELL_WIDTHS.narrow]] as const)
  test(`a paid card's long number and PIN, and its order id, show whole in a ${size} window`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await quote(page, "light");
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardLongCode = true));
    await openConfirmation(page);
    await send(page);
    await expectWhole(page.getByTestId("gift-redeem-number"), "6006491234567890123456789012345678");
    await expectWhole(page.getByTestId("gift-redeem-pin"), "84210975316420");
    await page.getByTestId("gift-order-details").click();
    await expectWhole(page.getByTestId("gift-order-details-sheet").getByTestId("gift-order-id"), "fixture-order-1");
  });

for (const theme of FUNCTIONAL_THEMES) {
  test(`opening Accounts recovers CTX stuck in canSignIn after a transient load failure (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await expect(page.getByTestId("sidebar-settings")).toBeVisible();

    // Seed a transient-failure canSignIn state before CTX is enabled so ctxState adopts it.
    await page.evaluate(() => {
      window.__dwFixture!.world.ctxGiftCards = {
        account: { kind: "canSignIn", email: "ctx@example.invalid" },
        pendingEmail: null,
        orders: [],
        nextOrderId: 1,
      };
    });

    await page.getByTestId("sidebar-settings").click();
    await ctxToggle(page).check({ timeout: 3000 });

    await toStores(page);
    await openMyCards(page);
    await expect.poll(() =>
      page.evaluate(() => window.__dwFixture!.calls.includes("ctx_gift_card_account")),
    ).toBe(true);

    // Backend recovers; opening Accounts should refetch and show CTX signed in.
    await page.evaluate(() => {
      window.__dwFixture!.world.ctxGiftCards!.account = { kind: "signedIn", email: "ctx@example.invalid" };
    });

    await page.getByTestId("gift-accounts-toggle").click();
    await expect(page.getByTestId("gift-accounts-drawer")).toBeVisible();
    await expect(page.getByTestId("ctx-account-panel").getByRole("button", { name: "Sign out", exact: true })).toBeVisible();
  });
}

/** A window whose sample history holds a payment that bought a CTX card, with its details open. `out`: signed out of CTX. `logo`: this computer has the merchant's logo. */
async function boughtFromCtx(page: Page, theme: Theme, { out = false, extra = "", logo = true }: { out?: boolean; extra?: string; logo?: boolean } = {}) {
  await page.goto(fixtureUrl("funded", theme, `&network=mainnet&giftCards=on${extra}`));
  await expect(page.getByTestId("sidebar-activity")).toBeVisible();
  // A payment of the sample history stands for the one that bought the card.
  await page.evaluate(({ out, logo }) => {
    const { world } = window.__dwFixture!;
    if (!logo) world.giftCardLogosHere = [];
    const [{ rows, summary }] = world.wallets;
    const paid = rows.find((r) => r.label === "Alice")!;
    paid.label = null;
    const order = { id: "ctx-order-1", walletId: summary.walletId, merchantName: "Hudson Market", cents: 2500, status: "fulfilled" as const, invoice: null, request: null, txid: paid.txid, paymentUnknown: false, createdAt: 1, expiresAt: 0, paid: true, redeemHost: null };
    const saved = (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 });
    saved.account = out ? { kind: "signedOut" } : { kind: "signedIn", email: "ctx@example.invalid" };
    saved.orders.push(order, { ...order, id: "ctx-order-2", merchantName: "Corner Roast Coffee", txid: "cd".repeat(32) });
  }, { out, logo });
  await openPayment(page, logo);
}

/** The bought card's payment, from Activity. */
async function openPayment(page: Page, logo = true) {
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator("button.tx-row", { hasText: "Hudson Market" });
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Gift card");
  await expect(row.locator("img.tx-gift-logo")).toHaveCount(logo ? 1 : 0);
  await row.click();
}

const showCard = (page: Page) => page.getByTestId("tx-detail-view-gift-card").click();
const cardShown = async (page: Page) => {
  await expect(page.getByTestId("gift-redeem-code")).toBeVisible();
  await expect(page.getByTestId("gift-order-ctx-order-1")).toHaveAttribute("aria-pressed", "true");
};

// The code to scan was only under Stores ▸ My gift cards: a card is found again from its payment, too.
for (const theme of THEMES)
  test(`a gift card's payment in Activity names the merchant and opens the card with its code (${theme})`, async ({ page }) => {
    await boughtFromCtx(page, theme);
    const fact = page.getByTestId("tx-detail-gift-card");
    await expect(fact).toContainText("Hudson Market");
    await expect(fact).toContainText("$25.00 · CTX");
    await showCard(page);
    await cardShown(page);
    // Taken once: the list doesn't open it again after another card.
    await page.getByTestId("gift-order-ctx-order-2").click();
    await expect(page.getByTestId("gift-order-ctx-order-2")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("gift-order-ctx-order-1")).toHaveAttribute("aria-pressed", "false");
  });

// The history doesn't hold the store, and pages: the search reaches a payment it has not loaded, and counts right.
test("Activity's search finds a gift card's payment by its store, on a page not loaded yet too", async ({ page }) => {
  await page.goto(fixtureUrl("large", "light", "&network=mainnet&giftCards=on"));
  await expect(page.getByTestId("sidebar-activity")).toBeVisible();
  const txids = await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const [{ rows, summary }] = world.wallets;
    // Two payments the page has not loaded, and one of another store; the user named one of them.
    const sent = rows.filter((r) => r.category === "sent").slice(300, 500);
    const paid = [sent[0], sent[50], sent[100]];
    paid.forEach((r, i) => (r.label = i === 1 ? "Birthday present" : "CTX"));
    const saved = (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 });
    ["Hudson Market", "Hudson Market", "Corner Roast Coffee"].forEach((merchantName, i) =>
      saved.orders.push({ id: `ctx-order-${i}`, walletId: summary.walletId, merchantName, cents: 2500, status: "fulfilled", invoice: null, request: null, txid: paid[i].txid, paymentUnknown: false, createdAt: 1, expiresAt: 0, paid: true, redeemHost: null }),
    );
    return paid.map((r) => r.txid);
  });
  await page.getByTestId("sidebar-activity").click();
  await expect(page.getByTestId("tx-list").locator("button.tx-row").first()).toBeVisible();
  for (const txid of txids) await expect(page.locator(`button.tx-row[data-txid="${txid}"]`)).toHaveCount(0);
  const search = page.getByTestId("tx-search").locator("input");
  await search.fill("hudson");
  await expect(page.getByTestId("tx-footer")).toHaveText("2 transactions");
  await expect(page.locator(`button.tx-row[data-txid="${txids[0]}"]`)).toContainText("Hudson Market");
  await expect(page.locator(`button.tx-row[data-txid="${txids[1]}"]`)).toContainText("Birthday present");
  await search.fill("birthday");
  await expect(page.getByTestId("tx-footer")).toHaveText("1 transaction");
  await search.fill("hudson books");
  await expect(page.getByTestId("tx-empty")).toBeVisible();
});

// Nothing found while the wallet's gift cards could not be read is no answer: the store may be one of theirs.
test("Activity's search says when it couldn't read the wallet's gift cards, and finds the store on another try", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&giftCards=on&fail=gift_card_payments:none"));
  await expect(page.getByTestId("sidebar-activity")).toBeVisible();
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const [{ rows, summary }] = world.wallets;
    const paid = rows.find((r) => r.label === "Alice")!;
    paid.label = "CTX";
    (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 }).orders.push({ id: "ctx-order-1", walletId: summary.walletId, merchantName: "Hudson Market", cents: 2500, status: "fulfilled", invoice: null, request: null, txid: paid.txid, paymentUnknown: false, createdAt: 1, expiresAt: 0, paid: true, redeemHost: null });
  });
  await page.getByTestId("sidebar-activity").click();
  const rows = page.getByTestId("tx-list").locator("button.tx-row");
  await expect(rows.first()).toBeVisible();
  await expect(page.getByTestId("tx-retry")).toHaveCount(0);
  const search = page.getByTestId("tx-search").locator("input");
  await search.fill("hudson");
  await expect(page.getByTestId("tx-retry")).toBeVisible();
  await expect(page.getByTestId("tx-empty")).toHaveCount(0);
  await expect(page.getByTestId("tx-footer")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.fail("gift_card_payments", null));
  await page.getByTestId("tx-retry").click();
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("Hudson Market");
  await expect(page.getByTestId("tx-footer")).toHaveText("1 transaction");
  await expect(page.getByTestId("tx-retry")).toHaveCount(0);
});

test("a wallet unlocked for mixing only searches Activity without its gift cards, which it can't open", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&giftCards=on&fail=gift_card_payments:none"));
  await expect(page.getByTestId("sidebar-activity")).toBeVisible();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.lock = { ...f.world.lock, state: "unlockedMixingOnly" };
    f.emit({ kind: "vaultLockState", network: f.world.launch.network.dirName, state: "unlockedMixingOnly" });
  });
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-search").locator("input").fill("hudson");
  await expect(page.getByTestId("tx-empty")).toBeVisible();
  await expect(page.getByTestId("tx-retry")).toHaveCount(0);
});

// Whose card it was says who the payment was with, which Home leaves out while balances are hidden (DP3-07 D8).
test("Home names a gift card's store, but not while balances are hidden", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-home").click();
  const txid = await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0].txid);
  const row = page.locator(`.page-overview button.tx-row[data-txid="${txid}"]`);
  await expect(row).toContainText("Hudson Market");
  await expect(row.locator("img.tx-gift-logo")).toBeVisible();
  await page.getByTestId("toolbar-discreet").click();
  await expect(row.locator(".tx-row-title")).toHaveText("Sent");
  await expect(row.locator("img.tx-gift-logo")).toHaveCount(0);
  expect(await row.evaluate((r) => r.outerHTML)).not.toContain("Hudson Market");
});

// An order an earlier version kept has the store's name only: the seller's page brings its logo, never the history.
test("an older gift card's payment gets its store's logo once My gift cards has shown it", async ({ page }) => {
  await boughtFromCtx(page, "light", { logo: false });
  await expect(page.getByTestId("tx-detail-gift-card")).toContainText("Hudson Market");
  await expect(page.locator("img.tx-gift-logo")).toHaveCount(0);
  const asked = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => /gift_card_(logo|merchants|catalog|brands)/.test(c)));
  expect(await asked()).toEqual([]);
  await showCard(page);
  await cardShown(page);
  await expect(page.getByTestId("gift-order-ctx-order-1").locator(".gift-logo-tile img")).toBeVisible();
  await openPayment(page);
  await expect(page.getByTestId("tx-detail-summary").locator("img.tx-gift-logo")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-home").click();
  await expect(page.locator(".page-overview button.tx-row", { hasText: "Hudson Market" }).locator("img.tx-gift-logo")).toBeVisible();
});

test("a gift card asked for from its payment while signed out of its seller opens after the sign-in", async ({ page }) => {
  await boughtFromCtx(page, "light", { out: true });
  await showCard(page);
  // This sheet opens by itself, and a moment after it is drawn it puts focus on Close: text typed before that is lost.
  await expect(page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close" })).toBeFocused();
  const panel = page.getByTestId("ctx-account-panel");
  await panel.getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await panel.getByRole("button", { name: "Send login code" }).click();
  await panel.getByLabel("Verification code", { exact: true }).fill("123456");
  await panel.getByRole("button", { name: "Verify" }).click();
  await cardShown(page);
  await expect(page.getByTestId("gift-accounts-drawer")).toHaveCount(0);
});

test("a gift card asked for from its payment before its seller is agreed to opens after the agreement", async ({ page }) => {
  await boughtFromCtx(page, "light", { extra: "&services=ask" });
  await showCard(page);
  await expect(page.getByTestId("gift-services")).toBeVisible();
  await page.getByTestId("services-continue").click();
  await cardShown(page);
});

test("a gift card asked for from its payment opens over a purchase left open, and before a slow seller answers", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await showCard(page);
  await cardShown(page);
  // An unpaid order whose price ran out offers its brand again; that purchase is left open.
  await page.evaluate(() => void Object.assign(window.__dwFixture!.world.ctxGiftCards!.orders[1], { status: "unpaid", txid: null, paid: false }));
  await page.getByTestId("gift-order-ctx-order-2").click();
  await page.getByRole("button", { name: "Buy again" }).click();
  await expect(page.getByTestId("gift-purchase-pane")).toBeVisible();
  await openPayment(page);
  await page.evaluate(() => void window.__dwFixture!.hold("bitrefill_gift_card_orders", undefined, true));
  await showCard(page);
  await cardShown(page);
});

test("a gift card asked for from its payment asks for the sign-in over a purchase left open", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await page.evaluate(() => void Object.assign(window.__dwFixture!.world.ctxGiftCards!.orders[1], { status: "unpaid", txid: null, paid: false }));
  await showCard(page);
  await cardShown(page);
  await page.getByTestId("gift-order-ctx-order-2").click();
  await page.getByRole("button", { name: "Buy again" }).click();
  await expect(page.getByTestId("gift-purchase-pane")).toBeVisible();
  await openPayment(page);
  await page.evaluate(() => void (window.__dwFixture!.world.ctxGiftCards!.account = { kind: "signedOut" }));
  await showCard(page);
  await expect(page.getByTestId("gift-purchase-pane")).toHaveCount(0);
  await expect(page.getByTestId("ctx-account-panel")).toBeVisible();
});

test("a no to another seller keeps the gift card asked for from its payment", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("dw.services.agreed.ctx", "1"));
  await boughtFromCtx(page, "light", { extra: "&services=ask" });
  // Turned on in Settings, not agreed to yet.
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-settings").click();
  await bitrefillToggle(page).check({ timeout: 3000 });
  await openPayment(page);
  const late = await page.evaluateHandle(() => window.__dwFixture!.hold("ctx_gift_card_account"));
  await showCard(page);
  await page.getByTestId("gift-services").getByRole("button", { name: "Close", exact: true }).click();
  await late.evaluate((release) => release());
  await cardShown(page);
});

const askedNotice = (page: Page) => page.getByTestId("gift-asked-notice");

for (const others of [true, false])
  test(`a gift card whose seller is off says so, and opens once it is turned on (${others ? "another seller on" : "none on"})`, async ({ page }) => {
    await boughtFromCtx(page, "light");
    await page.keyboard.press("Escape");
    await page.getByTestId("sidebar-settings").click();
    if (others) await bitrefillToggle(page).check({ timeout: 3000 });
    await ctxToggle(page).uncheck({ timeout: 3000 });
    await openPayment(page);
    await showCard(page);
    await expect(askedNotice(page)).toContainText("CTX is turned off. Turn it on in Settings to see this card.");
    await expect(page.getByTestId("gift-orders-empty")).toHaveCount(0);
    await askedNotice(page).getByRole("button", { name: "Open Settings" }).click();
    await ctxToggle(page).check({ timeout: 3000 });
    await page.getByTestId("sidebar-explore").click();
    await cardShown(page);
    await expect(askedNotice(page)).toHaveCount(0);
  });

test("a gift card whose seller stays off is no longer asked for after another page", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-settings").click();
  await ctxToggle(page).uncheck({ timeout: 3000 });
  await openPayment(page);
  await showCard(page);
  await askedNotice(page).getByRole("button", { name: "Open Settings" }).click();
  await expect(ctxToggle(page)).toBeVisible();
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("sidebar-explore").click();
  // My gift cards is still open there, without the card.
  await expect(page.getByTestId("gift-unavailable")).toBeVisible();
  await expect(askedNotice(page)).toHaveCount(0);
});

test("a gift card bought with another account says so, and opens once that account is signed in", async ({ page }) => {
  await boughtFromCtx(page, "light");
  // Activity knows the card from the wallet; the signed-in account lists only the other one.
  await page.evaluate(() => void (window.__dwFixture!.world.ctxGiftCards!.orders[0].email = "other@example.invalid"));
  await showCard(page);
  await expect(askedNotice(page)).toContainText("This card isn't in your current CTX account. If you bought it with another account, sign in with that one.");
  await expect(page.getByTestId("gift-order-ctx-order-2")).toBeVisible();
  await askedNotice(page).getByRole("button", { name: "Accounts" }).click();
  const panel = page.getByTestId("ctx-account-panel");
  await panel.getByRole("button", { name: "Sign out" }).click();
  await panel.getByLabel("Email", { exact: true }).fill("other@example.invalid");
  await panel.getByRole("button", { name: "Send login code" }).click();
  await panel.getByLabel("Verification code", { exact: true }).fill("123456");
  await panel.getByRole("button", { name: "Verify" }).click();
  await cardShown(page);
  await expect(askedNotice(page)).toHaveCount(0);
});

test("a failed read of the seller's orders is not taken for a card that isn't there", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await page.evaluate(() => {
    const orders = window.__dwFixture!.world.ctxGiftCards!.orders;
    const list = orders.filter.bind(orders);
    (window as unknown as { heal: () => void }).heal = () => void Reflect.deleteProperty(orders, "filter");
    orders.filter = (() => { throw { code: "internal", message: "fixture: no answer" }; }) as unknown as typeof list;
  });
  await showCard(page);
  await expect(page.getByTestId("gift-cards").getByRole("alert")).toBeVisible();
  await expect(askedNotice(page)).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { heal: () => void }).heal());
  await openPayment(page);
  await showCard(page);
  await cardShown(page);
});

test("Activity's table names a gift card's store", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await page.evaluate(() => void (window.__dwFixture!.world.wallets[0].rows.find((r) => r.txid === window.__dwFixture!.world.ctxGiftCards!.orders[0].txid)!.label = "CTX"));
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("sidebar-activity").click();
  await page.getByRole("button", { name: "Table", exact: true }).click();
  await expect(page.locator("tr", { hasText: "Hudson Market" }).locator(".tx-table-party")).toHaveText("Hudson Market");
});

test("a gift card that can't be shown never leaves another card's code on screen", async ({ page }) => {
  await boughtFromCtx(page, "light");
  await page.keyboard.press("Escape");
  // A Bitrefill card bought as a guest, its code in view: it needs no account, so its pane outlasts a visit to Activity.
  await page.getByTestId("sidebar-settings").click();
  await bitrefillToggle(page).check({ timeout: 3000 });
  await ctxToggle(page).uncheck({ timeout: 3000 });
  await toStores(page);
  await openGift(page, "pixel arcade");
  await page.getByTestId("gift-purchase-pane").getByRole("button", { name: "$25", exact: true }).click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
  await page.getByTestId("bitrefill-guest-buy").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await send(page);
  await expect(page.getByText("FIXTURE-BITREFILL-CODE")).toBeVisible();
  await openMyCards(page);
  await page.getByTestId("gift-order-br-order-1").click();
  await expect(page.getByText("FIXTURE-BITREFILL-CODE")).toBeVisible();
  await openPayment(page);
  await showCard(page);
  await expect(askedNotice(page)).toContainText("CTX is turned off.");
  await expect(page.getByText("FIXTURE-BITREFILL-CODE")).toHaveCount(0);
  await expect(page.getByTestId("gift-order-br-order-1")).toHaveAttribute("aria-pressed", "false");
});
