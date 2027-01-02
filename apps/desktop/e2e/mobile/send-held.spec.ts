import { sendFromDash } from "../helpers";
import { LANGS } from "../languageFit";
import { HELD, setCore, shot } from "../sendHeld";
import { expect, test, type Page } from "./base";
import { PAYEE } from "../wallet";
import { horizontalOverflow, openPhone, settle } from "./phone";

// Part of the Dash wallet is held until its payment confirms: on a phone From's row names it under the Dash wallet's
// figure, and an amount that is too much says under Options where the rest is.
const open = async (page: Page, project: string, extra = "", theme: "light" | "dark" = "light") => {
  await openPhone(page, "pending-unproven", theme, extra, project.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(PAYEE);
};
const caption = (page: Page) => page.getByTestId("pay-from-fold").getByTestId("pay-from-core-detail");
const type = async (page: Page, amount: string) => {
  await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await settle(page);
};

for (const theme of ["light", "dark"] as const)
  test(`From names the held part, and too much says where the rest is (${theme})`, async ({ page }, info) => {
    await open(page, info.project.name, "", theme);
    await type(page, "32");
    await expect(page.locator(".pay-amount-row .field-error")).toHaveText("More than you can send");
    const notice = page.getByTestId("pay-amount-notice");
    await expect(notice).toHaveText(/^You can send up to 31[.]44\d* tDASH now[.] The rest: 0[.]20 pending · 0[.]7499 held · 0[.]40 tDASH in Platform balance[.]$/);
    await shot(page, `${info.project.name}-any-too-much-${theme}`);
    await page.getByTestId("pay-amount").fill("");
    await sendFromDash(page);
    await expect(caption(page)).toHaveText("0.20 pending · 0.7499 held");
    await type(page, "1");
    await shot(page, `${info.project.name}-dash-${theme}`);
    await type(page, "30.9");
    await expect(page.locator(".pay-amount-row .field-error")).toHaveText("More than you can send");
    await expect(notice).toHaveText(/^You can send up to 30[.]19\d* tDASH now[.] The rest: 0[.]20 pending · 0[.]7499 held[.]$/);
    await shot(page, `${info.project.name}-dash-too-much-${theme}`);
    expect(await horizontalOverflow(page)).toEqual([]);
  });

for (const [width, height, scale] of [[360, 740, "1"], [360, 780, "1.3"]] as const)
  test(`From's caption and the sentence are whole in every language, and a caption of one line moves nothing as the held part comes: ${width}×${height} at text size ${scale}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width, height });
    await open(page, info.project.name, `&textScale=${scale}`);
    await sendFromDash(page);
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await type(page, "");
      const row = page.getByTestId("pay-from-fold");
      await setCore(page, { withheld: 0 });
      await expect(caption(page)).not.toContainText(HELD.slice(2));
      await settle(page);
      const before = (await row.boundingBox())!;
      await setCore(page, { withheld: 74_999_774 });
      await expect(caption(page)).toContainText(/7499|٧٤٩٩|۷۴۹۹/);
      await settle(page);
      const after = (await row.boundingBox())!;
      const lines = await caption(page).evaluate((e) => Math.round(e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight)));
      expect(lines, `${lang}: at most two lines`).toBeLessThanOrEqual(2);
      const broken = await caption(page).locator("span").evaluateAll((parts) => parts.filter((p) => p.getBoundingClientRect().height > 1.5 * parseFloat(getComputedStyle(p).lineHeight)).map((p) => p.textContent));
      expect(broken, `${lang}: each part stays on one line`).toEqual([]);
      expect(Math.abs(after.y - before.y), `${lang}: From stays where it is`).toBeLessThanOrEqual(0.5);
      if (lines === 1) expect(Math.abs(after.height - before.height), `${lang}: and as high`).toBeLessThanOrEqual(0.5);
      if (lang === "en") expect(lines, "one line in English").toBe(1);
      expect(await caption(page).evaluate((e) => e.scrollWidth - e.clientWidth), `${lang}: the caption is whole: ${await caption(page).innerText()}`).toBeLessThanOrEqual(1);
      await type(page, "30.9");
      await expect(page.getByTestId("pay-amount-notice")).toContainText(/7499|٧٤٩٩|۷۴۹۹/);
      expect(await horizontalOverflow(page), lang).toEqual([]);
      if (["de", "ru"].includes(lang)) await shot(page, `${info.project.name}-${width}-${scale}-${lang}`);
    }
  });
