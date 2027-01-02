import type { Page } from "@playwright/test";
import type { ErrorCode } from "../src/api/generated/types";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { STEP2_TXID } from "../src/fixture/sendRoute";

// What a two-step payment asks before it is cancelled or put away, and what Resend says when it couldn't or can't tell: opened by the
// tests of every language's fit, in a window (languages-fit.spec.ts) and on a phone (mobile/languages-fit.spec.ts).

const press = async (page: Page, testId: string) => {
  const button = page.getByTestId(testId).first();
  if (await page.evaluate(() => navigator.maxTouchPoints > 0)) await button.tap();
  else await button.click();
};

const asks = (first: string, then: string) => async (page: Page) => {
  await press(page, first);
  await page.getByTestId("route-sheet").waitFor();
  await press(page, then);
  await page.getByTestId("pay-route-cancel-ask").waitFor();
};

const resendSays = (code: ErrorCode) => async (page: Page) => {
  await page.evaluate(
    ([walletId, txid, code]) => {
      const fx = window.__dwFixture!;
      fx.world.sendRoutes![walletId] = [];
      fx.fail("resend_transaction", { code, message: "fixture", data: null });
      fx.emit({ kind: "historyChanged", network: fx.world.launch.network.dirName, walletId, txids: [txid] });
    },
    [FIXTURE_WALLET_ID, STEP2_TXID, code] as const,
  );
  await page.getByTestId("route-unknown").waitFor({ state: "detached" });
  const row = page.locator(`[data-txid="${STEP2_TXID}"]`).first();
  if (await page.evaluate(() => navigator.maxTouchPoints > 0)) await row.tap();
  else await row.click();
  await page.getByTestId("tx-detail-technical").waitFor();
  if ((await page.getByTestId("tx-resend").count()) === 0) await press(page, "tx-detail-technical");
  await press(page, "tx-resend");
  await page.getByTestId("tx-action-note").waitFor();
};

export const PAYMENT_QUESTIONS: Record<string, { scenario: string; go: (page: Page) => Promise<void> }> = {
  "sheet-payment-cancel": {
    scenario: "two-step-ready",
    go: async (page) => {
      await page.evaluate((walletId) => {
        const fx = window.__dwFixture!;
        const [route] = fx.world.sendRoutes![walletId];
        fx.answerRoute(route.id, { kind: "ready" }, { kind: "refused", error: { code: "send.broadcast_rejected", message: "fixture: no", data: null } });
      }, FIXTURE_WALLET_ID);
      await asks("route-refused-action", "route-sheet-cancel")(page);
    },
  },
  "sheet-payment-cancel-unknown": { scenario: "two-step-unknown", go: asks("route-unknown-action", "route-sheet-cancel") },
  "sheet-payment-dismiss": { scenario: "two-step-unknown-gone", go: asks("route-unknown-action", "route-sheet-dismiss") },
  "sheet-payment-not-resent": { scenario: "two-step-unknown", go: resendSays("no_peers") },
  "sheet-payment-resend-unknown": { scenario: "two-step-unknown", go: resendSays("send.broadcast_unknown") },
};
