import { expect, test, type Page } from "./base";
import { openPhone, settle, tab, tapPin } from "./phone";

// Hiding a phone's balances changes figures only: the card lists the rows it lists with them shown;
// captions keep their place with figures masked; the price line and the rows' fiat lines are emptied
// but keep their room, as on main. So no row, caption or line comes or goes and nothing moves up or
// down in any frame. Where the strip is folded into one row (a screen 720 px tall
// or less) its cells still follow their figures' widths: what comes after a figure moves sideways once
// a toggle, up to about 9.5 px measured (dividers, icons and cell edges), under the ceiling below. Main
// moves the same where its hidden cells already equal the shown ones. Each figure leaving fades
// out over the one arriving (120 ms); the leaving copy is out of the accessibility tree and gone at its
// fade's end, and lock, leaving the app or reduced motion swap at once.

const eye = (page: Page) => page.getByTestId("compact-discreet");

/** Where the parts of a phone's figures sit: no digit may be in them while hidden. */
const FIGURES = ".hero-amount, .hero-sub, .breakdown-amounts, .breakdown-subtitle";

type Frame = { t: number; rows: string; boxes: number[]; strip: number[]; leaving: number; digits: boolean };

/** How far a folded strip's cells may move sideways in a toggle: its cells are as wide as their figures.
 * Measured at 360 × 640 and 375 × 667. The cells' left edges, which this test reads: 1.3-2.8 px with
 * every balance read at text ×1; with Platform unavailable at text ×1.3, 9.48 px (iPhone WebKit) and
 * 8.67 px (Chromium) beside a held Shielded read, 5.0-5.9 px with fiat rows. Inside the cells, with
 * fiat rows and every balance read: the Shielded icon 3.5 px (Chromium) and 5.5 px (iPhone WebKit) at
 * text ×1, 6.5 px at ×1.3; cell widths 5.3-7.3 px; with Platform unavailable at ×1.3 the Shielded
 * cell's width 8.41 px (iPhone WebKit). Main moves the same in those states, where its hidden cells
 * already equal the shown ones. */
const FOLDED_SIDEWAYS = 12;

/** One record per painted frame (read in a task after it), from now until `stopFrames`: the card's
 * rows, the boxes of the card, its rows and everything on Home after it, the copies leaving, and
 * whether a digit is drawn in a figure. Every attribute change of a leaving copy is seen too. */
async function startFrames(page: Page) {
  await page.evaluate((figures) => {
    const w = window as unknown as { __frames: Frame[]; __on: boolean; __leavingSeen: boolean };
    type Frame = { t: number; rows: string; boxes: number[]; strip: number[]; leaving: number; digits: boolean };
    w.__frames = [];
    w.__on = true;
    w.__leavingSeen = false;
    new MutationObserver(() => {
      if (document.querySelector('[data-testid="hide-leaving"]')) w.__leavingSeen = true;
    }).observe(document.body, { subtree: true, childList: true, attributes: true });
    const read = () => {
      const hero = document.querySelector<HTMLElement>('[data-testid="hero"]');
      if (!hero) return;
      const cells = [...hero.querySelectorAll<HTMLElement>(".breakdown-cell")];
      const page = hero.closest<HTMLElement>(".page-overview") ?? document.body;
      const after = [...page.querySelectorAll<HTMLElement>(":scope > *, .hero-band > *")].filter((el) => hero.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING && !hero.contains(el));
      const box = (el: Element) => {
        const r = el.getBoundingClientRect();
        return [r.top, r.height, r.left, r.width];
      };
      const boxes = [hero, ...after].flatMap(box);
      const strip = [...hero.querySelectorAll<HTMLElement>(".hero-breakdown > *")].flatMap(box);
      const digits = [...hero.querySelectorAll<HTMLElement>(figures)].some((el) => /\d/.test(el.textContent ?? ""));
      w.__frames.push({ t: performance.now(), rows: cells.map((c) => c.dataset.testid).join(","), boxes, strip, leaving: hero.querySelectorAll('[data-testid="hide-leaving"]').length, digits });
    };
    const tick = () =>
      requestAnimationFrame(() =>
        setTimeout(() => {
          if (!w.__on) return;
          read();
          tick();
        }, 0),
      );
    read();
    tick();
  }, FIGURES);
}

async function stopFrames(page: Page) {
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.waitForTimeout(50);
  return page.evaluate(() => {
    const w = window as unknown as { __frames: Frame[]; __on: boolean; __leavingSeen: boolean };
    w.__on = false;
    return { frames: w.__frames, leavingSeen: w.__leavingSeen };
  });
}

/** Every frame: the same rows; the card and everything after it where they were, in all four
 * directions; the strip's cells where they were vertically, and sideways too unless it is folded,
 * where they may move up to `FOLDED_SIDEWAYS`. */
