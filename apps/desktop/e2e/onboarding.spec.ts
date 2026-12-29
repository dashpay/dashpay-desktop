import { expect, test, type Page } from "@playwright/test";
import type { ShellCommand } from "../src/api/generated/types";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID, SECOND_WALLET_ID, type World } from "../src/fixture/scenarios";
import { CORE_ONLY_PHRASE, CREATED_12, CREATED_24, MAIN_PHRASE, SECOND_PHRASE } from "../src/fixture/vault";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, selectWallet, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// U-02 on the fixture backend: create with verify, restore with live checks, the vault
// passphrase, the lock screen's lockout, For mixing only and the unlock sheet, Forgot passphrase,
// Show Recovery Phrase and Add Wallet; every step in the light theme with 0 serious axe issues.

async function open(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.locator("[data-testid=onboarding], [data-testid=hero], [data-testid=lock-screen]").first().waitFor();
  return errors;
}

const command = (page: Page, c: ShellCommand) => page.evaluate((c) => window.__dwFixture!.shellCommand(c), c);
/** The protection ends a frame after a secret view is gone: then "off" is asked. A view opened
 * before that keeps it on and asks nothing. */
const protectionEnded = (page: Page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => setTimeout(() => setTimeout(r)))));
/** Reads the fixture's world in the page (`read` is sent as source, so it captures nothing). */
const world = <T>(page: Page, read: (w: World) => T) =>
  page.evaluate(`(${read.toString()})(window.__dwFixture.world)`) as Promise<T>;
const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls);
const secretShown = (page: Page) => page.evaluate(() => window.__dwFixture!.world.shellSync?.secretShown);

/** The fixture's Shielded and Platform pools are the network's, not the wallet's: empties them, as a
 * newly restored wallet that finds nothing has them. */
async function emptyPools(page: Page) {
  await page.evaluate(() => {
    const { platform, shielded } = window.__dwFixture!.world.pending;
    if (platform) {
      platform.addresses = platform.addresses.map((a) => ({ ...a, credits: "0" }));
      platform.activity = [];
    }
    if (shielded) {
      shielded.balance = "0";
      shielded.activity = [];
    }
  });
}

async function axe(page: Page) {
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
}

/** Picks the asked words of `phrase` in order on the verify step. */
async function verify(page: Page, phrase: string) {
  const words = phrase.split(" ");
  const labels = await page.getByTestId("verify-slot").locator(".verify-slot-label").allTextContents();
  for (const label of labels) {
    const position = Number(label.replace("Word ", "")) - 1;
    await page.getByTestId("verify-chip").filter({ hasText: new RegExp(`^${words[position]}$`) }).click();
  }
}

async function choosePassphrase(page: Page, passphrase: string, repeat = passphrase) {
  await page.getByTestId("onboarding-passphrase-new").fill(passphrase);
  await page.getByTestId("onboarding-passphrase-repeat").fill(repeat);
  await page.getByTestId("onboarding-passphrase-submit").click();
}

for (const theme of FUNCTIONAL_THEMES)
  test(`create: the optional BIP39 passphrase is acknowledged, typed twice and never shown back (${theme})`, async ({ page }) => {
    const errors = await open(page, "no-wallet", theme);
    await page.getByTestId("onboarding-create").click();
    await choosePassphrase(page, "Fixture pass 42!");
    await expect(page.getByTestId("onboarding-showPhrase")).toBeVisible();
    await page.getByTestId("create-advanced").locator("summary").click();
    await expect(page.getByTestId("create-bip39-warning")).toContainText("you lose your funds");
    await axe(page);

    await page.getByTestId("create-bip39-new").fill("Fixture 25th word");
    await page.getByTestId("create-bip39-repeat").fill("Fixture 25th Word");
    await page.getByTestId("onboarding-written-down").check();
    await expect(page.getByTestId("onboarding-phrase-continue")).toBeDisabled();
    await expect(page.getByTestId("create-bip39-unsaved")).toBeVisible();
    await page.getByTestId("create-bip39-new").fill("");
    await page.getByTestId("create-bip39-repeat").fill("");
    await expect(page.getByTestId("onboarding-phrase-continue")).toBeEnabled();
    await page.getByTestId("create-bip39-new").fill("Fixture 25th word");
    await page.getByTestId("create-bip39-repeat").fill("Fixture 25th Word");
    await page.getByTestId("create-bip39-submit").click();
    await expect(page.getByTestId("create-bip39-error")).toHaveText("Confirm that you understand the warning.");
    await page.getByTestId("create-bip39-acknowledge").check();
    await page.getByTestId("create-bip39-submit").click();
    await expect(page.getByTestId("create-bip39-error")).toHaveText("The supplied passphrases do not match.");
    await page.getByTestId("create-bip39-repeat").fill("Fixture 25th word");
    await page.getByTestId("create-bip39-submit").click();

    await expect(page.getByTestId("create-bip39-added")).toBeVisible();
    await expect(page.getByTestId("create-bip39-new")).toHaveCount(0);
    await expect(page.getByTestId("onboarding")).not.toContainText("Fixture 25th word");
    await axe(page);
    // Changing phrase size keeps the committed BIP39 passphrase intact and regenerates the phrase.
    await page.getByTestId("onboarding-24-words").check();
    await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_24.split(" "));
    await expect(page.getByTestId("create-bip39-added")).toBeVisible();
    await expect(page.getByTestId("onboarding-written-down")).not.toBeChecked();
    await page.getByTestId("onboarding-24-words").uncheck();
    await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_12.split(" "));
    await expect(page.getByTestId("create-bip39-added")).toBeVisible();
    await page.getByTestId("onboarding-written-down").check();
    await page.getByTestId("onboarding-phrase-continue").click();
    await verify(page, CREATED_12);
    await expect(page.getByTestId("onboarding-done")).toBeVisible();
    await expect(page.getByTestId("onboarding-done")).toContainText("You need both to restore this wallet.");
    expect(await calls(page)).toEqual(expect.arrayContaining(["create_vault", "import_wallet"]));
    expect(errors).toEqual([]);
  });

