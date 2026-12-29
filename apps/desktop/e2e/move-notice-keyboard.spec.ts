// The × of a move left to finish, by keyboard: while it runs it stays where focus is (off, not
// gone), after one that fails focus is still on it, and after one that stops the move focus lands
// on Home, never on the page.

import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, focusRing, openTransfer, THEMES, trackPageErrors, type Theme } from "./helpers";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";

const focused = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? document.activeElement?.tagName ?? null);

async function moveLeftToFinish(page: Page, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(`${fixtureUrl("shielded-nine-notes-stops", theme)}&hold=shielded_move_dismiss`);
  await page.getByTestId("hero").waitFor();
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-max").click();
  await page.getByTestId("transfer-continue").click();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-move-needsUser")).toBeVisible();
  return errors;
}

test("the window: a × keeps focus while it runs and after it fails, and lands on Home once it stops the move", async ({ page }) => {
  const errors = await moveLeftToFinish(page);
  const x = page.getByTestId("shielded-move-needsUser-dismiss");
  await x.focus();
  // It will fail once it answers.
  await page.evaluate(() => window.__dwFixture!.fail("shielded_move_dismiss", "none"));
  await page.keyboard.press("Enter");
  await expect(x).toHaveAttribute("aria-disabled", "true");
  expect(await focused(page)).toBe("shielded-move-needsUser-dismiss");
  await expect(page.getByTestId("shielded-move-needsUser-action")).toBeDisabled();
  // Its glyph looks off (the app's disabled opacity, as on a phone); the button and its focus ring stay full.
  const token = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--dw-opacity-disabled").trim());
  expect(await focusRing(x)).toEqual({ opacity: 1, focusVisible: true, outline: "solid" });
  await expect.poll(async () => Number(await x.locator(".vicon").evaluate((el) => getComputedStyle(el).opacity))).toBe(Number(token));
  expect(await seriousAxeViolations(page)).toEqual([]);
  // A second Enter while it runs does nothing.
  await page.keyboard.press("Enter");
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_move_dismiss").length)).toBe(1);
  await page.evaluate(() => window.__dwFixture!.release("shielded_move_dismiss"));
  await expect(x).not.toHaveAttribute("aria-disabled", "true");
  await expect(page.getByTestId("shielded-move-needsUser")).toBeVisible();
  expect(await focused(page)).toBe("shielded-move-needsUser-dismiss");
  // Again, and it stops the move: focus lands on Home, not on the page.
  await page.evaluate(() => window.__dwFixture!.fail("shielded_move_dismiss", null));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("shielded-move-needsUser")).toHaveCount(0);
  await expect.poll(() => focused(page)).not.toBe("BODY");
  expect(await focused(page)).not.toBeNull();
  expect(errors).toEqual([]);
});

test("the window: a × that stops one of two moves puts focus on the other move's ×", async ({ page }) => {
  const errors = await moveLeftToFinish(page);
  // A second move left to finish, as a restart reads it.
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    const m = s.moves![0];
    s.moves!.push({ ...structuredClone(m), id: `${m.id}-2` });
    window.__dwFixture!.relaunch();
  });
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  const xs = page.locator('[data-testid^="shielded-move-"][data-testid$="-dismiss"]');
  await expect(xs).toHaveCount(2);
  // Back from the lock, focus lands on the page's title a frame or more later (App.tsx): let it land
  // before the × takes focus, or the landing can take focus from the × as it goes.
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => document.activeElement !== null && document.activeElement !== document.body)).toBe(true);
  // The reload holds the × again (the page's address asks for it): let it answer.
  await page.evaluate(() => window.__dwFixture!.release("shielded_move_dismiss"));
  await xs.first().focus();
  await page.keyboard.press("Enter");
  await expect(xs).toHaveCount(1);
  await expect.poll(() => page.evaluate(() => document.activeElement?.matches('[data-testid^="shielded-move-"][data-testid$="-dismiss"]') ?? false)).toBe(true);
  expect(errors).toEqual([]);
});

/** How the × draws: its icon's stroke and size, and whether it paints at all. */
const drawn = (page: Page) =>
  page.getByTestId("shielded-move-needsUser-dismiss").evaluate((el) => {
    const svg = el.querySelector("svg")!;
    const path = svg.querySelector("path")!;
    const style = getComputedStyle(path);
    const box = svg.getBoundingClientRect();
    const width = Number.parseFloat(style.strokeWidth);
    return { paints: style.stroke !== "none" && width > 0 && box.width > 0 && box.height > 0, stroke: style.stroke, width, box: [box.width, box.height] };
  });

for (const theme of THEMES)
  test(`the window: the move's × draws its ×, idle and while it runs (${theme})`, async ({ page }) => {
    const errors = await moveLeftToFinish(page, theme);
    expect(await drawn(page), "idle").toMatchObject({ paints: true });
    await page.getByTestId("shielded-move-needsUser-dismiss").focus();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("shielded-move-needsUser-dismiss")).toHaveAttribute("aria-disabled", "true");
    expect(await drawn(page), "while it runs").toMatchObject({ paints: true });
    await page.evaluate(() => window.__dwFixture!.release("shielded_move_dismiss"));
    expect(errors).toEqual([]);
  });

for (const theme of THEMES)
  test(`the window: a dropped payment's notice draws its ×, idle and while it runs (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(`${fixtureUrl("dropped-one", theme)}&hold=dismiss_dropped_notices`);
    await page.getByTestId("hero").waitFor();
    const x = page.getByTestId("dropped-notice-dismiss");
    const paints = () =>
      x.evaluate((el) => {
        const svg = el.querySelector("svg")!;
        const style = getComputedStyle(svg.querySelector("path")!);
        const box = svg.getBoundingClientRect();
        return style.stroke !== "none" && Number.parseFloat(style.strokeWidth) > 0 && box.width > 0 && box.height > 0;
      });
    expect(await paints(), "idle").toBe(true);
    await x.click();
    await expect(x).toBeDisabled();
    expect(await paints(), "while it runs").toBe(true);
    await page.evaluate(() => window.__dwFixture!.release("dismiss_dropped_notices"));
    expect(errors).toEqual([]);
  });
