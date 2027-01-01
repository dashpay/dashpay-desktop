import { expect, test, type Page } from "./base";
import { ALSO_IN_CORE, coreOnlyPhrase, exported, exportsAs, notes, openExport, ordinaryPhrase, places } from "../alsoInCore";
import { confirmPrompt, fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// The same places on a phone as in a window, and what goes on from there stays in reach on the narrowest one.

const os = (project: string) => (project.startsWith("android") ? "android" : "ios");
const withPin = (page: Page) => confirmPrompt(page, "settings-export-passphrase");
const PLACES = places((page: Page, tab) => fromMore(page, `settings-${tab}`), withPin);

for (const [name, place] of Object.entries(PLACES))
  test(`${name}: said once, and what goes on is in reach on a narrow phone in the longest languages`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 320, height: 640 });
    await openPhone(page, place.scenario, "light", "", os(info.project.name));
    await place.go(page);
    await expect(notes(page)).toHaveCount(1);
    await expect(page.getByTestId(place.note)).toHaveText(ALSO_IN_CORE);
    for (const lang of ["de", "fr", "ru", "uk", "ar"]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      expect(await horizontalOverflow(page), lang).toEqual([]);
      const button = page.getByTestId(place.button);
      await button.tap({ trial: true });
      await expect(button).toBeInViewport({ ratio: 0.95 });
    }
  });

test("an export for Dash Core on a phone: not for a dumpwallet file", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await fromMore(page, "settings-advanced");
  await openExport(page);
  await expect(notes(page)).toHaveCount(0);
  await exportsAs(page, "descriptors");
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
  await exportsAs(page, "dumpwallet");
  await expect(notes(page)).toHaveCount(0);
  await exported(page, withPin);
  await expect(notes(page)).toHaveCount(0);
});

test("a phrase on a phone: only while it is taken as Dash Core's, in one place", async ({ page }, info) => {
  await openPhone(page, "no-wallet", "light", "", os(info.project.name));
  await page.getByTestId("onboarding-restore").tap();
  await coreOnlyPhrase(page);
  await expect(notes(page)).toHaveCount(0);
  await page.getByTestId("restore-core-confirm").check();
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
  await page.getByTestId("restore-advanced").tap();
  await page.getByTestId("restore-advanced-sheet").waitFor();
  await expect(page.getByTestId("restore-core-compat")).toBeChecked();
  await expect(notes(page)).toHaveCount(1);
  await page.getByTestId("restore-advanced-sheet").locator(".sheet-close").tap();

  await ordinaryPhrase(page);
  await expect(notes(page)).toHaveCount(0);
  await page.getByTestId("restore-advanced").tap();
  await page.getByTestId("restore-core-compat").check();
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
  await expect(page.getByTestId("restore-option-also-in-core")).toBeInViewport();
  await page.getByTestId("restore-core-compat").uncheck();
  await expect(notes(page)).toHaveCount(0);
});
