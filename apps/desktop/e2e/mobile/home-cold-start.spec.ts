import { expect, test, type Page } from "./base";
import { HERO_FIRST_READ_MS } from "../../src/format/homeBalance";
import { fixtureUrl, pauseSoon } from "../helpers";
import { openPhone, settle } from "./phone";

// A cold start: Home's total and the Dash row show with the Dash balance, whatever Shielded, Platform
// and what is on its way between them still read. A pool read before on this install counts with
// its last figure and a syncing mark until the fresh one replaces it in place; one never read is
// syncing and not in the total. (funded: Dash 30.39, Shielded 1.25, Platform 0.40.)

/** When the Dash row first shows a figure: the hero one frame later. */
async function heroAtDash(page: Page) {
  return page.evaluate(
    () =>
      new Promise<{ text: string; settling: boolean }>((resolve) => {
        const look = () => {
          const core = document.querySelector('[data-testid="breakdown-core"] .breakdown-amount');
          if (!core || !/\d/.test(core.textContent ?? "")) return void requestAnimationFrame(look);
          requestAnimationFrame(() => {
            const hero = document.querySelector('[data-testid="hero-amount"]')!;
            resolve({ text: hero.textContent ?? "", settling: hero.hasAttribute("data-settling") });
          });
        };
        look();
      }),
  );
}

/** Opens `funded` once to learn its wallet and network, then sets what an earlier session kept: in
 * the app's store (the fixture's stand-in), or (`legacy`) where an earlier build kept it, the web
 * view's storage. */
async function seedLastPools(page: Page, last: { shielded?: number; platform?: number }, legacy = false) {
  await openPhone(page, "funded");
  await settle(page);
  // The app keeps this page's own figures as soon as it has read them; the seed goes in after that
  // write, never under it.
  await page.waitForFunction(() => {
    const f = window.__dwFixture!;
    const kept = JSON.parse(localStorage.getItem(`dw-fixture.home-pools:${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`) ?? "null");
    return typeof kept?.shielded === "number" && typeof kept?.platform === "number";
  });
  await page.evaluate(
    ({ last, legacy }) => {
      const f = window.__dwFixture!;
      const where = `${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`;
      localStorage.removeItem(`dw-fixture.home-pools:${where}`);
      localStorage.setItem(legacy ? `dashpay.last-pools:${where}` : `dw-fixture.home-pools:${where}`, JSON.stringify({ shielded: null, platform: null, ...last }));
    },
    { last, legacy },
  );
}

/** Every key of the page's web storage. */
const storageKeys = (page: Page) => page.evaluate(() => Object.keys(localStorage));

const box = async (page: Page, testId: string) => (await page.getByTestId(testId).boundingBox())!;
const historyBox = async (page: Page) => (await page.locator(".page-overview .history-header").first().boundingBox())!;

test("Shielded never read: no row and no label, only room in its slot; the total and the rows with figures show at once, and its row takes the room without moving the cards", async ({ page }) => {
  await openPhone(page, "funded", "light", "&hold=shielded_status");
  const first = await heroAtDash(page);
  expect(first.settling).toBe(false);
  expect(first.text).toMatch(/30\.79/);
  await expect(page.getByTestId("breakdown-platform")).toBeVisible();
  await expect(page.getByTestId("breakdown-shielded")).toHaveCount(0);
  await expect(page.getByTestId("breakdown-shielded-pending")).toHaveCount(0);
  await expect(page.locator('[data-testid="hero-breakdown"] .breakdown-room')).toHaveCount(1);
  await expect(page.getByTestId("hero")).not.toContainText("…");
  const before = { hero: await box(page, "hero-amount"), platform: await box(page, "breakdown-platform"), card: await box(page, "shortcut-card"), history: await historyBox(page) };
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await expect(page.getByTestId("hero-amount")).toHaveText(/32\.04/);
  await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
  await settle(page);
  const after = { hero: await box(page, "hero-amount"), platform: await box(page, "breakdown-platform"), card: await box(page, "shortcut-card"), history: await historyBox(page) };
  expect(after.hero.y).toBe(before.hero.y);
  expect(after.platform.y, "a row already shown stays where it is").toBe(before.platform.y);
  expect(after.card.y).toBe(before.card.y);
  expect(after.history.y).toBe(before.history.y);
});

test("a balance read for the first time keeps the total not final until it is read", async ({ page }) => {
  await openPhone(page, "funded", "light", "&hold=shielded_status");
  const hero = page.getByTestId("hero-amount");
  await expect(hero).toHaveText(/30\.79/);
  await expect(hero).toHaveAttribute("data-provisional", "true");
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await expect(hero).toHaveText(/32\.04/);
  await expect(hero).not.toHaveAttribute("data-provisional");
});

