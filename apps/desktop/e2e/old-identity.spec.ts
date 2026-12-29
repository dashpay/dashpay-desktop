import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// #2095: a username moves here from an identity this wallet doesn't hold, with one of that
// identity's private keys, used once and never stored.

const sheet = (page: Page) => page.getByTestId("old-identity-sheet");
const problem = (page: Page) => page.getByTestId("old-identity-problem");
const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, cmd);

async function openProfile(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("page-profile")).toBeVisible();
  return errors;
}

async function lookUp(page: Page, key: string) {
  await page.getByTestId("old-identity-key").fill(key);
  await page.keyboard.press("Enter");
}

test("My profile: a username joins the ones already here, and the main one stays", async ({ page }) => {
  const errors = await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  await expect(page.getByTestId("old-identity-key")).toBeFocused();
  await expect(sheet(page)).toContainText("Only the username moves");
  await lookUp(page, "fixture-key-dave");

  const names = page.getByTestId("old-identity-name");
  expect(await names.count()).toBeGreaterThan(1);
  await expect(names.first().getByRole("radio")).toBeFocused();
  await expect(names.first().getByRole("radio")).not.toBeChecked();
  await expect(page.getByTestId("old-identity-move")).toBeDisabled();
  await expect(sheet(page)).toContainText("Only the username moves");
  await sheet(page).locator('[data-testid="old-identity-name"][data-name="000"]').getByRole("radio").check();
  await page.getByTestId("old-identity-move").click();
  await expect(page.getByTestId("old-identity-done")).toContainText("@000 now belongs to your identity");
  await expect(page.getByTestId("old-identity-finish")).toBeFocused();

  await page.getByTestId("old-identity-another").click();
  await expect(sheet(page).locator('[data-name="000"]')).toHaveCount(0);
  await names.first().getByRole("radio").check();
  await page.getByTestId("old-identity-move").click();
  await page.getByTestId("old-identity-finish").click();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("old-identity-open")).toBeFocused();
  await expect(page.getByTestId("profile-name-row")).toHaveCount(3);
  await expect(page.getByTestId("profile-username")).toHaveText("@alice");
  expect(await calls(page, "old_identity_transfer")).toBe(2);
  expect(await calls(page, "marketplace_transfer")).toBe(0);
  expect(errors).toEqual([]);
});

test("a wallet without a username gets its first one", async ({ page }) => {
  const errors = await openProfile(page, "dashpay-no-username");
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-carol");
  await expect(page.getByTestId("old-identity-only-name")).toContainText("@coffee");
  await expect(page.getByTestId("old-identity-name")).toHaveCount(0);
  await expect(page.getByTestId("old-identity-move")).toBeFocused();
  await page.getByTestId("old-identity-move").click();
  await expect(page.getByTestId("old-identity-done")).toContainText("@coffee");
  await page.getByTestId("old-identity-finish").click();
  await expect(page.getByTestId("profile-username")).toHaveText("@coffee");
  expect(errors).toEqual([]);
});

test("each key that can't move a username says why, and the next key clears it", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  for (const [key, text] of [
    ["not a key", "That isn’t a private key"],
    ["fixture-key-mainnet", "different network"],
    ["fixture-key-address", "No identity uses this key"],
    ["fixture-key-master", "Master key"],
    ["fixture-key-transfer", "can’t move usernames"],
    ["fixture-key-empty", "doesn’t own a username"],
  ]) {
    await lookUp(page, key);
    await expect(problem(page)).toContainText(text);
    await page.getByTestId("old-identity-key").fill("");
    await expect(problem(page)).toBeEmpty();
  }
  expect(await calls(page, "old_identity_transfer")).toBe(0);
});

test("a refusal on screen follows a change of language", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-master");
  await expect(problem(page)).toContainText("Master key");
  await page.evaluate(() => window.__dwFixture!.setLanguage("de"));
  await expect(problem(page)).toContainText("Das ist der Master-Schlüssel der alten Identität");
});

test("an unconfirmed move says so and can be tried again; Back forgets the key", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-carol");
  await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", "artifact"));
  await page.getByTestId("old-identity-move").click();
  await expect(problem(page)).toContainText("isn’t confirmed yet");
  await page.keyboard.press("Escape");
  await expect.poll(() => calls(page, "refresh_usernames")).toBe(1);
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-carol");
  await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", "credits"));
  await page.getByTestId("old-identity-move").click();
  await expect(problem(page)).toContainText("too low for the network fee");
  await page.getByTestId("old-identity-back").click();
  await expect(page.getByTestId("old-identity-key")).toHaveValue("");
  await expect(problem(page)).toBeEmpty();
  await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", null));
  await lookUp(page, "fixture-key-carol");
  await page.getByTestId("old-identity-move").click();
  await expect(page.getByTestId("old-identity-done")).toBeVisible();
});

