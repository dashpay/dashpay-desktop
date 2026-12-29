import { expect, test, type Page } from "@playwright/test";
import { PREFIX_END_PHRASE, SPANISH_PHRASE } from "../src/fixture/vault";
import { fixtureUrl } from "./helpers";

// Restore's Tab in the window (issue 2449): once a phrase is valid, neither compact nor wide
// windows draw suggestion chips, so Tab moves on and leaves the text as typed; while a word is
// still being typed, Tab completes the first suggestion.

async function restoreWith(page: Page, text: string) {
  await page.goto(fixtureUrl("no-wallet", "light"));
  await page.getByTestId("onboarding-restore").click();
  const input = page.getByTestId("restore-input");
  await input.fill(text);
  await input.focus();
  return input;
}

const fieldFocused = (page: Page) => page.getByTestId("restore-input").evaluate((el) => el === document.activeElement);

test.describe("a narrow window", () => {
  test.beforeEach(async ({ page }) => page.setViewportSize({ width: 600, height: 900 }));

  for (const phrase of [PREFIX_END_PHRASE, SPANISH_PHRASE])
    test(`a valid phrase ending "${phrase.split(" ").at(-1)}": Tab leaves its text as typed and moves on`, async ({ page }) => {
      const input = await restoreWith(page, phrase);
      await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
      await expect(page.getByTestId("restore-valid")).toHaveCount(1);
      await expect(page.getByTestId("restore-suggestion")).toHaveCount(0);
      await page.keyboard.press("Tab");
      await expect.poll(() => fieldFocused(page)).toBe(false);
      expect(await input.inputValue()).toBe(phrase);
      await expect(page.getByTestId("restore-finish")).toBeEnabled();
    });

  test("a word still being typed: Tab completes the first suggestion", async ({ page }) => {
    const input = await restoreWith(page, "address army metal bo");
    await page.keyboard.press("Tab");
    await expect(input).toHaveValue("address army metal board ");
  });
});

test.describe("a wide window", () => {
  for (const phrase of [PREFIX_END_PHRASE, SPANISH_PHRASE])
    test(`a valid phrase ending "${phrase.split(" ").at(-1)}": no suggestions and Tab leaves its text as typed`, async ({ page }) => {
      const input = await restoreWith(page, phrase);
      await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
      await expect(page.getByTestId("restore-valid")).toHaveCount(1);
      await expect(page.getByTestId("restore-suggestion")).toHaveCount(0);
      await page.keyboard.press("Tab");
      await expect.poll(() => fieldFocused(page)).toBe(false);
      expect(await input.inputValue()).toBe(phrase);
      await expect(page.getByTestId("restore-finish")).toBeEnabled();
    });

  test("a word still being typed: Tab completes the first suggestion", async ({ page }) => {
    const input = await restoreWith(page, "address army metal bo");
    await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
    await expect(page.getByTestId("restore-suggestion").first()).toHaveText("board");
    await page.keyboard.press("Tab");
    await expect(input).toHaveValue("address army metal board ");
  });
});
