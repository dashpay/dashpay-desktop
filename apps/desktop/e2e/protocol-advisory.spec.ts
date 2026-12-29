import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { layout, radius } from "../src/styles/tokens.generated";
import { seriousAxeViolations } from "./axe";
import { seedExplainerDismissed } from "./coinjoin";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";

for (const theme of FUNCTIONAL_THEMES) {
  for (const scenario of ["protocol-unknown", "protocol-equal"] as const) {
    test(`${scenario} (${theme}): shows no advisory banner`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl(scenario, theme));
      await expect(page.getByTestId("hero-amount")).toBeVisible();
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("protocol_compatibility"))).toBe(true);
      await expect(page.getByTestId("protocol-advisory-banner")).toHaveCount(0);
      expect(errors).toEqual([]);
    });
  }

  test(`protocol-upgraded (${theme}): shows non-blocking banner, opens releases, axe clean, dismisses for session`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("protocol-upgraded", theme));
    const banner = page.getByTestId("protocol-advisory-banner");
    await expect(banner).toBeVisible();
    await fontsReady(page);

    await expect(page.getByTestId("protocol-advisory-text")).toHaveText("The network has upgraded. Check for an app update.");
    const link = page.getByTestId("protocol-advisory-link");
    await expect(link).toHaveRole("button");
    expect(await seriousAxeViolations(page)).toEqual([]);

    await link.click();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.releasesOpened ?? 0)).toBe(1);
    await expect(page.getByTestId("page-home")).toBeVisible();

    // Non-blocking: wallet actions remain usable while the advisory is shown.
    await expect(page.getByTestId("shortcut-receive")).toBeEnabled();
    await expect(page.getByTestId("shortcut-send")).toBeEnabled();
    await expect(page.getByTestId("shortcut-transfer")).toBeEnabled();
    await page.getByTestId("shortcut-receive").click();
    await expect(page.getByTestId("receive-qr")).toBeVisible();
    await page.getByTestId("sidebar-home").click();
    await expect(banner).toBeVisible();

    // Dismissing hides the banner across route changes for this session, and reload restores it.
    await page.getByTestId("protocol-advisory-dismiss").click();
    await expect(banner).toHaveCount(0);
    await page.getByTestId("sidebar-activity").click();
    await expect(page.getByTestId("tx-list")).toBeVisible();
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("hero-amount")).toBeVisible();
    await expect(banner).toHaveCount(0);

    await page.reload();
    await expect(page.getByTestId("protocol-advisory-banner")).toBeVisible();
    expect(errors).toEqual([]);
  });
}

test("banner appears live when Platform status learns an upgraded version, and surfaces open errors", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1000 });
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("protocol-unknown", "light", "&fail=open_releases_page:none"));
  await expect(page.getByTestId("dashpay-card")).toHaveAttribute("data-state", "join");
  await expect(page.getByTestId("protocol-advisory-banner")).toHaveCount(0);
  const controls = [
    page.getByTestId("history-header").getByRole("button"),
    page.getByTestId("overview-group-0").getByRole("button").first(),
  ];
  for (const control of controls) await expect(control).toBeVisible();
  await fontsReady(page);
  const boxes = () => Promise.all(controls.map((control) => control.boundingBox()));
  const before = await boxes();

  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.protocolCompatibility = { networkVersion: 16, supportedVersion: 15 };
    f.emit({
      kind: "platform",
      network: f.world.launch.network.dirName,
      walletId: f.world.wallets[0].summary.walletId,
      change: { domain: "startup" },
    });
  });

  const banner = page.getByTestId("protocol-advisory-banner");
  await expect(banner).toBeVisible();
  expect(await boxes()).toEqual(before);
  await page.getByTestId("protocol-advisory-link").click();
  await expect(page.getByTestId("protocol-advisory-error")).toHaveRole("alert");
  await expect(page.getByTestId("protocol-advisory-error")).toHaveText("Could not open the releases page.");
  await page.getByTestId("protocol-advisory-dismiss").click();
  await expect(banner).toHaveCount(0);
  expect(await boxes()).toEqual(before);
  expect(errors).toEqual([]);
});

