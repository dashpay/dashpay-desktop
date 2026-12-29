import { expect, test, type Page } from "./base";
import { PREFIX_END_PHRASE, SPANISH_PHRASE } from "../../src/fixture/vault";
import { openPhone } from "./phone";

// Restore with a hardware keyboard on a phone: Tab completes a word only when the screen offers one.
// A finished phrase draws no suggestions here, so Tab leaves its text exactly as typed and moves on.

async function restoreWith(page: Page, text: string) {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-restore").tap();
  const input = page.getByTestId("restore-input");
  await input.fill(text);
  await input.focus();
  return input;
}

const fieldFocused = (page: Page) => page.getByTestId("restore-input").evaluate((el) => el === document.activeElement);

for (const [name, phrase] of [["English, ending in a word that starts others", PREFIX_END_PHRASE], ["Spanish, ending in a word that starts an English one", SPANISH_PHRASE]] as const)
  test(`a valid phrase (${name}): Tab leaves its text as typed and moves on`, async ({ page }) => {
    const input = await restoreWith(page, phrase);
    await expect(page.getByTestId("restore-valid")).toHaveCount(1);
    await expect(page.getByTestId("restore-suggestion")).toHaveCount(0);
    await page.keyboard.press("Tab");
    await expect.poll(() => fieldFocused(page)).toBe(false);
    expect(await input.inputValue()).toBe(phrase);
    await expect(page.getByTestId("restore-valid")).toHaveCount(1);
    await expect(page.getByTestId("restore-finish")).toBeEnabled();
  });

test("a word still being typed: Tab completes the first suggestion, as the chips offer", async ({ page }) => {
  const input = await restoreWith(page, "address army metal bo");
  await expect(page.getByTestId("restore-suggestion").first()).toHaveText("board");
  await page.keyboard.press("Tab");
  await expect(input).toHaveValue("address army metal board ");
  expect(await fieldFocused(page)).toBe(true);
});
