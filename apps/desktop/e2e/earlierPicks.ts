import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";

/** What Send knows of earlier payments to the username it pays, and what it does then, whenever the Dash wallet was picked. */
export const KNOWN = {
  "none is open": "confirms",
  "one is open": "asks",
  "one may be theirs": "warns",
  "it isn't known yet": "waits",
  "it couldn't be checked": "tries again",
  "the Shielded balance can't be opened, and none is open": "confirms",
} as const;
export type Known = keyof typeof KNOWN;
export const MALLORY = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;

/** `first`: the wallet's first look at Shielded still runs. */
export async function known(page: Page, known: Known, first = false) {
  const reads = () => window.__dwFixture!.calls.filter((c) => c === "shielded_status").length;
  const before = await page.evaluate(reads);
  await page.evaluate(({ known, who }) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    const open = { txid: "e1".repeat(32), duffs: 50_010_000, proved: true, consumptionUnknown: true };
    if (known === "one is open") s.pendingShields = [{ ...open, used: true, recipient: "tdash1z" + "r".repeat(76), recipientUser: { identity: who, username: "mallory", displayName: null, avatarUrl: null } }];
    if (known === "one may be theirs") s.pendingShields = [{ ...open, recipientUnavailable: true }];
    if (known === "it isn't known yet") void f.hold("earlier_payments", undefined, true);
    if (known === "it couldn't be checked") f.fail("earlier_payments", "feature");
    if (known.startsWith("the Shielded")) Object.assign(s, { closed: "failed" });
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, { known, who: IDENTITY.mallory });
  // The page has read that, or still waits for its first answer.
  if (before > 0 && !first) await expect.poll(() => page.evaluate(reads)).toBeGreaterThan(before);
  await page.waitForTimeout(100);
}

/** The form with the Dash wallet picked and an amount: what `KNOWN` says of it holds, and goes on holding. */
export async function doesWhatIsKnown(page: Page, known: Known, press: (page: Page, testId: string) => Promise<void>) {
  const review = page.getByTestId("pay-continue");
  const says = page.getByTestId("earlier-payment");
  await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
  const does = KNOWN[known];
  const words = { asks: "Did @mallory get your earlier payment", waits: "Checking your earlier payment…", "tries again": "Couldn't check the earlier payment just now." };
  if (does in words) {
    await expect(says).toContainText(words[does as keyof typeof words]);
    await page.waitForTimeout(1_000);
    await expect(says).toContainText(words[does as keyof typeof words]);
    await expect(review).toBeDisabled();
    return;
  }
  await page.waitForTimeout(1_000);
  await expect(review).toBeEnabled();
  await press(page, "pay-continue");
  await expect(page.getByTestId(does === "warns" ? "earlier-warning-text" : "pay-confirm")).toBeVisible();
}
