import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, fontsReady, trackPageErrors } from "./helpers";
import { keysGone } from "./mobile/phone";

// DP2-09: the selected contact's pane on the fixture backend, whose DashPay writes check their
// grant as the engine does (src/fixture/pane.test.ts). Tests are named by parity ID: IOS-074 (a
// contact's actions and private details), AND-093 (its payment activity), IOS-072 (Enable
// DashPay). The axe runs are contacts.spec.ts's `pane-*` and `enable-banner` states.

async function openContacts(page: Page, scenario = "dashpay-registered") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
  return errors;
}

const group = (page: Page, section: string) => page.getByTestId(`contacts-group-${section}`);
const names = (page: Page, section: string) => group(page, section).locator(".contact-row-name");
const row = (page: Page, name: string) => page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });
const rowItem = (page: Page, name: string) => page.locator("li").filter({ has: row(page, name) });

test("IOS-074 accepts a request from the pane under a passphrase grant; the contact moves to My contacts", async ({ page }) => {
  const errors = await openContacts(page);
  await row(page, "heidi").click();
  await expect(page.getByTestId("contacts-announcer")).toHaveText("@heidi, Request received");
  await expect(page.getByTestId("contact-pay")).toHaveCount(0);
  await page.getByTestId("contact-accept").click();
  await expect(page.getByTestId("contact-accept")).toHaveAttribute("data-phase", "accepting");
  await expect(page.getByTestId("contact-accept")).toHaveAccessibleName("Accepting…");
  await expect(page.getByTestId("grant-sheet")).toContainText("authorize this Dash Platform operation");
  await authorize(page, "pending");
  await expect(page.locator(".toast-host")).toHaveText("You and @heidi are now contacts.");
  await expect(names(page, "requests")).toHaveText(["Grace Hopper"]);
  await expect(names(page, "contacts")).toContainText(["@heidi"]);
  // Now a contact: Pay is offered while the channel finishes its setup (DP3-06 D15), and the
  // private details show.
  await expect(page.getByTestId("contact-detail-relation")).toHaveText("Contact");
  await expect(page.getByTestId("contact-pay")).toBeEnabled();
  await expect(page.getByTestId("contact-private")).toBeVisible();
  expect(errors).toEqual([]);
});

test("D28 after a keyboard accept in the pane, focus goes to what the pane offers now", async ({ page }) => {
  await openContacts(page);
  await row(page, "heidi").click();
  await page.getByTestId("contact-accept").focus();
  await authorize(page, () => page.keyboard.press("Enter"));
  await expect(page.getByTestId("contact-detail-relation")).toHaveText("Contact");
  await expect(page.getByTestId("contact-pane-actions")).toBeFocused();
  await expect(page.locator(".toast-host")).toHaveText("You and @heidi are now contacts.");
  // Ignore and Unignore move it the same way.
  await row(page, "Grace Hopper").click();
  await page.getByTestId("contact-ignore").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("contact-unignore")).toBeVisible();
  await expect(page.getByTestId("contact-pane-actions")).toBeFocused();
});

test("D28 a request row's keyboard Accept hands focus to the next request, the last to the heading", async ({ page }) => {
  await openContacts(page);
  await rowItem(page, "heidi").getByTestId("contact-row-accept").focus();
  await authorize(page, () => page.keyboard.press("Enter"));
  await expect(names(page, "requests")).toHaveText(["Grace Hopper"]);
  await expect(row(page, "Grace Hopper")).toBeFocused();
  await rowItem(page, "Grace Hopper").getByTestId("contact-row-ignore").focus();
  await page.keyboard.press("Enter");
  await expect(group(page, "requests")).toHaveCount(0);
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
});

test("D3 a cancelled passphrase sends nothing; the request stays", async ({ page }) => {
  await openContacts(page);
  await row(page, "heidi").click();
  await page.getByTestId("contact-accept").click();
  await page.getByTestId("grant-sheet").waitFor();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByTestId("contact-accept")).toHaveText("Accept");
  await expect(page.locator(".toast-host")).toBeEmpty();
  await expect(names(page, "requests")).toHaveText(["@heidi", "Grace Hopper"]);
});

