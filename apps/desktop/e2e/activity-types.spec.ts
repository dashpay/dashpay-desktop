import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, fontsReady, trackPageErrors } from "./helpers";

// A window's Activity always shows the six type chips (a phone offers them by what the wallet has:
// e2e/mobile/activity-types.spec.ts). The labels are English in every language, as the rest of
// Activity's filter bar is.

const config = JSON.parse(readFileSync(new URL("../../../rust/crates/dw-app/tauri.conf.json", import.meta.url), "utf8")) as {
  app: { windows: { label: string; minWidth: number; minHeight: number }[] };
};
const { minWidth, minHeight } = config.app.windows.find((w) => w.label === "main")!;

const CHIPS = ["all", "sent", "received", "shielded", "mixing", "rewards"];

async function activity(page: Page, scenario = "funded", extra = "") {
  await page.goto(fixtureUrl(scenario, "light", extra));
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
}

test("the six chips are always there, in order, even for a wallet with Core payments only", async ({ page }) => {
  await activity(page, "two-wallets");
  await expect(page.getByTestId("tx-categories").locator(".filter-chip")).toHaveText(["All", "Sent", "Received", "Shielded", "CoinJoin", "Rewards"]);
  expect(await page.getByTestId("tx-categories").locator(".filter-chip").evaluateAll((chips) => chips.map((c) => (c as HTMLElement).dataset.testid))).toEqual(CHIPS.map((id) => `tx-category-${id}`));
});

// A window has no text size setting of its own (the phone layout's follows the OS): the default is the largest.
for (const lang of ["en", "de", "ru", "fr"]) {
  test(`the chips fit one line at the smallest window, each whole on one line (${lang})`, async ({ page }) => {
    await page.setViewportSize({ width: minWidth, height: minHeight });
    await activity(page, "funded", `&lang=${lang}`);
    await fontsReady(page);
    const fit = await page.getByTestId("tx-categories").evaluate((row) => {
      const box = row.getBoundingClientRect();
      const chips = [...row.querySelectorAll<HTMLElement>(".filter-chip")];
      const lines = (el: HTMLElement) => {
        const range = document.createRange();
        range.selectNodeContents(el);
        return new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
      };
      const drawn = chips.map((c) => ({ width: c.getBoundingClientRect().width, lines: lines(c), right: c.getBoundingClientRect().right, top: Math.round(c.getBoundingClientRect().top) }));
      const page = document.documentElement.scrollWidth - document.documentElement.clientWidth;
      chips.forEach((c) => (c.style.flexShrink = "0"));
      const natural = chips.map((c) => c.getBoundingClientRect().width);
      chips.forEach((c) => (c.style.flexShrink = ""));
      return {
        rows: new Set(drawn.map((c) => c.top)).size,
        multiline: drawn.flatMap((c, i) => (c.lines > 1 ? [chips[i].textContent] : [])),
        squeezed: drawn.flatMap((c, i) => (c.width < natural[i] - 0.5 ? [`${chips[i].textContent}: ${c.width} < ${natural[i]}`] : [])),
        overrun: Math.max(...drawn.map((c) => c.right)) - box.right,
        scroll: row.scrollWidth - row.clientWidth,
        page,
        spare: row.parentElement!.getBoundingClientRect().right - parseFloat(getComputedStyle(row.parentElement!).paddingRight) - Math.max(...drawn.map((c) => c.right)),
      };
    });
    expect(fit.rows).toBe(1);
    expect(fit.multiline).toEqual([]);
    expect(fit.squeezed).toEqual([]);
    expect(fit.overrun).toBeLessThanOrEqual(0);
    expect(fit.scroll).toBe(0);
    expect(fit.page).toBe(0);
    console.log(`chips ${lang}: ${Math.round(fit.spare)} px spare at ${minWidth} px`);
  });
}

/** A payment the Dash wallet made to someone else's Shielded address: Shielded's record sh-2 says so
 * (`paidFromCore`), and, with `coreRow`, its Core row names it as well. Relaunched, because Home may have
 * read Shielded's history already. */
async function paidToShielded(page: Page, coreRow = true) {
  await page.evaluate((coreRow) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const pool = f.world.pending.shielded!;
    pool.activity = pool.activity.map((a) => (a.id === "sh-2" ? { ...a, paidFromCore: true } : a));
    const at = w.rows.find((r) => r.timestamp !== null)!;
    if (coreRow) w.rows = [{ ...at, txid: "5e".repeat(32), txType: "assetLock", category: "platform", amount: -150_000_000, fee: 226, label: null, purpose: { kind: "shieldPayment", activityId: "sh-2" } }, ...w.rows];
    f.relaunch();
  }, coreRow);
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
}