function holdsStill(frames: Frame[], folded: boolean) {
  const first = frames[0];
  for (const f of frames) {
    expect(f.rows, JSON.stringify(frames.map((x) => x.rows))).toBe(first.rows);
    expect(f.boxes.length).toBe(first.boxes.length);
    expect(f.strip.length).toBe(first.strip.length);
    f.boxes.forEach((v, i) => expect(Math.abs(v - first.boxes[i]), `box ${i}: ${JSON.stringify(frames.map((x) => x.boxes[i]))}`).toBeLessThanOrEqual(0.5));
    f.strip.forEach((v, i) => {
      const say = `strip ${Math.floor(i / 4)} ${["top", "height", "left", "width"][i % 4]}: ${JSON.stringify(frames.map((x) => x.strip[i]))}`;
      expect(Math.abs(v - first.strip[i]), say).toBeLessThanOrEqual(i % 4 < 2 || !folded ? 0.5 : FOLDED_SIDEWAYS);
    });
  }
}

/** No digit of the card's figures in the card, the bar or the accessibility tree. */
async function noFigures(page: Page, shownTexts: string[]) {
  const hero = page.getByTestId("hero");
  const where = await page.evaluate((figures) => {
    const hero = document.querySelector<HTMLElement>('[data-testid="hero"]');
    return { parts: hero ? [...hero.querySelectorAll<HTMLElement>(figures)].map((el) => el.textContent ?? "") : [], card: hero?.textContent ?? "", bar: document.querySelector('[data-testid="compact-topbar"]')?.textContent ?? "" };
  }, FIGURES);
  for (const part of where.parts) expect(part, "a figure part").not.toMatch(/\d/);
  const tree = (await hero.count()) ? await hero.ariaSnapshot() : "";
  for (const text of shownTexts) {
    expect(where.card, `card holds ${text}`).not.toContain(text);
    expect(where.bar, `bar holds ${text}`).not.toContain(text);
    expect(tree, `tree holds ${text}`).not.toContain(text);
  }
}

/** Home's card drawn and at rest: its rows the same for half a second. */
async function ready(page: Page) {
  await page.getByTestId("hero").waitFor();
  await settle(page);
  const rows = () => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('[data-testid="hero"] .breakdown-cell, [data-testid="hero"] .breakdown-room')].map((c) => c.dataset.testid ?? "room").join(","));
  let last = await rows();
  for (let still = 0; still < 5; ) {
    await page.waitForTimeout(100);
    const now = await rows();
    still = now === last ? still + 1 : 0;
    last = now;
  }
}

const stripRows = (page: Page) => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('[data-testid="hero"] .breakdown-cell')].map((c) => c.dataset.testid).join(","));

/** Home at rest with a row for Dash, Shielded and Platform, though only one of them holds money: Shielded and Platform
 * are first read after Dash, and Home keeps the slots it held for them. Without the holds the strip hangs on which
 * read lands first. */
async function openWithStrip(page: Page, scenario: string, extra: string) {
  await openPhone(page, scenario, "light", `&hold=shielded_status&hold=platform_addresses${extra}`);
  await expect(page.locator('[data-testid="hero"] .breakdown-room')).toHaveCount(2);
  await page.evaluate(() => {
    window.__dwFixture!.release("shielded_status");
    window.__dwFixture!.release("platform_addresses");
  });
  await ready(page);
  expect(await stripRows(page), "the strip with its zero and held rows").toBe("breakdown-core,breakdown-shielded,breakdown-platform");
}

/** The figures the card shows now (to look for once hidden). */
const shownFigures = (page: Page) =>
  page.evaluate(() => {
    const hero = document.querySelector<HTMLElement>('[data-testid="hero"]')!;
    return [...hero.querySelectorAll<HTMLElement>(".hero-amount .amount, .breakdown-amounts .amount, .breakdown-subtitle, .hero-sub")]
      .flatMap((el) => (el.textContent ?? "").match(/\d[\d.,]*\d|\d/g) ?? [])
      .filter((x) => x.length >= 3);
  });

/** Whether Home's strip is folded into one row (a screen 720 px tall or less). */
const foldedStrip = (page: Page) => page.evaluate(() => matchMedia("(max-height: 720px)").matches);

async function toggleAndHold(page: Page, hide: boolean) {
  const folded = await foldedStrip(page);
  await startFrames(page);
  await eye(page).tap();
  const run = await stopFrames(page);
  await expect(eye(page)).toHaveAttribute("aria-pressed", String(hide));
  holdsStill(run.frames, folded);
  expect(run.leavingSeen, "a figure faded").toBe(true);
  return run;
}

