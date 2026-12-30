import type { SyncStatus } from "../../src/api/generated/types";
import { FIXTURE_WALLET_ID } from "../../src/fixture/scenarios";
import { fixtureUrl } from "../helpers";
import { LANGS } from "../languageFit";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// A phone's sync stops while the app is away. A long catch-up says so on Home itself and in the sync sheet, to its
// end; a short one never does. The notice comes and goes without History jumping.

const LINE = "Keep DashPay on the screen";
const WHY = "Syncing stops when you leave the app.";
const os = (project: string) => (project.startsWith("android") ? ("android" as const) : ("ios" as const));

/** The engine's next reading: `left` blocks to look through, or caught up at 0. */
const sync = (page: Page, left: number, more: Partial<SyncStatus> = {}) =>
  page.evaluate(
    ({ left, more }) => {
      const fx = window.__dwFixture!;
      const s = fx.world.sync;
      const phases = s.phases.map((p) => (p.phase === "filters" ? { ...p, currentHeight: p.targetHeight! - left, done: left === 0 } : { ...p, currentHeight: p.targetHeight, done: true }));
      Object.assign(s, { running: true, caughtUp: left === 0, scan: null, activePhase: left === 0 ? null : "filters", secondsSinceProgress: 0, stuck: false, phases, ...more });
      fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: { ...s } });
    },
    { left, more },
  );

const notice = (page: Page) => page.getByTestId("keep-on-screen");
const noOffer = (page: Page) => page.addInitScript((id) => localStorage.setItem(`dashpay.home.joinRow.dismissed:${id}`, "1"), FIXTURE_WALLET_ID);

/** Where History stands as the notice next comes or goes: at the start of its animation, halfway and at the end, or
 * nothing when none plays. Read with the animation held at each, so a busy machine that draws no frame of it changes nothing. */
const movement = (page: Page) =>
  page.evaluateHandle(() => {
    const tray = document.querySelector('[data-testid="home-notices"]')!;
    const history = document.querySelector('[data-testid="history-header"]')!;
    const seen: number[] = [];
    const watch = new MutationObserver(() => {
      const moving = tray.getAnimations({ subtree: true });
      if (seen.length > 0 || moving.length === 0) return;
      for (const share of [0, 0.5, 0.9999]) {
        for (const a of moving) {
          a.pause();
          a.currentTime = Number(a.effect!.getComputedTiming().duration) * share;
        }
        seen.push(history.getBoundingClientRect().top);
      }
      for (const a of moving) {
        a.currentTime = 0;
        a.play();
      }
    });
    watch.observe(tray, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-collapsing"] });
    return seen;
  });

test("a long catch-up says on Home and in the sync sheet that it stops when the app is left, to its end", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await settle(page);
  await sync(page, 175_000);
  await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
  await notice(page).waitFor();
  await expect(notice(page)).toBeInViewport({ ratio: 1 });
  await expect(notice(page).locator(".home-join-title")).toHaveText(LINE);
  await expect(notice(page).locator(".home-notice-caption")).toHaveText(WHY);
  await page.getByTestId("hero-sync").tap();
  await expect(page.getByTestId("sync-sheet-keep-open")).toHaveText(`${LINE}. ${WHY}`);
  await sync(page, 40);
  await expect(page.getByTestId("sync-sheet-keep-open")).toBeVisible();
  await expect(notice(page)).toBeVisible();
  await sync(page, 0);
  await expect(page.getByTestId("sync-sheet-keep-open")).toHaveCount(0);
  await expect(notice(page)).toHaveCount(0);
});

test("a short sync, and a long one over within seconds, say nothing", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await settle(page);
  await page.clock.install();
  await sync(page, 4_999);
  await page.clock.runFor(20_000);
  await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
  await expect(notice(page)).toHaveCount(0);
  await sync(page, 0);
  await sync(page, 50_000);
  await page.clock.runFor(4_000);
  await expect(notice(page)).toHaveCount(0);
  await sync(page, 0);
  await page.clock.runFor(20_000);
  await expect(notice(page)).toHaveCount(0);
});

