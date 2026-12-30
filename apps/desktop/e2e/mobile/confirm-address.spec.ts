import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";
import { sendFromDash } from "../helpers";

// A phone's payment review keeps the recipient's address to one line (AddressLine): the line first
// shrinks to fit, so at the default text size a standard 34-character address is drawn whole on every
// phone width. The window shows it whole and wrapped (confirm-address.spec.ts).

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

/** Characters of the address the line does not draw (0: whole). */
export const hiddenChars = (page: Page) =>
  page.getByTestId("pay-confirm-address").evaluate((row) => {
    const head = row.querySelector<HTMLElement>(".address-line-head");
    if (!head) return -1;
    const per = head.scrollWidth / head.textContent!.length;
    return Math.max(0, Math.ceil((head.scrollWidth - head.clientWidth - 0.5) / per));
  });

export async function phoneReview(page: Page) {
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-address").waitFor();
  await page.evaluate(() => document.fonts.ready);
}

for (const [name, width, height] of [["390", 390, 844], ["SE", 375, 667], ["360", 360, 740]] as const)
  test(`the review draws a 34-character address whole at ${name} wide, default text size`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit" && info.project.name !== "android-chromium");
    await page.setViewportSize({ width, height });
    await openPhone(page, "funded", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
    await phoneReview(page);
    await expect(page.getByTestId("pay-confirm-address").locator(".address-line")).toHaveCount(1);
    expect(await hiddenChars(page)).toBe(0);
  });
