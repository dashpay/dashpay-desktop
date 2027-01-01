import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";

// A press on Send's Review at a moment in which the form can't open the review yet: the wallet has news and works the
// payment out again, or earlier payments to them are looked at anew.

export const TO = {
  "a contact": `dashpay://user?id=${IDENTITY.bob}&username=bob`,
  "a username": `dashpay://user?id=${IDENTITY.mallory}&username=mallory`,
  "a Dash address": "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf",
} as const;
export type To = keyof typeof TO;
export const AMOUNT = "0.5";

const QUOTES = ["contact_pay_quote", "shielded_send_quote", "send_route_quote", "draft_estimate"] as const;
const LOOKS = ["earlier_payments", "abandoned_payments"] as const;
type Held = { __answer: () => void };

export const review = (page: Page) => page.getByTestId("pay-continue");
/** The review of any way to pay, or the warning before it. */
export const reviews = (page: Page) => page.locator('[data-testid="pay-balance-sheet"], [data-testid="shielded-sheet"], [data-testid="pay-route-sheet"], [data-testid="pay-confirm"], [data-testid="earlier-warning"]');

/** Send's form filled for `to`, with 1.25 DASH in Shielded, and Review on. `show` brings the form up. */
export async function filled(page: Page, to: To, show: () => Promise<unknown>) {
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.balance = "125000000000"));
  await shieldedNews(page);
  await show();
  await page.getByTestId("pay-address").fill(TO[to]);
  await page.getByTestId("pay-amount").fill(AMOUNT);
  await expect(review(page)).toBeEnabled({ timeout: 15_000 });
  await page.waitForTimeout(700);
  await expect(review(page)).toBeEnabled();
}

const shieldedNews = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });

/** The Shielded balance is `credits` from now on, in one note or none. */
export async function shieldedHolds(page: Page, credits: string) {
  await page.evaluate((credits) => void Object.assign(window.__dwFixture!.world.pending.shielded!, { balance: credits, notes: undefined }), credits);
  await shieldedNews(page);
}

/** The Shielded balance changes, as once a sync pass has ended: it is in ten notes or more, so the payment costs more. What
 * it costs is worked out again, and answers at `answer`. */
export async function balanceNews(page: Page) {
  await page.evaluate(
    (quotes) => {
      const f = window.__dwFixture!;
      const go = quotes.map((q) => f.hold(q, undefined, true));
      (window as unknown as Held).__answer = () => go.forEach((g) => g());
      (window as unknown as { __news: number }).__news = performance.now();
      const s = f.world.pending.shielded!;
      // A balance the form hasn't asked about yet: what it was told before isn't asked again.
      const w = window as unknown as { __notes?: number };
      w.__notes = (w.__notes ?? 9) + 1;
      s.notes = Array.from({ length: w.__notes }, () => "12000000000");
      s.balance = String(12_000_000_000n * BigInt(s.notes.length));
    },
    QUOTES,
  );
  const asked = await page.evaluate(() => window.__dwFixture!.calls.length);
  await shieldedNews(page);
  await page.waitForFunction(({ asked, quotes }) => window.__dwFixture!.calls.slice(asked).some((c) => (quotes as readonly string[]).includes(c)), { asked, quotes: QUOTES });
}

/** Another payment from Shielded is done: earlier payments are looked at anew, which answers at `answer`. Review is
 * pressed in the same turn of the browser as the look starts, before the form says that it looks. */
export async function pressedAtLook(page: Page) {
  const on = await page.evaluate(async (looks) => {
    const f = window.__dwFixture!;
    const go = looks.map((q) => f.hold(q, undefined, true));
    (window as unknown as Held).__answer = () => go.forEach((g) => g());
    const s = f.world.pending.shielded!;
    s.activity.unshift({ ...s.activity.find((a) => a.kind === "sent")!, id: "sent:fresh", contact: undefined });
    s.unresolved = [{ activityId: "sent:fresh", amount: "100000000", fee: "1000" }] as unknown as typeof s.unresolved;
    const asked = f.calls.length;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    while (!f.calls.slice(asked).some((c) => (looks as readonly string[]).includes(c))) await new Promise((r) => setTimeout(r, 1));
    await new Promise((r) => setTimeout(r, 20));
    const button = document.querySelector<HTMLButtonElement>('[data-testid="pay-continue"]')!;
    const on = !button.disabled;
    button.click();
    return on;
  }, LOOKS);
  expect(on, "Review is on as the look starts").toBe(true);
}
/** Presses Review with `down` and `up` around `news`, of which at least the release falls into the half second in which the form
 * works the payment out without a word. A slow machine can miss that: then it is done again. */
export async function pressedInTheGap(page: Page, { down, up, before = false }: { down: () => Promise<unknown>; up: () => Promise<unknown>; before?: boolean }) {
  for (let i = 0; i < 6; i++) {
    await page.evaluate(() => {
      const w = window as unknown as { __news: number; __late: number };
      w.__late = Infinity;
      w.__news = Infinity;
      for (const end of ["pointerup", "keyup"]) addEventListener(end, () => void (w.__late = performance.now() - w.__news), { capture: true, once: true });
    });
    if (before) await down();
    await balanceNews(page);
    if (!before) await down();
    await up();
    if (await page.evaluate(() => (window as unknown as { __late: number }).__late < 400)) return;
    await answer(page);
    await page.waitForTimeout(700);
    await page.keyboard.press("Escape");
    await expect(reviews(page)).toHaveCount(0);
    // As before the first try, or the fee would be the new one already.
    await shieldedHolds(page, "125000000000");
    await page.waitForTimeout(700);
    await expect(review(page)).toBeEnabled();
  }
  throw new Error("no press fell into the half second");
}
export const answer = (page: Page) => page.evaluate(() => (window as unknown as Held).__answer());

/** Counts the reviews that open from now on, each once. */
export async function countReviews(page: Page) {
  await page.evaluate((ids) => {
    const w = window as unknown as { __opened: number };
    w.__opened = 0;
    const seen = new WeakSet<Element>();
    new MutationObserver(() => {
      for (const el of document.querySelectorAll(ids)) if (!seen.has(el)) (seen.add(el), w.__opened++);
    }).observe(document.body, { subtree: true, childList: true });
  }, '[data-testid="pay-balance-sheet"], [data-testid="shielded-sheet"], [data-testid="pay-route-sheet"], [data-testid="pay-confirm"]');
  return () => page.evaluate(() => (window as unknown as { __opened: number }).__opened);
}

/** All of the Dash wallet is in Mixed, in `coins-all-mixed`: one coin, which pays `AMOUNT` with its fee. */
export const allMixed = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const network = f.world.launch.network.dirName;
    const { walletId } = w.summary;
    f.world.coinjoin.mixers[walletId] = {
      state: "mixing", stopReason: null, status: { kind: "idle" },
      progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
      sessions: [], queueSize: 0,
    } as never;
    Object.assign(w.summary.balances!, { unconfirmed: 0 });
    w.rows = w.rows.filter((r) => r.status.kind !== "unconfirmed");
    w.coins = w.coins.filter((c) => c.confirmations > 0).slice(0, 1).map((c) => ({ ...c, amount: 50_030_000 }));
    f.emit({ kind: "coinJoin", network, walletId });
    f.emit({ kind: "balances", network, walletId, balances: null });
  });