test("create: passphrase first, the phrase, verify with a wrong word, then the wallet (IOS-002/004/010)", async ({ page }) => {
  const errors = await open(page, "no-wallet");
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  // First run: nothing to cancel.
  await expect(page.getByTestId("onboarding-cancel")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  // Welcome and the passphrase step hold no phrase: the window can be captured (D15, IOS-006).
  await expect.poll(() => secretShown(page)).toBe(false);
  await page.getByTestId("onboarding-create").click();
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  expect(await secretShown(page)).toBe(false);
  await expect(page.getByTestId("onboarding-passphrase-new")).toBeFocused();
  await page.getByTestId("onboarding-passphrase-submit").click();
  await expect(page.getByTestId("onboarding-passphrase-error")).toHaveText("Enter a passphrase.");
  await expect(page.getByTestId("passphrase-strength")).toHaveAttribute("data-strength", "none");
  await page.getByTestId("onboarding-passphrase-new").fill("short");
  await expect(page.getByTestId("passphrase-strength")).toHaveAttribute("data-strength", "weak");
  await choosePassphrase(page, "Fixture pass 42!", "something else");
  await expect(page.getByTestId("onboarding-passphrase-error")).toHaveText("The supplied passphrases do not match.");
  // The fields are cleared after each attempt.
  await expect(page.getByTestId("onboarding-passphrase-new")).toHaveValue("");
  await choosePassphrase(page, "Fixture pass 42!");

  await expect(page.getByTestId("onboarding-showPhrase")).toBeVisible();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_12.split(" "));
  await expect(page.getByTestId("onboarding-phrase-words")).toHaveCSS("user-select", "none");
  await expect.poll(() => secretShown(page)).toBe(true);
  // Nothing is stored yet.
  expect(await calls(page)).not.toContain("create_vault");
  await expect(page.getByTestId("onboarding-phrase-continue")).toBeDisabled();
  await page.getByTestId("onboarding-written-down").check();
  await page.getByTestId("onboarding-phrase-continue").click();

  await expect(page.getByTestId("onboarding-verifyPhrase")).toBeVisible();
  await expect(page.getByTestId("phrase-copy")).toHaveCount(0);
  await expect(page.getByTestId("verify-slot")).toHaveCount(4);
  await expect(page.getByTestId("verify-chip")).toHaveCount(6);
  // The phrase grid is gone: the verify step shows only its chips.
  await expect(page.getByTestId("onboarding-phrase-words")).toHaveCount(0);
  const labels = await page.getByTestId("verify-slot").locator(".verify-slot-label").allTextContents();
  const first = CREATED_12.split(" ")[Number(labels[0].replace("Word ", "")) - 1];
  await page.getByTestId("verify-chip").filter({ hasNotText: new RegExp(`^${first}$`) }).first().click();
  await expect(page.getByTestId("verify-mistake")).toHaveText("Wrong word. Try again.");
  await verify(page, CREATED_12);

  await expect(page.getByTestId("onboarding-done")).toBeVisible();
  expect(await calls(page)).toEqual(expect.arrayContaining(["create_vault", "import_wallet"]));
  expect(await world(page, (w) => w.passphrase)).toBe("Fixture pass 42!");
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("onboarding")).toHaveCount(0);
  await expect.poll(() => secretShown(page)).toBe(false);
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("status-bar")).toContainText("Unlocked");
  expect(errors).toEqual([]);
});

