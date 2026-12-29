import { expect, test, type Page } from "./base";
import { fixtureUrl, pauseSoon } from "../helpers";
import { openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// Home's first view, every frame from document start, the frames while the total settles included
// (the splash lifts on Home's first mount, so they are on screen): the action card, once it shows,
// never moves, and neither does the band's foot; no held room shows; a balance the wallet already
// knows (a kept figure, zero included) or does not have gets no slot.

type Frame = { band: number; head: number; card: number; cardShown: boolean; pending: number; room: number };

/** Records every frame of Home's band from document start, on this page and after each load. */
async function recordFrames(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __frames: unknown[] };
    w.__frames = [];
    const round = (n: number) => Math.round(n * 10) / 10;
    const tick = () => {
      const band = document.querySelector<HTMLElement>(".page-overview .hero-band");
      const card = document.querySelector<HTMLElement>('[data-testid="shortcut-card"]');
      const sub = document.querySelector<HTMLElement>('[data-testid="hero-sub"]');
      if (band && sub)
        w.__frames.push({
          band: round(band.getBoundingClientRect().height),
          head: round(sub.getBoundingClientRect().bottom - band.getBoundingClientRect().top),
          card: card ? round(card.getBoundingClientRect().top) : -1,
          cardShown: !!card && getComputedStyle(card).visibility === "visible",
          pending: document.querySelectorAll(".page-overview .breakdown-room").length,
          room: document.querySelectorAll('[data-testid="hero-room"]').length,
        });
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

const frames = (page: Page) => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
const clearFrames = (page: Page) => page.evaluate(() => void ((window as unknown as { __frames: Frame[] }).__frames = []));
const distinct = <T,>(values: T[]) => [...new Set(values)];

/** Home shown, settled, and a moment more of frames. */
async function homeSettled(page: Page) {
  await page.getByTestId("hero-amount").waitFor();
  await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling");
  await expect(page.getByTestId("shortcut-card")).toBeVisible();
  await settle(page);
  await page.waitForTimeout(600);
}

/** The kept figures the app wrote on its first view: both zero, or both figures. */
async function keptWritten(page: Page, want: "zeros" | "figures") {
  await page.waitForFunction((want) => {
    const f = window.__dwFixture!;
    const kept = JSON.parse(localStorage.getItem(`dw-fixture.home-pools:${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`) ?? "null");
    if (kept === null) return false;
    return want === "zeros" ? kept.shielded === 0 && kept.platform === 0 : typeof kept.shielded === "number" && typeof kept.platform === "number";
  }, want);
}

/** Every frame with the card on screen has the same card and band; no held room ever shows. */
async function expectStill(page: Page, what: string) {
  const all = await frames(page);
  const shown = all.filter((f) => f.cardShown);
  const settled = shown[shown.length - 1];
  console.log(`FRAMES ${what}: ${all.length} frames, ${shown.length} with the card; card y ${distinct(shown.map((f) => f.card)).join("/")}, band ${distinct(shown.map((f) => f.band)).join("/")}, head ${distinct(all.map((f) => f.head)).join("/")}, all-frame card y ${distinct(all.filter((f) => f.card >= 0).map((f) => f.card)).join("/")}; first frame band ${all[0]?.band} card ${all[0]?.card}${all[0]?.cardShown ? "" : " (unseen)"}`);
  expect(shown.length, `${what}: frames with the card on screen`).toBeGreaterThan(0);
  expect(distinct(shown.map((f) => f.card)), `${what}: the action card's top, every frame it shows`).toEqual([settled.card]);
  expect(distinct(shown.map((f) => f.band)), `${what}: the band's height, every frame the card shows`).toEqual([settled.band]);
  expect(all.filter((f) => f.room > 0), `${what}: held room`).toEqual([]);
  // The total and the line under it are one height from the first frame: a balance not read yet is
  // the total's skeleton, never a taller "Balance unavailable".
  expect(distinct(all.map((f) => f.head)), `${what}: the band's head, every frame`).toEqual([settled.head]);
}

type Case = { what: string; open: (page: Page, extra: string) => Promise<void> };
const phoneUrl = (page: Page, scenario: string, extra: string) => openPhone(page, scenario, "light", extra);
/** Opens `scenario` once so the app keeps its figures, then loads Home again (`again`: extra params). */
const kept = (scenario: string, want: "zeros" | "figures", again = "") => async (page: Page, extra: string) => {
  await phoneUrl(page, scenario, extra);
  await homeSettled(page);
  await keptWritten(page, want);
  await phoneUrl(page, scenario, `${extra}${again}`);
};
const CASES: Case[] = [
  { what: "a funded wallet, first launch", open: (p, x) => phoneUrl(p, "funded", x) },
  { what: "a funded wallet with kept figures", open: kept("funded", "figures") },
  { what: "a failed Platform read, no kept figures", open: (p, x) => phoneUrl(p, "funded", `${x}&fail=platform_addresses:none`) },
  { what: "a failed Platform read with kept figures", open: kept("funded", "figures", "&fail=platform_addresses:none") },
  { what: "a restored wallet", open: (p, x) => phoneUrl(p, "restored-waiting-platform", x) },
  { what: "Shielded inactive", open: (p, x) => phoneUrl(p, "shielded-inactive", x) },
  { what: "a Dash-only wallet, first launch", open: (p, x) => phoneUrl(p, "fiat-testnet-dash-only", x) },
  { what: "a Dash-only wallet with kept zeros", open: kept("fiat-testnet-dash-only", "zeros") },
];

for (const scale of ["1", "1.3"])
  for (const c of CASES)
    test(`text ${scale}: ${c.what}: from the first frame, the card and the band's foot never move once seen`, async ({ page }) => {
      await recordFrames(page);
      await c.open(page, `&textScale=${scale}`);
      await homeSettled(page);
      await expectStill(page, `${c.what} at ${scale}`);
    });

test("a Dash-only wallet with kept zeros draws no row and no skeleton at any frame", async ({ page }) => {
  await recordFrames(page);
  await kept("fiat-testnet-dash-only", "zeros")(page, "");
  await homeSettled(page);
  expect((await frames(page)).filter((f) => f.pending > 0)).toEqual([]);
  await expect(page.getByTestId("hero-breakdown")).toHaveCount(0);
});

test("a wallet created here: its first Home holds no room and nothing moves once seen", async ({ page }) => {
  test.setTimeout(120_000);
  await recordFrames(page);
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-create").tap();
  await enterPin(page, "onboarding-pin", PIN);
  await enterPin(page, "onboarding-pin", PIN);
  await page.getByTestId("onboarding-biometric-no").tap();
  await clearFrames(page);
  await page.getByTestId("onboarding-backup-later").tap();
  await expect(page.getByTestId("onboarding")).toHaveCount(0, { timeout: 15_000 });
  await homeSettled(page);
  expect((await frames(page)).filter((f) => f.pending > 0)).toEqual([]);
  await expectStill(page, "a created wallet");
});

/** Opens Home on a page clock that stands still and moves only as the test steps it; returns the
 * page time stepped until the total shows. */
async function pausedHome(page: Page, scenario: string, extra: string) {
  const start = new Date("2026-06-01T09:00:00Z").getTime();
  await page.clock.install({ time: start });
  await pauseSoon(page);
  await page.goto(fixtureUrl(scenario, "light", `&device=ios${extra}`));
  const amount = page.getByTestId("hero-amount");
  let stepped = 0;
  while (!(await amount.isVisible()) && stepped < 900) {
    await page.clock.runFor(16);
    stepped += 16;
  }
  return stepped;
}

const unseen = ["shortcut-card", "breakdown-core", "breakdown-shielded", "breakdown-platform"];

test("a kept-figures read that never answers hides nothing past the total's one-second wait", async ({ page }) => {
  const stepped = await pausedHome(page, "funded", "&hold=home_pools");
  expect(stepped, "page time before the total shows").toBeLessThan(900);
  await page.clock.runFor(1_100);
  await expect(page.getByTestId("page-home")).not.toHaveAttribute("data-kept-pending");
  for (const id of unseen) await expect(page.getByTestId(id), id).toBeVisible();
  await expect(page.locator(".page-overview .tx-row").first()).toBeVisible();
  await expect(page.getByTestId("breakdown-core")).toContainText("30.39");
});

test("a kept-figures read that answers after that wait: no balance hidden, the figures right", async ({ page }) => {
  await pausedHome(page, "funded", "&hold=home_pools");
  await page.clock.runFor(1_100);
  await expect(page.getByTestId("shortcut-card")).toBeVisible();
  const top = () => page.getByTestId("shortcut-card").evaluate((el) => Math.round(el.getBoundingClientRect().top * 10) / 10);
  const before = await top();
  await page.evaluate(() => window.__dwFixture!.release("home_pools" as never));
  for (let i = 0; i < 20; i++) await page.clock.runFor(100);
  for (const id of unseen) await expect(page.getByTestId(id), id).toBeVisible();
  await expect(page.getByTestId("hero-amount")).toContainText("32.04");
  await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
  await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
  console.log(`LATE kept read: the action card moved ${Math.round(((await top()) - before) * 10) / 10} px`);
});

test("a kept-figures read that never answers hides no held-back line past that wait either", async ({ page }) => {
  await pausedHome(page, "funded", "&hold=home_pools");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0]!;
    w.summary.balances = { ...w.summary.balances!, heldUnfinished: 50_000_000, heldUnvalued: 0 };
    f.hold("home_pools" as never);
    f.emit({ kind: "eventsOverflowed" });
  });
  for (let i = 0; i < 10 && (await page.getByTestId("hero-held").count()) === 0; i++) await page.clock.runFor(16);
  await expect(page.getByTestId("hero-held")).toHaveCount(1);
  await expect(page.getByTestId("page-home")).toHaveAttribute("data-kept-pending");
  await page.clock.runFor(1_100);
  await expect(page.getByTestId("page-home")).not.toHaveAttribute("data-kept-pending");
  await expect(page.getByTestId("hero-held")).toBeVisible();
  await expect(page.getByTestId("hero-held-text")).toContainText("0.50");
  await expect(page.getByTestId("hero-held-text").locator(".glyph")).toHaveCount(1);
});

