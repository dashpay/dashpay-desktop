import { expect, test, type Locator, type Page } from "./base";
import { stubMapTiles, sendFromDash } from "../helpers";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { fromMore, giftSignInOnPhone, openGiftOnPhone, openPhone, settle, tab, tapPin } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

type Leaving = { inert: boolean; hidden: string | null; named: number; scrimClass: number; added: number; removed: number | null; animations: string[] };

/** Records each leaving copy of a sheet: how it is marked as it comes, and when it goes. */
function watchLeaving(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __leaving: Leaving[] };
    w.__leaving = [];
    const seen = new Map<Node, Leaving>();
    new MutationObserver((records) => {
      for (const r of records) {
        for (const n of r.addedNodes) {
          if (!(n instanceof HTMLElement) || !n.classList.contains("sheet-leaving")) continue;
          const entry: Leaving = {
            inert: n.inert,
            hidden: n.getAttribute("aria-hidden"),
            named: n.querySelectorAll("[id], [aria-modal], [data-txid], [role=dialog]").length,
            scrimClass: document.querySelectorAll(".sheet-scrim").length,
            added: performance.now(),
            removed: null,
            animations: n.getAnimations({ subtree: true }).map((a) => (a as CSSAnimation).animationName),
          };
          seen.set(n, entry);
          w.__leaving.push(entry);
        }
        for (const n of r.removedNodes) {
          const entry = seen.get(n);
          if (entry) entry.removed = performance.now();
        }
      }
    }).observe(document.body, { childList: true, subtree: true });
  });
}

const leaving = (page: Page) => page.evaluate(() => (window as unknown as { __leaving: Leaving[] }).__leaving);

/** A sheet that slides out (`slideOut`): Settings ▸ General's appearance picker, open, not a copy leaving. */
const ROW = '[data-testid="settings-theme-row"]';
const OPEN = '.sheet-scrim > [data-testid="settings-theme-row-sheet"]';

/** Opens the appearance picker from the keyboard, so its row holds focus as it opens. */
async function openPicker(page: Page) {
  await fromMore(page, "settings-general");
  const row = page.locator(ROW);
  await row.focus();
  await page.keyboard.press("Enter");
  await page.locator(OPEN).waitFor();
  await settle(page);
}

test("a sheet slides back down as it closes, takes no tap meanwhile, and focus is back at once", async ({ page }) => {
  await openPhone(page);
  await openPicker(page);
  await watchLeaving(page);
  await page.keyboard.press("Escape");
  // Gone for taps and assistive tech in the same frame; focus back on the row that opened it.
  await expect(page.locator(OPEN)).toHaveCount(0);
  const at = await page.evaluate(() => {
    const copy = document.querySelector(".sheet-leaving > .sheet");
    const r = copy?.getBoundingClientRect();
    const hit = r ? document.elementFromPoint(r.left + r.width / 2, Math.min(r.bottom, innerHeight) - 20) : null;
    return { copy: !!copy, hitCopy: !!hit?.closest(".sheet-leaving") };
  });
  expect(at.hitCopy).toBe(false);
  await expect.poll(() => page.evaluate((row) => document.activeElement?.closest(row) !== null, ROW)).toBe(true);
  await expect.poll(async () => (await leaving(page)).every((l) => l.removed !== null), { timeout: 2_000 }).toBe(true);
  const [copy, ...more] = await leaving(page);
  expect(more).toEqual([]);
  expect(copy).toMatchObject({ inert: true, hidden: "true", named: 0, scrimClass: 0 });
  expect(copy.animations).toEqual(expect.arrayContaining(["compact-scrim-out", "compact-sheet-out"]));
  expect(copy.removed! - copy.added).toBeLessThan(350);
  await expect(page.locator(".sheet-leaving")).toHaveCount(0);
});

