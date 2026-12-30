import { expect, test, type Page } from "./base";
import { armed, sendFromDash } from "../helpers";
import { fromMore, openGiftOnPhone, openPhone } from "./phone";

// The amount fields a phone fills with its own keyboard, whose only decimal key is a comma where the region writes one
// (Germany, France). Send's own keypad has a point; a hardware keyboard or a paste brings a comma there too.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

/** Types as a keyboard does, one key after the other. */
const type = async (page: Page, testId: string, text: string) => {
  await page.getByTestId(testId).fill("");
  await page.getByTestId(testId).pressSequentially(text);
};

test("Send takes a comma from a keyboard; its own keypad adds no second mark", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await page.getByTestId("shortcut-send").tap();
  await page.getByRole("combobox").first().fill(ADDRESS);
  await sendFromDash(page);
  const field = page.getByTestId("pay-amount");
  await field.focus();
  await type(page, "pay-amount", "0,2");
  await page.getByTestId("amount-key-point").tap();
  await page.getByTestId("amount-key-5").tap();
  await expect(field).toHaveValue("0,25");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.25");
});

test("Withdraw takes the comma of the phone's keyboard, and refuses what is unclear", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio", os(info.project.name));
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-withdraw").tap();
  await page.getByTestId("withdraw-other").tap();
  await type(page, "withdraw-amount", "1,000");
  await expect(page.getByTestId("withdraw-amount-problem")).not.toBeEmpty();
  await expect(page.getByTestId("withdraw-next")).toBeDisabled();
  await type(page, "withdraw-amount", "0,001");
  await expect(page.getByTestId("withdraw-amount-problem")).toBeEmpty();
  await page.getByTestId("withdraw-next").tap();
  // 0.001 less its fee.
  await expect(page.getByTestId("withdraw-quote")).toContainText("0.0009981");
});

test("a price typed with a comma: the PIN step names it as the app writes it", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio", os(info.project.name));
  await fromMore(page, "marketplace");
  await expect(page.getByTestId("marketplace-check")).toHaveText(/All \d+ names checked\./, { timeout: 20_000 });
  const name = page.getByTestId("marketplace-name-alice");
  if (!(await name.isVisible())) await page.getByTestId("marketplace-view-all").tap();
  await name.tap();
  await page.getByTestId("marketplace-list").tap();
  await type(page, "marketplace-list-price", "0,5");
  await armed(page.getByTestId("marketplace-list-confirm"));
  await page.getByTestId("marketplace-list-confirm").tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("grant-sheet-summary")).toContainText(/^List for 0\.5 tDASH/);
});

test("Activity's smallest amount takes the comma of the phone's keyboard", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await page.getByTestId("tab-activity").tap();
  await page.getByTestId("tx-filter-open").tap();
  await page.getByTestId("tx-filter-more").tap();
  await type(page, "tx-filter-min", "1,000");
  await expect(page.getByTestId("tx-filter-min")).toHaveAttribute("aria-invalid", "true");
  await type(page, "tx-filter-min", "0,5");
  await expect(page.getByTestId("tx-filter-min")).toHaveAttribute("aria-invalid", "false");
});

test("a gift card's own amount draws one ring in focus, around the currency and the number", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&network=mainnet", os(info.project.name));
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-ctx").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  const field = page.getByTestId("gift-custom-input");
  await field.tap();
  await expect(field).toBeFocused();
  await expect(field).toHaveCSS("box-shadow", "none");
  await expect(page.locator(".gift-amount-input-wrap")).not.toHaveCSS("box-shadow", "none");
});