const unavailable = (page: Page) => page.locator('[data-testid="hero-amount"].hero-unknown');
const heroLoading = (page: Page) => page.getByTestId("hero").getByRole("img", { name: "Loading…" });

test("a Dash balance read that never answers: the total keeps its place five seconds, then says the balance is unavailable", async ({ page }) => {
  const stepped = await pausedHome(page, "funded", "&hold=balance");
  expect(stepped, "page time before the total's place shows").toBeLessThan(900);
  await page.clock.runFor(1_100);
  await expect(page.getByTestId("page-home")).not.toHaveAttribute("data-kept-pending");
  await expect(page.getByTestId("shortcut-card")).toBeVisible();
  await expect(page.getByTestId("hero-amount")).toHaveAttribute("data-settling");
  await expect(heroLoading(page)).toHaveCount(1);
  await page.clock.runFor(4_900 - 1_100 - stepped);
  await expect(unavailable(page)).toHaveCount(0);
  await expect(heroLoading(page)).toHaveCount(1);
  await page.clock.runFor(stepped + 200);
  await expect(unavailable(page)).toBeVisible();
  await expect(unavailable(page)).toContainText("Balance unavailable");
  await expect(heroLoading(page)).toHaveCount(0);
  await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling");
});

test("a Dash balance read that answers after those five seconds shows the balance", async ({ page }) => {
  await pausedHome(page, "funded", "&hold=balance");
  await page.clock.runFor(5_100);
  await expect(unavailable(page)).toBeVisible();
  const top = () => page.getByTestId("shortcut-card").evaluate((el) => Math.round(el.getBoundingClientRect().top * 10) / 10);
  const before = await top();
  await page.evaluate(() => window.__dwFixture!.release("balance" as never));
  for (let i = 0; i < 20; i++) await page.clock.runFor(100);
  await expect(unavailable(page)).toHaveCount(0);
  await expect(page.getByTestId("hero-amount")).toContainText("32.04");
  console.log(`LATE balance read: the action card moved ${Math.round(((await top()) - before) * 10) / 10} px`);
});

test("a Dash balance read that answers within those five seconds never says the balance is unavailable", async ({ page }) => {
  await pausedHome(page, "funded", "&hold=balance");
  await page.clock.runFor(3_000);
  await page.evaluate(() => window.__dwFixture!.release("balance" as never));
  for (let i = 0; i < 40; i++) {
    await page.clock.runFor(100);
    expect(await unavailable(page).count(), `unavailable at step ${i}`).toBe(0);
  }
  await expect(page.getByTestId("hero-amount")).toContainText("32.04");
});
