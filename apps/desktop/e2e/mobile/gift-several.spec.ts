import { mkdirSync } from "node:fs";
import { join } from "node:path";
import type { GiftCardProduct } from "../../src/api/generated/types";
import { expect, test, type Page } from "./base";
import { stubMapTiles, THEMES, type Theme } from "../helpers";
import { fromMore, giftSignInOnPhone, horizontalOverflow, openGiftOnPhone, openPhone, settle } from "./phone";

// Several PiggyCards cards of one value in one order on a phone (gift-several.spec.ts is the
// window's). DW_SEVERAL_SHOTS=<dir> writes <dir>/<theme>/phone-<width>-NN-name.png.

const OUT = process.env.DW_SEVERAL_SHOTS;

async function shot(page: Page, theme: Theme, name: string) {
  await settle(page);
  expect.soft(await horizontalOverflow(page), name).toEqual([]);
  if (!OUT) return;
  const dir = join(OUT, theme);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `phone-${page.viewportSize()!.width}-${name}.png`) });
}

test.slow();

/** Hudson Market's card open to buy, signed in to PiggyCards; `products`: what it sells there; `ctx`: CTX sells it too. */
async function openCard(page: Page, theme: Theme, products?: GiftCardProduct[], ctx = false) {
  await stubMapTiles(page);
  await openPhone(page, "funded", theme, "&network=mainnet");
  if (products) await page.evaluate((p) => void (window.__dwFixture!.world.giftCardProducts = p), products);
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await giftSignInOnPhone(page);
  if (ctx) {
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-gift-cards-ctx").check();
    await page.getByTestId("compact-back").tap();
    await fromMore(page, "explore-spend");
  }
  await openGiftOnPhone(page, "hudson market");
}

