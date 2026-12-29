import { expect, test, type Page, type TestInfo } from "./base";
import { THEMES, trackPageErrors, type Theme } from "../helpers";
import { TOKEN, TOKEN_READ_BUDGET_MS } from "../../src/fixture/tokens";
import { common } from "../../src/i18n/catalog/common";
import { tokens } from "../../src/i18n/catalog/tokens";
import { fromMore, openPhone, settle } from "./phone";

// Profile ▸ Tokens ▸ Add a token on a phone, when Platform is slow or never answers: the sheet
// closes while it checks and the late answer adds nothing; with no answer the check ends at the
// engine's bound with one short line and the primary works again; the sheet keeps its height
// throughout. `DW_SHOTS_DIR` writes each state's screenshot.

const shots = process.env.DW_SHOTS_DIR;

async function openAdd(page: Page, scenario: string, theme: Theme = "light", os: "ios" | "android" = "ios", extra = "") {
  await page.clock.install();
  const errors = trackPageErrors(page);
  await openPhone(page, scenario, theme, extra, os);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.getByTestId("tokens-add").tap();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await settle(page);
  return errors;
}

const sheetHeight = async (page: Page) => (await page.getByTestId("token-add-sheet").boundingBox())!.height;

async function shot(page: Page, info: TestInfo, theme: Theme, state: string) {
  if (!shots) return;
  await settle(page);
  await page.screenshot({ path: `${shots}/${info.project.name}-${theme}-${state}.png` });
}

test("Paste while it checks leaves that check: its late answer adds nothing", async ({ page }) => {
  await page.addInitScript((value) => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => value, writeText: async () => {} } });
  }, TOKEN.loyalty);
  const errors = await openAdd(page, "dashpay-tokens-slow");
  const submit = page.getByTestId("token-add-submit");
  await submit.tap();
  await expect(submit).toHaveText("Checking…");
  await page.getByTestId("token-add-paste").tap();
  await expect(page.getByTestId("token-add-input")).toHaveValue(TOKEN.loyalty);
  await expect(submit).toHaveText(tokens.addSheet.submit);

  await page.clock.runFor(10_500);
  await expect(page.getByTestId("token-add-sheet")).toBeVisible();
  await expect(page.getByTestId("toast")).toHaveCount(0);
  expect(await page.evaluate(() => Object.values(window.__dwFixture!.world.tokens!.added).flat())).not.toContain(TOKEN.unnamed);
  expect(errors).toEqual([]);
});

test("The close button closes the sheet while it checks, each time, and the late answers add nothing", async ({ page }) => {
  const errors = await openAdd(page, "dashpay-tokens-slow");
  const submit = page.getByTestId("token-add-submit");
  const close = page.getByTestId("token-add-sheet-header").locator(".sheet-close");
  await submit.tap();
  await expect(submit).toHaveText("Checking…");
  // A phone's footer has no Cancel: the header's × is it.
  await expect(page.getByTestId("token-add-cancel")).toBeHidden();
  await expect(close).toBeEnabled();
  await close.tap();
  await expect(page.getByTestId("token-add-sheet")).toHaveCount(0);

  await page.getByTestId("tokens-add").tap();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await submit.tap();
  await expect(submit).toHaveText("Checking…");
  await expect(close).toBeEnabled();
  await close.tap();
  await expect(page.getByTestId("token-add-sheet")).toHaveCount(0);

  // Platform answers both checks at 10 s: the token stays off the list, and nothing says it was added.
  await page.clock.runFor(10_500);
  await expect(page.getByTestId("toast")).toHaveCount(0);
  await expect(page.locator(`[data-testid=tokens-row][data-token="${TOKEN.unnamed}"]`)).toHaveCount(0);
  expect(await page.evaluate(() => Object.values(window.__dwFixture!.world.tokens!.added).flat())).not.toContain(TOKEN.unnamed);
  expect(errors).toEqual([]);
});

for (const theme of THEMES) {
  for (const os of ["ios", "android"] as const) {
    test(`${os} ${theme}: with no answer the check ends at the bound with one line, the primary works again, the height holds`, async ({ page }, info) => {
      const errors = await openAdd(page, "dashpay-tokens-no-answer", theme, os);
      const submit = page.getByTestId("token-add-submit");
      const problem = page.getByTestId("token-add-problem");
      const idle = await sheetHeight(page);
      await shot(page, info, theme, `${os}-idle`);

      await submit.tap();
      await expect(submit).toHaveText("Checking…");
      await expect(submit).toBeDisabled();
      expect(await sheetHeight(page)).toBe(idle);
      await shot(page, info, theme, `${os}-checking`);

      await page.clock.runFor(TOKEN_READ_BUDGET_MS - 1_000);
      await expect(submit).toHaveText("Checking…");
      await page.clock.runFor(1_000);
      await expect(problem).toHaveText("That took too long. Try again.");
      await expect(submit).toHaveText("Add token");
      await expect(submit).toBeEnabled();
      expect(await sheetHeight(page)).toBe(idle);
      await shot(page, info, theme, `${os}-no-answer`);

      await submit.tap();
      await expect(submit).toHaveText("Checking…");
      await expect(problem).toHaveText("");
      expect(errors).toEqual([]);
    });
  }
}

/** Every line the add sheet's problem slot can show, from the catalog: plurals in each form. */
const PROBLEMS = [...Object.values(tokens.addSheet.problems), common.tookTooLong].flatMap((line) =>
  typeof line === "string" ? [line] : Object.values(line).map((form) => form.replace("{count}", "50")),
);

for (const [size, width, height] of [["390", 390, 844], ["360", 360, 740], ["SE", 375, 667]] as const)
  for (const scale of ["1", "1.3"])
    test(`${size} at ${scale}× text: the sheet's box is the same idle, checking and with every problem line`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      const errors = await openAdd(page, "dashpay-tokens-no-answer", "light", "ios", `&textScale=${scale}`);
      const box = async () => {
        await settle(page);
        return page.getByTestId("token-add-sheet").boundingBox();
      };
      const idle = await box();
      const submit = page.getByTestId("token-add-submit");
      await submit.tap();
      await expect(submit).toHaveText("Checking…");
      expect(await box()).toEqual(idle);
      await page.clock.runFor(TOKEN_READ_BUDGET_MS);
      await expect(page.getByTestId("token-add-problem")).toHaveText(common.tookTooLong);
      expect(await box()).toEqual(idle);
      const slot = page.getByTestId("token-add-problem");
      for (const line of PROBLEMS) {
        await slot.evaluate((el, line) => (el.textContent = line), line);
        expect(await box(), line).toEqual(idle);
      }
      expect(errors).toEqual([]);
    });
