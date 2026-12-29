import { expect, test, type Page } from "./base";
import { failOnResizeLoops } from "../resizeLoops";
import { fromMore, openPhone, settle } from "./phone";

failOnResizeLoops();

// Receive's request amount on a phone is the shared amount row: its placeholder follows the entry (a currency's
// "0.00" while fiat is typed), and a refused amount is said in one short line that never wraps and is never cut,
// at the narrowest phone and the largest text, in every shipped language.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const LANGS = ["en", "es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"] as const;

async function openRequest(page: Page, project: string, extra = "", unit?: "duffs") {
  await openPhone(page, "fiat-testnet-dashpay", "light", extra, os(project));
  if (unit) {
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-unit-row").tap();
    await page.getByTestId(`settings-unit-${unit}`).tap();
  }
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  await settle(page);
}

const keys = async (page: Page, s: string) => {
  for (const k of s) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};

test("in fiat, the request's empty amount shows the currency's placeholder, not the unit's", async ({ page }, info) => {
  // In duffs the unit's placeholder is "0"; a dollar's is "0.00".
  await openRequest(page, info.project.name, "", "duffs");
  const field = page.getByTestId("request-amount");
  await expect(field).toHaveAttribute("placeholder", "0");
  await page.getByTestId("request-amount-toggle").tap();
  await expect(field).toHaveAttribute("placeholder", "0.00");
});

for (const lang of LANGS)
  for (const [name, typed, fiat] of [
    ["zero", "0", false],
    ["past the money supply", "99999999999", false],
    ["too large to convert", "999999999999", true],
  ] as const)
    test(`${name} in ${lang} on a 360-wide phone at text size 1.3: one short line, whole, nothing moves`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width: 360, height: 740 });
      await openRequest(page, info.project.name, `&textScale=1.3${lang === "en" ? "" : `&lang=${lang}`}`);
      if (fiat) await page.getByTestId("request-amount-toggle").tap();
      const line = page.getByTestId("request-amount-line");
      const place = async () => {
        const b = (await line.boundingBox())!;
        return { top: b.y, height: b.height };
      };
      const before = await place();
      await keys(page, typed);
      const said = line.locator(".field-error");
      await expect(said).toBeVisible({ timeout: 15_000 });
      await settle(page);
      const m = await said.evaluate((el) => {
        const range = document.createRange();
        range.selectNodeContents(el);
        const half = parseFloat(getComputedStyle(el).fontSize) / 2;
        const bottoms = [...range.getClientRects()].filter((r) => r.width > 0).map((r) => r.bottom).sort((a, b) => a - b);
        return { lines: bottoms.filter((b, i) => i === 0 || b - bottoms[i - 1] > half).length, scrollWidth: el.scrollWidth, clientWidth: el.clientWidth, text: el.textContent };
      });
      expect(m.lines, `"${m.text}" on one line`).toBe(1);
      expect(m.scrollWidth, `"${m.text}" whole, nothing cut`).toBeLessThanOrEqual(m.clientWidth + 0.5);
      expect(await place(), "the line keeps its place and height").toEqual(before);
    });

for (const open of ["the request's form", "the created request's sheet"] as const)
  test(`${open} open while the window changes size: no ResizeObserver loop`, async ({ page }, info) => {
    test.slow();
    await page.addInitScript(() => void (navigator.share = async () => undefined));
    await page.setViewportSize({ width: 412, height: 800 });
    await openRequest(page, info.project.name);
    await keys(page, "1.5");
    await settle(page);
    if (open === "the created request's sheet") {
      await page.getByTestId("request-create").tap();
      await page.getByTestId("request-sheet").waitFor();
      await settle(page);
    }
    for (const [width, height] of [[360, 740], [412, 800], [375, 667], [390, 844], [360, 640]] as const) {
      await page.setViewportSize({ width, height });
      await settle(page);
    }
  });
