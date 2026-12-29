import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, trackPageErrors, type Theme } from "./helpers";
import { SIGN_APP_ID, SIGN_HOST, SIGN_LINKS, SIGN_TX_ID, type EngineSignSheet, type SignOutcome } from "../src/fixture/sign";
import { askToSign, KEY_LIMITS_SHEET, OWN_SHEETS, SIGN_SHEETS, TOKEN_NOTE_SHEET } from "./signSheets";

// `dashpay://sign` ("Review signing request") on the fixture backend:
// review sheet, MASTER/fee/moves-funds/partial warnings, decoded fields, passphrase approval,
// idempotent broadcast retry, wrong-wallet switch, refusals, Open URI without return link,
// and light + dark visual artifact capture.

const linkState = (page: Page, outcome: SignOutcome) =>
  page.evaluate((id) => window.__dwFixture!.world.sign?.[id] ?? null, SIGN_LINKS[outcome]);

async function deliverSign(page: Page, outcome: SignOutcome, returnsTo: string | null = SIGN_HOST) {
  await page.evaluate((r) => window.__dwFixture!.deliverLinks([r]), { kind: "appSign", linkId: SIGN_LINKS[outcome], returnsTo } as const);
}

async function openSign(page: Page, outcome: SignOutcome, theme: Theme = "light", returnsTo: string | null = SIGN_HOST, scenario = "dashpay-registered") {
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("hero").waitFor();
  await deliverSign(page, outcome, returnsTo);
  const sheet = page.getByTestId("sign-sheet");
  await sheet.waitFor();
  await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
  return sheet;
}

async function openEngineSheet(page: Page, sheet: EngineSignSheet, theme: Theme) {
  await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("hero").waitFor();
  await askToSign(page, sheet);
}

async function maybeShot(page: Page, name: string) {
  if (process.env.DW_WRITE_SCREENSHOTS) {
    await fontsReady(page);
    await page.screenshot({ path: `test-results/app-sign-${name}.png` });
  }
}

