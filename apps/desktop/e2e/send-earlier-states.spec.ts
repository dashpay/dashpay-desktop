import { expect, test } from "@playwright/test";
import { ORDERS, paidFromDash, payMallory, SHIELDED, type Shielded } from "./earlierStates";
import { made } from "./sendFunds";

// Whether the Dash wallet is picked before or after the username makes no difference to what is asked first, whatever
// this wallet's Shielded balance says.

for (const shielded of Object.keys(SHIELDED) as Shielded[])
  for (const order of ORDERS) {
    test(`Shielded ${shielded}, the Dash wallet picked ${order} the username: an open payment is asked about`, async ({ page }) => {
      await payMallory(page, shielded, order, () => paidFromDash(page));
      const says = page.getByTestId("earlier-payment");
      // Without its records only another look can tell.
      await expect(says).toContainText(shielded === "can't be opened" ? "Couldn't check the earlier payment just now." : "Did @mallory get your earlier payment");
      await page.waitForTimeout(1_000);
      await expect(says).toBeVisible();
      await expect(page.getByTestId("pay-continue")).toBeDisabled();
    });

    test(`Shielded ${shielded}, the Dash wallet picked ${order} the username: with none open, it pays`, async ({ page }) => {
      await payMallory(page, shielded, order);
      await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
      await page.getByTestId("pay-confirm-passphrase").fill("demo");
      await page.getByTestId("pay-confirm-send").click();
      await expect(page.getByTestId("pay-result-sent")).toBeVisible();
      expect(await made(page, ["draft_broadcast"])).toHaveLength(1);
    });
  }