test("a sheet opened while another leaves takes its place at once", async ({ page }) => {
  await openPhone(page);
  await openPicker(page);
  await watchLeaving(page);
  // Closed, then opened again a frame later. The copy is held in its exit (its slide paused, its own end
  // put off), so the new sheet is sure to come while it is still there: the new sheet's coming removes it.
  const { both, openedAt } = await page.evaluate(
    async ([open, row]) => {
      const timeout = window.setTimeout;
      const held = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => (ms === 300 ? 0 : timeout(f, ms, ...rest))) as typeof setTimeout;
      window.setTimeout = held;
      let seen = false;
      let gone = false;
      let at: number | null = null;
      const watch = new MutationObserver(() => {
        for (const copy of document.querySelectorAll(".sheet-leaving")) for (const a of copy.getAnimations({ subtree: true })) a.pause();
        const now = !!document.querySelector(open);
        if (!now) gone = true;
        else if (gone && at === null) at = performance.now();
        if (document.querySelector(".sheet-leaving") && now) seen = true;
      });
      watch.observe(document.body, { childList: true, subtree: true });
      document.querySelector(open)!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      await new Promise(requestAnimationFrame);
      window.setTimeout = timeout;
      document.querySelector<HTMLElement>(row)!.click();
      await new Promise((r) => setTimeout(r, 400));
      watch.disconnect();
      return { both: seen, openedAt: at };
    },
    [OPEN, ROW] as const,
  );
  await expect(page.locator(OPEN)).toBeVisible();
  expect(both).toBe(false);
  const shown = (await leaving(page)).filter((l) => l.removed === null || l.removed > l.added);
  expect(shown).toHaveLength(1);
  expect(openedAt).not.toBeNull();
  expect(shown[0].removed).not.toBeNull();
  expect(Math.abs(shown[0].removed! - openedAt!)).toBeLessThan(20);
  await expect(page.locator(".sheet-leaving")).toHaveCount(0);
});

test("with reduced motion a sheet goes at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openPhone(page);
  await openPicker(page);
  await watchLeaving(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(OPEN)).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await leaving(page)).toEqual([]);
});

test("a page with an action bar slides in with its bar, by degrees, and the bar keeps its place above the foot", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "tools");
  // Once there and back first, so the page's code and coins are loaded and the bar comes with the page.
  await page.getByTestId("more-tools-coinSelection").tap();
  await page.getByTestId("coin-table").waitFor();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("more-tools-coinSelection").waitFor();
  await settle(page);
  // The slide sampled where it starts: paused and set to points along its 220 ms in the same step, so a
  // loaded runner's late frames do not decide what is seen. Then it plays on.
  await page.evaluate(() => {
    type Sample = { t: number; main: number; bar: number; bottom: number };
    const w = window as unknown as { __slide: { main: string[]; bar: string[]; samples: Sample[] } | null };
    w.__slide = null;
    // Tried at each change to the page and, while the slides are not there yet, again on the next frames.
    let frames = 0;
    let retrying = false;
    const sample = () => {
      const main = document.querySelector(".app-page > main");
      const bar = main?.querySelector(".action-bar");
      // Once the way it slides is fixed for this page change (`data-nav-bar`, as it first draws).
      if (w.__slide || !main || !bar || !main.querySelector('[data-testid="coin-table"]') || document.documentElement.dataset.navBar === undefined) return;
      const slides = [...main.getAnimations(), ...bar.getAnimations()];
      if (slides.length === 0) {
        if (!retrying && frames < 10) {
          retrying = true;
          requestAnimationFrame(() => {
            retrying = false;
            frames++;
            sample();
          });
        }
        return;
      }
      watch.disconnect();
      for (const a of slides) a.pause();
      const samples = [0, 20, 40, 70, 100, 140, 180, 220].map((t) => {
        for (const a of slides) a.currentTime = t;
        const b = bar.getBoundingClientRect();
        return { t, main: main.getBoundingClientRect().left, bar: b.left, bottom: b.bottom };
      });
      for (const a of slides) {
        a.currentTime = 0;
        a.play();
      }
      const names = (el: Element) => el.getAnimations().map((a) => (a as CSSAnimation).animationName);
      w.__slide = { main: names(main), bar: names(bar), samples };
    };
    const watch = new MutationObserver(sample);
    watch.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-nav-bar"] });
  });
  await page.getByTestId("more-tools-coinSelection").tap();
  await page.getByTestId("coin-table").waitFor();
  type Slide = { main: string[]; bar: string[]; samples: { t: number; main: number; bar: number; bottom: number }[] };
  await expect.poll(() => page.evaluate(() => (window as unknown as { __slide: Slide | null }).__slide !== null), { timeout: 2_000 }).toBe(true);
  const slide = await page.evaluate(() => (window as unknown as { __slide: Slide | null }).__slide);
  expect(slide!.main).toContain("compact-push-offset");
  expect(slide!.bar).toContain("compact-push-bar");
  const rest = slide!.samples.at(-1)!;
  const shift = page.viewportSize()!.width * 0.24;
  // The page itself moves by degrees, not in one jump; its bar moves with it and keeps its line.
  expect(slide!.samples.some((s) => s.main - rest.main > 2 && s.main - rest.main < shift - 2)).toBe(true);
  expect(slide!.samples[0].bar - rest.bar).toBeGreaterThan(10);
  for (const s of slide!.samples) {
    expect(Math.abs(s.main - rest.main - (s.bar - rest.bar)), `page and bar apart at ${s.t} ms`).toBeLessThanOrEqual(2);
    expect(Math.abs(s.bottom - rest.bottom)).toBeLessThanOrEqual(1);
  }
});

