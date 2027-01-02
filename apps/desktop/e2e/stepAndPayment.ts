import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { seedEarlier, sendAgain } from "./earlierPayment";
import { asksAgain, EARLIER, earlierStep, LOOK, went } from "./earlierStep";
import { armed, authorize } from "./helpers";
import { dashWalletHolds } from "./sendFunds";

// An earlier step into Shielded is open, and a payment to the same recipient has no answer yet. Nothing can be paid until
// the step has ended, so that is said alone; then Review asks about the payment.

export const RECIPIENTS = ["an address", "a username"] as const;
type Recipient = (typeof RECIPIENTS)[number];

const SAYS = ["pay-problem", "pay-route-refused", "earlier-text", "earlier-warning-text"];

/** What the page says of either, each sentence once; `most`: how many of them stood at the same time so far. */
const said = (page: Page) =>
  page.evaluate((ids) => {
    const w = window as unknown as { __said?: { most: number } };
    const now = () => [...new Set(ids.flatMap((id) => [...document.querySelectorAll<HTMLElement>(`[data-testid="${id}"]`)].filter((e) => e.getClientRects().length > 0).map((e) => e.textContent!)))];
    if (!w.__said) {
      const seen = (w.__said = { most: 0 });
      new MutationObserver(() => (seen.most = Math.max(seen.most, now().length))).observe(document.body, { childList: true, subtree: true, characterData: true });
    }
    return { now: now(), most: Math.max(w.__said.most, now().length) };
  }, SAYS);

async function unanswered(page: Page, to: Recipient): Promise<string | null> {
  if (to === "an address") return seedEarlier(page);
  await page.evaluate((identity) => {
    const f = window.__dwFixture!;
    // They receive in Shielded alone, as the step pays; the earlier payment went to an address they had.
    Object.assign(f.world.dashpay.tips![identity]!, { core: null, platform: null });
    f.world.send.abandoned = [{ txid: "ab".repeat(32), duffs: 50_000_000, to: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", identity }];
    f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, txids: [] });
  }, IDENTITY.mallory);
  return null;
}

/** From Home of `dashpay-registered`, whose clock the test holds. */
export async function stepThenPayment(page: Page, to: Recipient, press: (id: string) => Promise<void>, back: () => Promise<unknown>) {
  const only = (text: string | RegExp) =>
    expect(async () => {
      const { now, most } = await said(page);
      expect(now).toHaveLength(1);
      expect(now[0]).toMatch(text);
      expect(most).toBe(1);
    }).toPass({ timeout: 10_000 });
  const QUESTION = to === "an address" ? /^Your earlier payment of .+ to this address may still go through\./ : /^Your earlier payment of .+ to @mallory may still go through\./;
  await dashWalletHolds(page, 500_000_000);
  await earlierStep(page, "unknown");
  const address = await unanswered(page, to);
  await said(page);
  const { payments } = await went(page);
  await sendAgain(page, "core", address);
  const review = page.getByTestId("pay-continue");
  const go = page.getByTestId("pay-route-go");

  await only(EARLIER.unknown);
  await expect(review).toBeDisabled();
  await asksAgain(page);
  await only(EARLIER.unknown);

  await earlierStep(page, null);
  await asksAgain(page, () => expect(review).toBeEnabled(LOOK));
  await press("pay-continue");
  await only(QUESTION);
  await press("earlier-go");
  await armed(go);
  expect((await said(page)).now).toEqual([]);

  // It opens again behind the review, with the question answered: the payment is refused for the step alone.
  await earlierStep(page, "unknown");
  await authorize(page, go);
  await only(EARLIER.unknown);
  await back();
  await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
  await only(EARLIER.unknown);
  expect(await went(page)).toEqual({ asked: 1, payments });

  await earlierStep(page, null);
  await asksAgain(page, () => expect(review).toBeEnabled(LOOK));
  await press("pay-continue");
  await only(QUESTION);
  await press("earlier-go");
  await authorize(page, go);
  await expect.poll(() => went(page)).toEqual({ asked: 2, payments: payments + 1 });
  expect((await said(page)).most).toBe(1);
}
