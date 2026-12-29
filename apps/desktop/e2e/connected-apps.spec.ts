import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { armed, authorize, fixtureUrl, fontsReady, trackPageErrors, type Theme } from "./helpers";
import { toAdvanced } from "./identities";

// Settings ▸ Advanced ▸ Connected apps & Disconnect (DashPay App Connect):
// lists approved apps for the current identity (claimed name marked not verified, App ID,
// return host, key scopes, funding limit, expiry, approval date); Disconnect shows the live
// Platform credit fee, requires the passphrase, removes the row on success, and keeps it with
// a plain error on failure; mainnet works the same.

async function openConnectedApps(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await toAdvanced(page);
  await page.getByTestId("connected-apps-card").waitFor();
  return errors;
}

test("lists connected apps with unverified name, App ID, return host, scopes, limit, expiry and approval date", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  const card = page.getByTestId("connected-apps-card");
  await expect(card.getByRole("heading", { name: "Connected apps" })).toBeVisible();
  const rows = card.getByTestId("connected-app-row");
  await expect(rows).toHaveCount(2);

  const yappr = rows.nth(0);
  await expect(yappr.getByTestId("connected-app-claim")).toHaveText("“Yappr” (name given by the app, not verified)");
  await expect(yappr.getByTestId("connected-app-id")).toHaveText(/^[0-9a-f]{64}$/);
  await expect(yappr.getByTestId("connected-app-returns-to")).toContainText("yappr.example");
  await expect(yappr.getByTestId("connected-app-limit")).toContainText("0.05 tDASH");
  await expect(yappr.getByTestId("connected-app-expiry")).not.toBeEmpty();
  await expect(yappr.getByTestId("connected-app-approved")).not.toBeEmpty();
  await expect(yappr.getByTestId("connected-app-key")).toHaveCount(2);
  await expect(yappr.getByTestId("connected-app-key").nth(0)).toContainText("Key 6");
  await expect(yappr.getByTestId("connected-app-key").nth(0)).toContainText("the app or its admins add later");
  await expect(yappr.getByTestId("connected-app-key").nth(1)).toContainText("Key 7");
  await expect(yappr.getByTestId("connected-app-key").nth(1)).toContainText("DashPay profile");

  const forum = rows.nth(1);
  await expect(forum.getByTestId("connected-app-claim")).toHaveText("“Dash Forum” (name given by the app, not verified)");
  await expect(forum.getByTestId("connected-app-returns-to")).toHaveCount(0);
  await expect(forum.getByTestId("connected-app-key")).toHaveCount(1);

  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("shows empty state when no apps are connected", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps-empty");
  const empty = page.getByTestId("connected-apps-empty");
  await expect(empty).toBeVisible();
  await expect(empty).toContainText("No connected apps");
  await expect(empty).toHaveText("No connected apps");
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Disconnect shows the fee, requires the passphrase, and removes the app on success", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  const rows = page.getByTestId("connected-app-row");
  await expect(rows).toHaveCount(2);

  await rows.nth(0).getByTestId("connected-app-disconnect").click();
  const sheet = page.getByTestId("disconnect-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.getByRole("heading", { name: "Disconnect this app?" })).toBeVisible();
  await expect(sheet.getByTestId("disconnect-claim")).toHaveText("“Yappr” (name given by the app, not verified)");
  await expect(sheet.getByTestId("disconnect-fee")).toContainText("Fee: about");
  await expect(sheet.getByTestId("disconnect-fee")).toContainText("DASH.");

  await sheet.getByTestId("disconnect-confirm").click();
  const grantSheet = page.getByTestId("grant-sheet");
  await expect(grantSheet).toBeVisible();
  await expect(grantSheet).toContainText("Enter your passphrase to disconnect this app.");

  // Wrong passphrase shows an error and keeps the sheet open.
  await grantSheet.getByTestId("grant-sheet-field").fill("wrong-passphrase");
  await grantSheet.getByTestId("grant-sheet-submit").click();
  await expect(grantSheet.getByTestId("grant-sheet-error")).not.toBeEmpty();

  // Correct passphrase disconnects and removes the row.
  await authorize(page, "pending");
  await expect(page.getByTestId("disconnect-sheet")).toHaveCount(0);
  await expect(page.getByTestId("connected-apps-done")).toHaveText("Disconnected “Yappr”.");
  await expect(page.getByTestId("connected-app-row")).toHaveCount(1);
  await expect(page.getByTestId("connected-app-row").nth(0).getByTestId("connected-app-claim")).toContainText("Dash Forum");

  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Disconnect failure shows a plain error and keeps the row in the list", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  const rows = page.getByTestId("connected-app-row");
  await rows.nth(0).getByTestId("connected-app-disconnect").click();
  await expect(page.getByTestId("disconnect-fee")).toContainText("DASH.");

  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "notConfirmed";
  });
  await authorize(page, page.getByTestId("disconnect-confirm"));

  await expect(page.getByTestId("disconnect-error")).toContainText(
    "The change wasn't confirmed, so the keys may already be disabled. Try again: DashPay Desktop checks first, so you don't pay twice.",
  );
  await page.getByTestId("disconnect-cancel").click();
  await expect(page.getByTestId("disconnect-sheet")).toHaveCount(0);
  await expect(page.getByTestId("connected-app-row")).toHaveCount(2);
  expect(errors).toEqual([]);
});