for (const [name, size, extra] of [
  ["360 × 640", { width: 360, height: 640 }, ""],
  ["360 × 640, text ×1.3", { width: 360, height: 640 }, "&textScale=1.3"],
  ["375 × 667", { width: 375, height: 667 }, ""],
  ["390 × 844", { width: 390, height: 844 }, ""],
] as const)
  for (const theme of ["light", "dark"] as const)
    test(`${name}, ${theme}: hiding and showing the balances moves nothing up or down in any frame, and sideways only within a folded strip; hidden, no figure is left`, async ({ page }) => {
      await page.setViewportSize(size);
      await openPhone(page, "shielded-syncing-pending", theme, extra);
      await ready(page);
      await expect(page.getByTestId("breakdown-core")).toContainText("pending");
      const figures = await shownFigures(page);
      expect(figures.length).toBeGreaterThan(2);
      await toggleAndHold(page, true);
      await noFigures(page, figures);
      await expect(page.getByTestId("breakdown-core")).toContainText("pending");
      await toggleAndHold(page, false);
      await expect(page.getByTestId("hero-amount")).toContainText(figures[0]);
    });

// A folded strip's sideways hop, on its own: under the ceiling here. On main a funded wallet's hidden
// strip lists other cells and drops captions (17.3 px, over the ceiling). A wallet whose hidden strip
// lists the same cells moves the same on main, so those cases guard the ceiling only; the two with
// Platform unavailable ("—") at text ×1.3 are the largest moves known.
for (const [state, scenario, extra, unavailable] of [
  ["funded", "funded", "", false],
  ["fiat rows", "fiat-testnet-home-rows", "", false],
  ["Platform unavailable, a Shielded read held, text ×1.3", "funded", "&fail=platform_addresses:none&hold=shielded_status&textScale=1.3", true],
  ["fiat rows, Platform unavailable, text ×1.3", "fiat-testnet-home-rows", "&fail=platform_addresses:none&textScale=1.3", true],
] as const)
  for (const [name, size] of [
    ["360 × 640", { width: 360, height: 640 }],
    ["375 × 667", { width: 375, height: 667 }],
  ] as const)
    test(`${state}, ${name}: a folded strip's cells move sideways at most ${FOLDED_SIDEWAYS} px as the balances hide and show`, async ({ page }) => {
      await page.setViewportSize(size);
      if (scenario === "fiat-testnet-home-rows") await openWithStrip(page, scenario, extra);
      else {
        await openPhone(page, scenario, "light", extra);
        await ready(page);
      }
      expect(await foldedStrip(page)).toBe(true);
      expect((await stripRows(page)).split(",").length, "a strip whose cells can move").toBeGreaterThan(1);
      if (unavailable) await expect(page.getByTestId("breakdown-platform")).toContainText("—");
      for (const hide of [true, false]) {
        await startFrames(page);
        await eye(page).tap();
        const { frames } = await stopFrames(page);
        await expect(eye(page)).toHaveAttribute("aria-pressed", String(hide));
        const lefts = (f: Frame) => f.strip.filter((_, i) => i % 4 === 2);
        let moved = 0;
        for (const f of frames) lefts(f).forEach((v, i) => (moved = Math.max(moved, Math.abs(v - (lefts(frames[0])[i] ?? v)))));
        console.log(`${state} ${name} ${hide ? "hide" : "show"}: sideways ${moved.toFixed(2)} px`);
        expect(moved).toBeLessThanOrEqual(FOLDED_SIDEWAYS);
      }
    });

// Each state of the card, on every kind of wallet: the rows hidden are the rows shown.
for (const [scenario, extra] of [
  ["funded-shielded-zero", ""],
  ["fiat-testnet-dash-only", ""],
  ["fiat-testnet-home-rows", ""],
  ["two-step-moving", ""],
  ["platform-send-pending", ""],
  ["catching-up-pending-payment", ""],
  ["sync-one-behind", ""],
  ["shielded-syncing", ""],
  ["coinjoin-enabled", ""],
  ["empty", ""],
  ["funded", "&unlock=pin"],
  ["funded", "&unlock=device"],
  ["funded", "&unlock=passphrase"],
] as const)
  test(`${scenario}${extra}: hidden, the card keeps its rows and every box, frame by frame`, async ({ page }) => {
    if (scenario === "fiat-testnet-home-rows") await openWithStrip(page, scenario, extra);
    else {
      await openPhone(page, scenario, "light", extra);
      await ready(page);
    }
    const figures = await shownFigures(page);
    await toggleAndHold(page, true);
    await noFigures(page, figures);
    await toggleAndHold(page, false);
  });

