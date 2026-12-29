import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { armed, authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

async function openProfile(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("page-profile")).toBeVisible();
  return errors;
}

const assetLocks = (page: Page) => page.evaluate(() => window.__dwFixture!.world.dashpay.assetLocks);
const identityCount = (page: Page) => page.evaluate(() => window.__dwFixture!.world.dashpay.identities.length);

test("Add username shows only for an identity that already owns at least one username", async ({ page }) => {
  const errors = await openProfile(page, "dashpay-no-username");
  await expect(page.getByTestId("profile-choose-name")).toBeVisible();
  await expect(page.getByTestId("profile-add-username")).toHaveCount(0);

  await openProfile(page, "dashpay-one-username");
  await expect(page.getByTestId("profile-choose-name")).toHaveCount(0);
  await expect(page.getByTestId("profile-add-username")).toBeVisible();
  await expect(page.getByTestId("profile-add-username")).toHaveText("Add username");
  await expect(page.getByTestId("profile-set-primary")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("extra username registration and primary-name chooser: availability, credit fee preview, grant, no asset lock, primary switch persists", async ({
  page,
}) => {
  const errors = await openProfile(page, "dashpay-one-username");
  const locksBefore = await assetLocks(page);
  await expect(page.getByTestId("profile-username")).toHaveText("@alice");
  await expect(page.getByTestId("profile-add-username")).toBeVisible();

  // Step 1: Add a username (no Pay with / source step).
  await page.getByTestId("profile-add-username").click();
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  // #1776: the page is Add username, not Join DashPay.
  await expect(page.getByTestId("page-header").getByRole("heading", { level: 1 })).toHaveText("Add username");
  await expect(page.getByTestId("registration-step")).toHaveText("Step 1 of 2");
  await expect(page.getByTestId("registration-name").getByRole("heading", { level: 2 })).toHaveText("Add a Dash username");
  const field = page.getByTestId("registration-name-field");
  const next = page.getByTestId("registration-next");

  // Availability checks: own name, taken by someone else, locked, then available.
  await field.fill("alice");
  await expect(page.getByTestId("registration-availability")).toHaveText("You already own this username");
  await expect(next).toBeDisabled();

  await field.fill("bob");
  await expect(page.getByTestId("registration-availability")).toHaveText("Username taken");
  await expect(next).toBeDisabled();

  await field.fill("satoshi");
  await expect(page.getByTestId("registration-availability")).toHaveText("This username is blocked");
  await expect(next).toBeDisabled();

  await field.fill("alice2");
  await expect(page.getByTestId("registration-availability")).toHaveText("Username available");
  await expect(next).toBeEnabled();

  // Step 2: Confirm with credit fee preview (no asset lock, no new identity).
  await next.click();
  await expect(page.getByTestId("registration-step")).toHaveText("Step 2 of 2");
  await expect(page.getByTestId("registration-confirm").getByRole("heading", { level: 2 })).toHaveText("Confirm your new username");
  await expect(page.getByTestId("registration-cost")).toHaveText(/Total, up to.*0\.02 tDASH.*From.*DashPay balance/);
  await expect(page.getByTestId("registration-accept")).toHaveCount(0);

  // Authorize grant and submit preorder + domain for the current identity.
  await authorize(page, page.getByTestId("registration-pay"));

  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "extraDone");
  await expect(page.getByTestId("registration-screen").getByRole("heading", { level: 2 })).toHaveText("Added @alice2");
  expect(await assetLocks(page)).toBe(locksBefore);
  expect(await identityCount(page)).toBe(1);

  // Back to My Profile: both names listed, original @alice still primary.
  await page.getByTestId("registration-profile").click();
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("profile-username")).toHaveText("@alice");
  await expect(page.getByTestId("profile-name-row")).toHaveCount(2);
  await expect(page.locator('[data-testid="profile-name-row"][data-name="alice"]')).toHaveAttribute("data-primary", "true");
  await expect(page.locator('[data-testid="profile-name-row"][data-name="alice2"]').getByTestId("profile-set-primary")).toBeVisible();

  // Switch primary to @alice2 and verify profile, Share Username, and persistence across relaunch.
  await page.locator('[data-testid="profile-name-row"][data-name="alice2"]').getByTestId("profile-set-primary").click();
  await expect(page.locator('[data-testid="profile-name-row"][data-name="alice2"]')).toHaveAttribute("data-primary", "true");
  await expect(page.getByTestId("profile-username")).toHaveText("@alice2");

  await page.getByTestId("profile-share").click();
  const shareSheet = page.getByTestId("profile-share-sheet");
  await expect(shareSheet.getByTestId("add-contact-qr-link")).toHaveText(`dashpay://user?id=${IDENTITY.alice}&username=alice2`);
  await page.keyboard.press("Escape");

  // Relaunch: local primary choice persists.
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("profile-username")).toHaveText("@alice2");
  await expect(page.locator('[data-testid="profile-name-row"][data-name="alice2"]')).toHaveAttribute("data-primary", "true");
  expect(errors).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`extra username flow steps (${theme}): 0 serious axe issues`, async ({ page }) => {
    const errors = await openProfile(page, "dashpay-one-username", theme);
    await page.getByTestId("profile-add-username").waitFor();
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("profile-add-username").click();
    await page.getByTestId("registration-name-field").fill("alice2");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("registration-next").click();
    await expect(page.getByTestId("registration-cost")).toContainText("0.02 tDASH");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`extra username completion and primary-name chooser (${theme}): 0 serious axe issues`, async ({ page }) => {
    const errors = await openProfile(page, "dashpay-one-username", theme);
    await page.getByTestId("profile-add-username").click();
    await page.getByTestId("registration-name-field").fill("alice2");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await page.getByTestId("registration-next").click();
    await authorize(page, page.getByTestId("registration-pay"));
    await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "extraDone");
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("registration-profile").click();
    await page.getByTestId("profile-set-primary").waitFor();
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("contested extra username: shows voting notice, contest-fund credit preview, requires I accept, enters voting flow while keeping primary name", async ({
  page,
}) => {
  const errors = await openProfile(page, "dashpay-one-username");
  const locksBefore = await assetLocks(page);
  await page.getByTestId("profile-add-username").click();
  await page.getByTestId("registration-name-field").fill("diana");
  await expect(page.getByTestId("registration-availability")).toHaveText("Needs a vote (1 hour 30 minutes). Fee: about 0.22 tDASH.");
  await page.getByTestId("registration-next").click();

  await page.getByTestId("instant-offer-decline").click();
  await expect(page.getByTestId("registration-step")).toHaveText("Step 2 of 2");
  await expect(page.getByTestId("registration-cost")).toContainText("0.22 tDASH");
  await expect(page.getByTestId("registration-confirm-contested")).toHaveText("Goes to a vote for 1 hour 30 minutes. If someone else gets it or it's blocked, the voting fee isn't returned.");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await authorize(page, page.getByTestId("registration-pay"));

  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "voting");
  await expect(page.getByTestId("registration-screen").getByRole("heading", { level: 2 })).toHaveText("Voting for your username has begun");
  await expect(page.getByTestId("page-header").getByRole("heading", { level: 1 })).toHaveText("Add username");
  expect(await assetLocks(page)).toBe(locksBefore);

  // Done returns to My Profile showing the contest card while @alice stays primary.
  await page.getByTestId("registration-done").click();
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("profile-username")).toHaveText("@alice");
  await expect(page.getByTestId("profile-request")).toContainText("Voting – @diana");
  expect(errors).toEqual([]);
});

test("contested extra username offers the instant name and quotes both from the same identity", async ({ page }) => {
  await openProfile(page, "dashpay-extra-instant");
  const locksBefore = await assetLocks(page);
  await page.getByTestId("profile-add-username").click();
  await page.getByTestId("registration-name-field").fill("diana");
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("instant-offer-create")).toBeFocused();
  await page.keyboard.press("Enter");
  const field = page.getByTestId("registration-instant-field");
  const check = page.getByTestId("registration-instant-check");
  await expect(field).toHaveValue("diana2");
  await field.fill("alicia");
  await expect(check).toHaveAttribute("data-kind", "contested");
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await field.fill("diana2");
  await expect(check).toHaveText("Username available");
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-confirm-instant")).toContainText("@diana2");
  await expect(page.getByTestId("registration-cost")).toContainText("0.24 tDASH");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await authorize(page, page.getByTestId("registration-pay"));
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const row = fixture.world.dashpay.registrations.at(-1)!;
    while (fixture.advanceRegistration(row.draft));
  });
  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "voting");
  await expect(page.getByTestId("registration-lines")).toContainText("friends can find you as “diana2”");
  expect(await assetLocks(page)).toBe(locksBefore);
  expect(await identityCount(page)).toBe(1);
  await page.getByTestId("registration-done").click();
  await expect(page.locator('[data-testid="profile-name-row"][data-name="alice"]')).toBeVisible();
  await expect(page.locator('[data-testid="profile-name-row"][data-name="diana2"]')).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.identities[0].balance)).toBe("0");
});

