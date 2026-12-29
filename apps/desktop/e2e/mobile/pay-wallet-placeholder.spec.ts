import { expect, test } from "./base";
import { openPhone } from "./phone";

test.use({ viewport: { width: 360, height: 740 } });

test("with another wallet open, the empty Send to field's placeholder fits a 360-wide phone without an ellipsis", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await page.getByTestId("tab-money").click();
  await page.getByTestId("money-send").click();
  const field = page.getByTestId("pay-address");
  await expect(field).toHaveAttribute("placeholder", "Name or any address");
  const fit = await field.evaluate((el: HTMLInputElement) => {
    const s = getComputedStyle(el, "::placeholder");
    const box = getComputedStyle(el);
    const ctx = document.createElement("canvas").getContext("2d")!;
    ctx.font = `${s.fontStyle} ${s.fontWeight} ${s.fontSize} ${s.fontFamily}`;
    return { text: ctx.measureText(el.placeholder).width, room: el.clientWidth - parseFloat(box.paddingLeft) - parseFloat(box.paddingRight) };
  });
  expect(fit.room).toBeGreaterThan(0);
  expect(fit.text).toBeLessThanOrEqual(fit.room);
});
