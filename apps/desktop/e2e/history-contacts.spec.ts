import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// DP3-07: history rows with the contact's avatar and name (DP3-02's attribution), the transaction
// detail naming the contact and opening its pane, and Home's frequent-contacts strip, on the
// fixture's `dashpay-history-contacts` scenario (D10): Marta (no relation to the main identity),
// "Coffee refund" from Bob (a label over the contact), Bob, Dave (`@dave`), a payment whose names
// have not landed, and the oldest plain payment, to Judy (hidden). Tests are named by parity ID:
// IOS-029 (contact icons on rows), IOS-074 (the contact's profile).

async function open(page: Page, scenario = "dashpay-history-contacts", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("hero").waitFor();
  return errors;
}

const row = (page: Page, title: string) => page.locator(".tx-row").filter({ has: page.locator(".tx-row-title", { hasText: new RegExp(`^${title}$`) }) });

async function activity(page: Page) {
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
}

async function detailOf(page: Page, title: string) {
  await row(page, title).first().click();
  await page.getByTestId("tx-detail-facts").waitFor();
  return page.getByTestId("tx-detail-contact");
}

test("IOS-029 a contact payment's row leads with the contact's avatar; other rows keep the type icon", async ({ page }) => {
  const errors = await open(page);
  const rows = page.getByTestId("page-home").locator(".tx-row");
  await expect(row(page, "Marta").locator(".contact-avatar")).toHaveText("M");
  // The label stays the title; the avatar and the line under it say who (D1).
  await expect(row(page, "Coffee refund").locator(".tx-row-handle")).toHaveText("@bob");
  await expect(row(page, "Coffee refund").locator(".contact-avatar")).toHaveText("BB");
  await expect(row(page, "Bob Builder").first().locator(".contact-avatar")).toHaveText("BB");
  await expect(row(page, "Alice").locator(".contact-avatar")).toHaveCount(0);
  await expect(row(page, "Alice").locator(".tx-row-icon")).toBeVisible();
  // The avatar is decoration: the row's name is its title, not the letters twice.
  await expect(row(page, "Marta")).toHaveAccessibleName(/^Marta @marta \d/);
  // A label takes the title, so the row says the contact aloud (D13).
  await expect(row(page, "Coffee refund")).toHaveAccessibleName(/^Coffee refund from Bob Builder @bob \d/);
  await expect(rows).toHaveCount(5);
  await activity(page);
  await expect(row(page, "@dave").locator(".contact-avatar")).toHaveText("D");
  await expect(row(page, "Coffee refund")).toHaveAccessibleName(/^Coffee refund from Bob Builder @bob \d/);
  // A counterparty whose names have not landed shows its short id and keeps the type icon (D1).
  await expect(row(page, "MaTEo9…aHr7").locator(".tx-row-icon")).toHaveCount(1);
  await expect(page.getByTestId("tx-list").locator(".contact-avatar")).toHaveCount(5);
  expect(errors).toEqual([]);
});

test("IOS-029 the table names the contact in Address / Label, else the address (D3, D12)", async ({ page }) => {
  await open(page);
  await activity(page);
  await page.getByTestId("tx-mode-table").click();
  const party = page.getByTestId("tx-table").locator(".tx-table-party");
  await expect(party.first()).toHaveText("Marta (@marta)");
  await expect(party.nth(1)).toHaveText("Coffee refund");
  await expect(party.filter({ hasText: /^@dave$/ })).toHaveCount(1);
  // An unattributed, unlabelled payment shows its address.
  await expect(party.filter({ hasText: /^y[1-9A-HJ-NP-Za-km-z]{33}$/ }).first()).toBeVisible();
  await expect(page.getByTestId("tx-table").locator(".contact-avatar")).toHaveCount(0);
});

