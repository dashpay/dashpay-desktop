import { setSyncing } from "../dashpay";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// The username offer on Home, from a start behind the network to the end of its sync: a wallet last seen with the row has
// the row, one whose owner put the offer away has nothing, and History under it stays where it is all the way.

type Seen = { tops: number[]; cards: string[] };

/** In every frame from the page's start: where History is in its column, and which DashPay rows are drawn. */
const watch = (page: Page) =>
  page.addInitScript(() => {
    const seen: Seen = { tops: [], cards: [] };
    (window as unknown as { __offer: Seen }).__offer = seen;
    const note = <T,>(list: T[], now: T) => void (list.at(-1) !== now && list.push(now));
    const look = () => {
      const history = document.querySelector('[data-testid="history-header"]');
      if (history?.checkVisibility({ visibilityProperty: true })) {
        note(seen.tops, Math.round(history.getBoundingClientRect().top - history.closest(".page-column")!.getBoundingClientRect().top));
        note(seen.cards, ["dashpay-card", "home-join-row", "home-looking-row"].filter((id) => document.querySelector(`[data-testid="${id}"]`)?.checkVisibility()).join(" "));
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
const seen = (page: Page) => page.evaluate(() => (window as unknown as { __offer: Seen }).__offer);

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

test("the first sync of a wallet has the card that says to wait", async ({ page }) => {
  await openPhone(page, "dashpay-waiting-for-sync");
  await expect(page.getByTestId("dashpay-card")).toBeVisible();
  await expect(page.getByTestId("dashpay-card-note")).toBeVisible();
  await expect(page.getByTestId("home-join-row")).toHaveCount(0);
});

for (const scenario of ["dashpay-registering", "dashpay-contest-pending"])
  test(`the offer put away, then ${scenario}: its card shows at the next start`, async ({ page }) => {
    await visitAtTip(page, true);
    await openPhone(page, scenario);
    await expect(page.getByTestId("dashpay-card")).toBeVisible();
  });
