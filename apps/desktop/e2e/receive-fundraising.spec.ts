import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, THEMES, trackPageErrors } from "./helpers";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { FUNDRAISING_ADDRESS, FUNDRAISING_KEY } from "../src/fixture/shielded";
import { CREATED_12 } from "../src/fixture/vault";

// Receive ▸ Shielded ▸ "Set up a fundraiser": which wallet, what the viewing key shows, the passphrase,
// then the address and the key. The engine's side (the address, the key's encoding, a payment to the
// address counted and spent) is tested in Rust (dw-engine `shielded_fundraising*.rs`).

/** Runs on the page once the wallet is up, before Receive opens. */
async function openSheet(page: Page, theme: (typeof THEMES)[number] = "light", prepare?: () => void, scenario = "funded") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("hero").waitFor();
  if (prepare) await page.evaluate(prepare);
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  await page.getByTestId("fundraising-open").click();
  const sheet = page.getByTestId("fundraising");
  await expect(sheet.getByTestId("fundraising-use-wallet")).toBeEnabled();
  return { errors, sheet };
}

async function toPassphrase(page: Page) {
  const sheet = page.getByTestId("fundraising");
  await sheet.getByTestId("fundraising-use-wallet").click();
  await sheet.getByTestId("fundraising-continue").click();
  return sheet.getByTestId("fundraising-passphrase-field");
}

async function showKey(page: Page) {
  const field = await toPassphrase(page);
  await field.fill(FIXTURE_PASSPHRASE);
  await field.press("Enter");
  await expect(page.getByTestId("fundraising-key-value")).toHaveText(FUNDRAISING_KEY);
}

const called = (page: Page, command: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, command);
const setLock = (page: Page, state: "locked" | "unlockedMixingOnly") =>
  page.evaluate((next) => {
    const f = window.__dwFixture!;
    f.world.lock = { ...f.world.lock, state: next };
    f.emit({ kind: "vaultLockState", network: f.world.launch.network.dirName, state: next });
  }, state);

for (const theme of THEMES)
  test(`the steps say what becomes public before the address and the key show (${theme})`, async ({ page }) => {
    const { errors, sheet } = await openSheet(page, theme);
    await expect(sheet.getByTestId("fundraising-wallet")).toHaveText(
      "This wallet's Shielded balance has been used before. 3 past payments, change included, would be public too, so a separate wallet is better.",
    );
    expect(await seriousAxeViolations(page)).toEqual([]);

    await sheet.getByTestId("fundraising-use-wallet").click();
    await expect(sheet.getByTestId("fundraising-continue")).toBeFocused();
    const terms = sheet.getByTestId("fundraising-terms");
    await expect(terms.getByRole("listitem")).toHaveCount(5);
    await expect(terms).toContainText("every payment and token that reaches this wallet's Shielded balance, at any of its addresses, past and future");
    await expect(terms).toContainText("can show how much you sent");
    await expect(terms).toContainText("Send uses the Shielded balance first unless you pick the Dash wallet.");
    await expect(terms).toContainText("Anyone who has another of this wallet's Shielded addresses can tell the fundraiser is yours.");
    await expect(terms).toContainText("You can't take it back");
    expect(await seriousAxeViolations(page)).toEqual([]);

    await sheet.getByTestId("fundraising-continue").click();
    const field = sheet.getByTestId("fundraising-passphrase-field");
    await expect(field).toBeFocused();
    await field.fill("not it");
    await field.press("Enter");
    await expect(sheet.getByTestId("fundraising-passphrase-error")).not.toBeEmpty();
    expect(await called(page, "reveal_shielded_viewing_key")).toBe(0);
    expect(await page.content()).not.toContain(FUNDRAISING_KEY);

    await field.fill(FIXTURE_PASSPHRASE);
    await field.press("Enter");
    await expect(sheet.getByTestId("fundraising-address")).toHaveText(FUNDRAISING_ADDRESS);
    await expect(sheet.getByTestId("fundraising-key-value")).toHaveText(FUNDRAISING_KEY);
    await expect(sheet.getByTestId("fundraising-copy-address")).toBeFocused();
    await expect(page.getByTestId("shielded-receive-address")).not.toContainText(FUNDRAISING_ADDRESS);
    expect(await called(page, "reveal_shielded_viewing_key")).toBe(1);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await sheet.getByTestId("fundraising-done").click();
    await expect(sheet).toHaveCount(0);
    expect(await page.content()).not.toContain(FUNDRAISING_KEY);
    expect(errors).toEqual([]);
  });

test("both values copy, and the key stays while the user is at the fundraiser page", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]).catch(() => {});
  const { errors, sheet } = await openSheet(page);
  await page.evaluate(() => {
    const w = window as unknown as { __clip: string };
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (text: string) => void (w.__clip = text) } });
  });
  const clip = () => page.evaluate(() => (window as unknown as { __clip: string }).__clip);
  await showKey(page);
  await sheet.getByTestId("fundraising-copy-address").click();
  await expect.poll(clip).toBe(FUNDRAISING_ADDRESS);
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expect(sheet.getByTestId("fundraising-key-value")).toHaveText(FUNDRAISING_KEY);
  await sheet.getByTestId("fundraising-copy-key").click();
  await expect.poll(clip).toBe(FUNDRAISING_KEY);
  expect(errors).toEqual([]);
});

