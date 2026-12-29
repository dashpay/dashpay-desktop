import { expect, test, type Page } from "@playwright/test";
import { common } from "../src/i18n/catalog/common";
import { fixtureUrl, trackPageErrors } from "./helpers";

// Reads a screen waits on that the engine ends at its interactive deadline (`platform.timeout`,
// bounded_read.rs `interactive`): each says so in the one line where the screen already shows its
// errors, and the line takes no more room than the failure it replaces.

const PAYEE = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";

/** Every later `command` ends as the engine ends a read past its deadline. */
const timesOut = (page: Page, command: string) =>
  page.evaluate((command) => {
    const ipc = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    ipc.invoke = (c, a, o) => (c === command ? Promise.reject({ code: "platform.timeout", message: "e2e: no answer within the deadline", data: null }) : invoke(c, a, o));
  }, command);

/** The line `testId` and its box once `open` searched on `scenario`. */
async function searchLine(page: Page, scenario: string, open: (page: Page) => Promise<void>, testId: string) {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await open(page);
  const line = page.getByTestId(testId);
  await expect(line).toBeVisible();
  return { line, box: await line.boundingBox() };
}

const addContactSearch = async (page: Page) => {
  await page.getByTestId("sidebar-contacts").click();
  await page.getByTestId("contacts-add").click();
  await page.getByRole("searchbox", { name: "Search username" }).fill("mal");
};

const contactsSearch = async (page: Page) => {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await page.getByRole("searchbox", { name: "Search", exact: true }).fill("ma");
};

for (const [screen, open, testId] of [
  ["Add contact", addContactSearch, "add-contact-search-error"],
  ["Contacts", contactsSearch, "contacts-network-error"],
] as const)
  test(`${screen}: a search past the deadline says so with Try again, in the failed search's line and box`, async ({ page }) => {
    const errors = trackPageErrors(page);
    const failed = await searchLine(page, "dashpay-search-offline", open, testId);
    await expect(failed.line).toContainText("Could not search the Dash network.");
    const slow = await searchLine(page, "dashpay-registered", async (p) => {
      await timesOut(p, "search_users");
      await open(p);
    }, testId);
    await expect(slow.line).toContainText(common.tookTooLong);
    await expect(slow.line.getByRole("button", { name: "Try again" })).toBeVisible();
    expect(slow.box).toEqual(failed.box);
    expect(errors).toEqual([]);
  });

test("Tip addresses: a read past the deadline says so in the sheet's alert", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await timesOut(page, "dashpay_tip_addresses");
  await page.getByTestId("profile-tips").click();
  await expect(page.getByTestId("tip-sheet").getByRole("alert")).toHaveText(common.tookTooLong);
  expect(errors).toEqual([]);
});

test("Pay to a Platform address: a quote past the deadline says so in the form's problem line", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.locator("[data-testid=platform-send-intro], [data-testid=platform-send-empty]").first().waitFor();
  await timesOut(page, "platform_send_quote");
  await page.getByTestId("pay-amount").fill("0.01");
  await expect(page.getByTestId("pay-problem")).toHaveText(common.tookTooLong);
  expect(errors).toEqual([]);
});

test("Pay a contact from the Platform balance: a quote past the deadline says so in the form's problem line", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await page.getByTestId("pay-from").waitFor();
  await timesOut(page, "contact_pay_quote");
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await expect(page.getByTestId("pay-problem")).toHaveText(common.tookTooLong);
  expect(errors).toEqual([]);
});
