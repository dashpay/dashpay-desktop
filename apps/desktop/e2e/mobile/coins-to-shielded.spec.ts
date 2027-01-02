import { expect, test, type Page } from "./base";
import { horizontalOverflow, openPhone, settle } from "./phone";

// Send on a phone with coins chosen in Advanced, then a Shielded address: the Dash wallet pays it from
// the chosen coins. The choice shows as two rows under the amount, Review opens, and the review names
// the coins.

const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

async function key(page: Page, keys: string) {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

test("chosen coins pay a Shielded address: the choice stays in sight and the review names it", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "shielded-empty", "light", "", os);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  await page.getByTestId(/^coin-[0-9a-f]{8}-\d+$/).filter({ hasText: "2.5" }).locator("input[type=checkbox]").check();
  await page.getByTestId("coins-done").tap();
  const options = page.getByTestId("pay-options-fold-sheet");
  for (let i = 0; i < 3 && (await options.count()) > 0; i++) {
    await page.goBack();
    await page.waitForTimeout(300);
  }
  await expect(options).toHaveCount(0);
  await page.getByTestId("pay-address").fill(SHIELDED);
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  await key(page, "0.1");
  await settle(page);

  const chooser = page.getByTestId("pay-route-coins");
  await expect(chooser.getByTestId("coin-choice-row")).toContainText("Selected coins");
  await expect(chooser.getByTestId("coin-choose")).toContainText(/1 coin · /);
  await expect(page.getByText("Clear your coin selection")).toHaveCount(0);
  expect(await horizontalOverflow(page)).toEqual([]);
  // The rows are whole and above Review.
  const rows = (await chooser.boundingBox())!;
  const review = (await page.getByTestId("pay-continue").boundingBox())!;
  expect(rows.y + rows.height).toBeLessThanOrEqual(review.y);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();

  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-route-confirm-from")).toHaveText("Dash wallet");
  await expect(page.getByTestId("pay-route-confirm-coins")).toHaveText("Only your selected coin");
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("the Dash wallet pays a Shielded address: Max fills in all it can send", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "shielded-empty", "light", "", os);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(SHIELDED);
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
  await page.getByTestId("pay-max").tap();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^\d+\.\d+$/);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  expect(await horizontalOverflow(page)).toEqual([]);
});
