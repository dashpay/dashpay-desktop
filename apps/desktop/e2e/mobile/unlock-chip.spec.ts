import { expect, test, type Page } from "./base";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { leaveAndReturn, openPhone, tapPin } from "./phone";

// After an unlock, Home's network chip is what it was before the lock: still syncing, its syncing form
// from Home's first frame; a sync that ended while the wallet was locked, never its syncing form, even
// for a catch-up that starts as the wallet opens. From the first frame the chip keeps its box and
// nothing under it moves.

type Frame = { t: number; lock: boolean; home: boolean; sync: string | null; pill: string | null; card: number | null };

const KINDS = [
  { name: "a PIN", extra: "&unlock=pin-nobio&prompt=cancel", act: "pin" },
  { name: "Face ID on a PIN wallet", extra: "&unlock=pin&prompt=ok", act: null },
  { name: "the phone's lock", extra: "&unlock=device&prompt=ok", act: null },
  { name: "a typed passphrase", extra: "&unlock=passphrase&prompt=cancel", act: "type" },
] as const;

/** A sync of the network, behind the tip, until `caughtUp` says it is over. */
async function networkSync(page: Page, behind: boolean) {
  await page.evaluate((behind) => {
    const f = window.__dwFixture!;
    const w = window as unknown as { __synced?: typeof f.world.sync };
    w.__synced ??= f.world.sync;
    const sync = w.__synced;
    f.world.sync = behind ? { ...sync, caughtUp: false, phases: sync.phases.map((p) => (p.targetHeight ? { ...p, currentHeight: Math.max(0, p.targetHeight - 500), done: false } : p)) } : sync;
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, behind);
}

/** From now on, each frame that differs from the one before: the lock screen, Home, the chip's form and
 * the chip's box and its bar's, and the shortcut card's top. */
async function recordFrames(page: Page) {
  await page.evaluate(() => {
    const frames: unknown[] = [];
    (window as unknown as { __frames: unknown[] }).__frames = frames;
    let last = "";
    const look = () => {
      const lock = !!document.querySelector('[data-testid="lock-screen"]');
      const hero = document.querySelector('[data-testid="hero"]');
      const chip = document.querySelector('[data-testid="hero-sync"]');
      const at = (el: Element | null | undefined) => {
        const r = el?.getBoundingClientRect();
        return r ? `${Math.round(r.left)},${Math.round(r.top)} ${Math.round(r.width)}x${Math.round(r.height)}` : "none";
      };
      const card = document.querySelector('[data-testid="shortcut-card"]')?.getBoundingClientRect();
      const frame = {
        lock,
        home: !!hero && !hero.closest("[inert]"),
        sync: document.querySelector('[data-testid="hero-sync"]')?.textContent ?? null,
        pill: chip ? `${at(chip)} bar ${at(chip.querySelector(".hero-sync-track"))}` : null,
        card: card ? Math.round(card.top) : null,
      };
      const key = JSON.stringify(frame);
      if (key !== last) frames.push({ t: performance.now(), ...frame });
      last = key;
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
}

/** The frames from the first one that shows Home with the lock screen gone, once Home has been shown
 * for `ms`. */
async function homeFrames(page: Page, ms: number) {
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 10_000 });
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/);
  await page.waitForTimeout(ms);
  const all = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
  const first = all.findIndex((f) => !f.lock && f.home);
  expect(first, "a frame with Home and no lock screen").toBeGreaterThanOrEqual(0);
  return all.slice(first);
}

/** Locks where the wallet is (Home), as the auto-lock does, and comes back to the app. */
async function lockHere(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
}

async function unlock(page: Page, act: "pin" | "type" | null) {
  await leaveAndReturn(page);
  if (act === "pin") await tapPin(page, "lock-pin");
  if (act === "type") {
    await page.getByTestId("lock-field").tap();
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-submit").tap();
  }
}

for (const k of KINDS) {
  test(`${k.name}: a sync that goes on through the lock shows the chip's syncing form from Home's first frame`, async ({ page }) => {
    await openPhone(page, "funded", "light", k.extra);
    await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
    await networkSync(page, true);
    await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
    await lockHere(page);
    await recordFrames(page);
    await unlock(page, k.act);
    const seen = await homeFrames(page, 2_500);
    for (const f of seen) expect(f.sync, `the chip at ${Math.round(f.t - seen[0].t)} ms`).toMatch(/Syncing/);
    expect(new Set(seen.map((f) => f.pill)).size, "the chip keeps its box").toBe(1);
    expect(new Set(seen.map((f) => f.card)).size, "nothing under the chip moves").toBe(1);
  });

  test(`${k.name}: a sync that ended while the wallet was locked never shows the chip's syncing form, nor does a short catch-up at the unlock`, async ({ page }) => {
    await openPhone(page, "funded", "light", k.extra);
    await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
    await networkSync(page, true);
    await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
    await lockHere(page);
    await networkSync(page, false);
    await recordFrames(page);
    // A catch-up as the wallet opens, over in half a second.
    await networkSync(page, true);
    await page.evaluate(() => setTimeout(() => {
      const f = window.__dwFixture!;
      f.world.sync = (window as unknown as { __synced: typeof f.world.sync }).__synced;
      f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
    }, 500));
    await unlock(page, k.act);
    const seen = await homeFrames(page, 2_500);
    for (const f of seen) expect(f.sync, `the chip at ${Math.round(f.t - seen[0].t)} ms`).toBeNull();
    expect(new Set(seen.map((f) => f.pill)).size, "the chip keeps its box").toBe(1);
    expect(new Set(seen.map((f) => f.card)).size, "nothing under the chip moves").toBe(1);
  });
}

test("the wallet's own catch-up that ended while the wallet was locked, the network at the tip throughout, never shows the chip's syncing form", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel");
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
  const height = await page.evaluate(() => {
    const f = window.__dwFixture!;
    const h = f.world.wallets[0].scanHeight;
    f.world.wallets[0].scanHeight = 1;
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
    return h;
  });
  await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
  await lockHere(page);
  await page.evaluate((h) => {
    const f = window.__dwFixture!;
    f.world.wallets[0].scanHeight = h;
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, height);
  await recordFrames(page);
  await unlock(page, "pin");
  const seen = await homeFrames(page, 2_500);
  for (const f of seen) expect(f.sync, `the chip at ${Math.round(f.t - seen[0].t)} ms`).toBeNull();
  expect(new Set(seen.map((f) => f.pill)).size, "the chip keeps its box").toBe(1);
});

test("back on Home from another tab while the sync goes on, the chip's syncing form is there from the first frame and nothing moves", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&prompt=cancel");
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
  await networkSync(page, true);
  await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
  await page.getByTestId("tab-activity").tap();
  await page.getByTestId("tx-list").waitFor();
  await recordFrames(page);
  await page.getByTestId("tab-home").tap();
  const seen = await homeFrames(page, 1_500);
  for (const f of seen) expect(f.sync, `the chip at ${Math.round(f.t - seen[0].t)} ms`).toMatch(/Syncing/);
  expect(new Set(seen.map((f) => f.pill)).size, "the chip keeps its box").toBe(1);
  expect(new Set(seen.map((f) => f.card)).size, "nothing under the chip moves").toBe(1);
});

test("another wallet that syncs too waits its own second before its chip says so", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
  await networkSync(page, true);
  await expect(page.getByTestId("hero-sync")).toContainText("Syncing");
  const other = await page.evaluate(() => window.__dwFixture!.world.wallets[1].summary.walletId.slice(0, 8));
  await page.getByTestId("toolbar-wallet-picker").tap();
  await recordFrames(page);
  const picked = await page.evaluate(() => performance.now());
  await page.getByTestId(`toolbar-wallet-option-${other}`).tap();
  await page.waitForTimeout(2_500);
  const all = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
  // The first wallet's Home shows until the switch; the other's chip starts plain and says Syncing a second later.
  const after = all.filter((f) => f.t > picked);
  const plain = after.findIndex((f) => f.home && f.sync === null);
  expect(plain, "the other wallet's chip starts plain").toBeGreaterThanOrEqual(0);
  const shown = after.slice(plain).find((f) => f.sync !== null && /Syncing/.test(f.sync));
  expect(shown, "the other wallet's chip says Syncing").toBeDefined();
  // From the tap: a busy machine draws the other wallet's first frame well after its second began.
  expect(shown!.t - picked, "after its own second").toBeGreaterThanOrEqual(1_000);
});
