import type { SyncStatus } from "../../src/api/generated/types";
import { FIXTURE_WALLET_ID } from "../../src/fixture/scenarios";
import { fixtureUrl } from "../helpers";
import { expectLanguagesFit } from "../languageFit";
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

/** Where History stands in every frame until `ms` after the call. */
const record = (page: Page, ms: number) =>
  page.evaluateHandle((ms) => {
    const tops: number[] = [];
    const history = document.querySelector('[data-testid="history-header"]')!;
    const end = performance.now() + ms;
    const done = new Promise<number[]>((resolve) => {
      const frame = () => {
        tops.push(history.getBoundingClientRect().top);
        if (performance.now() < end) requestAnimationFrame(frame);
        else resolve(tops);
      };
      requestAnimationFrame(frame);
    });
    return { done };
  }, ms);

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
    await settle(page);
    await expect(page.locator(".page-overview .home-join-row:not(.home-notice)")).toHaveCount(offer ? 1 : 0);
    await page.getByTestId("breakdown-platform").waitFor();
    await settle(page);
    const shortcuts = await page.getByTestId("shortcut-card").boundingBox();
    const watch = async (act: () => Promise<unknown>, ms: number) => {
      const recorded = await record(page, ms);
      await act();
      return recorded.evaluate((r) => r.done);
    };
    const start = async () => (await page.getByTestId("history-header").boundingBox())!.y;
    const before = await start();
    const coming = await watch(() => sync(page, 50_000), 6_500);
    await expect(notice(page)).toBeVisible();
    await settle(page);
    const open = await start();
    expect(await page.getByTestId("shortcut-card").boundingBox()).toEqual(shortcuts);
    expect(open - before).toBeGreaterThan(offer ? 0 : 40);
    // Never back up, never below where it ends, and with frames between.
    for (let i = 1; i < coming.length; i++) expect(coming[i]).toBeGreaterThanOrEqual(coming[i - 1] - 0.5);
    expect(coming[0]).toBeCloseTo(before, 0);
    expect(Math.max(...coming)).toBeLessThanOrEqual(open + 0.5);
    if (!offer) expect(coming.some((y) => y > before + 2 && y < open - 2)).toBe(true);
    const going = await watch(() => sync(page, 0), 1_000);
    await expect(notice(page)).toHaveCount(0);
    await settle(page);
    expect(await start()).toBeCloseTo(before, 0);
    if (!offer) expect(going.some((y) => y > before + 2 && y < open - 2)).toBe(true);
  });

for (const narrow of [false, true])
  test(`the notice holds every language's text${narrow ? ", 320 wide at text size 1.3" : ""}`, async ({ page }, info) => {
    test.slow();
    if (narrow) await page.setViewportSize({ width: 320, height: 640 });
    await openPhone(page, "sync-long-scan", "light", narrow ? "&textScale=1.3" : "", os(info.project.name));
    await notice(page).waitFor();
    await settle(page);
    await expectLanguagesFit(page);
  });
