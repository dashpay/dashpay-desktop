import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { authorize, fixtureUrl, trackPageErrors, sendFromDash } from "./helpers";

// A contact added from search shows by the username the search matched, not by another name its
// identity holds, everywhere it shows: the request, the contact, Send and History, after a
// relaunch too. A contested name the identity holds wins; a single-name identity is unchanged.
// The fixture's names follow the engine's (contact_names.rs `pick`, src/fixture/addContact.test.ts).

const SEARCHED = "xk-traveler-69";
const FIRST = "98765432123456789876";

async function openContacts(page: Page) {
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
}

/** Contacts ▸ Add contact ▸ search `prefix`, pick the hit named `name`, send the request. */
async function addFromSearch(page: Page, prefix: string, name: string) {
  await page.getByTestId("contacts-add").click();
  await page.getByRole("searchbox", { name: "Search username" }).fill(prefix);
  await page
    .getByTestId("add-contact-hit")
    .filter({ has: page.locator(".contact-row-name", { hasText: name }) })
    .click();
  await authorize(page, page.getByTestId("add-contact-send"));
  await expect(page.locator(".toast-host")).toContainText("Contact request sent");
  await page.getByTestId("add-contact-close").click();
}

const rowNames = (page: Page, section: string) => page.getByTestId(`contacts-group-${section}`).locator(".contact-row-name");
const row = (page: Page, id: string) => page.locator(`[data-testid="contact-row"][data-contact="${id}"]`);

test("an identity with three names, added by a search that matched one that is not the first, shows that one everywhere", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await openContacts(page);
  await addFromSearch(page, "xk", SEARCHED);

  // The outgoing request, and its detail with the identity's other names.
  await expect(rowNames(page, "pending")).toContainText([SEARCHED]);
  await expect(page.getByTestId("contacts-groups")).not.toContainText(FIRST);
  await row(page, IDENTITY.xander).click();
  await expect(page.locator("#contact-detail-name")).toHaveText(`@${SEARCHED}`);
  await expect(page.getByTestId("contact-detail-other-usernames")).toHaveText(`@${FIRST}, @zz-quiet-88`);

  // A relaunch keeps it.
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await openContacts(page);
  await expect(row(page, IDENTITY.xander).locator(".contact-row-name")).toHaveText(`@${SEARCHED}`);

  // They accept: the contact keeps the name.
  expect(await page.evaluate((id) => window.__dwFixture!.acceptRequest(id), IDENTITY.xander)).toBe(true);
  await expect(rowNames(page, "contacts")).toContainText([SEARCHED]);

  // Send: the recipient picker, the payee, the confirm sheet, the result and History.
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page
    .getByTestId("pay-picker-row")
    .filter({ has: page.locator(".contact-row-name", { hasText: SEARCHED }) })
    .click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText(`@${SEARCHED}`);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  const sheet = page.getByTestId("pay-confirm");
  await expect(sheet.getByTestId("pay-confirm-contact")).toContainText(SEARCHED);
  await expect(sheet).not.toContainText(FIRST);
  await page.getByTestId("pay-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await expect(page.getByTestId("pay-result-sent")).not.toContainText(FIRST);
  await page.getByTestId("pay-result-details-toggle").click();
  await page.getByTestId("pay-result-show").click();
  await expect(page.getByTestId("tx-detail-contact")).toContainText(SEARCHED);
  expect(await page.evaluate(() => window.__dwFixture!.world.wallets[0].rows[0].counterparty?.username)).toBe(SEARCHED);
  expect(errors).toEqual([]);
});

test("a contested name the identity holds wins over the searched one; a single-name identity is unchanged", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await openContacts(page);
  await addFromSearch(page, "xo", "xo-lane-42");
  await expect(row(page, IDENTITY.quinn).locator(".contact-row-name")).toHaveText("@quill");
  await row(page, IDENTITY.quinn).click();
  await expect(page.getByTestId("contact-detail-other-usernames")).toHaveText("@2222-xo-lane, @xo-lane-42");

  await addFromSearch(page, "mall", "Mallory");
  await expect(row(page, IDENTITY.mallory).locator(".contact-row-name")).toHaveText("Mallory");
  await expect(row(page, IDENTITY.mallory)).toContainText("@mallory");
  await row(page, IDENTITY.mallory).click();
  await expect(page.locator("#contact-detail-name")).toHaveText("Mallory");
  await expect(page.getByTestId("contact-detail-relation")).toBeVisible();
  await expect(page.getByTestId("contact-detail-other-usernames")).toHaveCount(0);
  expect(errors).toEqual([]);
});