test("create: copying needs confirmation and never counts as a backup", async ({ page, browserName }) => {
  await open(page, "no-wallet");
  await page.getByTestId("onboarding-create").click();
  await choosePassphrase(page, "Fixture pass 42!");
  const grid = page.getByTestId("onboarding-phrase-words");
  for (const type of ["copy", "cut"]) {
    expect(await grid.evaluate((el, type) => el.dispatchEvent(new ClipboardEvent(type, { bubbles: true, cancelable: true })), type)).toBe(false);
  }
  await page.getByTestId("create-advanced").locator("summary").click();
  await page.getByTestId("create-bip39-new").fill("Separate fixture passphrase");
  await page.getByTestId("create-bip39-repeat").fill("Separate fixture passphrase");
  await page.getByTestId("create-bip39-acknowledge").check();
  await page.getByTestId("create-bip39-submit").click();
  await expect(page.getByTestId("create-bip39-added")).toBeVisible();
  if (browserName === "chromium") {
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.evaluate(() => navigator.clipboard.writeText("before"));
  }
  const trigger = page.getByTestId("phrase-copy");
  await trigger.click();
  const confirm = page.getByTestId("phrase-copy-confirm");
  await expect(confirm).toHaveAccessibleDescription(/clipboard history.*password manager.*Passphrases aren’t included/);
  await expect.poll(() => secretShown(page)).toBe(true);
  await axe(page);
  const cancel = page.getByRole("button", { name: "Cancel", exact: true });
  await expect(cancel).toBeFocused();
  await cancel.click();
  await expect(trigger).toBeFocused();
  await expect(confirm).toHaveCount(0);
  await trigger.click();
  if (browserName === "chromium") expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("before");
  await confirm.click();
  await expect(trigger).toBeFocused();
  await expect(page.getByRole("status").filter({ hasText: "Copied. After pasting" })).toBeVisible();
  if (browserName === "chromium") expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(CREATED_12);
  await expect(page.getByTestId("onboarding-written-down")).not.toBeChecked();
  await expect(page.getByTestId("onboarding-phrase-continue")).toBeDisabled();
});

test("create: 24 words under Advanced options, and without a passphrase", async ({ page }) => {
  await open(page, "no-wallet");
  await expect(page.getByTestId("onboarding-advanced")).not.toHaveAttribute("open", "");
  await expect(page.getByTestId("onboarding-24-words")).toHaveCount(0);
  await page.getByTestId("onboarding-create").click();
  await page.getByTestId("onboarding-passphrase-advanced").locator("summary").click();
  await page.getByTestId("onboarding-skip-passphrase").click();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_12.split(" "));
  // Checking "saved" then changing the size regenerates the phrase and clears the saved check.
  await page.getByTestId("onboarding-written-down").check();
  await expect(page.getByTestId("onboarding-phrase-continue")).toBeEnabled();
  const createAdvanced = page.getByTestId("create-advanced").locator("summary");
  await createAdvanced.click();
  await page.getByTestId("onboarding-24-words").check();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_24.split(" "));
  await expect(page.getByTestId("onboarding-written-down")).not.toBeChecked();
  await expect(page.getByTestId("onboarding-phrase-continue")).toBeDisabled();
  await createAdvanced.click();
  await expect(createAdvanced).toHaveText("Advanced options (customized)");
  // Switching back to 12 words regenerates a 12-word phrase, and back to 24 words regenerates 24.
  await createAdvanced.click();
  await page.getByTestId("onboarding-24-words").uncheck();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_12.split(" "));
  await page.getByTestId("onboarding-24-words").check();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_24.split(" "));
  // Back from the phrase returns to Welcome, drops the phrase and resets to the 12-word default.
  await page.getByTestId("onboarding-back").click();
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  expect(await calls(page)).not.toContain("import_wallet");
  await page.getByTestId("onboarding-create").click();
  await page.getByTestId("onboarding-passphrase-advanced").locator("summary").click();
  await page.getByTestId("onboarding-skip-passphrase").click();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_12.split(" "));
  await page.getByTestId("create-advanced").locator("summary").click();
  await page.getByTestId("onboarding-24-words").check();
  await expect(page.getByTestId("onboarding-phrase-words").locator(".phrase-word")).toHaveText(CREATED_24.split(" "));
  await page.getByTestId("onboarding-written-down").check();
  await page.getByTestId("onboarding-phrase-continue").click();
  await verify(page, CREATED_24);
  await expect(page.getByTestId("onboarding-done")).toBeVisible();
  expect(await world(page, (w) => w.lock.encrypted)).toBe(false);
});

