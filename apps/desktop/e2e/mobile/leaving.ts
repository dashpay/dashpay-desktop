import { expect, test, type Locator, type Page } from "./base";
import { belowOf, type Surface } from "./removedRows";

// Watching a row the user removed leave (components/leavingRows.tsx), frame by frame: shared by the phone's motion specs.
export interface Left {
  what: string;
  /** The height it collapses from, and how many of its elements are drawn, in its first closing frame. */
  start: number;
  drawn: number;
  inert: boolean;
  hidden: boolean;
  testIds: number;
  animations: string[];
  at: number;
  gone: number | null;
}

/** Records each element that starts to leave: how it is in its first closing frame, and when it went. */
export function watchLeaving(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __left: Left[] };
    w.__left = [];
    const seen = new Map<Element, Left>();
    new MutationObserver(() => {
      for (const el of document.querySelectorAll("[data-collapsing]"))
        if (!seen.has(el)) {
          const entry = {
            start: parseFloat((el as HTMLElement).style.getPropertyValue("--leave-height")),
            drawn: [...el.querySelectorAll("*")].filter((e) => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden").length,
            what: `${el.tagName.toLowerCase()}.${el.className} ${el.getAttribute("data-contact") ?? el.querySelector("[data-contact]")?.getAttribute("data-contact") ?? el.textContent?.slice(0, 40) ?? ""}`,
            inert: (el as HTMLElement).inert,
            hidden: el.getAttribute("aria-hidden") === "true",
            testIds: (el.hasAttribute("data-testid") ? 1 : 0) + el.querySelectorAll("[data-testid]").length,
            animations: el.getAnimations().map((a) => (a as CSSAnimation).animationName),
            at: performance.now(),
            gone: null,
          };
          seen.set(el, entry);
          w.__left.push(entry);
        }
      for (const [el, entry] of seen) if (!el.isConnected && entry.gone === null) entry.gone = performance.now();
    }).observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-collapsing"] });
  });
}
export const lefts = (page: Page) => page.evaluate(() => (window as unknown as { __left: Left[] }).__left);

/** Every painted frame from now (read after layout, before paint): its time, the leaving row's height (or null)
 * and how far what follows moves per pixel of that height (its gap taken up with it), the box of the element
 * that stood under the removed row (against what holds it, and on screen), where the page is scrolled, and how
 * many elements match `count`. */
export function watchFrames(below: Locator, count = "") {
  return below.evaluate((el, count) => {
    const w = window as unknown as { __frames: { leaving: number | null; share: number | null; rest: number | null; at: number; top: number; vtop: number; left: number; right: number; scroll: number; count: number; after: string | null }[]; __stop: boolean };
    w.__frames = [];
    w.__stop = false;
    const ro = new ResizeObserver((entries) => {
      for (const e of entries) {
        ro.unobserve(e.target);
        e.target.remove();
      }
      const leaving = document.querySelector("[data-collapsing]");
      const r = el.getBoundingClientRect();
      // Against what holds it (the nearest box, and its content if it scrolls): a sheet fitted to its rows shrinks
      // from its top edge. Drawn anew, it shows as no box at all (NaN), not as a stall.
      let holder = el.parentElement;
      while (holder && getComputedStyle(holder).display === "contents") holder = holder.parentElement;
      const from = holder ? holder.getBoundingClientRect().top - holder.scrollTop : NaN;
      const px = (name: string) => parseFloat((leaving as HTMLElement | null)?.style.getPropertyValue(name) ?? "");
      const share = leaving ? (px("--leave-height") + px("--leave-gap")) / px("--leave-height") : null;
      // What the collapse still has to take: what is left of the row and its margins, down to the end's (none above,
      // its gap taken up below), and the room its holder gives it while that goes with it.
      const rest = (() => {
        if (!leaving) return null;
        const style = getComputedStyle(leaving);
        const gap = parseFloat(style.getPropertyValue("--leave-gap")) || 0;
        const holder = leaving.parentElement;
        const room = holder && holder.getAnimations().length > 0 ? parseFloat(getComputedStyle(holder).paddingTop) : 0;
        return leaving.getBoundingClientRect().height + parseFloat(style.marginTop) + parseFloat(style.marginBottom) + gap + room;
      })();
      const scroller = document.querySelector(".app-pages main") ?? document.scrollingElement!;
      w.__frames.push({
        leaving: leaving ? leaving.getBoundingClientRect().height : null,
        share: share !== null && Number.isFinite(share) ? share : null,
        rest: rest !== null && Number.isFinite(rest) ? rest : null,
        at: performance.now(),
        top: r.top - from,
        vtop: el.isConnected ? r.top : NaN,
        left: r.left,
        right: r.right,
        scroll: scroller.scrollTop,
        count: count ? document.querySelectorAll(count).length : 0,
        // What the first match stands after (its previous sibling's test id).
        after: count ? (document.querySelector(count)?.previousElementSibling?.getAttribute("data-testid") ?? null) : null,
      });
    });
    const tick = () => {
      if (w.__stop) return;
      const probe = document.createElement("i");
      probe.style.cssText = "position:fixed;width:1px;height:1px;pointer-events:none";
      document.body.append(probe);
      ro.observe(probe);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, count);
}
export type Frame = Awaited<ReturnType<typeof frames>>[number];

/** Between the last frame drawn with the row and the first without it, how far `value` moves beyond what was still
 * to go: the row's height left in that frame (none, unless frames were dropped), its gap's share with it, the gap above
 * it and its holder's room going with it. */
export function endJump(during: Frame[], value: (f: Frame) => number) {
  const last = during.at(-2)!;
  return Math.abs(value(during.at(-1)!) - value(last) + (last.rest ?? last.leaving! * (last.share ?? 1)));
}

export const frames = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __frames: { leaving: number | null; share: number | null; rest: number | null; at: number; top: number; vtop: number; left: number; right: number; scroll: number; count: number; after: string | null }[]; __stop: boolean };
    w.__stop = true;
    return w.__frames;
  });