test("a pool arriving or emptying while hidden changes the rows as it would shown, on the same read", async ({ page }) => {
  const rows = () => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('[data-testid="hero"] .breakdown-cell')].map((c) => c.dataset.testid).join(","));
  const shielded = (balance: string) =>
    page.evaluate((balance) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.balance = balance;
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
    }, balance);
  const seen: Record<string, string[]> = {};
  for (const hidden of [false, true]) {
    await openPhone(page, "fiat-testnet-dash-only");
    await ready(page);
    if (hidden) await eye(page).tap();
    const steps = [await rows()];
    await shielded("125000000000");
    await expect(page.getByTestId("breakdown-shielded")).toBeVisible();
    await ready(page);
    steps.push(await rows());
    await shielded("0");
    await expect.poll(() => page.getByTestId("breakdown-shielded").innerText()).not.toMatch(/1[.,]25/);
    await ready(page);
    steps.push(await rows());
    seen[String(hidden)] = steps;
  }
  expect(seen.true).toEqual(seen.false);
  expect(seen.true[0]).toBe("");
});

for (const [what, leave] of [
  ["locking", (page: Page) => page.evaluate(() => void window.__dwFixture!.shellCommand({ kind: "lock" }))],
  ["leaving the app", (page: Page) => page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "presence", state: "away" } as never))],
] as const)
  test(`${what} mid-fade drops the leaving figures at once`, async ({ page }) => {
    await openPhone(page, "shielded-syncing-pending");
    await ready(page);
    const figures = await shownFigures(page);
    await page.evaluate(() => document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!.click());
    await expect(page.locator('[data-testid="hide-leaving"]').first()).toBeAttached();
    await leave(page);
    await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0, { timeout: 100 });
    await noFigures(page, figures);
  });

test("Home drawn again hidden (a tab away and back, a lock and unlock, another wallet) never draws a digit first", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await ready(page);
  await eye(page).tap();
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  const back = async (go: () => Promise<void>) => {
    await startFrames(page);
    await go();
    await page.getByTestId("hero").waitFor();
    await settle(page);
    const run = await stopFrames(page);
    expect(run.frames.filter((f) => f.digits), JSON.stringify(run.frames.map((f) => f.digits))).toEqual([]);
    expect(run.leavingSeen).toBe(false);
  };
  await back(async () => {
    await tab(page, "activity");
    await tab(page, "home");
  });
  await back(async () => {
    await page.getByTestId("toolbar-wallet-picker").tap();
    await page.getByTestId(`toolbar-wallet-option-${"b2".repeat(4)}`).tap();
  });
  await back(async () => {
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-screen").waitFor();
    await page.getByTestId("lock-pin-keys").waitFor();
    await tapPin(page, "lock-pin");
  });
  await expect(eye(page)).toHaveAttribute("aria-pressed", "true");
});

test("the names follow in the microtask after the press; reduced motion swaps at once; two presses in one task end shown, on the eye and on More's row", async ({ page }) => {
  await openPhone(page, "shielded-syncing-pending");
  await ready(page);
  const figures = await shownFigures(page);
  const right = await page.evaluate(async () => {
    document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!.click();
    await new Promise<void>((done) => queueMicrotask(done));
    const amount = document.querySelector<HTMLElement>('[data-testid="hero-amount"]')!;
    const live = [...amount.querySelectorAll<HTMLElement>(".hide-layer:not([aria-hidden])")].map((el) => el.textContent ?? "").join("");
    return { live, eye: document.querySelector('[data-testid="compact-discreet"]')!.getAttribute("aria-pressed") };
  });
  expect(right.eye).toBe("true");
  expect(right.live).not.toMatch(/\d/);
  await expect(page.getByTestId("hero-amount")).not.toContainText(figures[0], { timeout: 1_000 });
  await noFigures(page, figures);
  await eye(page).tap();
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  await page.emulateMedia({ reducedMotion: "reduce" });
  const reduced = await stopAfter(page, () => eye(page).tap());
  expect(reduced.leavingSeen).toBe(false);
  holdsStill(reduced.frames, await foldedStrip(page));
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect(eye(page)).toHaveAttribute("aria-pressed", "true");
  await eye(page).tap();
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  await page.evaluate(() => {
    const button = document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!;
    button.click();
    button.click();
  });
  await expect(eye(page)).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  await expect(page.getByTestId("hero-amount")).toContainText(figures[0]);
  await expect(page.locator(".hero-amount .hide-layer")).toHaveCount(1);
  // More's row (found by search: "balances" names it hidden or shown) toggles from the setting as it is
  // when pressed, as the eye does.
  await tab(page, "more");
  await page.getByTestId("more-search").fill("balances");
  await page.getByTestId("more-results").getByTestId("more-discreet").waitFor();
  await page.evaluate(() => {
    const row = document.querySelector<HTMLButtonElement>('[data-testid="more-discreet"]')!;
    row.click();
    row.click();
  });
  await tab(page, "home");
  await expect(eye(page)).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("hero-amount")).toContainText(figures[0]);
});

