import { expect, test, type Page } from "@playwright/test";
// Scenarios first: it loads the fixture's handlers before the registration module's cycle
// through recovery, which a worker loading this file alone would otherwise hit.
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { checkUsername } from "../src/fixture/registration";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { foundElsewhere, payFrom, payFromDashWallet, platformRunFails, setDash, setShielded, shieldedRunFails } from "./dashpay";
import { armed, artifactPath, authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, network, trackPageErrors, type Theme } from "./helpers";

// DP1-09: the username registration wizard on the fixture backend, by parity ID: IOS-066 (choose
// a username: the checklist, availability, the contested explanation), IOS-067 (the cost and
// Confirm & pay), IOS-068 (the progress screen, the result, failure and retry), and the
// acceptance: close the app mid-flow, relaunch, resume, with no second asset lock.

const W = FIXTURE_WALLET_ID;
const LABEL = "alice-77";

async function open(page: Page, scenario: string, theme: Theme = "light", extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

async function toJoin(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
}

const screen = (page: Page) => page.getByTestId("registration-screen");
const card = (page: Page) => page.getByTestId("dashpay-card");
const assetLocks = (page: Page) => page.evaluate(() => window.__dwFixture!.world.dashpay.assetLocks);
const draftOf = (page: Page) => page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft);
/** One step of the run, where the network would answer. */
const advance = (page: Page, draft: string) => page.evaluate((d) => window.__dwFixture!.advanceRegistration(d), draft);
/** Every step left, to the end of the run. */
const complete = (page: Page, draft: string) =>
  page.evaluate((d) => {
    while (window.__dwFixture!.advanceRegistration(d));
  }, draft);

/** Step 1 for `label`, then Continue once the network answered; a contested label's instant
 * offer is declined (No, thanks). */
async function chooseName(page: Page, label: string) {
  await page.getByTestId("registration-name-field").fill(label);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  if (checkUsername(label).contested) await page.getByTestId("instant-offer-decline").click();
  await expect(page.getByTestId("registration-step")).toHaveText("Step 2 of 2");
}

/** Confirm's Details, opened from the keyboard. */
async function openDetails(page: Page) {
  await page.getByTestId("registration-confirm").getByRole("button", { name: "Details" }).press("Enter");
  const sheet = page.getByRole("dialog", { name: "Details" });
  await expect(sheet).toBeVisible();
  return sheet;
}

/** From the Join page to the passphrase of Confirm & pay, whatever the start then answers. */
async function payToTheEnd(page: Page) {
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, LABEL);
  await authorize(page, page.getByTestId("registration-pay"));
}

/** From the Join page: Create username, `label`, Confirm & pay, the passphrase. The progress
 * screen shows the new row. */
async function register(page: Page, label = LABEL) {
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, label);
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  return draftOf(page);
}

test("the confirmation heading keeps keyboard focus while registration starts", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, LABEL);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("start_registration"));
  const pay = page.getByTestId("registration-pay");
  await expect(pay).toBeEnabled();
  await authorize(page, async () => { await pay.press("Enter"); });
  await expect(pay).toBeDisabled();
  await expect(page.getByTestId("registration-confirm").getByRole("heading", { level: 2 })).toBeFocused();
  await release.evaluate((resume) => resume());
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
});

async function identityOnly(page: Page, source: "core" | "shielded" | "platform") {
  await toJoin(page);
  const create = page.getByTestId("join-identity-only");
  await expect(page.getByTestId("join-create")).toBeVisible();
  await expect(create).toBeHidden();
  await page.getByTestId("join-advanced").click();
  await create.click();
  await expect(page.getByTestId("registration-pay-with")).toContainText("Pay for your identity");
  if (source === "platform") await page.getByTestId("privacy-advanced").click();
  await page.getByTestId(`pay-with-${source}`).getByRole("radio").check();
  await page.getByTestId("registration-next").click();
  const confirm = page.getByTestId("registration-confirm");
  const continueCore = page.getByTestId("mix-dash-first-continue");
  await expect(confirm.or(continueCore)).toBeVisible();
  if (await continueCore.isVisible()) await continueCore.click();
  await expect(confirm).toContainText("Confirm identity creation");
  await expect(page.getByTestId("registration-cost")).not.toContainText("username");
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toContainText("Creating your identity");
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => ["check_username", "name_availability", "register_name"].includes(call)))).toEqual([]);
  return draftOf(page);
}

test("Advanced: an identity without a username resumes once and receives its first name by transfer", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  const draft = await identityOnly(page, "core");
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(card(page)).toContainText("Creating your identity");
  await card(page).getByTestId("dashpay-card-action").click();
  await authorize(page, page.getByTestId("registration-continue"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  await complete(page, draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "identityReady");
  await expect(page.getByTestId("identity-qr")).toBeVisible();
  const identity = await page.evaluate(() => window.__dwFixture!.world.dashpay.identities[0]);
  expect(identity.names).toEqual([]);
  await expect(page.getByTestId("identity-transfer")).toContainText(identity.identity);
  expect(await assetLocks(page)).toBe(1);
  const check = page.getByTestId("identity-check-transfers");
  await page.evaluate(() => window.__dwFixture!.fail("refresh_usernames", "none"));
  await check.click();
  await expect(screen(page)).toContainText("Could not check for transferred usernames");
  await page.evaluate(() => window.__dwFixture!.fail("refresh_usernames", null));
  await check.click();
  await expect(screen(page)).toContainText("No new username is showing yet");
  await page.evaluate(() => {
    const world = window.__dwFixture!.world;
    const name = world.marketplace!.names.find((name) => name.label === "coffee")!;
    Object.assign(name, { ownerId: world.dashpay.identities[0].identity, transferredAtMs: Date.now(), price: null });
  });
  await check.click();
  await expect(screen(page)).toContainText("Your username is now @coffee");
  await expect(page.getByTestId("identity-transfer")).toHaveCount(0);
  await expect(screen(page)).not.toContainText("transfer it to this identity");
  await page.getByTestId("registration-profile").click();
  await expect(page.getByTestId("profile-username")).toHaveText("@coffee");
  expect(await assetLocks(page)).toBe(1);
  expect(errors).toEqual([]);
});

test("Advanced: a new identity takes its first username with a key of the old one", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await complete(page, await identityOnly(page, "core"));
  await expect(screen(page)).toHaveAttribute("data-kind", "identityReady");
  await page.getByTestId("old-identity-open").click();
  await page.getByTestId("old-identity-key").fill("fixture-key-carol");
  await page.keyboard.press("Enter");
  await page.getByTestId("old-identity-move").click();
  // The page behind already shows the username; the result stays until it is closed.
  await expect(page.getByTestId("identity-transfer")).toHaveCount(0);
  await expect(page.getByTestId("old-identity-done")).toContainText("@coffee");
  await page.getByTestId("old-identity-finish").click();
  await expect(screen(page)).toContainText("Your username is now @coffee");
  await expect(screen(page).getByRole("heading", { level: 2 })).toBeFocused();
  expect(errors).toEqual([]);
});