test("a page whose bar comes after its slide began slides once", async ({ page }) => {
  // The wallet's coins held from the start: Coin Selection slides in without its bar, which comes once
  // they are read.
  await openPhone(page, "funded", "light", "&hold=utxos");
  await fromMore(page, "tools");
  await settle(page);
  await page.evaluate(() => {
    type Frame = { nav: boolean; moving: boolean; bar: boolean; shown: boolean };
    const w = window as unknown as { __starts: string[]; __barFrames: Frame[] };
    w.__starts = [];
    w.__barFrames = [];
    document.addEventListener("animationstart", (e) => {
      if ((e.target as Element).matches(".app-page > main, .app-page > main .action-bar")) w.__starts.push(e.animationName);
    });
    // Each frame from the tap: whether the page still moves, and whether its bar is there and shown.
    const end = performance.now() + 3_000;
    const frame = () => {
      const main = document.querySelector(".app-page > main");
      const bar = main?.querySelector(".action-bar");
      w.__barFrames.push({
        nav: document.documentElement.dataset.nav !== undefined,
        moving: !!main?.getAnimations().some((a) => a.playState === "running"),
        bar: !!bar,
        shown: !!bar && getComputedStyle(bar).visibility === "visible",
      });
      if (performance.now() < end) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
    // Drawn without its bar first (two frames, so the way it slides is fixed), then the coins are read: in the
    // page, so the bar surely comes while the page still slides.
    const loading = new MutationObserver(() => {
      if (!document.querySelector('[data-testid="coins-loading"]')) return;
      loading.disconnect();
      requestAnimationFrame(() => requestAnimationFrame(() => window.__dwFixture!.release("utxos")));
    });
    loading.observe(document.body, { childList: true, subtree: true });
  });
  await page.getByTestId("more-tools-coinSelection").tap();
  await page.getByTestId("coin-table").waitFor();
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.nav ?? null), { timeout: 5_000 }).toBeNull();
  // One slide: the bar coming in the middle starts no second one.
  expect(await page.evaluate(() => (window as unknown as { __starts: string[] }).__starts)).toEqual(["compact-push"]);
  // The bar shows as soon as the page is still, not only when the page-change mark goes later.
  const barFrames = await page.evaluate(() => (window as unknown as { __barFrames: { nav: boolean; moving: boolean; bar: boolean; shown: boolean }[] }).__barFrames);
  // (The first still frame is read before the app's own frame step lets the bar show in that frame. A slow
  // engine whose first frame came late may end the slide as the mark goes: then there is no such frame.)
  const still = barFrames.filter((f) => f.nav && f.bar && !f.moving).slice(1);
  expect(still.filter((f) => !f.shown)).toEqual([]);
});

