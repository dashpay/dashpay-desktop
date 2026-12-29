import { expectLanguagesFit } from "../languageFit";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// "When did you first use this wallet?" beside a restore's phrase holds its text in every shipped language, on a narrow
// phone at a large text size too.

const open = async (page: Page, project: string, extra = "") => {
  await openPhone(page, "no-wallet-mainnet", "light", extra, project.startsWith("android") ? "android" : "ios");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-first-used").waitFor();
};

for (const narrow of [false, true])
  test(`the question holds every language's text${narrow ? ", 360 wide at text size 1.3" : ""}`, async ({ page }, info) => {
    test.slow();
    if (narrow) await page.setViewportSize({ width: 360, height: 740 });
    await open(page, info.project.name, narrow ? "&textScale=1.3" : "");
    await settle(page);
    await expectLanguagesFit(page);
  });

test("its hint pushes Continue no further than a scroll, in the longest languages at a large text size", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await open(page, info.project.name, "&textScale=1.3");
  for (const lang of ["es", "fr", "pt-BR", "ru", "uk"]) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    const go = page.getByTestId("restore-finish");
    await go.scrollIntoViewIfNeeded();
    await expect(go, lang).toBeInViewport({ ratio: 1 });
  }
});