test("the leaving figures go as their own fade ends, not at the fallback 300 ms later", async ({ page }, info) => {
  await openPhone(page, "shielded-syncing-pending");
  await ready(page);
  const layers = await page.evaluate(async () => {
    const t0 = performance.now();
    const seen = new Map<Element, { end?: number; gone?: number }>();
    const watch = new MutationObserver((records) => {
      for (const layer of document.querySelectorAll('[data-testid="hide-leaving"]')) {
        if (seen.has(layer)) continue;
        const times: { end?: number; gone?: number } = {};
        seen.set(layer, times);
        layer.addEventListener("animationend", (e) => {
          if (e.target === layer) times.end = performance.now() - t0;
        });
      }
      for (const r of records)
        for (const node of r.removedNodes) {
          const times = seen.get(node as Element);
          if (times && times.gone === undefined) times.gone = performance.now() - t0;
        }
    });
    watch.observe(document.body, { subtree: true, childList: true, attributes: true });
    document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!.click();
    await new Promise((done) => setTimeout(done, 900));
    watch.disconnect();
    return [...seen.values()];
  });
  const say = JSON.stringify(layers);
  expect(layers.length, say).toBeGreaterThan(0);
  for (const l of layers) expect(l.gone, say).toBeDefined();
  // Each copy whose fade ended goes within a frame of its end; the 300 ms fallback would leave it
  // some 180 ms longer. One no frame reached its end in time (a starved WebKit) went by the fallback.
  const ended = layers.filter((l) => l.end !== undefined);
  for (const l of ended) expect(l.gone! - l.end!, say).toBeLessThanOrEqual(50);
  if (info.project.name !== "iphone-webkit") expect(ended.length, say).toBe(layers.length);
});

async function stopAfter(page: Page, act: () => Promise<void>) {
  await startFrames(page);
  await act();
  return stopFrames(page);
}

/** The time after which a leaving copy goes by itself (`useClosing`, src/components/sheetExit.ts). */
const FALLBACK_MS = 300;

declare global {
  interface Window {
    /** Presses the eye, holds the fallback and keeps each leaving copy mid-fade; the copies. */
    hideHeld?: () => Promise<HTMLElement[]>;
    /** The fallback runs again for the copies that leave from now on. */
    letFallback?: () => void;
  }
}

/** Gives the page `hideHeld`. A leaving copy goes at its fade's end or at the fallback, and a page that draws few
 * frames may reach either before a test has cancelled the fade: held, neither comes, however long a frame takes. */
async function holdHides(page: Page) {
  await page.evaluate((fallback) => {
    const timeout = window.setTimeout;
    window.letFallback = () => (window.setTimeout = timeout);
    window.hideHeld = async () => {
      let held = 0;
      window.setTimeout = ((run: () => void, ms?: number, ...rest: unknown[]) => (ms === fallback ? (held++, 0) : timeout(run, ms, ...rest))) as typeof window.setTimeout;
      document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!.click();
      // The press renders in a microtask at the latest; reading a copy's style starts its fade.
      await Promise.resolve();
      const copies = [...document.querySelectorAll<HTMLElement>('[data-testid="hide-leaving"]')];
      const fades = copies.flatMap((copy) => (getComputedStyle(copy).opacity, copy.getAnimations().filter((a) => (a as CSSAnimation).animationName === "hide-layer-out")));
      for (const fade of fades) {
        fade.pause();
        fade.currentTime = 60;
      }
      if (!copies.length || fades.length !== copies.length) throw new Error(`${copies.length} copies leave, ${fades.length} fade`);
      // A fade no frame has drawn sends no cancel.
      for (let i = 0; i < 2; i++) await new Promise((done) => requestAnimationFrame(done));
      if (held < copies.length) throw new Error(`${copies.length} copies leave, ${held} fallbacks were held: are they still 300 ms?`);
      return copies;
    };
  }, FALLBACK_MS);
}

type Cancelled = { from: number | null; seen: number[]; cancels: number; copies: number; stayed: number };

/** Hides the balances and cancels each leaving figure's fade mid-way by `how`. Every painted frame is read just before
 * paint (a ResizeObserver on a marker resized in each frame): from the moment the cancel takes effect, the opacity of
 * each leaving copy on screen, and in how many frames one is still there once all are cancelled. The copies go, although
 * the fallback never comes. A hidden ancestor shows again in the dispatch of the cancel, before the copy has gone. */
