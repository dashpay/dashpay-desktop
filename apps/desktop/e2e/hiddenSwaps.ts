import { expect, type Page } from "@playwright/test";
import type { DexOrder, DexOrderStatus } from "../src/api/generated/types";

// Swaps in every state, for the checks that hidden balances hide their amounts too. Every amount is one
// of these, and no other figure of the fixture is, so a page that holds one anywhere has shown it.
export const FROM = "3.1415926";
export const TO = ["0.0271828", "0.0271829"] as const;
/** The least a Maya sale may pay out, as its memo says it, in the coin's smallest unit. */
const LEAST = "2690001";
const MEMO = `=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:${LEAST}/1/0`;

const STATES: readonly { direction: DexOrder["direction"]; status: DexOrderStatus }[] = [
  ...(["awaitingDeposit", "pending", "swapping", "completed", "incomplete", "refunded", "expired", "failed"] as const).map((status) => ({ direction: "sell" as const, status })),
  ...(["awaitingDeposit", "swapping", "completed", "expired"] as const).map((status) => ({ direction: "buy" as const, status })),
];
export const SWAPS = STATES.map((s) => ({ ...s, id: `${s.direction}-${s.status}`, memo: s.direction === "sell" && s.status !== "awaitingDeposit" ? MEMO : null }));

/** The swaps (`ids`: only those) of wallet number `at`, the first one paid by its newest sent transaction. */
export async function seedSwaps(page: Page, ids: readonly string[] = SWAPS.map((s) => s.id), at = 0) {
  await page.evaluate(({ swaps, from, to, at }) => {
    const { world, emit } = window.__dwFixture!;
    const { summary, rows } = world.wallets[at];
    const now = Math.floor(Date.now() / 1000);
    world.swapOrders = {
      ...world.swapOrders,
      [summary.walletId]: swaps.map((s, i): DexOrder => ({
        id: s.id, direction: s.direction, status: s.status, provider: s.memo ? "maya" : "near", assetId: "BTC.BTC", symbol: "BTC", chain: "BTC",
        fromAmount: from, expectedToAmount: to[0], actualToAmount: s.status === "completed" ? to[1] : null,
        toAddress: "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4", refundAddress: null, depositAddress: "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T", depositMemo: s.memo,
        dashTxid: i === 0 ? rows.find((r) => r.amount < 0)?.txid ?? null : null, outboundTxHash: null, explorerUrl: null, refundReason: null,
        createdAt: now, expiresAt: now + 3_600, updatedAt: now,
      })),
    };
    emit({ kind: "historyChanged", network: world.launch.network.dirName, walletId: summary.walletId, txids: [] });
  }, { swaps: SWAPS.filter((s) => ids.includes(s.id)), from: FROM, to: [...TO], at });
}

/** Which of the swaps' amounts the page holds anywhere: its text, its labels, its tooltips. */
export const amountsOn = (page: Page) =>
  page.evaluate((amounts) => amounts.filter((a) => document.documentElement.outerHTML.includes(a)), [FROM, ...TO, LEAST]);

/** The swaps in groups whose pages one test can open in time. */
export const PAGE_GROUPS = [SWAPS.slice(0, 4), SWAPS.slice(4, 8), SWAPS.slice(8)].map((swaps) => ({ swaps, name: swaps.map((s) => s.id).join(", ") }));

/** Opens each of `swaps` from the list and checks its page. */
export async function expectSwapPagesHidden(page: Page, mask: string, swaps: typeof SWAPS) {
  for (const swap of swaps) {
    await page.getByTestId(`dex-order-${swap.id}`).click();
    await expect(page.getByTestId("dex-orders")).toHaveCount(0);
    const detail = page.locator("section[data-status]");
    await expect(detail, swap.id).toHaveAttribute("data-status", swap.status);
    // A deposit still to be made says how much to send; what comes back for it does not.
    if (swap.id === "buy-awaitingDeposit") {
      await expect(page.getByTestId("dex-buy-exact")).toContainText(FROM);
      expect(await amountsOn(page), swap.id).toEqual([FROM]);
    } else {
      expect(await amountsOn(page), swap.id).toEqual([]);
    }
    await expect(detail, swap.id).toContainText(mask);
    await detail.getByRole("button", { name: "Back", exact: true }).click();
    await expect(page.getByTestId("dex-orders")).toBeVisible();
  }
}