test("Disconnect refuses unverified key ownership with a plain error", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "unverifiedKey";
  });
  await page.getByTestId("connected-app-row").nth(0).getByTestId("connected-app-disconnect").click();
  await expect(page.getByTestId("disconnect-error")).toContainText(
    "Couldn't tell which keys belong to this app, so nothing was changed.",
  );
  await armed(page.getByTestId("disconnect-confirm"));
  await expect(page.getByTestId("disconnect-confirm")).toBeDisabled();
  expect(errors).toEqual([]);
});

test("a partial Disconnect reports the disabled keys and leaves the app reachable", async ({ page }) => {
  await openConnectedApps(page, "dashpay-connected-apps");
  const app = page.getByTestId("connected-app-row").first();
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "partial";
  });
  await app.getByTestId("connected-app-disconnect").click();
  await expect(page.getByTestId("disconnect-sheet").getByTestId("connected-app-key")).toHaveCount(1);
  await authorize(page, page.getByTestId("disconnect-confirm"));
  await expect(page.getByTestId("connected-apps-done")).toHaveText("1 of 2 keys disabled. Disconnect again to finish.");
  await expect(app.getByTestId("connected-app-key")).toHaveCount(1);
  await expect(app.getByTestId("connected-app-disconnect")).toBeEnabled();
});

test("Disconnect reports pending confirmation when a recorded key is unresolved", async ({ page }) => {
  await openConnectedApps(page, "dashpay-connected-apps");
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "unresolvedKey";
  });
  await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
  await authorize(page, page.getByTestId("disconnect-confirm"));
  await expect(page.getByTestId("connected-apps-done")).toHaveText(
    "Disconnect pending for “Yappr”. DashPay Desktop couldn’t confirm all keys are disabled.",
  );
});

test("older keys require individual confirmation before Disconnect", async ({ page }) => {
  await openConnectedApps(page, "dashpay-connected-apps");
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "legacyConfirmation";
  });
  await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
  const group = page.getByRole("group", { name: "Confirm older app keys" });
  await expect(group).toBeVisible();
  const confirm = page.getByTestId("disconnect-confirm");
  await armed(confirm);
  await expect(confirm).toBeDisabled();
  await group.getByRole("checkbox", { name: "Key 6 belongs to this app" }).check();
  await armed(confirm);
  await expect(confirm).toBeDisabled();
  await group.getByRole("checkbox", { name: "Key 7 belongs to this app" }).check();
  await expect(confirm).toBeEnabled();
  await authorize(page, confirm);
  await expect(page.getByTestId("connected-apps-done")).toHaveText("Disconnected “Yappr”.");
});

test("a fee increase refreshes the open Disconnect sheet to a no-fee check", async ({ page }) => {
  await openConnectedApps(page, "dashpay-connected-apps");
  const app = page.getByTestId("connected-app-row").first();
  await app.getByTestId("connected-app-disconnect").click();
  const confirm = page.getByTestId("disconnect-confirm");
  await expect(confirm).toHaveText("Disconnect");
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "pendingFeeTooHigh";
  });
  await authorize(page, confirm);
  await expect(confirm).toHaveText("Check earlier attempt");
  await expect(page.getByTestId("disconnect-fee")).toContainText("without sending an update or charging a fee");
  await authorize(page, confirm);
  await expect(page.getByTestId("connected-apps-done")).toHaveText("Disconnected “Yappr”.");
});

test("a pending Disconnect can be checked without a new fee", async ({ page }) => {
  await openConnectedApps(page, "dashpay-connected-apps");
  const app = page.getByTestId("connected-app-row").first();
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "checkAttempt";
  });
  await app.getByTestId("connected-app-disconnect").click();
  await expect(page.getByTestId("disconnect-fee")).toContainText("without sending an update or charging a fee");
  const check = page.getByTestId("disconnect-confirm");
  await expect(check).toHaveText("Check earlier attempt");
  await authorize(page, check);
  await expect(page.getByTestId("connected-apps-done")).toHaveText("Disconnected “Yappr”.");
});

