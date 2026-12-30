import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, FUNCTIONAL_THEMES, trackPageErrors, type Theme, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// H-09: contacts whose data is not verified yet, on the fixture backend. A payment to one waits
// in prepare ("Checking contact…"); while the contacts are still being re-checked it gives way to
// a notice with Try again, and when the data doesn't match it is refused. Accept and Send Contact
// Request stay on, and nothing labels a profile as unverified: the wallet uses the proper keys.

const UPDATING = "The wallet is still syncing, so nothing was sent. Try again in a moment.";
const UNPAYABLE = "This contact can't be paid right now, so nothing was sent. Try again later.";
const MISMATCH = "This contact's payment details couldn't be confirmed, so nothing was sent. Try again later.";
const TRUST_WORDS = /verified|can't be checked/i;

async function open(page: Page, scenario: string, theme: Theme = "light", extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

/** The wallet is still syncing, as after a launch: far from the tip, so the bar's one-block smoothing
 * does not hold it as synced. */
async function stillSyncing(page: Page) {
  await page.evaluate(() => {
    const fx = window.__dwFixture!;
    const tip = fx.world.sync.tipHeight!;
    fx.world.sync = {
      ...fx.world.sync,
      caughtUp: false,
      activePhase: "masternodes",
      phases: fx.world.sync.phases.map((p) => ({ ...p, currentHeight: p.phase === "headers" ? tip : tip - 500, done: p.phase === "headers" })),
    };
    fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: fx.world.sync });
  });
  await expect(page.getByTestId("status-sync")).not.toHaveText(/^Synced$/);
}

const navigate = (page: Page, route: string) => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r as "pay" }), route);

async function reviewErin(page: Page) {
  await navigate(page, "pay");
  await page.getByTestId("pay-contacts").click();
  const erin = page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Erin" }) });
  await expect(erin.locator(".chip")).toHaveCount(0);
  await erin.click();
  await expect(page.getByTestId("pay-recipient-chip").locator(".chip")).toHaveCount(0);
  await expect(page.getByTestId("pay-recipient-chip")).not.toContainText(TRUST_WORDS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm").waitFor();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
}

async function openContacts(page: Page) {
  await navigate(page, "contacts");
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
}

const row = (page: Page, name: string) => page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });

for (const theme of FUNCTIONAL_THEMES) {
  test(`H-09 a contact payment waits on "Checking contact…", then the form says the wallet is still syncing, with Try again (${theme})`, async ({ page }) => {
    const errors = await open(page, "dashpay-contact-unchecked", theme, "&hold=draft_prepare");
    await stillSyncing(page);
    await reviewErin(page);
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Checking contact…" })).toBeVisible();
    await expect(page.getByTestId("pay-confirm-send")).toBeHidden();
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.evaluate(() => window.__dwFixture!.release("draft_prepare"));
    const notice = page.getByTestId("pay-banner").and(page.locator('[data-kind="updating"]'));
    await expect(notice).toHaveAttribute("role", "status");
    await expect(notice.getByTestId("pay-banner-text")).toHaveText(UPDATING);
    await expect(notice.getByTestId("pay-banner-retry")).toHaveText("Try again");
    // A notice, not an error: no result sheet, no alert, the payment still on the form.
    await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
    await expect(page.getByTestId("pay-result")).toHaveCount(0);
    await expect(page.getByRole("alert").filter({ hasText: UPDATING })).toHaveCount(0);
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.01");
    // Focus goes to Try again, so the notice is read.
    await expect(notice.getByTestId("pay-banner-retry")).toBeFocused();
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("H-09 Try again estimates again and reopens the review; Send checks again and still sends nothing to an unchecked contact", async ({ page }) => {
  const errors = await open(page, "dashpay-contact-unchecked");
  await stillSyncing(page);
  await reviewErin(page);
  await page.getByTestId("pay-confirm-send").click();
  const notice = page.getByTestId("pay-banner").and(page.locator('[data-kind="updating"]'));
  await expect(notice).toBeVisible();
  const calls = () => page.evaluate(() => [...window.__dwFixture!.calls]);
  // Once the form's own re-estimate after the sheet closed is in.
  await expect(notice.getByTestId("pay-banner-retry")).toBeEnabled();
  const estimates = (await calls()).filter((c) => c === "draft_estimate").length;
  await notice.getByTestId("pay-banner-retry").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(notice).toHaveCount(0);
  expect((await calls()).filter((c) => c === "draft_estimate").length).toBeGreaterThan(estimates);
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(notice.getByTestId("pay-banner-text")).toHaveText(UPDATING);
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  const after = await calls();
  expect(after.filter((c) => c === "draft_prepare")).toHaveLength(2);
  expect(after).not.toContain("draft_broadcast");
  expect(errors).toEqual([]);
});

test("H-09 a contact payment whose data doesn't match is refused in plain words", async ({ page }) => {
  await open(page, "dashpay-contact-mismatch");
  await reviewErin(page);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result")).toContainText(MISMATCH);
});

test("H-09 a payment to an address reads Sending… while it is prepared, not Checking contact…", async ({ page }) => {
  await open(page, "dashpay-registered", "light", "&hold=draft_prepare");
  await navigate(page, "pay");
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Sending…" })).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.release("draft_prepare"));
  await expect(page.getByTestId("pay-result")).toContainText("Payment sent");
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`H-09 Accept on a not-yet-verified profile stays on, with no trust label on the row or pane (${theme})`, async ({ page }) => {
    const errors = await open(page, "dashpay-unverified-request", theme);
    await openContacts(page);
    await expect(row(page, "Grace Hopper").locator(".chip")).toHaveCount(0);
    await row(page, "Grace Hopper").click();
    await expect(page.getByTestId("contact-accept")).toBeEnabled();
    await expect(page.getByTestId("contact-detail")).not.toContainText(TRUST_WORDS);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`H-09 the bell keeps a not-yet-verified request's one-tap Accept, unlabelled (${theme})`, async ({ page }) => {
    const errors = await open(page, "dashpay-unverified-request", theme);
    await page.getByTestId("toolbar-bell").click();
    const grace = page.getByTestId("bell-request").filter({ hasText: "Grace Hopper" });
    await expect(grace.locator(".chip")).toHaveCount(0);
    await expect(grace).not.toContainText(TRUST_WORDS);
    await expect(grace.getByRole("button", { name: /Accept/ })).toBeEnabled();
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`H-09 Send contact request to a not-yet-verified profile stays on, unlabelled (${theme})`, async ({ page }) => {
    const errors = await open(page, "dashpay-registered", theme);
    await openContacts(page);
    await page.getByTestId("contacts-add").click();
    const field = page.getByRole("searchbox", { name: "Search username" });
    await field.fill("mat");
    await page.getByTestId("add-contact-hit").filter({ has: page.locator(".contact-row-name", { hasText: "mateo" }) }).click();
    await expect(page.getByTestId("add-contact-send")).toBeEnabled();
    await expect(page.getByTestId("add-contact")).not.toContainText(TRUST_WORDS);
    await expect(page.getByTestId("add-contact").locator(".chip")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("H-09 Pay's found user offers Send contact request to a not-yet-verified profile, unlabelled", async ({ page }) => {
  await open(page, "dashpay-registered");
  await navigate(page, "pay");
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-address").fill("mateo");
  await page.getByTestId("network-row").filter({ has: page.locator(".contact-row-name", { hasText: "mateo" }) }).click();
  await expect(page.getByTestId("pay-found-send")).toBeEnabled();
  await expect(page.getByTestId("pay-found")).not.toContainText(TRUST_WORDS);
});

test("H-09 Tools ▸ Information says what the trusted-only setting means for contact payments", async ({ page }) => {
  await open(page, "dashpay-info-trusted-only");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "information" }));
  await expect(page.getByTestId("information-dashpay")).toContainText("Own checks are off: contact payments rely on the Platform service's data.");
});

test("H-09 the notice outlives the page: a form shown again after the refusal still says it; a wallet that has caught up is not said to sync", async ({ page }) => {
  const errors = await open(page, "dashpay-contact-unchecked", "light", "&hold=draft_prepare");
  await reviewErin(page);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Checking contact…" })).toBeVisible();
  await navigate(page, "home");
  await page.evaluate(() => window.__dwFixture!.release("draft_prepare"));
  await navigate(page, "pay");
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Erin" }) }).click();
  const notice = page.getByTestId("pay-banner").and(page.locator('[data-kind="updating"]'));
  await expect(notice.getByTestId("pay-banner-text")).toHaveText(UNPAYABLE);
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("draft_broadcast");
  expect(errors).toEqual([]);
});