for (const theme of THEMES) {
  test(`a phone buys two $25 cards at once, and says while one is missing (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = 1));
    await page.getByTestId("gift-amount-2500").tap();
    const more = page.getByTestId("gift-quantity-more");
    await more.scrollIntoViewIfNeeded();
    await more.tap();
    await expect(page.getByTestId("gift-quantity-value")).toHaveText("2");
    const box = (await more.boundingBox())!;
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
    await expect(page.getByTestId("gift-summary")).toContainText("2 × $25.00");
    await expect(page.getByTestId("gift-summary")).toContainText("$48.26");
    await shot(page, theme, "01-two-cards");

    await page.getByTestId("gift-quote-submit").tap();
    await expect(page.getByTestId("gift-order-amount")).toHaveText("2 × $25.00");
    await shot(page, theme, "02-order");
    await page.getByRole("button", { name: "Continue to Pay" }).tap();
    await page.getByTestId("pay-confirm").waitFor();
    await shot(page, theme, "03-review");
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    if (await passphrase.isVisible()) await passphrase.fill("demo");
    await page.getByTestId("pay-confirm-send").tap();

    await expect(page.getByTestId("gift-card-0")).toContainText("Card 1 of 2");
    await page.getByTestId("gift-cards-to-come").scrollIntoViewIfNeeded();
    await expect(page.getByTestId("gift-cards-to-come")).toContainText("Cards here: 1 of 2");
    await shot(page, theme, "04-one-missing");
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = undefined));
    await expect(page.getByTestId("gift-card-1")).toContainText("Card 2 of 2", { timeout: 30_000 });
    await page.getByTestId("gift-card-1").scrollIntoViewIfNeeded();
    await shot(page, theme, "05-cards");
  });

  test(`a phone offers $150 as three $50 cards, and says when fewer are left or the order is cut short (${theme})`, async ({ page }) => {
    const card = { name: "Hudson Market", min: null, max: null, maxQuantity: 5, instantDelivery: true };
    const sells = (maxQuantity: number) => [
      { ...card, id: 31, values: [5000], discountBps: 1050, maxQuantity },
      { ...card, id: 32, values: [15_000], discountBps: 60 },
    ];
    await openCard(page, theme, sells(5));
    await page.getByTestId("gift-amount-15000").tap();
    const several = page.getByTestId("gift-buy-several");
    await several.scrollIntoViewIfNeeded();
    await expect(several).toHaveText("Buy 3 × $50.00 for about $134.25");
    await shot(page, theme, "06-as-three");
    await several.tap();
    await expect(page.getByTestId("gift-quantity-value")).toHaveText("3");

    await page.evaluate((p) => void (window.__dwFixture!.world.giftCardProducts = p), sells(2));
    await page.getByTestId("gift-quote-submit").tap();
    const alert = page.getByTestId("gift-purchase-pane").getByRole("alert");
    await expect(alert).toHaveText("PiggyCards doesn't have that many of this card. Choose fewer.");
    await alert.scrollIntoViewIfNeeded();
    await shot(page, theme, "07-fewer-left");

    await page.evaluate((p) => Object.assign(window.__dwFixture!.world, { giftCardProducts: p, giftCardsSent: 1, giftCardCancelled: true }), sells(2));
    await expect(page.getByTestId("gift-quantity-value")).toHaveText("2");
    await page.getByTestId("gift-quote-submit").tap();
    await page.getByRole("button", { name: "Continue to Pay" }).tap();
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    await page.getByTestId("pay-confirm").waitFor();
    if (await passphrase.isVisible()) await passphrase.fill("demo");
    await page.getByTestId("pay-confirm-send").tap();
    const cutShort = page.getByTestId("gift-cards-cut-short");
    await expect(cutShort).toContainText("Cards here: 1 of 2.");
    await cutShort.scrollIntoViewIfNeeded();
    await shot(page, theme, "08-cancelled-with-one");
  });

  test(`with several cards chosen, each seller's price is said to be one card's (${theme})`, async ({ page }) => {
    const card = { name: "Hudson Market", min: null, max: null, maxQuantity: 5, instantDelivery: true };
    await openCard(page, theme, [{ ...card, id: 31, values: [5000], discountBps: 1050 }], true);
    await page.getByTestId("gift-amount-5000").tap();
    const piggy = page.getByTestId("gift-offer-piggy");
    await page.getByTestId("gift-provider-picker").tap();
    await expect(piggy).toContainText("You pay about $44.75");
    await piggy.tap();
    await page.getByTestId("gift-quantity-more").tap();
    await expect(page.getByTestId("gift-summary")).toContainText("$89.50");
    await page.getByTestId("gift-provider-picker").tap();
    await shot(page, theme, "09-price-of-one");
    await expect(piggy).toContainText("About $44.75 per card");
    await expect(page.getByTestId("gift-offer-ctx")).toContainText("About $47.50 per card");
  });
}

for (const theme of THEMES) {
  test(`an order of two cards shows its store, total and number of cards in Activity on a phone, and opens both (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await page.getByTestId("gift-amount-2500").tap();
    await page.getByTestId("gift-quantity-more").scrollIntoViewIfNeeded();
    await page.getByTestId("gift-quantity-more").tap();
    await page.getByTestId("gift-quote-submit").tap();
    await page.getByRole("button", { name: "Continue to Pay" }).tap();
    await page.getByTestId("pay-confirm").waitFor();
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    if (await passphrase.isVisible()) await passphrase.fill("demo");
    await page.getByTestId("pay-confirm-send").tap();
    await expect(page.getByTestId("gift-card-1")).toContainText("Card 2 of 2");
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" }));
    await page.locator("button.tx-row", { hasText: "Hudson Market" }).tap();
    await expect(page.getByTestId("tx-detail-gift-card")).toContainText("$50.00 (2 × $25.00) · PiggyCards");
    await shot(page, theme, "09-activity");
    await page.getByTestId("tx-detail-view-gift-card").tap();
    for (let i = 0; i < 2; i += 1) await expect(page.getByTestId(`gift-card-${i}`)).toContainText(`Card ${i + 1} of 2`);
  });
}