test("IOS-074 the detail names the contact and View contact opens its pane", async ({ page }) => {
  const errors = await open(page);
  const fact = await detailOf(page, "Coffee refund");
  await expect(fact.locator(".detail-label")).toHaveText("Received from contact");
  await expect(fact.locator(".contact-avatar")).toHaveText("BB");
  await expect(fact.locator(".tx-detail-contact-name")).toHaveText("Bob Builder");
  await expect(fact.locator(".contact-row-username")).toHaveText("@bob");
  // The address stays under the contact (D3).
  await expect(page.getByTestId("tx-detail-facts")).toContainText("Received with");
  await fact.getByTestId("tx-detail-view-contact").click();
  await expect(page.getByTestId("tx-detail")).toHaveCount(0);
  await expect(page.getByTestId("page-contacts")).toBeVisible();
  await expect(page.getByTestId("contact-detail").getByRole("heading", { name: "Bob Builder" })).toBeVisible();
  const selected = page.getByTestId("contacts-list").locator('[aria-current="true"]');
  await expect(selected).toContainText("Bob Builder");
  // The row that opened the sheet went with Home: focus lands on the contact's row.
  await expect(selected).toBeFocused();
  expect(errors).toEqual([]);
});

test("IOS-074 a username-only contact shows one name line; a stranger has no View contact (D4, D6)", async ({ page }) => {
  await open(page);
  await activity(page);
  let fact = await detailOf(page, "@dave");
  await expect(fact.locator(".detail-label")).toHaveText("Sent to contact");
  await expect(fact.locator(".tx-detail-contact-name")).toHaveText("@dave");
  await expect(fact.locator(".contact-row-username")).toHaveCount(0);
  await expect(fact.getByTestId("tx-detail-view-contact")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("tx-detail")).toHaveCount(0);
  fact = await detailOf(page, "Marta");
  await expect(fact.locator(".tx-detail-contact-name")).toHaveText("Marta");
  // Dave's View contact above came from the same contacts read, so its answer is here already.
  await expect(fact.getByTestId("tx-detail-view-contact")).toHaveCount(0);
});

test("IOS-074 a hidden contact's View contact opens its pane; focus falls back to the heading (D4)", async ({ page }) => {
  const errors = await open(page);
  await activity(page);
  const fact = await detailOf(page, "Judy");
  await expect(fact.locator(".tx-detail-contact-name")).toHaveText("Judy");
  await fact.getByTestId("tx-detail-view-contact").click();
  await expect(page.getByTestId("tx-detail")).toHaveCount(0);
  // The pane titles the contact by the user's alias (F7).
  await expect(page.getByTestId("contact-detail").getByRole("heading", { name: "Judy (work)" })).toBeVisible();
  // Judy's row is in the collapsed Hidden section (F8), so the page's heading takes focus.
  await expect(page.getByTestId("contacts-list").locator('[aria-current="true"]')).toHaveCount(0);
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
  expect(errors).toEqual([]);
});

