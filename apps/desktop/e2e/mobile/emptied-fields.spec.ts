import { codesOf, pageHas, TYPE } from "../pageText";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// Fields for a recovery phrase or a key are emptied when the app locks.

const PHRASE = "zebra wrestle yard wreck zone wrap zero write youth wrist young wrong";
const lock = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));

const restore = async (page: Page) => {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "addWallet" }));
  await page.getByTestId("onboarding-restore").tap();
};

for (const [name, field, open] of [
  ["Add wallet's recovery phrase", "restore-input", restore],
  ["a PSBT", "psbt-paste", (page: Page) => fromMore(page, "tools-psbt")],
] as const)
  test(`${name}: the field is emptied when the app locks`, async ({ page, browserName }) => {
    await openPhone(page, "funded", "light", "&unlock=pin-nobio");
    await open(page);
    const at = page.getByTestId(field);
    await at.evaluate(TYPE, codesOf(PHRASE));
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(true);
    const gone = (await at.elementHandle())!;
    await lock(page);
    await page.getByTestId("lock-screen").waitFor();
    expect(await gone.evaluate((el) => (el as HTMLTextAreaElement).value)).toBe("");
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(false);
  });

test("a Paste while the app is locked fills nothing", async ({ page, browserName }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pasteButton=1");
  await restore(page);
  await page.getByTestId("restore-paste").waitFor();
  const paste = (text: string) => page.evaluate((codes) => window.__dwFixture!.shellEvent({ kind: "pasted", text: String.fromCharCode(...codes) }), codesOf(text));
  const open = PHRASE.split(" ").reverse().join(" ");
  await paste(open);
  await expect(page.getByTestId("restore-input")).toHaveValue(open);
  await lock(page);
  await page.getByTestId("lock-screen").waitFor();
  await paste(PHRASE);
  expect(await page.locator("input, textarea").evaluateAll((els) => els.map((el) => (el as HTMLInputElement).value).join(""))).not.toContain(PHRASE);
  if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(false);
});

for (const [name, row, field] of [["a PSBT", "tools-psbt", "psbt-paste"], ["the console's line", "tools-console", "console-line"]] as const) {
  test(`another tab in between leaves ${name} as it was typed`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&unlock=pin-nobio");
    await fromMore(page, row);
    const at = page.getByTestId(field);
    await at.fill("half typed");
    await at.evaluate((el) => (el as HTMLInputElement).setSelectionRange(5, 5));
    await tab(page, "activity");
    await page.getByTestId("tx-list").waitFor();
    await fromMore(page, row);
    await expect(at).toHaveValue("half typed");
    await at.focus();
    await page.keyboard.type("-");
    await expect(at).toHaveValue("half -typed");
  });

  test(`${name} on another tab is emptied when the app locks, and is empty there after the unlock`, async ({ page, browserName }) => {
    await openPhone(page, "funded", "light", "&unlock=pin-nobio");
    await fromMore(page, row);
    const at = page.getByTestId(field);
    await at.evaluate(TYPE, codesOf(PHRASE));
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(true);
    const gone = (await at.elementHandle())!;
    await tab(page, "activity");
    await page.getByTestId("tx-list").waitFor();
    await lock(page);
    await page.getByTestId("lock-screen").waitFor();
    expect(await gone.evaluate((el) => (el as HTMLInputElement).value)).toBe("");
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(false);
    await enterPin(page, "lock-pin", PIN);
    await page.getByTestId("lock-screen").waitFor({ state: "detached" });
    await fromMore(page, row);
    await expect(at).toHaveValue("");
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(false);
  });
}
