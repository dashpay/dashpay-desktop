import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { artifactPath, expectNoCreateUnsigned, expectWatchOnlyPayment, fixtureUrl, fontsReady, THEMES, trackPageErrors, type Theme } from "./helpers";

// Send ▸ Payment request (BIP70/BIP72, IOS-049) on the fixture backend (fixture/paymentRequests.ts:
// the request URL's host picks dw-app's answer). The request is fetched only once its screen
// shows, it is paid through the normal confirm sheet, and the result says what the merchant
// answered.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function openFunded(page: Page, theme: Theme = "light") {
  await page.goto(fixtureUrl("funded", theme));
  await page.getByTestId("hero").waitFor();
}

const openUri = async (page: Page, uri: string) => {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill(uri);
  await page.getByTestId("open-uri-open").click();
};

const fetches = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "bip70_open").length);

/** Pays from the Dash wallet: what the merchant answers does not depend on the balance (swap-shielded.spec.ts pays from Shielded). */
async function confirmAndSend(page: Page) {
  await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-request-review").click();
  const send = page.getByTestId("pay-confirm-send");
  await expect(send).toBeEnabled({ timeout: 10_000 });
  await page.getByTestId("pay-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
  await send.click();
}

// The merchant's answer is on the result's Details panel, beside the fee and the txid.
async function openResultDetails(page: Page) {
  await page.getByTestId("pay-result-details-toggle").click();
  await expect(page.getByTestId("pay-result-note")).toBeVisible();
}

test("#2377 a payment request stops asking to send when the wallet becomes watch-only", async ({ page }) => {
  await openFunded(page);
  await openUri(page, "dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("pay-request-review").click();
  await expectWatchOnlyPayment(page);
});

test("IOS-049 a verified payment request: merchant, memo, outputs, expiry; paid once, with the merchant's answer", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openFunded(page);
  await openUri(page, `dash:${ADDRESS}?amount=9&r=https://shop.example/pr/1042`);
  const panel = page.getByTestId("pay-request");
  await expect(page.getByTestId("pay-request-name")).toHaveText("Example Shop Ltd");
  await expect(panel).toContainText("Verified");
  await expect(page.getByTestId("pay-request-memo")).toContainText("Order #A-1042");
  // BIP72: the request's amount, not the link's 9.
  await expect(page.getByTestId("pay-request-output-0")).toContainText(ADDRESS);
  await expect(page.getByTestId("pay-request-total")).toContainText("0.15");
  await expect(page.getByTestId("pay-request-expiry")).toContainText(/^Expires\s*in \d+:\d\d$/);
  await confirmAndSend(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await openResultDetails(page);
  await expect(page.getByTestId("pay-result-note")).toHaveText("The merchant confirmed the payment.");
  await expect(page.getByTestId("pay-result-memo")).toContainText("Message from the merchant");
  await expect(page.getByTestId("pay-result-memo-text")).toHaveText("Thank you! Your order is confirmed.");
  await page.getByTestId("pay-result-close").click();
  // The order has its payment: no second one is offered.
  await expect(page.getByTestId("pay-request-paid")).toBeVisible();
  await expect(page.getByTestId("pay-request-review")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("IOS-049 a request with several outputs pays them all in one confirm", async ({ page }) => {
  await openFunded(page);
  await openUri(page, "dash:?r=https://split.example/basket/77");
  await expect(page.getByTestId("pay-request-output-2")).toBeVisible();
  await page.getByTestId("pay-request-review").click();
  await expect(page.getByTestId("pay-confirm-recipient-2")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-request-merchant")).toContainText("Example Market");
  await expectNoCreateUnsigned(page);
});

test("IOS-049 an unsigned request is payable but says it is not verified", async ({ page }) => {
  await openFunded(page);
  await openUri(page, "dash:?r=https://unsigned.example/invoice/19");
  await expect(page.getByTestId("pay-request-merchant")).toContainText("Not verified");
  await expect(page.getByTestId("pay-request-unverified-note")).toContainText("unsigned.example");
  await page.getByTestId("pay-request-review").click();
  await expect(page.getByTestId("pay-confirm-request-unverified")).toBeVisible();
});

test("IOS-049 a merchant that does not acknowledge: sent, and said so", async ({ page }) => {
  await openFunded(page);
  await openUri(page, "dash:?r=https://nack.example/pr/1043");
  await confirmAndSend(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await openResultDetails(page);
  await expect(page.getByTestId("pay-result-note")).toContainText("the merchant may not have been told");
});

test("IOS-049 an already paid request, and each failure, offer no payment", async ({ page }) => {
  await openFunded(page);
  await openUri(page, "dash:?r=https://paid.example/pr/1001");
  await expect(page.getByTestId("pay-request-paid")).toBeVisible();
  await expect(page.getByTestId("pay-request-review")).toHaveCount(0);
  for (const [host, text] of [
    ["badsig.example", "signature isn't valid"],
    ["untrusted.example", "certificate isn't trusted"],
    ["expired.example", "has expired"],
    ["mainnet.example", "another network (main)"],
    ["big.example", "is too large"],
  ] as const) {
    await openUri(page, `dash:${ADDRESS}?r=https://${host}/pr`);
    await expect(page.getByTestId("pay-request-failure")).toContainText(text);
    // Only a fetch failure offers the link's own address.
    await expect(page.getByTestId("pay-request-fallback")).toHaveCount(0);
  }
});

test("IOS-049 a fetch failure offers Try again, and the link's address only if the user chooses it", async ({ page }) => {
  await openFunded(page);
  await openUri(page, `dash:${ADDRESS}?amount=0.5&r=https://offline.example/pr`);
  await expect(page.getByTestId("pay-request-failure")).toContainText("could not be loaded");
  await expect(page.getByTestId("pay-request-fallback")).toBeVisible();
  await expect(page.getByTestId("pay-request-fallback-sent")).toHaveCount(0);
  const before = await fetches(page);
  await page.getByTestId("pay-request-retry").click();
  await expect.poll(() => fetches(page)).toBe(before + 1);
  await page.getByTestId("pay-request-fallback").click();
  await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESS);
});

test("IOS-049 a pasted request is offered on Send and fetched only once opened", async ({ page }) => {
  await openFunded(page);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("dash:?r=https://shop.example/pr/1042");
  await expect(page.getByTestId("pay-request-offer")).toContainText("This is a payment request from shop.example.");
  expect(await fetches(page)).toBe(0);
  await page.getByTestId("pay-request-open").click();
  await expect(page.getByTestId("pay-request-name")).toHaveText("Example Shop Ltd");
  expect(await fetches(page)).toBe(1);
});

for (const theme of THEMES) {
  test(`IOS-049 payment request states (${theme})`, async ({ page }, info) => {
    // Thirteen requests, each photographed.
    test.slow();
    await page.clock.setFixedTime(new Date(2026, 11, 6, 12, 0, 0));
    await openFunded(page, theme);
    const shot = async (name: string, testId = "pay-request") => {
      await fontsReady(page);
      await page.getByTestId(testId).screenshot({ path: artifactPath(info, `payment-request-${name}-${theme}.png`), animations: "disabled" });
    };
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill("dash:?r=https://shop.example/pr/1042");
    await expect(page.getByTestId("pay-request-offer")).toBeVisible();
    await shot("paste-offer", "pay-address-form");
    await page.getByTestId("pay-request-open").click();
    await expect(page.getByTestId("pay-request-name")).toBeVisible();
    await shot("verified");
    await page.getByTestId("pay-request-review").click();
    await expect(page.getByTestId("pay-confirm-request-merchant")).toBeVisible();
    await shot("confirm-verified", "pay-confirm");
    await page.getByTestId("pay-confirm-cancel").click();
    await openUri(page, "dash:?r=https://split.example/basket/77");
    await expect(page.getByTestId("pay-request-output-2")).toBeVisible();
    await shot("several-outputs");
    await openUri(page, "dash:?r=https://unsigned.example/invoice/19");
    await expect(page.getByTestId("pay-request-unverified-note")).toBeVisible();
    await shot("unverified");
    await page.getByTestId("pay-request-review").click();
    await expect(page.getByTestId("pay-confirm-request-unverified")).toBeVisible();
    await shot("confirm-unverified", "pay-confirm");
    await page.getByTestId("pay-confirm-cancel").click();
    await openUri(page, "dash:?r=https://paid.example/pr/1001");
    await expect(page.getByTestId("pay-request-paid")).toBeVisible();
    await shot("already-paid");
    await openUri(page, `dash:${ADDRESS}?r=https://offline.example/pr`);
    await expect(page.getByTestId("pay-request-fallback")).toBeVisible();
    await shot("fetch-failed");
    await openUri(page, `dash:${ADDRESS}?r=https://badsig.example/pr`);
    await expect(page.getByTestId("pay-request-failure")).toBeVisible();
    await shot("bad-signature");
    await openUri(page, `dash:${ADDRESS}?r=https://expired.example/pr`);
    await expect(page.getByTestId("pay-request-failure")).toContainText("has expired");
    await shot("expired");
    await openUri(page, "dash:?r=https://shop.example/pr/1042");
    await expect(page.getByTestId("pay-request-review")).toBeVisible();
    await confirmAndSend(page);
    await openResultDetails(page);
    await shot("sent-acknowledged", "pay-result");
    await page.getByTestId("pay-result-close").click();
    await openUri(page, "dash:?r=https://nack.example/pr/1043");
    await confirmAndSend(page);
    await openResultDetails(page);
    await shot("sent-not-acknowledged", "pay-result");
    await page.getByTestId("pay-result-close").click();
    // The link's own address was paid by those requests: offering it again warns.
    await openUri(page, `dash:${ADDRESS}?r=https://offline.example/pr`);
    await expect(page.getByTestId("pay-request-fallback-sent")).toContainText("already sent to this address");
    await shot("fetch-failed-already-sent");
  });
}
