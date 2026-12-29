import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl } from "./helpers";

// A window narrowed to the phone layout: the Console's log is as tall as what it holds and the page
// scrolls, and after each command its newest entry is in view above the pinned command line.

/** More ▸ (Advanced ▸) Tools ▸ `tool`, as a phone reaches it. */
async function moreTool(page: Page, tool: string) {
  await page.getByTestId("tab-more").click();
  const advanced = page.getByTestId("more-advanced");
  if (await advanced.isVisible()) await advanced.click();
  await page.getByTestId("more-tools").click();
  await page.getByTestId(`more-tools-${tool}`).click();
}

test("a window narrowed to the phone layout: after each command the Console's newest entry is in view above its command line", async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 700 });
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl("funded", "light"));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await moreTool(page, "console");
  const line = page.getByTestId("console-line");
  await line.waitFor();
  const bar = page.locator(".action-bar").filter({ has: line });
  const entries = page.locator(".console-entry");
  for (let i = 0; i < 12; i++) {
    const before = await entries.count();
    await line.fill(i % 2 ? "getblockcount" : "help");
    await line.press("Enter");
    await expect.poll(() => entries.count()).toBeGreaterThan(before);
    await page.evaluate(() => Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))));
    const newest = (await entries.last().boundingBox())!;
    const floor = (await bar.boundingBox())!.y;
    expect(newest.y, `command ${i + 1}: the newest entry's start`).toBeGreaterThanOrEqual(0);
    if (newest.height <= floor) expect(newest.y + newest.height, `command ${i + 1}: the newest entry's end`).toBeLessThanOrEqual(floor + 0.5);
  }
  expect(await page.locator(".console-log").evaluate((e) => e.getBoundingClientRect().height)).toBeGreaterThan(700);
});