const SIZES = [{ width: 1280, height: 820 }, { width: 920, height: 600 }];

/** A backup reminder that is due: the wallet was funded long before the fixture's clock. */
const seedBackupDue = (page: Page) =>
  page.addInitScript((walletId) => localStorage.setItem("dashwallet.backup-reminders", JSON.stringify({ [walletId]: { fundedAt: 1 } })), FIXTURE_WALLET_ID);

const upgradeNetwork = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.protocolCompatibility = { networkVersion: 16, supportedVersion: 15 };
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } });
  });

/** Home's scroll offset, then History, its Filter and the first payment row. */
const historyBoxes = (page: Page) =>
  Promise.all([
    page.getByTestId("home-scroll").evaluate((el) => el.scrollTop),
    ...[
      page.getByTestId("history-header"),
      page.getByTestId("history-header").getByRole("button"),
      page.getByTestId("overview-group-0").getByRole("button").first(),
    ].map((control) => control.boundingBox()),
  ]);

for (const size of SIZES) {
  test.describe(`Home notices at ${size.width}x${size.height}`, () => {
    test.beforeEach(async ({ page }) => {
      await page.setViewportSize(size);
    });

    test("the protocol advisory, a dropped payment and the backup reminder show without scrolling", async ({ page }) => {
      const errors = trackPageErrors(page);
      await seedBackupDue(page);
      await page.goto(fixtureUrl("dropped-one", "light"));
      await expect(page.getByTestId("dropped-notice")).toBeVisible();
      await upgradeNetwork(page);
      const advisory = page.getByTestId("protocol-advisory-banner");
      const dropped = page.getByTestId("dropped-notice");
      const backup = page.getByTestId("home-backup-reminder");
      for (const notice of [advisory, dropped, backup]) await expect(notice).toBeVisible();
      await fontsReady(page);
      expect(await page.getByTestId("home-scroll").evaluate((el) => el.scrollTop)).toBe(0);
      await expect(advisory).toBeInViewport({ ratio: 1 });
      await expect(dropped).toBeInViewport({ ratio: 1 });
      await expect(backup.getByRole("heading")).toBeInViewport({ ratio: 1 });
      await expect(backup).toHaveCSS("border-top-left-radius", `${radius.card}px`);
      await expect(backup).toHaveCSS("padding-top", `${layout.cardPadding}px`);
      expect(errors).toEqual([]);
    });

    test("History, Filter and the first payment row stay put as notices come and go", async ({ page }) => {
      const errors = trackPageErrors(page);
      await seedBackupDue(page);
      await page.goto(fixtureUrl("dropped-one", "light"));
      await expect(page.getByTestId("dropped-notice")).toBeVisible();
      await expect(page.getByTestId("home-backup-reminder")).toBeVisible();
      await fontsReady(page);
      const before = await historyBoxes(page);
      expect(before).toEqual([0, expect.anything(), expect.anything(), expect.anything()]);

      await upgradeNetwork(page);
      await expect(page.getByTestId("protocol-advisory-banner")).toBeVisible();
      expect(await historyBoxes(page)).toEqual(before);
      for (const [dismiss, notice] of [
        ["protocol-advisory-dismiss", "protocol-advisory-banner"],
        ["dropped-notice-dismiss", "dropped-notice"],
        ["home-backup-reminder-dismiss", "home-backup-reminder"],
      ]) {
        await page.getByTestId(dismiss).click();
        await expect(page.getByTestId(notice)).toHaveCount(0);
        expect(await historyBoxes(page)).toEqual(before);
      }
      expect(errors).toEqual([]);
    });

    test("a payment row focused under the notices scrolls clear of them", async ({ page }) => {
      const errors = trackPageErrors(page);
      await seedBackupDue(page);
      await page.goto(fixtureUrl("dropped-one", "light"));
      await expect(page.getByTestId("home-backup-reminder")).toBeVisible();
      await upgradeNetwork(page);
      await expect(page.getByTestId("protocol-advisory-banner")).toBeVisible();
      await fontsReady(page);
      const row = page.getByTestId("overview-group-1").getByRole("button").first();
      await row.focus();
      await expect(row).toBeFocused();
      const [rowBox, trayBox] = await Promise.all([row.boundingBox(), page.getByTestId("home-notices").boundingBox()]);
      expect(rowBox!.y + rowBox!.height).toBeLessThanOrEqual(trayBox!.y);
      expect(errors).toEqual([]);
    });
  });
}

