import { expect, test } from "./base";
import { fromMore, openGiftOnPhone, openPhone, settle } from "./phone";

// A gift card checkout (and Swap ▸ Sell) pays through Send's Confirm sheet, not a grant: on a PIN
// wallet its pad is the review's own, drawn under what it pays (the merchant, the address, the fee
// and the Total), each in view above the pad, as on main.
test("a gift card checkout on a PIN phone: its pad is drawn under the merchant, the address and the Total it pays", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium", "one phone");
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&network=mainnet&unlock=pin-nobio&safeTop=24&safeBottom=16");
  await fromMore(page, "settings-advanced");
  await page.getByRole("switch", { name: "CTX", exact: true }).check({ timeout: 3000 });
  await page.getByRole("button", { name: "Back" }).tap();
  await fromMore(page, "explore-spend");
  await page.evaluate(() => (window.__dwFixture!.world.ctxPaymentRequest = "acknowledged"));
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  await page.getByRole("button", { name: "$25" }).tap();
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).tap();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).tap();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByTestId("ctx-request-checkout").getByRole("button", { name: "Continue to Pay" }).tap();
  await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 20_000 });
  await settle(page);
  await expect(page.getByTestId("pay-confirm-request-merchant")).toHaveText(/CTX/);
  await expect(page.getByTestId("pay-confirm-address")).toContainText(/^Send to\s*X/);
  await expect(page.getByTestId("pay-confirm-total")).toContainText(/Total\s*0\.\d+ DASH/);
  const keysTop = (await page.getByTestId("pay-confirm-pin-keys").boundingBox())!.y;
  for (const id of ["pay-confirm-request-merchant", "pay-confirm-address", "pay-confirm-total"]) {
    const box = (await page.getByTestId(id).boundingBox())!;
    expect(box.y, `${id} in view`).toBeGreaterThanOrEqual(0);
    expect(box.y + box.height, `${id} above the pad`).toBeLessThanOrEqual(keysTop);
  }
  const missed = await page.getByTestId("pay-confirm-pin-keys").evaluate((keys) =>
    [...keys.querySelectorAll<HTMLElement>("button")].filter((k) => {
      const b = k.getBoundingClientRect();
      const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
      return !hit || !(hit === k || k.contains(hit));
    }).length,
  );
  expect(missed).toBe(0);
});
