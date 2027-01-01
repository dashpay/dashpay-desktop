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

test("the export's formats grow with the text, whole and in the sheet, and a choice moves none of them", async ({ page }, info) => {
  test.slow();
  const target = os(info.project.name) === "android" ? 48 : 44;
  for (const width of [320, 360])
    for (const scale of [1, 1.5]) {
      await page.setViewportSize({ width, height: 740 });
      await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
      await fromMore(page, "settings-advanced");
      await openExport(page);
      for (const lang of ["en", "de", "fr", "ru"]) {
        await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        const look = async (format: "dumpwallet" | "walletdat") => {
          await exportsAs(page, format);
          await settle(page);
          return page.getByTestId("settings-export-sheet").evaluate((sheet) => {
            const body = sheet.querySelector(".sheet-body")!;
            const group = sheet.querySelector(".core-export-formats")!.getBoundingClientRect();
            return {
              wide: body.scrollWidth > body.clientWidth,
              names: [...sheet.querySelectorAll(".segment")].map((el) => {
                const r = el.getBoundingClientRect();
                return {
                  size: parseFloat(getComputedStyle(el).fontSize),
                  height: r.height,
                  whole: el.scrollWidth <= el.clientWidth && r.left >= group.left && r.right <= group.right && r.bottom <= group.bottom,
                  at: [Math.round(r.left - group.left), Math.round(r.top - group.top)],
                };
              }),
            };
          });
        };
        const where = `${lang} ${width} x${scale}`;
        const [one, other] = [await look("dumpwallet"), await look("walletdat")];
        for (const { wide, names } of [one, other]) {
          expect(wide, where).toBe(false);
          expect(names, where).toHaveLength(3);
          for (const n of names) {
            expect(n.whole, where).toBe(true);
            expect(n.size, where).toBeCloseTo(13 * scale, 1);
            expect(n.height, where).toBeGreaterThanOrEqual(target - 0.5);
          }
        }
        expect(other.names.map((n) => n.at), where).toEqual(one.names.map((n) => n.at));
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