const inHomeScroll = (page: Page, testId: string) =>
  page.getByTestId(testId).evaluate((el) => {
    const r = el.getBoundingClientRect();
    const s = document.querySelector('[data-testid="home-scroll"]')!.getBoundingClientRect();
    return r.bottom > s.top && r.top < s.bottom;
  });

for (const { scrollTop, heroInView, focused } of [
  { scrollTop: 40, heroInView: true, focused: "hero-amount" },
  { scrollTop: 120, heroInView: false, focused: "shortcut-receive" },
]) {
  test(`dismissing the advisory with History scrolled ${scrollTop}px leaves it where it is and focuses the visible ${focused}`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("protocol-upgraded", "light"));
    await expect(page.getByTestId("protocol-advisory-banner")).toBeVisible();
    await fontsReady(page);
    await page.getByTestId("home-scroll").evaluate((el, top) => { el.scrollTop = top; }, scrollTop);
    const scrolled = await historyBoxes(page);
    expect(scrolled[0]).toBe(scrollTop);
    expect(await inHomeScroll(page, "hero-amount")).toBe(heroInView);
    expect(await inHomeScroll(page, focused)).toBe(true);
    await page.getByTestId("protocol-advisory-dismiss").click();
    await expect(page.getByTestId("protocol-advisory-banner")).toHaveCount(0);
    await expect(page.getByTestId(focused)).toBeFocused();
    expect(await historyBoxes(page)).toEqual(scrolled);
    expect(errors).toEqual([]);
  });
}

test("the wheel over notices that cannot scroll scrolls the history", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("protocol-upgraded", "light"));
  const banner = page.getByTestId("protocol-advisory-banner");
  await expect(banner).toBeVisible();
  const box = (await banner.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, 200);
  await expect.poll(() => page.getByTestId("home-scroll").evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
  await expect(banner).toBeInViewport({ ratio: 1 });
  expect(errors).toEqual([]);
});

test("Home's document never scrolls, whatever the history and notices hold", async ({ page }) => {
  const errors = trackPageErrors(page);
  await seedExplainerDismissed(page);
  for (const scenario of ["recovery-checking", "dropped-one", "coinjoin-mixing"]) {
    await page.goto(fixtureUrl(scenario, "light"));
    await expect(page.getByTestId("home-notices").locator("> *").first()).toBeVisible();
    await expect(page.getByTestId("overview-group-0")).toBeVisible();
    await fontsReady(page);
    expect(await page.evaluate(() => document.documentElement.scrollHeight - innerHeight)).toBeLessThanOrEqual(0);
  }
  expect(errors).toEqual([]);
});

test("History stays put when mixing stops with nothing left to mix, so the Mixing tile goes", async ({ page }) => {
  const errors = trackPageErrors(page);
  await seedExplainerDismissed(page);
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await expect(page.getByTestId("coinjoin-card")).toHaveAttribute("data-state", "mixing");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const rounds = f.world.coinjoin.settings.rounds;
    for (const u of f.world.wallets[0].coins) if (u.coinjoinDenominated) u.coinjoinRounds = rounds;
    f.emit({ kind: "eventsOverflowed" });
  });
  await expect(page.getByTestId("breakdown-mixed")).toContainText("0.30");
  await expect(page.getByTestId("breakdown-mixing")).toBeVisible();
  await fontsReady(page);
  const mixing = await historyBoxes(page);
  await page.getByTestId("coinjoin-card-action").click();
  await page.getByTestId("coinjoin-stop-confirm").click();
  await expect(page.getByTestId("coinjoin-card")).toHaveCount(0);
  await expect(page.getByTestId("breakdown-mixing")).toHaveCount(0);
  await expect(page.getByTestId("breakdown-mixed")).toBeVisible();
  expect(await historyBoxes(page)).toEqual(mixing);
  expect(errors).toEqual([]);
});

