import { mkdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// The upgrade's move of the old Shielded records stopped (`shielded.store_closed`): Home says in one
// line that Shielded couldn't open, the rest of the wallet works, and the notice's sheet says why, with
// Restart where a start may open it and Report a problem where the user needs support. A restart that
// opens Shielded removes it.
// DW_ROUTE_SHOTS=<dir> (passed through by scripts/e2e-docker.sh) also writes each screenshot there.

const shots = process.env.DW_ROUTE_SHOTS;
const world = (page: Page) => page.evaluate(() => window.__dwFixture!.world);
const KEEP = "keep your wallet data as it is.";

async function open(page: Page, scenario: string, theme: Theme) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("hero").waitFor();
  return errors;
}

/** The wallet behind the lock screen a restart leaves (it reloads the page with the vault locked), unlocked.
 * Waits for that lock screen itself: the page before the reload still shows Home. */
async function unlockAfterRestart(page: Page) {
  await page.getByTestId("lock-screen").waitFor();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
}

/** The notice's sheet: why, and what may open Shielded. */
async function details(page: Page) {
  await page.getByTestId("shielded-closed-open").click();
  await expect(page.getByTestId("shielded-closed-sheet")).toBeVisible();
}

async function shoot(page: Page, name: string) {
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  await fontsReady(page);
  await page.screenshot({ path: `${shots}/${name}.png` });
}

const REASONS = [
  { scenario: "shielded-closed-in-use", reason: "in_use", text: "Shielded is in use by another copy of DashPay Desktop", restart: true, report: false },
  { scenario: "shielded-closed-failed", reason: "failed", text: "Shielded couldn't be opened. Restart to try again", restart: true, report: true },
  { scenario: "shielded-closed-damaged", reason: "damaged", text: "Shielded couldn't be opened. Choose Report a problem, and keep your wallet data as it is.", restart: false, report: true },
  { scenario: "shielded-closed-no-copy", reason: "no_upgrade_copy", text: "Shielded couldn't be opened after the update", restart: false, report: true },
];

for (const theme of FUNCTIONAL_THEMES) {
  for (const r of REASONS) {
    test(`Home says Shielded couldn't open: ${r.reason} (${theme})`, async ({ page }) => {
      const errors = await open(page, r.scenario, theme);
      const notice = page.getByTestId("shielded-closed-notice");
      await expect(notice).toBeVisible();
      await expect(notice).toHaveAttribute("data-reason", r.reason);
      await expect(page.getByTestId("shielded-closed-title")).toHaveText("Shielded couldn't open");
      await expect(page.getByTestId("breakdown-core")).toBeVisible();
      if (r.reason === "in_use") {
        // In use by another copy: the fix (close it, then restart) and Restart stay on Home in a window,
        // drawn as they always were, its title a heading.
        await expect(notice.getByRole("heading")).toHaveText("Shielded couldn't open");
        await expect(notice.getByTestId("shielded-closed-text")).toContainText(r.text);
        await expect(notice.getByTestId("shielded-closed-restart")).toBeVisible();
        await expect(page.getByTestId("shielded-closed-open")).toHaveCount(0);
        await shoot(page, `home-shielded-closed-${r.reason}-${theme}`);
      } else {
        // Home: the title alone, one line; why and the actions are in its sheet.
        await expect(notice.locator(".protocol-advisory-body p")).toHaveCount(1);
        await expect(notice.getByTestId("shielded-closed-restart")).toHaveCount(0);
        await expect(notice.getByTestId("shielded-closed-issues-hint")).toHaveCount(0);
        await shoot(page, `home-shielded-closed-${r.reason}-${theme}`);
        await details(page);
        await expect(page.getByTestId("shielded-closed-sheet").locator("[data-reason]")).toHaveAttribute("data-reason", r.reason);
      }
      await expect(page.getByTestId("shielded-closed-text")).toContainText(r.text);
      await expect(page.getByTestId("shielded-closed-text")).toContainText("The rest of your wallet works as usual.");
      if (r.report) await expect(page.getByTestId("shielded-closed-text")).toContainText(KEEP);
      await expect(page.getByTestId("shielded-closed-restart")).toHaveCount(r.restart ? 1 : 0);
      await expect(page.getByTestId("shielded-closed-report")).toHaveCount(r.report ? 1 : 0);
      await expect(page.getByTestId("shielded-closed-issues-hint")).toHaveCount(r.report ? 1 : 0);
      if (r.report) await expect(page.getByTestId("shielded-closed-report")).toHaveText("Report a problem");
      if (r.reason !== "in_use") await shoot(page, `home-shielded-closed-${r.reason}-sheet-${theme}`);
      expect(errors).toEqual([]);
    });
  }
}

test("Restart starts again, and the notice goes once Shielded opens", async ({ page }) => {
  const errors = await open(page, "shielded-closed-in-use", "light");
  await page.getByTestId("shielded-closed-restart").click();
  await unlockAfterRestart(page);
  await page.getByTestId("hero").waitFor();
  expect((await world(page)).appExits).toEqual(["restart"]);
  await expect(page.getByTestId("shielded-closed-notice")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("Report a problem opens the issues page", async ({ page }) => {
  await open(page, "shielded-closed-damaged", "light");
  await details(page);
  await page.getByTestId("shielded-closed-report").click();
  await expect.poll(async () => (await world(page)).linksOpened).toEqual(["issues"]);
});

test("a Report that fails after its sheet closed still names the issues page when the sheet opens again", async ({ page }) => {
  await page.goto(`${fixtureUrl("shielded-closed-damaged", "light")}&hold=open_project_link`);
  await page.getByTestId("hero").waitFor();
  await page.evaluate(() => (window.__dwFixture!.world.linkOpenFails = true));
  await details(page);
  await page.getByTestId("shielded-closed-report").click();
  await expect(page.getByTestId("shielded-closed-report")).toBeDisabled();
  await page.getByTestId("shielded-closed-sheet").locator(".sheet-close").click();
  await expect(page.getByTestId("shielded-closed-sheet")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.release("open_project_link"));
  await expect.poll(async () => (await world(page)).linksOpened).toEqual(["issues"]);
  await details(page);
  await expect(page.getByTestId("shielded-closed-link")).toBeVisible();
  await expect(page.getByTestId("shielded-closed-report")).toBeEnabled();
});

test("an open Shielded shows no notice", async ({ page }) => {
  await open(page, "funded", "light");
  await expect(page.getByTestId("breakdown-shielded")).toBeVisible();
  await expect(page.getByTestId("shielded-closed-notice")).toHaveCount(0);
});