test("IOS-074 the keyboard opens the detail from a row and the pane from View contact (D5)", async ({ page }) => {
  const errors = await open(page);
  const refund = row(page, "Coffee refund");
  await refund.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("tx-detail-contact")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("tx-detail")).toHaveCount(0);
  await expect(refund).toBeFocused();
  await page.keyboard.press(" ");
  const view = page.getByTestId("tx-detail-view-contact");
  await view.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("page-contacts")).toBeVisible();
  await expect(page.getByTestId("contacts-list").locator('[aria-current="true"]')).toBeFocused();
  // Back to Home: Space works on View contact too.
  await page.getByTestId("sidebar-home").click();
  await expect(page.getByTestId("page-contacts")).toHaveCount(0);
  await row(page, "Bob Builder").first().focus();
  await page.keyboard.press(" ");
  await view.focus();
  await page.keyboard.press(" ");
  await expect(page.getByTestId("page-contacts")).toBeVisible();
  await expect(page.getByTestId("contact-detail").getByRole("heading", { name: "Bob Builder" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("IOS-029 a row whose counterparty has no name yet shows its short id, in the detail too", async ({ page }) => {
  await open(page);
  await activity(page);
  const nameless = await page.evaluate(() => window.__dwFixture!.world.wallets[0].rows.find((r) => r.counterparty && !r.counterparty.username)!.txid);
  await page.locator(`.tx-row[data-txid="${nameless}"]`).click();
  await page.getByTestId("tx-detail-facts").waitFor();
  await expect(page.getByTestId("tx-detail-contact").locator(".tx-detail-contact-name")).toHaveText("MaTEo9…aHr7");
  await expect(page.getByTestId("tx-detail-contact").locator(".contact-row-username")).toHaveCount(0);
  await expect(page.locator(".tx-detail-title")).toHaveText("Received");
});

test("DP3-07 Home's frequent strip opens Pay ▸ To a contact on the pick (D7)", async ({ page }) => {
  const errors = await open(page);
  const strip = page.getByTestId("home-frequent");
  await expect(strip.getByRole("heading", { name: "Frequent contacts" })).toBeVisible();
  await expect(strip.getByTestId("home-frequent-chip").locator(".pay-frequent-names")).toHaveText(["Bob Builder@bob", "@dave"]);
  await strip.getByTestId("home-frequent-chip").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await page.getByTestId("pay-payee-change").click();
  await page.getByTestId("pay-contacts").click();
  await expect(page.getByTestId("pay-frequent-chip").locator(".pay-frequent-name")).toHaveText(["Bob Builder", "@dave"]);
  expect(errors).toEqual([]);
});

test("DP3-07 discreet mode hides the strip with the history (D8); no identity, no strip", async ({ page }) => {
  await open(page);
  await expect(page.getByTestId("home-frequent")).toBeVisible();
  await page.getByTestId("hero-amount").click();
  await expect(page.getByTestId("overview-group-0")).toBeVisible();
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
  await open(page, "funded");
  await page.getByTestId("overview-group-0").waitFor();
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
});

test("DP3-07 discreet Home keeps rows while redacting money and identity data (D8)", async ({ page }) => {
  await open(page);
  const homeRows = page.getByTestId("page-home").locator(".tx-row");
  const count = await homeRows.count();
  await page.getByTestId("hero-amount").click();
  await expect(homeRows).toHaveCount(count);
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
  const homeText = await page.getByTestId("page-home").innerText();
  for (const sensitive of ["Bob Builder", "@bob", "Coffee refund", "Marta", "@marta"]) expect(homeText).not.toContain(sensitive);
  await expect(homeRows.locator(".tx-row-amount")).toHaveText(["#.##", "#.##", "#.##", "#.##", "#.##"]);
  await homeRows.first().click();
  await expect(page.getByTestId("tx-detail-title")).toHaveText(/Received|Sent/);
  await expect(page.getByTestId("tx-detail-contact")).toHaveCount(0);
  await expect(page.getByTestId("tx-detail-who")).toHaveCount(0);
  await expect(page.getByTestId("tx-detail-note")).toHaveCount(0);
  await expect(page.getByTestId("tx-detail-platform-credit")).toHaveCount(0);
});

test("DP3-07 locking takes Home's strip down with the page, and the unlock brings it back (D8)", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByTestId("home-frequent")).toBeVisible();
  await page.getByTestId("toolbar-lock").click();
  await page.getByTestId("lock-screen").waitFor();
  // The lock screen stands in place of the shell: no chip is left to focus or to read.
  await expect(page.getByTestId("home-frequent")).toHaveCount(0);
  await expect(page.locator(".app-chrome")).toHaveCount(0);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("home-frequent-chip").first()).toBeVisible();
  expect(errors).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`Home with the strip and contact rows ${theme}: 0 serious axe issues`, async ({ page }, info) => {
    const errors = await open(page, "dashpay-history-contacts", theme);
    await page.getByTestId("home-frequent-chip").first().waitFor();
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `${theme}-home-contacts.png`), fullPage: true });
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`detail with a contact ${theme}: 0 serious axe issues`, async ({ page }, info) => {
    const errors = await open(page, "dashpay-history-contacts", theme);
    const fact = await detailOf(page, "Coffee refund");
    await fact.getByTestId("tx-detail-view-contact").waitFor();
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `${theme}-tx-detail-contact.png`) });
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`Activity with contact rows ${theme}: 0 serious axe issues`, async ({ page }) => {
    await open(page, "dashpay-history-contacts", theme);
    await activity(page);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
  });
}
