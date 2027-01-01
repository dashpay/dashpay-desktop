import { expect, test, type Locator, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { armed, authorize, fixtureUrl, trackPageErrors, sendFromDash } from "./helpers";

// DP4-03 D12–D14: one avatar in every list (contacts and requests, the contact pane, history
// rows, the frequent strips, the pay-to-contact picker, the bell, the identity chip), each the
// identity's verified thumbnail or its initials; "Load contact pictures" off shows only the
// wallet's own, and the Settings switch takes effect at once. IOS-076's picture shown as the
// lists show it; DASHPAY F15.

async function open(page: Page, scenario = "dashpay-avatars") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

const go = (page: Page, route: "contacts" | "pay" | "profile" | "settings") =>
  page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
const pictured = (l: Locator) => l.locator(".contact-avatar[data-picture], .identity-chip-avatar[data-picture]");
const initialsOnly = (l: Locator) => l.locator(".contact-avatar:not([data-picture])");
const contactRow = (page: Page, name: string) => page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });

test("F15 contacts and the pane show each identity's picture; everyone else's row shows initials", async ({ page }) => {
  const errors = await open(page);
  await go(page, "contacts");
  await expect(pictured(contactRow(page, "Bob Builder"))).toHaveCount(1);
  // Grace's request and Mallory, found by the search, show initials: they are no contacts (DP4-02 D44).
  await expect(initialsOnly(contactRow(page, "Grace Hopper"))).toHaveText("GH");
  // Carol has no picture; Erin's does not decode, so her initials stay.
  await expect(initialsOnly(contactRow(page, "Carol"))).toHaveText("C");
  await expect(initialsOnly(contactRow(page, "Erin"))).toHaveText("E");
  await contactRow(page, "Bob Builder").click();
  await expect(pictured(page.getByTestId("contact-detail"))).not.toHaveCount(0);
  await page.getByRole("searchbox", { name: "Search", exact: true }).fill("mal");
  await expect(initialsOnly(page.getByTestId("network-row").first())).toHaveText("M");
  expect(errors).toEqual([]);
});

test("F15 history rows and the home frequent strip show pictures", async ({ page }) => {
  await open(page);
  await page.getByTestId("hero").waitFor();
  await expect(pictured(page.getByTestId("home-frequent-chip").first())).toHaveCount(1);
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await expect(pictured(page.getByTestId("tx-list")).first()).toBeVisible();
  // Marta is no contact.
  await expect(initialsOnly(page.locator(".tx-row").filter({ hasText: "Marta" }).first())).toHaveText("M");
});

for (const who of ["mallory", "bob"] as const)
  test(`D44 a payment from Shielded to the username of ${who === "bob" ? "a contact shows their picture" : "someone who is no contact shows initials"}`, async ({ page }) => {
    const errors = await open(page);
    if (who === "bob") {
      await go(page, "contacts");
      await contactRow(page, "Bob Builder").click();
      await page.getByTestId("send-tip").click();
    } else {
      await go(page, "pay");
      const field = page.getByRole("combobox", { name: "Send to" });
      await field.click();
      await field.fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    }
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await armed(page.getByTestId("shielded-go"));
    await authorize(page, page.getByTestId("shielded-go"));
    await page.getByTestId("shielded-done").click();
    if (who === "mallory") await page.getByTestId("pay-contact-offer").getByRole("button", { name: "Not now" }).click();
    const avatar = (within: Locator) => (who === "bob" ? pictured(within) : initialsOnly(within));
    for (const place of ["home", "activity"]) {
      await page.getByTestId(`sidebar-${place}`).click();
      const row = page.locator('button[data-txid^="shielded:sent:"]').first();
      await expect(row).toContainText(`@${who}`);
      // The row asked, and was answered.
      await expect.poll(async () => (await avatarReads(page)).others).toContain(IDENTITY[who]);
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      await expect(avatar(row)).toHaveCount(1);
    }
    expect(errors).toEqual([]);
  });

