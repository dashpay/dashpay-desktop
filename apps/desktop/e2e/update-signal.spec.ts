import { expect, test } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, FUNCTIONAL_THEMES } from "./helpers";

test("an automatic update offer outlasts its toast without interrupting Home", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("funded", "dark", "&updates=available"));
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-about").click();
  await page.getByTestId("settings-updates-auto").check();
  await expect(page.getByTestId("settings-updates-upToDate")).toBeVisible();
  await page.getByTestId("sidebar-home").click();
  await expect(page.getByTestId("sidebar-update")).toHaveCount(0);
  await page.evaluate(() => { window.__dwFixture!.world.updates.serves = "1.2.3"; });
  await page.clock.fastForward("24:01:00");
  await expect(page.getByTestId("toast")).toContainText("1.2.3");
  await page.clock.fastForward(9_000);
  await expect(page.getByTestId("toast")).toHaveCount(0);
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("sidebar-update")).toHaveText("Update available");
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`a found update stays reachable from the sidebar until restart (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1000, height: 620 });
    await page.goto(fixtureUrl("funded", theme, "&updates=available&update=1.2.3"));
    const shortcut = page.getByTestId("sidebar-update");
    await page.getByTestId("sidebar-settings").click();
    await page.getByTestId("settings-tabs-about").click();
    await expect(page.getByTestId("settings-updates-check")).toBeVisible();
    await expect(shortcut).toHaveCount(0);
    await page.getByTestId("settings-updates-check").click();
    await expect(page.getByTestId("settings-updates-found")).toContainText("1.2.3");
    await expect(shortcut).toHaveText("Update available");
    await page.getByTestId("settings-tabs-general").click();
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("sidebar-toggle").click();
    await expect(shortcut).toBeInViewport({ ratio: 1 });
    await expect(shortcut).toHaveAccessibleName("Update available");
    await shortcut.hover();
    await expect(page.locator(".sidebar-tooltip:visible")).toHaveText("Update available");
    await shortcut.press("Enter");
    await expect(page.getByTestId("settings-updates")).toBeFocused();
    const install = page.getByTestId("settings-updates-install");
    await expect(install).toBeInViewport({ ratio: 1 });
    expect(await page.evaluate(() => window.__dwFixture!.world.updates.requests)).toBe(1);
    await install.click();
    await expect(shortcut).toHaveAccessibleName("Restart to update");
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("sidebar-toggle").click();
    await expect(shortcut).toHaveText("Restart to update");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await shortcut.click();
    await expect(page.getByTestId("settings-updates-restart")).toBeInViewport({ ratio: 1 });
    expect(await page.evaluate(() => window.__dwFixture!.world.updates.restarts)).toBe(0);
  });
}

test("a downloaded update is signalled only on its own track", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "dark", "&updates=available&updateCandidate=1.2.3-rc.2&updateTrack=candidate&updatePhase=downloaded"));
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("sidebar-update")).toHaveText("Update available");
  expect(await page.evaluate(() => window.__dwFixture!.world.updates.requests)).toBe(0);
  await page.getByTestId("sidebar-update").click();
  await expect(page.getByTestId("settings-updates-downloaded")).toBeVisible();
  await expect(page.getByTestId("settings-updates")).toContainText("Checks GitHub every 6 hours.");
  await page.getByTestId("settings-updates-candidates").uncheck();
  await expect(page.getByTestId("settings-updates")).toContainText("Checks GitHub daily.");
  await expect(page.getByTestId("sidebar-update")).toHaveCount(0);
});

test("a pending restart is visible on Home after a renderer reload with checks off", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&updates=available&update=1.2.3&updatePhase=installed"));
  await expect(page.getByTestId("hero")).toBeVisible();
  await page.reload();
  await expect(page.getByTestId("sidebar-update")).toHaveText("Restart to update");
  expect(await page.evaluate(() => window.__dwFixture!.world.updates.requests)).toBe(0);
});
