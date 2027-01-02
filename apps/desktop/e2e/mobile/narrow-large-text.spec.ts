import { LANGS } from "../languageFit";
import { expect, test, type Page } from "./base";
import { horizontalOverflow, openPhone, settle } from "./phone";

// The narrowest phone at the largest text size, in every language: no page's headline, search field or tabs reach past the
// screen's edge.
const open = async (page: Page, route: "joinDashPay" | "marketplace" | "receive", project: string) => {
  await page.setViewportSize({ width: 320, height: 740 });
  await openPhone(page, "funded", "light", "&textScale=1.5", project.startsWith("android") ? "android" : "ios");
  await page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
  await page.getByTestId(`page-${route}`).waitFor();
};
const inEach = async (page: Page, check: (lang: string) => Promise<void>) => {
  for (const lang of ["en", ...LANGS]) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await settle(page);
    await check(lang);
  }
};

for (const route of ["joinDashPay", "marketplace"] as const)
  test(`${route}: nothing is wider than the screen`, async ({ page }, info) => {
    test.slow();
    await open(page, route, info.project.name);
    await inEach(page, async (lang) => expect(await horizontalOverflow(page), lang).toEqual([]));
  });

test("receive: every kind is whole on the screen, whichever is chosen", async ({ page }, info) => {
  test.slow();
  await open(page, "receive", info.project.name);
  const kinds = page.locator(".receive-selector > .segment");
  const count = await kinds.count();
  expect(count).toBeGreaterThan(1);
  for (let i = 0; i < count; i++) {
    await kinds.nth(i).tap();
    await expect(kinds.nth(i)).toHaveAttribute("aria-pressed", "true");
    await inEach(page, async (lang) => {
      const cut = await kinds.evaluateAll((all) => {
        const track = all[0].parentElement!.getBoundingClientRect();
        return all.filter((kind) => {
          const box = kind.getBoundingClientRect();
          return box.left < track.left - 0.5 || box.right > track.right + 0.5 || kind.scrollWidth > kind.clientWidth + 1;
        }).map((kind) => kind.textContent);
      });
      expect(cut, `${lang}, kind ${i + 1}`).toEqual([]);
      expect(await horizontalOverflow(page), `${lang}, kind ${i + 1}`).toEqual([]);
    });
  }
});