test("restore: live checks, suggestions, Dash Core only, options, passphrase last (IOS-007, QT-104)", async ({ page }) => {
  await open(page, "no-wallet");
  await page.getByTestId("onboarding-restore").click();
  const input = page.getByTestId("restore-input");
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("spellcheck", "false");
  await expect(input).toHaveAttribute("autocomplete", "off");
  // A word being typed is not wrong yet; an earlier unknown word is.
  await input.fill("enjoy congxx lay");
  await expect(page.getByTestId("restore-problem")).toHaveText("“congxx” isn't in the word list.");
  await input.fill("enjoy congress lay");
  await expect(page.getByTestId("restore-problem")).toHaveCount(0);
  await expect(page.getByTestId("restore-suggestion").first()).toHaveText("layer");
  await page.getByTestId("restore-suggestion").first().click();
  await expect(input).toHaveValue("enjoy congress layer ");
  // Tab completes the first suggestion.
  await input.focus();
  await page.keyboard.press("Control+End");
  await page.keyboard.type("cro");
  await page.keyboard.press("Tab");
  await expect(input).toHaveValue("enjoy congress layer crop ");
  await expect(page.getByTestId("restore-finish")).toBeDisabled();

  await input.fill(CORE_ONLY_PHRASE);
  await expect(page.getByTestId("restore-core-only")).toContainText("A word is probably wrong");
  await expect(page.getByTestId("restore-finish")).toBeDisabled();
  await page.getByTestId("restore-core-confirm").check();
  await expect(page.getByTestId("restore-finish")).toBeEnabled();
  await input.fill(`  ${SECOND_PHRASE.toUpperCase()}  `);
  await expect(page.getByTestId("restore-valid")).toHaveText("The recovery phrase is valid.");
  await expect.poll(() => secretShown(page)).toBe(true);
  const advanced = page.getByTestId("restore-advanced");
  await advanced.click();
  // #1652: the corrected phrase no longer carries the forced Dash Core compatibility.
  await expect(page.getByTestId("restore-core-compat")).not.toBeChecked();
  await expect(page.getByTestId("restore-scan-start")).toHaveText("The scan starts at the first block.");
  await emptyPools(page);
  const bip39 = page.getByTestId("restore-bip39");
  const reveal = page.getByTestId("restore-bip39-reveal");
  await bip39.fill("twenty-fifth");
  await expect(bip39).toHaveAttribute("type", "password");
  await expect(reveal).toHaveAttribute("aria-pressed", "false");
  await expect(reveal).toHaveAccessibleName("Show BIP39 passphrase");
  await expect(reveal).toHaveAttribute("title", "Show BIP39 passphrase");
  await bip39.focus();
  await reveal.click();
  await expect(bip39).toHaveAttribute("type", "text");
  await expect(bip39).toBeFocused();
  await expect(reveal).toHaveAttribute("aria-pressed", "true");
  await expect(reveal).toHaveAccessibleName("Show BIP39 passphrase");
  await expect(reveal).toHaveAttribute("title", "Hide BIP39 passphrase");
  await reveal.press("Enter");
  await expect(bip39).toHaveAttribute("type", "password");
  await reveal.press("Space");
  await expect(bip39).toHaveAttribute("type", "text");
  await advanced.click();
  await expect(advanced).toHaveText("Advanced options (customized)");
  await expect(bip39).toHaveCount(0);
  await advanced.click();
  await expect(bip39).toHaveValue("twenty-fifth");
  await expect(bip39).toHaveAttribute("type", "password");
  await expect(reveal).toHaveAttribute("aria-pressed", "false");
  await page.getByTestId("restore-scan-height").check();
  await page.getByTestId("restore-height").fill("1200");
  await expect(page.getByTestId("restore-scan-start")).toHaveText("The scan starts at block 1,200.");
  // Clearing the height scans from genesis again, never from the tip.
  await page.getByTestId("restore-height").fill("");
  await expect(page.getByTestId("restore-scan-start")).toHaveText("The scan starts at the first block.");
  await page.getByTestId("restore-height").fill("1200");
  await page.getByTestId("restore-finish").click();

  // No vault yet: the passphrase comes last.
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  await page.getByTestId("onboarding-back").click();
  await expect(bip39).toHaveValue("twenty-fifth");
  await expect(page.getByTestId("restore-height")).toHaveValue("1200");
  await page.getByTestId("restore-finish").click();
  await choosePassphrase(page, "restored pass");
  await expect(page.getByTestId("onboarding-done")).toBeVisible();
  await expect(page.getByTestId("restore-input")).toHaveCount(0);
  const wallets = await world(page, (w) => w.wallets.map((x) => x.summary.walletId));
  expect(wallets).toHaveLength(1);
  expect(await world(page, (w) => Object.values(w.phrases))).toEqual([SECOND_PHRASE]);
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("hero")).toBeVisible();
  // Restored with a BIP39 passphrase and caught up with nothing found: a wrong passphrase is a likely cause.
  await expect(page.getByTestId("history-empty-bip39")).toHaveText(
    "This wallet was restored with a BIP39 passphrase. If it's empty but shouldn't be, remove it and restore again with the exact passphrase.",
  );
});

test("a first restore skips advanced options and goes straight to wallet protection", async ({ page }) => {
  await open(page, "no-wallet");
  await page.getByTestId("onboarding-restore").click();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  // Closed, the options still name the BIP39 passphrase they hold: a wallet made with one needs it.
  await expect(page.getByTestId("restore-advanced")).toHaveText("Advanced options: BIP39 passphrase");
  await expect(page.getByTestId("restore-options")).toHaveCount(0);
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  await page.getByTestId("onboarding-back").click();
  await expect(page.getByTestId("restore-input")).toHaveValue(MAIN_PHRASE);
  await expect(page.getByTestId("restore-options")).toHaveCount(0);
});