/** The frames, once one is drawn without the leaving row after the last one with it; or, when no frame drew the
 * row leaving at all, two after it went. */
export async function framesPastIt(page: Page) {
  const state = () =>
    page.evaluate(() => {
      const f = (window as unknown as { __frames: { leaving: number | null; at: number }[] }).__frames;
      const gone = (window as unknown as { __left?: { gone: number | null }[] }).__left?.[0]?.gone ?? null;
      const last = f.findLastIndex((x) => x.leaving !== null);
      if (last >= 0 && f.length > last + 1) return "past it";
      if (last < 0 && gone !== null && f.filter((x) => x.at > gone).length >= 2) return "past it";
      return `${f.length} frames, last with the row ${last}, gone ${gone}, rows leaving now ${document.querySelectorAll("[data-collapsing]").length}`;
    });
  await expect.poll(state, { timeout: 10_000 }).toBe("past it");
  return frames(page);
}

/** The frames that drew the collapse (with `before` frames ahead of it) and the first one after; `null` when none
 * drew it: under load the first frame after the re-read can come after the collapse's own backstop ended it, which
 * is main's one-frame removal, so there is nothing to look at frame by frame. */
export function collapseFrames(shot: Frame[], before = 0): Frame[] | null {
  const first = shot.findIndex((f) => f.leaving !== null);
  if (first < 0) {
    test.info().annotations.push({ type: "no frame drew the collapse", description: "the page drew no frame before the collapse's backstop ended it (a starved box): checked as a one-frame removal" });
    return null;
  }
  return shot.slice(Math.max(0, first - before), shot.findLastIndex((f) => f.leaving !== null) + 2);
}

/** Puts off the end of whatever leaves: its collapse paused, its own timer never set. */
export function holdLeaving(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __restore: () => void; __hold: MutationObserver };
    const timeout = window.setTimeout;
    window.setTimeout = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => (ms === 300 ? 0 : timeout(f, ms, ...rest))) as typeof setTimeout;
    w.__restore = () => void (window.setTimeout = timeout);
    w.__hold = new MutationObserver(() => {
      for (const el of document.querySelectorAll("[data-collapsing]")) for (const a of el.getAnimations()) a.pause();
    });
    w.__hold.observe(document.body, { childList: true, subtree: true, attributes: true });
  });
}
export function endLeaving(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __restore: () => void; __hold: MutationObserver };
    w.__hold.disconnect();
    w.__restore();
    for (const el of document.querySelectorAll("[data-collapsing]")) for (const a of el.getAnimations()) a.finish();
  });
}

/** Removes `s`'s row and checks how it went (what stands under it is `under`, or found from the row): one leaving, in its first frame inert and hidden from assistive
 * tech, nothing in it found by test id, collapsing; the element under it moving up with the collapse, and still
 * in the frame after the row is gone (no second jump); nothing moved sideways. */
