import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// A start reads through the stored blocks before the sync runs. The window says so while it lasts, and
// no longer once the sync runs, the start failed or was stopped, or the session closed.

const TEXT = "Checking stored blocks…";

/** The engine's next reading: `over` in place of the scenario's, or an event. */
const reading = (page: Page, over: { running?: boolean; checking?: { percent: number | null } | null; secondsSinceProgress?: number }) =>
  page.evaluate((over) => {
    const fx = window.__dwFixture!;
    Object.assign(fx.world.sync, over);
    fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: { ...fx.world.sync } });
  }, over);

test.beforeEach(async ({ page }) => {
  await page.goto(fixtureUrl("sync-checking-blocks", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText(TEXT);
});

test("says how far the check is, and nothing of a percentage without one", async ({ page }) => {
  const bar = page.getByTestId("status-sync-trigger");
  await expect(bar).toContainText("43%");
  await expect(page.getByTestId("hero-sync-line")).toHaveText("Checking blocks");
  await bar.click();
  await expect(page.getByTestId("sync-sheet-state")).toHaveText(`${TEXT} 43%`);
  await reading(page, { checking: { percent: null } });
  await expect(page.getByTestId("sync-sheet-state")).toHaveText(TEXT);
  await expect(bar).not.toContainText("%");
});

test("a check that hangs says what to do, once: its later readings change nothing on the page", async ({ page }) => {
  const stuck = page.getByTestId("sync-sheet-check-stuck");
  await page.getByTestId("status-sync-trigger").click();
  await reading(page, { secondsSinceProgress: 200 });
  await expect(page.getByTestId("sync-sheet-state")).toHaveText(`${TEXT} 43%`);
  await expect(stuck).toHaveCount(0);
  await reading(page, { secondsSinceProgress: 300 });
  await expect(stuck).toHaveText("The check of the stored blocks has stopped moving. Close the app and open it again. If that doesn't help, restart this device.");
  // A screen reader speaks what changes: the engine's report of each minute changes nothing.
  await page.evaluate(() => {
    const w = window as unknown as { __changes: string[] };
    w.__changes = [];
    new MutationObserver((all) => w.__changes.push(...all.map((m) => m.target.textContent ?? ""))).observe(document.querySelector('[data-testid="sync-sheet"]')!, { childList: true, characterData: true, subtree: true });
  });
  for (const secondsSinceProgress of [360, 420, 3_600]) await reading(page, { secondsSinceProgress });
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  expect(await page.evaluate(() => (window as unknown as { __changes: string[] }).__changes)).toEqual([]);
  await expect(stuck).toBeVisible();
  await reading(page, { checking: { percent: 44 }, secondsSinceProgress: 0 });
  await expect(stuck).toHaveCount(0);
});

test("is gone once the sync runs", async ({ page }) => {
  await reading(page, { running: true, checking: null });
  await expect(page.getByTestId("status-state")).toHaveText("Synchronizing with network…");
  await expect(page.getByText("Checking")).toHaveCount(0);
});

test("is gone once the start failed", async ({ page }) => {
  await reading(page, { checking: null });
  await expect(page.getByTestId("status-state")).toHaveText("Not syncing");
  await expect(page.getByText("Checking")).toHaveCount(0);
});

test("is gone once the session closed", async ({ page }) => {
  await page.evaluate(() => {
    const fx = window.__dwFixture!;
    fx.world.sync.checking = null;
    fx.emit({ kind: "sessionClosed", network: fx.world.launch.network.dirName });
  });
  await expect(page.getByText("Checking")).toHaveCount(0);
});

test("Home says there is no connection, not that blocks are checked, while the device is offline", async ({ page }) => {
  await page.goto(fixtureUrl("sync-checking-blocks", "light", "&offline=1"));
  await expect(page.getByTestId("hero-sync-line")).toHaveText("No connection");
});
