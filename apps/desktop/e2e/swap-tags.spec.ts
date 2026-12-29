import { expect, test, type Page } from "@playwright/test";
import { chooseCoin, fixtureUrl } from "./helpers";

// A swap pays an address alone: a link with a tag or memo is refused, and the chains whose exchanges
// need one say so wherever the destination is given.
const XRP = "rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH";
const TAGGED = `ripple:${XRP}?amount=10&dt=104398712`;
const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const NO_MEMO = "Swaps can't send a tag or memo. Use an address that needs none.";

async function openPay(page: Page) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
}

test("Send refuses a pasted link with a tag, and says why", async ({ page }) => {
  await openPay(page);
  await page.getByTestId("pay-address").fill(TAGGED);
  await expect(page.getByTestId("pay-scan").locator(".field-error")).toHaveText(NO_MEMO);
  await expect(page.getByTestId("pay-address")).toHaveValue(TAGGED);
  await expect(page.getByTestId("pay-continue-dex")).toHaveCount(0);
});

test("a refused code says why over the line of the XRP address already in the field", async ({ page }) => {
  await openPay(page);
  await page.getByTestId("pay-address").fill(XRP);
  await expect(page.getByTestId("pay-memo-note")).toBeVisible();
  await page.getByTestId("pay-recipient").evaluate((el) => {
    const data = new DataTransfer();
    data.items.add(new File(["not an image"], "code.png", { type: "image/png" }));
    el.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: data }));
  });
  await expect(page.getByTestId("pay-scan-error")).toBeVisible();
  await expect(page.getByTestId("pay-memo-note")).toHaveCount(0);
});

test("a bare XRP address says so on Send and on the swap's review; a Bitcoin one does not", async ({ page }) => {
  await openPay(page);
  const amount = page.getByTestId("pay-amount");
  await page.getByTestId("pay-address").fill(XRP);
  await expect(page.getByTestId("pay-memo-note")).toHaveText(NO_MEMO);
  await amount.fill("0.5");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText(XRP);
  await expect(page.getByTestId("dex-no-memo")).toHaveText(NO_MEMO);

  await openPay(page);
  await page.getByTestId("pay-address").fill(BTC);
  await amount.fill("0.5");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await expect(page.getByTestId("pay-memo-note")).toHaveCount(0);
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText(BTC);
  await expect(page.getByTestId("dex-no-memo")).toHaveCount(0);
});

test("Swap's destination step says so, and refuses a link with a tag", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await chooseCoin(page, "dex-asset-XRP.XRP");
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await page.getByTestId("dex-sell-next-dest").click();
  await expect(page.getByTestId("dex-no-memo")).toHaveText(NO_MEMO);
  await expect(page.getByTestId("dex-sell-address")).toHaveAccessibleDescription(new RegExp(NO_MEMO));
  const next = page.getByTestId("dex-sell-next-review");
  await page.getByTestId("dex-sell-address").fill(TAGGED);
  await expect(page.locator(".field-error")).toHaveText(NO_MEMO);
  await expect(next).toBeDisabled();
  await page.getByTestId("dex-sell-address").fill(XRP);
  await expect(next).toBeEnabled();
  await next.click();
  await expect(page.getByTestId("dex-sell-review").getByTestId("dex-no-memo")).toHaveText(NO_MEMO);
});
