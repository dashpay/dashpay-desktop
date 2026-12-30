import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { MALLORY } from "./earlierPicks";
import { fixtureUrl } from "./helpers";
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
