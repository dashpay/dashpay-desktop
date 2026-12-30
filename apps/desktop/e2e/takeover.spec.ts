import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";
import { lookUpMaster } from "./takeoverSteps";

// "Already have a username?": a wallet without an identity takes over one made in another app, with
// that identity's Master key, used once and never stored.

const sheet = (page: Page) => page.getByTestId("takeover-sheet");
const problem = (page: Page) => page.getByTestId("takeover-problem");
const confirm = (page: Page) => page.getByTestId("takeover-confirm");
const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, cmd);

async function openJoin(page: Page, scenario = "dashpay-no-identity", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await expect(page.getByTestId("join-takeover")).toBeVisible();
  return errors;
}

async function unlock(page: Page) {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-field")).toHaveCount(0);
}

test("the Master key alone brings every username and the balance here", async ({ page }) => {
  const errors = await openJoin(page);
  await page.getByTestId("join-takeover").click();
  await expect(page.getByTestId("takeover-key")).toBeFocused();
  await page.getByTestId("takeover-key").fill("fixture-key-old");
  await page.keyboard.press("Enter");
  await expect(confirm(page)).toBeFocused();
  await expect(page.getByTestId("takeover-names")).toContainText("@nora, @nora-shop, @tea");
  await expect(page.getByTestId("takeover-balance")).toContainText("0.2936 tDASH");
  await expect(page.getByTestId("takeover-fee")).toContainText("0.00436 tDASH");
  await expect(sheet(page)).toContainText("Its old keys stop working");
  await expect(page.getByTestId("takeover-contacts")).toHaveCount(0);
  await authorize(page, confirm(page));
  await expect(page.getByTestId("takeover-done")).toContainText("This wallet now has @nora, @nora-shop, @tea.");
  await page.getByTestId("takeover-profile").click();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("profile-name-row")).toHaveCount(3);
  expect(await calls(page, "take_over_identity")).toBe(1);
  expect(errors).toEqual([]);
});

test("a wallet without any Dash can do it too", async ({ page }) => {
  await page.goto(fixtureUrl("empty-activity", "light"));
  await page.getByTestId("sidebar-joinDashPay").click();
  await lookUpMaster(page, "fixture-key-old");
  await authorize(page, confirm(page));
  await expect(page.getByTestId("takeover-done")).toBeVisible();
  await page.getByTestId("takeover-finish").focus();
  await page.keyboard.press("Enter");
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("page-joinDashPay").locator("h1")).toBeFocused();
});

test("Settings ▸ Advanced ▸ Identities offers it where a search finds nothing", async ({ page }) => {
  await openJoin(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-tabs-advanced").click();
  await page.getByTestId("identities-takeover").click();
  await page.getByTestId("takeover-key").fill("fixture-key-old");
  await page.keyboard.press("Enter");
  await authorize(page, confirm(page));
  await expect(page.getByTestId("takeover-done")).toBeVisible();
  await page.getByTestId("takeover-finish").click();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("identity-row")).toHaveCount(1);
  await expect(page.getByTestId("identities-takeover")).toHaveCount(0);
  await expect(page.locator(".app-pages main h1")).toBeFocused();
});

test("contacts of the old wallet get a warning; an identity without usernames moves by its ID", async ({ page }) => {
  await openJoin(page);
  await lookUpMaster(page, "fixture-key-friends");
  await expect(page.getByTestId("takeover-contacts")).toContainText("You can’t pay this identity’s contacts");
  await page.getByTestId("takeover-back").click();
  await expect(page.getByTestId("takeover-key")).toHaveValue("");
  await page.getByTestId("takeover-key").fill("fixture-key-nameless");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("takeover-identity")).toBeVisible();
  await expect(page.getByTestId("takeover-names")).toHaveCount(0);
  await authorize(page, confirm(page));
  await expect(page.getByTestId("takeover-done")).toContainText("Your identity now belongs to this wallet.");
});

test("each key that can't bring its identity says why, in the language shown, and the next key clears it", async ({ page }) => {
  await openJoin(page);
  await page.getByTestId("join-takeover").click();
  for (const [key, text] of [
    ["not a key", "That isn’t a private key"],
    ["fixture-key-mainnet", "different network"],
    ["fixture-key-address", "No identity uses this key"],
    ["fixture-key-high", "isn’t its Master key"],
    ["fixture-key-replaced", "was replaced"],
    ["fixture-key-left", "moved to another one"],
    ["fixture-key-many", "more than 10 active keys"],
  ]) {
    await page.getByTestId("takeover-key").fill(key);
    await page.keyboard.press("Enter");
    await expect(problem(page)).toContainText(text);
    await page.getByTestId("takeover-key").fill("");
    await expect(problem(page)).toBeEmpty();
  }
  await page.getByTestId("takeover-key").fill("fixture-key-high");
  await page.keyboard.press("Enter");
  const english = "This key belongs to the identity";
  await expect(problem(page)).toContainText(english);
  await page.evaluate(() => window.__dwFixture!.setLanguage("de"));
  await expect(problem(page)).not.toContainText(english);
  await expect(problem(page)).not.toBeEmpty();
  expect(await calls(page, "take_over_identity")).toBe(0);
});