test("Advanced: Continue finishes a recorded Shielded identity without another grant or debit", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  const draft = await identityOnly(page, "shielded");
  await advance(page, draft);
  await advance(page, draft);
  const recorded = await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.at(-1)!);
  expect(recorded.phase).toBe("identityRegistered");
  expect(recorded.identity).not.toBeNull();
  const balance = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance);
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await card(page).getByTestId("dashpay-card-action").click();
  await page.getByTestId("registration-continue").click();
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  await complete(page, draft);
  await expect(page.getByTestId("identity-transfer")).toContainText(recorded.identity!);
  expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance)).toBe(balance);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("registration_resume_grant");
  expect(errors).toEqual([]);
});

for (const source of ["shielded", "platform"] as const) {
  test(`Advanced: ${source} creates just the identity and a later username uses its credits`, async ({ page }) => {
    const errors = await open(page, "dashpay-no-identity");
    const draft = await identityOnly(page, source);
    await complete(page, draft);
    await expect(screen(page)).toHaveAttribute("data-kind", "identityReady");
    await page.getByTestId("registration-done").click();
    await expect(card(page)).toHaveAttribute("data-state", "noUsername");
    await card(page).getByTestId("dashpay-card-action").click();
    await page.getByTestId("page-joinDashPay").getByTestId("dashpay-card-action").click();
    await chooseName(page, LABEL);
    await expect(page.getByTestId("registration-cost")).toContainText("DashPay balance");
    expect(await assetLocks(page)).toBe(0);
    expect(errors).toEqual([]);
  });
}

test("Advanced: watch-only wallets never offer identity creation", async ({ page }) => {
  await open(page, "dashpay-watch-only");
  await toJoin(page);
  await expect(page.getByTestId("join-watch-only")).toBeVisible();
  await expect(page.getByTestId("join-advanced")).toHaveCount(0);
});

test("IOS-066: the checklist as typed, availability once valid, the contested explanation; taken names stop Continue", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await expect(page.getByTestId("registration-step")).toHaveText("Step 1 of 2");
  const field = page.getByTestId("registration-name-field");
  const rules = page.getByTestId("registration-rules").locator("li");
  const next = page.getByTestId("registration-next");

  await expect(rules).toHaveCount(0);
  await field.fill("a-");
  await expect(rules).toHaveText(["At least 3 characters"]);
  await expect(rules.nth(0)).toHaveAttribute("data-passed", "false");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await expect(next).toBeDisabled();

  await field.fill("b0b");
  await expect(page.getByTestId("registration-availability")).toHaveText("Username taken");
  await expect(next).toBeDisabled();

  await field.fill("alice");
  await expect(page.getByTestId("registration-availability")).toHaveText("Needs a vote (1 hour 30 minutes). Fee: about 0.25 tDASH.");
  await expect(page.getByTestId("registration-name")).not.toContainText("Username available");
  await page.getByRole("button", { name: "What is username voting?" }).press("Enter");
  await expect(page.getByTestId("voting-info")).toBeVisible();
  await page.keyboard.press("Escape");

  // An open contest whose end has passed: no length, never a whole new vote's.
  await field.fill("carol");
  await expect(page.getByTestId("registration-availability")).toHaveText("Someone else asked for this username. This username goes to a vote. Fee: about 0.25 tDASH.");
  await expect(next).toBeEnabled();

  await field.fill(LABEL);
  await expect(page.getByTestId("registration-contested")).toHaveCount(0);
  await expect(page.getByTestId("registration-availability")).toHaveText("Username available");
  await expect(next).toBeEnabled();
  // The field takes the engine's cap and no more.
  await field.fill("x".repeat(30));
  await expect(field).toHaveValue("x".repeat(23));
  expect(errors).toEqual([]);
});

test("IOS-067 / IOS-068: Confirm & pay, the progress through its steps on the page and the Home card, then the welcome", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, LABEL);
  await expect(page.getByTestId("registration-fee")).toHaveText("0.0300226 tDASH");
  await expect(page.getByTestId("registration-accept")).toHaveCount(0);
  await authorize(page, page.getByTestId("registration-pay"));

  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  await expect(screen(page)).toHaveAttribute("data-phase", "fundingSent");
  await expect(page.getByTestId("registration-progress-step")).toHaveText("(1/3) Processing payment");
  expect(await assetLocks(page)).toBe(1);
  const draft = await draftOf(page);

  // D11: Home's card and chip say the same.
  await page.getByTestId("registration-home").click();
  await expect(card(page)).toHaveAttribute("data-state", "creating");
  await expect(card(page).getByTestId("dashpay-card-step")).toHaveText("(1/3) Processing payment");
  await advance(page, draft);
  await expect(card(page).getByTestId("dashpay-card-step")).toHaveText("(2/3) Creating your account");

  // The progress survives leaving the page.
  await toJoin(page);
  await expect(screen(page)).toHaveAttribute("data-phase", "proofWaiting");
  await advance(page, draft);
  await expect(page.getByTestId("registration-progress-step")).toHaveText("(3/3) Registering username");
  await complete(page, draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "done");
  await expect(screen(page).locator("h2")).toHaveText(`Welcome to DashPay, @${LABEL}`);
  await page.getByTestId("registration-wallet").click();
  await expect(page.getByTestId("hero")).toBeVisible();
  await toJoin(page);
  await expect(page.getByTestId("join-joined")).toHaveText(`You have joined DashPay as @${LABEL}.`);
  expect(await assetLocks(page)).toBe(1);
  expect(errors).toEqual([]);
});

test("DP1-09 acceptance: close the app after the asset lock went out, relaunch, Continue: the same lock completes", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  const draft = await register(page);
  expect(await assetLocks(page)).toBe(1);

  // Quit and relaunch: the vault opens locked, the run is gone, the row is on disk.
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);

  // Home says the registration is paused; Continue leads to its screen (D12: never resumed alone).
  await expect(card(page)).toHaveAttribute("data-state", "creatingPaused");
  await card(page).getByTestId("dashpay-card-action").click();
  await expect(screen(page)).toHaveAttribute("data-kind", "paused");
  // No proof was recorded before the quit: the engine says chainLock, and no key is held (D21).
  await expect(screen(page)).toHaveAttribute("data-waiting", "chainLock");
  expect(await assetLocks(page)).toBe(1);
  await authorize(page, page.getByTestId("registration-continue"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  await expect(screen(page)).toHaveAttribute("data-waiting", "instantSend");

  await complete(page, draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "done");
  // One registration, one asset lock: the resume sent none.
  expect(await assetLocks(page)).toBe(1);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length)).toBe(1);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_registration").length)).toBe(0);
  expect(errors).toEqual([]);
});

test("D13: a relaunch on step 1 or 2 starts from the Join card; nothing was paid", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, LABEL);
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(card(page)).toHaveAttribute("data-state", "join");
  expect(await assetLocks(page)).toBe(0);
});

