import { expect, test, type Page } from "./base";
import { answer, countReviews, filled, pressedAtLook, pressedInTheGap, review, reviews, shieldedHolds, type To } from "../reviewPress";
import { openPhone } from "./phone";

// The same on a phone (e2e/review-press.spec.ts): the wallet's news comes around a tap on Review.

async function open(page: Page, project: string, to: To) {
  await openPhone(page, "dashpay-registered", "light", "", project.startsWith("android") ? "android" : "ios");
  await filled(page, to, async () => {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
  });
  // The keypad is away, so that Review is where a finger finds it.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.waitForTimeout(400);
}

async function tapInTheGap(page: Page) {
  const box = (await review(page).boundingBox())!;
  await pressedInTheGap(page, { down: async () => undefined, up: () => page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2) });
}

for (const to of ["a contact", "a username"] as const) {
  test(`a tap on Review just after the wallet has news opens one review: to ${to}`, async ({ page }, info) => {
    await open(page, info.project.name, to);
    await tapInTheGap(page);
    const opened = await countReviews(page);
    await expect(reviews(page)).toHaveCount(0);
    await answer(page);
    await expect(reviews(page)).toBeVisible();
    await page.waitForTimeout(600);
    expect(await opened()).toBe(1);
  });

  test(`news that takes long: the form says that it checks, and the tap still opens the review: to ${to}`, async ({ page }, info) => {
    await open(page, info.project.name, to);
    await tapInTheGap(page);
    await expect(page.getByTestId("pay-footer").getByText("Checking the payment…")).toBeInViewport({ ratio: 1 });
    await expect(review(page)).toBeDisabled();
    // Tapped once more: it still waits.
    const box = (await review(page).boundingBox())!;
    await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
    await answer(page);
    await expect(reviews(page)).toBeVisible();
  });
}

test("a tap that waits for the look at earlier payments goes on when the form picks the balance itself", async ({ page }, info) => {
  await open(page, info.project.name, "a contact");
  await pressedAtLook(page);
  await shieldedHolds(page, "30000000000");
  await page.waitForTimeout(250);
  await answer(page);
  await expect(page.getByTestId("pay-confirm")).toContainText("Dash wallet");
});
