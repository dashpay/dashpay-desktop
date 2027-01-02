import { expect, test } from "./base";
import { confirmSend, openPhone } from "./phone";
import { sendFromDash } from "../helpers";

// The signed plan says more than the review showed (here: its coins became fully mixed meanwhile): nothing is
// sent, the result says the payment changed in few words, and Review again opens the review with the new
// estimate, which says so and sends.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

for (const theme of ["light", "dark"] as const)
  test(`a payment that changed before it was signed goes back to its review (${theme})`, async ({ page }, info) => {
    await openPhone(page, "funded", theme);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("compact-title").tap();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap();
    await page.getByTestId("amount-key-1").tap();
    await page.getByTestId("pay-continue").tap();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-fully-mixed")).toHaveCount(0);
    await page.evaluate(() => {
      const w = window.__dwFixture!.world.wallets[0];
      w.coins = w.coins.map((c) => ({ ...c, coinjoinDenominated: true, coinjoinRounds: 16 }));
    });
    await confirmSend(page);
    await expect(page.getByTestId("pay-result-failed")).toBeVisible();
    await expect(page.getByTestId("pay-result-text")).toHaveText("The payment changed.");
    await expect(page.getByTestId("pay-result-back")).toHaveCount(0);
    if (process.env.DW_WRITE_SCREENSHOTS) await page.screenshot({ path: `test-results/pay-changed-${info.project.name}-${theme}.png` });
    await page.getByTestId("pay-result-review").tap();
    await expect(page.getByTestId("pay-confirm-fully-mixed")).toBeVisible();
    await confirmSend(page);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  });