test("C-funding F19: Shielded is preferred, with Dash wallet and Platform choices", async ({ page }) => {
  const errors = await open(page, "coinjoin-enabled");
  await toJoin(page);
  await expect(page.getByTestId("join-pay-another")).toHaveCount(0);
  await page.getByTestId("join-create").click();
  const step = page.getByTestId("registration-pay-with");
  await expect(step.getByRole("heading", { level: 2 })).toHaveText("Make your username private");
  await expect(page.getByTestId("privacy-body")).toHaveCount(0);
  await expect(step).toHaveAttribute("data-kind", "sources");
  const radio = (s: string) => page.getByTestId(`pay-with-${s}`).getByRole("radio");
  await expect(page.getByTestId("pay-with-sources").or(step.locator(".pay-with-source"))).toHaveCount(2);
  await expect(step.locator(".pay-with-source").first()).toHaveAttribute("data-testid", "pay-with-shielded");
  await expect(page.getByTestId("pay-with-shielded-note")).toHaveText("Helps hide the link between your funds and your username");
  await expect(page.getByTestId("pay-with-core-note")).toHaveText("Funds will be traceable to your username");
  await expect(radio("shielded")).toBeChecked();
  await expect(radio("core")).not.toBeChecked();
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await expect(radio("platform")).toHaveCount(0);
  await page.getByTestId("privacy-advanced").click();
  await expect(radio("platform")).toBeEnabled();
  expect(await seriousAxeViolations(page)).toEqual([]);

  await radio("core").check();
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("mix-dash-first")).toBeVisible();
  await page.getByTestId("mix-dash-first-continue").click();
  await expect(page.getByTestId("registration-step")).toHaveText("Step 1 of 2");
  await chooseName(page, LABEL);
  await page.getByTestId("registration-back").click();
  await expect(page.getByTestId("registration-step")).toHaveText("Step 1 of 2");
  // Step 1's Back returns to the step, Dash wallet still chosen; Cancel leaves.
  await page.getByTestId("registration-back").click();
  await expect(radio("core")).toBeChecked();
  await page.getByTestId("registration-cancel").click();
  await expect(page.getByTestId("join-create")).toBeVisible();
  // Opened again, the private source is preferred over the previous choice.
  await page.getByTestId("join-create").click();
  await expect(radio("core")).not.toBeChecked();
  await expect(radio("shielded")).toBeChecked();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_registration").length)).toBe(0);
  expect(errors).toEqual([]);
});

test("Mix Dash first keeps registration paused until the wallet owner continues", async ({ page }) => {
  await open(page, "coinjoin-enabled", "light", "&network=mainnet");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
  await page.getByTestId("pay-with-core").getByRole("radio").check();
  await page.getByTestId("registration-next").click();
  const sheet = page.getByTestId("mix-dash-first");
  await expect(sheet).toBeVisible();
  await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
  await page.getByTestId("mix-dash-first-start").click();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await expect(page.getByTestId("coinjoin-explainer")).toHaveCount(0);
  await toJoin(page);
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
  const calls = await page.evaluate(() => window.__dwFixture!.calls);
  expect(calls.filter((c) => c === "start_mixing" || c === "start_registration")).toEqual(["start_mixing"]);
});

test("C-funding F16: while Shielded cannot pay, a tip card and its two buttons replace the sources; Shield your funds first waits while resting or the pool is small", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  const step = page.getByTestId("registration-pay-with");
  const tip = page.getByTestId("privacy-tip");
  const shieldFirst = page.getByTestId("privacy-shield-first");
  const FUNDED = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance);
  const states: { world: Record<string, unknown>; kind: string; title: string; enabled: boolean }[] = [
    { world: { balance: "0", notes: undefined }, kind: "nothing", title: "Privacy tip", enabled: true },
    { world: { balance: "1000000000", notes: undefined }, kind: "partly", title: "Not enough shielded funds", enabled: true },
    { world: { balance: FUNDED, restingUntil: 1_900_000_000 }, kind: "resting", title: "Funds are resting", enabled: false },
    { world: { balance: FUNDED, restingUntil: undefined, poolNotes: 120 }, kind: "pool", title: "Privacy pool too small", enabled: false },
  ];
  for (const s of states) {
    await setShielded(page, s.world);
    await page.getByTestId("join-create").click();
    await expect(step).toHaveAttribute("data-kind", "tip");
    await expect(tip).toHaveAttribute("data-kind", s.kind);
    await expect(tip.locator(".privacy-tip-title")).toHaveText(s.title);
    await expect(page.getByTestId("pay-with-shielded")).toHaveCount(0);
    if (s.enabled) await expect(shieldFirst).toBeEnabled();
    else await expect(shieldFirst).toBeDisabled();
    await expect(page.getByTestId("privacy-without")).toHaveText("Continue without privacy");
    await page.getByTestId("registration-cancel").click();
  }
  // Shield your funds first opens Transfer, Dash wallet → Shielded.
  await setShielded(page, { balance: "0", restingUntil: undefined, poolNotes: undefined });
  await page.getByTestId("join-create").click();
  await shieldFirst.click();
  await expect(page.getByTestId("transfer-sheet")).toBeVisible();
  await expect(page.getByTestId("transfer-from")).toContainText("Dash");
  await expect(page.getByTestId("transfer-to")).toContainText("Shielded");
  expect(errors).toEqual([]);
});

test("C-funding F5, F20: a username paid from the Shielded balance confirms its denomination, fee and change, and registers", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFrom(page, "shielded");
  await chooseName(page, LABEL);
  const cost = page.getByTestId("registration-cost");
  await expect(page.getByTestId("registration-fee")).toHaveText("0.03 tDASH");
  await expect(page.getByTestId("registration-from")).toHaveText("Shielded");
  await expect(cost).not.toContainText("Network fee");
  const details = await openDetails(page);
  await expect(details).toContainText("Network fee: about");
  await expect(details).toContainText("returns to your Shielded balance after the next sync.");
  await expect(details).toContainText("A username can't be changed once it's registered.");
  await page.keyboard.press("Escape");
  await authorize(page, page.getByTestId("registration-pay"));
  const draft = await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.at(-1)!.fromShielded)).toBe(true);
  await page.evaluate((d) => {
    while (window.__dwFixture!.advanceRegistration(d));
  }, draft);
  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "done");
  expect(errors).toEqual([]);
});

test("C-funding F12: a Shielded payment whose funds were spent with no username claims no refund and offers a new registration", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await shieldedRunFails(page, LABEL, "consumed");
  await expect(page.getByTestId("registration-lines")).toContainText("Check your Platform balance before you start a new registration.");
  await expect(page.getByTestId("registration-lines")).not.toContainText("registration.payment_consumed");
  await expect(page.getByTestId("registration-another")).toHaveText("Start a new registration");
  expect(errors).toEqual([]);
});

test("C-funding F12: Shielded funds another device registered with first show its identity and offer no second one", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await shieldedRunFails(page, LABEL, "elsewhere");
  await expect(screen(page)).toHaveAttribute("data-kind", "found");
  await expect(page.getByTestId("registration-lines")).toContainText("Another device with your recovery phrase used the same Shielded funds");
  await expect(page.getByTestId("registration-lines")).toContainText("You paid only once.");
  await expect(page.getByTestId("registration-another")).toHaveCount(0);
  await page.getByTestId("registration-profile").click();
  await expect(page.getByTestId("page-profile")).toBeVisible();
  expect(errors).toEqual([]);
});