async function cancelMidFade(page: Page, how: "script" | "reduced motion" | "a hidden ancestor"): Promise<Cancelled> {
  type Kept = { __r: Cancelled; __run: boolean };
  await holdHides(page);
  await page.evaluate(async (how) => {
    const w = window as unknown as Kept;
    w.__r = { from: null, seen: [], cancels: 0, copies: 0, stayed: 0 };
    w.__run = true;
    const marker = document.createElement("div");
    marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
    document.body.appendChild(marker);
    new ResizeObserver(() => {
      if (!w.__run || w.__r.from === null) return;
      const left = document.querySelectorAll<HTMLElement>('[data-testid="hide-leaving"]');
      for (const layer of left) if (layer.getClientRects().length) w.__r.seen.push(Number(getComputedStyle(layer).opacity));
      if (left.length && w.__r.cancels === w.__r.copies) w.__r.stayed++;
    }).observe(marker);
    let flip = false;
    const tick = () => {
      flip = !flip;
      marker.style.width = flip ? "2px" : "1px";
      if (w.__run) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", (e) => {
      if (e.matches && w.__r.from === null) w.__r.from = performance.now();
    });
    const leaving = await window.hideHeld!();
    w.__r.copies = leaving.length;
    const card = document.querySelector<HTMLElement>('[data-testid="hero"]')!;
    for (const layer of leaving)
      layer.addEventListener("animationcancel", (e) => {
        if (e.target !== layer) return;
        w.__r.cancels++;
        if (how !== "a hidden ancestor") return;
        card.style.display = "";
        w.__r.from ??= performance.now();
      });
    if (how === "script") {
      for (const layer of leaving) layer.style.animation = "none";
      w.__r.from = performance.now();
    }
    if (how === "a hidden ancestor") card.style.display = "none";
  }, how);
  if (how === "reduced motion") await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  const result = await page.evaluate(async () => {
    const w = window as unknown as Kept;
    for (let i = 0; i < 2; i++) await new Promise((done) => requestAnimationFrame(done));
    w.__run = false;
    window.letFallback!();
    return w.__r;
  });
  await page.emulateMedia({ reducedMotion: "no-preference" });
  return result;
}

for (const how of ["script", "reduced motion", "a hidden ancestor"] as const)
  test(`a leaving figure whose fade is cancelled mid-way (${how}) shows nothing in any frame after and goes at once, not at the fallback`, async ({ page }) => {
    await openPhone(page, "shielded-syncing-pending");
    await ready(page);
    const figures = await shownFigures(page);
    const result = await cancelMidFade(page, how);
    const say = JSON.stringify(result);
    expect(result.cancels, `every leaving copy's fade was cancelled ${say}`).toBe(result.copies);
    expect(result.from, say).not.toBeNull();
    expect(result.stayed, `it goes at once ${say}`).toBeLessThanOrEqual(3);
    expect(result.seen.filter((o) => o > 0), `${how}: a painted frame with a leaving copy above opacity 0 ${say}`).toEqual([]);
    await noFigures(page, figures);
  });

test("the cross-fade itself: the leaving figure starts shown and only fades, the arriving one starts unseen and only rises, and ends shown", async ({ page }) => {
  await openPhone(page, "shielded-syncing-pending");
  await ready(page);
  for (const hide of [true, false]) {
    // Each fade held at set points of its 120 ms: what the keyframes draw there, whatever the frame rate.
    const points = await page.evaluate(async () => {
      document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!.click();
      const amount = document.querySelector<HTMLElement>('[data-testid="hero-amount"]')!;
      let leaving = amount.querySelector<HTMLElement>('[data-testid="hide-leaving"]');
      if (!leaving) {
        await Promise.resolve();
        leaving = amount.querySelector<HTMLElement>('[data-testid="hide-leaving"]')!;
      }
      const arriving = [...amount.querySelectorAll<HTMLElement>(".hide-layer")].find((l) => l !== leaving)!;
      // Reading the style starts both fades now, before any frame can end them.
      getComputedStyle(leaving).opacity;
      getComputedStyle(arriving).opacity;
      const fades = [...leaving.getAnimations(), ...arriving.getAnimations()];
      fades.forEach((a) => a.pause());
      const at = [0, 30, 60, 90, 119].map((t) => {
        fades.forEach((a) => (a.currentTime = t));
        return { t, leaving: Number(getComputedStyle(leaving).opacity), arriving: Number(getComputedStyle(arriving).opacity) };
      });
      fades.forEach((a) => a.play());
      return at;
    });
    const say = `${hide ? "hide" : "show"} ${JSON.stringify(points)}`;
    expect(points[0].leaving, say).toBeGreaterThan(0.99);
    expect(points[0].arriving, say).toBeLessThan(0.01);
    points.forEach((p, i) => {
      if (!i) return;
      expect(p.leaving, say).toBeLessThan(points[i - 1].leaving);
      expect(p.arriving, say).toBeGreaterThan(points[i - 1].arriving);
    });
    expect(points.at(-1)!.leaving, say).toBeLessThan(0.05);
    await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
    const rest = await page.evaluate(() => [...document.querySelectorAll<HTMLElement>('[data-testid="hero-amount"] .hide-layer')].map((l) => getComputedStyle(l).opacity));
    expect(rest, say).toEqual(["1"]);
  }
});

