import { expect, test, type Page } from "./base";
import { fixtureUrl } from "../helpers";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { fromMore, leaveAndReturn, openPhone, tab, tapPin } from "./phone";

// An unlock lands on a Home already drawn: the lock screen stays as it was, its dots full and its
// controls off, while the wallet's views mount under it unseen; it goes in one frame once Home shows
// its figures, or after 1.5 s with whatever is drawn by then. A lock meanwhile closes it all as before.

type Frame = { t: number; lock: boolean; inert: boolean; dots: string | null; chrome: boolean; veiled: boolean | null; loading: boolean; figures: boolean; home: boolean; activity: boolean; under: boolean; look: string | null };

/** From the page's start, each animation frame that differs from the one before. */
async function recordFrames(page: Page) {
  await page.addInitScript(() => {
    const frames: unknown[] = [];
    (window as unknown as { __frames: unknown[] }).__frames = frames;
    let last = "";
    const look = () => {
      const lock = document.querySelector('[data-testid="lock-screen"]');
      const chrome = document.querySelector<HTMLElement>(".app-chrome");
      const amount = document.querySelector('[data-testid="hero-amount"]');
      const frame = {
        lock: !!lock,
        inert: !!lock?.closest("[inert]"),
        dots: lock?.querySelector('[data-testid="lock-pin-dots"]')?.getAttribute("data-count") ?? null,
        // Where the lock screen's parts are: the title, the dots, the quick row and the pad.
        look: lock ? ["h1", '[data-testid="lock-pin-dots"]', '[data-testid="lock-quick"]', '[data-testid="lock-pin-keys"]'].map((sel) => { const r = lock.querySelector(sel)?.getBoundingClientRect(); return r ? `${Math.round(r.top)}` : "-"; }).join(",") : null,
        chrome: !!chrome,
        veiled: chrome ? !!chrome.closest("[inert]") && chrome.getAttribute("aria-hidden") === "true" && getComputedStyle(chrome).visibility === "hidden" : null,
        loading: !!document.querySelector('[data-testid="wallets-loading"], [data-testid="page-skeleton"], .hero-skeleton, [data-testid="history-loading"]'),
        figures: !!amount && /\d/.test(amount.textContent ?? "") && !amount.querySelector(".hero-skeleton"),
        home: !!document.querySelector('[data-testid="page-home"]'),
        activity: !!document.querySelector('[data-testid="page-activity"], [data-testid="page-more"]'),
        // A sheet or dialog of the wallet's that could take focus or be read out under the lock screen.
        under: !!lock && ([...document.querySelectorAll('[aria-modal="true"], [role="dialog"]')].some((e) => !e.closest('[data-testid="lock-screen"], [inert], [aria-hidden="true"]')) || !!document.activeElement?.closest(".app-chrome, .sheet-layer, .sheet")),
      };
      const key = JSON.stringify(frame);
      if (key !== last) frames.push({ t: performance.now(), ...frame });
      last = key;
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
}

const frames = (page: Page) => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);

/** The frames from the first that shows the lock screen, once the recorder has its last one: the lock
 * screen gone (`gone`), or gone with the page that came up drawn (`drawn`). */
async function sinceLock(page: Page, until: "drawn" | "gone" = "drawn") {
  await page.waitForFunction((until) => {
    const last = (window as unknown as { __frames: Frame[] }).__frames.at(-1);
    return !!last && !last.lock && (until === "gone" || last.figures || last.activity);
  }, until);
  const all = await frames(page);
  const first = all.findIndex((f) => f.lock);
  expect(first, "a frame with the lock screen").toBeGreaterThanOrEqual(0);
  return all.slice(first);
}

/** No frame after the lock screen shows the wallet's loading states or Home without its figures,
 * and whatever of the wallet is mounted under the lock screen is unseen and unreachable. */
function expectStraightToHome(seen: Frame[], page: "home" | "activity" = "home") {
  for (const f of seen) {
    expect(f.under, `a sheet or focus of the wallet's under the lock screen at ${Math.round(f.t)} ms`).toBe(false);
    if (f.lock) expect(f.chrome ? f.veiled : true, `wallet under the lock screen at ${Math.round(f.t)} ms`).toBe(true);
    else if (f.chrome) {
      expect(f.loading, `a loading state at ${Math.round(f.t)} ms`).toBe(false);
      if (page === "home") expect(f.home && f.figures, `Home without its figures at ${Math.round(f.t)} ms`).toBe(true);
      else expect(f.activity, `Activity at ${Math.round(f.t)} ms`).toBe(true);
    }
  }
  const gone = seen.findIndex((f) => !f.lock);
  expect(gone, "the lock screen went").toBeGreaterThan(0);
  expect(seen.slice(gone).some((f) => f.lock), "the lock screen never comes back").toBe(false);
}

const homeShown = (page: Page) => expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });

