import { expect, test } from "./base";
import { giveAways, openHome, places, SCENARIOS } from "../hiddenHistory";

for (const scenario of SCENARIOS)
  test(`hidden balances: a phone's Home lists the same payments, without an amount or a name (${scenario})`, async ({ page }) => {
    await openHome(page, scenario);
    const shown = await places(page);
    expect(await giveAways(page)).not.toEqual([]);
    await page.getByTestId("compact-discreet").tap();
    await expect(page.getByTestId("hero-amount")).toContainText("••••");
    expect(await giveAways(page)).toEqual([]);
    // A row that wrapped to one more line for a name may give that line back; none grows.
    const hidden = await places(page);
    expect(hidden.map((r) => r.txid)).toEqual(shown.map((r) => r.txid));
    hidden.forEach((r, i) => expect(r.height, r.txid).toBeLessThanOrEqual(shown[i].height));
  });

test("hidden balances: a row on a phone opens its own details, amounts hidden", async ({ page }) => {
  await openHome(page, "dashpay-history-contacts");
  await page.getByTestId("compact-discreet").tap();
  await page.locator(".page-overview button.tx-row").first().tap();
  await expect(page.getByTestId("tx-detail-contact")).toContainText("Marta");
  await expect(page.getByTestId("tx-detail-amount")).toContainText("••••");
});
