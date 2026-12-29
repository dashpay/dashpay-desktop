import { expect, test, type Page } from "./base";
import { armed } from "../helpers";
import { fromMore, openPhone, settle } from "./phone";

// A phone's CoinJoin page says no more than it must: no line on what mixing is, none under Stop.
// What those lines said is still said where it counts, and a later edit cannot drop it unseen:
// the fee before any mix starts (the line under the amount, and the explainer before a first
// start), and that stopping keeps mixed coins (Stop's question). The card keeps one height from off
// through the start, so starting a mix moves nothing under it; once the mixer reports a status line
// the card grows by that line, as on main, and shrinks again at stop.

const FEE_LINE = /^Mixes until [\d.]+ tDASH is mixed\. Moves up to [\d.]+ tDASH into CoinJoin, plus fees\.$/;
const GONE = ["harder to trace. Each round", "Stopping leaves coins"];

async function coinJoin(page: Page, scenario = "funded", extra = "") {
  await openPhone(page, scenario, "light", `&coinjoin=on${extra}`);
  await fromMore(page, "coinJoin");
  await page.getByTestId("coinjoin-status").waitFor();
  await settle(page);
}

async function noGoneLines(page: Page) {
  const text = await page.getByTestId("page-coinJoin").innerText();
  for (const line of GONE) expect(text).not.toContain(line);
}

test("a first start: the fee is said under the amount, then by the explainer Mix opens", async ({ page }) => {
  await coinJoin(page);
  await noGoneLines(page);
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("mix-amount-line")).toHaveText(FEE_LINE);
  await page.getByTestId("mix-amount-start").tap();
  const explainer = page.getByTestId("coinjoin-explainer");
  await expect(explainer).toContainText("Mixing can take hours and pays small network fees.");
  await armed(page.getByTestId("coinjoin-explainer-start"));
  await page.getByTestId("coinjoin-explainer-start").tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await noGoneLines(page);
});

test("a later start, the explainer already seen: the line under the amount still says the fee before Mix", async ({ page }) => {
  await coinJoin(page);
  await page.getByTestId("coinjoin-explainer-open").tap();
  await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
  await expect(page.getByTestId("coinjoin-explainer")).toHaveCount(0);
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("mix-amount-line")).toHaveText(FEE_LINE);
  await page.getByTestId("mix-amount-start").tap();
  // Seen once, the press starts mixing at once: the line above was the last word before it.
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await expect(page.getByTestId("coinjoin-explainer")).toHaveCount(0);
});

test("Stop asks first, and its question says the coins mixed so far stay mixed", async ({ page }) => {
  await coinJoin(page);
  await page.getByTestId("coinjoin-explainer-open").tap();
  await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
  await page.getByTestId("mix-amount-amount").fill("3");
  await page.getByTestId("mix-amount-start").tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await page.getByTestId("coinjoin-action").tap();
  const confirm = page.getByTestId("coinjoin-stop-confirm");
  await confirm.waitFor();
  await expect(page.getByRole("alertdialog").or(page.getByRole("dialog")).filter({ has: confirm })).toContainText("Coins mixed so far stay mixed.");
});