test("lists and disconnects connected apps on mainnet", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-connected-apps", "light", "&network=mainnet"));
  await page.getByTestId("toolbar").waitFor();
  await toAdvanced(page);
  const card = page.getByTestId("connected-apps-card");
  const rows = card.getByTestId("connected-app-row");
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0).getByTestId("connected-app-claim")).toHaveText("“Yappr” (name given by the app, not verified)");
  await expect(rows.nth(0).getByTestId("connected-app-limit")).toContainText("0.05 DASH");

  await rows.nth(0).getByTestId("connected-app-disconnect").click();
  const sheet = page.getByTestId("disconnect-sheet");
  await expect(sheet.getByTestId("disconnect-fee")).toContainText("DASH.");
  await authorize(page, sheet.getByTestId("disconnect-confirm"));
  await expect(page.getByTestId("connected-apps-done")).toHaveText("Disconnected “Yappr”.");
  await expect(rows).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("keeps the funding-limit value and unit label consistent under non-DASH display units", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-connected-apps", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-unit-milliDash").click();
  await expect(page.getByTestId("settings-unit-milliDash")).toHaveAttribute("aria-pressed", "true");
  await page.getByTestId("settings-tabs-advanced").click();
  await page.getByTestId("connected-apps-card").waitFor();
  const limit = page.getByTestId("connected-app-row").nth(0).getByTestId("connected-app-limit");
  await expect(limit).toContainText("50.00 mtDASH");
  await expect(limit).not.toContainText("0.05 tDASH");
  expect(errors).toEqual([]);
});

test("Disconnect sheet shows only the keys included in the live quote", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  const yappr = page.getByTestId("connected-app-row").nth(0);
  await expect(yappr.getByTestId("connected-app-key")).toHaveCount(2);

  // Simulate Key 7 being disabled on Platform after the inventory loaded.
  await page.evaluate(() => {
    const app = window.__dwFixture!.world.connectedApps![0];
    app.keys = app.keys.filter((k) => k.keyId === 6);
  });

  await yappr.getByTestId("connected-app-disconnect").click();
  const sheet = page.getByTestId("disconnect-sheet");
  await expect(sheet.getByTestId("disconnect-fee")).toContainText("DASH.");
  await expect(sheet.getByTestId("disconnect-keys").getByTestId("connected-app-key")).toHaveCount(1);
  await expect(sheet.getByTestId("disconnect-keys")).toContainText("Key 6");
  await expect(sheet.getByTestId("disconnect-keys")).not.toContainText("Key 7");
  expect(errors).toEqual([]);
});

test("Disconnect warns when an earlier sign-in response was still in flight", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  await page.getByTestId("connected-app-row").nth(0).getByTestId("connected-app-disconnect").click();
  await expect(page.getByTestId("disconnect-fee")).toContainText("DASH.");
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "responseInFlight";
  });
  await authorize(page, page.getByTestId("disconnect-confirm"));

  await expect(page.getByTestId("disconnect-sheet")).toHaveCount(0);
  const done = page.getByTestId("connected-apps-done");
  await expect(done).toHaveAttribute("role", "alert");
  await expect(done).toContainText("Disconnected “Yappr”. A key may already have reached the app.");
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Disconnect auto-requotes after grant_exceeded and shows both error and updated fee", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  await page.getByTestId("connected-app-row").nth(0).getByTestId("connected-app-disconnect").click();
  await expect(page.getByTestId("disconnect-fee")).toContainText("DASH.");

  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "grantExceeded";
  });
  await authorize(page, page.getByTestId("disconnect-confirm"));

  await expect(page.getByTestId("disconnect-error")).toContainText("fee changed while disconnecting");
  await expect(page.getByTestId("disconnect-fee")).toContainText("DASH.");
  await expect(page.getByTestId("disconnect-confirm")).toBeEnabled();

  // User reviews the refreshed fee and confirms again.
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "ok";
  });
  await authorize(page, page.getByTestId("disconnect-confirm"));
  await expect(page.getByTestId("connected-apps-done")).toHaveText("Disconnected “Yappr”.");
  expect(errors).toEqual([]);
});

test("Re-quoted Disconnect discloses any known or possible earlier conflict charge", async ({ page }) => {
  const errors = await openConnectedApps(page, "dashpay-connected-apps");
  await page.evaluate(() => {
    window.__dwFixture!.world.disconnectOutcome = "priorChargeKnown";
  });
  await page.getByTestId("connected-app-row").nth(0).getByTestId("connected-app-disconnect").click();
  const prior = page.getByTestId("disconnect-prior-charge");
  await expect(prior).toHaveAttribute("role", "alert");
  await expect(prior).toContainText("up to 0.000005 tDASH were debited");
  await expect(page.getByTestId("disconnect-fee")).toContainText("DASH.");
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});
