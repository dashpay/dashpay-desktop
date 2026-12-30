import { hiddenForms } from "../hiddenForms";
import { hiddenRefusals } from "../hiddenRefusals";
import { expect, test, type Page } from "./base";
import { armed, openTransfer, trackPageErrors } from "../helpers";
import { shieldAsksForFinish } from "../dashpay";
import { amountsInClear, FEE_IN_CLEAR, hold } from "../transfer";
import { openPhone } from "./phone";

// Discreet mode on a phone (DASHPAY DP1-10, D7): a balance stays hidden, and a PIN step names the amount it
// approves.
const MASK = "••••";
const summary = (page: Page) => page.getByTestId("grant-sheet-summary");

async function openHidden(page: Page, scenario: string) {
  await openPhone(page, scenario, "light", "&unlock=pin-nobio");
  await page.getByTestId("compact-discreet").tap();
  await expect(page.getByTestId("hero-amount")).toContainText(MASK);
}

test("typing over Max's hidden amount, and its fee line, give no balance away", async ({ page }) => {
  await openHidden(page, "funded");
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-max").tap();
  await expect(page.getByTestId("transfer-amount")).toHaveValue(MASK);
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  expect(await amountsInClear(page, FEE_IN_CLEAR)).toEqual([]);
  await hold(page, "parse_amount");
  await page.getByTestId("transfer-amount").press("7");
  await expect(page.getByTestId("transfer-amount")).toHaveValue("7");
  expect(await amountsInClear(page)).toEqual([]);
});

test("Finish on a hidden balance: the PIN step names the transfer's amount", async ({ page }) => {
  await openHidden(page, "funded");
  await expect(page.getByTestId("breakdown-shielded")).not.toHaveAttribute("role");
  await shieldAsksForFinish(page);
  await page.getByTestId("breakdown-shielded").tap();
  const sheet = page.getByTestId("balance-info-sheet");
  await expect(sheet.getByTestId("pending-row")).toContainText(MASK);
  await expect(sheet).not.toContainText(/\d\.\d/);
  const finish = sheet.getByTestId("pending-finish");
  await armed(finish);
  await finish.tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  await expect(summary(page)).toHaveText(/^Finish this transfer of 0\.05 tDASH$/);
});

test("Finish on a payment's second step with balances hidden: the PIN step names the payment", async ({ page }) => {
  await openHidden(page, "two-step-ready");
  await page.getByTestId("breakdown-core").tap();
  const row = page.getByTestId("balance-info-sheet").getByTestId("route-finish-row");
  await expect(row).toContainText(MASK);
  await row.getByTestId("route-finish").tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  await expect(summary(page)).toContainText(/^Send \d[\d.]* tDASH/);
});

test.describe("hidden payment forms", () => {
  let errors: string[];
  test.beforeEach(({ page }) => { errors = trackPageErrors(page); });
  test.afterEach(() => { expect(errors).toEqual([]); });
  hiddenRefusals(test, true);
  hiddenForms(test, true);
});
