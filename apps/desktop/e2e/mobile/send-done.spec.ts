import { expect, test, type Page } from "./base";
import { authorize, sendFromDash } from "../helpers";
import { confirmSend, leaveAndReturn, openPhone, tab } from "./phone";

// Done after a payment sent on a phone returns to where Send was opened from, with the payment in its
// history: Home from Home's action card, the page under the money button's sheet, a contact's page. Never
// the emptied form.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

async function payAddress(page: Page) {
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await amount(page);
}

async function amount(page: Page) {
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await confirmSend(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await page.getByTestId("pay-result-close").tap();
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
}

test("from Home's action card, Done returns to Home with the payment in its history", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-send").tap();
  await payAddress(page);
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.locator("main")).toContainText("\u22120.10");
});

test("from the money button over Activity, Done returns to Activity", async ({ page }) => {
  await openPhone(page, "funded");
  await tab(page, "activity");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await payAddress(page);
  await expect(page.getByTestId("tab-activity")).toHaveAttribute("aria-current", "page");
  await expect(page.locator("main")).toContainText("\u22120.10");
});

test("from a contact's page, Done returns to that contact", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
  await page.getByTestId("contact-pay").tap();
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await amount(page);
  await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
});

test("paid from the Platform balance on a contact's page, Done returns to that contact", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.getByTestId("contact-pay").tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-platform").tap();
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  await page.getByTestId("pay-balance-done").tap();
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
  await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
});

test("paid to a shielded address from Shielded, Done returns to Home", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(SHIELDED);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-from-fold")).toContainText("Shielded");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.2") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
  await page.getByTestId("shielded-done").tap();
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
  await expect(page.getByTestId("hero")).toBeVisible();
});

async function shieldedSent(page: Page) {
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(SHIELDED);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-from-fold")).toContainText("Shielded");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.2") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
}

test("paid from Shielded, system back from Sent leaves Send too", async ({ page }) => {
  await shieldedSent(page);
  await page.goBack();
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
  await expect(page.getByTestId("hero")).toBeVisible();
});

test("a lock while Sent shows is no way out the user took: after the unlock Send is where it was", async ({ page }) => {
  await shieldedSent(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  // Back from the background the lock screen asks Face ID by itself; the fixture's prompt answers yes.
  await leaveAndReturn(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.getByTestId("page-pay")).toHaveCount(1);
  await expect(page.getByTestId("hero")).toHaveCount(0);
});

test("closed by system back after a payment sent, the balance sheet returns to the contact too", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.getByTestId("contact-pay").tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-platform").tap();
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  await page.goBack();
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
  await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
});