for (const state of ["locked", "unlockedMixingOnly"] as const)
  test(`a lock drops the key (${state})`, async ({ page }) => {
    const { errors } = await openSheet(page);
    await showKey(page);
    await setLock(page, state);
    await expect(page.getByTestId("fundraising-key-value")).toHaveCount(0);
    expect(await page.content()).not.toContain(FUNDRAISING_KEY);
    expect(errors).toEqual([]);
  });

test("closing the sheet while the passphrase is checked shows and redeems nothing", async ({ page }) => {
  const { errors, sheet } = await openSheet(page);
  const field = await toPassphrase(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
  await field.fill(FIXTURE_PASSPHRASE);
  await field.press("Enter");
  await expect.poll(() => called(page, "authorize")).toBe(1);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await release.evaluate((r) => r());
  await expect.poll(() => called(page, "revoke_grant")).toBe(1);
  expect(await called(page, "reveal_shielded_viewing_key")).toBe(0);
  expect(errors).toEqual([]);
});

test("without the window's capture protection no passphrase is asked until Try again brings it", async ({ page }) => {
  const { errors, sheet } = await openSheet(page);
  await page.evaluate(() => window.__dwFixture!.fail("shell_sync", "none"));
  await toPassphrase(page);
  await expect(sheet.getByTestId("protection-failed")).toContainText("will not show the viewing key until it can");
  await expect(sheet.getByTestId("fundraising-passphrase-field")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.fail("shell_sync", null));
  await sheet.getByTestId("protection-retry").click();
  await expect(sheet.getByTestId("fundraising-passphrase-field")).toBeVisible();
  expect(errors).toEqual([]);
});

test("where a recording cannot be kept out, the warning comes before the passphrase", async ({ page }) => {
  const { errors, sheet } = await openSheet(page, "light", () => void (window.__dwFixture!.world.captureUnavailable = true));
  const field = await toPassphrase(page);
  await expect(field).toBeVisible();
  await expect(sheet.getByTestId("fundraising-screen-warning")).toHaveText("Stop any screen sharing or recording, and make sure no one can see your screen.");
  expect(errors).toEqual([]);
});

test("a Trezor added instead opens Home: it has no Shielded balance", async ({ page }) => {
  const { errors, sheet } = await openSheet(page);
  await sheet.getByTestId("fundraising-create-wallet").click();
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-connect").click();
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("page-home")).toBeVisible();
  await page.getByTestId("sidebar-receive").click();
  await expect(page.getByTestId("receive-card")).toBeVisible();
  await expect(sheet).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("an unused wallet is ready to use, and the buttons stay put when that is known", async ({ page }) => {
  const { errors, sheet } = await openSheet(page, "light", () => {
    window.__dwFixture!.world.pending.shielded!.ready = false;
    window.__dwFixture!.world.pending.shielded!.receivedNotes = 0;
  });
  const wallet = sheet.getByTestId("fundraising-wallet");
  const use = sheet.getByTestId("fundraising-use-wallet");
  await expect(wallet).toHaveAttribute("data-state", "checking");
  const before = await use.boundingBox();
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.ready = true));
  await expect(wallet).toHaveAttribute("data-state", "unused", { timeout: 15_000 });
  await expect(wallet).toHaveText("No Dash has come into this wallet's Shielded balance before. Keep the wallet for the fundraiser only.");
  expect(await use.boundingBox()).toEqual(before);
  expect(errors).toEqual([]);
});

test("a check that failed says so, and the answer still comes", async ({ page }) => {
  const { errors, sheet } = await openSheet(page, "light", () => void (window.__dwFixture!.world.pending.shielded!.ready = false), "shielded-pass-failed");
  const wallet = sheet.getByTestId("fundraising-wallet");
  await expect(wallet).toHaveAttribute("data-state", "unchecked");
  await expect(wallet).toContainText("The wallet keeps trying.");
  await page.evaluate(() => void Object.assign(window.__dwFixture!.world.pending.shielded!, { ready: true, lastPassFailed: false }));
  await expect(wallet).toHaveAttribute("data-state", "used", { timeout: 15_000 });
  expect(errors).toEqual([]);
});

test("a separate wallet: Add Wallet, then the same sheet on the new wallet; Cancel leaves Receive as it was", async ({ page }) => {
  const { errors, sheet } = await openSheet(page);
  await sheet.getByTestId("fundraising-create-wallet").click();
  await page.getByTestId("onboarding-cancel").click();
  await expect(page.getByTestId("shielded-receive-section")).toBeVisible();
  await expect(sheet).toHaveCount(0);

  await page.getByTestId("fundraising-open").click();
  await sheet.getByTestId("fundraising-create-wallet").click();
  await page.getByTestId("onboarding-create").click();
  await page.getByTestId("onboarding-written-down").check();
  await page.getByTestId("onboarding-phrase-continue").click();
  for (const label of await page.getByTestId("verify-slot").locator(".verify-slot-label").allTextContents()) {
    const word = CREATED_12.split(" ")[Number(label.replace("Word ", "")) - 1];
    await page.getByTestId("verify-chip").filter({ hasText: new RegExp(`^${word}$`) }).click();
  }
  await page.getByTestId("onboarding-open").click();
  await expect(sheet.getByTestId("fundraising-wallet")).toBeVisible();
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  expect(errors).toEqual([]);
});

test("without the Shielded address there is no way in", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-locked", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-locked")).toBeVisible();
  await expect(page.getByTestId("fundraising-open")).toHaveCount(0);
});
