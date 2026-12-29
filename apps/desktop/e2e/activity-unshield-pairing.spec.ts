import { expect, test } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl, trackPageErrors } from "./helpers";

// Activity pairs Shielded withdrawals with their Core payouts before its date filter: a confirmed move
// from before "Today" still claims its own payout, so a held move inside the range keeps its row.

const ADDR = "yPairingFixtureAddr00000000000000";
const HELD = "beef".padEnd(64, "0");
const PAYOUT = "cd".repeat(32);

test("a held unshield keeps its row under Today when an earlier confirmed move's payout lands today", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(
    ({ addr, held, payout }) => {
      const f = window.__dwFixture!;
      const midnight = new Date(Date.now());
      midnight.setHours(0, 0, 0, 0);
      const today = Math.floor(midnight.getTime() / 1000);
      const s = f.world.pending.shielded!;
      const move = { kind: "withdrawal", direction: "out", credits: "10000000000", feeCredits: "190000", counterparty: addr, memo: null, blockHeight: null };
      s.activity.unshift(
        { ...move, id: held, status: "failed", refusal: "held", createdAt: today + 60 } as never,
        { ...move, id: "c0de".padEnd(64, "0"), status: "confirmed", createdAt: today - 120 } as never,
      );
      const w = f.world.wallets[0];
      w.rows.unshift({ txid: payout, recordIndex: 0, txType: "platformTransfer", category: "platform", status: { kind: "unconfirmed", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null }, timestamp: today + 180, blockHeight: null, amount: 9_999_810, fee: null, address: addr, label: "Unshield", countsTowardBalance: true, involvesWatchOnly: false } as never);
      const walletId = w.summary.walletId;
      f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId, txids: [] } as never);
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "shielded" } } as never);
    },
    { addr: ADDR, held: HELD, payout: PAYOUT },
  );
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await page.getByTestId("tx-date").click();
  await page.getByTestId("tx-date-today").click();
  await expect(page.locator(`[data-txid="${PAYOUT}"]`)).toBeVisible();
  await expect(page.locator(`[data-txid="shielded:withdrawal:${HELD}:mayland"]`)).toBeVisible();
  expect(errors).toEqual([]);
});