// Every figure a hide takes away goes inside the copy that fades out: in no painted frame is a real
// figure (an amount, a price) anywhere on the card outside the leaving copy.
for (const [state, extra] of [
  ["fiat rows", ""],
  ["fiat rows, Platform unavailable", "&fail=platform_addresses:none"],
] as const)
  test(`${state}: in every frame of a hide, each figure left on the card is inside the copy fading out`, async ({ page }) => {
    await openWithStrip(page, "fiat-testnet-home-rows", extra);
    await expect(page.locator('[data-testid="hero"] .breakdown-fiat').first()).toBeVisible();
    const outside = await page.evaluate(async () => {
      const hero = document.querySelector<HTMLElement>('[data-testid="hero"]')!;
      const found: string[] = [];
      let frames = 0;
      let faded = false;
      let run = true;
      const marker = document.createElement("div");
      marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
      document.body.appendChild(marker);
      // Read just before each paint: every text with a digit on the card, unless inside a leaving copy.
      new ResizeObserver(() => {
        if (!run) return;
        frames++;
        faded = frames > 1 && !hero.querySelector('[data-testid="hide-leaving"]');
        const walk = document.createTreeWalker(hero, NodeFilter.SHOW_TEXT);
        for (let n = walk.nextNode(); n; n = walk.nextNode())
          if (/\d/.test(n.textContent ?? "") && !n.parentElement?.closest('[data-testid="hide-leaving"]')) found.push(n.textContent!.trim());
      }).observe(marker);
      let flip = false;
      const tick = () => {
        flip = !flip;
        marker.style.width = flip ? "2px" : "1px";
        if (run) requestAnimationFrame(tick);
      };
      document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!.click();
      requestAnimationFrame(tick);
      // At least 800 ms, and until a painted frame shows the fade over: a busy machine may paint none for a while.
      const from = performance.now();
      const since = () => performance.now() - from;
      while (since() < 800 || (!faded && since() < 10_000)) await new Promise((done) => setTimeout(done, 50));
      run = false;
      marker.remove();
      return { found: [...new Set(found)], frames, faded };
    });
    expect(outside.faded, `watched to the fade's end: ${JSON.stringify(outside)}`).toBe(true);
    expect(outside.found, JSON.stringify(outside)).toEqual([]);
    await expect(eye(page)).toHaveAttribute("aria-pressed", "true");
  });

// A press that reverses a toggle mid-fade starts a new cross-fade: the copy now leaving (the one that
// was arriving) fades out from there and goes at its own fade's end; its cancelled arrival does not
// end it at once.
for (const first of ["hide", "show"] as const)
  test(`reversing a ${first} mid-fade cross-fades back: the copy leaving runs its fade and goes at its end`, async ({ page }) => {
    await openPhone(page, "shielded-syncing-pending");
    await ready(page);
    if (first === "show") {
      await eye(page).tap();
      await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
    }
    const run = await page.evaluate(async () => {
      const amount = document.querySelector<HTMLElement>('[data-testid="hero-amount"]')!;
      const button = document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!;
      button.click();
      // Once the arriving copy's fade is running (a painted frame or more into it), press again.
      const arriving = () => document.getAnimations().filter((a) => (a as CSSAnimation).animationName === "hide-layer-in");
      for (let i = 0; i < 6; i++) {
        await new Promise((done) => requestAnimationFrame(done));
        if (arriving().length && arriving().every((a) => Number(a.currentTime) > 0)) break;
      }
      const reversing = [...amount.querySelectorAll<HTMLElement>(".hide-layer")].find((l) => l.dataset.testid !== "hide-leaving")!;
      const events: string[] = [];
      for (const type of ["animationend", "animationcancel"])
        reversing.addEventListener(type, (e) => events.push(`${type}:${(e as AnimationEvent).animationName}@${Math.round(performance.now() - t0)}`));
      let gone = null as number | null;
      new MutationObserver(() => {
        if (gone === null && !reversing.isConnected) gone = Math.round(performance.now() - t0);
      }).observe(document.body, { subtree: true, childList: true });
      // Each painted frame, read just before paint: is the reversed copy drawn, and at what opacity.
      const frames: { t: number; drawn: boolean; opacity: number }[] = [];
      const marker = document.createElement("div");
      marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
      document.body.appendChild(marker);
      let on = true;
      new ResizeObserver(() => {
        if (on) frames.push({ t: Math.round(performance.now() - t0), drawn: reversing.isConnected, opacity: reversing.isConnected ? Number(getComputedStyle(reversing).opacity) : 0 });
      }).observe(marker);
      let flip = false;
      const tick = () => {
        flip = !flip;
        marker.style.width = flip ? "2px" : "1px";
        if (on) requestAnimationFrame(tick);
      };
      const t0 = performance.now();
      button.click();
      requestAnimationFrame(tick);
      await new Promise((done) => setTimeout(done, 600));
      on = false;
      marker.remove();
      return { events, gone, frames, leaving: reversing.dataset.testid ?? null };
    });
    const say = JSON.stringify(run);
    expect(run.frames.length, say).toBeGreaterThan(0);
    expect(run.frames[0].drawn, `the reversed copy is drawn in the first frame after the press ${say}`).toBe(true);
    // It stays for its own 120 ms fade (a cancelled arrival ending it went within a frame, 35-90 ms), and
    // an end it gets is its fade out's. A starved WebKit may draw no frame before the fallback takes it.
    expect(run.gone, say).not.toBeNull();
    expect(run.gone!, `it is not taken at once ${say}`).toBeGreaterThanOrEqual(100);
    for (const e of run.events.filter((e) => e.startsWith("animationend"))) expect(e, say).toMatch(/^animationend:hide-layer-out/);
    const drawn = run.frames.filter((f) => f.drawn).map((f) => f.opacity);
    drawn.forEach((o, i) => i && expect(o, say).toBeLessThanOrEqual(drawn[i - 1] + 0.001));
    await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
    await expect(eye(page)).toHaveAttribute("aria-pressed", first === "hide" ? "false" : "true");
  });