test("History stays put when mixing finishes while Home is open, though the Mixing tile goes", async ({ page }) => {
  const errors = trackPageErrors(page);
  await seedExplainerDismissed(page);
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await expect(page.getByTestId("coinjoin-card")).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("breakdown-mixing")).toBeVisible();
  await fontsReady(page);
  const mixing = await historyBoxes(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const { coinjoin } = f.world;
    const main = f.world.wallets[0];
    for (const u of main.coins) if (u.coinjoinDenominated) u.coinjoinRounds = coinjoin.settings.rounds;
    coinjoin.settings = { ...coinjoin.settings, targetAmountDash: 2 };
    Object.assign(coinjoin.mixers[main.summary.walletId], {
      status: { kind: "notEnoughFunds" },
      progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
      sessions: [],
      queueSize: 0,
    });
    f.emit({ kind: "eventsOverflowed" });
  });
  await expect(page.getByTestId("coinjoin-card")).toHaveAttribute("data-state", "finished");
  await expect(page.getByTestId("breakdown-mixing")).toHaveCount(0);
  await expect(page.getByTestId("breakdown-mixed")).toBeVisible();
  expect(await historyBoxes(page)).toEqual(mixing);
  expect(errors).toEqual([]);
});

test("an idle wallet with only Mixed coins keeps no room for Resume mixing under the strip", async ({ page }) => {
  const errors = trackPageErrors(page);
  await seedExplainerDismissed(page);
  await page.goto(fixtureUrl("coinjoin-restarted", "light"));
  await expect(page.getByTestId("breakdown-mixing-resume")).toBeVisible();
  await fontsReady(page);
  const header = page.getByTestId("history-header");
  const withResume = (await header.boundingBox())!.y;
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const rounds = f.world.coinjoin.settings.rounds;
    for (const u of f.world.wallets[0].coins) if (u.coinjoinDenominated) u.coinjoinRounds = rounds;
    f.emit({ kind: "eventsOverflowed" });
  });
  await expect(page.getByTestId("breakdown-mixing")).toHaveCount(0);
  await expect(page.getByTestId("breakdown-mixed")).toBeVisible();
  const strip = page.getByTestId("hero-breakdown");
  await expect(strip).not.toHaveAttribute("data-action-row");
  await expect(strip).toHaveCSS("padding-bottom", "0px");
  expect((await header.boundingBox())!.y).toBeLessThan(withResume);
  expect(errors).toEqual([]);
});

test("the CoinJoin and unfinished-transfer cards sit with the notices, so History stays put as they change", async ({ page }) => {
  const errors = trackPageErrors(page);
  await seedExplainerDismissed(page);
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  const coinjoin = page.getByTestId("coinjoin-card");
  await expect(coinjoin).toHaveAttribute("data-state", "mixing");
  await fontsReady(page);
  const mixing = await historyBoxes(page);
  const stop = page.getByTestId("coinjoin-card-action");
  await stop.click();
  await expect(page.getByTestId("coinjoin-stop-sheet")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("coinjoin-stop-sheet")).toHaveCount(0);
  await expect(stop).toBeFocused();
  expect(await historyBoxes(page)).toEqual(mixing);
  await stop.click();
  await page.getByTestId("coinjoin-stop-confirm").click();
  await expect(coinjoin).toHaveCount(0);
  expect(await historyBoxes(page)).toEqual(mixing);

  await page.goto(fixtureUrl("paddr-fund-proof-waiting", "light"));
  await expect(page.getByTestId("breakdown-platform").locator(".breakdown-subtitle")).toHaveText(/pending$/);
  await fontsReady(page);
  const one = await historyBoxes(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.pendingShields = [{ txid: "c0ffee00".repeat(8), duffs: 50_000_000, proved: false, consumptionUnknown: false }];
    f.emit({ kind: "eventsOverflowed" });
  });
  await expect(page.getByTestId("breakdown-shielded").locator(".breakdown-subtitle")).toHaveText(/pending$/);
  expect(await historyBoxes(page)).toEqual(one);
  expect(errors).toEqual([]);
});
