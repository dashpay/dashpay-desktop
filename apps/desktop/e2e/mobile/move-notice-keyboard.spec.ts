// A phone's row for a move left to finish while its × runs: the × looks off (its glyph at the app's
// disabled opacity, its focus ring full), keeps its place and its focus, and a failed × leaves focus on it.

import { expect, test, type Page } from "./base";
import { seriousAxeViolations } from "../axe";
import { authorize, focusRing } from "../helpers";
import { openPhone, settle } from "./phone";

const focused = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? document.activeElement?.tagName ?? null);

test("a phone's × while it runs looks off, keeps its place and focus, and keeps focus once it fails", async ({ page }, info) => {
  await openPhone(page, "shielded-nine-notes-stops", "light", "&hold=shielded_move_dismiss", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").tap();
  await page.getByTestId("transfer-picker-shielded").tap();
  await page.getByTestId("transfer-max").tap();
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId("shielded-quote")).toBeVisible();
  await authorize(page, page.getByTestId("shielded-go"));
  const x = page.getByTestId("shielded-move-needsUser-dismiss");
  await expect(x).toBeVisible();
  await settle(page);
  const idle = await x.boundingBox();
  const glyph = x.locator(".vicon");
  const idleOpacity = await glyph.evaluate((el) => getComputedStyle(el).opacity);
  await page.evaluate(() => window.__dwFixture!.fail("shielded_move_dismiss", "none"));
  // A hardware keyboard's focus (the ring shows only after Tab): back one stop and on again.
  await x.focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("shielded-move-needsUser-dismiss");
  await page.keyboard.press("Enter");
  await expect(x).toHaveAttribute("aria-disabled", "true");
  await settle(page);
  expect(await focused(page)).toBe("shielded-move-needsUser-dismiss");
  expect(await x.boundingBox()).toEqual(idle);
  // Its glyph looks off; the button and the focus ring a keyboard put there stay full.
  expect(await focusRing(x)).toEqual({ opacity: 1, focusVisible: true, outline: "solid" });
  const busyOpacity = await glyph.evaluate((el) => getComputedStyle(el).opacity);
  const token = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--dw-opacity-disabled").trim());
  expect([Number(idleOpacity), Number(busyOpacity)]).toEqual([1, Number(token)]);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.evaluate(() => window.__dwFixture!.release("shielded_move_dismiss"));
  await expect(x).not.toHaveAttribute("aria-disabled", "true");
  expect(await focused(page)).toBe("shielded-move-needsUser-dismiss");
});

async function moveLeftToFinish(page: Page, os: "ios" | "android", extra = "") {
  await openPhone(page, "shielded-nine-notes-stops", "light", extra, os);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").tap();
  await page.getByTestId("transfer-picker-shielded").tap();
  await page.getByTestId("transfer-max").tap();
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId("shielded-quote")).toBeVisible();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-move-needsUser-dismiss")).toBeVisible();
}

/** Where focus is: on Home, visible, never the page itself. */
const focusOnHome = (page: Page) =>
  page.evaluate(() => {
    const at = document.activeElement as HTMLElement | null;
    if (!at || at === document.body) return "the page";
    const box = at.getBoundingClientRect();
    return at.closest("main") && box.width > 0 && box.height > 0 ? "on Home" : `elsewhere: ${at.dataset.testid ?? at.tagName}`;
  });

test("a phone's × that stops the move puts focus on Home, not on the page", async ({ page }, info) => {
  await moveLeftToFinish(page, info.project.name.startsWith("android") ? "android" : "ios");
  const x = page.getByTestId("shielded-move-needsUser-dismiss");
  await x.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("shielded-move-needsUser")).toHaveCount(0);
  await expect.poll(() => focusOnHome(page)).toBe("on Home");
});

const finishCalls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_move_finish").length);

test("a phone's Finish on a move left to finish is its own button: a tap elsewhere on the row sends nothing", async ({ page }, info) => {
  await moveLeftToFinish(page, info.project.name.startsWith("android") ? "android" : "ios");
  const row = page.getByTestId("shielded-move-needsUser");
  await settle(page);
  await row.getByTestId("shielded-move-needsUser-text").tap();
  await page.waitForTimeout(500);
  expect(await finishCalls(page)).toBe(0);
  await expect(row.locator("button.home-join-open")).toHaveCount(0);
  await authorize(page, row.getByTestId("shielded-move-needsUser-action"));
  await expect.poll(() => finishCalls(page)).toBe(1);
});

for (const textScale of ["1", "1.3"])
test(`a phone's move row with Finish and ×: Finish comes before × by keyboard, its text has room above and below, and Finish and × are 8 apart (text scale ${textScale})`, async ({ page }, info) => {
  await moveLeftToFinish(page, info.project.name.startsWith("android") ? "android" : "ios", `&textScale=${textScale}`);
  const row = page.getByTestId("shielded-move-needsUser");
  await settle(page);
  await row.getByTestId("shielded-move-needsUser-action").focus();
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("shielded-move-needsUser-dismiss");
  await page.keyboard.press("Shift+Tab");
  expect(await focused(page)).toBe("shielded-move-needsUser-action");
  const fit = await row.evaluate((el) => {
    const open = el.querySelector(".home-join-open")!.getBoundingClientRect();
    // Its title and caption, and Finish, which may be taller than the title's line it shares.
    const parts = [...el.querySelector(".home-notice-text")!.children, el.querySelector(".home-notice-action")!].map((c) => c.getBoundingClientRect());
    return { above: Math.min(...parts.map((r) => r.top)) - open.top, below: open.bottom - Math.max(...parts.map((r) => r.bottom)), height: open.height };
  });
  expect(Math.min(fit.above, fit.below), JSON.stringify(fit)).toBeGreaterThanOrEqual(11.5);
  expect(Math.abs(fit.above - fit.below), JSON.stringify(fit)).toBeLessThanOrEqual(1);
  // Finish and × are 8 apart, edge to edge: a thumb aimed at Finish never stops the move.
  const finish = (await row.getByTestId("shielded-move-needsUser-action").boundingBox())!;
  const x = (await row.getByTestId("shielded-move-needsUser-dismiss").boundingBox())!;
  const across = Math.max(x.x - (finish.x + finish.width), finish.x - (x.x + x.width), 0);
  const down = Math.max(x.y - (finish.y + finish.height), finish.y - (x.y + x.height), 0);
  const stacked = await row.locator(".home-join-open").evaluate((el) => el.hasAttribute("data-stacked"));
  expect(Math.hypot(across, down), JSON.stringify({ stacked, across, down, finish, x })).toBeGreaterThanOrEqual(8);
});
