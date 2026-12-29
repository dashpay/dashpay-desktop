import { expect, type Page } from "@playwright/test";

// The reason in Receive's code tile while the payment link is not built (Receive.tsx `Qr`'s `waiting`): it waits
// 400 ms, then fades in. Read in the page on the label's own fade, the frame clock it paints by, so a slow or
// loaded runner only makes the check slower, never wrong.

export const REASON = ".receive-card .qr-placeholder-waiting .qr-placeholder-label";

type ReasonSample = { frame: number; label: number; opacity: number; time: number | null; delay: number | null };

/** From before the page loads: from the moment the reason mounts, every frame and every 8 ms, its opacity and where
 * its fade stands, with the frames begun since it mounted and which label element it is (a remount counts up). */
export async function watchReason(page: Page) {
  await page.addInitScript((selector) => {
    const w = window as unknown as { __reason: ReasonSample[] };
    w.__reason = [];
    let frame = 0;
    let label = 0;
    let last: Element | null = null;
    const read = () => {
      const el = document.querySelector<HTMLElement>(selector);
      if (!el) return;
      if (el !== last) (last = el), label++;
      const opacity = Number(getComputedStyle(el).opacity);
      const fade = el.getAnimations()[0];
      const time = fade?.currentTime == null ? null : Number(fade.currentTime);
      w.__reason.push({ frame, label, opacity, time, delay: fade ? Number(fade.effect!.getComputedTiming().delay) : null });
    };
    const mounted = new MutationObserver(() => {
      if (!document.querySelector(selector)) return;
      mounted.disconnect();
      read();
      setInterval(read, 8);
      const loop = () => {
        frame++;
        read();
        requestAnimationFrame(loop);
      };
      requestAnimationFrame(loop);
    });
    mounted.observe(document, { childList: true, subtree: true });
  }, REASON);
}

const log = (page: Page) => page.evaluate(() => (window as unknown as { __reason: ReasonSample[] }).__reason);

/** The reason, from its first painted frame (a read in a frame's own callback is what that frame paints; reads as it
 * mounts, before any frame, are not on screen): one label, a fade that waits 400 ms, no frame showing it before
 * then, and a frame showing it whole once the fade has run. */
export async function expectReasonFadesIn(page: Page) {
  const whole = (s: ReasonSample) => s.frame >= 1 && s.time !== null && s.time >= 560 && s.opacity === 1;
  await expect.poll(() => log(page).then((l) => l.some(whole)), { timeout: 30_000, message: "a painted frame shows the reason whole" }).toBe(true);
  const samples = await log(page);
  const painted = samples.filter((s) => s.frame >= 1);
  expect(new Set(samples.map((s) => s.label)).size, "one label, not remounted").toBe(1);
  expect(painted[0]!.delay, "a fade from the first painted frame, that waits 400 ms").toBe(400);
  expect(painted.filter((s) => (s.time === null || s.time < 400) && s.opacity > 0), "no frame shows it before 400 ms").toEqual([]);
}
