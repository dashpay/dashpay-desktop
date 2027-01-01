import { LANGS } from "../languageFit";
import { expect, test } from "./base";
import { fromMore, horizontalOverflow, openPhone, settle, tab } from "./phone";

// A row that opens something keeps its arrow beside its name, at the end of the row, however long the name's longest word:
// never on a line of its own under the icon, and never past the row's edge.
for (const shown of ["more", "general", "security", "wallets", "coinjoin", "backups", "advanced"])
  test(`${shown === "more" ? "More" : `Settings ▸ ${shown}`}: every arrow stays beside its name at the largest text size`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 320, height: 740 });
    await openPhone(page, "funded", "light", "&textScale=1.5", info.project.name.startsWith("android") ? "android" : "ios");
    if (shown === "more") await tab(page, "more");
    else await fromMore(page, `settings-${shown}`);
    const rows = page.locator("main .ph-item:has(> .ph-item-chevron)");
    await expect(rows.first()).toBeVisible();
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      const astray = () =>
        rows.evaluateAll((all) =>
          (all as HTMLElement[]).flatMap((row) => {
            const box = row.getBoundingClientRect();
            if (box.width === 0) return [];
            const arrow = row.querySelector(":scope > .ph-item-chevron")!.getBoundingClientRect();
            const name = row.querySelector(":scope > .ph-item-title")!.getBoundingClientRect();
            const s = getComputedStyle(row);
            const middle = (arrow.top + arrow.bottom) / 2;
            const left = s.direction === "rtl" ? arrow.left - box.left : box.right - arrow.right;
            const kept = middle > name.top && middle < name.bottom && Math.abs(left - parseFloat(s.paddingInlineEnd)) <= 1;
            return kept && Number(row.style.getPropertyValue("--name-fit") || 1) >= 0.85 ? [] : [`${row.textContent!.slice(0, 40)}: ${left.toFixed(1)} from the end`];
          }),
        );
      await expect.poll(astray, { message: lang }).toEqual([]);
      expect(await horizontalOverflow(page), lang).toEqual([]);
    }
  });
