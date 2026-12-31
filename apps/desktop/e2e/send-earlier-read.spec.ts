import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { sendAgain } from "./earlierPayment";
import { fixtureUrl } from "./helpers";

// Review opens a payment to a Shielded address once the earlier payments to them are read (EarlierPayment.tsx).

const review = (page: Page) => page.getByTestId("pay-continue");

async function open(page: Page) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
}
const addressOf = (page: Page) => page.evaluate((id) => window.__dwFixture!.world.dashpay.tips![id].shielded!, IDENTITY.mallory);

for (const [to, byName] of [["a username", true], ["a Shielded address", false]] as const)
  for (const from of ["shielded", "core"] as const) {
    test(`while the earlier payments to ${to} are read, the form says so and Review waits (${from})`, async ({ page }) => {
      await open(page);
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
      await sendAgain(page, from, byName ? null : await addressOf(page));
      await expect(page.getByTestId("earlier-payment")).toHaveText("Checking your earlier payment…");
      await expect(review(page)).toBeDisabled();
      await release.evaluate((go) => go());
      await expect(review(page)).toBeEnabled();
    });

    test(`where the earlier payments to ${to} can't be read, the form says so and tries again (${from})`, async ({ page }) => {
      await open(page);
      await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "feature"));
      await sendAgain(page, from, byName ? null : await addressOf(page));
      await expect(page.getByTestId("earlier-text")).toHaveText("Couldn't check the earlier payment just now. Try again.");
      await expect(review(page)).toBeDisabled();
      await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", null));
      await page.getByTestId("earlier-again").click();
      await expect(review(page)).toBeEnabled();
      await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    });
  }
