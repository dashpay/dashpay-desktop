import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { codesOf, pageHas, TYPE } from "../pageText";
import { lockReported } from "../paymentAtLock";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";

// "Forgot passphrase" opened from Settings closes when the phone's app locks, with what was typed; opened from the lock screen it
// keeps it.

// These tests can't run with a recording.
test.use({ trace: "off" });

const PHRASE = "zebra wrestle yard wreck zone wrap zero write youth wrist young wrong";
const sheet = (page: Page) => page.getByTestId("forgot-passphrase");
const shown = (page: Page) =>
  page.evaluate(() => [document.body.innerText, document.documentElement.outerHTML, ...[...document.querySelectorAll<HTMLInputElement>("input, textarea")].map((el) => el.value)].join("\n"));

for (const [way, lock] of [
  ["Lock", (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }))],
  ["Auto-Lock, the app in the background", async (page: Page) => {
    await page.evaluate(() => {
      window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
      window.__dwFixture!.world.lock = { ...window.__dwFixture!.world.lock, state: "locked" };
    });
    await lockReported(page);
    await page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "presence", state: "front" }));
  }],
] as const)
  test(`opened from Settings: ${way} closes it, and it stays closed after the unlock`, async ({ page, browserName }) => {
    await openPhone(page, "funded", "light", "&unlock=passphrase");
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-forgot").tap();
    const field = page.getByTestId("forgot-phrase-input");
    await field.waitFor();
    await field.evaluate(TYPE, codesOf(PHRASE));
    await expect(field).toHaveValue(PHRASE);
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(true);
    const gone = (await field.elementHandle())!;
    await lock(page);
    await page.getByTestId("lock-field").waitFor();
    await expect(sheet(page)).toHaveCount(0);
    expect(await gone.evaluate((el) => (el as HTMLTextAreaElement).value)).toBe("");
    expect(await shown(page)).not.toContain(PHRASE);
    if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(false);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await page.getByTestId("lock-screen").waitFor({ state: "detached" });
    await expect(sheet(page)).toHaveCount(0);
  });

test("opened from the lock screen it keeps what is typed, also after the app was in the background", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await fromMore(page, "lock");
  await page.getByTestId("lock-forgot").tap();
  const field = page.getByTestId("forgot-phrase-input");
  await field.waitFor();
  await field.evaluate(TYPE, codesOf(PHRASE));
  await page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "presence", state: "away" }));
  await lockReported(page);
  await page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "presence", state: "front" }));
  await page.waitForTimeout(300);
  await expect(field).toHaveValue(PHRASE);
});
