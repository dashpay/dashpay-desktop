import { expect, type Locator } from "@playwright/test";

// The acceptance test for "the user can reach it": a control's whole box is on screen, inside every
// box that clips it (a sheet, its scrolling body), and nothing is drawn over any of its targets.

export type Reach = { box: { top: number; bottom: number; left: number; right: number }; clippedBy: string | null; covered: string[] };

/** Where `target` is cut off (the first clipping box it leaves, or the screen), and which of its
 * buttons (or itself, when it has none) have something else under their centre. `strict`: the screen
 * is the safe area as the app reads it (compact.css `--safe-top`, `--safe-bottom-device`,
 * `--safe-left`, `--safe-right`), and each button is also probed at its four inner points (a quarter in
 * from each corner), where a box drawn over its lower half shows. */
export async function reach(target: Locator, strict = false): Promise<Reach> {
  return target.evaluate((el, strict) => {
    const name = (e: Element) => `${e.tagName.toLowerCase()}${(e as HTMLElement).dataset.testid ? `[${(e as HTMLElement).dataset.testid}]` : ""}.${[...e.classList].join(".")}`;
    const inset = (side: string) => {
      if (!strict) return 0;
      const probe = document.createElement("div");
      probe.style.cssText = `position:fixed;visibility:hidden;width:0;height:var(${side})`;
      document.body.append(probe);
      const px = probe.getBoundingClientRect().height;
      probe.remove();
      return px;
    };
    const r = el.getBoundingClientRect();
    const box = { top: r.top, bottom: r.bottom, left: r.left, right: r.right };
    const outside = (c: { top: number; bottom: number; left: number; right: number }) =>
      box.top < c.top - 0.5 || box.bottom > c.bottom + 0.5 || box.left < c.left - 0.5 || box.right > c.right + 0.5;
    const screen = { top: inset("--safe-top"), bottom: innerHeight - inset("--safe-bottom-device"), left: inset("--safe-left"), right: innerWidth - inset("--safe-right") };
    let clippedBy: string | null = outside(screen) ? (strict ? "the safe area" : "the screen") : null;
    for (let a = el.parentElement; a && !clippedBy; a = a.parentElement) {
      const s = getComputedStyle(a);
      if (s.overflowX === "visible" && s.overflowY === "visible") continue;
      if (outside(a.getBoundingClientRect())) clippedBy = name(a);
    }
    const targets = el.querySelectorAll("button").length > 0 ? [...el.querySelectorAll("button")] : [el];
    const covered: string[] = [];
    for (const t of targets) {
      const b = t.getBoundingClientRect();
      if (b.width === 0 || b.height === 0) continue;
      const points = [[b.left + b.width / 2, b.top + b.height / 2, "centre"] as const];
      if (strict)
        for (const [x, y, where] of [
          [b.left + b.width / 4, b.top + b.height / 4, "upper left"],
          [b.right - b.width / 4, b.top + b.height / 4, "upper right"],
          [b.left + b.width / 4, b.bottom - b.height / 4, "lower left"],
          [b.right - b.width / 4, b.bottom - b.height / 4, "lower right"],
        ] as const)
          points.push([x, y, where] as never);
      for (const [x, y, where] of points) {
        const hit = document.elementFromPoint(x, y);
        if (!hit || !(t === hit || t.contains(hit))) covered.push(`${name(t)} at its ${where} under ${hit ? name(hit) : "nothing"}`);
      }
    }
    return { box, clippedBy, covered };
  }, strict);
}

/** `target` is whole on screen and nothing covers it. */
export async function expectWhole(target: Locator) {
  const r = await reach(target);
  expect(r.clippedBy, `cut off by ${r.clippedBy} at ${JSON.stringify(r.box)}`).toBeNull();
  expect(r.covered).toEqual([]);
}

/** `target` is whole inside the safe area and nothing covers any of its buttons at the centre or the
 * four inner points: what a thumb can press (a PIN pad, its step's leave control). */
export async function expectTappable(target: Locator) {
  const r = await reach(target, true);
  expect(r.clippedBy, `cut off by ${r.clippedBy} at ${JSON.stringify(r.box)}`).toBeNull();
  expect(r.covered).toEqual([]);
}

/** A box, rounded to the pixel, for comparing a control's place between two states. */
export async function boxOf(target: Locator) {
  const b = await target.boundingBox();
  expect(b, "box").not.toBeNull();
  return { x: Math.round(b!.x), y: Math.round(b!.y), width: Math.round(b!.width), height: Math.round(b!.height) };
}