test("C-funding F12: that identity not found, the page says so and offers no registration", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await shieldedRunFails(page, LABEL, "notFound");
  await expect(screen(page)).toContainText("Registration failed");
  await expect(page.getByTestId("registration-lines")).toContainText("You paid only once.");
  await expect(page.getByTestId("registration-another")).toHaveCount(0);
  await expect(page.getByTestId("registration-profile")).toHaveCount(0);
  await expect(page.getByTestId("registration-lines")).toContainText("can't find that identity yet");
  await page.getByTestId("registration-wallet").click();
  await expect(page.getByTestId("page-home")).toBeVisible();
  // With no Dash left, the Join page still says so: Dash added would buy nothing, as every start is refused.
  await setDash(page, 0);
  await setShielded(page, { balance: "0" });
  await toJoin(page);
  await expect(screen(page)).toHaveAttribute("data-kind", "failed");
  for (const id of ["join-receive", "join-create", "join-shortfall"]) await expect(page.getByTestId(id)).toHaveCount(0);
  const starts = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_registration").length);
  await authorize(page, page.getByTestId("registration-findIdentity"));
  await expect(page.getByTestId("registration-search-result")).toHaveText("No new identities found");
  await expect(screen(page)).toHaveAttribute("data-kind", "failed");
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.evaluate(() => {
    const dp = window.__dwFixture!.world.dashpay;
    dp.identityState!.discoverable = [{ identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", index: 0, names: ["alice-phone"], mainName: "alice-phone", namesUpdating: false, namesCheck: null, credits: "1000000000", profile: null, isMain: true } as never];
  });
  await authorize(page, page.getByTestId("registration-findIdentity"));
  await expect(screen(page)).toHaveAttribute("data-kind", "found");
  await expect(screen(page)).toContainText("Your username is @alice-phone.");
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_registration").length)).toBe(starts);
  expect(errors).toEqual([]);
});

test("C-funding F12: while it is not found, every start is refused and nothing is paid", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = "notFound";
  });
  await payToTheEnd(page);
  await expect(page.getByTestId("registration-error")).toContainText("You paid only once.");
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(page.getByTestId("registration-error")).toContainText("You paid only once.");
  expect(await assetLocks(page)).toBe(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length)).toBe(0);
  expect(errors).toEqual([]);
});

test("an identity made in another app is shown instead of a second one being paid for", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await foundElsewhere(page);
  await payToTheEnd(page);
  await expect(screen(page)).toHaveAttribute("data-kind", "found");
  await expect(screen(page)).toContainText("Your username is @alice-phone.");
  await expect(screen(page)).toContainText("It was created in another app or before this wallet was restored.");
  await expect(screen(page)).not.toContainText("Nothing was paid");
  await expect(page.getByTestId("registration-another")).toHaveCount(0);
  expect(await assetLocks(page)).toBe(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length)).toBe(0);
  await page.getByTestId("registration-profile").click();
  await expect(page.getByTestId("page-profile")).toContainText("alice-phone");
  // Once seen, the page is the member's again.
  await toJoin(page);
  await expect(page.getByTestId("join-joined")).toContainText("alice-phone");
  expect(errors).toEqual([]);
});

test("a start that cannot check for an identity pays nothing, says so, and can be tried again", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = "unreachable";
  });
  await payToTheEnd(page);
  await expect(page.getByTestId("registration-error")).toHaveText("Couldn't check whether this wallet already has a DashPay identity. Try again.");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  expect(await assetLocks(page)).toBe(0);
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = undefined;
  });
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  expect(await assetLocks(page)).toBe(1);
  expect(errors).toEqual([]);
});

test("a registration confirmed with no network fails then in its own words, and does not start when the network is back", async ({ page }) => {
  const starts = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_registration").length);
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, LABEL);
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await network(page, false);
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = "unreachable";
  });
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(page.getByTestId("registration-error")).toHaveText("Couldn't check whether this wallet already has a DashPay identity. Try again.");
  expect(await starts()).toBe(1);
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = undefined;
  });
  await network(page, true);
  await page.waitForTimeout(500);
  expect(await starts()).toBe(1);
  expect(await assetLocks(page)).toBe(0);
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  expect(await assetLocks(page)).toBe(1);
  expect(errors).toEqual([]);
});

test("an identity that can't be opened here is said once before a new one is paid for", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = "outOfReach";
  });
  await payToTheEnd(page);
  await expect(page.getByTestId("registration-error")).toContainText("you'll pay again");
  expect(await assetLocks(page)).toBe(0);
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  expect(await assetLocks(page)).toBe(1);
  expect(errors).toEqual([]);
});

// PR artifacts (DW_WRITE_SCREENSHOTS=1): every answer of the look before paying.
for (const theme of ["light", "dark"] as const)
  test(`shots: the look before paying, ${theme}`, async ({ page }, info) => {
    test.skip(process.env.DW_WRITE_SCREENSHOTS !== "1", "screenshots only on request");
    const shoot = async (name: string) => {
      await fontsReady(page);
      await page.waitForTimeout(400);
      await page.screenshot({ path: artifactPath(info, `${name}-window-${theme}.png`) });
    };
    await page.setViewportSize({ width: 1200, height: 800 });
    await open(page, "dashpay-no-identity", theme);
    await page.evaluate(() => {
      window.__dwFixture!.world.dashpay.elsewhere = "unreachable";
    });
    await payToTheEnd(page);
    await page.getByTestId("registration-error").waitFor();
    await shoot("look-unchecked");
    await page.evaluate(() => {
      window.__dwFixture!.world.dashpay.elsewhere = "outOfReach";
    });
    await authorize(page, page.getByTestId("registration-pay"));
    await expect(page.getByTestId("registration-error")).toContainText("you'll pay again");
    await shoot("look-out-of-reach");
    await foundElsewhere(page);
    await authorize(page, page.getByTestId("registration-pay"));
    await expect(screen(page)).toHaveAttribute("data-kind", "found");
    await shoot("look-found");
  });

test("D14: a passphrase change parks the run; the page shows Continue, which resumes it", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  const draft = await register(page);
  await page.evaluate((walletId) => {
    const f = window.__dwFixture!;
    f.world.leases = f.world.leases.map((l) => ({ ...l, state: { kind: "revoked", cause: "passphraseChange" } }));
    for (const lease of f.world.leases.filter((l) => l.walletId === walletId)) f.emit({ kind: "leaseChanged", network: "testnet", lease });
  }, W);
  await expect(screen(page)).toHaveAttribute("data-kind", "paused");
  await authorize(page, page.getByTestId("registration-continue"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  await advance(page, draft);
  await expect(screen(page)).toHaveAttribute("data-phase", "proofWaiting");
});

test("IOS-068 contested: I accept before paying, then voting has begun", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, "alice");
  await expect(page.getByTestId("registration-fee")).toHaveText("0.2500226 tDASH");
  await expect(page.getByTestId("registration-confirm-contested")).toBeVisible();
  await expect(page.getByTestId("registration-confirm-contested")).toHaveText("Goes to a vote for 1 hour 30 minutes. If someone else gets it or it's blocked, the payment isn't returned.");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await authorize(page, page.getByTestId("registration-pay"));
  await complete(page, await draftOf(page));
  await expect(screen(page)).toHaveAttribute("data-kind", "voting");
  await expect(screen(page).locator("h2")).toHaveText("Voting for your username has begun");
  await page.getByTestId("toolbar-wallet-picker").click();
  await expect(page.getByTestId("toolbar-menu-profile")).toContainText("Pending");
  await page.keyboard.press("Escape");
  // #1701: Done goes Home, to the voting card, not back to the Join page.
  await page.getByTestId("registration-done").click();
  await expect(page.getByTestId("page-home")).toBeVisible();
  await expect(page.getByTestId("dashpay-card")).toHaveAttribute("data-state", "voting");
  await expect(page.getByTestId("page-joinDashPay")).toHaveCount(0);
});