test("a move cancelled at the passphrase sends nothing and stays on the review", async ({ page }) => {
  await openJoin(page);
  await lookUpMaster(page, "fixture-key-old");
  await confirm(page).click();
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(confirm(page)).toBeEnabled();
  await expect(problem(page)).toBeEmpty();
  expect(await calls(page, "take_over_identity")).toBe(0);
});

test("too little balance is said; an unconfirmed move can be tried again and never says that nothing moved", async ({ page }) => {
  await openJoin(page);
  await lookUpMaster(page, "fixture-key-poor");
  await authorize(page, confirm(page));
  await expect(problem(page)).toContainText("too low for the network fee");
  await page.getByTestId("takeover-back").click();
  await page.getByTestId("takeover-key").fill("fixture-key-old");
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.__dwFixture!.fail("take_over_identity", "none"));
  await authorize(page, confirm(page));
  await expect(problem(page)).toHaveText("The identity didn’t move. Go back and check the key again.");
  await page.evaluate(() => window.__dwFixture!.fail("take_over_identity", "artifact"));
  await authorize(page, confirm(page));
  await expect(problem(page)).toContainText("isn’t confirmed yet");
  await page.evaluate(() => window.__dwFixture!.fail("take_over_identity", "none"));
  await authorize(page, confirm(page));
  await expect.poll(() => calls(page, "take_over_identity")).toBe(4);
  await expect(confirm(page)).toBeEnabled();
  await expect(problem(page)).toContainText("isn’t confirmed yet");
  await page.evaluate(() => window.__dwFixture!.fail("take_over_identity", null));
  await authorize(page, confirm(page));
  await expect(page.getByTestId("takeover-done")).toBeVisible();
});

test("a move under way is sent once and holds the sheet open", async ({ page }) => {
  await openJoin(page);
  await lookUpMaster(page, "fixture-key-old");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("take_over_identity"));
  await authorize(page, confirm(page));
  await expect(confirm(page)).toHaveText("Moving…");
  await expect(confirm(page)).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(sheet(page)).toBeVisible();
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("takeover-done")).toBeVisible();
  expect(await calls(page, "take_over_identity")).toBe(1);
});

test("a lock drops the sheet and its key, and a move it cut off shows after the unlock", async ({ page }) => {
  const errors = await openJoin(page);
  await page.getByTestId("join-takeover").click();
  await page.getByTestId("takeover-key").fill("fixture-key-old");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await unlock(page);
  await expect(sheet(page)).toHaveCount(0);

  await lookUpMaster(page, "fixture-key-old");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("take_over_identity"));
  await authorize(page, confirm(page));
  await expect(confirm(page)).toHaveText("Moving…");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").waitFor();
  await release.evaluate((resume) => resume());
  await unlock(page);
  await expect(sheet(page)).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("profile-name-row")).toHaveCount(3);
  expect(await calls(page, "take_over_identity")).toBe(1);
  expect(errors).toEqual([]);
});

test("a payment address of the old wallet in the profile is named once the sync has read it, and put right in one press", async ({ page }) => {
  await openJoin(page);
  await lookUpMaster(page, "fixture-key-old");
  await authorize(page, confirm(page));
  await page.getByTestId("takeover-finish").click();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await expect.poll(() => calls(page, "dashpay_unowned_tip_addresses")).toBeGreaterThan(0);
  const notice = page.getByTestId("own-address-notice");
  await expect(notice).toHaveCount(0);
  // The identity comes without its profile; the engine's next sync reads that and says so.
  await page.evaluate((id) => {
    const { world, emit } = window.__dwFixture!;
    const dp = world.dashpay!;
    (dp.tips ??= {})[id] = { revision: "3", core: "y" + "x".repeat(33), platform: null, shielded: null };
    dp.unowned = { [id]: ["core"] };
    emit({ kind: "platform", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, change: { domain: "identities" } });
  }, IDENTITY.judy);
  await expect(notice).toContainText("Payments to @nora may go to someone else");
  await authorize(page, page.getByTestId("own-address-fix"));
  await expect(notice).toHaveCount(0);
  expect(await calls(page, "dashpay_replace_tip_addresses")).toBe(1);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`the offer and every step pass axe (${theme})`, async ({ page }) => {
    await openJoin(page, "dashpay-no-identity", theme);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await lookUpMaster(page, "fixture-key-high");
    await expect(problem(page)).not.toBeEmpty();
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("takeover-key").fill("fixture-key-friends");
    await page.keyboard.press("Enter");
    await expect(confirm(page)).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, confirm(page));
    await expect(page.getByTestId("takeover-done")).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
  });
}
