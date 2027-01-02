import { expect, test } from "./base";
import { openPhone } from "./phone";

// Send's balances slide in with their sheet. A finger that lands on one then could pick another that is passing: none takes a
// press until the sheet stands still, and such a press leaves the sheet open.
test("a balance takes no press while its sheet slides in, and does once it stands still", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  const from = page.getByTestId("pay-from");
  await expect(from).toHaveAttribute("data-source", "auto");
  await expect(page.getByTestId("pay-from-fold")).toBeVisible();
  const taken = await page.evaluate(async () => {
    document.querySelector<HTMLElement>('[data-testid="pay-from-fold"]')!.click();
    let list: HTMLElement | null = null;
    while (!(list = document.querySelector(".sheet .pay-from-list"))) await new Promise(requestAnimationFrame);
    const sheet = list.closest<HTMLElement>(".sheet")!;
    const slides = sheet.getAnimations({ subtree: true });
    for (const slide of slides) slide.pause();
    /** Presses each balance that is on the screen where it is drawn; how many of them took it. */
    const press = () => {
      const on = [...list.querySelectorAll<HTMLElement>(".pay-from-row")].flatMap((row) => {
        const box = row.getBoundingClientRect();
        const at = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
        return box.bottom <= innerHeight && at ? [{ row, at }] : [];
      });
      return { on: on.length, took: on.filter(({ row, at }) => row.contains(at)).length, click: () => on.forEach(({ at }) => at.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }))) };
    };
    const sliding = [60, 120, 180, 235].map((ms) => {
      for (const slide of slides) slide.currentTime = ms;
      const { on, took, click } = press();
      click();
      return { on, took };
    });
    for (const slide of slides) slide.finish();
    await new Promise(requestAnimationFrame);
    const { on, took } = press();
    return { sliding: sliding.reduce((sum, { on }) => sum + on, 0), slidingTook: sliding.reduce((sum, { took }) => sum + took, 0), still: on === took && on > 1 };
  });
  expect(taken).toMatchObject({ slidingTook: 0, still: true });
  expect(taken.sliding, "balances on the screen while they slide").toBeGreaterThan(0);
  await expect(from).toHaveAttribute("data-source", "auto");
  await page.getByTestId("pay-from-core").tap();
  await expect(from).toHaveAttribute("data-source", "core");
});
