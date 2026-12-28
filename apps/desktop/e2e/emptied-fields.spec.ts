import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { codesOf, pageHas, TYPE } from "./pageText";

// Fields for a recovery phrase or a key are emptied when the app locks.

const PHRASE = "zebra wrestle yard wreck zone wrap zero write youth wrist young wrong";
const KEY = "c0ffee5eed".repeat(6) + "0bad";

type Shell = Parameters<NonNullable<Window["__dwFixture"]>["shellCommand"]>[0];
const command = (page: Page, c: Shell) => page.evaluate((c) => window.__dwFixture!.shellCommand(c), c);

const restore = async (page: Page) => {
  await command(page, { kind: "addWallet" });
  await page.getByTestId("onboarding-restore").click();
};
const importKeys = async (page: Page) => {
  await command(page, { kind: "navigate", route: "settings" });
  await page.getByTestId("settings-tabs-backups").click();
  await page.getByTestId("settings-import-keys").click();
  await page.getByTestId("settings-keys-hdSeed").click();
};

const FIELDS: { name: string; scenario?: string; text: string; field: string; open: (page: Page) => Promise<void> }[] = [
  { name: "Add wallet's recovery phrase", text: PHRASE, field: "restore-input", open: restore },
  { name: "Add wallet's BIP39 passphrase", text: PHRASE, field: "restore-bip39", open: async (p) => (await restore(p), await p.getByTestId("restore-advanced").click()) },
  { name: "Import keys", text: KEY, field: "settings-keys-text", open: importKeys },
  { name: "masternode keys", scenario: "mn-evonodes", text: KEY, field: "mn-import-keys-input", open: async (p) => (await p.getByTestId("sidebar-masternodes").click(), await p.getByTestId("mn-page-more").click(), await p.getByTestId("mn-page-more-import").click()) },
  { name: "an old identity's key", scenario: "dashpay-one-username", text: KEY, field: "old-identity-key", open: async (p) => (await command(p, { kind: "navigate", route: "profile" }), await p.getByTestId("old-identity-open").click()) },
  { name: "an invitation's link", scenario: "dashpay-no-identity", text: KEY, field: "claim-paste-field", open: async (p) => (await command(p, { kind: "navigate", route: "joinDashPay" }), await p.getByTestId("join-invitation").click()) },
  { name: "the console's line", text: KEY, field: "console-line", open: (p) => command(p, { kind: "tools", tab: "console" }) },
  { name: "a new wallet's BIP39 passphrase", text: PHRASE, field: "create-bip39-new", open: async (p) => (await command(p, { kind: "addWallet" }), await p.getByTestId("onboarding-create").click(), await p.getByTestId("create-advanced").click()) },
  { name: "a link", text: KEY, field: "open-uri-input", open: (p) => command(p, { kind: "openUri" }) },
  { name: "a PSBT", text: KEY, field: "psbt-paste", open: (p) => command(p, { kind: "tools", tab: "psbt" }) },
];

for (const { name, scenario = "funded", text, field, open } of FIELDS)
  test(`${name}: the field is emptied when the app locks, and nothing is said or sent`, async ({ page, browserName }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("sidebar-home").waitFor();
    await open(page);
    const at = page.getByTestId(field);
    await at.evaluate(TYPE, codesOf(text));
    await expect(at).toHaveValue(text);
    if (browserName === "chromium") expect(await pageHas(page, text), "the text in the page").toBe(true);
    const gone = (await at.elementHandle())!;
    const asked = await page.evaluate(() => window.__dwFixture!.calls.length);
    await command(page, { kind: "lock" });
    await page.getByTestId("lock-screen").waitFor();
    expect(await gone.evaluate((el) => [el.isConnected, (el as HTMLInputElement).value])).toEqual([false, ""]);
    if (browserName === "chromium") expect(await pageHas(page, text), "the text in the page").toBe(false);
    const sent = (await page.evaluate((from) => window.__dwFixture!.calls.slice(from), asked)).filter((c) => /mnemonic|import|psbt|console|identity|invitation|link/i.test(c));
    expect(sent).toEqual([]);
    expect(errors).toEqual([]);
  });

