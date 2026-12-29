import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { sheetOverruns } from "../sheetFits";
import { openActivity, openPhone, settle } from "./phone";

// On a phone, a Dash wallet payment to a username of 63 characters, pending and finished: the Shielded sheet's pending
// row and the payment's details name the whole username inside the sheet, in English and Arabic, never the address.

const ADDRESS = "tdash1z" + "q".repeat(76);
const LONG = "a".repeat(30) + "-" + "b".repeat(32);
const TXID = "e1".repeat(32);

/** The payment's pending lock (being checked when `checking`) and its finished Shielded row, kept beside `username`. */
async function seed(page: Page, username = LONG, checking = false) {
  await page.evaluate(
    ([address, txid, identity, username, checking]) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      // They still receive at the address it goes to: nothing more is asked before it is finished.
      f.world.dashpay.tips![identity] = { ...f.world.dashpay.tips![identity], shielded: address };
      const user = { identity, username, displayName: null, avatarUrl: null };
      s.pendingShields.push({ txid, duffs: 1_000_000, recipient: address, paymentPlan: `resume:${txid}:${address}:1000000`, proved: true, consumptionUnknown: checking, recipientUser: user });
      s.activity = [{ id: "paid-user", kind: "sent", direction: "out", credits: "99000000000", feeCredits: "1000000000", counterparty: address, memo: null, blockHeight: 1_200_200, status: "confirmed", createdAt: Math.floor(Date.now() / 1000), paidFromCore: true, contact: user }, ...s.activity];
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    },
    [ADDRESS, TXID, IDENTITY.mallory, username, checking] as const,
  );
}

const summary = (page: Page) => page.getByTestId("grant-sheet-summary");

/** The row's party line draws its @ before the name, in a right-to-left window too. */
const atFirst = (party: import("@playwright/test").Locator) =>
  party.evaluate((el) => {
    const text = el.firstChild!;
    const range = document.createRange();
    const left = (i: number) => (range.setStart(text, i), range.setEnd(text, i + 1), range.getBoundingClientRect().left);
    return el.textContent!.startsWith("@") && left(0) < left(1);
  });

test("a pending payment to a username: its Finish's PIN step names the username, never the address", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
  await seed(page, "mallory");
  await page.getByTestId("breakdown-shielded").tap();
  await settle(page);
  await expect(page.getByTestId("balance-info-sheet").getByTestId("pending-row")).toHaveText(/^Payment pending to @mallory\./);
  await page.getByTestId("balance-info-sheet").getByTestId("pending-finish").tap();
  await expect(summary(page)).toHaveText(/^Finish this transfer of .+to @mallory$/, { timeout: 20_000 });
  await expect(page.locator("body")).not.toContainText(ADDRESS.slice(0, 12));
});

test("a payment to a username being checked: Check again's PIN step names the username", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
  await seed(page, "mallory", true);
  await page.getByTestId("pending-checking-action").tap();
  await expect(summary(page)).toHaveText(/to @mallory$/, { timeout: 20_000 });
  await expect(page.locator("body")).not.toContainText(ADDRESS.slice(0, 12));
});

for (const lang of ["en", "ar"])
  for (const [width, height] of [[360, 640], [390, 844]] as const)
    for (const scale of ["1", "1.3"])
      test(`a 63-character username fits the pending row and the details at ${width} × ${height}, text ${scale} · ${lang}`, async ({ page }) => {
        await page.setViewportSize({ width, height });
        await openPhone(page, "dashpay-registered", "light", `${scale === "1" ? "" : `&textScale=${scale}`}${lang === "en" ? "" : `&lang=${lang}`}`);
        await seed(page);
        await page.getByTestId("breakdown-shielded").tap();
        await settle(page);
        const row = page.getByTestId("balance-info-sheet").getByTestId("pending-row");
        await expect(row).toContainText(`@${LONG}`);
        expect(await sheetOverruns(page), "pending row").toEqual([]);
        await expect(page.locator("body")).not.toContainText(ADDRESS.slice(0, 12));
        await page.getByTestId("balance-info-sheet").locator(".sheet-close").tap();
        await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
        await openActivity(page);
        const paid = page.locator(".tx-row").filter({ hasText: LONG.slice(0, 16) }).first();
        expect(await atFirst(paid.locator(".tx-row-party")), "@ before the name").toBe(true);
        await paid.tap();
        await expect(page.getByTestId("source-detail-counterparty")).toContainText(`@${LONG}`);
        await settle(page);
        expect(await sheetOverruns(page), "details").toEqual([]);
        await expect(page.locator("body")).not.toContainText(ADDRESS.slice(0, 12));
      });
