import { expect, type Locator, type Page } from "@playwright/test";

// Acceptance helpers for the audit's geometry: a box that must not move between the states of one
// screen, a line centred on what it sits under, a gap of the spacing scale, a press target of a
// tap's size. CSS px, from the laid-out page (after animations: call `settle` first).

export type Box = { x: number; y: number; width: number; height: number };

export async function box(target: Locator): Promise<Box> {
  const b = await target.boundingBox();
  expect(b, "laid out").not.toBeNull();
  return b!;
}

/** The same box in two states (`tolerance` for sub-pixel rounding). */
export function expectSameBox(before: Box, after: Box, what: string, tolerance = 0.5) {
  for (const k of ["x", "y", "width", "height"] as const)
    expect(Math.abs(after[k] - before[k]), `${what}: ${k} ${before[k]} → ${after[k]}`).toBeLessThanOrEqual(tolerance);
}

/** The visible extent of a line's text: the union of its children's boxes (an elided head and its
 * kept tail), else the text itself. */
export async function inkBox(target: Locator): Promise<Box> {
  return target.evaluate((el) => {
    const parts = el.children.length ? [...el.children] : [el];
    const rects = parts.map((p) => {
      // A child's own box is what shows of it (a head clipped by its ellipsis); bare text, its run.
      if (p !== el) return p.getBoundingClientRect();
      const range = document.createRange();
      range.selectNodeContents(p);
      return range.getBoundingClientRect();
    }).filter((r) => r.width > 0);
    const left = Math.min(...rects.map((r) => r.left));
    const right = Math.max(...rects.map((r) => r.right));
    const top = Math.min(...rects.map((r) => r.top));
    const bottom = Math.max(...rects.map((r) => r.bottom));
    return { x: left, y: top, width: right - left, height: bottom - top };
  });
}

/** `line` is centred on `axis` horizontally, within `tolerance`. */
export function expectCentredX(line: Box, axis: Box, what: string, tolerance = 1) {
  const off = line.x + line.width / 2 - (axis.x + axis.width / 2);
  expect(Math.abs(off), `${what}: ${off.toFixed(1)} px off centre`).toBeLessThanOrEqual(tolerance);
}

/** The space between `upper`'s bottom and `lower`'s top. */
export function expectGap(upper: Box, lower: Box, gap: number, what: string, tolerance = 1) {
  const got = lower.y - (upper.y + upper.height);
  expect(Math.abs(got - gap), `${what}: ${got.toFixed(1)}, not ${gap}`).toBeLessThanOrEqual(tolerance);
}

/** A press lands on `control` anywhere in a `min`×`min` square around its centre (a tap's size:
 * 44 pt on iOS, 48 dp on Android), its own box or a hit area drawn past it. */
export async function expectTapTarget(page: Page, control: Locator, what: string, min = 44) {
  const b = await box(control);
  const cx = b.x + b.width / 2;
  const cy = b.y + b.height / 2;
  const h = min / 2 - 0.5;
  const points = [[cx, cy - h], [cx, cy + h], [cx - h, cy], [cx + h, cy]];
  const handle = await control.elementHandle();
  for (const [x, y] of points) {
    const hit = await page.evaluate(([x, y, el]) => {
      const at = document.elementFromPoint(x, y);
      return !!at && (at === el || (el as Element).contains(at));
    }, [x, y, handle] as const);
    expect(hit, `${what}: a press at (${x.toFixed(0)}, ${y.toFixed(0)}) misses it (${b.width.toFixed(0)}×${b.height.toFixed(0)})`).toBe(true);
  }
}