test("Forgot passphrase keeps what is typed while the app is locked, and empties it when it is left", async ({ page, browserName }) => {
  await page.goto(fixtureUrl("locked", "light"));
  await page.getByTestId("lock-forgot").click();
  const sheet = page.getByTestId("forgot-passphrase");
  await sheet.waitFor();
  const field = sheet.locator("textarea");
  if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().click();
  if (!(await field.count())) await sheet.locator(".dash-button-filledBlue").first().click();
  await field.evaluate(TYPE, codesOf(PHRASE));
  await expect(field).toHaveValue(PHRASE);
  const gone = (await field.elementHandle())!;
  await sheet.locator(".sheet-close").click();
  await expect(sheet).toHaveCount(0);
  expect(await gone.evaluate((el) => (el as HTMLTextAreaElement).value)).toBe("");
  if (browserName === "chromium") expect(await pageHas(page, PHRASE), "the text in the page").toBe(false);
});

const PAGES = [["the PSBT", "psbt", "psbt-paste"], ["the console's line", "console", "console-line"]] as const;

for (const [name, tab, field] of PAGES) {
  test(`another page in between leaves ${name} as it was typed`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("sidebar-home").waitFor();
    await command(page, { kind: "tools", tab });
    const at = page.getByTestId(field);
    const text = tab === "psbt" ? "half typed ".repeat(200) + "half typed" : "half typed";
    await at.fill(text);
    await at.evaluate((el) => {
      (el as HTMLInputElement).setSelectionRange(5, 5);
      el.scrollTop = 120;
    });
    if (tab === "psbt") await expect.poll(() => at.evaluate((el) => el.scrollTop)).toBe(120);
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    const look = () =>
      at.evaluate((el) => {
        const f = el as HTMLInputElement;
        const form = f.closest("form")!;
        return { value: f.value, scrolled: f.scrollTop, from: f.selectionStart, to: f.selectionEnd, invalid: f.getAttribute("aria-invalid"), says: form.innerText, buttons: [...form.querySelectorAll("button")].map((b) => b.disabled) };
      });
    const before = await look();
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    // Every frame of the page from its return on.
    await page.evaluate((id) => {
      const w = window as unknown as { __shown: string[] };
      w.__shown = [];
      const read = () => {
        const f = document.querySelector<HTMLInputElement>(`[data-testid="${id}"]`);
        if (f) w.__shown.push(f.value);
        requestAnimationFrame(read);
      };
      requestAnimationFrame(read);
    }, field);
    await command(page, { kind: "tools", tab });
    await expect(at).toBeVisible();
    expect(await look()).toEqual(before);
    await at.focus();
    await page.keyboard.type("-");
    await expect(at).toHaveValue(text.replace("half ", "half -"));
    const shown = await page.evaluate(() => (window as unknown as { __shown: string[] }).__shown);
    expect(shown.length).toBeGreaterThan(0);
    expect(shown, "an empty field in a frame").not.toContain("");
  });

  test(`${name} on another page is emptied when the app locks`, async ({ page, browserName }) => {
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("sidebar-home").waitFor();
    await command(page, { kind: "tools", tab });
    const at = page.getByTestId(field);
    await at.evaluate(TYPE, codesOf(KEY));
    if (browserName === "chromium") expect(await pageHas(page, KEY), "the text in the page").toBe(true);
    const gone = (await at.elementHandle())!;
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await command(page, { kind: "lock" });
    await page.getByTestId("lock-screen").waitFor();
    expect(await gone.evaluate((el) => (el as HTMLInputElement).value)).toBe("");
    if (browserName === "chromium") expect(await pageHas(page, KEY), "the text in the page").toBe(false);
  });
}