test("D15 a request row's Ignore works without selecting it, and a toast says so; Unignore brings it back", async ({ page }) => {
  await openContacts(page);
  await expect(rowItem(page, "Grace Hopper").getByTestId("contact-row-accept")).toHaveAccessibleName("Accept Grace Hopper");
  await rowItem(page, "Grace Hopper").getByTestId("contact-row-ignore").click();
  await expect(page.locator(".toast")).toHaveText("Request ignored. You can find it under Hidden.");
  await expect(names(page, "requests")).toHaveText(["@heidi"]);
  await expect(page.getByTestId("contact-pane-empty")).toBeVisible();

  await group(page, "hidden").getByRole("button").click();
  await row(page, "Grace Hopper").click();
  await expect(page.getByTestId("contact-pane-note")).toHaveText("Ignored");
  await page.getByTestId("contact-unignore").click();
  await expect(page.locator(".toast-host")).toHaveText("The request is back in Contact requests.");
  await expect(names(page, "requests")).toHaveText(["@heidi", "Grace Hopper"]);
  await expect(page.getByTestId("contact-accept")).toBeEnabled();
});

test("IOS-074 saves an alias and a note under a grant; Hide saves at once and moves the contact to Hidden", async ({ page }) => {
  const errors = await openContacts(page);
  await row(page, "Bob Builder").click();
  const save = page.getByTestId("contact-details-save");
  await expect(save).toBeDisabled();
  await page.getByTestId("contact-alias").fill("Bobby");
  await page.getByTestId("contact-note").fill("Met at the meetup");
  await expect(save).toBeEnabled();
  await authorize(page, save);
  await expect(page.locator(".toast-host")).toHaveText("Saved");
  await expect(names(page, "contacts")).toContainText(["Bobby"]);
  await expect(page.getByTestId("contact-alias")).toHaveValue("Bobby");
  await expect(save).toBeDisabled();

  await authorize(page, () => page.getByTestId("contact-hide").check());
  await expect(names(page, "contacts")).not.toContainText(["Bobby"]);
  await group(page, "hidden").getByRole("button").click();
  await expect(names(page, "hidden")).toContainText(["Bobby"]);
  await expect(page.getByTestId("contact-hide")).toBeChecked();
  expect(errors).toEqual([]);
});

test("D7 Hide keeps an alias being typed, and a short balance keeps the saved value", async ({ page }) => {
  await openContacts(page);
  await row(page, "Bob Builder").click();
  await page.getByTestId("contact-alias").fill("Bobby");
  await authorize(page, () => page.getByTestId("contact-hide").check());
  await expect(page.locator(".toast-host")).toHaveText("Saved");
  await expect(page.getByTestId("contact-hide")).toBeChecked();
  // Hide saved the alias as it was; the one typed stays, unsaved.
  await expect(page.getByTestId("contact-alias")).toHaveValue("Bobby");
  await expect(page.getByTestId("contact-details-save")).toBeEnabled();

  await openContacts(page, "dashpay-low-credits");
  await row(page, "Bob Builder").click();
  await authorize(page, () => page.getByTestId("contact-hide").check());
  await expect(page.getByTestId("topup-quote")).toBeVisible();
  await page.getByTestId("topup-back").click();
  await expect(page.getByTestId("contact-hide")).not.toBeChecked();
});

test("AND-093 lists a contact's payments 50 at a time, filters them and opens one", async ({ page }) => {
  await openContacts(page);
  await row(page, "Bob Builder").click();
  const rows = page.getByTestId("contact-activity-row");
  await expect(rows).toHaveCount(50);
  await page.getByTestId("contact-activity-more").click();
  await expect(page.getByTestId("contact-activity-more")).toHaveCount(0);
  const all = await rows.count();
  expect(all).toBeGreaterThan(50);

  const filter = page.getByTestId("contact-activity-filter");
  await filter.getByRole("button", { name: "Sent" }).click();
  await expect(filter.getByRole("button", { name: "Sent" })).toHaveAttribute("aria-pressed", "true");
  await expect(rows.first().locator(".tx-row-title")).toHaveText("Sent");
  await expect(rows.locator(".tx-row-title", { hasText: "Received" })).toHaveCount(0);

  // The wallet's own payment from Bob (the fixture's other rows are made up, not in its history).
  await filter.getByRole("button", { name: "Received" }).click();
  await expect(rows.first().locator(".tx-row-title")).toHaveText("Received");
  const txids = await rows.evaluateAll((els) => els.map((e) => e.getAttribute("data-txid") ?? ""));
  const real = txids.find((t) => !/^(..)\1{31}$/.test(t))!;
  expect(real).toBeTruthy();
  await page.locator(`[data-testid="contact-activity-row"][data-txid="${real}"]`).click();
  await expect(page.getByTestId("tx-detail")).toBeVisible();
  await page.getByTestId("tx-detail-technical").click();
  await expect(page.getByTestId("tx-detail-txid")).toContainText(real.slice(0, 8));
});

