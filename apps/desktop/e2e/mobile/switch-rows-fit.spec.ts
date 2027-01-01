import { LANGS } from "../languageFit";
import { expect, test } from "./base";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// A switch or a stepper keeps its place at the end of its row: a name with a long word breaks, and no page of Settings
// moves sideways, on the narrowest phone at the largest text size, in every language.

for (const tab of ["general", "security", "wallets", "coinjoin", "backups", "advanced"])
  test(`Settings ▸ ${tab}: every switch and stepper stays in its row at the largest text size`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 320, height: 740 });
    await openPhone(page, "funded", "light", "&textScale=1.5", info.project.name.startsWith("android") ? "android" : "ios");
    await fromMore(page, `settings-${tab}`);
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      expect(await horizontalOverflow(page), lang).toEqual([]);
      const out = await page.locator("main .checkbox-row, main .stepper-row").evaluateAll((rows) =>
        rows.flatMap((row) => {
          const r = row.getBoundingClientRect();
          return [...row.children].filter((el) => {
            const b = el.getBoundingClientRect();
            return b.left < r.left - 1 || b.right > r.right + 1 || el.scrollWidth > el.clientWidth + 1;
          }).map((el) => `${row.textContent!.slice(0, 40)}: ${el.className || el.tagName}`);
        }),
      );
      expect(out, lang).toEqual([]);
    }
  });