test("balances that read zero give back no room while Home is shown: the band, the action card and History stay put", async ({ page }) => {
  await openPhone(page, "fiat-testnet-dash-only", "light", "&hold=shielded_status&hold=platform_addresses");
  // From here on the Dash balance has its figure and everything under the band is seen.
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/);
  await expect(page.getByTestId("page-home")).not.toHaveAttribute("data-kept-pending");
  await settle(page);
  const before = { band: await box(page, "hero-band"), card: await box(page, "shortcut-card"), history: await historyBox(page) };
  await page.evaluate(() => {
    window.__dwFixture!.release("shielded_status");
    window.__dwFixture!.release("platform_addresses");
  });
  await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-provisional");
  await settle(page);
  const after = { band: await box(page, "hero-band"), card: await box(page, "shortcut-card"), history: await historyBox(page) };
  expect(after.band.height).toBe(before.band.height);
  expect(after.card.y).toBe(before.card.y);
  expect(after.history.y).toBe(before.history.y);
});

test("Shielded read before: its last figure counts, with a syncing mark, and the fresh one replaces it in place", async ({ page }) => {
  await seedLastPools(page, { shielded: 100_000_000, platform: 40_000_000 });
  await openPhone(page, "funded", "light", "&hold=shielded_status");
  const first = await heroAtDash(page);
  expect(first.settling).toBe(false);
  expect(first.text).toMatch(/31\.79/);
  const shielded = page.getByTestId("breakdown-shielded");
  await expect(shielded).toHaveAttribute("data-syncing", "true");
  await expect(shielded).toContainText("1.00");
  await expect(shielded).toContainText("Syncing, balance may change");
  const before = { hero: await box(page, "hero-amount"), band: await box(page, "hero-band"), row: await box(page, "breakdown-shielded") };
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await expect(page.getByTestId("hero-amount")).toHaveText(/32\.04/);
  await expect(shielded).toContainText("1.25");
  await expect(shielded).not.toHaveAttribute("data-syncing");
  const after = { hero: await box(page, "hero-amount"), band: await box(page, "hero-band"), row: await box(page, "breakdown-shielded") };
  expect(after.hero.y).toBe(before.hero.y);
  expect(after.hero.height).toBe(before.hero.height);
  expect(after.band.height).toBe(before.band.height);
  expect(after.row.y).toBe(before.row.y);
  expect(after.row.height).toBe(before.row.height);
});

test("another device moved money since: a total holding a kept figure reads as not final, its row too, and the line says syncing until the fresh read", async ({ page }) => {
  // Kept here: Shielded 2.25. Since then another device unshielded 1.00 to Dash, so the live Dash
  // figure (30.39) already holds it and Shielded is now 1.25: until Shielded reads, the total counts
  // that 1.00 twice.
  await seedLastPools(page, { shielded: 225_000_000, platform: 40_000_000 });
  await openPhone(page, "funded", "light", "&hold=shielded_status");
  const hero = page.getByTestId("hero-amount");
  const shielded = page.getByTestId("breakdown-shielded");
  await expect(hero).toHaveText(/33\.04/);
  await expect(hero).toHaveAttribute("data-provisional", "true");
  await expect(hero).toContainText("syncing");
  await expect(shielded).toHaveAttribute("data-provisional", "true");
  await expect(page.getByTestId("breakdown-core")).not.toHaveAttribute("data-provisional");
  await expect(page.getByTestId("hero-sync")).toHaveText("Syncing");
  const muted = await hero.locator(".amount").evaluate((el) => Number(getComputedStyle(el).opacity));
  expect(muted).toBeLessThan(1);
  const rows = await page.locator('[data-testid="hero-breakdown"] .breakdown-amount').allTextContents();
  expect(rows.map((r) => r.replace(/[^\d.]/g, ""))).toEqual(["30.39", "2.25", "0.40"]);
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await expect(hero).toHaveText(/32\.04/);
  await expect(hero).not.toHaveAttribute("data-provisional");
  await expect(hero).not.toContainText("syncing");
  await expect(shielded).not.toHaveAttribute("data-provisional");
  await expect(page.getByTestId("hero-sync")).toHaveCount(0);
});

test("Shielded and Platform both held: the total is the Dash balance plus their last figures, at once", async ({ page }) => {
  await seedLastPools(page, { shielded: 125_000_000, platform: 40_000_000 });
  await openPhone(page, "funded", "light", "&hold=shielded_status&hold=platform_addresses");
  const first = await heroAtDash(page);
  expect(first.settling).toBe(false);
  expect(first.text).toMatch(/32\.04/);
  await expect(page.getByTestId("breakdown-platform")).toHaveAttribute("data-syncing", "true");
});

