import { expect, type Page } from "@playwright/test";

export const SHIELDED_ADDRESS = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

/** What a payment into Shielded says of an earlier step that may have been sent, or is still being sent. Neither is
 * about the payment being made: nothing of it was sent. */
export const EARLIER = {
  unknown: "An earlier payment or move into Shielded may have been sent. Open Tools ▸ Repair to settle it first.",
  sending: "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop, then open Tools ▸ Repair.",
} as const;
export type Earlier = keyof typeof EARLIER;

/** An earlier step of the Dash wallet into Shielded is open, or (`null`) was settled, which no event tells. */
export const earlierStep = (page: Page, is: Earlier | null) =>
  page.evaluate((is) => {
    const pool = window.__dwFixture!.world.pending.shielded!;
    pool.shieldUnknown = is === "unknown" ? true : undefined;
    pool.shieldWillBeSent = is === "sending" ? "step" : undefined;
  }, is);

/** What is said once that step is locked and waits to be finished. */
export const LOCKED = "An earlier move into Shielded is still pending.";

/** The earlier step is such a lock, or that one is finished. */
export const lockedStep = (page: Page, is: boolean) =>
  page.evaluate((is) => {
    const pool = window.__dwFixture!.world.pending.shielded!;
    pool.pendingShields = is ? [{ txid: "ab".repeat(32), duffs: 100_000, proved: true, consumptionUnknown: false }] : [];
  }, is);

/** The payments to a Shielded address that went out, how often Send reached the wallet, and the approvals it used. */
export const went = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    return { asked: f.calls.filter((c) => c === "shield_payment").length, payments: f.world.pending.shielded!.activity.length };
  });

/** The page asks for the quote again by itself: the wait for it, without waiting, until it has asked. After a change of
 * the step, until what that leaves `stands`: the quote that finds it can be on its way already, and the page may ask for
 * no other. */
export async function asksAgain(page: Page, stands?: () => Promise<void>) {
  const quotes = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shield_payment_quote").length);
  const before = await quotes();
  await expect(async () => {
    // One that is still on its way is not asked for twice.
    await page.clock.fastForward(16_000);
    if (stands) await stands();
    else expect(await quotes()).toBeGreaterThan(before);
  }).toPass({ timeout: 5_000 });
}

/** How long one look of such a wait takes. */
export const LOOK = { timeout: 500 };