/** Coin Selection opened from a settled Tools list with its page's code held, so the change's first frames
 * have no page yet; the code comes `chunkMs` after the tap, and the coins with the page (`coinsMs` null) or
 * that long after its loading state draws. Every frame from the tap: is the page there and moving, is its
 * bar there and shown, and how it slides (`data-nav-bar`). */
async function lateChunk(page: Page, chunkMs: number, coinsMs: number | null) {
  let release!: () => void;
  const held = new Promise<void>((r) => (release = r));
  const asked: string[] = [];
  await page.route(/\/assets\/ToolsPage[^/]*\.js$/, async (route) => {
    asked.push(route.request().url());
    await held;
    await route.continue();
  });
  await openPhone(page, "funded", "light", coinsMs === null ? "" : "&hold=utxos");
  await fromMore(page, "tools");
  await settle(page);
  await page.evaluate((coinsMs) => {
    type Frame = { page: boolean; moving: boolean; bar: boolean; shown: boolean; navBar: boolean };
    const w = window as unknown as { __frames: Frame[]; __slid: string[] };
    w.__frames = [];
    // The slide itself, seen as it starts on the page: a loaded engine may draw no frame while it runs.
    w.__slid = [];
    document.addEventListener("animationstart", (e) => {
      if ((e.target as Element).matches(".app-page > main")) w.__slid.push(e.animationName);
    });
    const end = performance.now() + 4_000;
    const frame = () => {
      const main = document.querySelector(".app-page > main");
      const bar = main?.querySelector(".action-bar");
      w.__frames.push({
        page: !!main,
        moving: !!main && [main, ...(bar ? [bar] : [])].some((el) => el.getAnimations().some((a) => a.playState === "running")),
        bar: !!bar,
        shown: !!bar && getComputedStyle(bar).visibility === "visible",
        navBar: document.documentElement.dataset.navBar !== undefined,
      });
      if (performance.now() < end) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
    if (coinsMs === null) return;
    const loading = new MutationObserver(() => {
      if (!document.querySelector('[data-testid="coins-loading"]')) return;
      loading.disconnect();
      setTimeout(() => window.__dwFixture!.release("utxos"), coinsMs);
    });
    loading.observe(document.body, { childList: true, subtree: true });
  }, coinsMs);
  await page.getByTestId("more-tools-coinSelection").tap();
  await page.waitForTimeout(chunkMs);
  release();
  await page.getByTestId("coin-table").waitFor();
  // The change over, its mark gone: the bar is there and shown.
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.nav ?? null), { timeout: 5_000 }).toBeNull();
  await expect(page.locator(".app-page > main .action-bar")).toBeVisible();
  expect(asked.length, "the page's code was held").toBeGreaterThan(0);
  expect(await page.evaluate(() => (window as unknown as { __slid: string[] }).__slid), "the page slid").toEqual([expect.stringMatching(/^compact-push/)]);
  return page.evaluate(() => (window as unknown as { __frames: { page: boolean; moving: boolean; bar: boolean; shown: boolean; navBar: boolean }[] }).__frames);
}

test("a page whose code comes after the change began slides with its bar, or holds the bar until it is still", async ({ page }) => {
  // The coins come with the page: its bar is there as the page first draws, so the two slide together.
  const frames = await lateChunk(page, 50, null);
  expect(frames.filter((f) => f.moving && f.bar && f.shown && !f.navBar)).toEqual([]);
});

test("a page whose code and then whose bar come after the change began never shows the bar while it moves", async ({ page }) => {
  // The coins come 50 ms after the page's loading state: its bar arrives while the page still slides.
  const frames = await lateChunk(page, 60, 50);
  expect(frames.filter((f) => f.moving && f.bar && f.shown && !f.navBar)).toEqual([]);
});

