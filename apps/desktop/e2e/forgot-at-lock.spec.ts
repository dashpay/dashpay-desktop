import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { MAIN_PHRASE } from "../src/fixture/vault";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { codesOf, pageHolds, TYPE } from "./pageText";
import { lockReported } from "./paymentAtLock";

// "Forgot passphrase" opened from Settings closes when the app locks, with what was typed; opened from the lock screen it
// keeps it.

// These tests can't run with a recording.
test.use({ trace: "off" });

const NEW = "brand new zebra passphrase";
const EXTRA = "extra yard word";
/** A phrase the fixture knows nothing of, so it is in the page only while it is typed there. */
const PHRASE = "zebra wrestle yard wreck zone wrap zero write youth wrist young wrong";
/** The wallet's own, typed as the fixture does not hold it. */
const OWN = MAIN_PHRASE.toUpperCase();
const sheet = (page: Page) => page.getByTestId("forgot-passphrase");
const command = (page: Page, c: unknown) => page.evaluate((c) => window.__dwFixture!.shellCommand(c as never), c);
const shown = (page: Page) =>
  page.evaluate(() => [document.body.innerText, document.documentElement.outerHTML, ...[...document.querySelectorAll<HTMLInputElement>("input, textarea")].map((el) => el.value)].join("\n"));

async function openWallet(page: Page) {
  await page.goto(fixtureUrl("locked", "light"));
  await unlock(page);
}
async function unlock(page: Page) {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
}
async function openFromSettings(page: Page) {
  await command(page, { kind: "navigate", route: "settings" });
  await page.getByTestId("settings-tabs-security").click();
  await page.getByTestId("settings-forgot").click();
  await page.getByTestId("forgot-phrase-input").waitFor();
}
const typePhrase = async (page: Page, phrase = PHRASE) => {
  await page.getByTestId("forgot-phrase-input").evaluate(TYPE, codesOf(phrase));
  await page.getByTestId("forgot-bip39").evaluate(TYPE, codesOf(EXTRA));
};
const typePassphrase = async (page: Page) => {
  await typePhrase(page, OWN);
  await page.getByTestId("forgot-continue").click();
  await page.getByTestId("forgot-new-new").evaluate(TYPE, codesOf(NEW));
  await page.getByTestId("forgot-new-repeat").evaluate(TYPE, codesOf(NEW));
};

const LOCKS: [string, (page: Page) => Promise<unknown>][] = [
  ["the menu", (page) => command(page, { kind: "lock" })],
  ["the shortcut", (page) => page.keyboard.press("Control+l")],
  ["Auto-Lock", (page) => page.clock.runFor(61_000)],
  ["a lock of its own", async (page) => {
    await page.evaluate(() => void (window.__dwFixture!.world.lock = { ...window.__dwFixture!.world.lock, state: "locked" }));
    await lockReported(page);
  }],
];
for (const [way, lock] of LOCKS)
  for (const [step, type, texts] of [["the recovery phrase", typePhrase, [PHRASE, EXTRA]], ["the new passphrase", typePassphrase, [OWN, EXTRA, NEW]]] as const)
    test(`opened from Settings, at ${step}: ${way} closes it, and it stays closed after the unlock`, async ({ page, browserName }) => {
      const errors = trackPageErrors(page);
      if (way === "Auto-Lock") await page.clock.install();
      await openWallet(page);
      if (way === "Auto-Lock") {
        await command(page, { kind: "navigate", route: "settings" });
        await page.getByTestId("settings-tabs-security").click();
        await page.getByTestId("settings-auto-lock").selectOption("60");
      }
      await openFromSettings(page);
      await type(page);
      const fields = await sheet(page).locator("input, textarea").elementHandles();
      expect(fields.length).toBeGreaterThan(1);
      if (browserName === "chromium") expect(await pageHolds(page, texts), "the text in the page").toEqual(texts);
      await lock(page);
      await page.getByTestId("lock-field").waitFor();
      await expect(sheet(page)).toHaveCount(0);
      for (const field of fields) expect(await field.evaluate((el) => (el as HTMLInputElement).value)).toBe("");
      const left = await shown(page);
      for (const text of texts) expect(left).not.toContain(text);
      if (browserName === "chromium") expect(await pageHolds(page, texts), "the text in the page").toEqual([]);
      await unlock(page);
      await expect(page.getByTestId("settings-forgot")).toBeVisible();
      await expect(sheet(page)).toHaveCount(0);
      expect(errors).toEqual([]);
    });

test("opened from the lock screen it keeps what is typed when the app hears of the lock again", async ({ page }) => {
  await page.goto(fixtureUrl("locked", "light"));
  await page.getByTestId("lock-forgot").click();
  await page.getByTestId("forgot-phrase-input").waitFor();
  await typePhrase(page);
  await lockReported(page);
  await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
  await expect(page.getByTestId("forgot-phrase-input")).toHaveValue(PHRASE);
  await expect(page.getByTestId("forgot-bip39")).toHaveValue(EXTRA);
});

for (const [end, says] of [["works", "Your passphrase was reset."], ["fails", null]] as const)
  test(`a recovery under way when the app locks runs to its end, and the sheet says that it ${end}`, async ({ page }) => {
    await openWallet(page);
    await openFromSettings(page);
    await typePassphrase(page);
    // The engine is at it, and has not replaced anything yet.
    const run = await page.evaluateHandle((end) => {
      const f = window.__dwFixture!;
      if (end === "fails") f.fail("recover_with_mnemonic", "io");
      const tauri = (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, ...rest: unknown[]) => Promise<unknown> } }).__TAURI_INTERNALS__;
      const invoke = tauri.invoke;
      const call = { asked: false, go: () => undefined as void };
      const going = new Promise<void>((r) => (call.go = r));
      tauri.invoke = async (cmd, ...rest) => {
        if (cmd === "recover_with_mnemonic") {
          call.asked = true;
          await going;
        }
        return invoke(cmd, ...rest);
      };
      return call;
    }, end);
    await page.getByTestId("forgot-new-submit").click();
    await expect.poll(() => run.evaluate((c) => c.asked)).toBe(true);
    await command(page, { kind: "lock" });
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.lock.state)).toBe("locked");
    await expect(sheet(page).getByRole("status")).toBeVisible();
    await run.evaluate((c) => c.go());
    if (says) await expect(page.getByTestId("forgot-done")).toHaveText(says);
    else await expect(sheet(page).getByRole("alert")).toBeVisible();
    const left = await shown(page);
    for (const text of [OWN, MAIN_PHRASE, EXTRA, NEW]) expect(left).not.toContain(text);
  });

for (const [end, id] of [["worked", "forgot-done"], ["failed", "forgot-error"]] as const)
  test(`that a reset ${end} is still said when the app locks after it`, async ({ page }) => {
    await openWallet(page);
    await openFromSettings(page);
    await typePassphrase(page);
    if (end === "failed") await page.evaluate(() => window.__dwFixture!.fail("recover_with_mnemonic", "io"));
    await page.getByTestId("forgot-new-submit").click();
    await page.getByTestId(id).waitFor();
    const said = await page.getByTestId(id).innerText();
    await command(page, { kind: "lock" });
    await page.getByTestId("lock-field").waitFor();
    await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
    await expect(page.getByTestId(id)).toHaveText(said);
    await expect(sheet(page).locator("input, textarea")).toHaveCount(0);
    const left = await shown(page);
    for (const text of [OWN, MAIN_PHRASE, EXTRA, NEW]) expect(left).not.toContain(text);
  });
