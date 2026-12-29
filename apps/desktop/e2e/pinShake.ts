import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page } from "@playwright/test";

// A wrong PIN's shake, frame by frame (e2e/mobile/pin-shake.spec.ts, e2e/pin-shake-window.spec.ts).

/** The fixture's wrong PIN (not the wallet's). */
export const WRONG = "000000";

export type Frame = { at: number; t: number; filled: number; count: string | null; shaking: boolean; ended: boolean; boxes: number[]; line: string; title: string; keysOff: boolean };

/** Records each painted frame, read just before paint: a marker resized each frame wakes a
 * ResizeObserver after that frame's animation callbacks and layout. `t` is ms since the refusal's
 * first frame (the entry empty and a shake running; -1 before it), `at` the page's clock, `title` the
 * pad's or its sheet's heading, `ended` that the browser has told of the shake's end (a busy WebKit does so a
 * frame or two after the shake has stopped) or, should it never, that the app's own limit of 400 ms (PinPad.tsx) is
 * past: by a timer that starts where the app's ends, so that a busy page is behind with both, and two frames later, by
 * when what the app's timer changed is drawn. */
export async function startFrames(page: Page, pad: string, status: string) {
  await page.evaluate(
    ({ pad, status }) => {
      const w = window as unknown as { __f: unknown[]; __on: boolean; __t0: number | null };
      let ended = false;
      let shaken: Element | null = null;
      const end = (e: AnimationEvent) => {
        if (e.animationName === "pin-shake" && e.target === shaken) ended = true;
      };
      window.addEventListener("animationend", end, true);
      w.__f = [];
      w.__on = true;
      w.__t0 = null;
      const marker = document.createElement("div");
      marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
      document.body.appendChild(marker);
      const box = (el: Element | null | undefined) => {
        const r = el?.getBoundingClientRect();
        return r ? [r.top, r.left, r.width, r.height] : [];
      };
      new ResizeObserver(() => {
        if (!w.__on) return;
        const dots = document.querySelector<HTMLElement>(`[data-testid="${pad}-dots"]`);
        if (!dots) return;
        const shaking = dots.getAnimations().some((a) => (a as CSSAnimation).animationName === "pin-shake" && a.playState === "running");
        const at = performance.now();
        if (shaking && dots.getAttribute("data-count") === "0" && w.__t0 === null) {
          w.__t0 = at;
          shaken = dots;
          setTimeout(() => setTimeout(() => requestAnimationFrame(() => requestAnimationFrame(() => (ended = true))), 100), 400);
        }
        w.__f.push({
          at,
          t: w.__t0 === null ? -1 : Math.round(at - w.__t0),
          filled: dots.querySelectorAll(".pin-dot.is-filled").length,
          count: dots.getAttribute("data-count"),
          shaking,
          ended,
          boxes: [...box(dots.parentElement), ...box(document.querySelector(`[data-testid="${status}"]`)), ...box(document.querySelector(`[data-testid="${pad}-keys"]`))],
          line: document.querySelector(`[data-testid="${status}"]`)?.textContent ?? "",
          title: (dots.closest(".pin-pad")?.querySelector(".pin-title") ?? dots.closest('[role="dialog"]')?.querySelector("h1, h2"))?.textContent ?? "",
          keysOff: document.querySelector<HTMLButtonElement>(`[data-testid="${pad}-key-1"]`)?.disabled ?? true,
        });
      }).observe(marker);
      let flip = false;
      const tick = () => {
        if (!w.__on) {
          window.removeEventListener("animationend", end, true);
          return marker.remove();
        }
        flip = !flip;
        marker.style.width = flip ? "2px" : "1px";
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    },
    { pad, status },
  );
}

/** The frames so far; after a shake, once one is drawn past its end, which a busy browser may do late (`now`: at once,
 * the shake still running). */
export async function stopFrames(page: Page, now = false) {
  if (!now) await page
    .waitForFunction(() => {
      const w = window as unknown as { __f: Frame[]; __t0: number | null };
      return w.__t0 === null || w.__f.at(-1)?.ended;
    }, undefined, { polling: 50, timeout: 15_000 })
    .catch(() => undefined);
  return page.evaluate(() => {
    const w = window as unknown as { __f: Frame[]; __on: boolean };
    w.__on = false;
    return w.__f;
  });
}

/** Enters the wrong PIN but its last digit, starts recording, then presses the last one. */
export async function refuse(page: Page, pad: string, status: string) {
  for (const d of WRONG.slice(0, -1)) await page.getByTestId(`${pad}-key-${d}`).click();
  await expect(page.getByTestId(`${pad}-dots`)).toHaveAttribute("data-count", String(WRONG.length - 1));
  await startFrames(page, pad, status);
  await page.getByTestId(`${pad}-key-${WRONG.slice(-1)}`).click();
}

/** Every frame from the refusal on: all dots drawn while the shake runs, none once it has `ended`, `data-count` 0 throughout,
 * the line there from the shake's first frame, and nothing moving. */
export function checkShake(frames: Frame[]) {
  const say = JSON.stringify(frames.filter((f) => f.t >= 0).map(({ t, filled, count, shaking, ended, line }) => ({ t, filled, count, shaking, ended, line })).slice(0, 40));
  const after = frames.filter((f) => f.t >= 0);
  expect(after.length, say).toBeGreaterThan(2);
  const before = frames[0];
  for (const f of after) expect(f.count, say).toBe("0");
  for (const f of after.filter((f) => f.shaking)) expect(f.filled, `t=${f.t}: ${say}`).toBe(6);
  const ended = after.findIndex((f) => !f.shaking);
  expect(ended, say).toBeGreaterThan(0);
  expect(after.some((f) => f.ended), `recorded past the shake's end: ${say}`).toBe(true);
  for (const f of after.filter((f) => f.ended)) expect(f.filled, `t=${f.t}: ${say}`).toBe(0);
  expect(after[0].line, say).not.toBe("");
  // The dots row and the keys stay where they were before the refusal; the line (empty before it, its
  // own box then nothing) stays where it is from the shake's first frame.
  const same = (f: Frame, from: Frame, at: number[]) => at.forEach((i) => expect(Math.abs(f.boxes[i] - from.boxes[i]), `box ${i} at t=${f.t}: ${JSON.stringify([from.boxes, f.boxes])}`).toBeLessThanOrEqual(0.5));
  for (const f of frames) same(f, before, [0, 1, 2, 3, 8, 9, 10, 11]);
  for (const f of after) same(f, after[0], [4, 5, 6, 7]);
}

const brief = (frames: Frame[]) => JSON.stringify(frames.map(({ t, filled, count, shaking, ended, keysOff, title }) => ({ t, filled, count, shaking, ended, keysOff, title })).slice(0, 60));

/** From the last key of a refused PIN (recording started before it): all six dots drawn in every frame
 * while it is checked and while it shakes, none once it has `ended`. */
export function checkHeld(frames: Frame[]) {
  const say = brief(frames);
  const last = frames.findIndex((f) => f.count !== String(WRONG.length - 1));
  const end = frames.findIndex((f) => f.t >= 0 && !f.shaking);
  expect(last, say).toBeGreaterThan(0);
  expect(end, say).toBeGreaterThan(last);
  for (const f of frames.slice(last, end)) expect(f.filled, say).toBe(6);
  expect(frames.slice(end).some((f) => f.ended), say).toBe(true);
  for (const f of frames.slice(end).filter((f) => f.ended)) expect(f.filled, say).toBe(0);
}

/** From the last key of an accepted PIN: one run of six dots from the key (while it is checked), then
 * never six again; none in a frame whose keys take input again (unless the screen `opens`: the lock
 * screen keeps its full row until it goes, as before), nor under `next` (the step it leads to). */
export function checkAccepted(frames: Frame[], next?: string, opens = false) {
  const say = brief(frames);
  const last = frames.findIndex((f) => f.count !== String(WRONG.length - 1));
  expect(last, say).toBeGreaterThan(0);
  const after = frames.slice(last);
  const run = after.findIndex((f) => f.filled !== 6);
  for (const f of run < 0 ? [] : after.slice(run)) expect(f.filled, say).not.toBe(6);
  const answered = after.findIndex((f) => f.keysOff);
  if (!opens) for (const f of answered < 0 ? [] : after.slice(answered).filter((f) => !f.keysOff)) expect(f.filled, say).toBe(0);
  if (next) for (const f of after.filter((f) => f.title.includes(next))) expect(f.filled, say).toBe(0);
}

/** Presses `key` `ms` into the shake (by the shake's own clock) and returns the page's time of the press. */
export function pressInto(page: Page, pad: string, key: string, ms: number) {
  return page.evaluate(
    async ({ pad, key, ms }) => {
      const dots = () => document.querySelector<HTMLElement>(`[data-testid="${pad}-dots"]`)!;
      const shake = () => dots().getAnimations().find((a) => (a as CSSAnimation).animationName === "pin-shake");
      for (let i = 0; i < 120 && !shake(); i++) await new Promise((r) => requestAnimationFrame(r));
      const start = performance.now() - Number(shake()!.currentTime);
      await new Promise((r) => setTimeout(r, Math.max(0, start + ms - performance.now())));
      document.querySelector<HTMLButtonElement>(`[data-testid="${pad}-key-${key}"]`)!.click();
      const at = performance.now();
      return { at, into: Math.round(at - start) };
    },
    { pad, key, ms },
  );
}

/** Every frame painted after the press: exactly its own dot, and the entry counts it. */
export function checkOneDot(frames: Frame[], at: number, into: number) {
  const later = frames.filter((f) => f.at > at);
  const say = `pressed ${into} ms into the shake: ${JSON.stringify(frames.filter((f) => f.t >= 0).map(({ t, filled, count }) => ({ t, filled, count })).slice(0, 40))}`;
  expect(later.length, say).toBeGreaterThan(1);
  for (const f of later) {
    expect(f.filled, say).toBe(1);
    expect(f.count, say).toBe("1");
  }
}

/** For shots: holds the next 400 ms timeouts (the kept dots' fallback on the head; none on main) and
 * every animation in the pad at `ms`, so a frame of the shake can be shot as it is drawn. */
export function holdAt(page: Page, pad: string, ms: number) {
  return page.evaluate(
    async ({ pad, ms }) => {
      const dots = () => document.querySelector<HTMLElement>(`[data-testid="${pad}-dots"]`)!;
      const shake = () => dots().getAnimations().find((a) => (a as CSSAnimation).animationName === "pin-shake");
      for (let i = 0; i < 120 && !shake(); i++) await new Promise((r) => requestAnimationFrame(r));
      const held = shake();
      for (const a of dots().parentElement!.getAnimations({ subtree: true })) {
        if (a !== held && ms >= Number(a.effect?.getComputedTiming().endTime ?? 0)) a.finish();
        else {
          a.pause();
          a.currentTime = ms;
        }
      }
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      return { held: held ? Number(held.currentTime) : null, transform: getComputedStyle(dots()).transform, filled: dots().querySelectorAll(".pin-dot.is-filled").length };
    },
    { pad, ms },
  );
}

/** Installs, before the app loads, a hold on 400 ms timeouts while `__dwHold400` is set. */
export const holdTimers = (page: Page) =>
  page.addInitScript(() => {
    const w = window as unknown as { __dwHold400?: boolean; __dwHeld: (() => void)[] };
    w.__dwHeld = [];
    const real = window.setTimeout.bind(window);
    window.setTimeout = ((fn: TimerHandler, ms?: number, ...rest: unknown[]) => {
      if (w.__dwHold400 && ms === 400 && typeof fn === "function") {
        w.__dwHeld.push(() => (fn as (...a: unknown[]) => void)(...rest));
        return 0;
      }
      return real(fn, ms, ...rest);
    }) as typeof window.setTimeout;
  });

/** Ends every held animation in the pad and runs the held timeouts. */
export const release = (page: Page, pad: string) =>
  page.evaluate((pad) => {
    const w = window as unknown as { __dwHold400?: boolean; __dwHeld: (() => void)[] };
    w.__dwHold400 = false;
    for (const a of document.querySelector(`[data-testid="${pad}-dots"]`)!.parentElement!.getAnimations({ subtree: true })) a.finish();
    for (const fn of w.__dwHeld.splice(0)) fn();
  }, pad);

/** Shoots the lock screen's refusal at 0, 120 and 240 ms into the shake and after it, into `dir` as
 * `<tag>-<frame>.png`, with `<tag>.json` holding the boxes to crop by and what each hold drew. The 400 ms
 * timeouts are held from before the refusal (`holdTimers` installed before the page loaded). */
export async function shootStrip(page: Page, dir: string, tag: string) {
  await page.evaluate(() => void ((window as unknown as { __dwHold400: boolean }).__dwHold400 = true));
  await refuse(page, "lock-pin", "lock-error");
  await stopFrames(page, true);
  mkdirSync(dir, { recursive: true });
  const held: Awaited<ReturnType<typeof holdAt>>[] = [];
  for (const ms of [0, 120, 240]) {
    held.push(await holdAt(page, "lock-pin", ms));
    expect(held.at(-1)!.held, `the shake, held at ${ms} ms`).not.toBeNull();
    await page.screenshot({ path: join(dir, `${tag}-${ms}.png`) });
  }
  const boxes = await page.evaluate(() => {
    const r = (s: string) => document.querySelector(s)!.getBoundingClientRect().toJSON();
    return { dots: r(".pin-dots-wrap"), line: r('[data-testid="lock-error"]'), keys: r('[data-testid="lock-pin-keys"]') };
  });
  writeFileSync(join(dir, `${tag}.json`), JSON.stringify({ ...boxes, held }));
  await release(page, "lock-pin");
  await page.waitForTimeout(500);
  await expect(page.getByTestId("lock-pin-dots").locator(".is-filled")).toHaveCount(0);
  await page.screenshot({ path: join(dir, `${tag}-after.png`) });
}
