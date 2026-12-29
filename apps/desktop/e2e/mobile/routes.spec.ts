import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { horizontalOverflow, openPhone, settle } from "./phone";
import { ROUTES } from "./routeCases";

// Every route, Settings tab and Tools tab in the phone layout: reachable from the tab bar or More,
// and nothing wider than the screen. DW_MOBILE_SHOTS=<dir> also writes <dir>/routes/<name>.png.

const OUT = process.env.DW_MOBILE_SHOTS;

/** The one native control a phone keeps on purpose: the profile picture's zoom, a range the app styles. */
const KNOWN_NATIVE = ["edit-profile-crop-zoom"];

/** The engine's own controls a phone page still shows: a native select, a date, time, range, colour
 * or file field (each has the app's own on a phone). */
const nativeControls = (page: Page) =>
  page.evaluate((known) =>
    [...document.querySelectorAll<HTMLElement>('select, input:is([type="date"], [type="time"], [type="datetime-local"], [type="month"], [type="week"], [type="range"], [type="color"], [type="file"])')]
      .filter((el) => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden")
      .filter((el) => !known.includes(el.dataset.testid ?? ""))
      .map((el) => `${el.tagName.toLowerCase()}${el.getAttribute("type") ? `[type=${el.getAttribute("type")}]` : ""} ${el.dataset.testid ?? el.className}`),
  KNOWN_NATIVE);

for (const c of ROUTES) {
  test(`${c.name} fits the phone's width`, async ({ page }, info) => {
    await openPhone(page, c.scenario ?? "funded", "light", c.extra ?? "");
    await c.open(page);
    await settle(page);
    if (OUT && info.project.name === (process.env.DW_SHOT_PROJECT ?? "android-chromium")) {
      mkdirSync(join(OUT, "routes"), { recursive: true });
      await page.screenshot({ path: join(OUT, "routes", `${c.name}.png`), fullPage: false });
    }
    expect.soft(await horizontalOverflow(page)).toEqual([]);
    expect.soft(await nativeControls(page), "native controls").toEqual([]);
    // A stacked page has its back button; a tab root has the tab bar.
    await expect(page.locator('[data-testid="compact-back"], [data-testid="tab-bar"]').first()).toBeVisible();
  });
}