for (const source of ["core", "shielded", "platform"] as const)
  test(`a voted name paid from ${source}: the no-refund line is in view with Details closed, and nothing moves when the fee arrives or Details opens`, async ({ page }) => {
    const errors = await open(page, "dashpay-no-identity");
    await toJoin(page);
    await page.getByTestId("join-create").click();
    if (source === "core") await payFromDashWallet(page);
    else await payFrom(page, source);
    await page.getByTestId("registration-name-field").fill("alice");
    await expect(page.getByTestId("registration-availability")).toHaveText(/^Needs a vote \(1 hour 30 minutes\)\. Fee: about 0\.2\d* tDASH\.$/);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("registration_quote"));
    await page.getByTestId("registration-next").click();
    await page.getByTestId("instant-offer-decline").click();
    const vote = page.getByTestId("registration-confirm-contested");
    const boxes = async () => {
      await fontsReady(page);
      return page.getByTestId("registration-confirm").evaluate((el) =>
        [el, ...el.querySelectorAll(".registration-chosen, .registration-fee, .registration-vote, .info-sheet-tip, .registration-actions .dash-button")].map((e) => {
          const r = e.getBoundingClientRect();
          return [e.className, r.top, r.bottom, r.right].join(" ");
        }),
      );
    };
    await expect(page.getByTestId("registration-cost")).toContainText("Working out the fee…");
    await expect(vote).toBeInViewport({ ratio: 1 });
    const waiting = await boxes();
    await release.evaluate((resume) => resume());
    await expect(page.getByTestId("registration-fee")).toBeVisible();
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    expect(await boxes()).toEqual(waiting);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(vote).toHaveText("Goes to a vote for 1 hour 30 minutes. If someone else gets it or it's blocked, the payment isn't returned.");
    await expect(vote).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("registration-confirm")).not.toContainText("can't be changed");
    const details = await openDetails(page);
    await expect(details).toContainText("A username can't be changed once it's registered.");
    expect(await boxes()).toEqual(waiting);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(details).toHaveCount(0);
    await expect(page.getByTestId("registration-cost-details")).toBeFocused();
    expect(errors).toEqual([]);
  });

test("a voted name paid from Shielded on mainnet: its fee, two weeks of voting and the money at risk", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-no-identity", "light", "&network=mainnet"));
  await page.getByTestId("toolbar").waitFor();
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFrom(page, "shielded");
  await page.getByTestId("registration-name-field").fill("alice");
  await expect(page.getByTestId("registration-availability")).toHaveText("Needs a vote (2 weeks). Fee: about 0.25 DASH.");
  await page.getByTestId("registration-next").click();
  await page.getByTestId("instant-offer-decline").click();
  await expect(page.getByTestId("registration-fee")).toHaveText("0.25 DASH");
  await expect(page.getByTestId("registration-from")).toHaveText("Shielded");
  await expect(page.getByTestId("registration-confirm-contested")).toHaveText("Goes to a vote for 2 weeks. If someone else gets it or it's blocked, the payment isn't returned.");
  const details = await openDetails(page);
  await expect(details).toContainText("The username and profile are paid from 0.247 DASH. About 0.027 DASH stays in your DashPay balance for contacts and profile changes.");
  await expect(details).toContainText("returns to your Shielded balance after the next sync.");
  expect(errors).toEqual([]);
});

test("a voted name the Platform balance can't pay: the name step still says about what it takes", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await page.evaluate(() => {
    const p = window.__dwFixture!.world.pending.platform!;
    p.addresses = [{ ...p.addresses[0], credits: "10000000000" }];
  });
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFrom(page, "platform");
  await page.getByTestId("registration-name-field").fill("alice");
  const line = page.getByTestId("registration-availability");
  await expect(line).toHaveText("Needs a vote (1 hour 30 minutes). Fee: about 0.224815 tDASH.");
  await expect(line).not.toHaveAttribute("data-fee-room");
  expect(errors).toEqual([]);
});

test("a voted name whose fee can't be read: its room goes, and stays away while the fee is read again", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await page.evaluate(() => window.__dwFixture!.fail("registration_quote", "none"));
  await page.getByTestId("registration-name-field").fill("alice");
  const line = page.getByTestId("registration-availability");
  await expect(line).toHaveText("Needs a vote (1 hour 30 minutes).");
  await expect(line).not.toHaveAttribute("data-fee-room");
  const release = await page.evaluateHandle(() => {
    const f = window.__dwFixture!;
    f.fail("registration_quote", null);
    const before = f.calls.filter((c) => c === "registration_quote").length;
    const resume = f.hold("registration_quote", undefined, true);
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
    return { resume, asked: () => f.calls.filter((c) => c === "registration_quote").length > before };
  });
  await expect.poll(() => release.evaluate((r) => r.asked())).toBe(true);
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await expect(line).not.toHaveAttribute("data-fee-room");
  await release.evaluate((r) => r.resume());
  await expect(line).toHaveText("Needs a vote (1 hour 30 minutes). Fee: about 0.25 tDASH.");
});

test("an open contest with time left: the name step, the offer and Confirm say what is left, not a whole vote", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await page.getByTestId("registration-name-field").fill("carol");
  await expect(page.getByTestId("registration-availability")).toHaveText("Someone else asked for this username. Needs a vote (5 days). Fee: about 0.25 tDASH.");
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("instant-offer")).toContainText("Your username will be voted on for 5 days.");
  await page.getByTestId("instant-offer-decline").click();
  await expect(page.getByTestId("registration-confirm-contested")).toHaveText("Goes to a vote for 5 days. If someone else gets it or it's blocked, the payment isn't returned.");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("IOS-068 failures: a retryable stop continues the same registration; a refused name keeps the identity and pays the next one from credits", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  const draft = await register(page);
  await page.evaluate((d) => window.__dwFixture!.failRegistration(d, "platform.unavailable", true), draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "retry");
  await expect(page.getByTestId("registration-lines")).toContainText("Your funds are safe.");
  // D7: a funded registration is never discarded.
  await expect(page.getByTestId("registration-another")).toHaveCount(0);
  await authorize(page, page.getByTestId("registration-continue"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");

  await advance(page, draft);
  await advance(page, draft);
  await page.evaluate((d) => window.__dwFixture!.failRegistration(d, "name.taken", false), draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "nameFailed");
  await expect(page.getByTestId("registration-lines")).toHaveText(`@${LABEL} could not be registered. Username was taken by another user.`);
  await page.getByTestId("registration-another").click();
  await chooseName(page, "alice-78");
  await expect(page.getByTestId("registration-cost")).toContainText("Total, up to");
  await expect(page.getByTestId("registration-fee")).toHaveText("0.02 tDASH");
  await expect(page.getByTestId("registration-from")).toHaveText("DashPay balance");
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "done");
  await expect(screen(page).locator("h2")).toHaveText("Welcome to DashPay, @alice-78");
  expect(await assetLocks(page)).toBe(1);
});