test("restore into a vault that has no wallet yet: no passphrase step", async ({ page }) => {
  await open(page, "no-wallet-vault");
  await emptyPools(page);
  await page.getByTestId("onboarding-restore").click();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await expect(page.getByTestId("restore-bip39-hint")).toHaveCount(0);
  await expect(page.getByTestId("restore-bip39")).toHaveCount(0);
  await page.getByRole("button", { name: "Restore wallet", exact: true }).click();
  await expect(page.getByTestId("onboarding-done")).toBeVisible();
  expect(await calls(page)).not.toContain("create_vault");
  // Restored without a BIP39 passphrase: an empty wallet gets no hint about one.
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("history-empty")).toBeVisible();
  await expect(page.getByTestId("history-empty-bip39")).toHaveCount(0);
});

test("Add Wallet: the menu and Settings open it over the shell, Cancel and Escape close it, the lock drops it", async ({ page }) => {
  await open(page, "funded");
  await command(page, { kind: "addWallet" });
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  await expect(page.getByTestId("onboarding-welcome").locator("h1")).toHaveText("Add a wallet");
  await expect(page.getByTestId("onboarding-advanced")).toHaveCount(0);
  await page.getByTestId("onboarding-cancel").click();
  await expect(page.getByTestId("onboarding")).toHaveCount(0);

  await command(page, { kind: "navigate", route: "settings" });
  await page.getByTestId("settings-tabs-wallets").click();
  await page.getByTestId("settings-add-wallet").click();
  await expect(page.getByTestId("onboarding-welcome").locator("h1")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("onboarding")).toHaveCount(0);
  await page.getByTestId("settings-add-wallet").click();
  await page.getByTestId("onboarding-restore").click();
  await page.getByTestId("restore-input").fill(SECOND_PHRASE);
  await page.getByTestId("restore-finish").click();
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("toolbar-wallet-picker")).toBeVisible();
  // The window shows the wallet it added.
  const added = await world(page, (w) => w.wallets.at(-1)!.summary.walletId);
  await expect(page.getByTestId("toolbar-wallet-picker")).toHaveAttribute("data-wallet-id", added);

  // Asked for while locked, it is dropped.
  await command(page, { kind: "lock" });
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await command(page, { kind: "addWallet" });
  await expect(page.getByTestId("onboarding")).toHaveCount(0);
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("onboarding")).toHaveCount(0);
});

test("Add Wallet while unlocked for mixing only asks for the passphrase first (D3)", async ({ page }) => {
  await open(page, "locked");
  await page.getByTestId("lock-mixing-only").check();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("status-unlock")).toHaveText("Unlocked for mixing only");
  await command(page, { kind: "addWallet" });
  await page.getByTestId("onboarding-create").click();
  await expect(page.getByTestId("onboarding-unlockVault")).toBeVisible();
  await page.getByTestId("onboarding-unlock-field").fill("wrong");
  await page.getByTestId("onboarding-unlock-submit").click();
  await expect(page.getByTestId("onboarding-unlock-error")).toContainText("Wrong passphrase");
  await page.getByTestId("onboarding-unlock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("onboarding-unlock-submit").click();
  await expect(page.getByTestId("onboarding-showPhrase")).toBeVisible();
});

test("Help ▸ About opens over Welcome and the lock screen; closing it gives the screen back", async ({ page }) => {
  await open(page, "no-wallet");
  const welcome = page.getByTestId("onboarding-welcome");
  await expect(welcome).toBeVisible();
  await command(page, { kind: "about" });
  const about = page.getByTestId("about");
  await expect(about).toBeVisible();
  await expect(page.getByTestId("about-version")).toHaveText("0.1.0-dev.57.g1a2b3c4");
  await expect(page.getByTestId("onboarding")).toHaveAttribute("inert", "");
  await page.keyboard.press("Escape");
  await expect(about).toHaveCount(0);
  await expect(welcome).toBeVisible();
  await expect(page.getByTestId("onboarding")).not.toHaveAttribute("inert");
  await expect.poll(() => page.evaluate(() => !!document.activeElement?.closest("[data-testid=onboarding]"))).toBe(true);

  await open(page, "locked");
  await command(page, { kind: "about" });
  await expect(about).toBeVisible();
  await expect(page.getByTestId("lock-screen")).toHaveAttribute("inert", "");
  await page.keyboard.press("Escape");
  await expect(about).toHaveCount(0);
  await expect(page.getByTestId("lock-field")).toBeFocused();
  // Other dialogs asked for while locked are still dropped.
  await command(page, { kind: "openUri" });
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await expect(page.getByTestId("open-uri")).toHaveCount(0);
  await expect(page.getByTestId("lock-screen")).not.toHaveAttribute("inert");
});

test("lock screen: attempts left, then the wait (IOS-012)", async ({ page }) => {
  await open(page, "locked");
  const field = page.getByTestId("lock-field");
  for (const left of [7, 6]) {
    await field.fill("wrong");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("lock-error")).toHaveText(
      `Wrong passphrase. ${left} attempts remaining`,
    );
    await expect(field).toHaveValue("");
  }
  await field.fill("wrong");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-error")).toHaveText(
    "Wrong passphrase. Too many attempts. Try again in 1 minute.",
  );
  await expect(field).toBeDisabled();
  await expect(page.getByTestId("lock-submit")).toBeDisabled();
  expect(await world(page, (w) => w.lock.failedAttempts)).toBe(3);
});