test("a stuck sync has its own notice instead", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await sync(page, 50_000);
  await notice(page).waitFor();
  await sync(page, 50_000, { stuck: true, secondsSinceProgress: 640 });
  await expect(page.getByTestId("sync-stuck-notice")).toBeVisible();
  await expect(notice(page)).toHaveCount(0);
  await page.getByTestId("hero-sync").tap();
  await expect(page.getByTestId("sync-sheet-stuck")).toBeVisible();
  await expect(page.getByTestId("sync-sheet-keep-open")).toHaveCount(0);
});

test("without a connection nothing asks to stay, and with one again it does", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await sync(page, 50_000);
  await notice(page).waitFor();
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await expect(page.getByTestId("hero-sync")).toContainText("No connection");
  await expect(notice(page)).toHaveCount(0);
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await expect(notice(page)).toBeVisible();
});

test("a tablet says it too, below the history", async ({ page }, info) => {
  await page.setViewportSize({ width: 1180, height: 820 });
  await page.goto(fixtureUrl("sync-long-scan", "light", `&device=${os(info.project.name)}`));
  await expect(notice(page)).toContainText(LINE, { timeout: 20_000 });
  await expect(notice(page)).toContainText(WHY);
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await expect(notice(page)).toBeInViewport({ ratio: 1 });
  await sync(page, 0);
  await expect(notice(page)).toHaveCount(0);
});

for (const offer of [false, true])
  test(`History moves smoothly as the notice comes and goes${offer ? ", in the join offer's place" : ""}, and the shortcuts not at all`, async ({ page }, info) => {
    if (!offer) await noOffer(page);
    await openPhone(page, "funded", "light", "", os(info.project.name));
    await page.getByTestId("breakdown-platform").waitFor();
    await settle(page);
    await expect(page.locator(".page-overview .home-join-row:not(.home-notice)")).toHaveCount(offer ? 1 : 0);
    const top = async (id: string) => (await page.getByTestId(id).boundingBox())!.y;
    const shortcuts = await top("shortcut-card");
    const before = await top("history-header");
    const coming = await movement(page);
    await sync(page, 50_000);
    await notice(page).waitFor();
    await settle(page);
    const open = await top("history-header");
    expect(await top("shortcut-card")).toBeCloseTo(shortcuts, 0);
    expect(open - before).toBeGreaterThan(offer ? 0 : 40);
    const [from, between, to] = await coming.jsonValue();
    expect(from, "starts where it stood").toBeCloseTo(before, 0);
    expect(between).toBeGreaterThan(before + 1);
    expect(between).toBeLessThan(open);
    expect(to, "ends where it stays").toBeCloseTo(open, 0);
    const going = await movement(page);
    await sync(page, 0);
    await expect(notice(page)).toHaveCount(0);
    await settle(page);
    expect(await top("history-header")).toBeCloseTo(before, 0);
    // The offer is back in the notice's place at once.
    if (offer) return;
    const [start, half, end] = await going.jsonValue();
    expect(start).toBeCloseTo(open, 0);
    expect(half).toBeLessThan(open - 1);
    expect(half).toBeGreaterThan(before);
    expect(end).toBeCloseTo(before, 0);
  });

for (const narrow of [false, true])
  test(`the notice says all of it in every language${narrow ? ", 320 wide at text size 1.3" : ""}`, async ({ page }, info) => {
    test.slow();
    if (narrow) await page.setViewportSize({ width: 320, height: 640 });
    await openPhone(page, "sync-long-scan", "light", narrow ? "&textScale=1.3" : "", os(info.project.name));
    await notice(page).waitFor();
    for (const lang of LANGS) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      const cut = await notice(page).evaluate((row) => {
        const card = row.getBoundingClientRect();
        return [...row.querySelectorAll<HTMLElement>(".home-join-title, .home-notice-caption")].flatMap((el) => {
          const box = el.getBoundingClientRect();
          const whole = el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 2 && box.top >= card.top && box.bottom <= card.bottom && box.right <= card.right;
          return whole ? [] : [el.textContent];
        });
      });
      expect(cut, lang).toEqual([]);
    }
  });