for (const theme of ["light", "dark"] as const) {
  test(`reviews credit transfer, approves with passphrase, and returns to app (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    const sheet = await openSign(page, "ok", theme);
    await expect(sheet.getByRole("heading", { name: "Review signing request" })).toBeVisible();
    await expect(page.getByTestId("sign-app-id")).toHaveText(SIGN_APP_ID);
    await expect(page.getByTestId("sign-returns-to")).toHaveText(`Returns to ${SIGN_HOST}`);
    await expect(page.getByTestId("sign-summary")).toContainText("Transfer 0.015 DASH");
    await expect(page.getByTestId("sign-warning-movesFunds")).toBeVisible();
    await expect(page.getByTestId("sign-key")).toContainText("Key #3 (TRANSFER · CRITICAL)");
    await expect(page.getByTestId("sign-raw")).not.toHaveAttribute("open", "");
    await maybeShot(page, `review-transfer-${theme}`);

    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await authorize(page, page.getByTestId("sign-approve"));
    await expect(page.getByTestId("sign-done")).toHaveText("Transition signed and broadcast to Dash Platform.");
    await expect(page.getByTestId("sign-txid")).toContainText(SIGN_TX_ID);
    await expect(page.getByTestId("sign-return")).toHaveText(`Return to ${SIGN_HOST}`);
    await maybeShot(page, `done-${theme}`);

    expect((await linkState(page, "ok"))?.answer).toBe("ok");
    await page.getByTestId("sign-return").click();
    await expect(page.getByTestId("sign-sheet")).toHaveCount(0);
    expect((await linkState(page, "ok"))?.returned).toBe(true);
    expect(errors).toEqual([]);
  });

  test(`shows MASTER key warning and key items for identity update (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openSign(page, "masterKey", theme);
    await expect(page.getByTestId("sign-warning-masterKey")).toContainText("MASTER key");
    await expect(page.getByTestId("sign-key")).toContainText("Key #0 (AUTHENTICATION · MASTER)");
    await expect(page.getByTestId("sign-item")).toHaveCount(2);
    await maybeShot(page, `master-key-${theme}`);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`shows batch governance actions and fee increase warning (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openSign(page, "batch", theme);
    await expect(page.getByTestId("sign-warning-feeIncrease")).toContainText("+15%");
    await expect(page.getByTestId("sign-fee-increase")).toContainText("+15% processing fee");
    await expect(page.getByTestId("sign-item")).toHaveCount(2);
    await maybeShot(page, `batch-gov-${theme}`);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`shows a document create's voting fee and its fields (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openEngineSheet(page, SIGN_SHEETS.charterElected, theme);
    const fee = "0.5 DASH";
    await expect(page.getByTestId("sign-summary")).toContainText(`${fee} voting fee`);
    await expect(page.getByTestId("sign-warning-movesFunds")).toBeVisible();
    await expect(page.getByTestId("sign-item-warning")).toContainText(`${fee} voting fee from your DashPay balance`);
    const fields = page.getByTestId("sign-item-fields-0");
    await expect(fields.locator(".detail-row", { hasText: "Voting fee" })).toContainText(fee);
    await expect(page.getByTestId("sign-sheet")).not.toContainText("credits");
    await expect(fields.locator(".detail-row", { hasText: "members" })).toContainText("[CiSEwh7YJgLpZigfNoV2LGyrzk3s6m2W7Yb56fQP2ofh]");
    await maybeShot(page, `charter-deposit-${theme}`);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  for (const [name, own] of Object.entries(OWN_SHEETS)) {
    test(`says what a request does to the user's own username, profile or tokens: ${name} (${theme})`, async ({ page }) => {
      await openEngineSheet(page, own, theme);
      // The engine's words, but for the amount in Platform's own unit.
      await expect(page.getByTestId("sign-summary")).toHaveText(own.summary.replace(/ \(\d+ credits\)/, ""));
      await expect(page.getByTestId("sign-warning-movesFunds")).toHaveText(
        "This request spends, sells or gives away something of value, or changes where you get paid.",
      );
      await expect(page.getByTestId("sign-item-warning")).toHaveText(own.items[0].warning!);
      const fits = await page.getByTestId("sign-sheet").evaluate((el) => el.scrollWidth <= el.clientWidth);
      expect(fits).toBe(true);
      await maybeShot(page, `own-${name}-${theme}`);
      await fontsReady(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
    });
  }

  test(`says how much of a long note it shows, and opens the raw fields for the rest (${theme})`, async ({ page }) => {
    await openEngineSheet(page, TOKEN_NOTE_SHEET, theme);
    const rows = page.getByTestId("sign-item-fields-0").locator(".detail-row");
    await expect(rows.last()).toHaveText("Characters shown256 of 412");
    await expect(rows.filter({ hasText: "Token position" })).toHaveText("Token position0");
    await expect(page.getByTestId("sign-warning-partialDescription")).toBeVisible();
    await expect(page.getByTestId("sign-raw")).toHaveAttribute("open", "");
    await page.evaluate(() => window.__dwFixture!.setLanguage("de"));
    await expect(rows.last()).toHaveText("Angezeigte Zeichen256 von 412");
    await maybeShot(page, `token-note-${theme}`);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test(`says what a key that gets new limits can do (${theme})`, async ({ page }) => {
    await openEngineSheet(page, KEY_LIMITS_SHEET, theme);
    await expect(page.getByTestId("sign-item-warning")).toHaveText(KEY_LIMITS_SHEET.items[0].warning!);
    await expect(page.getByTestId("sign-warning-masterKey")).toBeVisible();
    await expect(page.getByTestId("sign-warning-movesFunds")).toHaveCount(0);
    const fits = await page.getByTestId("sign-sheet").evaluate((el) => el.scrollWidth <= el.clientWidth);
    expect(fits).toBe(true);
    await maybeShot(page, `key-limits-${theme}`);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test(`wraps a 4 KB document field without widening the sheet (${theme})`, async ({ page }) => {
    await openEngineSheet(page, SIGN_SHEETS.charterProposal, theme);
    const row = page.getByTestId("sign-item-fields-0").locator(".detail-row", { hasText: "description" });
    await expect(row).toBeVisible();
    const fits = await page.getByTestId("sign-sheet").evaluate((el) => el.scrollWidth <= el.clientWidth);
    expect(fits).toBe(true);
    await row.scrollIntoViewIfNeeded();
    await maybeShot(page, `charter-proposal-${theme}`);
  });

  test(`auto-expands decoded fields when description is partial (${theme})`, async ({ page }) => {
    await openSign(page, "partial", theme);
    await expect(page.getByTestId("sign-warning-partialDescription")).toBeVisible();
    await expect(page.getByTestId("sign-raw")).toHaveAttribute("open", "");
    await expect(page.getByTestId("sign-raw-json")).toBeVisible();
    await maybeShot(page, `partial-raw-${theme}`);
  });
  test(`broadcast failure offers idempotent retry without re-prompting (${theme})`, async ({ page }) => {
    await openSign(page, "broadcastFailed", theme);
    await authorize(page, page.getByTestId("sign-approve"));
    await expect(page.getByTestId("sign-broadcast-failed")).toBeVisible();
    await expect(page.getByTestId("sign-return")).toHaveCount(0);
    await maybeShot(page, `broadcast-failed-${theme}`);

    await page.getByTestId("sign-retry").click();
    await expect(page.getByTestId("sign-done")).toBeVisible();
    expect((await linkState(page, "broadcastFailed"))?.retries).toBe(1);
  });

  test(`wrong wallet asks user to switch wallets and never switches silently (${theme})`, async ({ page }) => {
    await openSign(page, "wrongWallet", theme, SIGN_HOST, "two-wallets");
    await expect(page.getByTestId("sign-wrong-wallet")).toContainText("Savings");
    await expect(page.getByTestId("sign-switch-wallet")).toHaveText("Switch to Savings");
    await maybeShot(page, `wrong-wallet-${theme}`);

    await page.getByTestId("sign-switch-wallet").click();
    await expect(page.locator("[data-testid=sign-body][data-phase=sheet]")).toBeVisible();
    await expect(page.getByTestId("sign-approve")).toBeVisible();
  });
}

test("Open URI accepts dashpay://sign with no return link and Deny closes immediately", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dashpay://sign?v=2&n=t&exp=1900000000&st=AQID");
  await page.getByTestId("open-uri-open").click();
  await page.locator("[data-testid=sign-body][data-phase=sheet]").waitFor();
  await expect(page.getByTestId("sign-returns-to")).toHaveCount(0);
  await page.getByTestId("sign-deny").click();
  await expect(page.getByTestId("sign-sheet")).toHaveCount(0);
});

test("stale request refuses cleanly and keeps Return to app", async ({ page }) => {
  await openSign(page, "stale");
  await expect(page.getByTestId("sign-refusal")).toContainText("expired");
  await expect(page.getByTestId("sign-return")).toBeVisible();
  await page.getByTestId("sign-return").click();
  await expect(page.getByTestId("sign-sheet")).toHaveCount(0);
  expect((await linkState(page, "stale"))?.returned).toBe(true);
});
