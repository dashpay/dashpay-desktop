import { expect, test, type Page } from "./base";
import { seedEarlier } from "../earlierPayment";
import { openPhone, settle } from "./phone";
import { authorize } from "../helpers";

// On a short phone with large text, what says that the earlier payment arrived is in view as it is drawn: the first touch
// after it counts it as read.

async function sendTo(page: Page, address: string) {
  await page.getByTestId("pay-address").fill(address);
  await expect(page.getByTestId("pay-address-form")).toContainText("This is a Shielded address.");
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "0", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
}

async function chooseCoins(page: Page) {
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  const coins = page.getByTestId(/^coin-[0-9a-f]{8}-\d+$/).locator("input[type=checkbox]");
  for (const n of [0, 1]) await coins.nth(n).check();
  await page.getByTestId("coins-done").tap();
  const options = page.getByTestId("pay-options-fold-sheet");
  for (let i = 0; i < 3 && (await options.count()) > 0; i++) {
    await page.goBack();
    await page.waitForTimeout(300);
  }
}

/** How much of the text the user sees, in percent of its height. */
const seen = (page: Page, id: string) =>
  page.evaluate((id) => {
    const el = document.querySelector(`[data-testid="${id}"]`)!;
    const b = el.getBoundingClientRect();
    let top = Math.max(0, b.top), bottom = Math.min(innerHeight, b.bottom);
    for (let p = el.parentElement; p; p = p.parentElement) {
      if (/(auto|scroll|hidden|clip)/.test(getComputedStyle(p).overflowY)) {
        const c = p.getBoundingClientRect();
        top = Math.max(top, c.top);
        bottom = Math.min(bottom, c.bottom);
      }
    }
    return Math.round((100 * Math.max(0, bottom - top)) / b.height);
  }, id);

for (const lang of ["en", "de", "ru"])
  test(`the refusal is in view as it is drawn, with coins chosen on a 320 × 568 phone at text size 1.5 · ${lang}`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 568 });
    await openPhone(page, "dashpay-registered", "light", "&textScale=1.5");
    const address = await seedEarlier(page, { used: true, said: { arrived: false, at: 1 }, look: "arrived" });
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await chooseCoins(page);
    await sendTo(page, address);
    await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await page.getByTestId("pay-continue").tap();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toBeAttached();
    await settle(page);
    expect(await seen(page, "pay-route-refused")).toBe(100);
    await expect(page.getByTestId("pay-route-review-again")).toBeEnabled();
  });

/** Send refused as the earlier payment arrived, on a small phone with large text: its text, and its sheet's body. */
async function refusedSmall(page: Page) {
  await page.setViewportSize({ width: 320, height: 568 });
  await openPhone(page, "dashpay-registered", "light", "&textScale=1.5");
  const address = await seedEarlier(page, { used: true, said: { arrived: false, at: 1 }, look: "arrived" });
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await chooseCoins(page);
  await sendTo(page, address);
  await page.getByTestId("pay-continue").tap();
  await authorize(page, page.getByTestId("pay-route-go"));
  const text = page.getByTestId("pay-route-refused");
  await expect(text).toBeAttached();
  await settle(page);
  return text;
}
const untold = (page: Page) => page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.untold ?? []).length);
/** Scrolls the sheet so that the text's `edge` stands `inside` px within the same edge of what the sheet shows. */
const bring = (page: Page, edge: "top" | "bottom", inside: number) =>
  page.evaluate(
    ([edge, inside]) => {
      const text = document.querySelector('[data-testid="pay-route-refused"]')!;
      const body = text.closest<HTMLElement>(".sheet-body")!;
      const by = text.getBoundingClientRect()[edge] - body.getBoundingClientRect()[edge];
      body.scrollTop += edge === "top" ? by - inside : by + inside;
    },
    [edge, inside] as const,
  );

test("a text whose last line is below the edge counts as read once that was in view too", async ({ page }) => {
  const text = await refusedSmall(page);
  // Its last line out of sight: the touch that would scroll there is not one that read it.
  await text.evaluate((e) => (e.style.marginTop = "160px"));
  await bring(page, "bottom", -24);
  await page.touchscreen.tap(160, 300);
  await page.waitForTimeout(200);
  expect(await untold(page)).toBe(1);
  await bring(page, "bottom", 8);
  await page.touchscreen.tap(160, 300);
  await expect.poll(() => untold(page)).toBe(0);
});

test("a text taller than its sheet counts as read once both of its ends were in view", async ({ page }) => {
  const text = await refusedSmall(page);
  await text.evaluate((e) => (e.style.fontSize = "96px", e.style.lineHeight = "110px"));
  await bring(page, "bottom", 8);
  await page.touchscreen.tap(160, 300);
  await page.waitForTimeout(200);
  expect(await untold(page)).toBe(1);
  await bring(page, "top", 24);
  await page.touchscreen.tap(160, 300);
  await expect.poll(() => untold(page)).toBe(0);
});