test("D44 a payment from the Dash wallet to the username of someone who is no contact shows initials", async ({ page }) => {
  const errors = await open(page);
  // Home has read its history: the payment has to bring it a new row.
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shielded_history"))).toBe(true);
  await expect(page.locator(".tx-row").first()).toBeVisible();
  // Mallory takes payments in Shielded only, and this wallet has nothing there.
  await page.evaluate((id) => {
    const f = window.__dwFixture!;
    const tips = f.world.dashpay.tips!;
    tips[id] = { ...tips[id], core: null, platform: null };
    f.world.pending.shielded!.balance = "0";
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, IDENTITY.mallory);
  await go(page, "pay");
  const field = page.getByRole("combobox", { name: "Send to" });
  await field.click();
  await field.fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await sendFromDash(page);
  await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
  await page.getByTestId("pay-route-go").click();
  await page.getByTestId("pay-contact-offer").getByRole("button", { name: "Not now" }).click();
  for (const place of ["home", "activity"]) {
    await page.getByTestId(`sidebar-${place}`).click();
    const row = page.locator(".tx-row").filter({ hasText: "@mallory" }).first();
    await expect(row).toBeVisible();
    await expect.poll(async () => (await avatarReads(page)).others).toContain(IDENTITY.mallory);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    await expect(initialsOnly(row)).toHaveText("M");
  }
  expect(errors).toEqual([]);
});

test("D44 a contact the user hides shows initials at once, and the picture once shown again", async ({ page }) => {
  await open(page);
  await go(page, "contacts");
  await contactRow(page, "Bob Builder").click();
  const pane = page.getByTestId("contact-detail");
  await expect(pictured(pane)).not.toHaveCount(0);
  const hide = (hidden: boolean) => authorize(page, () => page.getByTestId("contact-hide").setChecked(hidden));
  await hide(true);
  await expect(pictured(pane)).toHaveCount(0);
  await hide(false);
  await expect(pictured(pane)).not.toHaveCount(0);
});

test("F15 the pay-to-contact picker, its frequent strip and the payee show pictures", async ({ page }) => {
  await open(page);
  await go(page, "pay");
  await page.getByTestId("pay-contacts").click();
  const bob = page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Bob Builder" }) });
  await expect(pictured(bob)).toHaveCount(1);
  await expect(pictured(page.getByTestId("pay-frequent-chip").first())).toHaveCount(1);
  await bob.click();
  await expect(pictured(page.getByTestId("pay-payee"))).toHaveCount(1);
});

test("F15 the bell's events show contacts' pictures, its requests initials; the chip shows the own one", async ({ page }) => {
  await open(page);
  await expect(pictured(page.getByTestId("toolbar-wallet-picker"))).toHaveCount(1);
  await page.getByTestId("toolbar-bell").click();
  const popover = page.getByTestId("bell-popover");
  await expect(popover.getByTestId("bell-request").first()).toBeVisible();
  await expect(pictured(popover.getByTestId("bell-request"))).toHaveCount(0);
  await expect(pictured(popover.getByTestId("bell-event")).first()).toBeVisible();
});

/** Who `dashpay_avatar` was asked for, split into the wallet's own identities and the rest. */
async function avatarReads(page: Page) {
  return page.evaluate(() => {
    const dp = window.__dwFixture!.world.dashpay;
    const own = new Set(dp.identities.map((i) => i.identity));
    const ids = Object.keys(dp.avatarReads ?? {});
    return { own: ids.filter((id) => own.has(id)), others: ids.filter((id) => !own.has(id)) };
  });
}

test("D13 with Load contact pictures off only the wallet's own picture shows, and no other is read", async ({ page }) => {
  const errors = await open(page, "dashpay-pictures-off");
  await expect(pictured(page.getByTestId("toolbar-wallet-picker"))).toHaveCount(1);
  await page.getByTestId("hero").waitFor();
  await expect(page.getByTestId("home-frequent-chip").first()).toBeVisible();
  await page.getByTestId("sidebar-activity").click();
  await expect(page.getByTestId("tx-list")).toBeVisible();
  await go(page, "contacts");
  await expect(page.getByTestId("contact-row").first()).toBeVisible();
  await expect(pictured(page.getByTestId("contacts-me"))).toHaveCount(1);
  await expect(pictured(page.getByTestId("page-contacts"))).toHaveCount(1);
  await contactRow(page, "Bob Builder").click();
  await expect(page.getByTestId("contact-detail")).toBeVisible();
  await go(page, "pay");
  await page.getByTestId("pay-contacts").click();
  await expect(page.getByTestId("pay-picker-row").first()).toBeVisible();
  await expect(pictured(page.getByTestId("pay-recipient-popover"))).toHaveCount(0);
  await page.getByTestId("toolbar-bell").click();
  await expect(page.getByTestId("bell-request").first()).toBeVisible();
  await page.keyboard.press("Escape");
  await go(page, "profile");
  await expect(pictured(page.getByTestId("profile-header"))).toHaveCount(1);
  // Nothing was shown because nothing was asked for, not because the engine said no.
  const reads = await avatarReads(page);
  expect(reads.others).toEqual([]);
  expect(reads.own.length).toBeGreaterThan(0);
  expect(errors).toEqual([]);
});

test("D14 the Settings switch shows and hides the pictures at once", async ({ page }) => {
  await open(page, "dashpay-pictures-off");
  await go(page, "settings");
  const toggle = page.getByTestId("settings-contact-pictures");
  await expect(toggle).not.toBeChecked();
  await toggle.check();
  await expect(toggle).toBeChecked();
  await go(page, "contacts");
  await expect(pictured(contactRow(page, "Bob Builder"))).toHaveCount(1);
  // The positive control for D13's count: with the switch on, others are read.
  expect((await avatarReads(page)).others).not.toEqual([]);
  await go(page, "settings");
  await page.getByTestId("settings-contact-pictures").uncheck();
  await go(page, "contacts");
  await expect(initialsOnly(contactRow(page, "Bob Builder"))).toHaveText("BB");
  expect(await page.evaluate(() => window.__dwFixture!.world.loadContactPictures)).toBe(false);
});
