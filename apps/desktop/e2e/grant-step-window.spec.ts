import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// A grant step in a window's review (screens/tools/common.tsx GrantInPlace) leaves the review's sheet
// as it is: no height kept or grown, no animation, the body's scroll where it was, before the step,
// with it and after Escape. The height and scroll work is the phone layout's, where a PIN pad takes
// the review's place. Beside a review still on screen the step is named for what it does:
// "Authorize".

async function withdrawQuote(page: Page) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await page.getByTestId("profile-withdraw").click();
  await page.getByTestId("withdraw-next").click();
  await expect(page.getByTestId("withdraw-quote")).toBeVisible();
}

test("a window's grant step leaves its review's sheet as it was, and is named Authorize", async ({ page }) => {
  await withdrawQuote(page);
  const sheet = page.locator(".sheet").filter({ has: page.getByTestId("withdraw-body") });
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await page.evaluate(() => {
    (window as unknown as { __grows: number }).__grows = 0;
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (this: Element, frames: Keyframe[] | PropertyIndexedKeyframes | null, options?: number | KeyframeAnimationOptions) {
      if (this.classList.contains("sheet") && Array.isArray(frames) && frames.some((f) => "height" in f)) (window as unknown as { __grows: number }).__grows++;
      return animate.call(this, frames, options);
    };
  });
  // A scrolled review: the step must not move it.
  await sheet.locator(".sheet-body").evaluate((b) => void (b.scrollTop = 16));
  const place = () =>
    sheet.evaluate((s) => ({ height: Math.round(s.getBoundingClientRect().height), top: Math.round(s.getBoundingClientRect().top), minHeight: s.style.minHeight, scroll: Math.round(s.querySelector<HTMLElement>(".sheet-body")!.scrollTop) }));
  const before = await place();
  await page.getByTestId("withdraw-go").click();
  const step = page.getByTestId("grant-sheet");
  await expect(step).toBeVisible();
  await expect(step).toHaveAttribute("role", "group");
  await expect(step).toHaveAccessibleName("Authorize");
  const during = await place();
  expect(during.minHeight, "no height kept").toBe("");
  expect(during.scroll, "the review's scroll").toBe(before.scroll);
  expect(await page.evaluate(() => (window as unknown as { __grows: number }).__grows), "no height animation").toBe(0);
  await page.keyboard.press("Escape");
  await expect(step).toHaveCount(0);
  const after = await place();
  expect(after).toEqual(before);
});

// A tablet (the window layout) with a PIN wallet: the pad is drawn under the review, which stays on
// screen, as on main. Only a phone's step takes the review's place.
for (const size of [
  { width: 820, height: 1180 },
  { width: 1024, height: 768 },
])
  test(`a tablet's PIN wallet, ${size.width}×${size.height}: its grant step is drawn under the review, which stays`, async ({ page }) => {
    await page.setViewportSize(size);
    await page.goto(fixtureUrl("dashpay-registered", "light", "&device=ios&unlock=pin-nobio&prompt=cancel"));
    await page.getByTestId("toolbar").waitFor();
    await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
    await page.getByTestId("profile-withdraw").click();
    await page.getByTestId("withdraw-next").click();
    await expect(page.getByTestId("withdraw-quote")).toBeVisible();
    const sheet = page.locator(".sheet").filter({ has: page.getByTestId("withdraw-body") });
    const height = async () => (await sheet.boundingBox())!.height;
    const before = await height();
    await page.getByTestId("withdraw-go").click();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId("withdraw-quote")).toBeVisible();
    await expect(page.getByTestId("grant-sheet")).not.toHaveAttribute("data-named");
    await expect(page.getByTestId("grant-sheet-summary")).toHaveCount(0);
    expect(await sheet.evaluate((s) => (s as HTMLElement).style.minHeight)).toBe("");
    // The step is added under the review: the sheet is the review and the step, never less.
    expect(await height()).toBeGreaterThanOrEqual(before - 0.5);
  });
