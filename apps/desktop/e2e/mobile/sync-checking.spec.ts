import { expect, test } from "./base";
import { LANGS } from "../languageFit";
import { openPhone, settle } from "./phone";

// The phone's pill while a start reads through the stored blocks: one word beside a bar, never cut, on
// the narrowest phone with large text, in every shipped language. (On a test network
// the pill also names the network, and cuts the word there.)

const CASES = [
  { project: "iphone-webkit", os: "ios" as const, extra: "&safeTop=47&safeBottom=34" },
  { project: "android-chromium", os: "android" as const, extra: "&safeTop=24&safeBottom=16" },
];

for (const { project, os, extra } of CASES) {
  test.describe(project, () => {
    test.beforeEach(({}, info) => test.skip(info.project.name !== project));

    for (const lang of LANGS)
      test(`${lang}: the pill and the sheet's line fit at 320 px with large text`, async ({ page }) => {
        await page.setViewportSize({ width: 320, height: 640 });
        await openPhone(page, "sync-checking-blocks", "light", `${extra}&network=mainnet&textScale=1.5&lang=${lang}`, os);
        await settle(page);
        const pill = page.getByTestId("hero-sync");
        const text = pill.locator(".hero-sync-text");
        expect(await text.evaluate((el) => el.scrollWidth - el.clientWidth), await text.innerText()).toBeLessThanOrEqual(0);
        const box = (await pill.boundingBox())!;
        expect(box.x).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width).toBeLessThanOrEqual(320);
        await pill.tap();
        const line = page.getByTestId("sync-sheet-state");
        await line.waitFor();
        expect(await line.evaluate((el) => el.scrollWidth - el.clientWidth), await line.innerText()).toBeLessThanOrEqual(0);
      });

    test("the pill goes on to the sync once that runs, and says No connection offline", async ({ page }) => {
      await openPhone(page, "sync-checking-blocks", "light", extra, os);
      const pill = page.getByTestId("hero-sync");
      await expect(pill).toContainText("Checking");
      expect(await pill.evaluate((el) => [".hero-sync-text", ".hero-sync-track"].map((part) => { const e = el.querySelector(part)!; return [e.scrollWidth - e.clientWidth, Math.round(e.getBoundingClientRect().width)]; }))).toEqual([[0, expect.any(Number)], [0, 44]]);
      await page.evaluate(() => {
        const fx = window.__dwFixture!;
        Object.assign(fx.world.sync, { running: true, checking: null });
        fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: { ...fx.world.sync } });
      });
      await expect(pill).toContainText("Syncing");
      await expect(pill).not.toContainText("Checking");
      await openPhone(page, "sync-checking-blocks", "light", `${extra}&offline=1`, os);
      await expect(pill).toContainText("No connection");
    });
  });
}