for (const delay of ["0", "150"])
  test(`a PIN unlock (engine ${delay} ms a call) goes from the full dots straight to Home with its figures`, async ({ page }) => {
    await recordFrames(page);
    await openPhone(page, "locked", "light", `&unlock=pin-nobio&prompt=cancel&delay=${delay}`);
    await expect(page.locator(".app-chrome")).toHaveCount(0);
    await tapPin(page, "lock-pin");
    await homeShown(page);
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    const seen = await sinceLock(page);
    expectStraightToHome(seen);
    const afterSix = seen.slice(seen.findIndex((f) => f.dots === "6")).filter((f) => f.lock);
    expect(afterSix.map((f) => f.dots), "the dots stay full from the last digit").toEqual(afterSix.map(() => "6"));
    expect(new Set(afterSix.map((f) => f.look)).size, "the lock screen keeps its look until it goes").toBe(1);
  });

for (const [name, extra, act] of [
  ["Face ID on a PIN wallet", "&unlock=pin&prompt=ok", null],
  ["the phone's lock", "&unlock=device&prompt=ok", null],
  ["Face ID on a passphrase wallet", "&unlock=biometric&prompt=ok", null],
  ["a typed passphrase", "&unlock=passphrase&prompt=cancel", "type"],
] as const)
  test(`${name}: the unlock goes straight to Home with its figures`, async ({ page }) => {
    await recordFrames(page);
    await openPhone(page, "locked", "light", `${extra}&delay=100`);
    if (act === "type") {
      await page.getByTestId("lock-field").tap();
      await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
      await page.getByTestId("lock-submit").tap();
    }
    await homeShown(page);
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    expectStraightToHome(await sinceLock(page));
  });

test("back from the background to a locked Activity: the unlock goes straight to Activity, never Loading wallet", async ({ page }) => {
  await recordFrames(page);
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel&delay=100");
  await page.getByTestId("page-home").waitFor();
  await tab(page, "activity");
  await page.getByTestId("page-activity").waitFor();
  for (let i = 0; i < 40 && !(await page.getByTestId("lock-screen").count()); i++) {
    await page.evaluate(() => window.__dwFixture?.shellCommand({ kind: "lock" }));
    await page.waitForTimeout(250);
  }
  await leaveAndReturn(page);
  await tapPin(page, "lock-pin");
  await expect(page.getByTestId("page-activity")).toBeVisible({ timeout: 10_000 });
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  expectStraightToHome(await sinceLock(page), "activity");
});

test("the gate opening before the unlock's answer still lands straight on Home, and the late answer brings nothing back", async ({ page }) => {
  await recordFrames(page);
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel&hold=unlock");
  await tapPin(page, "lock-pin");
  await homeShown(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.release("unlock"));
  await page.waitForTimeout(800);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  expectStraightToHome(await sinceLock(page));
});

