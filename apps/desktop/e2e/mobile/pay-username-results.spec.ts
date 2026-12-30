import { expect, test } from "./base";
import { openPhone } from "./phone";

test("double tapping Show more reveals usernames without picking a recipient", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  const field = page.getByTestId("pay-address");
  await field.fill("ma");
  const more = page.getByTestId("contacts-network-more");
  await expect(more).toBeVisible();
  await more.scrollIntoViewIfNeeded();
  const box = await more.boundingBox();
  expect(box).not.toBeNull();
  const x = box!.x + box!.width / 2;
  const y = box!.y + box!.height / 2;
  await page.touchscreen.tap(x, y);
  await page.touchscreen.tap(x, y);
  await expect(page.getByTestId("network-row")).toHaveCount(5);
  await expect(page.getByTestId("pay-recipient-chip")).toHaveCount(0);
  await expect(field).toHaveValue("ma");
});