test("lock screen: a wait and the count survive a restart, eight failures leave Forgot passphrase", async ({ page }) => {
  await open(page, "locked-throttled");
  await expect(page.getByTestId("lock-error")).toHaveText("Too many attempts. Try again in 1 minute.");
  await expect(page.getByTestId("lock-field")).toBeDisabled();
  await open(page, "locked-disabled");
  await expect(page.getByTestId("lock-error")).toHaveText(
    "Too many incorrect attempts. Restore the wallet with your recovery phrase to set a new passphrase.",
  );
  await expect(page.getByTestId("lock-field")).toBeDisabled();
  await expect(page.getByTestId("lock-forgot")).toBeFocused();
});

test("the lock screen explains how to unlock in plain words", async ({ page }) => {
  await open(page, "locked");
  await expect(page.getByTestId("lock-field")).toHaveAccessibleDescription("Enter your passphrase to unlock your wallet.");
});

test("For mixing only, then the unlock sheet unlocks fully (QT-112, D12)", async ({ page }) => {
  await open(page, "locked");
  await page.getByTestId("lock-mixing-only").check();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  expect(await world(page, (w) => w.lock.state)).toBe("unlockedMixingOnly");
  await page.getByTestId("status-unlock").click();
  await expect(page.getByTestId("unlock-sheet-field")).toBeFocused();
  await page.getByTestId("unlock-sheet-field").fill("wrong");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("unlock-sheet-error")).toContainText("7 attempts remaining");
  await page.getByTestId("unlock-sheet-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("unlock-sheet")).toHaveCount(0);
  await expect(page.getByTestId("status-bar")).toContainText("Unlocked");
  await expect(page.getByTestId("status-unlock")).toHaveCount(0);
});

test("Forgot passphrase: which wallet, what happens, a mismatch, the new passphrase (IOS-013/014)", async ({ page }) => {
  await open(page, "locked-two-wallets");
  await page.getByTestId("lock-forgot").click();
  await expect(page.getByTestId("forgot-passphrase")).toBeVisible();
  await expect(page.getByTestId("forgot-wallet")).toHaveCount(2);
  await page.getByTestId("forgot-wallet").first().click();
  await expect(page.getByTestId("forgot-consequences")).toContainText("Savings will be watch-only");
  await page.getByTestId("forgot-accept").click();

  // The other wallet's phrase is valid but does not derive this one.
  await page.getByTestId("forgot-phrase-input").fill(SECOND_PHRASE);
  await page.getByTestId("forgot-continue").click();
  await page.getByTestId("forgot-new-new").fill("brand new");
  await page.getByTestId("forgot-new-repeat").fill("brand new");
  await page.getByTestId("forgot-new-submit").click();
  await expect(page.getByTestId("forgot-error")).toHaveText("This recovery phrase does not belong to the selected wallet.");
  // The phrase was dropped with the attempt.
  await expect(page.getByTestId("forgot-phrase-input")).toHaveValue("");

  // Back from the new passphrase keeps the phrase as typed.
  await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
  await page.getByTestId("forgot-continue").click();
  await page.getByTestId("forgot-back").click();
  await expect(page.getByTestId("forgot-phrase-input")).toHaveValue(MAIN_PHRASE);
  await expect(page.getByTestId("forgot-continue")).toBeEnabled();
  await page.getByTestId("forgot-continue").click();
  await page.getByTestId("forgot-new-new").fill("brand new");
  await page.getByTestId("forgot-new-repeat").fill("brand new");
  await page.getByTestId("forgot-new-submit").click();
  await expect(page.getByTestId("forgot-done")).toHaveText("Your passphrase was reset.");
  await expect(page.getByTestId("forgot-watch-only")).toContainText("Savings");
  // The recovery unlocked the vault: the lock screen is gone, the sheet still says what happened.
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await page.getByTestId("forgot-close").click();
  await expect(page.getByTestId("forgot-passphrase")).toHaveCount(0);
  expect(await world(page, (w) => w.lock.walletsWithSecrets)).toEqual([FIXTURE_WALLET_ID]);
  const savings = await world(page, (w) => w.wallets.find((x) => x.summary.name === "Savings")!.summary);
  expect(savings.watchOnly).toBe(true);

  // The new passphrase unlocks; the old one does not.
  await command(page, { kind: "lock" });
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-error")).toContainText("Wrong passphrase");
  await page.getByTestId("lock-field").fill("brand new");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
});

