import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { FIXTURE_PIN_DIGITS as PIN } from "./mobile/pin";
import { checkAccepted, checkHeld, checkOneDot, checkShake, holdTimers, pressInto, refuse, shootStrip, startFrames, stopFrames } from "./pinShake";

// A window's PIN lock (a PIN wallet from a phone) draws the same pad: a wrong PIN's dots shake
// filled, then go, and a key pressed during the shake starts the next entry (e2e/mobile/pin-shake.spec.ts).

// A test may wait twice for the last frame, up to 15 s each on a slow machine.
test.describe.configure({ timeout: 90_000 });

async function pinLock(page: Page, theme: "light" | "dark", extra = "") {
  await page.goto(fixtureUrl("funded", theme, `&device=ios&unlock=pin-nobio&prompt=cancel${extra}`));
  await expect(page.getByTestId("page-home")).toBeVisible({ timeout: 20_000 });
  await expect.poll(async () => {
    await page.evaluate(() => window.__dwFixture?.shellCommand({ kind: "lock" }));
    return page.getByTestId("lock-screen").count();
  }, { timeout: 20_000 }).toBe(1);
  await page.evaluate(() => {
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
    window.__dwFixture!.shellEvent({ kind: "presence", state: "front" });
  });
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
}

for (const theme of ["light", "dark"] as const)
  test(`a window's PIN lock, ${theme}: the dots shake filled and then go; a key in the shake gives one dot`, async ({ page }) => {
    await pinLock(page, theme);
    await refuse(page, "lock-pin", "lock-error");
    await expect(page.getByTestId("lock-error")).toHaveText("Wrong PIN");
    await page.waitForTimeout(700);
    checkShake(await stopFrames(page));
    await refuse(page, "lock-pin", "lock-error");
    const { at, into } = await pressInto(page, "lock-pin", "1", 50);
    await page.waitForTimeout(600);
    checkOneDot(await stopFrames(page), at, into);
  });

test("a window's PIN lock, checked slowly: a wrong PIN's six dots stay from the last key through the shake", async ({ page }) => {
  await pinLock(page, "light", "&delay=150");
  await refuse(page, "lock-pin", "lock-error");
  await expect(page.getByTestId("lock-error")).toHaveText("Wrong PIN", { timeout: 10_000 });
  await page.waitForTimeout(700);
  checkHeld(await stopFrames(page));
});

test("a window's PIN lock, checked slowly: the right PIN draws no stale dots", async ({ page }) => {
  await pinLock(page, "light", "&delay=150");
  for (const d of PIN.slice(0, -1)) await page.getByTestId(`lock-pin-key-${d}`).click();
  await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", String(PIN.length - 1));
  await startFrames(page, "lock-pin", "lock-error");
  await page.getByTestId(`lock-pin-key-${PIN.slice(-1)}`).click();
  await page.waitForTimeout(1500);
  checkAccepted(await stopFrames(page), undefined, true);
});

const SHOTS = process.env.DW_PIN_SHAKE_SHOTS;
for (const theme of ["light", "dark"] as const)
  test(`frame strip, window, ${theme}`, async ({ page }, info) => {
    test.skip(!SHOTS, "shots only when asked");
    await holdTimers(page);
    await pinLock(page, theme);
    await shootStrip(page, join(SHOTS!, `window-${info.project.name}`), `window-${theme}`);
  });