test("AND-093 a contact without payments says so", async ({ page }) => {
  await openContacts(page);
  await row(page, "Carol").click();
  await expect(page.getByTestId("contact-activity-empty")).toHaveText("No payments with this contact yet.");
});

test("a request's Accept and Accept and pay wait for the wallet's keys, and say so", async ({ page }) => {
  const errors = await openContacts(page);
  await row(page, "heidi").click();
  const buttons = [page.getByTestId("contact-accept"), page.getByTestId("contact-accept-pay")];
  for (const button of buttons) await expect(button).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("contact-pane-note")).toHaveText("Add this wallet's keys first.");
  for (const button of buttons) {
    await expect(button).toBeDisabled();
    await expect(button).toHaveAccessibleDescription("Add this wallet's keys first.");
  }
  await expect(page.getByTestId("contact-ignore")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("IOS-072 D10 without DashPay keys the banner offers Enable with its fee, and Accept waits for it", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  const errors = await openContacts(page, "dashpay-no-keys");
  const banner = page.getByTestId("contacts-enable-banner");
  await expect(banner).toContainText("Enable DashPay");
  await expect(page.getByTestId("contacts-enable-fee")).toHaveText("0.00061331 tDASH");
  await expect(rowItem(page, "heidi").getByTestId("contact-row-accept")).toBeDisabled();
  await row(page, "heidi").click();
  const accept = page.getByTestId("contact-accept");
  await expect(page.getByTestId("contact-pane-note")).toHaveText("Enable DashPay first.");
  const acceptPay = page.getByTestId("contact-accept-pay");
  for (const button of [accept, acceptPay]) {
    await expect(button).toBeDisabled();
    await expect(button).toHaveAccessibleDescription("Enable DashPay first.");
  }
  await fontsReady(page);
  const contacts = page.getByTestId("page-contacts");
  await contacts.evaluate((el) => { el.scrollTop = 72; });
  await expect.poll(() => contacts.evaluate((el) => el.scrollTop)).toBe(72);
  const search = page.getByTestId("contacts-search").getByRole("searchbox");
  const controls = [search, page.getByTestId("contacts-sort"), row(page, "heidi"), accept];
  const boxes = () => Promise.all(controls.map((control) => control.boundingBox()));
  const before = await boxes();
  for (const box of before) expect(box).not.toBeNull();

  await authorize(page, page.getByTestId("contacts-enable"));
  await expect(page.locator(".toast")).toHaveText("DashPay is enabled.");
  await expect(banner).toHaveCount(0);
  await expect(accept).toBeEnabled();
  await expect(search).toBeFocused();
  expect(await boxes()).toEqual(before);
  expect(errors).toEqual([]);
});

test("D4 a refused accept stays in an alert until dismissed; a toast shows under it, not over it", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async () => undefined } });
  });
  await openContacts(page);
  await page.evaluate(() => window.__dwFixture!.fail("dashpay_accept_request", "artifact"));
  await row(page, "heidi").click();
  await authorize(page, page.getByTestId("contact-accept"));
  const alert = page.getByTestId("toast-alert");
  const why = "This may already have gone through. Check before trying again.";
  await expect(page.getByTestId("toast-alert-text")).toHaveText(why);
  await expect(alert).toHaveAttribute("role", "alert");
  await expect(names(page, "requests")).toHaveText(["@heidi", "Grace Hopper"]);

  await page.getByRole("button", { name: "Copy DashPay ID" }).click();
  await expect(page.locator(".toast")).toHaveText("Copied");
  await expect(page.getByTestId("toast-alert-text")).toHaveText(why);
  // A toast coming and going under the alert does not move it.
  const box = await alert.boundingBox();
  await expect(page.locator(".toast")).toHaveCount(0, { timeout: 5_000 });
  await expect(page.getByTestId("toast-alert-text")).toHaveText(why);
  expect(await alert.boundingBox()).toEqual(box);

  // Escape on Dismiss takes it down, and focus goes back where it was.
  const accept = page.getByTestId("contact-accept");
  await accept.focus();
  await page.getByTestId("toast-alert-dismiss").focus();
  await page.keyboard.press("Escape");
  await expect(alert).toHaveCount(0);
  await expect(page.getByTestId("toast-alert-dismiss")).toHaveCount(0);
});