// At the smallest phone with the largest text, and a common one: the status card's box and the
// form under it stay put from off to typed, running and stopped, and Mix and Stop share one place.
for (const [width, height, scale] of [
  [360, 640, "1.3"],
  [360, 740, "1"],
] as const)
  test(`the card keeps one height and Mix or Stop its place from off through the start, and stopped at once (${width}×${height}, text ×${scale})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await coinJoin(page, "funded", `&textScale=${scale}`);
    const at = async () => {
      await settle(page);
      const card = (await page.getByTestId("coinjoin-status").boundingBox())!;
      const form = (await page.getByTestId("coinjoin-mix-amount").boundingBox())!;
      const button = (await page.locator('[data-testid="mix-amount-start"], [data-testid="coinjoin-action"]').first().boundingBox())!;
      return { card: card.height, gap: Math.round((form.y - card.y) * 10) / 10, button: button.y };
    };
    const rest = await at();
    await page.getByTestId("coinjoin-explainer-open").tap();
    await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
    await page.getByTestId("mix-amount-amount").fill("3");
    await page.keyboard.press("Escape");
    await page.locator("body").evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    expect((await at()).card, "typed").toBe(rest.card);
    await page.getByTestId("mix-amount-start").tap();
    await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
    expect(await at(), "running").toEqual(rest);
    await page.getByTestId("coinjoin-action").tap();
    await page.getByTestId("coinjoin-stop-confirm").tap();
    await expect(page.getByTestId("coinjoin-status")).not.toHaveAttribute("data-state", /^(starting|mixing|stopping)$/);
    expect(await at(), "stopped").toEqual(rest);
    // Stopped with coins still in CoinJoin: the same card, and Mix where it was.
    await coinJoin(page, "coinjoin-resume", `&textScale=${scale}`);
    const held = await at();
    expect(held.card, "with coins in CoinJoin").toBe(rest.card);
    expect(held.button, "Mix with coins in CoinJoin").toBe(rest.button);
  });

// Off, the mark and "Mixing is off" sit centred in the card: as far from its top padding edge as from
// its bottom one. The room the card holds says nothing (no text to find) and is no wider than the card.
for (const [width, height, scale] of [
  [360, 640, "1.3"],
  [360, 740, "1"],
] as const)
  test(`off, the mark and the title sit centred in the card's height (${width}×${height}, text ×${scale})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await coinJoin(page, "funded", `&textScale=${scale}`);
    const m = await page.getByTestId("coinjoin-status").evaluate((card) => {
      const s = getComputedStyle(card);
      const box = card.getBoundingClientRect();
      const mark = card.querySelector(".coinjoin-status-icon")!.getBoundingClientRect();
      const title = card.querySelector('[data-testid="coinjoin-status-title"]')!.getBoundingClientRect();
      const room = card.querySelector('[data-testid="coinjoin-facts-room"]')!;
      const rows = [...room.children].map((r) => r.getBoundingClientRect());
      return {
        above: mark.top - (box.top + parseFloat(s.paddingTop)),
        below: box.bottom - parseFloat(s.paddingBottom) - title.bottom,
        text: room.textContent!.trim(),
        widest: Math.max(...rows.map((r) => r.right)) - box.right,
        hidden: getComputedStyle(rows.length ? room.children[0] : room).visibility,
      };
    });
    expect(Math.abs(m.above - m.below), `above ${m.above}, below ${m.below}`).toBeLessThanOrEqual(1);
    expect(m.text).toBe("");
    expect(m.widest).toBeLessThanOrEqual(0.5);
    expect(m.hidden).toBe("hidden");
  });

/** Every frame from now on: the card's box and the boxes under it, and the title's top. */
async function recordFrames(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __cj: { below: string; title: number }[]; __cjRun: boolean };
    w.__cj = [];
    w.__cjRun = true;
    const r = (sel: string) => {
      const b = document.querySelector(sel)?.getBoundingClientRect();
      return b ? `${b.left.toFixed(1)},${b.top.toFixed(1)},${b.width.toFixed(1)},${b.height.toFixed(1)}` : "none";
    };
    const sample = () => {
      const below = ['[data-testid="coinjoin-status"]', '[data-testid="coinjoin-mix-amount"]', '[data-testid="coinjoin-more"]', ".page-coinJoin .action-bar"].map(r).join("|");
      const title = document.querySelector('[data-testid="coinjoin-status-title"]')!.getBoundingClientRect().top;
      w.__cj.push({ below, title: Math.round(title * 10) / 10 });
      if (w.__cjRun) requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  });
  await page.waitForFunction(() => (window as unknown as { __cj: unknown[] }).__cj.length >= 3);
}

type Rise = { running: boolean; length: number; way: number[]; ended: boolean };

/** The title's glide from now on: whether it runs when it begins, how long it takes, the title's top at its start, a
 * quarter, half, three quarters and its end, and whether it ends by itself. Asked of the glide, not of painted frames:
 * the first time a fresh WebKit draws a running mix it paints nothing for longer than the glide takes. */
