import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { authorize, fixtureUrl, fontsReady } from "./helpers";
import { sheetOverruns } from "./sheetFits";

// A Dash wallet payment to a username that did not finish at once, and once it did: every place that shows it (Home's
// pending row and its Finish, the Check again line, the finished row in Activity and its details) names the username,
// as Send's review did, never the Shielded address it pays. A payment to an address alone still shows the address.

const ADDRESS = "tdash1z" + "q".repeat(76);
const LONG = "a".repeat(30) + "-" + "b".repeat(32);
const TXID = "e1".repeat(32);

type Seed = { username: string | null; checking?: boolean; finished?: boolean };

/** What the engine lists after the payment: its pending lock, or its finished Shielded row, kept beside the username. */
async function seed(page: Page, { username, checking = false, finished = false }: Seed) {
  await page.evaluate(
    ([address, txid, identity, username, checking, finished]) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      // They still receive at the address it goes to: nothing more is asked before it is finished.
      f.world.dashpay.tips![identity] = { ...f.world.dashpay.tips![identity], shielded: address };
      const user = username === null ? null : { identity, username, displayName: null, avatarUrl: null };
      if (finished) {
        s.activity = [{ id: "paid-user", kind: "sent", direction: "out", credits: "99000000000", feeCredits: "1000000000", counterparty: address, memo: null, blockHeight: 1_200_200, status: "confirmed", createdAt: Math.floor(Date.now() / 1000), paidFromCore: true, ...(user && { contact: user }) }, ...s.activity];
      } else {
        s.pendingShields.push({ txid, duffs: 1_000_000, recipient: address, paymentPlan: `resume:${txid}:${address}:1000000`, proved: true, consumptionUnknown: checking, ...(user && { recipientUser: user }) });
      }
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    },
    [ADDRESS, TXID, IDENTITY.mallory, username, checking, finished] as const,
  );
}

async function open(page: Page, extra = "") {
  await page.goto(fixtureUrl("dashpay-registered", "light", extra));
  await page.getByTestId("toolbar").waitFor();
}

/** Neither the address nor its start is on the page. */
async function addressUnseen(page: Page) {
  await expect(page.locator("body")).not.toContainText(ADDRESS.slice(0, 12));
}

const pendingRow = (page: Page) => page.getByTestId("balance-info-sheet").getByTestId("pending-row");

/** The row's party line draws its @ before the name, in a right-to-left window too. */
const atFirst = (party: import("@playwright/test").Locator) =>
  party.evaluate((el) => {
    const text = el.firstChild!;
    const range = document.createRange();
    const left = (i: number) => (range.setStart(text, i), range.setEnd(text, i + 1), range.getBoundingClientRect().left);
    return el.textContent!.startsWith("@") && left(0) < left(1);
  });

test("a pending payment to a username names it on its row, in what its Finish approves and in its result, never the address", async ({ page }) => {
  await open(page);
  await seed(page, { username: "mallory" });
  await page.getByTestId("breakdown-shielded").click();
  await expect(pendingRow(page)).toHaveText(/^Payment pending to @mallory\./);
  // What the row's Finish approves, as its authorization step reads it.
  await expect(pendingRow(page)).toHaveAttribute("data-step-summary-tail", "to @mallory");
  await addressUnseen(page);
  await authorize(page, pendingRow(page).getByTestId("pending-finish"));
  await expect(page.getByTestId("shielded-outcome-text")).toHaveText("@mallory");
  await addressUnseen(page);
});

test("a payment to an address alone, or one kept before its username was, still shows the address", async ({ page }) => {
  await open(page);
  await seed(page, { username: null });
  await page.getByTestId("breakdown-shielded").click();
  await expect(pendingRow(page)).toContainText(`Payment pending to ${ADDRESS}`);
  await expect(pendingRow(page)).toHaveAttribute("data-step-summary-tail", `to ${ADDRESS}`);
});

test("the finished payment's Activity row and its details name the username, and a relaunch keeps it", async ({ page }) => {
  await open(page);
  await seed(page, { username: "mallory", finished: true });
  for (const relaunch of [false, true]) {
    if (relaunch) {
      await page.evaluate(() => window.__dwFixture!.relaunch());
      await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
      await page.keyboard.press("Enter");
      await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    }
    await page.getByTestId("sidebar-activity").click();
    const row = page.locator(".tx-row").filter({ hasText: "@mallory" });
    await expect(row).toHaveCount(1);
    await addressUnseen(page);
    await row.click();
    await expect(page.getByTestId("source-detail-counterparty")).toContainText("@mallory");
    await addressUnseen(page);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("source-detail")).toHaveCount(0);
  }
});

test("a payment sent to a username that pends names it on Home after a relaunch", async ({ page }) => {
  await open(page);
  await page.evaluate(id => {
    const f = window.__dwFixture!;
    const tips = f.world.dashpay.tips!;
    tips[id] = { ...tips[id], core: null, platform: null };
    const s = f.world.pending.shielded!;
    s.balance = "0";
    s.shield = "proofWaiting";
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, IDENTITY.mallory);
  await page.getByTestId("sidebar-pay").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shield_payment"))).toBe(true);
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  const address = await page.evaluate(id => window.__dwFixture!.world.dashpay.tips![id].shielded!, IDENTITY.mallory);
  await page.getByTestId("breakdown-shielded").click();
  await expect(pendingRow(page)).toHaveText(/^Payment pending to @mallory\./);
  await expect(page.locator("body")).not.toContainText(address.slice(0, 12));
});

// A username of 63 characters keeps inside the pending row and the finished payment's details, in English and Arabic.
for (const lang of ["en", "ar"])
  for (const [width, height] of [[920, 600], [1280, 820]] as const)
    test(`a 63-character username fits its pending row and the details in a ${width} × ${height} window · ${lang}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await open(page, lang === "en" ? "" : `&lang=${lang}`);
      await seed(page, { username: LONG });
      await seed(page, { username: LONG, finished: true });
      await page.getByTestId("breakdown-shielded").click();
      await expect(pendingRow(page)).toContainText(`@${LONG}`);
      await fontsReady(page);
      expect(await sheetOverruns(page), "pending row").toEqual([]);
      await addressUnseen(page);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
      await page.getByTestId("sidebar-activity").click();
      const row = page.locator(".tx-row").filter({ hasText: LONG.slice(0, 20) });
      expect(await atFirst(row.locator(".tx-row-party")), "@ before the name").toBe(true);
      await row.click();
      await expect(page.getByTestId("source-detail-counterparty")).toContainText(`@${LONG}`);
      await fontsReady(page);
      expect(await sheetOverruns(page), "details").toEqual([]);
      await addressUnseen(page);
    });