test("a Dash balance read still out after HERO_FIRST_READ_MS says unavailable on a phone too, and the late answer still shows", async ({ page }) => {
  await page.clock.install();
  await openPhone(page, "funded", "light", "&hold=balance");
  const hero = page.getByTestId("hero-amount");
  await page.getByTestId("hero").waitFor();
  await pauseSoon(page);
  await expect(hero).toHaveAttribute("data-settling", "");
  await expect(page.getByTestId("hero")).not.toContainText("unavailable");
  await page.clock.runFor(HERO_FIRST_READ_MS + 2_000);
  await expect(hero).toHaveClass(/hero-unknown/);
  await expect(hero).toContainText("Balance unavailable");
  await expect(page.getByTestId("hero").getByRole("img", { name: "Loading" })).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.release("balance"));
  await page.clock.resume();
  await expect(hero).toHaveText(/32\.04/);
});

test("what is on its way between balances is waited for one second at most", async ({ page }) => {
  // The page's clock stands still from its first frame and moves only as the test moves it, so the
  // one-second wait is measured on it whatever the load.
  const start = new Date("2026-06-01T09:00:00Z").getTime();
  await page.clock.install({ time: start });
  await pauseSoon(page);
  await page.goto(fixtureUrl("funded", "light", "&device=ios&hold=incoming_transfers"));
  const hero = page.getByTestId("hero-amount");
  const core = page.getByTestId("breakdown-core");
  let stepped = 0;
  while (!(await core.isVisible()) && stepped < 900) {
    await page.clock.runFor(16);
    stepped += 16;
  }
  await expect(core).toBeVisible();
  expect(stepped, "page time before the Dash row shows").toBeLessThan(900);
  await expect(hero).toHaveAttribute("data-settling", "");
  await page.clock.runFor(1_100);
  await expect(hero).not.toHaveAttribute("data-settling");
  await expect(hero).toHaveText(/32\.04/);
});

test("once every phase with a height is at its target, the sync pill says syncing without a percentage", async ({ page }) => {
  await openPhone(page, "empty-syncing");
  const pill = page.getByTestId("hero-sync");
  await expect(pill).toContainText("%");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.sync = { ...f.world.sync, caughtUp: false, phases: f.world.sync.phases.map((p) => (p.targetHeight ? { ...p, currentHeight: p.targetHeight, done: false } : p)) };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  });
  await expect(pill).toHaveText("Syncing", { timeout: 15_000 });
  await expect(page.getByText(/99\.9/)).toHaveCount(0);
});

test("a Shielded account that cannot be read until a full unlock (or ever, watch-only) has no row while it has no figure", async ({ page }) => {
  for (const scenario of ["shielded-watch-only", "shielded-mixing-only"]) {
    await openPhone(page, scenario);
    await settle(page);
    await expect(page.getByTestId("hero-amount"), scenario).toHaveText(/\d/);
    await expect(page.getByTestId("breakdown-shielded"), scenario).toHaveCount(0);
    if (scenario === "shielded-watch-only") {
      await expect(page.getByTestId("hero-room"), "no room kept for a balance that cannot be read").toHaveCount(0);
      await expect(page.getByTestId("hero-amount"), scenario).not.toHaveAttribute("data-provisional");
    }
  }
});

for (const textScale of ["1", "1.3"])
  test(`an iPhone SE at text size ${textScale}: a balance not read yet has no place in the folded balances, and every balance shown fits`, async ({ page }) => {
    await page.setViewportSize({ width: 375, height: 667 });
    await openPhone(page, "funded", "light", `&textScale=${textScale}&hold=shielded_status`);
    await page.getByTestId("breakdown-platform").waitFor();
    await settle(page);
    await expect(page.getByTestId("breakdown-shielded")).toHaveCount(0);
    const strip = await page.getByTestId("hero-breakdown").evaluate((el) => ({ scroll: el.scrollWidth, client: el.clientWidth }));
    expect(strip.scroll, "every balance on screen").toBeLessThanOrEqual(strip.client);
  });

test("figures an earlier build kept in the web view's storage move to the app's store once, and leave web storage", async ({ page }) => {
  await seedLastPools(page, { shielded: 100_000_000, platform: 40_000_000 }, true);
  await openPhone(page, "funded", "light", "&hold=shielded_status");
  const first = await heroAtDash(page);
  expect(first.text).toMatch(/31\.79/);
  await expect(page.getByTestId("breakdown-shielded")).toContainText("1.00");
  expect((await storageKeys(page)).filter((k) => k.startsWith("dashpay.last-pools:"))).toEqual([]);
  const kept = await page.evaluate(() => {
    const f = window.__dwFixture!;
    return JSON.parse(localStorage.getItem(`dw-fixture.home-pools:${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`) ?? "null");
  });
  expect(kept).toEqual({ shielded: 100_000_000, platform: 40_000_000 });
});

test("the figures are kept in the app's store, never in the web view's storage", async ({ page }) => {
  await openPhone(page, "funded");
  await settle(page);
  await page.getByTestId("breakdown-shielded").waitFor();
  expect((await storageKeys(page)).filter((k) => k.startsWith("dashpay.last-pools:"))).toEqual([]);
});
