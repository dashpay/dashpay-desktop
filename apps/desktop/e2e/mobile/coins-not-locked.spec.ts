import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";
import { sendFromDash } from "../helpers";

// Today's engine change on a phone: a coin someone else sent, not yet locked, reads "Not locked yet" in full in
// Send ▸ Options ▸ Advanced ▸ Selected coins; a payment it would have to cover says how much is still confirming,
// without padding zeros.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

test.use({ viewport: { width: 375, height: 667 } });

async function send(page: Page) {
  await openPhone(page, "funded", "light");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  // The form lays itself out again once the address is taken: tap nothing in it before then.
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
}

test("a coin not locked yet says so in full in the coin list", async ({ page }) => {
  await send(page);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  const status = page.getByTestId("coins-sheet").getByText("Not locked yet", { exact: true });
  await expect(status).toBeVisible();
  expect(await status.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
});

test("what is still confirming reads without padding zeros", async ({ page }) => {
  await send(page);
  await sendFromDash(page);
  await page.getByTestId("pay-max").tap();
  const max = Number(await page.getByTestId("pay-amount").inputValue());
  await page.getByTestId("pay-amount").tap();
  while ((await page.getByTestId("pay-amount").inputValue()) !== "") await page.getByTestId("amount-key-delete").tap();
  for (const k of (max + 0.1).toFixed(2)) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  // The row says it in one line, its figure without padding zeros; the full sentence is Review's description.
  await expect(page.locator(".field-error")).toHaveText("0.20 tDASH pending");
  await expect(page.locator("#pay-reason")).toHaveText(/^0\.20 tDASH is still confirming\./);
  await expect(page.getByTestId("pay-amount-notice")).toHaveText("Try again in a few minutes.");
});
