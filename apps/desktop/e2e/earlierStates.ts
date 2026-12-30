import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { MALLORY } from "./earlierPicks";
import { fixtureUrl } from "./helpers";
import { privatePage } from "./hiddenForms";
import { dashWalletHolds, pickSettled } from "./sendFunds";

/** What this wallet's Shielded balance says while a username is paid, as the page's address and then `set` make it. */
export const SHIELDED = {
  "is read": "",
  "is being prepared": "",
  "is read for the first time": "&hold=shielded_status",
  "couldn't be read": "&fail=shielded_status:feature",
  "can't be opened": "&fail=shielded_status:feature",
} as const;
export type Shielded = keyof typeof SHIELDED;
export const ORDERS = ["before", "after"] as const;

/** Send to @mallory for 0.5, from the Dash wallet picked `order` the username was entered, once `earlier` ran. */
export async function payMallory(page: Page, shielded: Shielded, order: (typeof ORDERS)[number], earlier?: () => Promise<unknown>) {
  await page.goto(fixtureUrl("dashpay-registered", "light", SHIELDED[shielded]));
  await page.getByTestId("shortcut-send").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await earlier?.();
  await page.evaluate((shielded) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    if (shielded === "is being prepared") Object.assign(s, { account: "binding", ready: false });
    if (shielded === "can't be opened") {
      f.fail("shielded_status", null);
      Object.assign(s, { closed: "failed" });
    }
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, shielded);
  await page.getByTestId("shortcut-send").click();
  if (order === "before") await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-address").fill(MALLORY);
  await expect(page.getByRole("button", { name: "Clear recipient" })).toBeVisible();
  if (order === "after") await pickSettled(page, "core");
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
}

/** An open payment of the Dash wallet to @mallory. */
export const paidFromDash = (page: Page) => page.evaluate((identity) => {
  const f = window.__dwFixture!;
  f.world.pending.shielded!.pendingShields = [{ txid: "e1".repeat(32), duffs: 50_010_000, proved: true, consumptionUnknown: true, used: true, recipient: f.world.dashpay.tips![identity]!.shielded!, recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } }];
}, IDENTITY.mallory);

/** An open payment of the Shielded balance: to @mallory, to nobody that the records name (`unnamed`), or of lost
 * record (`lost`). */
export const paidFromShielded = (page: Page, as: "named" | "unnamed" | "lost" = "named") => page.evaluate(({ identity, as }) => {
  const s = window.__dwFixture!.world.pending.shielded!;
  const id = "1".repeat(64);
  if (as === "lost") s.unrecorded = [{ activityId: id, since: 1 }];
  else {
    s.activity = [{ id, kind: "sent", direction: "out", credits: "50000000000", feeCredits: "20000000", counterparty: null, memo: null, blockHeight: null, status: "pending", createdAt: 1, ...(as === "named" && { contact: { identity, username: "mallory", displayName: null, avatarUrl: null } }) }, ...s.activity];
    s.unresolved = [{ activityId: id, transition: id, attempts: 1 }];
  }
}, { identity: IDENTITY.mallory, as });
export const FROM_SHIELDED = {
  named: "Your earlier payment of 0.50 tDASH from your Shielded balance to @mallory may still go through. If you pay again, they could get both.",
  unnamed: "An earlier payment of 0.50 tDASH from your Shielded balance may still go through, and the app can't tell who it was to. If it was to @mallory, they could get both.",
  lost: "An earlier payment from your Shielded balance may still go through, and the app can't tell who it was to. If it was to @mallory, they could get both.",
} as const;

/** While the balances are hidden: Max fills the amount, and an open payment of 0.7654 to @mallory stands. No figure of
 * either is anywhere, before Review and in what it warns of or asks. */
export async function hiddenMax(page: Page, from: "dash" | "shielded", go: { form: () => Promise<unknown>; max: () => Promise<unknown>; review: () => Promise<unknown>; mask: string }) {
  await dashWalletHolds(page, 234_567_891);
  await (from === "dash" ? paidFromDash(page) : paidFromShielded(page));
  await page.evaluate((from) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    if (from === "dash") s.pendingShields = s.pendingShields.map((p) => ({ ...p, duffs: 76_550_000 }));
    else s.activity = s.activity.map((a, i) => (i === 0 ? { ...a, credits: "76540000000" } : a));
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, from);
  await go.form();
  await go.max();
  await expect(page.getByTestId("pay-amount")).toHaveValue(go.mask);
  // Also as the app shortens them.
  const FIGURES = ["0.76", "0.77", "2.34", "2.35"];
  if (from === "dash") {
    await expect(page.getByTestId("earlier-text")).toHaveText("Did @mallory get your earlier payment? The app can't tell, so ask them first. If they did, paying again pays them twice.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await privatePage(page, FIGURES);
    return;
  }
  await privatePage(page, FIGURES);
  await go.review();
  await expect(page.getByTestId("earlier-warning-text")).toHaveText("An earlier payment from your Shielded balance to @mallory may still go through. If you pay again, they could get both.");
  await privatePage(page, FIGURES);
}
