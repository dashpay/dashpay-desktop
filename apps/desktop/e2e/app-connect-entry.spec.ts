import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, openProfileFromHeader, trackPageErrors } from "./helpers";
import { openIdentities } from "./identities";
import { PAYEE } from "./wallet";

// "Connect an app" entry points (Settings ▸ Advanced ▸ Connected apps, and DashPay / My Profile):
// pastes a `dashpay://connect` link or scans a QR code, routes valid links through File ▸ Open URI's
// path to open AppConnectSheet without a return link, and keeps the sheet open with an inline error
// for invalid or non-connect links.

const FIXTURE_CONNECT_LINK = "dashpay://connect?v=2&fixture=1";
const qrImage = (...lines: string[]) => ["fixture-qr:", ...lines].join("\n");

async function mockClipboard(page: Page, text: string) {
  await page.evaluate((value) => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText: async () => value },
    });
  }, text);
}

async function openProfile(page: Page) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await openProfileFromHeader(page);
  await page.getByTestId("profile-header").waitFor();
  return errors;
}

test("Settings > Connected Apps: pastes a fixture connect link and opens AppConnectSheet", async ({ page }) => {
  const errors = await openIdentities(page, "dashpay-connected-apps");
  await page.getByTestId("connected-apps-card").waitFor();

  const entry = page.getByTestId("connected-apps-connect");
  await expect(entry).toHaveText("Connect an app");
  await entry.click();

  const sheet = page.getByTestId("connect-app-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.getByRole("heading", { name: "Connect an app" })).toBeVisible();
  await expect(sheet.getByTestId("connect-app-no-return")).toContainText("switch back to the app yourself");
  await expect(sheet.getByTestId("connect-app-submit")).toBeDisabled();

  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);

  await mockClipboard(page, FIXTURE_CONNECT_LINK);
  await sheet.getByTestId("connect-app-paste").click();
  await expect(sheet.getByTestId("connect-app-input")).toHaveValue(FIXTURE_CONNECT_LINK);
  await expect(sheet.getByTestId("connect-app-submit")).toBeEnabled();

  await sheet.getByTestId("connect-app-submit").click();
  await expect(sheet).toHaveCount(0);
  await page.locator("[data-testid=connect-body][data-phase=sheet]").waitFor();
  await expect(page.getByTestId("connect-claim")).toHaveText("“Yappr” (name given by the app, not verified)");
  await expect(page.getByTestId("connect-returns-to")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("DashPay (My profile): pastes a fixture connect link and opens AppConnectSheet", async ({ page }) => {
  const errors = await openProfile(page);

  const entry = page.getByTestId("profile-connect-app");
  await expect(entry).toHaveText("Connect an app");
  await entry.click();

  const sheet = page.getByTestId("connect-app-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("connect-app-no-return")).toContainText("switch back to the app yourself");

  await mockClipboard(page, FIXTURE_CONNECT_LINK);
  await sheet.getByTestId("connect-app-paste").click();
  await expect(sheet.getByTestId("connect-app-input")).toHaveValue(FIXTURE_CONNECT_LINK);
  await sheet.getByTestId("connect-app-submit").click();

  await expect(sheet).toHaveCount(0);
  await page.locator("[data-testid=connect-body][data-phase=sheet]").waitFor();
  await expect(page.getByTestId("connect-claim")).toHaveText("“Yappr” (name given by the app, not verified)");
  await expect(page.getByTestId("connect-returns-to")).toHaveCount(0);

  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("invalid and non-connect links show an inline error and keep the sheet open", async ({ page }) => {
  const errors = await openProfile(page);
  const entry = page.getByTestId("profile-connect-app");
  await entry.click();

  const sheet = page.getByTestId("connect-app-sheet");
  const input = sheet.getByTestId("connect-app-input");
  const submit = sheet.getByTestId("connect-app-submit");

  // Garbage text is rejected inline.
  await input.fill("https://example.com/not-a-connect-link");
  await submit.click();
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("connect-app-error")).toContainText("dashpay://connect");
  await expect(page.getByTestId("connect-sheet")).toHaveCount(0);

  // A valid Dash payment link is rejected inline rather than navigating to Pay.
  await input.fill(`dash:${PAYEE}?amount=0.1`);
  await expect(sheet.getByTestId("connect-app-error")).toHaveCount(0);
  await submit.click();
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("connect-app-error")).toContainText("dashpay://connect");
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("connect-sheet")).toHaveCount(0);

  // Escape closes the sheet and returns focus to the opener.
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(entry).toBeFocused();
  expect(errors).toEqual([]);
});

test("Escape still closes the sheet after a delayed invalid link response", async ({ page }) => {
  await openIdentities(page, "dashpay-connected-apps-empty");
  const entry = page.getByTestId("connected-apps-connect");
  await entry.click();
  const sheet = page.getByTestId("connect-app-sheet");
  const input = sheet.getByTestId("connect-app-input");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("route_link"));

  await input.fill("https://example.invalid/x");
  await input.press("Enter");
  await expect(input).toBeDisabled();
  await input.evaluate((field) => field.blur());
  // A frame passes before the refusal: the sheet has parked focus on itself (keepFocusIn).
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await expect(sheet).toBeFocused();
  await release.evaluate((finish) => finish());

  await expect(sheet.getByTestId("connect-app-error")).toContainText("dashpay://connect");
  // The field takes focus back from its sheet.
  await expect(input).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(entry).toBeFocused();
});

test("QR scan opens AppConnectSheet on a connect link and reports non-connect QR codes inline", async ({ page }) => {
  const errors = await openIdentities(page, "dashpay-connected-apps-empty");
  await page.getByTestId("connected-apps-card").waitFor();
  await page.getByTestId("connected-apps-connect").click();

  const sheet = page.getByTestId("connect-app-sheet");
  await expect(sheet).toBeVisible();

  await page.evaluate((img) => {
    window.__dwFixture!.world.tools.files.open = { name: "pay.png", data: btoa(img) };
  }, qrImage(`dash:${PAYEE}`));
  await sheet.getByTestId("connect-app-scan-image").click();
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("connect-app-error")).toContainText("No app sign-in link");
  await expect(page.getByTestId("connect-sheet")).toHaveCount(0);

  await page.evaluate((img) => {
    window.__dwFixture!.world.tools.files.open = { name: "connect.png", data: btoa(img) };
  }, qrImage(FIXTURE_CONNECT_LINK));
  await sheet.getByTestId("connect-app-scan-image").click();
  await expect(sheet).toHaveCount(0);
  await page.locator("[data-testid=connect-body][data-phase=sheet]").waitFor();
  await expect(page.getByTestId("connect-returns-to")).toHaveCount(0);
  expect(errors).toEqual([]);
});
