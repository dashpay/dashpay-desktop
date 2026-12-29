import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Send from Shielded or from the Platform balance on a phone says a refused amount on the amount row's one line, as
// a send from the Dash wallet does: a short line that never wraps and is never cut, at the narrowest phone and the
// largest text, in every shipped language; what else there is to say goes under Options.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const LANGS = ["en", "es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"] as const;

async function openFrom(page: Page, project: string, source: "shielded" | "platform", lang: string) {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", `&textScale=1.3${lang === "en" ? "" : `&lang=${lang}`}`, os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId(`pay-from-${source}`).tap();
  await settle(page);
  const close = page.locator('.sheet:not(:has([data-testid="pay-amount"])) .sheet-close').last();
  if (await close.count()) await close.tap().catch(() => undefined);
  await settle(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await settle(page);
}

async function oneLine(page: Page) {
  const said = page.locator(".pay-amount-row .field-error");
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
}

for (const lang of LANGS) {
  for (const source of ["shielded", "platform"] as const)
    test(`from ${source}, an amount past the money supply in ${lang} on a 360-wide phone at text size 1.3: one short line, whole`, async ({ page }, info) => {
      test.slow();
      await openFrom(page, info.project.name, source, lang);
      for (const k of "99999999999") await page.getByTestId(`amount-key-${k}`).tap();
      await oneLine(page);
      // Send's short line: the unit, never the full sentence's example.
      const said = page.locator(".pay-amount-row .field-error");
      if (lang === "en") await expect(said).toHaveText("Enter an amount in tDASH");
      else await expect(said).not.toContainText("0.25");
    });

  test(`from Shielded, Max refused in ${lang} on a 360-wide phone at text size 1.3: one short line, whole; the reason under Options`, async ({ page }, info) => {
    test.slow();
    await openFrom(page, info.project.name, "shielded", lang);
    await page.evaluate(() => {
      window.__dwFixture!.fail("send_route_quote" as never, "none");
      window.__dwFixture!.fail("shielded_send_quote" as never, "none");
    });
    await page.getByTestId("pay-max").tap();
    await oneLine(page);
    if (lang === "en") await expect(page.locator(".pay-amount-row .field-error")).toHaveText("Max can't be sent");
    await expect(page.getByTestId("pay-amount-notice")).toBeVisible();
    await expect(page.getByTestId("pay-amount-notice")).not.toHaveText("");
  });
}