test("a name the new identity could not afford can be reviewed and registered without a new identity", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  const draft = await register(page);
  await advance(page, draft);
  await advance(page, draft);
  await page.evaluate((draft) => {
    const fixture = window.__dwFixture!;
    fixture.world.dashpay.identities[0].balance = "4000000";
    fixture.failRegistration(draft, "platform.insufficient_credits", false);
  }, draft);
  await page.getByTestId("registration-reviewName").click();
  await expect(page.getByTestId("registration-confirm")).toContainText(LABEL);
  await authorize(page, page.getByTestId("registration-pay"));
  await authorize(page, page.getByTestId("topup-pay"));
  await page.getByTestId("topup-done").click();
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "done");
  expect(await assetLocks(page)).toBe(1);
});

test("D5: a shortfall against what the wallet can spend holds Confirm & pay", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await chooseName(page, LABEL);
  // The Dash is spent elsewhere meanwhile.
  await setDash(page, 0);
  await expect(page.getByTestId("registration-shortfall")).toHaveText("You need at least 0.0300226 tDASH to create this username.");
  await armed(page.getByTestId("registration-pay"));
  await expect(page.getByTestId("registration-pay")).toBeDisabled();
});

/** The row of `draft` as a Platform-funded registration whose payment is held: it may still go
 * through, and nothing runs it until Continue (#685). */
async function holdPlatformPayment(page: Page, draft: string) {
  await page.evaluate((d) => {
    const f = window.__dwFixture!;
    const dp = f.world.dashpay;
    Object.assign(dp.registrations.find((r) => r.draft === d)!, { phase: "keysPrepared", waiting: "paymentHeld", running: false, fundsCommitted: true, fromPlatform: true });
    dp.runs = dp.runs.filter((x) => x !== d);
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "registration", draft: d } });
  }, draft);
}

/** The held line names both actions, so it shows only beside both (MG). */
const HELD_LINE =
  "DashPay Desktop can't tell yet whether the payment from your Platform balance went through. It may still go through. Choosing Continue tries the same payment again, so it can't pay twice. To free your Platform balance instead, choose Move to Dash wallet. Only one of the two can happen: if the move lands first, the registration isn't paid.";

const calls = (page: Page, name: string) => page.evaluate((n) => window.__dwFixture!.calls.filter((c) => c === n).length, name);

test("#685: a held Platform payment offers Continue and Move to Dash wallet on the progress screen and the Home card", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  const draft = await register(page);
  await holdPlatformPayment(page, draft);
  const transfer = page.getByTestId("transfer-body");

  // The progress screen: the line names both, and both are offered.
  await expect(screen(page)).toHaveAttribute("data-kind", "held");
  await expect(page.getByTestId("registration-lines")).toContainText(HELD_LINE);
  await expect(page.getByTestId("registration-continue")).toHaveText("Continue");
  await expect(page.getByTestId("registration-moveToCore")).toHaveText("Move to Dash wallet");
  await page.getByTestId("registration-moveToCore").click();
  await expect(page.getByTestId("page-home")).toBeVisible();
  await expect(transfer).toHaveAttribute("data-route", "platformToCore");
  await page.keyboard.press("Escape");
  await expect(transfer).toHaveCount(0);

  // The Home card: the same two.
  await expect(card(page)).toHaveAttribute("data-state", "creatingHeld");
  await expect(card(page)).toContainText(HELD_LINE);
  await expect(card(page).getByTestId("dashpay-card-action")).toHaveText("Continue");
  await expect(card(page).getByTestId("dashpay-card-secondary")).toHaveText("Move to Dash wallet");
  await card(page).getByTestId("dashpay-card-secondary").click();
  await expect(transfer).toHaveAttribute("data-route", "platformToCore");
  await page.keyboard.press("Escape");
  await expect(transfer).toHaveCount(0);

  // Continue: into the Join page, then the row's own grant (no quote), then the same draft runs.
  const quotes = await calls(page, "registration_quote");
  await card(page).getByTestId("dashpay-card-action").click();
  await expect(screen(page)).toHaveAttribute("data-kind", "held");
  await authorize(page, page.getByTestId("registration-continue"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  expect(await calls(page, "registration_resume_grant")).toBe(1);
  expect(await calls(page, "resume_registration")).toBe(1);
  expect(await calls(page, "registration_quote")).toBe(quotes);
  expect(await calls(page, "start_registration")).toBe(1);
  expect(errors).toEqual([]);
});

test("C-funding F4, F7, F22: paid from the Platform balance, a start waits on an unknown answer, parks when held, and Continue finishes it", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await page.evaluate(() => (window.__dwFixture!.world.dashpay.platformCreates = ["unknown", "held"]));
  const credits = () => page.evaluate(() => window.__dwFixture!.world.pending.platform!.addresses.map((a) => a.credits));
  const before = await credits();
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFrom(page, "platform");
  await chooseName(page, LABEL);
  // Confirm: the most that leaves the Platform balance (the grant's cap), the identity's funding and the fee bound.
  await expect(await openDetails(page)).toContainText(
    "Up to 0.024815 tDASH leaves your Platform balance, including a fee of up to 0.004815 tDASH. Your DashPay balance starts at 0.02 tDASH.",
  );
  await page.keyboard.press("Escape");
  expect(await seriousAxeViolations(page)).toEqual([]);
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  const draft = await draftOf(page);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.at(-1)!.fromPlatform)).toBe(true);
  expect(await assetLocks(page)).toBe(0);

  // F7: no answer yet; the screen waits and offers nothing.
  await advance(page, draft);
  await advance(page, draft);
  await expect(screen(page)).toHaveAttribute("data-waiting", "paymentUnknown");
  await expect(page.getByTestId("registration-continue")).toHaveCount(0);
  // F22: failed by height; Continue and Move to Dash wallet.
  await advance(page, draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "held");
  await expect(page.getByTestId("registration-lines")).toContainText(HELD_LINE);
  await expect(page.getByTestId("registration-moveToCore")).toBeVisible();
  expect(await credits()).toEqual(before);

  // Continue signs the stored plan again under the row's own grant; the run finishes.
  await authorize(page, page.getByTestId("registration-continue"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  await complete(page, draft);
  await expect(screen(page)).toHaveAttribute("data-kind", "done");
  expect(await calls(page, "start_registration")).toBe(1);
  expect(await calls(page, "registration_resume_grant")).toBe(1);
  expect(await calls(page, "resume_registration")).toBe(1);
  // One debit: the funding and the fee, from input 0.
  const after = await credits();
  expect(BigInt(before[0]) - BigInt(after[0])).toBe(2_041_500_000n);
  expect(after[1]).toBe(before[1]);
  expect(errors).toEqual([]);
});