test("secret surfaces wait until the window is protected, and stay closed when it cannot be (D27)", async ({ page }) => {
  const errors = await open(page, "funded");
  const hold = () => page.evaluateHandle(() => window.__dwFixture!.hold("shell_sync"));
  // Add Wallet: Welcome holds no phrase and shows at once; the phrase field waits for the native
  // call, with Back to leave.
  await command(page, { kind: "addWallet" });
  await expect(page.getByTestId("onboarding-create")).toBeVisible();
  expect(await secretShown(page)).toBe(false);
  let release = await hold();
  await page.getByTestId("onboarding-restore").click();
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await expect(page.getByTestId("restore-input")).toHaveCount(0);
  await page.getByTestId("onboarding-back").click();
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  await release.evaluate((r) => r());
  release = await hold();
  await page.getByTestId("onboarding-restore").click();
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await release.evaluate((r) => r());
  await expect(page.getByTestId("onboarding-restorePhrase")).toBeVisible();
  await expect(page.getByTestId("protection-pending")).toHaveCount(0);
  await page.getByTestId("onboarding-back").click();
  await page.getByTestId("onboarding-cancel").click();
  await expect(page.getByTestId("onboarding")).toHaveCount(0);
  await protectionEnded(page);

  // Show Recovery Phrase: no passphrase field until then.
  release = await hold();
  await command(page, { kind: "recoveryPhrase" });
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await expect(page.getByTestId("recovery-passphrase-field")).toHaveCount(0);
  await release.evaluate((r) => r());
  await expect(page.getByTestId("recovery-passphrase-field")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("recovery-phrase")).toHaveCount(0);
  await protectionEnded(page);

  // A refusal keeps the sheet closed to secrets; Try again asks once more.
  await page.evaluate(() => window.__dwFixture!.fail("shell_sync", "none"));
  await command(page, { kind: "recoveryPhrase" });
  await expect(page.getByTestId("protection-failed")).toBeVisible();
  await expect(page.getByTestId("phrase-copy")).toHaveCount(0);
  await expect(page.getByTestId("recovery-passphrase-field")).toHaveCount(0);
  await axe(page);
  await page.evaluate(() => window.__dwFixture!.fail("shell_sync", null));
  await page.getByTestId("protection-retry").click();
  await expect(page.getByTestId("recovery-passphrase-field")).toBeVisible();
  await expect(page.getByTestId("protection-failed")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("only the latest protection request counts: an older answer opens nothing (D27)", async ({ page }) => {
  await open(page, "funded");
  const hold = () => page.evaluateHandle(() => window.__dwFixture!.hold("shell_sync"));
  const syncs = () => calls(page).then((c) => c.filter((n) => n === "shell_sync").length);
  // Open (held), close and open again: the close's "off" waits behind the first "on".
  const before = await syncs();
  const first = await hold();
  await command(page, { kind: "recoveryPhrase" });
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("recovery-phrase")).toHaveCount(0);
  await protectionEnded(page);
  await command(page, { kind: "recoveryPhrase" });
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  // The first answer arrives while "off" is still on its way: the sheet keeps waiting.
  const off = await hold();
  await first.evaluate((r) => r());
  await expect.poll(syncs).toBe(before + 2);
  // Rendered after the first answer was handled.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await expect(page.getByTestId("recovery-passphrase-field")).toHaveCount(0);
  await off.evaluate((r) => r());
  await expect(page.getByTestId("recovery-passphrase-field")).toBeVisible();
});

test("Forgot passphrase waits until the window is protected (D27)", async ({ page }) => {
  await open(page, "locked-two-wallets");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shell_sync"));
  await page.getByTestId("lock-forgot").click();
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await expect(page.getByTestId("forgot-wallet")).toHaveCount(0);
  await expect(page.getByTestId("forgot-phrase-input")).toHaveCount(0);
  await release.evaluate((r) => r());
  await expect(page.getByTestId("forgot-wallet")).toHaveCount(2);
});

test("Forgot passphrase is hidden when the vault holds no wallet's secrets", async ({ page }) => {
  await open(page, "funded");
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    fixture.world.lock = { ...fixture.world.lock, walletsWithSecrets: [] };
  });
  await command(page, { kind: "lock" });
  await expect(page.getByTestId("lock-field")).toBeVisible();
  await expect(page.getByTestId("lock-forgot")).toHaveCount(0);
});

test("Show Recovery Phrase: copy only revealed words, warn on retry and never display clipboard errors", async ({ page }) => {
  await open(page, "funded");
  await command(page, { kind: "recoveryPhrase" });
  const trigger = page.getByTestId("phrase-copy");
  await expect(page.getByTestId("recovery-passphrase-field")).toBeVisible();
  await expect(trigger).toHaveCount(0);
  await page.getByTestId("recovery-passphrase-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  const writes = await page.evaluateHandle(() => {
    const attempts: string[] = [];
    navigator.clipboard.writeText = async (text) => {
      attempts.push(text);
      if (attempts.length === 1) throw Error(`clipboard refused: ${text}`);
    };
    return attempts;
  });
  await trigger.click();
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
  expect(await writes.jsonValue()).toEqual([]);
  await trigger.click();
  const confirm = page.getByTestId("phrase-copy-confirm");
  await expect.poll(() => secretShown(page)).toBe(true);
  await confirm.click();
  await expect(page.getByRole("alert")).toHaveText("Could not copy");
  await expect(page.getByTestId("recovery-phrase")).not.toContainText("clipboard refused");
  await expect(confirm).toHaveCount(0);
  await trigger.click();
  expect(await writes.jsonValue()).toEqual([MAIN_PHRASE]);
  await confirm.click();
  await expect(page.getByTestId("recovery-phrase")).toContainText("Copied. After pasting");
  await page.getByTestId("recovery-done").click();
  await expect(trigger).toHaveCount(0);
  expect(await writes.jsonValue()).toEqual([MAIN_PHRASE, MAIN_PHRASE]);
});