test("Shielded lists every Shielded record alone; export is off and says why on one line", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.setViewportSize({ width: minWidth, height: minHeight });
  await activity(page);
  await page.getByTestId("tx-category-shielded").click();
  await expect(page.getByTestId("tx-category-shielded")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("[data-txid]")).toHaveCount(3);
  await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
  await expect(page.locator('[data-txid="shielded:sent:sh-2"]')).toContainText("Sent from Shielded");
  await expect(page.locator('[data-txid="shielded:received:sh-3"]')).toContainText("Received in Shielded");
  await expect(page.getByTestId("tx-export-csv")).toBeDisabled();
  const why = page.getByTestId("tx-export-why");
  await expect(why).toHaveText("Shielded activity is not exported.");
  expect(await why.evaluate((el) => { const r = document.createRange(); r.selectNodeContents(el); return new Set([...r.getClientRects()].map((x) => Math.round(x.top))).size; })).toBe(1);
  expect(await why.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);

  await page.getByTestId("tx-min-amount").fill("1000");
  await expect(page.locator("[data-txid]")).toHaveCount(0);
  await expect(page.getByTestId("tx-empty")).toContainText("Nothing matches these filters");
  await page.getByTestId("tx-min-amount").fill("");
  await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
  expect(errors).toEqual([]);
});

test("a payment the Dash wallet made to a Shielded address is its Core row under All, and not under Shielded", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", ""));
  await page.getByTestId("sidebar-activity").waitFor();
  await paidToShielded(page);
  await expect(page.locator('[data-txid="shielded:sent:sh-2"]')).toHaveCount(0);
  await expect(page.locator(`[data-txid="${"5e".repeat(32)}"]`)).toContainText("Sent to Shielded");
  await page.getByTestId("tx-category-shielded").click();
  await expect(page.locator("[data-txid]")).toHaveCount(2);
  await expect(page.locator('[data-txid="shielded:received:sh-3"]')).toBeVisible();
  await expect(page.locator('[data-txid="shielded:shieldFromCore:sh-1"]')).toBeVisible();
});

test("under Shielded such a payment never shows, its Core row read or not, and Shielded reads no Core page", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", ""));
  await page.getByTestId("sidebar-activity").waitFor();
  await paidToShielded(page, false);
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length);
  await page.getByTestId("tx-category-shielded").click();
  await expect(page.locator("[data-txid]")).toHaveCount(2);
  await expect(page.locator('[data-txid="shielded:sent:sh-2"]')).toHaveCount(0);
  const before = await reads();
  await page.getByTestId("tx-date").click();
  await page.getByTestId("tx-date-thisYear").click();
  await page.getByTestId("tx-min-amount").fill("0.01");
  await expect(page.locator("[data-txid]")).toHaveCount(2);
  await page.waitForTimeout(800);
  expect(await reads()).toBe(before);
});

const HIDDEN = "This view hides Shielded activity";

async function expectHidden(page: Page) {
  const card = page.getByTestId("tx-shielded-hidden");
  await expect(card).toContainText(HIDDEN);
  await expect(card.getByTestId("tx-show-shielded")).toHaveText("Show Shielded activity");
  await expect(page.getByTestId("tx-loading")).toHaveCount(0);
  await expect(page.getByTestId("tx-footer")).toHaveCount(0);
  await expect(page.getByTestId("tx-empty")).toHaveCount(0);
  await expect(page.locator("[data-txid]")).toHaveCount(0);
}

for (const [name, apply] of [
  ["Table view", (page: Page) => page.getByTestId("tx-mode-table").click()],
  ["a search", (page: Page) => page.getByTestId("tx-search").locator("input").fill("Rent")],
  ["a tax category", async (page: Page) => {
    await page.getByTestId("tx-tax").click();
    await page.getByTestId("tx-tax-income").click();
  }],
] as const) {
  test(`Shielded with ${name} says where Shielded shows, and its action shows it, keeping the date and minimum amount`, async ({ page }) => {
    await page.setViewportSize({ width: minWidth, height: minHeight });
    await activity(page);
    await page.getByTestId("tx-date").click();
    await page.getByTestId("tx-date-thisYear").click();
    await page.getByTestId("tx-min-amount").fill("0.01");
    await page.getByTestId("tx-category-shielded").click();
    await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
    await apply(page);
    await expectHidden(page);
    await page.getByTestId("tx-show-shielded").click();
    await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
    await expect(page.getByTestId("tx-search").locator("input")).toBeFocused();
    await expect(page.getByTestId("tx-mode-list")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("tx-search").locator("input")).toHaveValue("");
    await expect(page.getByTestId("tx-category-shielded")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("tx-min-amount")).toHaveValue("0.01");
    await expect(page.getByTestId("tx-date")).toContainText("This year");
  });
}