test("a later try that fails without a reason keeps an unanswered move open", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-carol");
  const move = page.getByTestId("old-identity-move");
  await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", "none"));
  await move.click();
  await expect(problem(page)).toContainText("The username didn’t move");
  await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", "artifact"));
  await move.click();
  await expect(problem(page)).toContainText("isn’t confirmed yet");
  await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", "none"));
  await move.click();
  await expect.poll(() => calls(page, "old_identity_transfer")).toBe(3);
  await expect(move).toBeEnabled();
  await expect(problem(page)).toContainText("isn’t confirmed yet");
});

test("the marketplace shows a username it listed as this wallet's once it moved", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("profile-marketplace").click();
  const coffee = page.getByTestId("marketplace-name-coffee");
  await expect(coffee).toBeVisible();
  await expect(coffee).not.toContainText("Yours");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-carol");
  await page.getByTestId("old-identity-move").click();
  await page.getByTestId("old-identity-finish").click();
  await page.getByTestId("profile-marketplace").click();
  await page.getByTestId("marketplace-view-all").click();
  await expect(coffee).toContainText("Yours");
});

test("a wallet without its keys gets no offer", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-one-username", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    const w = window.__dwFixture!.world.wallets[0];
    w.summary = { ...w.summary, watchOnly: true };
    window.__dwFixture!.emit({ kind: "walletLoadChanged", network: "testnet", walletId: w.summary.walletId, loaded: true });
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("profile-username")).toHaveText("@alice");
  await expect(page.getByTestId("old-identity-offer")).toHaveCount(0);
});

test("a move under way is sent once and holds the sheet open", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  await lookUp(page, "fixture-key-carol");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("old_identity_transfer"));
  const move = page.getByTestId("old-identity-move");
  await move.click();
  await expect(move).toHaveText("Moving…");
  await expect(move).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(sheet(page)).toBeVisible();
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("old-identity-done")).toBeVisible();
  expect(await calls(page, "old_identity_transfer")).toBe(1);
});

test("locking the wallet drops the sheet and its key", async ({ page }) => {
  await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  await page.getByTestId("old-identity-key").fill("fixture-key-carol");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await unlock(page);
  await expect(sheet(page)).toHaveCount(0);
});

async function unlock(page: Page) {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-field")).toHaveCount(0);
}

for (const answer of ["done", "lost"] as const) {
  test(`a move the lock cut off shows the username after the unlock (answer ${answer})`, async ({ page }) => {
    const errors = await openProfile(page, "dashpay-one-username");
    await page.getByTestId("old-identity-open").click();
    await lookUp(page, "fixture-key-carol");
    if (answer === "lost") await page.evaluate(() => window.__dwFixture!.fail("old_identity_transfer", "artifact"));
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("old_identity_transfer"));
    await page.getByTestId("old-identity-move").click();
    await expect(page.getByTestId("old-identity-move")).toHaveText("Moving…");
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-field").waitFor();
    await expect(sheet(page)).toHaveCount(0);
    await release.evaluate((resume) => resume());
    await page.waitForTimeout(300);
    expect(await calls(page, "refresh_usernames")).toBe(0);
    await unlock(page);
    await expect(sheet(page)).toHaveCount(0);
    await expect.poll(() => calls(page, "refresh_usernames")).toBe(1);
    await expect(page.getByTestId("profile-name-row")).toHaveCount(answer === "done" ? 2 : 1);
    expect(await calls(page, "old_identity_transfer")).toBe(1);
    expect(errors).toEqual([]);
  });
}

test("a key being looked up when the wallet locks shows nothing after the unlock", async ({ page }) => {
  const errors = await openProfile(page, "dashpay-one-username");
  await page.getByTestId("old-identity-open").click();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("old_identity_check"));
  await lookUp(page, "fixture-key-carol");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").waitFor();
  await release.evaluate((resume) => resume());
  await unlock(page);
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(sheet(page)).toHaveCount(0);
  await page.getByTestId("old-identity-open").click();
  await expect(page.getByTestId("old-identity-key")).toHaveValue("");
  expect(errors).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`the offer and every step pass axe (${theme})`, async ({ page }) => {
    await openProfile(page, "dashpay-one-username", theme);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("old-identity-open").click();
    await lookUp(page, "fixture-key-master");
    await expect(problem(page)).toContainText("Master key");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await lookUp(page, "fixture-key-dave");
    await expect(page.getByTestId("old-identity-move")).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("old-identity-name").first().getByRole("radio").check();
    await page.getByTestId("old-identity-move").click();
    await expect(page.getByTestId("old-identity-done")).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
  });
}