async function recordRise(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __rise: Rise[] };
    w.__rise = [];
    const title = document.querySelector('[data-testid="coinjoin-status-title"]')!;
    const moves = (e: Event) => (e.target as Element).contains(title) && (e as TransitionEvent).propertyName === "transform";
    document.addEventListener("transitionrun", (e) => {
      if (!moves(e)) return;
      const glide = (e.target as Element).getAnimations().find((a) => (a as CSSTransition).transitionProperty === "transform");
      // Over before it was told of, on a page that stood still.
      if (!glide) return void w.__rise.push({ running: false, length: 0, way: [], ended: false });
      const [at, length] = [glide.currentTime, glide.effect!.getComputedTiming().duration as number];
      const rise: Rise = { running: glide.playState === "running", length, way: [], ended: false };
      // One ms before its end: at the end it would be over.
      for (const t of [0, length / 4, length / 2, (3 * length) / 4, length - 1]) {
        glide.currentTime = t;
        rise.way.push(title.getBoundingClientRect().top);
      }
      // Still running from where it was: nothing here starts or ends it.
      glide.currentTime = at;
      w.__rise.push(rise);
    });
    document.addEventListener("transitionend", (e) => {
      if (moves(e)) w.__rise.at(-1)!.ended = true;
    });
  });
}

async function stopFrames(page: Page) {
  const n = await page.evaluate(() => (window as unknown as { __cj: unknown[] }).__cj.length);
  await page.waitForFunction((k) => (window as unknown as { __cj: unknown[] }).__cj.length >= k + 20, n);
  return page.evaluate(() => {
    const w = window as unknown as { __cj: { below: string; title: number }[]; __cjRun: boolean };
    w.__cjRun = false;
    return w.__cj;
  });
}

// Starting a mix moves nothing outside the card in any frame. Inside it, the title rises to its
// place over the progress: in a glide with motion, at once with reduced motion.
for (const reduced of [false, true])
  test(`a mix starting: the card and all under it hold still in every frame; the title ${reduced ? "moves at once (reduced motion)" : "glides up"}`, async ({ page }) => {
    if (reduced) await page.emulateMedia({ reducedMotion: "reduce" });
    await coinJoin(page);
    await page.getByTestId("coinjoin-explainer-open").tap();
    await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
    await expect(page.getByTestId("coinjoin-explainer")).toHaveCount(0);
    await settle(page);
    await recordRise(page);
    await recordFrames(page);
    await page.getByTestId("mix-amount-start").tap();
    await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
    const rises = () => page.evaluate(() => (window as unknown as { __rise: Rise[] }).__rise);
    if (!reduced) await expect.poll(async () => (await rises()).map((r) => r.ended), "the title glides once, and to its end").toEqual([true]);
    const frames = await stopFrames(page);
    // The links under the form gain Session details at their end (as on main): their place holds.
    const below = frames.map((f) => {
      const [card, form, links] = f.below.split("|");
      return [card, form, links.split(",").slice(0, 2).join(",")].join("|");
    });
    expect([...new Set(below)], "the card and the cards under it").toEqual([below[0]]);
    const bar = new Set(frames.map((f) => f.below.split("|")[3]));
    expect(bar.size, "Mix and Stop's bar").toBe(1);
    const tops = frames.map((f) => f.title);
    const [first, last] = [frames[0].title, frames.at(-1)!.title];
    expect(last, "the title ends higher than it was off").toBeLessThan(first);
    if (reduced) {
      expect(tops.filter((t) => t !== first && t !== last), "no frame between off and running").toEqual([]);
      expect(await rises(), "no glide").toEqual([]);
      return;
    }
    const [{ running, length, way }] = await rises();
    expect(running, "the glide runs as it begins").toBe(true);
    expect(length, "its length in ms: long enough to be seen").toBeGreaterThanOrEqual(150);
    expect(Math.abs(way[0] - first), `it starts where the title stood (${way[0]}, ${first})`).toBeLessThanOrEqual(0.5);
    expect(Math.abs(way.at(-1)! - last), `it ends where the title stays (${way.at(-1)}, ${last})`).toBeLessThanOrEqual(0.5);
    for (const [i, top] of way.entries()) if (i > 0) expect(way[i - 1] - top, `the title rises all the way: ${way.join(" ")}`).toBeGreaterThan(0);
    expect(tops, "no painted frame goes back or past its place").toEqual([...tops].sort((a, b) => b - a));
  });

