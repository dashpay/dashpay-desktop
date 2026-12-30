import { mkdirSync } from "node:fs";
import { join } from "node:path";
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

for (const theme of THEMES) {
  test(`a phone buys two $25 cards at once, and says while one is missing (${theme})`, async ({ page }) => {
    await stubMapTiles(page);
    await openPhone(page, "funded", theme, "&network=mainnet");
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardsSent = 1));
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-gift-cards-piggycards").check();
    await page.getByTestId("compact-back").tap();
    await fromMore(page, "explore-spend");
    await giftSignInOnPhone(page);
    await openGiftOnPhone(page, "hudson market");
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
}