test("Back slides the page under it in to the end, even when drawing that page holds up its first frame", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("shortcut-receive").tap();
  await settle(page);
  await page.evaluate(() => {
    const w = window as unknown as { __cleared: { at: number | null } | null; __popped: boolean };
    w.__cleared = null;
    w.__popped = false;
    // The slide was there at all: it started on the page (even if it ran through a stall unseen).
    document.addEventListener("animationstart", (e) => {
      if (e.animationName === "compact-pop" && (e.target as Element).matches(".app-page > main")) w.__popped = true;
    });
    let set = false;
    // The slide as the last drawn frame showed it: read each frame, since reading it once the mark is gone
    // would find it already cancelled.
    let shown: number | null = null;
    const frame = () => {
      const a = document.querySelector(".app-page > main")?.getAnimations()[0];
      shown = a && a.playState === "running" ? Number(a.currentTime) : null;
      if (!w.__cleared) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
    const watch = new MutationObserver(() => {
      const nav = document.documentElement.dataset.nav;
      if (nav === "pop" && !set) {
        set = true;
        // As on a phone, drawing Home again holds the page up before its first frame.
        const end = performance.now() + 330;
        while (performance.now() < end);
      } else if (!nav && set) {
        watch.disconnect();
        w.__cleared = { at: shown };
      }
    });
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-nav"] });
  });
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("hero").waitFor();
  // The mark that runs the slide goes only once the slide has run, not a fixed time after the tap.
  const cleared = () => page.evaluate(() => (window as unknown as { __cleared: { at: number | null } | null }).__cleared);
  await expect.poll(cleared, { timeout: 5_000 }).not.toBeNull();
  expect(await page.evaluate(() => (window as unknown as { __popped: boolean }).__popped)).toBe(true);
  // Not with more than a frame or so of the 220 ms slide still to run.
  const at = (await cleared())!.at;
  expect(at === null || at >= 150, `the mark went with the slide at ${at} ms`).toBe(true);
});

/** Closes the sheet `sheet` holds with its × (or `close`), and checks that no copy of it is ever in the
 * document: at no mutation, not on the first frame after the close, not 100 ms later. */
async function closesWithoutCopy(page: Page, sheet: string, close?: Locator) {
  await settle(page);
  await page.evaluate(() => {
    const w = window as unknown as { __copies: number };
    w.__copies = 0;
    new MutationObserver(() => {
      w.__copies += document.querySelectorAll(".sheet-leaving").length;
    }).observe(document.body, { childList: true, subtree: true });
  });
  await (close ?? page.locator(`.sheet-scrim > [data-testid="${sheet}"] .sheet-close`).first()).tap();
  const firstFrame = await page.evaluate(() => new Promise<number>((r) => requestAnimationFrame(() => r(document.querySelectorAll(".sheet-leaving").length))));
  await expect(page.locator(`.sheet-scrim > [data-testid="${sheet}"]`)).toHaveCount(0);
  await page.waitForTimeout(100);
  expect(firstFrame).toBe(0);
  expect(await page.locator(".sheet-leaving").count()).toBe(0);
  expect(await page.evaluate(() => (window as unknown as { __copies: number }).__copies)).toBe(0);
}