test("Show Recovery Phrase: the passphrase, then the words; closing drops them (IOS-003/108)", async ({ page }) => {
  await open(page, "two-wallets");
  await command(page, { kind: "recoveryPhrase" });
  await expect(page.getByTestId("recovery-phrase")).toBeVisible();
  // Protected from the sheet's start, before the phrase can show (D15).
  await expect.poll(() => secretShown(page)).toBe(true);
  // The window's wallet is chosen; the warning comes first.
  await expect(page.getByTestId("recovery-passphrase-field")).toBeFocused();
  await page.getByTestId("recovery-passphrase-field").fill("wrong");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recovery-passphrase-error")).toContainText("Wrong passphrase");
  await expect(page.getByTestId("recovery-words")).toHaveCount(0);
  await page.getByTestId("recovery-passphrase-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recovery-words").locator(".phrase-word")).toHaveText(MAIN_PHRASE.split(" "));
  await expect.poll(() => secretShown(page)).toBe(true);
  await page.getByTestId("recovery-done").click();
  await expect(page.getByTestId("recovery-phrase")).toHaveCount(0);
  await expect.poll(() => secretShown(page)).toBe(false);

  // The other wallet's, from Settings.
  await selectWallet(page, { id: SECOND_WALLET_ID });
  await command(page, { kind: "navigate", route: "settings" });
  await page.getByTestId("settings-tabs-wallets").click();
  await page.getByTestId("settings-recovery-phrase").click();
  await page.getByTestId("recovery-passphrase-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recovery-words").locator(".phrase-word")).toHaveText(SECOND_PHRASE.split(" "));
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("recovery-phrase")).toHaveCount(0);

  // Asked for while locked, it is dropped.
  await command(page, { kind: "lock" });
  await command(page, { kind: "recoveryPhrase" });
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("recovery-phrase")).toHaveCount(0);
});

/** Each surface's states, each checked with axe (one test per surface and theme). */
const AXE_SURFACES: Record<string, (page: Page, theme: Theme) => Promise<void>> = {
  create: async (page, theme) => {
    await open(page, "no-wallet", theme);
    await axe(page);
    await page.getByTestId("onboarding-create").click();
    await axe(page);
    await choosePassphrase(page, "Fixture pass 42!");
    await page.getByTestId("onboarding-showPhrase").waitFor();
    await axe(page);
    await page.getByTestId("onboarding-written-down").check();
    await page.getByTestId("onboarding-phrase-continue").click();
    await page.getByTestId("onboarding-verifyPhrase").waitFor();
    await axe(page);
    await verify(page, CREATED_12);
    await page.getByTestId("onboarding-done").waitFor();
    await axe(page);
  },
  restore: async (page, theme) => {
    await open(page, "no-wallet-vault", theme);
    await page.getByTestId("onboarding-restore").click();
    await page.getByTestId("restore-input").fill("enjoy congxx layer");
    await page.getByTestId("restore-problem").waitFor();
    await axe(page);
    await page.getByTestId("restore-input").fill(CORE_ONLY_PHRASE);
    await page.getByTestId("restore-core-only").waitFor();
    await axe(page);
    await page.getByTestId("restore-core-confirm").check();
    await page.getByTestId("restore-advanced").click();
    await page.getByTestId("restore-scan-date").check();
    await axe(page);
  },
  "lock and Forgot passphrase": async (page, theme) => {
    await open(page, "locked-disabled", theme);
    await axe(page);
    await page.getByTestId("lock-forgot").click();
    await page.getByTestId("forgot-phrase-input").waitFor();
    await axe(page);
    await open(page, "locked-two-wallets", theme);
    await page.getByTestId("lock-forgot").click();
    await page.getByTestId("forgot-wallet").first().waitFor();
    await axe(page);
    await page.getByTestId("forgot-wallet").first().click();
    await axe(page);
  },
  "recovery phrase, unlock sheet and Settings": async (page, theme) => {
    await open(page, "two-wallets", theme);
    await command(page, { kind: "recoveryPhrase" });
    await page.getByTestId("recovery-passphrase-field").fill(FIXTURE_PASSPHRASE);
    await page.keyboard.press("Enter");
    await page.getByTestId("recovery-words").waitFor();
    await axe(page);
    await page.keyboard.press("Escape");
    await command(page, { kind: "navigate", route: "settings" });
    await axe(page);
    await open(page, "locked", theme);
    await page.getByTestId("lock-mixing-only").check();
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.keyboard.press("Enter");
    await page.getByTestId("status-unlock").click();
    await page.getByTestId("unlock-sheet-field").waitFor();
    await axe(page);
  },
};

for (const theme of FUNCTIONAL_THEMES) {
  for (const [surface, run] of Object.entries(AXE_SURFACES)) {
    test(`axe ${theme}: ${surface}, 0 serious issues`, async ({ page }) => {
      await run(page, theme);
    });
  }
}
