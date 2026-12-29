import { expect, test, type Page } from "./base";
import { openActivity, openPhone, settle } from "./phone";
import { expectRowsCentred, rowCentres, TX_ROW } from "./rowGeometry";
import { failOnResizeLoops } from "../resizeLoops";

failOnResizeLoops();

// Every history row on a phone, on Home and in Activity, is three units centred on the row: the
// icon or avatar, the title with its time, and the amount with its value. One line beside two sits
// at their middle (no price: the amount alone), and a title that wraps at a larger text size grows
// the row around that centre. A transaction's facts centre each label on its value.

/** A contact's avatar in a history row: its width and its distance to the title. */
function avatars(page: Page) {
  return page.locator(".tx-row-lead > .contact-avatar").evaluateAll((list) =>
    list
      .filter((a) => a.getBoundingClientRect().height > 0)
      .map((a) => ({ width: a.getBoundingClientRect().width, gap: a.closest(".tx-row")!.querySelector(".tx-row-text")!.getBoundingClientRect().left - a.getBoundingClientRect().right })),
  );
}

async function expectCentred(page: Page) {
  const rows = await rowCentres(page.locator("body"), ".tx-row", TX_ROW);
  expect(rows.length).toBeGreaterThan(1);
  expectRowsCentred(rows);
  for (const a of await avatars(page)) {
    expect(a.width).toBeLessThanOrEqual(30);
    expect(a.gap).toBeGreaterThanOrEqual(12);
  }
}

for (const textScale of ["1", "1.3"])
  for (const [scenario, what] of [
    ["fiat-testnet", "with prices"],
    ["funded", "without prices"],
    ["fiat-testnet-dashpay", "with contacts"],
    ["fiat-testnet-home-rows", "with Platform receipts"],
  ] as const) {
    test(`Home, ${what}, text size ${textScale}: every history row's units sit on its centre`, async ({ page }) => {
      await openPhone(page, scenario, "light", `&textScale=${textScale}`);
      await page.locator(".page-overview .tx-row").first().waitFor();
      await settle(page);
      await expectCentred(page);
    });

    test(`Activity, ${what}, text size ${textScale}: every row's units sit on its centre`, async ({ page }) => {
      await openPhone(page, scenario, "light", `&textScale=${textScale}`);
      await openActivity(page);
      await settle(page);
      await expectCentred(page);
    });
  }

test("a transaction's facts centre each label on its value", async ({ page }) => {
  await openPhone(page, "fiat-testnet");
  await page.locator(".page-overview .tx-row").first().tap();
  const sheet = page.getByTestId("tx-detail");
  await sheet.waitFor();
  await settle(page);
  const facts = await rowCentres(sheet, ".detail-row:not([data-testid=\"tx-detail-contact\"])", { lead: ".detail-label", trailing: ".detail-value" });
  expectRowsCentred(facts);
});
