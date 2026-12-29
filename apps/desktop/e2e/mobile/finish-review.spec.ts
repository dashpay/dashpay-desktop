import { expect, test, type Page } from "./base";
import { sendAgain } from "../earlierPayment";
import { openReview, seedFinish } from "../finishReview";
import { openPhone, settle } from "./phone";
import { authorize } from "../helpers";

// On a phone, the review before a payment is finished whose recipient was paid again since, and Send's warning with its
// three buttons: whole and in reach at a large text size, in the longest languages too.

/** Each is drawn whole inside the screen, tall enough to press, and none lies over another. */
async function inReach(page: Page, ids: readonly string[]) {
  const { width, height } = page.viewportSize()!;
  let last = 0;
  for (const id of ids) {
    const el = page.getByTestId(id);
    await el.scrollIntoViewIfNeeded();
    const b = (await el.boundingBox())!;
    expect(b.x >= 0 && b.x + b.width <= width && b.y >= 0 && b.y + b.height <= height && b.height >= 40, `${id} ${JSON.stringify(b)}`).toBe(true);
    expect(b.y, `${id} below the one before`).toBeGreaterThanOrEqual(last);
    last = b.y + b.height - 1;
  }
}

test("the review is whole at 360 wide and text size 1.3 in every long language, and finishes once approved", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await openPhone(page, "dashpay-registered", "light", "&textScale=1.3");
  // Amounts are whole here, the longest too.
  await seedFinish(page, { count: 5, duffs: 1_898_765_412_345_678, last: { duffs: 1_898_765_487_654_321, at: Math.floor(Date.now() / 1000) - 3600 } });
  await openReview(page);
  for (const lang of ["de", "fr", "ru", "en"]) {
    await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await settle(page);
    for (const id of ["finish-first", "finish-last", "finish-back", "finish-go"]) {
      await page.getByTestId(id).scrollIntoViewIfNeeded();
      await expect(page.getByTestId(id)).toBeInViewport({ ratio: 0.99 });
    }
    for (const id of ["finish-first", "finish-last"])
      expect(await page.getByTestId(id).evaluate((row) => [row, ...row.querySelectorAll<HTMLElement>("*")].every((el) => el.scrollWidth <= el.clientWidth || getComputedStyle(el).display === "inline") && [...row.querySelectorAll("bdi, .finish-when")].every((el) => el.getBoundingClientRect().right <= row.getBoundingClientRect().right + 0.5)), `${id} in ${lang}`).toBe(true);
  }
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

for (const [what, world, first] of [
  ["the address and what was paid to it", { count: 2, user: false, unnamed: true }, ["finish-address", "finish-lead"]],
  ["where they receive now and the address it goes to", { count: 5, moved: true, unnamed: true }, ["finish-receives", "finish-address"]],
] as const)
  test(`a review longer than the screen opens at its top: ${what} are read first`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "dashpay-registered", "light", "&textScale=1.3");
    for (const lang of ["en", "de", "fr", "ru"]) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await seedFinish(page, world);
      await openReview(page);
      await settle(page);
      for (const id of first) await expect(page.getByTestId(id)).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("finish-back")).toBeFocused();
      await page.getByTestId("finish-back").tap();
      await expect(page.getByTestId("finish-lead")).toHaveCount(0);
      await settle(page);
    }
  });

test("Send's warning keeps its three buttons apart and in reach at 360 wide and text size 1.3", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await openPhone(page, "dashpay-registered", "light", "&textScale=1.3");
  await seedFinish(page);
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("earlier-warning-text").waitFor();
  for (const lang of ["de", "fr", "ru", "en"]) {
    await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await settle(page);
    await inReach(page, ["earlier-go", "earlier-warning-finish", "earlier-back"]);
  }
  await page.getByTestId("earlier-warning-finish").tap();
  await expect(page.getByTestId("finish-lead")).toContainText("You paid @mallory again after this payment.");
});

test("the review of a former address is whole at 360 wide and text size 1.3 in every long language", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await openPhone(page, "dashpay-registered", "light", "&textScale=1.3");
  await seedFinish(page, { count: 5, moved: true, unnamed: true });
  await openReview(page);
  for (const lang of ["de", "fr", "ru", "en"]) {
    await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await settle(page);
    for (const id of ["finish-receives", "finish-address", "finish-first", "finish-last", "finish-back", "finish-go"]) {
      await page.getByTestId(id).scrollIntoViewIfNeeded();
      await expect(page.getByTestId(id)).toBeInViewport({ ratio: 0.99 });
    }
    expect(await page.getByTestId("finish-address").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  }
});

test("the button keeps its place and size while the address is looked up", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light");
  await seedFinish(page, { alone: true });
  await settle(page);
  const button = page.getByTestId("pending-checking-action");
  const before = await button.boundingBox();
  await page.evaluate(() => void window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true));
  await button.tap();
  await expect(button).toHaveAttribute("aria-busy", "true");
  expect(await button.boundingBox()).toEqual(before);
});
