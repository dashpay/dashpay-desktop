import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl } from "./helpers";

// A list of values stays with its trigger: a scroll that leaves the trigger in view (a long
// locale's taller sheet, an option brought into view) keeps it open; keys bring the value they
// reach into view. Governance ▸ Create proposal's payment count in the lowest window zooming leaves (#3409), where
// its sheet scrolls and its list is capped.

async function openCount(page: Page) {
  await page.setViewportSize({ width: 920, height: 450 });
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl("governance", "light"));
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("governance-create").click();
  await page.getByTestId("create-name").fill("desktop-translations");
  await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
  await page.getByTestId("create-continue").click();
  await expect(page.getByTestId("create-step-2")).toBeVisible();
  const body = page.locator(".sheet-body").last();
  expect(await body.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeGreaterThan(100);
  return body;
}

const scrollBy = (body: import("@playwright/test").Locator, y: number) =>
  body.evaluate(async (el, dy) => {
    el.scrollBy(0, dy);
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  }, y);

test("a scroll of its sheet that keeps the trigger in view leaves the list open, and the pick lands", async ({ page }) => {
  const body = await openCount(page);
  await page.getByTestId("create-count").click();
  const list = page.getByRole("listbox");
  await expect(list).toBeVisible();
  await scrollBy(body, 60);
  await expect(list).toBeVisible();
  await page.getByTestId("create-count-3").click();
  await expect(list).toHaveCount(0);
  await expect(page.getByTestId("create-count")).toHaveText(/^3$/);
});

test("keys reach a value below the list's fold, bring it into view and pick it", async ({ page }) => {
  await openCount(page);
  const trigger = page.getByTestId("create-count");
  await trigger.focus();
  await page.keyboard.press("ArrowDown");
  const list = page.getByRole("listbox");
  await expect(list).toBeVisible();
  await page.keyboard.press("End");
  const last = list.getByRole("option").last();
  await expect(last).toBeFocused();
  await expect(last).toBeInViewport({ ratio: 1 });
  const value = await last.getAttribute("data-value");
  await page.keyboard.press("Enter");
  await expect(list).toHaveCount(0);
  await expect(trigger).toHaveText(new RegExp(`^${value}$`));
  await expect(trigger).toBeFocused();
});

/** How far `body` must scroll for `part` of the trigger's height (more than 1: all of it, and that
 * many px more) to pass under its top edge; null when the sheet cannot scroll that far. */
const cutBy = (body: import("@playwright/test").Locator, part: number) =>
  body.evaluate((el, part) => {
    const trigger = document.querySelector('[data-testid="create-count"]')!.getBoundingClientRect();
    const by = part <= 1 ? trigger.height * part : trigger.height + part;
    const need = Math.ceil(trigger.top - el.getBoundingClientRect().top + by);
    return need <= el.scrollHeight - el.clientHeight - el.scrollTop ? need : null;
  }, part);

test("a scroll that cuts the trigger off closes the list, half or whole", async ({ page }) => {
  const body = await openCount(page);
  const list = page.getByRole("listbox");
  for (const part of [0.5, 2]) {
    await body.evaluate((el) => (el.scrollTop = 0));
    await page.getByTestId("create-count").click();
    await expect(list).toBeVisible();
    const need = await cutBy(body, part);
    expect(need, "the sheet scrolls far enough to cut the trigger off").not.toBeNull();
    await scrollBy(body, need!);
    await expect(list).toHaveCount(0);
  }
});
