import { expect, test } from "./base";
import { LANGS } from "../languageFit";
import { expectCaptionWhole } from "../transferGap";
import { openPhone, settle } from "./phone";

// Under Transfer's From on a phone, the same caption: whole in every language, at the usual size and at 130 % (#3224).
const CASES = [
  ["transfer-max-held-user", 360, 740, ""], ["transfer-max-held-reserved", 360, 740, ""], ["transfer-max-arriving-locked", 360, 740, ""], ["coinjoin-held", 360, 740, ""],
  ["transfer-max-held-user", 360, 780, "&textScale=1.3"], ["transfer-max-held-reserved", 360, 780, "&textScale=1.3"], ["transfer-max-arriving-locked", 390, 844, "&textScale=1.3"],
] as const;
for (const [scenario, width, height, extra] of CASES)
  test(`the caption under From is whole in every language: ${scenario}, ${width}×${height}${extra ? " at text size 1.3" : ""}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width, height });
    await openPhone(page, scenario, "light", extra, info.project.name.startsWith("android") ? "android" : "ios");
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("transfer-from-gap").waitFor();
    await settle(page);
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      await expectCaptionWhole(page, lang);
    }
  });

// The tightest layout has no room for a second line: the caption is one line there, and a screen reader gets all of it.
test("in the tightest layout the caption stays, and From is described by the whole of it", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 780 });
  await openPhone(page, "coinjoin-held", "light", "&coinjoin=on&textScale=1.3&lang=ru", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("shortcut-transfer").tap();
  await settle(page);
  const caption = page.getByTestId("transfer-from-gap");
  await expect(caption).toBeVisible();
  await expect(caption).toHaveText("0.20 в ожидании");
  await expect(page.getByTestId("transfer-from")).toHaveAccessibleDescription("0.20 в ожидании");
});
