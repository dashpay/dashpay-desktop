import { expect, test } from "@playwright/test";
import { CONNECT_LINKS } from "./connect";
import { SIGN_LINKS } from "../src/fixture/sign";
import { failFirstPlatformRead, makeReadyAndExpectSheet, openWaiting, setNetworkReady } from "./issue2734.shared";
import { fixtureUrl } from "./helpers";

test("Connect waits for Platform, then shows the request without a press", async ({ page }) => {
  await openWaiting(page, "connect");
  await makeReadyAndExpectSheet(page, "connect");
  await expect(page.getByTestId("connect-binding")).toHaveCount(3);
});

test("Sign waits for Platform, then shows the request without a press", async ({ page }) => {
  await openWaiting(page, "sign");
  await makeReadyAndExpectSheet(page, "sign");
  await expect(page.getByTestId("sign-summary")).toContainText("Transfer 0.015 DASH");
});

test("Connect offers Try again after a temporary failure when Platform is ready", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await setNetworkReady(page, true);
  await failFirstPlatformRead(page, "connect");
  await page.evaluate((linkId) => window.__dwFixture!.deliverLinks([{ kind: "appConnect", linkId, returnsTo: "yappr.example" }]), CONNECT_LINKS.ok);
  await page.getByTestId("connect-load-retry").waitFor();
  await page.getByTestId("connect-load-retry").click();
  await makeReadyAndExpectSheet(page, "connect");
});

test("Sign offers Try again after a temporary failure when Platform is ready", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await setNetworkReady(page, true);
  await failFirstPlatformRead(page, "sign");
  await page.evaluate((linkId) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId, returnsTo: "yappr.example" }]), SIGN_LINKS.ok);
  await page.getByTestId("sign-retry-load").waitFor();
  await page.getByTestId("sign-retry-load").click();
  await makeReadyAndExpectSheet(page, "sign");
});

test("An expired Connect request has no retry after waiting", async ({ page }) => {
  await openWaiting(page, "connect", "stale");
  await setNetworkReady(page, true);
  await page.getByTestId("connect-refusal").waitFor();
  await expect(page.getByTestId("connect-load-retry")).toHaveCount(0);
});

test("A Connect request waiting through lock and unlock still appears", async ({ page }) => {
  await openWaiting(page, "connect");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").waitFor();
  await setNetworkReady(page, true);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
  await expect(page.getByTestId("connect-binding")).toHaveCount(3);
});

test("A Sign request waiting through lock and unlock still appears", async ({ page }) => {
  await openWaiting(page, "sign");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").waitFor();
  await setNetworkReady(page, true);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
  await page.getByTestId("sign-summary").waitFor();
});