test("Mainnet: the privacy step offers Shielded first and the Dash wallet, and no Platform, not even behind Advanced", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-no-identity", "light", "&network=mainnet"));
  await page.getByTestId("toolbar").waitFor();
  await toJoin(page);
  await page.getByTestId("join-create").click();
  const step = page.getByTestId("registration-pay-with");
  await expect(step).toHaveAttribute("data-kind", "sources");
  await expect(step.getByRole("heading", { level: 2 })).toHaveText("Make your username private");
  await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("pay-with-core-note")).toHaveText("Funds will be traceable to your username");
  await expect(page.getByTestId("privacy-shield-first")).toHaveCount(0);
  await expect(page.getByTestId("privacy-advanced")).toHaveCount(0);
  await expect(page.getByTestId("pay-with-platform")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("R4 a failed registration whose funding is unknown goes to Repair, which resolves it (Sol r1 P2)", async ({ page }) => {
  await open(page, "dashpay-registration-failed-unknown");
  await expect(card(page)).toHaveAttribute("data-state", "creatingRepair");
  await toJoin(page);
  await expect(screen(page)).toHaveAttribute("data-kind", "repair");
  await expect(page.getByTestId("registration-lines")).toContainText("Your funds are safe.");
  await page.getByTestId("registration-repair").click();
  const stuck = page.getByTestId("repair-stuck");
  await expect(stuck).toContainText("alice");
  await stuck.getByRole("button").first().click();
  await authorize(page, page.getByTestId("repair-confirm-ok"));
  await expect(page.getByTestId("repair-outcome")).toHaveText(/^Coins were sent to yourself .*The registration goes on once it confirms\.$/);
  await expect(stuck).toBeHidden();
});

test("R5 Finish transfers on the page; R8 a stopped funded registration says the funds are safe and opens Repair", async ({ page }) => {
  await open(page, "dashpay-registration-needs-finish");
  await toJoin(page);
  await expect(screen(page)).toHaveAttribute("data-kind", "repair");
  await expect(page.getByTestId("registration-lines")).toContainText("Your funds are safe.");
  await authorize(page, page.getByTestId("registration-finish"));
  await expect(page.getByTestId("registration-finished")).toHaveText("1 resumed, 0 completed, 0 still pending.");
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");

  // D22: the status no longer names it (Home offers Join), but the Join page shows it.
  await open(page, "dashpay-registration-stopped");
  await expect(card(page)).toHaveAttribute("data-state", "join");
  await toJoin(page);
  await expect(screen(page)).toHaveAttribute("data-kind", "stopped");
  // D27: a new name is offered, privacy first (C-funding F16); leaving shows the stopped row again.
  await page.getByTestId("registration-another").click();
  await expect(page.getByTestId("registration-pay-with")).toBeVisible();
  await page.getByTestId("registration-cancel").click();
  await expect(screen(page)).toHaveAttribute("data-kind", "stopped");
  await page.getByTestId("registration-repair").click();
  await expect(page.getByTestId("tools-repair")).toBeVisible();
});

test("C-funding F10: a create from the Platform balance that fails in a block says what was kept and offers a new registration", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  const credits = () => page.evaluate(() => window.__dwFixture!.world.pending.platform!.addresses.map((a) => a.credits));
  const before = await credits();
  await toJoin(page);
  await platformRunFails(page, LABEL, "paidFailure");
  await expect(screen(page)).toContainText("Registration failed");
  await expect(page.getByTestId("registration-lines")).toHaveText(
    "The username couldn't be created. A fee and a penalty were taken from your Platform balance; the rest is untouched.",
  );
  await expect(page.getByTestId("registration-repair")).toHaveCount(0);
  await expect(page.getByTestId("registration-continue")).toHaveCount(0);
  await expect(page.getByTestId("registration-another")).toHaveText("Start a new registration");
  // Only the fee left input 0, and the card offers Join again.
  const after = await credits();
  expect(BigInt(before[0]) - BigInt(after[0])).toBe(41_500_000n);
  expect(after[1]).toBe(before[1]);
  expect(await calls(page, "start_registration")).toBe(1);
  await page.getByTestId("registration-another").click();
  await payFromDashWallet(page);
  await expect(page.getByTestId("registration-name")).toBeVisible();
  expect(errors).toEqual([]);
});

test("C-funding F22: a Platform run whose plan changed says so, and Continue goes back to Confirm with a new quote", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  const credits = () => page.evaluate(() => window.__dwFixture!.world.pending.platform!.addresses.map((a) => a.credits));
  const before = await credits();
  await toJoin(page);
  await platformRunFails(page, LABEL, "replanRefused");
  await expect(screen(page)).toContainText("Registration failed");
  await expect(page.getByTestId("registration-lines")).toHaveText(
    "The username wasn't paid for. If you moved Dash to your Dash wallet for it, it's there now, less the move's fee. Review the fee and confirm to try again.",
  );
  await expect(page.getByTestId("registration-lines")).not.toContainText("Nothing was paid");
  await expect(page.getByTestId("registration-lines")).not.toContainText("registration.quote_changed");
  await expect(page.getByTestId("registration-repair")).toHaveCount(0);
  await expect(page.getByTestId("registration-another")).toHaveCount(0);
  expect(await credits()).toEqual(before);
  // The balances change before Continue: no address alone pays now, so the plan takes two inputs.
  await page.evaluate(() => {
    const p = window.__dwFixture!.world.pending.platform!;
    const [a, b] = p.addresses;
    p.addresses = [
      { ...a, credits: "1200000000" },
      { ...b, credits: "1200000000" },
    ];
  });
  const quotes = await calls(page, "registration_quote");
  await expect(page.getByTestId("registration-reconfirm")).toHaveText("Review the fee");
  await page.getByTestId("registration-reconfirm").click();
  // Confirm for the same name from the Platform balance, with the new quote; nothing starts by itself.
  await expect(await openDetails(page)).toContainText(
    "Up to 0.02513 tDASH leaves your Platform balance, including a fee of up to 0.00513 tDASH. Your DashPay balance starts at 0.02 tDASH.",
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  expect(await calls(page, "registration_quote")).toBeGreaterThan(quotes);
  expect(await calls(page, "start_registration")).toBe(1);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length)).toBe(0);
  await authorize(page, page.getByTestId("registration-pay"));
  // A start with the old quote's numbers would be refused (registration.quote_changed).
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  expect(await calls(page, "start_registration")).toBe(2);
  expect(errors).toEqual([]);
});