test("the extra-name pair cannot start when the identity can only fund the contest", async ({ page }) => {
  await openProfile(page, "dashpay-extra-instant");
  await page.evaluate(() => { window.__dwFixture!.world.dashpay.identities[0].balance = "22000000000"; });
  await page.getByTestId("profile-add-username").click();
  await page.getByTestId("registration-name-field").fill("diana");
  await page.getByTestId("registration-next").click();
  await page.getByTestId("instant-offer-create").click();
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-quote-failed")).toHaveText("The DashPay balance does not cover this username.");
  await armed(page.getByTestId("registration-pay"));
  await expect(page.getByTestId("registration-pay")).toBeDisabled();
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations)).toEqual([]);
  await page.getByTestId("registration-top-up").click();
  await expect(page.getByTestId("topup-sheet")).toBeVisible();
  await authorize(page, page.getByTestId("topup-pay"));
  await page.getByTestId("topup-done").click();
  await expect(page.getByTestId("registration-confirm-instant")).toContainText("@diana2");
  await expect(page.getByTestId("registration-cost")).toContainText("0.24 tDASH");
  await expect(page.getByTestId("registration-accept")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations)).toEqual([]);
});

test("insufficient credits refusal and Cancel returning to My profile", async ({ page }) => {
  const errors = await openProfile(page, "dashpay-low-credits");
  const locksBefore = await assetLocks(page);
  await page.getByTestId("profile-add-username").click();
  await page.getByTestId("registration-cancel").click();
  await expect(page.getByTestId("page-profile")).toBeVisible();

  await page.getByTestId("profile-add-username").click();
  await page.getByTestId("registration-name-field").fill("alice2");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  await authorize(page, page.getByTestId("registration-pay"));
  await expect(page.getByTestId("topup-sheet")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("topup-sheet")).toHaveCount(0);
  expect(await assetLocks(page)).toBe(locksBefore);
  expect(errors).toEqual([]);
});
