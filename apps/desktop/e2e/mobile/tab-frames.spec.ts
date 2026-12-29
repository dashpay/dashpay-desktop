import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";

// A tab never shows an empty screen while its page's code loads: on a slow phone the tab pages'
// chunks arrive late (here 1.5 s), and every frame meanwhile draws the page's skeleton or the page.

const TAB_CHUNK = /\/assets\/(Overview|Transactions|More|ContactsPage|JoinDashPay)-[^/]+\.js$/;

async function recordFrames(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __frames: boolean[]; __recording: boolean };
    w.__frames = [];
    w.__recording = true;
    const drawn = () => {
      const page = document.querySelector<HTMLElement>('.app-page > main, [data-testid="page-skeleton"], [data-testid="page-more"]');
      return !!page && page.getBoundingClientRect().height > 120 && page.querySelector("*") !== null;
    };
    const tick = () => {
      if (!w.__recording) return;
      w.__frames.push(drawn());
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

async function emptyRun(page: Page): Promise<number> {
  const frames = await page.evaluate(() => {
    const w = window as unknown as { __frames: boolean[]; __recording: boolean };
    w.__recording = false;
    return w.__frames;
  });
  let run = 0;
  let longest = 0;
  for (const f of frames) {
    run = f ? 0 : run + 1;
    longest = Math.max(longest, run);
  }
  return longest;
}

test("a tab draws its frame at once while its page loads slowly", async ({ page }) => {
  await page.route(TAB_CHUNK, async (route) => {
    await new Promise((r) => setTimeout(r, 1500));
    await route.continue();
  });
  await openPhone(page, "funded");
  for (const name of ["more", "activity", "contacts", "home"] as const) {
    await recordFrames(page);
    await page.getByTestId(`tab-${name}`).tap();
    await page.waitForTimeout(400);
    expect(await emptyRun(page), `empty frames after tapping ${name}`).toBeLessThanOrEqual(1);
  }
  await expect(page.getByTestId("page-skeleton")).toHaveCount(0, { timeout: 10_000 });
});

test("a sheet whose code arrives late still gives focus back to the row that opened it", async ({ page }) => {
  await page.route(/\/assets\/TxDetailSheet-[^/]+\.js$/, async (route) => {
    await new Promise((r) => setTimeout(r, 1200));
    await route.continue();
  });
  await openPhone(page, "funded");
  await page.getByTestId("tab-activity").tap();
  const row = page.locator("[data-txid]").first();
  await row.waitFor();
  await row.focus();
  await page.keyboard.press("Enter");
  await page.getByTestId("tx-detail-facts").waitFor({ timeout: 10_000 });
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("tx-detail")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => document.activeElement?.closest("[data-txid]") !== null)).toBe(true);
});

test("each tab's skeleton is shaped like its page: Home's band and shortcuts, Activity's days, DashPay's people, More's rows", async ({ page }) => {
  await page.route(TAB_CHUNK, () => undefined);
  await openPhone(page, "fiat-contacts", process.env.DW_SKELETON_THEME === "dark" ? "dark" : "light", "&safeTop=47&safeBottom=34");
  const skeleton = page.getByTestId("page-skeleton");
  const shapes = { home: "home", activity: "activity", contacts: "contacts", more: "more" } as const;
  for (const name of ["home", "activity", "contacts", "more"] as const) {
    if (name !== "home") await page.getByTestId(`tab-${name}`).tap();
    await expect(skeleton).toHaveAttribute("data-shape", shapes[name]);
    if (name === "home") {
      const hero = (await page.getByTestId("page-skeleton-hero").boundingBox())!;
      expect(hero.width).toBe(page.viewportSize()!.width);
    }
    if (process.env.DW_SKELETON_SHOTS) await page.screenshot({ path: `${process.env.DW_SKELETON_SHOTS}/skeleton-${name}.png` });
  }
});
