import { expect, test, type Page } from "./base";
import { ALSO_IN_CORE, coreOnlyPhrase, exported, exportsAs, notes, ONLY_THESE_KEYS, openExport, ordinaryPhrase, places } from "../alsoInCore";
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
    await expect(page.getByTestId(place.note)).toHaveText(place.says ?? ALSO_IN_CORE);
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

test("an export for Dash Core on a phone: each format has its own note, also once it is done", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await fromMore(page, "settings-advanced");
  await openExport(page);
  for (const [format, says] of [["dumpwallet", ONLY_THESE_KEYS], ["descriptors", ALSO_IN_CORE], ["dumpwallet", ONLY_THESE_KEYS]] as const) {
    await exportsAs(page, format);
    expect(await notes(page).allTextContents(), format).toEqual([says]);
  }
  await exported(page, withPin);
  await expect(notes(page)).toHaveText([ONLY_THESE_KEYS]);
});

test("the export's formats at the largest text size: all three whole, none beside the sheet", async ({ page }, info) => {
  test.slow();
  for (const width of [320, 360]) {
    await page.setViewportSize({ width, height: 740 });
    await openPhone(page, "funded", "light", "&textScale=1.5", os(info.project.name));
    await fromMore(page, "settings-advanced");
    await openExport(page);
    for (const lang of ["en", "de", "fr", "ru"]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      for (const format of ["dumpwallet", "walletdat"] as const) {
        await exportsAs(page, format);
        await settle(page);
        const wide = await page.getByTestId("settings-export-sheet").evaluate((sheet) =>
          [sheet.querySelector(".sheet-body")!, ...sheet.querySelectorAll(".segment")].filter((el) => el.scrollWidth > el.clientWidth).map((el) => `${el.className} ${el.textContent!.slice(0, 20)}`),
        );
        expect(wide, `${lang} ${width} ${format}`).toEqual([]);
      }
    }
  }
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
