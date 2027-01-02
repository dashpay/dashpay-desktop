import { expect, test, type Page } from "@playwright/test";
import { LANGS } from "./languageFit";
import { fixtureUrl, openTransfer } from "./helpers";
import { expectCaptionWhole } from "./transferGap";

// Under Transfer's From: what of the Dash wallet can't be moved now, whole in every language (#3224).
const top = async (page: Page, id: string) => (await page.getByTestId(id).boundingBox())!.y;

for (const scenario of ["transfer-max-held-user", "transfer-max-held-reserved", "transfer-max-arriving-locked"])
  test(`the caption under From is whole in every language, and nothing moves as From changes (${scenario})`, async ({ page }) => {
    test.slow();
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("hero").waitFor();
    await openTransfer(page, "coreToShielded");
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await expectCaptionWhole(page, lang);
      // Nothing to move from the Dash wallet there: From can't be swapped back to it.
      if (scenario === "transfer-max-arriving-locked") continue;
      const before = await top(page, "transfer-amount");
      await page.getByTestId("transfer-swap").click();
      await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToCore");
      expect(await top(page, "transfer-amount"), lang).toBe(before);
      await page.getByTestId("transfer-swap").click();
      await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
    }
  });
