import { expect, test, type Page } from "./base";
import { hiddenMax } from "../earlierStates";
import { dashWalletHolds, made } from "../sendFunds";
import { IDENTITY } from "../../src/fixture/dashpay";
import { horizontalOverflow, openPhone } from "./phone";

// On a phone, Send warns of a payment from the Shielded balance that may still go through before a new one to the same
// person, whatever can be read of Shielded then.

const PAID = ["platform_send", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const warning = (page: Page) => page.getByTestId("earlier-warning-text");

const STATES = {
  "is read": async () => {},
  "takes long": async (page: Page) => void (await page.evaluate(() => void window.__dwFixture!.hold("shielded_status", undefined, true))),
  "fails": async (page: Page) => page.evaluate(() => window.__dwFixture!.fail("shielded_status", "feature")),
};

async function sent(page: Page, who: string) {
  await page.evaluate((who) => {
    const s = window.__dwFixture!.world.pending.shielded!;
    const id = "1".repeat(64);
    s.activity = [
      { id, kind: "sent", direction: "out", credits: "50000000000", feeCredits: "20000000", counterparty: null, memo: null, blockHeight: null, status: "pending", createdAt: 1, contact: { identity: who, username: "mallory", displayName: null, avatarUrl: null } },
      ...s.activity,
    ];
    s.unresolved = [{ activityId: id, transition: id, attempts: 1 }];
  }, who);
}

async function pays(page: Page) {
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "0", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
}

for (const [state, sets] of Object.entries(STATES))
  test(`the Dash wallet picked for a username, while the Shielded status ${state}`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await sets(page);
    await sent(page, IDENTITY.mallory);
    await pays(page);
    await expect(warning(page)).toHaveText("Your earlier payment of 0.50 tDASH from your Shielded balance to @mallory may still go through. If you pay again, they could get both.");
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("earlier-go").tap();
    await expect(warning(page)).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    expect(await made(page, PAID)).toEqual([]);
  });

test("nothing is asked for a payment to somebody else", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await sent(page, IDENTITY.bob);
  await pays(page);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(warning(page)).toHaveCount(0);
});

test("many payments to nobody known are each named, and the buttons stay on the page", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.unrecorded = Array.from({ length: 12 }, (_, i) => ({ activityId: String(i + 10).repeat(32), since: 1 }));
  });
  await pays(page);
  await expect(warning(page)).toHaveCount(12);
  expect(await horizontalOverflow(page)).toEqual([]);
  for (const id of ["earlier-back", "earlier-go"]) await expect(page.getByTestId(id)).toBeInViewport({ ratio: 1 });
  await warning(page).last().scrollIntoViewIfNeeded();
  await expect(warning(page).last()).toBeInViewport({ ratio: 1 });
  for (const id of ["earlier-back", "earlier-go"]) await expect(page.getByTestId(id)).toBeInViewport({ ratio: 1 });
  await page.getByTestId("earlier-go").tap();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
});

for (const from of ["dash", "shielded"] as const)
  test(`with balances hidden, Max and an open payment from ${from === "dash" ? "the Dash wallet" : "Shielded"} show no amount`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await page.getByTestId("hero").waitFor();
    await hiddenMax(page, from, {
      mask: "••••",
      form: async () => {
        await page.getByTestId("compact-discreet").tap();
        await page.getByTestId("shortcut-send").tap();
        await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
        await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
        await page.getByTestId("pay-from-fold").tap();
        await page.getByTestId("pay-from-core").tap();
        await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
      },
      max: () => page.getByTestId("pay-max").tap(),
      review: () => page.getByTestId("pay-continue").and(page.locator(":enabled")).tap(),
    });
  });