test("Shielded with a masternode filter says where Shielded shows, and its action drops the filter", async ({ page }) => {
  await page.goto(fixtureUrl("mn-v24-payouts", "light", ""));
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("mn-summary-activity").click();
  await expect(page.getByTestId("tx-route-filter")).toContainText("Coinbase income");
  await page.getByTestId("tx-category-shielded").click();
  await expectHidden(page);
  await page.getByTestId("tx-show-shielded").click();
  await expect(page.getByTestId("tx-route-filter")).toHaveCount(0);
  await expect(page.getByTestId("tx-shielded-hidden")).toHaveCount(0);
});

test("Shielded with a tax category on a wallet of many pages ends its loading at once", async ({ page }) => {
  await activity(page, "large");
  await page.getByTestId("tx-category-shielded").click();
  await page.getByTestId("tx-tax").click();
  await page.getByTestId("tx-tax-income").click();
  await expectHidden(page);
  const calls = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length);
  await page.waitForTimeout(1500);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length)).toBe(calls);
});

const pageReads = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length);

test("All's failed next page is not Shielded's: no error line and no read while Shielded shows; All's first page is back as it was", async ({ page }) => {
  await activity(page, "large");
  const firstPage = () => page.locator("[data-txid]").evaluateAll((rows) => rows.slice(0, 200).map((r) => r.getAttribute("data-txid")));
  const before = await firstPage();
  await page.evaluate(() => window.__dwFixture!.fail("history_page", "none"));
  await page.locator(".tx-sentinel").scrollIntoViewIfNeeded();
  await expect(page.locator(".tx-more-error")).toBeVisible();
  const reads = await pageReads(page);
  await page.getByTestId("tx-category-shielded").click();
  await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
  await expect(page.locator(".tx-more-error")).toHaveCount(0);
  await expect(page.getByTestId("tx-loading-more")).toHaveCount(0);
  await page.locator(".tx-sentinel").scrollIntoViewIfNeeded();
  await page.waitForTimeout(800);
  expect(await pageReads(page)).toBe(reads);
  await page.getByTestId("tx-category-all").click();
  await expect(page.locator("[data-txid]").first()).toBeVisible();
  expect(await firstPage()).toEqual(before);
});

test("back on All from Shielded, All's pages are as they were, read again by nothing", async ({ page }) => {
  await activity(page, "large");
  const reads = await pageReads(page);
  const first = await page.locator("[data-txid]").first().getAttribute("data-txid");
  await page.getByTestId("tx-category-shielded").click();
  await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
  await page.getByTestId("tx-category-all").click();
  await expect(page.locator("[data-txid]").first()).toHaveAttribute("data-txid", first!);
  await page.waitForTimeout(800);
  expect(await pageReads(page)).toBe(reads);
});

test("All's next page still loading is not Shielded's: no loading line, and its late answer adds nothing", async ({ page }) => {
  await activity(page, "large");
  await page.evaluate(() => {
    (window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("history_page");
  });
  await page.locator(".tx-sentinel").scrollIntoViewIfNeeded();
  await expect(page.getByTestId("tx-loading-more")).toBeVisible();
  const reads = await pageReads(page);
  await page.getByTestId("tx-category-shielded").click();
  await expect(page.locator('[data-txid^="shielded:"]')).toHaveCount(3);
  await expect(page.getByTestId("tx-loading-more")).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
  await page.waitForTimeout(800);
  await expect(page.locator("[data-txid]")).toHaveCount(3);
  await expect(page.getByTestId("tx-loading-more")).toHaveCount(0);
  await expect(page.locator(".tx-more-error")).toHaveCount(0);
  expect(await pageReads(page)).toBe(reads);
});

test("the card keeps main's empty card's width and place at the smallest window", async ({ page }) => {
  await page.setViewportSize({ width: minWidth, height: minHeight });
  await activity(page);
  await page.getByTestId("tx-min-amount").fill("100000");
  const main = await page.getByTestId("tx-empty").boundingBox();
  await page.getByTestId("tx-min-amount").fill("");
  await page.getByTestId("tx-category-shielded").click();
  await page.getByTestId("tx-mode-table").click();
  const card = await page.getByTestId("tx-shielded-hidden").boundingBox();
  console.log(`empty card ${JSON.stringify(main)} shielded card ${JSON.stringify(card)}`);
  expect(card!.x).toBe(main!.x);
  expect(card!.y).toBe(main!.y);
  expect(card!.width).toBe(main!.width);
  expect(card!.height).toBe(main!.height);
  const lines = await page.getByTestId("tx-shielded-hidden").locator(".empty-state-title").evaluate((el) => { const r = document.createRange(); r.selectNodeContents(el); return new Set([...r.getClientRects()].map((x) => Math.round(x.top))).size; });
  console.log(`shielded card title lines at ${minWidth}: ${lines}`);
});