/** From now on, each frame the CoinJoin card is drawn: its state and its title's top. */
async function recordCard(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __card: string[] };
    w.__card = [];
    const sample = () => {
      const card = document.querySelector('[data-testid="coinjoin-status"]');
      if (card) w.__card.push(`${card.getAttribute("data-state")}@${Math.round(card.querySelector('[data-testid="coinjoin-status-title"]')!.getBoundingClientRect().top * 10) / 10}`);
      requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  });
}

// The status is read app-wide on a phone: a page opened while it is known draws its final layout from
// the first frame. Opened off, it is centred at once; opened while a mix runs, the title is in its
// running place at once and never moves.
test("opened with its status known, the page's first frame is that status's layout: off, and while a mix runs", async ({ page }) => {
  await coinJoin(page);
  await recordCard(page);
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "coinJoin");
  await settle(page);
  const off = [...new Set(await page.evaluate(() => (window as unknown as { __card: string[] }).__card))];
  expect(off.length, off.join(" ")).toBe(1);
  expect(off[0]).not.toMatch(/^loading@/);
  await page.getByTestId("coinjoin-explainer-open").tap();
  await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
  await page.getByTestId("mix-amount-start").tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveCount(0);
  await recordCard(page);
  await fromMore(page, "coinJoin");
  await settle(page);
  const running = [...new Set(await page.evaluate(() => (window as unknown as { __card: string[] }).__card))];
  expect(running.length, running.join(" ")).toBe(1);
  expect(running[0]).toMatch(/^(starting|mixing)@/);
});

// A stop that fails says so in the card, under the title; once the mixer is off anyway (it stopped,
// or ended), the line stays where it is drawn, whole, inside the card's padding, as on main: 12 px
// above the card's bottom padding edge.
for (const [width, height, scale] of [
  [360, 640, "1.3"],
  [360, 740, "1"],
] as const)
  test(`a stop that failed keeps its line whole inside the card, off as while running (${width}×${height}, text ×${scale})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await coinJoin(page, "funded", `&textScale=${scale}&fail=stop_mixing:none`);
    await page.getByTestId("coinjoin-explainer-open").tap();
    await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
    await page.getByTestId("mix-amount-start").tap();
    await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
    await page.getByTestId("coinjoin-action").tap();
    await page.getByTestId("coinjoin-stop-confirm").tap();
    await page.getByTestId("coinjoin-problem").waitFor();
    const line = () =>
      page.getByTestId("coinjoin-status").evaluate((card) => {
        const s = getComputedStyle(card);
        const box = card.getBoundingClientRect();
        const p = card.querySelector('[data-testid="coinjoin-problem"]')!.getBoundingClientRect();
        return { above: Math.round((p.top - box.top - parseFloat(s.paddingTop)) * 10) / 10, below: Math.round((box.bottom - parseFloat(s.paddingBottom) - p.bottom) * 10) / 10 };
      });
    await settle(page);
    const running = await line();
    expect(running.below).toBe(12);
    // The mixer ends up off all the same: the card takes its off layout, the line stays.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const id = f.world.wallets[0].summary.walletId;
      f.world.coinjoin.mixers[id] = { ...f.world.coinjoin.mixers[id], state: "idle", status: { kind: "idle" }, sessions: [] } as never;
      f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: id });
    });
    await expect(page.getByTestId("coinjoin-facts-room")).toHaveCount(1);
    await expect(page.getByTestId("coinjoin-problem")).toBeVisible();
    await settle(page);
    await page.waitForTimeout(300);
    const off = await line();
    expect(off.above).toBeGreaterThanOrEqual(0);
    expect(off.below).toBe(12);
  });

// Past the start window the mixer reports a status line, and the card grows by it, as on main, and
// shrinks again at stop. Its heights there are main's, so a later change cannot make them worse:
// 231 px at 360×740 (×1), 281.9 px at 360×640 (×1.3), where the queue line takes two lines.
for (const [width, height, scale, main] of [
  [360, 740, "1", 231],
  [360, 640, "1.3", 281.9],
] as const)
  test(`mixing past the start, the card is main's height with its status line (${width}×${height}, text ×${scale})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await coinJoin(page, "coinjoin-mixing", `&textScale=${scale}`);
    await expect(page.getByTestId("coinjoin-status-line")).toBeVisible();
    const h = await page.getByTestId("coinjoin-status").evaluate((c) => Math.round(c.getBoundingClientRect().height * 10) / 10);
    expect(h).toBe(main);
  });
