import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// A link that asks for a token is paid in that token, or not at all: never in the chain's own coin.
const TON = "EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c";
const USDT = "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs";

async function pasteOnSend(page: Page, link: string) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(link);
}

test("a TON link for USDT is swapped to USDT, for the amount it asks", async ({ page }) => {
  await pasteOnSend(page, `ton://transfer/${TON}?jetton=${USDT}&amount=2500000`);
  await expect(page.getByTestId("pay-amount")).toHaveValue("2.5");
  await expect(page.getByTestId("pay-unit-asset")).toHaveText("USDT");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toHaveText(/ DASH → 2\.5 USDT$/);
  await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText(TON);
  await expect(page.getByTestId("dex-asset-unverified")).toHaveCount(0);
});

test("a TON link for a token swaps don't have is refused, and says why", async ({ page }) => {
  await pasteOnSend(page, `ton://transfer/${TON}?jetton=${TON}&amount=1000000`);
  await expect(page.getByTestId("pay-scan").locator(".field-error")).toHaveText("Swaps can't send the token this link asks for.");
  await expect(page.getByTestId("pay-continue-dex")).toHaveCount(0);
});

test("a token link pasted before the coin list loads, or without one, is never the chain's own coin", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_assets"));
  await page.getByTestId("pay-address").fill(`ton://transfer/${TON}?jetton=${USDT}&amount=2500000`);
  await expect(page.getByTestId("pay-unit-asset")).toHaveText("USDT");
  await expect(page.getByTestId("pay-amount")).toHaveValue("2.5");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
  await release.evaluate((go) => go());
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toHaveText(/ DASH → 2\.5 USDT$/);

  // No list at all: an amount in DASH can still go to Swap, which then has no coin to sell for.
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
  await page.evaluate(() => window.__dwFixture!.fail("dex_assets", "none"));
  await page.getByTestId("pay-address").fill(`ton://transfer/${TON}?jetton=${USDT}`);
  await expect(page.getByTestId("pay-unit-asset")).toHaveText("USDT");
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-flow")).toBeVisible();
  await expect(page.getByTestId("dex-sell-review")).toHaveCount(0);
  await expect(page.getByTestId("dex-selected-asset")).toHaveCount(0);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
});

test("a TON address on Send is swapped to TON's own coin, Gram", async ({ page }) => {
  await pasteOnSend(page, TON);
  await expect(page.getByTestId("pay-unit-asset")).toHaveText("GRAM");
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toHaveText(/^0\.5 DASH → ≈ [\d.]+ GRAM$/);
  await expect(page.getByTestId("dex-asset-unverified")).toHaveCount(0);
});