export async function removeAndWatch(page: Page, s: Surface, under?: Locator) {
  // As drawn before: its height, and how many of its elements are drawn (none is shown that was hidden).
  const drawnBefore = await s.row(page).evaluate((el) => ({
    height: el.getBoundingClientRect().height,
    drawn: [...el.querySelectorAll("*")].filter((e) => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden").length,
  }));
  const below = under ?? (await belowOf(page, s.row(page)));
  // Against what holds it, as the frames are read: a sheet fitted to its rows shrinks from its top edge.
  const inParent = () =>
    below.evaluate((el) => {
      let holder = el.parentElement;
      while (holder && getComputedStyle(holder).display === "contents") holder = holder.parentElement;
      return el.getBoundingClientRect().top - (holder ? holder.getBoundingClientRect().top - holder.scrollTop : NaN);
    });
  const beforeInParent = await inParent();
  await watchLeaving(page);
  await watchFrames(below);
  await s.remove(page);
  await expect.poll(async () => (await lefts(page)).length, { message: "the row leaves by collapsing" }).toBe(1);
  await expect.poll(async () => (await lefts(page))[0].gone !== null).toBe(true);
  const shot = await framesPastIt(page);
  const [left] = await lefts(page);
  expect(left).toMatchObject({ inert: true, hidden: true, testIds: 0 });
  expect(left.start, "it collapses from its height as drawn").toBeCloseTo(drawnBefore.height, 0);
  expect(left.drawn, "nothing in it is shown that was hidden").toBe(drawnBefore.drawn);
  expect(left.animations).toContain("compact-row-leave");
  expect(left.gone! - left.at).toBeLessThan(600);
  // The frames the row was drawn leaving, and the first one after.
  const during = collapseFrames(shot);
  if (!during) {
    expect(beforeInParent - (await inParent()), "it went, and what was below it moved up in its list").toBeGreaterThan(8);
    return;
  }
  for (let i = 1; i < during.length; i++) expect(during[i].top, `frame ${i}: the rows below only move up`).toBeLessThanOrEqual(during[i - 1].top + 0.5);
  // On screen too: a page pulled back by its scroll would show here.
  for (let i = 1; i < during.length; i++) expect(during[i].vtop, `frame ${i}: on screen the rows below never move down ${JSON.stringify(during.map((f) => [f.leaving, f.vtop, f.scroll]))}`).toBeLessThanOrEqual(during[i - 1].vtop + 1);
  // The last frame with the row and the first without it: no jump at the end.
  expect(endJump(during, (f) => f.top), `no second jump as the row goes: ${left.what} ${JSON.stringify(during.map((f) => [f.leaving, f.share, f.rest, f.top, Math.round(f.at)]))}`).toBeLessThanOrEqual(1.5);
  // It moved, over several frames, as far as the row took.
  expect(beforeInParent - during.at(-1)!.top, "it moved up in its list as far as the row took").toBeGreaterThan(8);
  // Unless the page dropped frames during it (50 ms or more between two it drew), one of them is between.
  const starved = during.some((f, i) => i > 0 && f.at - during[i - 1].at >= 50);
  if (!starved) expect(during.filter((f) => f.top < during[0].top - 0.5 && f.top > during.at(-1)!.top + 0.5).length, `frames in between: ${JSON.stringify(during.map((f) => [f.leaving, f.top, Math.round(f.at)]))}`).toBeGreaterThanOrEqual(1);
  for (const f of during) expect([f.left, f.right]).toEqual([during[0].left, during[0].right]);
}

/** Every frame from now (read in a task after each rAF), until `places` stops it: the top of each of `sels` (null
 * when absent). */
export function watchPlaces(page: Page, sels: string[]) {
  return page.evaluate((sels) => {
    const w = window as unknown as { __places: (number | null)[][]; __placesStop: boolean };
    w.__places = [];
    w.__placesStop = false;
    const read = () => {
      if (w.__placesStop) return;
      w.__places.push(sels.map((sel) => document.querySelector(sel)?.getBoundingClientRect().top ?? null));
      requestAnimationFrame(() => setTimeout(read, 0));
    };
    requestAnimationFrame(() => setTimeout(read, 0));
  }, sels);
}
/** The frames, once the first of the watched elements has been drawn for `after` frames (however long the flow
 * before it took). */
export const places = async (page: Page, after = 30) => {
  await page.waitForFunction(
    (after) => {
      const f = (window as unknown as { __places: (number | null)[][] }).__places;
      const first = f.findIndex((x) => x[0] !== null);
      return first >= 0 && f.length >= first + after;
    },
    after,
    { timeout: 20_000 },
  );
  return page.evaluate(() => {
    const w = window as unknown as { __places: (number | null)[][]; __placesStop: boolean };
    w.__placesStop = true;
    return w.__places;
  });
};
