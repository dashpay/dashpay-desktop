import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { notReady, peers, ready, refuses, times } from "./checksWait";
import { payFromDashWallet } from "./dashpay";
import { fixtureUrl, network, sendFromDash } from "./helpers";
import { BOB, expectStill, moveName, watchPlaces } from "./payeeName";
import { syncRuns, WAITS } from "./searchWaits";
import { voteIs } from "./voteClosed";

async function open(page: Page, scenario: string, route: "pay" | "joinDashPay") {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return () => page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
}

// Review writes a contact's username only once Platform says it is still theirs.
const WHO = { core: "pay-confirm-contact", shielded: "pay-balance-payee" } as const;
const SHEET = { core: "pay-confirm", shielded: "pay-balance-sheet" } as const;
const GO = { core: "pay-confirm-send", shielded: "pay-balance-go" } as const;
type From = keyof typeof WHO;
const who = (page: Page, from: From) => page.getByTestId(WHO[from]).locator(from === "core" ? ".pay-payee-names" : "xpath=.");

async function pickBob(page: Page) {
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-picker-row").filter({ hasText: "Bob Builder" }).first().click();
}
async function review(page: Page, from: From) {
  if (from === "core") await sendFromDash(page);
  else await page.getByTestId("pay-from-shielded").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId(WHO[from]).waitFor();
}

for (const from of ["core", "shielded"] as const) {
  test(`a contact picked before the app is ready: the review names them once it was (${from})`, async ({ page }) => {
    const go = await open(page, "dashpay-registered", "pay");
    await notReady(page, "resolve_user");
    await go();
    await pickBob(page);
    await expect.poll(() => times(page, "resolve_user")).toBe(1);
    await ready(page, "resolve_user");
    await expect.poll(() => times(page, "resolve_user")).toBe(2);
    await review(page, from);
    await expect(who(page, from)).toHaveText("Bob Builder@bob");
    expect(await times(page, "resolve_user")).toBe(2);
  });

  for (const answer of ["theirs", "another's"] as const)
    test(`the app gets ready under the open review: the username shows only if it is theirs, and nothing moves: ${answer} (${from})`, async ({ page }) => {
      const go = await open(page, "dashpay-registered", "pay");
      if (answer === "another's") await moveName(page, "bob");
      await refuses(page, "resolve_user", "platform.context_unavailable");
      await go();
      await pickBob(page);
      await review(page, from);
      await syncRuns(page, false);
      await expect(who(page, from)).toHaveText(`Bob Builder${BOB}`);
      const asked = await times(page, "resolve_user");
      const button = await page.getByTestId(GO[from]).boundingBox();
      const places = await watchPlaces(page, SHEET[from]);
      // Asked as the review opened, while the app wasn't ready.
      await page.waitForTimeout(200);
      await ready(page, "resolve_user");
      await expect(who(page, from)).toHaveText(answer === "theirs" ? "Bob Builder@bob" : `Bob Builder${BOB}`);
      await expect.poll(() => times(page, "resolve_user")).toBe(asked + 1);
      await page.waitForTimeout(300);
      if (answer === "another's") await expect(page.getByTestId(SHEET[from])).not.toContainText("@bob");
      await expectStill(places);
      expect(await page.getByTestId(GO[from]).boundingBox()).toEqual(button);
    });
}

// A scanned, pasted or opened username code is looked up before it is paid.
const CODE = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const feedback = (page: Page) => page.getByTestId("pay-scan");

test("a username's code entered before the app is ready waits, and goes on by itself", async ({ page }) => {
  const go = await open(page, "dashpay-registered", "pay");
  await notReady(page, "dashpay_verify_scanned");
  await go();
  await page.getByTestId("pay-address").fill(CODE);
  await expect(feedback(page)).toHaveText(WAITS);
  await expect(page.locator(".field-error")).toHaveCount(0);
  await ready(page, "dashpay_verify_scanned");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory");
  expect(await times(page, "dashpay_verify_scanned")).toBe(2);
});

test("a code replaced while it waits isn't paid once the app is ready", async ({ page }) => {
  const go = await open(page, "dashpay-registered", "pay");
  await notReady(page, "dashpay_verify_scanned");
  await go();
  await page.getByTestId("pay-address").fill(CODE);
  await expect(feedback(page)).toHaveText(WAITS);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await ready(page, "dashpay_verify_scanned");
  await page.waitForTimeout(800);
  await expect(page.getByTestId("pay-address-form")).not.toContainText("mallory");
  await expect(page.getByTestId("pay-amount")).toBeEnabled();
  expect(await times(page, "dashpay_verify_scanned")).toBe(1);
});

test("a code that can't be looked up once the app is ready says so, and is asked again when the device is back online", async ({ page }) => {
  const go = await open(page, "dashpay-registered", "pay");
  await refuses(page, "dashpay_verify_scanned", "platform.unavailable");
  await go();
  await page.getByTestId("pay-address").fill(CODE);
  await expect(page.locator(".pay-recipient-feedback .field-error")).toBeVisible();
  await expect(feedback(page)).not.toContainText(WAITS);
  await network(page, false);
  await refuses(page, "dashpay_verify_scanned", null);
  await network(page, true);
  await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory");
});

// The registration asks whether a username can be had.
const UNKNOWN = "Could not check availability. You can still continue.";
const AVAILABLE = "Username available";

test("a username typed in the registration before the app is ready is checked once it is", async ({ page }) => {
  const go = await open(page, "dashpay-no-identity", "joinDashPay");
  await go();
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await notReady(page, "name_availability");
  await page.getByTestId("registration-name-field").fill("alice-77");
  const line = page.getByTestId("registration-availability");
  await expect(line).toHaveText(UNKNOWN);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await ready(page, "name_availability");
  await expect(line).toHaveText(AVAILABLE);
  expect(await times(page, "name_availability")).toBe(2);
});

