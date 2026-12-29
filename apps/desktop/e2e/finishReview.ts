import type { Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import type { PaidSince } from "../src/api/generated/types";
import { authorize } from "./helpers";

// An open payment whose recipient was paid again since, or may have been: what a window (finish-review.spec.ts), a phone
// (mobile/finish-review.spec.ts) and every language's fit open.

export const FIRST = "c0ffee05".repeat(8);
export type FinishWorld = { count?: number; last?: PaidSince["last"]; unnamed?: boolean; user?: boolean; duffs?: number; /** They receive somewhere else now. */ moved?: boolean; /** Nothing was paid since. */ alone?: boolean; /** Where they receive now. */ now?: "nowhere" | "unread" };

const DAY = 86_400;

/** Gives the open `dashpay-registered` wallet that payment, to mallory (`user`) or her address alone. */
export async function seedFinish(page: Page, { count = 1, last, unnamed = false, user = true, duffs = 50_010_000, moved = false, alone = false, now: receives }: FinishWorld = {}) {
  const now = await page.evaluate(() => Math.floor(Date.now() / 1000));
  const since: PaidSince = { madeAt: now - 3 * DAY, count, last: last === undefined ? (count > 0 ? { duffs: 20_000_000, at: now - DAY } : null) : last, unnamed };
  await page.evaluate(
    ({ identity, txid, since, user, duffs, moved, alone, receives }) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      const tips = f.world.dashpay.tips![identity];
      const recipient = moved ? "tdash1z" + "r".repeat(76) : tips.shielded!;
      if (receives === "nowhere") f.world.dashpay.tips![identity] = { ...tips, shielded: null };
      if (receives === "unread") f.world.dashpay.searchOffline = true;
      s.pendingShields = [{ txid, duffs, proved: true, consumptionUnknown: true, recipient, paymentPlan: `resume:${txid}`, ...(!alone && { paidSince: since }), ...(user && { recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } }) }];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    },
    { identity: IDENTITY.mallory, txid: FIRST, since, user, duffs, moved, alone, receives },
  );
}

/** The payment's Finish pressed on Home: its review is open. */
export async function openReview(page: Page) {
  const button = page.getByTestId("pending-checking-action").first();
  if (await page.evaluate(() => navigator.maxTouchPoints > 0)) await button.tap();
  else await button.click();
  await page.getByTestId("finish-back").waitFor();
}

const review = (world: FinishWorld) => async (page: Page) => (await seedFinish(page, world), await openReview(page));

/** Each thing the review says, in `dashpay-registered`. */
export const FINISH_STATES: Record<string, (page: Page) => Promise<void>> = {
  "sheet-finish-again": review({}),
  "sheet-finish-again-address": review({ user: false }),
  "sheet-finish-several": review({ count: 5 }),
  "sheet-finish-several-address": review({ count: 2, user: false, unnamed: true }),
  "sheet-finish-unnamed": review({ count: 0, user: false, unnamed: true }),
  "sheet-finish-unnamed-user": review({ count: 0, unnamed: true }),
  "sheet-finish-again-unnamed": review({ unnamed: true }),
  "sheet-finish-another-address": review({ alone: true, moved: true }),
  "sheet-finish-nowhere": review({ alone: true, now: "nowhere" }),
  "sheet-finish-unread-address": review({ alone: true, now: "unread" }),
  "sheet-finish-another-address-again": review({ count: 5, moved: true, unnamed: true }),
  "sheet-finish-changed": async (page) => {
    await review({ user: false })(page);
    await page.evaluate(() => {
      const s = window.__dwFixture!.world.pending.shielded!;
      s.pendingShields = s.pendingShields.map((p) => ({ ...p, paymentPlan: `${p.paymentPlan}:again`, paidSince: { ...p.paidSince!, count: 2 } }));
    });
    await authorize(page, page.getByTestId("finish-go"));
    await page.getByTestId("finish-changed").waitFor();
  },
};
