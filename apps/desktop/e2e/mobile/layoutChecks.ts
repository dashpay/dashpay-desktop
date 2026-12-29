import { expect, type Locator, type Page } from "@playwright/test";

// Shared acceptance checks for the design audit's measurements, one per kind: edges that must be
// one, a box that must not move between the states of a screen, a control's tap room, and a
// label and value on one baseline. All in CSS px.

export type Box = { left: number; right: number; top: number; bottom: number; width: number; height: number };

/** The boxes of every visible element `locator` matches. */
export async function boxes(locator: Locator): Promise<Box[]> {
  return locator.evaluateAll((els) =>
    els
      .map((e) => e.getBoundingClientRect())
      .filter((r) => r.width > 0 && r.height > 0)
      .map((r) => ({ left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height })),
  );
}

/** Every box's `side` sits at one x (or y), within `tolerance`. */
export function expectOneEdge(list: Box[], side: "left" | "right" | "top" | "bottom", what: string, tolerance = 1) {
  expect(list.length, `${what}: measured`).toBeGreaterThan(1);
  const at = list.map((b) => b[side]);
  expect(Math.max(...at) - Math.min(...at), `${what}: ${side} edges ${at.map((x) => x.toFixed(1)).join(", ")}`).toBeLessThanOrEqual(tolerance);
}

/** One element's box, for comparing states. */
export async function boxOf(locator: Locator): Promise<Box> {
  const [b] = await boxes(locator.first());
  expect(b, "box measured").toBeTruthy();
  return b;
}

/** A box kept across two states of one screen: same place, same size. */
export function expectSameBox(before: Box, after: Box, what: string, tolerance = 1) {
  for (const k of ["left", "top", "width", "height"] as const)
    expect(Math.abs(after[k] - before[k]), `${what}: ${k} ${before[k].toFixed(1)} → ${after[k].toFixed(1)}`).toBeLessThanOrEqual(tolerance);
}

/** The room a phone's tap needs: 44 pt on iOS, 48 dp on Android. */
export const tapRoom = (page: Page) => page.evaluate(() => (document.documentElement.dataset.os === "android" ? 48 : 44));

/** Each control takes a tap across a square of the OS's tap room around its centre (its own box or
 * a hit area drawn around it), checked by what the screen reports under each edge of that square. */
export async function expectTapRoom(page: Page, controls: Locator, what: string) {
  const room = await tapRoom(page);
  const misses = await controls.evaluateAll(async (els, need) => {
    const out: string[] = [];
    for (const e of els) {
      e.scrollIntoView({ block: "nearest", inline: "nearest" });
      await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
      const r = e.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) continue;
      const cx = r.left + r.width / 2;
      const cy = r.top + r.height / 2;
      const half = need / 2 - 1;
      for (const [x, y] of [
        [cx - half, cy],
        [cx + half, cy],
        [cx, cy - half],
        [cx, cy + half],
      ]) {
        const hit = document.elementFromPoint(x, y);
        if (!hit || !(hit === e || e.contains(hit))) out.push(`${(e as HTMLElement).dataset.testid ?? e.className} at ${x.toFixed(0)},${y.toFixed(0)}: ${hit ? (hit as HTMLElement).dataset.testid ?? hit.className : "nothing"}`);
      }
    }
    return out;
  }, room);
  expect(misses, `${what}: taps that miss`).toEqual([]);
}

/** The baseline of an element's first line: an empty inline-block put at its start sits on it. */
export async function baselineOf(locator: Locator): Promise<number> {
  return locator.first().evaluate((el) => {
    const probe = document.createElement("span");
    probe.style.cssText = "display:inline-block;width:0;height:0;vertical-align:baseline";
    let target: Node = el;
    while (target.firstChild && target.firstChild.nodeType === Node.ELEMENT_NODE) target = target.firstChild;
    target.insertBefore(probe, target.firstChild);
    const y = probe.getBoundingClientRect().top;
    probe.remove();
    return y;
  });
}

/** A label and its value read on one line: their first baselines within `tolerance`. */
export async function expectOneBaseline(label: Locator, value: Locator, what: string, tolerance = 1) {
  const a = await baselineOf(label);
  const b = await baselineOf(value);
  expect(Math.abs(a - b), `${what}: label baseline ${a.toFixed(1)}, value ${b.toFixed(1)}`).toBeLessThanOrEqual(tolerance);
}