test("a transaction's details open at the lock wait under the lock screen, and open once it has gone", async ({ page }) => {
  await recordFrames(page);
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel&delay=150");
  await page.getByTestId("page-home").waitFor();
  await tab(page, "activity");
  await page.locator("[data-txid]").first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  for (let i = 0; i < 40 && !(await page.getByTestId("lock-screen").count()); i++) {
    await page.evaluate(() => window.__dwFixture?.shellCommand({ kind: "lock" }));
    await page.waitForTimeout(250);
  }
  await leaveAndReturn(page);
  await tapPin(page, "lock-pin");
  await expect(page.getByTestId("tx-detail-facts")).toBeVisible({ timeout: 10_000 });
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  const seen = await sinceLock(page, "gone");
  for (const f of seen) expect(f.under, `under the lock screen at ${Math.round(f.t)} ms`).toBe(false);
});

test("an unlock's late answer after the wallet locked again leaves the fresh lock screen's pad live", async ({ page }) => {
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel&hold=unlock");
  await tapPin(page, "lock-pin");
  await homeShown(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-pin-key-1").waitFor();
  await page.evaluate(() => window.__dwFixture!.release("unlock"));
  await page.waitForTimeout(150);
  const now = await page.getByTestId("lock-screen").evaluate((lock) => ({ inert: !!lock.closest("[inert]"), dots: lock.querySelector('[data-testid="lock-pin-dots"]')!.getAttribute("data-count") }));
  expect(now).toEqual({ inert: false, dots: "0" });
  await tapPin(page, "lock-pin");
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 3_000 });
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
});

test("an unlock with More open over Home lands on More as soon as the wallet is read", async ({ page }) => {
  await recordFrames(page);
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel&delay=100");
  await homeShown(page);
  await tab(page, "more");
  await page.getByTestId("page-more").waitFor();
  for (let i = 0; i < 40 && !(await page.getByTestId("lock-screen").count()); i++) {
    await page.evaluate(() => window.__dwFixture?.shellCommand({ kind: "lock" }));
    await page.waitForTimeout(250);
  }
  await leaveAndReturn(page);
  await tapPin(page, "lock-pin");
  await expect(page.getByTestId("page-more")).toBeVisible({ timeout: 10_000 });
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  const seen = await sinceLock(page);
  const covered = seen.find((f) => f.lock && f.inert)!;
  const lifted = seen.find((f) => !f.lock)!;
  expect(lifted.t - covered.t, "the lock screen went before its 1.5 s").toBeLessThan(1_000);
});

test("a history that is read after the balance keeps the lock screen up until it is in", async ({ page }) => {
  await recordFrames(page);
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel&hold=history_page");
  await tapPin(page, "lock-pin");
  await page.locator(".app-chrome").waitFor({ state: "attached" });
  // Home's figures are in (under the lock screen) while its history is still out.
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/);
  await page.evaluate(() => window.__dwFixture!.release("history_page"));
  await homeShown(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  expectStraightToHome(await sinceLock(page));
});

test("under the lock screen after an unlock, nothing of the wallet is seen, reachable, typed into or read out", async ({ page }) => {
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel&hold=list_wallets");
  await tapPin(page, "lock-pin");
  await page.locator(".app-chrome").waitFor({ state: "attached" });
  const unlocks = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c.startsWith("unlock") || c.includes("pin")).length);
  const before = await unlocks();
  const under = await page.evaluate(() => {
    const chrome = document.querySelector<HTMLElement>(".app-chrome")!;
    const layer = document.querySelector<HTMLElement>(".sheet-layer")!;
    const lock = document.querySelector<HTMLElement>('[data-testid="lock-screen"]')!;
    return {
      chrome: [chrome.hasAttribute("inert"), chrome.getAttribute("aria-hidden"), getComputedStyle(chrome).visibility],
      layer: [layer.hasAttribute("inert"), layer.getAttribute("aria-hidden"), getComputedStyle(layer).visibility],
      lockInert: !!lock.closest("[inert]"),
      dots: lock.querySelector('[data-testid="lock-pin-dots"]')!.getAttribute("data-count"),
    };
  });
  expect(under).toEqual({ chrome: [true, "true", "hidden"], layer: [true, "true", "hidden"], lockInert: true, dots: "6" });
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  expect(await page.evaluate(() => !!document.activeElement?.closest(".app-chrome, .sheet-layer, [data-testid=lock-screen]"))).toBe(false);
  await page.keyboard.type("123");
  await page.getByTestId("lock-pin-key-1").click({ force: true });
  expect(await page.getByTestId("lock-pin-dots").getAttribute("data-count")).toBe("6");
  expect(await unlocks()).toBe(before);
  // The tree as Playwright reads it, inert parts included: still nothing of the wallet.
  const tree = await page.locator("body").ariaSnapshot();
  expect(tree).not.toMatch(/Home|Activity|Loading wallet|32\.04/);
});

