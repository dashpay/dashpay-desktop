import { expect, test, type Locator, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { codesOf, pageHas, TYPE } from "./pageText";

// Fields for a recovery phrase or a key are emptied when the app locks.

// These tests can't run with a recording.
test.use({ trace: "off" });

const PHRASE = "zebra wrestle yard wreck zone wrap zero write youth wrist young wrong";
const KEY = "c0ffee5eed".repeat(6) + "0bad";

type Shell = Parameters<NonNullable<Window["__dwFixture"]>["shellCommand"]>[0];
const command = (page: Page, c: Shell) => page.evaluate((c) => window.__dwFixture!.shellCommand(c), c);

const unlock = async (page: Page) => {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
};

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
  { name: "an identity's Master key", scenario: "dashpay-no-identity", text: KEY, field: "takeover-key", open: async (p) => (await command(p, { kind: "navigate", route: "joinDashPay" }), await p.getByTestId("join-takeover").click()) },
  { name: "an invitation's link", scenario: "dashpay-no-identity", text: KEY, field: "claim-paste-field", open: async (p) => (await command(p, { kind: "navigate", route: "joinDashPay" }), await p.getByTestId("join-invitation").click()) },
  { name: "the console's line", text: KEY, field: "console-line", open: (p) => command(p, { kind: "tools", tab: "console" }) },
  { name: "a new wallet's BIP39 passphrase", text: PHRASE, field: "create-bip39-new", open: async (p) => (await command(p, { kind: "addWallet" }), await p.getByTestId("onboarding-create").click(), await p.getByTestId("create-advanced").click()) },
  { name: "a link", text: KEY, field: "open-uri-input", open: (p) => command(p, { kind: "openUri" }) },
  { name: "a watch-only wallet's public key", text: KEY, field: "settings-watch-only-xpub", open: async (p) => (await command(p, { kind: "navigate", route: "settings" }), await p.getByTestId("settings-tabs-wallets").click(), await p.getByTestId("settings-add-watch-only").click()) },
  { name: "a PSBT", text: KEY, field: "psbt-paste", open: (p) => command(p, { kind: "tools", tab: "psbt" }) },
];

for (const { name, scenario = "funded", text, field, open } of FIELDS)
  test(`${name}: the field is emptied when the app locks`, async ({ page, browserName }) => {
    test.slow(); // a snapshot of the whole page's memory, twice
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
    await expect(page.locator('[data-testid="toast"], [data-testid="toast-alert"]')).toHaveCount(0);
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

/** Whether the person is in the field: the keys land there, and a phone shows its keyboard. */
const inField = (at: Locator) => at.evaluate((el) => document.activeElement === el);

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
        return { value: f.value, scrolled: f.scrollTop, invalid: f.getAttribute("aria-invalid"), says: form.innerText, buttons: [...form.querySelectorAll("button")].map((b) => b.disabled) };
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
    expect(await inField(at)).toBe(false);
    await at.focus();
    expect(await at.evaluate((el) => [(el as HTMLInputElement).selectionStart, (el as HTMLInputElement).selectionEnd])).toEqual([5, 5]);
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    expect(await at.evaluate((el) => el.scrollTop)).toBe(before.scrolled);
    await page.keyboard.type("-");
    await expect(at).toHaveValue(text.replace("half ", "half -"));
    const shown = await page.evaluate(() => (window as unknown as { __shown: string[] }).__shown);
    expect(shown.length).toBeGreaterThan(0);
    expect(shown, "an empty field in a frame").not.toContain("");
  });

  test(`${name} on another page is emptied when the app locks, and is empty there after the unlock`, async ({ page, browserName }) => {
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
    await expect.poll(() => gone.evaluate((el) => (el as HTMLInputElement).value), { timeout: 2_000 }).toBe("");
    if (browserName === "chromium") expect(await pageHas(page, KEY), "the text in the page").toBe(false);
    await unlock(page);
    await command(page, { kind: "tools", tab });
    await expect(at).toBeVisible();
    await expect(at).toHaveValue("");
    if (browserName === "chromium") expect(await pageHas(page, KEY), "the text in the page").toBe(false);
  });
}

test("Tab into the console's line after another page selects its text, as on any one-line field", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-home").waitFor();
  await command(page, { kind: "tools", tab: "console" });
  const at = page.getByTestId("console-line");
  await at.fill("half typed");
  await at.evaluate((el) => (el as HTMLInputElement).setSelectionRange(5, 5));
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await command(page, { kind: "tools", tab: "console" });
  await expect(at).toHaveValue("half typed");
  // From the control before it.
  await at.evaluate((el) => {
    const before = document.createElement("button");
    el.parentElement!.insertBefore(before, el);
    before.focus();
  });
  await page.keyboard.press("Tab");
  expect(await inField(at)).toBe(true);
  expect(await at.evaluate((el) => [(el as HTMLInputElement).selectionStart, (el as HTMLInputElement).selectionEnd])).toEqual([0, 10]);
});

test("a PSBT being sent when the app locks is not on the lock screen, and its result shows after the unlock", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-home").waitFor();
  await command(page, { kind: "tools", tab: "psbt" });
  const psbt = Buffer.from("psbt\xffcomplete", "latin1").toString("base64");
  await page.getByTestId("psbt-paste").fill(psbt);
  await page.getByTestId("psbt-load-text").click();
  const lines = await page.getByTestId("psbt-lines").locator("li").allInnerTexts();
  expect(lines.length).toBeGreaterThan(1);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("broadcast_psbt"));
  await page.getByTestId("psbt-broadcast").click();
  await expect(page.getByTestId("psbt-broadcast")).toHaveText("Broadcasting…");
  const expectNothingOfIt = async () => {
    await expect(page.getByTestId("tools-psbt")).toHaveCount(0);
    const shown = await page.evaluate(() => {
      const values = [...document.querySelectorAll<HTMLInputElement>("input, textarea")].map((el) => el.value);
      return [document.body.innerText, document.documentElement.outerHTML, ...values].join("\n");
    });
    for (const text of [psbt, ...lines]) expect(shown).not.toContain(text);
    expect(shown).not.toContain("Transaction broadcast successfully");
  };
  await command(page, { kind: "lock" });
  await page.getByTestId("lock-screen").waitFor();
  await expectNothingOfIt();
  await release.evaluate((r) => r());
  await page.evaluate(() => new Promise((done) => setTimeout(done, 300)));
  await expectNothingOfIt();
  await unlock(page);
  await command(page, { kind: "tools", tab: "psbt" });
  await expect(page.getByTestId("psbt-message")).toContainText("Transaction broadcast successfully! Transaction ID:");
});