test("the instant username beside a voted one is checked once the app is ready too", async ({ page }) => {
  const go = await open(page, "dashpay-no-identity", "joinDashPay");
  await go();
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await page.getByTestId("registration-name-field").fill("alice");
  await page.getByTestId("registration-next").and(page.locator(":enabled")).click();
  await page.getByTestId("instant-offer-create").click();
  await notReady(page, "name_availability");
  const asked = await times(page, "name_availability");
  await page.getByTestId("registration-instant-field").fill("alice-77");
  const line = page.getByTestId("registration-instant-check");
  await expect(line).toHaveText(UNKNOWN);
  await ready(page, "name_availability");
  await expect(line).toHaveText(AVAILABLE);
  expect(await times(page, "name_availability")).toBe(asked + 2);
});

test("a voted username whose vote can't be read before the app is ready is read once it is, after Try again too", async ({ page }) => {
  const go = await open(page, "dashpay-no-identity", "joinDashPay");
  await go();
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await notReady(page, "name_availability");
  await page.getByTestId("registration-name-field").fill("alice");
  const line = page.getByTestId("registration-availability");
  await expect(line).toContainText("couldn't be checked");
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.getByTestId("registration-recheck").click();
  await expect.poll(() => times(page, "name_availability")).toBe(2);
  await expect(page.getByTestId("registration-recheck")).toBeEnabled();
  await ready(page, "name_availability");
  await expect(line).not.toContainText("couldn't be checked");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  expect(await times(page, "name_availability")).toBe(3);
});

test("an instant username that couldn't be checked is asked again when the device is back online", async ({ page }) => {
  const go = await open(page, "dashpay-no-identity", "joinDashPay");
  await go();
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await page.getByTestId("registration-name-field").fill("alice");
  await page.getByTestId("registration-next").and(page.locator(":enabled")).click();
  await page.getByTestId("instant-offer-create").click();
  await refuses(page, "name_availability", "platform.unavailable");
  await page.getByTestId("registration-instant-field").fill("alice-77");
  const line = page.getByTestId("registration-instant-check");
  await expect(line).toHaveText(UNKNOWN);
  await network(page, false);
  await refuses(page, "name_availability", null);
  await network(page, true);
  await expect(line).toHaveText(AVAILABLE);
});

for (const gone of ["the app isn't ready", "the connection is gone"] as const)
  for (const name of ["alice", "alice-77"] as const)
    test(`a username whose lookup answers that it couldn't be read, while ${gone}, is read once that is over: ${name}`, async ({ page }) => {
      const go = await open(page, "dashpay-no-identity", "joinDashPay");
      await go();
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      const away = (gone_: boolean) => (gone === "the app isn't ready" ? syncRuns(page, !gone_) : peers(page, gone_ ? 0 : 8));
      await away(true);
      await page.evaluate(() => void (window.__dwFixture!.world.dashpay.searchOffline = true));
      await page.getByTestId("registration-name-field").fill(name);
      const line = page.getByTestId("registration-availability");
      await expect(line).toContainText(name === "alice" ? "couldn't be checked" : UNKNOWN);
      await page.evaluate(() => void (window.__dwFixture!.world.dashpay.searchOffline = false));
      await page.waitForTimeout(300);
      expect(await times(page, "name_availability")).toBe(1);
      await away(false);
      await expect(line).not.toContainText(name === "alice" ? "couldn't be checked" : UNKNOWN);
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.waitForTimeout(300);
      expect(await times(page, "name_availability")).toBe(2);
    });

test("an instant username whose lookup answers that it couldn't be read is read once the app is ready", async ({ page }) => {
  const go = await open(page, "dashpay-no-identity", "joinDashPay");
  await go();
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await page.getByTestId("registration-name-field").fill("alice");
  await page.getByTestId("registration-next").and(page.locator(":enabled")).click();
  const asking = await times(page, "name_availability");
  await page.getByTestId("instant-offer-create").click();
  // The step asks about the first name again, and about the one it suggests.
  await expect.poll(() => times(page, "name_availability")).toBe(asking + 2);
  await syncRuns(page, false);
  await page.evaluate(() => void (window.__dwFixture!.world.dashpay.searchOffline = true));
  const asked = await times(page, "name_availability");
  await page.getByTestId("registration-instant-field").fill("alice-77");
  const line = page.getByTestId("registration-instant-check");
  await expect(line).toHaveText(UNKNOWN);
  await page.evaluate(() => void (window.__dwFixture!.world.dashpay.searchOffline = false));
  await syncRuns(page, true);
  await expect(line).toHaveText(AVAILABLE);
  expect(await times(page, "name_availability")).toBe(asked + 2);
});

test("an open vote whose end can't be read is asked about once for each change, and no more while that stays so", async ({ page }) => {
  const go = await open(page, "dashpay-no-identity", "joinDashPay");
  await go();
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await peers(page, 0);
  await page.getByTestId("registration-name-field").fill("oscar");
  const line = page.getByTestId("registration-availability");
  await expect(line).toContainText("couldn't be checked");
  await expect.poll(() => times(page, "name_availability")).toBe(1);
  for (const asked of [2, 3]) {
    await peers(page, 8);
    await expect.poll(() => times(page, "name_availability")).toBe(asked);
    await page.waitForTimeout(1_500);
    expect(await times(page, "name_availability")).toBe(asked);
    await expect(line).toContainText("couldn't be checked");
    await peers(page, 0);
    await page.waitForTimeout(300);
  }
  await voteIs(page, "oscar", "open");
  await peers(page, 8);
  await expect(line).not.toContainText("couldn't be checked");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  expect(await times(page, "name_availability")).toBe(4);
});