test("a lock while the wallet is drawn under the lock screen closes it all, and the lock screen starts over", async ({ page }) => {
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel&hold=list_wallets");
  await tapPin(page, "lock-pin");
  await page.locator(".app-chrome").waitFor({ state: "attached" });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.locator(".app-chrome")).toHaveCount(0);
  await expect(page.getByTestId("lock-screen")).not.toHaveAttribute("inert");
  await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "0");
  await expect(page.getByTestId("lock-pin-key-1")).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.release("list_wallets"));
  await tapPin(page, "lock-pin");
  await homeShown(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
});

test("a Home whose figures are late shows as it is after 1.5 s: the lock screen never waits longer", async ({ page }) => {
  await recordFrames(page);
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel&hold=balance");
  await tapPin(page, "lock-pin");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 5_000 });
  const seen = await sinceLock(page, "gone");
  const covered = seen.find((f) => f.lock && f.inert)!;
  const lifted = seen.find((f) => !f.lock)!;
  // The 1.5 s run from the unlock's answer, a little before the first frame drawn covered.
  expect(lifted.t - covered.t).toBeGreaterThan(1_000);
  expect(lifted.t - covered.t).toBeLessThan(1_900);
  expect(lifted.loading, "today's loading state shows").toBe(true);
  await page.evaluate(() => window.__dwFixture!.release("balance"));
  await homeShown(page);
});

/** Makes the wallet sync for `ms`: its scan behind (`scan`), or the chain's phases behind with a known
 * percentage (`percent`); then puts the world back. */
async function syncFor(page: Page, kind: "scan" | "percent", ms: number) {
  await page.evaluate(
    ({ kind, ms }) => {
      const f = window.__dwFixture!;
      const net = f.world.launch.network.dirName;
      const height = f.world.wallets[0].scanHeight;
      const sync = f.world.sync;
      if (kind === "scan") f.world.wallets[0].scanHeight = 1;
      else f.world.sync = { ...sync, caughtUp: false, phases: sync.phases.map((p) => (p.targetHeight ? { ...p, currentHeight: Math.max(0, p.targetHeight - 500), done: false } : p)) };
      f.emit({ kind: "sync", network: net, status: f.world.sync });
      setTimeout(() => {
        f.world.wallets[0].scanHeight = height;
        f.world.sync = sync;
        f.emit({ kind: "sync", network: net, status: f.world.sync });
      }, ms);
    },
    { kind, ms },
  );
}

/** For `ms`, each frame's chip and History header: the chip's form and the capsule's size, and whether
 * the header says a percentage. */
async function watchChip(page: Page, ms: number) {
  await page.evaluate((ms) => {
    const seen: string[] = [];
    (window as unknown as { __chip: string[] }).__chip = seen;
    const t0 = performance.now();
    const look = () => {
      const pill = document.querySelector('[data-testid="hero-sync"]');
      const cap = document.querySelector('[data-testid="hero-capsule"]')?.getBoundingClientRect();
      const header = document.querySelector<HTMLElement>(".history-syncing");
      const said = !!header && getComputedStyle(header).display !== "none" && header.getClientRects().length > 0;
      seen.push(`${pill ? "pill" : "-"} ${cap ? `${Math.round(cap.width)}x${Math.round(cap.height)}` : "none"} ${said ? "header" : "-"}`);
      if (performance.now() - t0 < ms) requestAnimationFrame(look);
      else seen.push("end");
    };
    look();
  }, ms);
}

