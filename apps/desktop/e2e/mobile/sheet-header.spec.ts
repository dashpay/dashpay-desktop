import { expect, test, type Page } from "./base";
import { fixtureUrl } from "../helpers";
import { fromMore, openActivity, openPhone, settle } from "./phone";
import { osOf } from "./sheetGeometry";

// A phone sheet's header: 52 tall with a one-line title centred on the ×, as the OS sheets draw it. A
// title of two lines grows it, its words kept under the grabber's band.

/** The header as drawn: its height, the title's lines, how far the title's line box is off the ×'s
 * centre, and how far the title's words (text ranges) stay under the grabber's band. */
const headerFit = (page: Page, testId: string) =>
  page.getByTestId(`${testId}-header`).evaluate((h) => {
    const top = h.getBoundingClientRect().top;
    const grabber = getComputedStyle(h, "::before");
    const band = top + Number.parseFloat(grabber.top) + Number.parseFloat(grabber.height);
    const title = h.querySelector<HTMLElement>(".sheet-title")!;
    const s = getComputedStyle(title);
    const box = title.getBoundingClientRect();
    const inner = { top: box.top + Number.parseFloat(s.paddingTop), bottom: box.bottom - Number.parseFloat(s.paddingBottom) };
    const range = document.createRange();
    range.selectNodeContents(title);
    const words = [...range.getClientRects()].filter((r) => r.width > 1 && r.height > 1);
    const close = h.querySelector(".sheet-close")!.getBoundingClientRect();
    return {
      height: h.getBoundingClientRect().height,
      lines: Math.round((inner.bottom - inner.top) / Number.parseFloat(s.lineHeight)),
      offCentre: Math.abs((inner.top + inner.bottom) / 2 - (close.top + close.bottom) / 2),
      clear: Math.min(...words.map((r) => r.top)) - band,
    };
  });

const ONE_LINE: [string, (page: Page) => Promise<void>][] = [
  ["balance-info-sheet", (page) => page.getByTestId("breakdown-shielded").tap()],
  ["tx-detail", async (page) => (await openActivity(page), await page.locator("[data-txid]").first().tap())],
  ["tx-filter-sheet", async (page) => (await openActivity(page), await page.getByTestId("tx-filter-open").tap())],
  ["settings-theme-row-sheet", async (page) => (await fromMore(page, "settings-general"), await page.getByTestId("settings-theme-row").tap())],
  ["settings-auto-lock-sheet", async (page) => (await fromMore(page, "settings-security"), await page.getByTestId("settings-auto-lock").tap())],
];

for (const textScale of ["1", "1.3"])
  for (const [testId, open] of ONE_LINE)
    test(`a one-line sheet header is 52 tall with its title centred on the × (${testId}, text scale ${textScale})`, async ({ page }, info) => {
      await openPhone(page, "funded", "light", `&textScale=${textScale}`, osOf(info));
      await page.getByTestId("hero").waitFor();
      await open(page);
      await page.getByTestId(testId).waitFor();
      await settle(page);
      const fit = await headerFit(page, testId);
      expect(fit.lines, JSON.stringify(fit)).toBe(1);
      expect(fit.clear, JSON.stringify(fit)).toBeGreaterThan(0);
      if (osOf(info) === "ios") {
        expect(fit.height, JSON.stringify(fit)).toBe(52);
        expect(fit.offCentre, JSON.stringify(fit)).toBeLessThanOrEqual(0.5);
      }
    });

const TWO_LINE: [string, string, (page: Page) => Promise<void>][] = [
  // A restored wallet waiting to sync: Home's notice opens it.
  ["restored-banner-sheet", "restored-waiting-core", (page) => page.getByTestId("restored-banner-open").tap()],
  // The refused-open screen's Restore earlier data asks first.
  ["restore-confirm", "funded", (page) => page.getByTestId("store-refused-button-storeUpgrade.refused.restore").tap()],
];

for (const width of [390, 375])
  for (const textScale of ["1", "1.3"])
    for (const [testId, scenario, open] of TWO_LINE)
      test(`a sheet title of two lines keeps its words under the grabber (${testId}, ${width} wide, text scale ${textScale})`, async ({ page }, info) => {
        await page.setViewportSize({ width, height: 800 });
        const refused = testId === "restore-confirm" ? "&openRefused=refusedRestore&restoreAvailable=yes" : "";
        await page.goto(fixtureUrl(scenario, "light", `&device=${osOf(info)}&textScale=${textScale}${refused}`));
        await open(page);
        await page.getByTestId(testId).waitFor();
        await settle(page);
        const fit = await headerFit(page, testId);
        expect(fit.lines, JSON.stringify(fit)).toBeGreaterThanOrEqual(2);
        expect(fit.clear, JSON.stringify(fit)).toBeGreaterThan(0);
        if (osOf(info) === "ios") expect(fit.height, JSON.stringify(fit)).toBeGreaterThan(52);
      });
