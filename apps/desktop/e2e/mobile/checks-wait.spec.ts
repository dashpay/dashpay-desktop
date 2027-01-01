import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { notReady, ready, refuses, times } from "../checksWait";
import { sendFromDash } from "../helpers";
import { BOB, expectStill, moveName, watchPlaces } from "../payeeName";
import { syncRuns, WAITS } from "../searchWaits";
import { openPhone, settle, tab } from "./phone";

// The same on a phone (e2e/checks-wait.spec.ts): what was asked before the app was ready is asked again once it is.

const open = (page: Page, project: string, extra = "") => openPhone(page, "dashpay-registered", "light", extra, project.startsWith("android") ? "android" : "ios");

for (const answer of ["theirs", "another's"] as const)
  test(`the app gets ready under the open review: the username shows only if it is theirs, and nothing moves: ${answer}`, async ({ page }, info) => {
    await open(page, info.project.name, "&unlock=pin-nobio");
    if (answer === "another's") await moveName(page, "bob");
    await refuses(page, "resolve_user", "platform.context_unavailable");
    await tab(page, "contacts");
    await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
    await page.getByTestId("contact-pay").tap();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap();
    for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
    await page.getByTestId("pay-continue").tap();
    const who = page.getByTestId("pay-confirm-contact").locator(".pay-payee-names");
    await who.waitFor();
    await settle(page);
    await syncRuns(page, false);
    await expect(who).toHaveText(`Bob Builder${BOB}`);
    const places = await watchPlaces(page, "pay-confirm");
    await page.waitForTimeout(200);
    await ready(page, "resolve_user");
    await expect(who).toHaveText(answer === "theirs" ? "Bob Builder@bob" : `Bob Builder${BOB}`);
    await page.waitForTimeout(300);
    await expectStill(places);
  });

test("a username's code entered before the app is ready waits, and goes on by itself", async ({ page }, info) => {
  await open(page, info.project.name);
  await notReady(page, "dashpay_verify_scanned");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-scan")).toHaveText(WAITS);
  await ready(page, "dashpay_verify_scanned");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory");
  expect(await times(page, "dashpay_verify_scanned")).toBe(2);
});
