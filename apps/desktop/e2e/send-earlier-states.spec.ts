import { expect, test } from "@playwright/test";
import { FROM_SHIELDED, hiddenMax, ORDERS, paidFromDash, paidFromShielded, payMallory, SHIELDED, type Shielded } from "./earlierStates";
import { MALLORY } from "./earlierPicks";
import { fixtureUrl } from "./helpers";
import { made, pickSettled } from "./sendFunds";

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

    for (const as of ["named", "lost"] as const) {
      // Picked before the username, and known to the form: Review waits.
      if (order === "before" && (shielded === "is read" || (shielded === "is being prepared" && as === "lost"))) continue;
      test(`Shielded ${shielded}, the Dash wallet picked ${order} the username: Review warns of an open payment from Shielded (${as})`, async ({ page }) => {
        await payMallory(page, shielded, order, () => paidFromShielded(page, as));
        await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
        await expect(page.getByTestId("earlier-warning-text")).toHaveText(FROM_SHIELDED[as]);
        expect(await made(page, ["draft_broadcast"])).toEqual([]);
        await page.getByTestId("earlier-go").click();
        await page.getByTestId("pay-confirm-passphrase").fill("demo");
        await page.getByTestId("pay-confirm-send").click();
        await expect(page.getByTestId("pay-result-sent")).toBeVisible();
        expect(await made(page, ["draft_broadcast"])).toHaveLength(1);
      });
    }

    test(`Shielded ${shielded}, the Dash wallet picked ${order} the username: with none open, it pays`, async ({ page }) => {
      await payMallory(page, shielded, order);
      await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
      await page.getByTestId("pay-confirm-passphrase").fill("demo");
      await page.getByTestId("pay-confirm-send").click();
      await expect(page.getByTestId("pay-result-sent")).toBeVisible();
      expect(await made(page, ["draft_broadcast"])).toHaveLength(1);
    });
  }

for (const as of ["named", "unnamed"] as const)
  test(`with balances hidden the warning names no amount (${as})`, async ({ page }) => {
    await payMallory(page, "is read", "after", () => paidFromShielded(page, as));
    await page.getByRole("button", { name: "Hide balance" }).click();
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await expect(page.getByTestId("earlier-warning-text")).toHaveText(as === "named" ? "An earlier payment from your Shielded balance to @mallory may still go through. If you pay again, they could get both." : FROM_SHIELDED.lost);
  });

for (const from of ["dash", "shielded"] as const)
  test(`with balances hidden, Max and an open payment from ${from === "dash" ? "the Dash wallet" : "Shielded"} show no amount`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("shortcut-send").waitFor();
    await hiddenMax(page, from, {
      mask: "#.##",
      form: async () => {
        await page.getByRole("button", { name: "Hide balance" }).click();
        await page.getByTestId("shortcut-send").click();
        await page.getByTestId("pay-address").fill(MALLORY);
        await expect(page.getByRole("button", { name: "Clear recipient" })).toBeVisible();
        await pickSettled(page, "core");
      },
      max: () => page.getByTestId("pay-max").click(),
      review: () => page.getByTestId("pay-continue").and(page.locator(":enabled")).click(),
    });
  });