test("C-funding F4: a start refused for a changed cost writes nothing, and Pay waits for the new cost", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await toJoin(page);
  await page.getByTestId("join-create").click();
  await payFrom(page, "platform");
  await page.getByTestId("registration-name-field").fill(LABEL);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  await expect(await openDetails(page)).toContainText("including a fee of up to 0.004815 tDASH.");
  await page.keyboard.press("Escape");
  // The balances change after the quote: no address alone pays now, so the plan takes two inputs.
  await page.evaluate(() => {
    const p = window.__dwFixture!.world.pending.platform!;
    const [a, b] = p.addresses;
    p.addresses = [
      { ...a, credits: "1200000000" },
      { ...b, credits: "1200000000" },
    ];
  });
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(page.getByTestId("registration-error")).toHaveText("The fee changed. Review it and confirm again.");
  // The new cost, read after the refusal, is the one Pay pays.
  await expect(await openDetails(page)).toContainText(
    "Up to 0.02513 tDASH leaves your Platform balance, including a fee of up to 0.00513 tDASH. Your DashPay balance starts at 0.02 tDASH.",
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  expect(await calls(page, "start_registration")).toBe(1);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length)).toBe(0);
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(screen(page)).toHaveAttribute("data-kind", "progress");
  expect(await calls(page, "start_registration")).toBe(2);
  expect(errors).toEqual([]);
});

/** Every screen of the wizard, reached from its scenario. */
const SCREENS: { name: string; scenario: string; reach: (page: Page) => Promise<void> }[] = [
  {
    name: "name",
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await page.getByTestId("registration-name-field").fill("alice");
      await expect(page.getByTestId("registration-availability")).toHaveText(/^Needs a vote/);
    },
  },
  {
    name: "confirm",
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await chooseName(page, "alice");
    },
  },
  { name: "progress", scenario: "dashpay-registering", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "progress")) },
  { name: "paused", scenario: "dashpay-registration-paused", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "paused")) },
  { name: "retry", scenario: "dashpay-registering-paused", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "retry")) },
  { name: "held", scenario: "dashpay-registering-held", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "held")) },
  { name: "repair", scenario: "dashpay-registration-needs-finish", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "repair")) },
  { name: "repair-unknown", scenario: "dashpay-registration-failed-unknown", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "repair")) },
  { name: "stopped", scenario: "dashpay-registration-stopped", reach: async (page) => void (await expect(screen(page)).toHaveAttribute("data-kind", "stopped")) },
  { name: "refunded", scenario: "dashpay-no-identity", reach: (page) => platformRunFails(page, LABEL, "paidFailure") },
  { name: "quote-changed", scenario: "dashpay-no-identity", reach: (page) => platformRunFails(page, LABEL, "replanRefused") },
];

for (const theme of FUNCTIONAL_THEMES)
  for (const s of SCREENS)
    test(`DP1-09 ${s.name} ${theme}: 0 serious axe issues`, async ({ page }) => {
      const errors = await open(page, s.scenario, theme);
      await toJoin(page);
      await s.reach(page);
      await fontsReady(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });

// DP1-09 D4 reversed: the instant username beside a contested one.
test.describe("the instant username beside a contested one", () => {
  async function offer(page: Page) {
    await open(page, "dashpay-no-identity");
    await toJoin(page);
    await page.getByTestId("join-create").click();
    await payFromDashWallet(page);
    await page.getByTestId("registration-name-field").fill("alice");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await page.getByTestId("registration-next").click();
    await expect(page.getByTestId("instant-offer")).toBeVisible();
  }
  const startRequests = (page: Page) => page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.map((r) => [r.label, r.temporaryLabel]));

  test("the offer: Create instant username is primary and focused, and Enter takes it", async ({ page }) => {
    await offer(page);
    const create = page.getByTestId("instant-offer-create");
    await expect(page.getByTestId("instant-offer")).toContainText("Create an instant username");
    await expect(page.getByTestId("instant-offer")).toContainText("will be voted on for 1 hour 30 minutes.");
    await expect(create).toBeFocused();
    await expect(create).toHaveClass(/dash-button-filledBlue/);
    await expect(page.getByTestId("instant-offer-decline")).not.toHaveClass(/dash-button-filledBlue/);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("instant-offer")).toHaveCount(0);
    await expect(page.getByTestId("registration-instant")).toBeVisible();
    await expect(page.getByTestId("registration-instant-field")).toHaveValue("alice2");
    await expect(page.getByTestId("registration-instant-explainer")).toContainText("“alice” isn't yours until the vote ends");
  });

  test("the form's checks, then one start carrying the instant name, then iOS's success line", async ({ page }) => {
    await offer(page);
    await page.getByTestId("instant-offer-create").click();
    const field = page.getByTestId("registration-instant-field");
    const line = page.getByTestId("registration-instant-check");
    await field.fill("a");
    await expect(line).toHaveAttribute("data-kind", "rules");
    await field.fill("alicia");
    await expect(line).toHaveAttribute("data-kind", "contested");
    await expect(line).toHaveText("This username would also need a vote. Add a digit from 2 to 9, or use 20 characters or more.");
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await field.fill("alice3");
    await expect(line).toHaveText("Username taken");
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await field.fill("alice2");
    await expect(line).toHaveText("Username available");
    await page.getByTestId("registration-next").click();
    await expect(page.getByTestId("registration-confirm-instant")).toHaveText("Instant username: @alice2");
    await expect(page.getByTestId("registration-fee")).toHaveText("0.2500226 tDASH");
    await authorize(page, page.getByTestId("registration-pay"));
    expect(await startRequests(page)).toEqual([["alice", "alice2"]]);
    await complete(page, await draftOf(page));
    await expect(screen(page)).toHaveAttribute("data-kind", "voting");
    await expect(page.getByTestId("registration-lines")).toContainText(
      "Until then, friends can find you as “alice2”. If you win “alice”, you keep both.",
    );
    expect(await assetLocks(page)).toBe(1);
  });

  test("No, thanks: Confirm for the contested name alone", async ({ page }) => {
    await offer(page);
    await page.getByTestId("instant-offer-decline").click();
    await expect(page.getByTestId("registration-step")).toHaveText("Step 2 of 2");
    await expect(page.getByTestId("registration-confirm-instant")).toHaveCount(0);
    await authorize(page, page.getByTestId("registration-pay"));
    expect(await startRequests(page)).toEqual([["alice", null]]);
  });

  test("refused: the failure line, and Try again opens the instant form with that name", async ({ page }) => {
    await offer(page);
    await page.evaluate(() => (window.__dwFixture!.world.dashpay.temporaryRefused = true));
    await page.getByTestId("instant-offer-create").click();
    await expect(page.getByTestId("registration-instant-check")).toHaveText("Username available");
    await page.getByTestId("registration-next").click();
    await authorize(page, page.getByTestId("registration-pay"));
    await complete(page, await draftOf(page));
    await expect(page.getByTestId("registration-lines")).toContainText(
      "“alice2” couldn't be registered, so you have no username to use during the vote.",
    );
    await page.getByTestId("registration-instantRetry").click();
    await expect(page.getByTestId("registration-name")).toContainText("Create instant username");
    await expect(page.getByTestId("registration-name-field")).toHaveValue("alice2");
  });

  test("a plain name gets no offer", async ({ page }) => {
    await open(page, "dashpay-no-identity");
    await toJoin(page);
    await page.getByTestId("join-create").click();
    await payFromDashWallet(page);
    await chooseName(page, LABEL);
    await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  });
});
