import { expect, test } from "./base";
import { placesSeen, PLATFORM, RECIPIENTS, watchPlaces } from "../send-order";
import { openPhone, settle } from "./phone";

// Send on a phone keeps the amount above From whoever is paid: a tap aimed before the recipient was read lands on
// what it was aimed at.

for (const [kind, scenario, text] of RECIPIENTS)
  for (const target of ["amount", "from"] as const)
    test(`${kind}: a tap where ${target === "amount" ? "the amount" : "From"} was before it was read still lands on it`, async ({ page }, info) => {
      await openPhone(page, scenario, "light", "", info.project.name.startsWith("android") ? "android" : "ios");
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").waitFor();
      await settle(page);
      const at = (await page.getByTestId(target === "amount" ? "pay-amount" : "pay-from-fold").boundingBox())!;
      await watchPlaces(page, '[data-testid="pay-from-fold"]');
      await page.getByTestId("pay-address").fill(text);
      await expect(page.getByTestId("pay-recipient-clear")).toBeVisible();
      await page.touchscreen.tap(at.x + at.width / 2, at.y + at.height / 2);
      if (target === "amount") {
        await expect(page.getByTestId("pay-amount")).toBeFocused();
        await expect(page.getByTestId("amount-keypad")).toBeVisible();
      } else {
        await expect(page.getByTestId("pay-from-fold-sheet")).toBeVisible();
      }
      await settle(page);
      const seen = await placesSeen(page);
      expect(seen.amount, "the amount's place in every frame that shows it").toHaveLength(1);
      expect(seen.from, "From's place in every frame that shows it").toHaveLength(1);
    });

test("a Platform address: Max on shows no figure of what was typed, and says what it sends under From", async ({ page }, info) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(PLATFORM);
  await page.getByTestId("platform-send-intro").waitFor();
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
  await expect(page.getByTestId("pay-amount-other")).toBeVisible();
  await watchPlaces(page, '[data-testid="pay-from-fold"]');
  await page.getByTestId("pay-max").tap();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.locator(".pay-amount-row .ph-amount-sub")).toHaveText("");
  await expect(page.getByTestId("platform-send-intro")).toHaveText("Everything on your Platform addresses. The fee comes out of the amount.");
  await page.getByTestId("pay-max").tap();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
  await expect(page.getByTestId("pay-amount-other")).toBeVisible();
  const seen = await placesSeen(page);
  expect([seen.amount.length, seen.from.length], "the places in every frame that shows them").toEqual([1, 1]);
});