for (const kind of ["scan", "percent"] as const)
  for (const lang of ["en", "ar"] as const)
    test(`a sync (${kind}) that is over within half a second leaves the network chip and the History header as they were (${lang}, chosen after start)`, async ({ page }) => {
      await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel");
      await homeShown(page);
      if (lang !== "en") {
        await fromMore(page, "settings-general");
        await page.getByTestId("settings-language-row").tap();
        await page.getByTestId(`settings-language-${lang}`).tap();
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await page.keyboard.press("Escape");
        await tab(page, "home");
        await homeShown(page);
      }
      await expect(page.getByTestId("hero-sync")).toHaveCount(0);
      const box = (await page.getByTestId("hero-capsule").boundingBox())!;
      await watchChip(page, 1_500);
      await syncFor(page, kind, 400);
      await page.waitForFunction(() => (window as unknown as { __chip: string[] }).__chip.at(-1) === "end");
      const chip = await page.evaluate(() => (window as unknown as { __chip: string[] }).__chip.slice(0, -1));
      expect(new Set(chip)).toEqual(new Set([`- ${Math.round(box.width)}x${Math.round(box.height)} -`]));
    });

test("a sync that goes on shows the chip's syncing form after about a second", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel");
  await homeShown(page);
  const started = await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.wallets[0].scanHeight = 1;
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
    return performance.now();
  });
  await page.getByTestId("hero-sync").waitFor();
  const shown = await page.evaluate(() => performance.now());
  await expect(page.getByTestId("hero-sync")).toBeVisible();
  expect(shown - started).toBeGreaterThan(900);
  await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
});

test("a Home that opens while its wallet syncs shows the chip's syncing form only after a second", async ({ page }, info) => {
  // The page's time stands still but for the steps taken here: how long a busy browser takes to draw Home counts for
  // nothing. The app's delay is 1,000 ms from there (app/lateSyncing.ts).
  const step = 20;
  await page.clock.install({ time: new Date("2026-12-01T10:00:00Z") });
  await page.clock.pauseAt(new Date("2026-12-01T11:00:00Z"));
  // Every change of the page, so that a chip that only flashes counts too.
  await page.addInitScript(() => {
    const w = window as unknown as { __chip: boolean };
    w.__chip = false;
    new MutationObserver(() => {
      if (document.querySelector('[data-testid="hero-sync"]')) w.__chip = true;
    }).observe(document, { childList: true, subtree: true });
  });
  await page.goto(fixtureUrl("empty-syncing", "light", `&device=${info.project.name.startsWith("android") ? "android" : "ios"}`));
  const hero = page.getByTestId("hero");
  await expect(async () => {
    if (!(await hero.count())) await page.clock.runFor(step);
    expect(await hero.count()).toBe(1);
  }, "Home opens").toPass({ intervals: [20], timeout: 20_000 });
  const chip = page.getByTestId("hero-sync");
  await page.clock.runFor(1_000 - 2 * step);
  expect(await page.evaluate(() => (window as unknown as { __chip: boolean }).__chip), "before a second").toBe(false);
  await page.clock.runFor(3 * step);
  await expect(chip, "after a second").toContainText("Syncing");
});

test("before any unlock, the locked phone holds nothing of the wallet", async ({ page }) => {
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&prompt=cancel");
  await page.getByTestId("lock-pin-key-1").waitFor();
  await expect(page.locator(".app-chrome, .sheet-layer")).toHaveCount(0);
  await expect(page.getByTestId("lock-screen")).not.toHaveAttribute("inert");
});
