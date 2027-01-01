import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl } from "./helpers";
import { dashWalletHolds, pickSettled } from "./sendFunds";

// An ordinary payment from the Dash wallet, to someone with no earlier one, whatever Shielded, Platform or the sync do:
// who can be paid in each state. Where a contact and a username are missing, that wallet has none to offer.

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const news = (page: Page, set: Record<string, unknown> = {}) => page.evaluate((set) => {
  const f = window.__dwFixture!;
  Object.assign(f.world.pending.shielded!, set);
  f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
}, set);
const unread = (page: Page) => page.evaluate(() => window.__dwFixture!.fail("shielded_status", "feature"));
const lockAndUnlock = async (page: Page) => {
  await page.getByRole("button", { name: "Lock wallet" }).click();
  await page.locator("input[type=password]").first().fill("demo");
  await page.keyboard.press("Enter");
  await page.getByTestId("shortcut-send").waitFor();
};

type Who = "contact" | "username" | "address";
const ALL: Who[] = ["contact", "username", "address"];
type State = { name: string; pays: Who[]; scenario?: string; extra?: string; before?: (page: Page) => Promise<unknown>; filled?: (page: Page) => Promise<unknown> };

const STATES: State[] = [
  { name: "nothing special", pays: ALL },
  { name: "the first Shielded status takes as long as a scan", extra: "&hold=shielded_status", pays: ALL },
  { name: "the Shielded status can't be read from the start", extra: "&fail=shielded_status:feature", pays: ALL },
  { name: "the Shielded status fails before the form opens", before: async (page) => (await unread(page), await news(page)), pays: ALL },
  { name: "the Shielded status fails with the form filled", filled: async (page) => (await unread(page), await news(page)), pays: ALL },
  { name: "the Shielded status takes long with the form filled", filled: async (page) => (await page.evaluate(() => void window.__dwFixture!.hold("shielded_status", undefined, true)), await news(page)), pays: ALL },
  { name: "the Shielded store is closed", before: (page) => news(page, { closed: "failed" }), pays: ALL },
  { name: "Shielded isn't active in the network", before: (page) => news(page, { active: false }), pays: ALL },
  { name: "the Shielded account isn't bound yet", before: (page) => news(page, { account: "binding", ready: false }), pays: ALL },
  { name: "Shielded is being scanned", before: (page) => news(page, { scanning: true, ready: false }), pays: ALL },
  { name: "the last Shielded pass failed", before: (page) => news(page, { lastPassFailed: true }), pays: ALL },
  { name: "the Shielded keys are locked", before: (page) => news(page, { account: null, ready: false }), pays: ALL },
  { name: "the wallet's own move into Shielded is pending", before: (page) => news(page, { pendingShields: [{ txid: "0a".repeat(32), duffs: 1_000_000, proved: false, consumptionUnknown: true }] }), pays: ALL },
  { name: "the wallet was locked and unlocked", before: lockAndUnlock, pays: ALL },
  { name: "spending from Shielded is off", scenario: "dashpay-registered-spends-off", pays: ALL },
  { name: "the Dash wallet still syncs", scenario: "dashpay-waiting-for-sync", pays: ["address"] },
  { name: "Platform didn't answer yet", scenario: "dashpay-not-started", pays: ["address"] },
  { name: "the wallet has no DashPay identity", scenario: "dashpay-no-identity", pays: ["address"] },
  { name: "a watch-only wallet", scenario: "dashpay-watch-only", pays: ["address"] },
  // The device pays from the Dash wallet alone, so there is nothing to choose.
  { name: "a Trezor wallet", scenario: "trezor", pays: ["address"] },
];

for (const state of STATES)
  for (const who of state.pays)
    test(`from the Dash wallet to ${who === "address" ? "an address" : `a ${who}`}: ${state.name}`, async ({ page }) => {
      await page.goto(fixtureUrl(state.scenario ?? "dashpay-registered", "light", state.extra));
      await page.getByTestId("shortcut-send").waitFor();
      if (!state.scenario) await dashWalletHolds(page, 500_000_000);
      await state.before?.(page);
      await page.getByTestId("shortcut-send").click();
      if (who === "contact") {
        await page.getByTestId("pay-contacts").click();
        await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
        await expect(page.getByTestId("pay-contact-form")).toBeVisible();
      } else await page.getByTestId("pay-address").fill(who === "address" ? PAYEE : `dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
      const amount = page.getByTestId("pay-amount");
      await amount.fill("0.01");
      const review = page.getByTestId("pay-continue");
      // Picked by hand, also where the form starts on it.
      if (who === "username") await expect(page.getByRole("button", { name: "Clear recipient" })).toBeVisible();
      if (state.scenario !== "trezor") await pickSettled(page, "core");
      await state.filled?.(page);
      // Longer than a look at earlier payments goes unsaid.
      await page.waitForTimeout(1_000);
      await expect(review).toBeEnabled({ timeout: 10_000 });
      await review.click();
      await expect(page.getByRole("dialog")).toContainText("0.01");
    });

// A later read of the status takes nothing back that was already known.
for (const [name, change] of Object.entries({
  "takes long": async (page: Page) => (await page.evaluate(() => void window.__dwFixture!.hold("shielded_status", undefined, true)), await news(page)),
  "fails": async (page: Page) => (await unread(page), await news(page)),
}))
  for (const who of ALL)
    test(`left to the wallet, to ${who === "address" ? "an address" : `a ${who}`}: the Shielded status is read again and ${name}`, async ({ page }) => {
      await page.goto(fixtureUrl("dashpay-registered", "light"));
      await page.getByTestId("shortcut-send").waitFor();
      await dashWalletHolds(page, 500_000_000);
      await page.getByTestId("shortcut-send").click();
      await page.getByTestId("pay-address").fill(who === "address" ? PAYEE : `dashpay://user?id=${IDENTITY[who === "contact" ? "bob" : "mallory"]}&username=${who === "contact" ? "bob" : "mallory"}`);
      await page.getByTestId("pay-amount").fill("0.01");
      const review = page.getByTestId("pay-continue");
      await expect(review).toBeEnabled({ timeout: 10_000 });
      await page.waitForTimeout(700);
      await change(page);
      for (let i = 0; i < 8; i++) {
        await page.waitForTimeout(250);
        await expect(review).toBeEnabled({ timeout: 100 });
      }
      await review.click();
      await expect(page.getByRole("dialog")).toContainText("0.01");
    });

for (const when of ["the form opens", "it is filled"] as const)
  test(`left to the wallet, a username is paid at their Shielded address while the balance there can't be read again (before ${when})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("shortcut-send").waitFor();
    await dashWalletHolds(page, 500_000_000);
    const fails = async () => (await unread(page), await news(page));
    if (when === "the form opens") await fails();
    await page.getByTestId("shortcut-send").click();
    await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toContainText("Shielded");
    if (when === "it is filled") await fails();
    // More than Shielded held when it was read.
    await page.getByTestId("pay-amount").fill("1.5");
    await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Dash wallet.");
    await expect(page.getByTestId("pay-recipient-note")).toContainText("Shielded");
    await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 10_000 });
  });