test.describe("a sheet that holds a secret closes in one frame, with no copy left behind", () => {
  test("the recovery phrase", async ({ page }) => {
    await openPhone(page, "funded", "light", "&backup=pending");
    await page.getByTestId("shortcut-phrase-backup").tap();
    await enterPin(page, "recovery-passphrase-pin", PIN);
    await page.getByTestId("recovery-words").waitFor();
    await closesWithoutCopy(page, "recovery-phrase");
  });

  test("the phrase typed to reset a forgotten PIN", async ({ page }) => {
    await openPhone(page, "funded", "light", "&prompt=cancel&unlock=pin-nobio");
    await fromMore(page, "lock");
    await page.getByTestId("lock-forgot").tap();
    await page.locator('[data-testid="forgot-wallet"], [data-testid="forgot-accept"], [data-testid="forgot-phrase-input"]').first().waitFor();
    if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().tap();
    if (await page.getByTestId("forgot-accept").count()) await page.getByTestId("forgot-accept").tap();
    await page.getByTestId("forgot-phrase-input").fill("abandon ability able");
    await closesWithoutCopy(page, "forgot-passphrase");
  });

  test("Change PIN", async ({ page }) => {
    await openPhone(page, "funded", "light", "&unlock=pin-nobio");
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-change-pin").tap();
    await enterPin(page, "settings-pin", PIN.slice(0, 3));
    await closesWithoutCopy(page, "settings-pin-sheet");
  });

  test("the payment's PIN pad", async ({ page }) => {
    await openPhone(page, "fiat", "light", "&unlock=pin-nobio");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.25");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    await page.getByTestId("pay-confirm-pin-keys").waitFor();
    await enterPin(page, "pay-confirm-pin", PIN.slice(0, 2));
    const sheet = await page.locator(".sheet-scrim > .sheet", { has: page.getByTestId("pay-confirm-pin-keys") }).getAttribute("data-testid");
    await closesWithoutCopy(page, sheet!);
  });

  test("a passphrase prompt", async ({ page }) => {
    await openPhone(page, "funded", "light", "&biometrics=1");
    await fromMore(page, "settings-security");
    const toggle = page.getByTestId("settings-biometric-unlock");
    await toggle.click();
    await expect(toggle).not.toBeChecked();
    await toggle.click();
    await page.getByTestId("settings-biometric-passphrase-field").fill("not yet");
    await closesWithoutCopy(page, "settings-biometric-sheet");
  });
});

test.describe("a sheet that has not opted in closes in one frame, as before", () => {
  test("a gift card's cashier view (its code and PIN)", async ({ page }) => {
    await stubMapTiles(page);
    await openPhone(page, "funded", "light", "&network=mainnet");
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-gift-cards-piggycards").check();
    await page.getByTestId("compact-back").tap();
    await fromMore(page, "explore-spend");
    await giftSignInOnPhone(page);
    await openGiftOnPhone(page, "hudson market");
    await page.getByTestId("gift-amount-2500").tap();
    await page.getByTestId("gift-quote-submit").tap();
    await page.getByRole("button", { name: "Continue to Pay" }).tap();
    await page.getByTestId("pay-confirm").waitFor();
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    if (await passphrase.isVisible()) await passphrase.fill("demo");
    await page.getByTestId("pay-confirm-send").tap();
    await page.getByTestId("gift-redeem-code").tap();
    await page.getByTestId("gift-cashier-sheet").getByTestId("gift-barcode-bars").waitFor();
    await closesWithoutCopy(page, "gift-cashier-sheet");
  });

  test("Receive's Request an amount", async ({ page }) => {
    await openPhone(page);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-receive").tap();
    await page.getByTestId("request-fold").tap();
    await page.getByTestId("request-fold-sheet").waitFor();
    await closesWithoutCopy(page, "request-fold-sheet");
  });

  const LINK = "dashpay://invite?du=bob&assetlocktx=00ff&pk=cMadeUpKey&islock=00";
  async function pasteInvitation(page: Page) {
    await openPhone(page, "dashpay-no-identity");
    await tab(page, "contacts");
    await page.getByTestId("join-invitation").tap();
    await page.getByTestId("claim-paste-field").fill(LINK);
  }

  test("an invitation link pasted, closed with ×", async ({ page }) => {
    await pasteInvitation(page);
    await closesWithoutCopy(page, "claim-paste");
  });

  test("an invitation link pasted, opened", async ({ page }) => {
    await pasteInvitation(page);
    await closesWithoutCopy(page, "claim-paste", page.getByTestId("claim-paste-ok"));
  });
});

