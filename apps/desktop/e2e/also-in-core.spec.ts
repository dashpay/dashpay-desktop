import { expect, test, type Page } from "@playwright/test";
import { ALSO_IN_CORE, coreOnlyPhrase, exported, exportsAs, importFile, notes, ONLY_THESE_KEYS, openExport, ordinaryPhrase, places, restoreFile } from "./alsoInCore";
import { fixtureUrl } from "./helpers";

// dashpay/dash#8692: with the same wallet in both, Dash Core can miss what was paid here. The app says so where it hands
// a wallet to Dash Core or takes one from it, and nowhere else.

const settings = async (page: Page, tab: "backups" | "advanced") => {
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId(`settings-tabs-${tab}`).click();
};
const open = (page: Page, scenario: string) => page.goto(fixtureUrl(scenario, "light"));
const PLACES = places(settings);

for (const [name, place] of Object.entries(PLACES))
  test(`${name}: said once, and what goes on is in reach in a small window`, async ({ page }) => {
    await page.setViewportSize({ width: 920, height: 600 });
    await open(page, place.scenario);
    await place.go(page);
    await expect(notes(page)).toHaveCount(1);
    await expect(page.getByTestId(place.note)).toHaveText(place.says ?? ALSO_IN_CORE);
    const button = page.getByTestId(place.button);
    for (const lang of ["de", "fr", "ru", "uk", "ar"]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await button.scrollIntoViewIfNeeded();
      await expect(button).toBeInViewport({ ratio: 1 });
    }
  });

test("an export: each format has its own note, swapped at once, before and after it", async ({ page }) => {
  await open(page, "funded");
  await settings(page, "advanced");
  await openExport(page);
  for (const [format, says] of [["dumpwallet", ONLY_THESE_KEYS], ["descriptors", ALSO_IN_CORE], ["walletdat", ALSO_IN_CORE], ["dumpwallet", ONLY_THESE_KEYS]] as const) {
    await exportsAs(page, format);
    expect(await notes(page).allTextContents(), format).toEqual([says]);
  }
  const sheet = page.getByTestId("settings-export-sheet");
  await expect(sheet).toContainText("Anyone who gets it can take your Dash.");
  await exported(page);
  await expect(sheet).toContainText("Anyone who gets it can take your Dash.");
  await expect(notes(page)).toHaveText([ONLY_THESE_KEYS]);
  await page.keyboard.press("Escape");
  await openExport(page);
  await exportsAs(page, "walletdat");
  await exported(page);
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
});

test("an import: for Dash Core's files, not for one that is refused or is no such file", async ({ page }) => {
  await open(page, "funded");
  await settings(page, "backups");
  for (const [file, says] of [["walletDat", 1], ["walletDatBdb", 1], ["dumpwallet", 1], ["mainnetDump", 0], ["psbt", 0], ["unknown", 0]] as const) {
    await importFile(page, file);
    await expect(notes(page), file).toHaveCount(says);
    await page.getByTestId("settings-import-file-sheet").locator(".sheet-close").click();
  }
});

test("Import keys: for a seed and for Dash Core's descriptors, and gone once they are in", async ({ page }) => {
  await open(page, "funded");
  await settings(page, "backups");
  await page.getByTestId("settings-import-keys").click();
  for (const kind of ["descriptors", "hdSeed"]) {
    await page.getByTestId(`settings-keys-${kind}`).click();
    await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
  }
  await page.getByTestId("settings-keys-text").fill("0f".repeat(64));
  await page.getByTestId("settings-keys-import").click();
  await expect(page.getByTestId("settings-import-done-0")).toBeVisible();
  await expect(notes(page)).toHaveCount(0);
});

test("a restore from a file: for a dumpwallet file too", async ({ page }) => {
  await open(page, "no-wallet");
  await page.getByTestId("onboarding-restore-file").click();
  await restoreFile(page, "dumpwallet");
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
});

test("a phrase: only while it is taken as Dash Core's, in one place", async ({ page }) => {
  await open(page, "no-wallet");
  await page.getByTestId("onboarding-restore").click();
  await coreOnlyPhrase(page);
  await page.getByTestId("restore-advanced").click();
  await expect(page.getByTestId("restore-core-compat")).toBeChecked();
  await expect(notes(page)).toHaveCount(0);
  await page.getByTestId("restore-core-confirm").check();
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
  await expect(page.getByTestId("restore-also-in-core")).toBeVisible();
  await page.getByTestId("restore-core-confirm").uncheck();
  await expect(notes(page)).toHaveCount(0);

  await ordinaryPhrase(page);
  await expect(page.getByTestId("restore-core-compat")).not.toBeChecked();
  await expect(notes(page)).toHaveCount(0);
  await page.getByTestId("restore-core-compat").check();
  await expect(notes(page)).toHaveText([ALSO_IN_CORE]);
  await expect(page.getByTestId("restore-option-also-in-core")).toBeVisible();
  await page.getByTestId("restore-core-compat").uncheck();
  await expect(notes(page)).toHaveCount(0);
});
