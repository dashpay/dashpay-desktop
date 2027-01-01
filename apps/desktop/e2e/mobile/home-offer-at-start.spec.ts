import { setSyncing } from "../dashpay";
import { seen, watch } from "../offerAtStart";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// The username offer on Home, from a start behind the network to the end of its sync: a wallet last seen with the row has
// the row, one whose owner put the offer away has nothing, and History under it stays where it is all the way.

/** A start behind the network, then its sync to the end. */
async function startAndSync(page: Page, atStart?: () => Promise<void>) {
  await openPhone(page, "dashpay-waiting-for-sync");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await atStart?.();
  await setSyncing(page, false);
  await settle(page);
  await page.waitForTimeout(500);
}

/** The wallet seen once at the network's tip, with the row; the offer put away there or not. */
async function visitAtTip(page: Page, putAway: boolean) {
  await openPhone(page, "funded");
  const row = page.getByTestId("home-join-row");
  await expect(row).toBeVisible();
  if (putAway) {
    await page.getByTestId("home-join-dismiss").tap();
    await expect(row).toHaveCount(0);
  }
  await settle(page);
}

test("last seen as the row: the next start has the row, through the end of its sync, and History never moves", async ({ page }) => {
  await visitAtTip(page, false);
  await watch(page);
  await startAndSync(page, () => expect(page.getByTestId("home-join-row")).toBeVisible());
  await expect(page.getByTestId("home-join-row")).toBeVisible();
  const { tops, cards } = await seen(page);
  expect(cards).toEqual(["home-join-row"]);
  expect(tops).toHaveLength(1);
});

test("the row pressed before the sync is done says what it waits for", async ({ page }) => {
  await visitAtTip(page, false);
  await openPhone(page, "dashpay-waiting-for-sync");
  await page.getByTestId("home-join-open").tap();
  await expect(page.getByTestId("join-waiting")).toBeVisible();
});

test("put away: the next start has nothing of the offer, through the end of its sync, and History never moves", async ({ page }) => {
  await visitAtTip(page, true);
  await watch(page);
  await startAndSync(page);
  const { tops, cards } = await seen(page);
  expect(cards).toEqual([""]);
  expect(tops).toHaveLength(1);
});

test("put away while the wallet is behind: it is gone to the end of that sync, and at the next start", async ({ page }) => {
  await visitAtTip(page, false);
  await startAndSync(page, async () => {
    await page.getByTestId("home-join-dismiss").tap();
    await expect(page.getByTestId("home-join-row")).toHaveCount(0);
  });
  await expect(page.getByTestId("home-join-row")).toHaveCount(0);
  await watch(page);
  await startAndSync(page);
  const { tops, cards } = await seen(page);
  expect(cards).toEqual([""]);
  expect(tops).toHaveLength(1);
});

test("put away while the wallet is behind, and closed before its sync ends: the next start has nothing, also while its status is read", async ({ page }) => {
  await visitAtTip(page, false);
  await openPhone(page, "dashpay-waiting-for-sync");
  await page.getByTestId("home-join-dismiss").tap();
  await expect(page.getByTestId("home-join-row")).toHaveCount(0);
  await watch(page);
  await openPhone(page, "dashpay-waiting-for-sync", "light", "&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await settle(page);
  const { tops, cards } = await seen(page);
  expect(cards).toEqual([""]);
  expect(tops).toHaveLength(1);
});

test("last seen as the row, then a start that only got to the network: the next start has the row", async ({ page }) => {
  await visitAtTip(page, false);
  await openPhone(page, "platform-waits-for-network");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await watch(page);
  await startAndSync(page);
  const { tops, cards } = await seen(page);
  expect(cards).toEqual(["home-join-row"]);
  expect(tops).toHaveLength(1);
});

test("synced, then behind again while Home is shown: the row stays, and History with it", async ({ page }) => {
  await visitAtTip(page, false);
  await watch(page);
  await openPhone(page, "funded");
  await expect(page.getByTestId("home-join-row")).toBeVisible();
  await settle(page);
  await setSyncing(page, true);
  await page.waitForTimeout(500);
  await setSyncing(page, false);
  await page.waitForTimeout(500);
  const { tops, cards } = await seen(page);
  expect(cards).toEqual(["home-join-row"]);
  expect(tops).toHaveLength(1);
});

test("a wallet's first sync ends with the row, and behind again it keeps it", async ({ page }) => {
  await startAndSync(page, () => expect(page.getByTestId("dashpay-card")).toBeVisible());
  await expect(page.getByTestId("home-join-row")).toBeVisible();
  await setSyncing(page, true);
  await page.waitForTimeout(500);
  await expect(page.getByTestId("dashpay-card")).toBeHidden();
  await expect(page.getByTestId("home-join-row")).toBeVisible();
});

test("the first sync of a wallet has the card that says to wait", async ({ page }) => {
  await openPhone(page, "dashpay-waiting-for-sync");
  await expect(page.getByTestId("dashpay-card")).toBeVisible();
  await expect(page.getByTestId("dashpay-card-note")).toBeVisible();
  await expect(page.getByTestId("home-join-row")).toHaveCount(0);
});

test("the offer put away, and the sync finds an identity: nothing while the wallet is behind, then the identity's card", async ({ page }) => {
  await openPhone(page, "dashpay-no-username");
  await page.getByTestId("hero-amount").waitFor();
  const found = await page.evaluate(() => {
    const { status, identities } = window.__dwFixture!.world.dashpay;
    return { status, identities };
  });
  expect(found.status.kind).toBe("ready");
  await visitAtTip(page, true);
  await openPhone(page, "dashpay-waiting-for-sync");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await page.waitForTimeout(500);
  await expect(page.getByTestId("dashpay-card")).toBeHidden();
  await expect(page.getByTestId("home-join-row")).toHaveCount(0);
  await setSyncing(page, false);
  await page.evaluate((found) => {
    const f = window.__dwFixture!;
    Object.assign(f.world.dashpay, found);
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
  }, found);
  const card = page.getByTestId("dashpay-card");
  await expect(card).toBeVisible();
  await expect(card).toHaveAttribute("data-state", "noUsername");
});

for (const scenario of ["dashpay-registering", "dashpay-contest-pending"])
  test(`the offer put away, then ${scenario}: its card shows at the next start`, async ({ page }) => {
    await visitAtTip(page, true);
    await openPhone(page, scenario);
    await expect(page.getByTestId("dashpay-card")).toBeVisible();
  });