test("the money sheet slides out too", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("tab-money").tap();
  await page.locator('.sheet-scrim > [data-testid="money-sheet"]').waitFor();
  await settle(page);
  await watchLeaving(page);
  await page.locator('.sheet-scrim > [data-testid="money-sheet"] .sheet-close').tap();
  await expect.poll(async () => (await leaving(page)).length).toBe(1);
});

test("a sheet leaving as the wallet locks goes with it", async ({ page }) => {
  await openPhone(page, "empty-syncing");
  await page.getByTestId("hero-sync").tap();
  await page.locator('.sheet-scrim > [data-testid="sync-sheet"]').waitFor();
  await settle(page);
  // The copy held in its exit (its slide paused, its own end put off), so it is surely there when the lock comes.
  await page.evaluate(() => {
    const w = window as unknown as { __both: boolean; __restore: () => void };
    const timeout = window.setTimeout;
    window.setTimeout = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => (ms === 300 ? 0 : timeout(f, ms, ...rest))) as typeof setTimeout;
    w.__restore = () => void (window.setTimeout = timeout);
    w.__both = false;
    new MutationObserver(() => {
      for (const copy of document.querySelectorAll(".sheet-leaving")) for (const a of copy.getAnimations({ subtree: true })) a.pause();
      if (document.querySelector(".sheet-leaving") && document.querySelector('[data-testid="lock-screen"]')) w.__both = true;
    }).observe(document.body, { childList: true, subtree: true });
  });
  await page.locator('.sheet-scrim > [data-testid="sync-sheet"] .sheet-close').tap();
  await expect(page.locator(".sheet-leaving")).toHaveCount(1);
  await page.evaluate(() => (window as unknown as { __restore: () => void }).__restore());
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  const atLock = await page.evaluate(() => new Promise<number>((r) => requestAnimationFrame(() => r(document.querySelectorAll(".sheet-leaving").length))));
  expect(atLock).toBe(0);
  expect(await page.evaluate(() => (window as unknown as { __both: boolean }).__both)).toBe(false);
});

test("a lock while the unlock's cover is up leaves no copy over or under the lock screen", async ({ page }) => {
  await openPhone(page, "empty-syncing");
  await page.getByTestId("hero-sync").tap();
  await page.locator('.sheet-scrim > [data-testid="sync-sheet"]').waitFor();
  await settle(page);
  // Every frame from here: is the lock screen up, and is a copy anywhere.
  await page.evaluate(() => {
    const w = window as unknown as { __seen: { lock: boolean; copies: number }[] };
    w.__seen = [];
    const frame = () => {
      w.__seen.push({ lock: !!document.querySelector('[data-testid="lock-screen"]'), copies: document.querySelectorAll(".sheet-leaving").length });
      requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  });
  await page.locator('.sheet-scrim > [data-testid="sync-sheet"] .sheet-close').tap();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  // The wallet list held after the unlock: the lock screen stays drawn over the wallet's views (the cover).
  await page.evaluate(() => {
    (window as unknown as { __list: () => void }).__list = window.__dwFixture!.hold("list_wallets");
  });
  const field = page.getByTestId("lock-field");
  const pad = page.getByTestId("lock-pin-keys");
  await expect(field.or(pad).first()).toBeVisible();
  if (await pad.isVisible()) await tapPin(page, "lock-pin");
  else {
    await field.fill(FIXTURE_PASSPHRASE);
    await field.press("Enter");
  }
  await page.locator(".app-chrome").waitFor({ state: "attached" });
  expect(await page.getByTestId("lock-screen").evaluate((lock) => !!lock.closest("[inert]")), "the cover is up").toBe(true);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.locator(".app-chrome")).toHaveCount(0);
  await expect(page.getByTestId("lock-screen")).not.toHaveAttribute("inert");
  await page.evaluate(() => (window as unknown as { __list: () => void }).__list());
  const seen = await page.evaluate(() => (window as unknown as { __seen: { lock: boolean; copies: number }[] }).__seen);
  expect(seen.filter((f) => f.lock).length).toBeGreaterThan(0);
  expect(seen.filter((f) => f.lock && f.copies > 0)).toEqual([]);
});