test("a copy whose fade was cancelled and that is shown again in that frame fades out from 1 on the next hide", async ({ page }) => {
  await openPhone(page, "shielded-syncing-pending");
  await ready(page);
  await holdHides(page);
  const reused = await page.evaluate(async () => {
    const amount = document.querySelector<HTMLElement>('[data-testid="hero-amount"]')!;
    const button = document.querySelector<HTMLButtonElement>('[data-testid="compact-discreet"]')!;
    const copies = await window.hideHeld!();
    const figures = copies.find((copy) => amount.contains(copy))!;
    // The press to show comes in the dispatch of the cancel, so both land in one render.
    const pressed = new Promise<void>((done) =>
      figures.addEventListener("animationcancel", () => {
        window.letFallback!();
        button.click();
        done();
      }, { once: true }),
    );
    for (const copy of copies) for (const fade of copy.getAnimations()) fade.cancel();
    await pressed;
    // Shown again, with nothing leaving any more.
    while (document.querySelector('[data-testid="hide-leaving"]')) await new Promise((done) => requestAnimationFrame(done));
    const same = amount.querySelector<HTMLElement>(".hide-layer") === figures;
    // Hide again: each frame of the figures' fade, read just before paint.
    const frames: number[] = [];
    const marker = document.createElement("div");
    marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
    document.body.appendChild(marker);
    let on = true;
    new ResizeObserver(() => {
      if (on && figures.isConnected && figures.dataset.testid === "hide-leaving") frames.push(Number(getComputedStyle(figures).opacity));
    }).observe(marker);
    let flip = false;
    const tick = () => {
      flip = !flip;
      marker.style.width = flip ? "2px" : "1px";
      if (on) requestAnimationFrame(tick);
    };
    button.click();
    requestAnimationFrame(tick);
    // The press renders in a microtask; its fade is there once the style is read (or a frame later).
    const fadeOf = () => (getComputedStyle(figures).opacity, figures.getAnimations().find((a) => (a as CSSAnimation).animationName === "hide-layer-out"));
    await Promise.resolve();
    let fade = fadeOf();
    if (!fade) {
      await new Promise((done) => requestAnimationFrame(done));
      fade = fadeOf();
    }
    let start = -1;
    if (fade) {
      const at = fade.currentTime;
      fade.currentTime = 0;
      start = Number(getComputedStyle(figures).opacity);
      fade.currentTime = at;
    }
    await new Promise((done) => setTimeout(done, 400));
    on = false;
    marker.remove();
    return { same, inline: figures.style.animation, fade: !!fade, start, frames };
  });
  const say = JSON.stringify(reused);
  expect(reused.same, `the figures' own element was shown again ${say}`).toBe(true);
  expect(reused.fade, `its next hide runs its fade ${say}`).toBe(true);
  expect(reused.start, `from 1 ${say}`).toBeGreaterThan(0.99);
  const drawn = reused.frames;
  drawn.forEach((o, i) => i && expect(o, say).toBeLessThanOrEqual(drawn[i - 1] + 0.001));
  await expect(page.locator('[data-testid="hide-leaving"]')).toHaveCount(0);
  await expect(eye(page)).toHaveAttribute("aria-pressed", "true");
});
