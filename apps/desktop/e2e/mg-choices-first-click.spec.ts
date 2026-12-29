import { expect, test, type Locator, type Page } from "@playwright/test";
import { FRIEND, HOME, SPARE } from "../src/fixture/masternodes";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl, trackPageErrors } from "./helpers";

// The registration wizard and Change keys draw their choices as `.mg-choices` radio groups in a
// centred sheet. As fieldsets with a legend they had the shape of issue 108 (WebKitGTK sized the
// legend twice, and the first click's blur moved the sheet under the pointer), so they have no
// fieldset or legend. One click on a choice selects it, and the sheet keeps its place when the
// focused control loses focus. Tall enough that the sheet isn't at its height limit, so a doubled
// legend would show as movement.
test.use({ viewport: { width: 1280, height: 1200 } });

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-masternodes").click();
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  return errors;
}

/** The sheet's box once it has stopped changing: its step may still be filling in (a lazily loaded
 * part, a read that answers) when it first shows. */
async function settledBox(page: Page, sheet: Locator) {
  let box = await sheet.boundingBox();
  for (let i = 0; i < 50; i++) {
    await page.waitForTimeout(100);
    const now = await sheet.boundingBox();
    if (now && box && now.height === box.height && now.y === box.y) return now;
    box = now;
  }
  return box;
}

async function steady(page: Page, sheet: Locator) {
  const before = await settledBox(page, sheet);
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  const after = await sheet.boundingBox();
  expect(after!.height).toBeCloseTo(before!.height, 0);
  expect(after!.y).toBeCloseTo(before!.y, 0);
}

test("the wizard's Type step: the sheet stays put on blur, and one click picks a choice", async ({ page }) => {
  const errors = await open(page, "reg");
  await page.getByTestId("mn-set-up").click();
  const sheet = page.getByTestId("reg-sheet");
  await expect(page.getByTestId("reg-step-type")).toBeVisible();
  await expect(sheet.locator("fieldset, legend")).toHaveCount(0);
  await steady(page, sheet);
  await page.getByTestId("reg-kind-evonode").click({ position: { x: 60, y: 10 } });
  await expect(page.getByTestId("reg-kind-evonode").locator("input")).toBeChecked();
  expect(errors).toEqual([]);
});

test("Change keys: the sheet stays put on blur, and one click picks a choice", async ({ page }) => {
  const errors = await open(page, "mn-list");
  await page.getByTestId(`mn-row-${HOME}`).click();
  await page.getByTestId("mn-change-keys").click();
  const sheet = page.getByTestId("mn-change-keys-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.locator("fieldset, legend")).toHaveCount(0);
  await steady(page, sheet);
  await page.getByTestId("mn-change-operator-keychain").click({ position: { x: 60, y: 10 } });
  await expect(page.getByTestId("mn-change-operator-keychain").locator("input")).toBeChecked();
  expect(errors).toEqual([]);
});

test("Track a masternode: results use no fieldset or legend, stay put on blur, and one click picks an unselected choice", async ({ page }) => {
  const errors = await open(page, "mn-track");
  // Give a second untracked masternode the same IP so lookup returns two selectable results and
  // the second starts unselected (FRIEND is preselected by TrackSheet).
  await page.evaluate((spare) => {
    const entry = window.__dwFixture!.world.masternodes.listed.find((l) => l.proTxHash === spare);
    if (entry) entry.facts.service = "198.51.100.42:19998";
  }, SPARE);
  await page.getByTestId("mn-page-more").click();
  await page.getByTestId("mn-page-more-track").click();
  const sheet = page.getByTestId("mn-track-sheet");
  await sheet.getByTestId("mn-track-query").fill("198.51.100.42");
  await sheet.getByTestId("mn-track-find").click();
  await expect(sheet.getByTestId("mn-track-results")).toBeVisible();
  await expect(sheet.locator("fieldset, legend")).toHaveCount(0);
  await expect(sheet.getByTestId("mn-track-results")).toHaveAttribute("role", "radiogroup");
  const firstRadio = sheet.getByTestId(`mn-track-result-${FRIEND}`).locator("input");
  const secondRadio = sheet.getByTestId(`mn-track-result-${SPARE}`).locator("input");
  await expect(firstRadio).toBeChecked();
  await expect(secondRadio).not.toBeChecked();
  await steady(page, sheet);
  await sheet.getByTestId(`mn-track-result-${SPARE}`).click({ position: { x: 60, y: 10 } });
  await expect(secondRadio).toBeChecked();
  await expect(firstRadio).not.toBeChecked();
  expect(errors).toEqual([]);
});
