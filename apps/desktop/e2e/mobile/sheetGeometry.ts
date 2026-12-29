import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";

// Acceptance checks for the phone's sheets and the small controls on them, each the audit's own
// measurement: one grabber on screen, a sheet that slides in opaque at its own height, a pinned
// footer that says when content runs on under it, a touch target of the platform's size that no
// other target overlaps, and a long identifier on one line with its middle elided once.

/** The platform's touch target: 44 pt on iOS, 48 dp on Android (the project's device). */
export function targetSize(info: TestInfo): number {
  return info.project.name.startsWith("android") ? 48 : 44;
}

/** The phone the project stands for, for `openPhone`'s device. */
export function osOf(info: TestInfo): "ios" | "android" {
  return info.project.name.startsWith("android") ? "android" : "ios";
}

/** How many sheet grabbers are drawn on screen. */
export async function grabbersShown(page: Page): Promise<number> {
  return page.evaluate(() =>
    [...document.querySelectorAll(".sheet-header")].filter((h) => {
      const r = h.getBoundingClientRect();
      const g = getComputedStyle(h, "::before");
      return r.height > 0 && r.bottom > 0 && r.top < innerHeight && g.content !== "none" && g.visibility === "visible" && g.display !== "none";
    }).length,
  );
}

/** The running animations that fade a sheet's panel: an opacity animation on the panel or on any
 * element that holds it. Each as "element: animation". */
export async function sheetFades(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const panels = [...document.querySelectorAll(".sheet, .compact-topbar .wallet-menu")];
    return document
      .getAnimations()
      .filter((a) => {
        const el = (a.effect as KeyframeEffect | null)?.target;
        if (!(el instanceof Element) || !panels.some((p) => el === p || el.contains(p))) return false;
        return (a.effect as KeyframeEffect).getKeyframes().some((k) => "opacity" in k);
      })
      .map((a) => `${((a.effect as KeyframeEffect).target as Element).className}: ${(a as CSSAnimation).animationName ?? a.id}`);
  });
}

/** Records the height a sheet (`selector`) has on the first frame it is drawn. Call before the tap
 * that opens it; read it back with `firstHeight`. */
export async function watchFirstHeight(page: Page, selector: string) {
  await page.evaluate((selector) => {
    const w = window as unknown as { __firstHeight?: number };
    delete w.__firstHeight;
    const look = () => {
      const el = document.querySelector(selector);
      if (el && el.getBoundingClientRect().height > 0) return void (w.__firstHeight = el.getBoundingClientRect().height);
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  }, selector);
}

export async function firstHeight(page: Page): Promise<number> {
  await expect.poll(() => page.evaluate(() => (window as unknown as { __firstHeight?: number }).__firstHeight ?? null)).not.toBeNull();
  return page.evaluate(() => (window as unknown as { __firstHeight: number }).__firstHeight);
}

/** A sheet's pinned footers and what they cover: whether content runs on under the body's end, the
 * footer's `data-covers` mark and whether it draws its top edge, and the controls under it. */
export async function footerState(sheet: Locator) {
  return sheet.evaluate((panel) => {
    const body = panel.querySelector<HTMLElement>(":scope > .sheet-body")!;
    const footers = [...body.querySelectorAll<HTMLElement>(".sheet-actions, form > .dash-button[type='submit']")].filter(
      (f) => f.closest(".sheet") === panel && getComputedStyle(f).position === "sticky",
    );
    const sep = (() => {
      const probe = document.createElement("span");
      probe.style.color = "var(--dw-role-separator)";
      panel.append(probe);
      const c = getComputedStyle(probe).color;
      probe.remove();
      return c;
    })();
    return footers.map((f) => {
      const fr = f.getBoundingClientRect();
      const under = [...body.querySelectorAll<HTMLElement>("input, textarea, select, label, .filter-sheet-legend, button")]
        .filter((c) => !f.contains(c) && c.closest(".sheet") === panel && c.getBoundingClientRect().height > 0)
        .filter((c) => {
          const r = c.getBoundingClientRect();
          return r.bottom > fr.top + 1 && r.top < fr.bottom - 1;
        })
        .map((c) => c.dataset.testid ?? c.className ?? c.tagName);
      return {
        moreBelow: body.scrollHeight - body.scrollTop - body.clientHeight > 1,
        covers: f.hasAttribute("data-covers"),
        edge: getComputedStyle(f).boxShadow.includes(sep),
        under,
      };
    });
  });
}

/** Probes a control's press from its art's centre out to half the target on each side: each probe
 * must land on the control itself (so the target is that large and nothing else covers it). Returns
 * the probes that missed. */
export async function targetMisses(control: Locator, size: number, sides: readonly ("left" | "right" | "top" | "bottom")[] = ["left", "right", "top", "bottom"]): Promise<string[]> {
  return control.evaluate((el, { size, sides }) => {
    const r = el.getBoundingClientRect();
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    const reach = size / 2 - 1;
    const misses: string[] = [];
    for (const [name, dx, dy] of [["left", -reach, 0], ["right", reach, 0], ["top", 0, -reach], ["bottom", 0, reach]] as const) {
      if (!sides.includes(name)) continue;
      const hit = document.elementFromPoint(cx + dx, cy + dy);
      if (!hit || (hit !== el && !el.contains(hit))) misses.push(`${name}: ${hit ? `${hit.tagName.toLowerCase()}.${[...hit.classList].join(".")}` : "nothing"}`);
    }
    return misses;
  }, { size, sides });
}

export type IdentifierLine = { value: string; shown: string; lines: number; gap: number };

/** Every long identifier drawn as a line (`.address-line`) under `root`: its whole value, what is
 * shown (the measured cut and the tail), how many lines it takes and the gap, in px, between the
 * cut's ellipsis and the tail. */
export async function identifierLines(root: Locator): Promise<IdentifierLine[]> {
  return root.evaluate((el) =>
    [...el.querySelectorAll<HTMLElement>(".address-line")]
      .filter((l) => l.getBoundingClientRect().width > 0)
      .map((l) => {
        const head = l.querySelector<HTMLElement>(".address-line-head")!;
        const tail = l.querySelector<HTMLElement>(".address-line-tail")!;
        const cut = head.dataset.cut ?? head.textContent ?? "";
        const line = parseFloat(getComputedStyle(l).lineHeight) || l.getBoundingClientRect().height;
        const ruler = document.createElement("span");
        const s = getComputedStyle(head);
        Object.assign(ruler.style, { position: "fixed", visibility: "hidden", whiteSpace: "pre", font: `${s.fontStyle} ${s.fontWeight} ${s.fontSize} ${s.fontFamily}`, letterSpacing: s.letterSpacing });
        ruler.textContent = cut;
        document.body.append(ruler);
        const drawn = head.dataset.cut ? ruler.getBoundingClientRect().width : head.getBoundingClientRect().width;
        ruler.remove();
        return {
          value: (head.textContent ?? "") + (tail.textContent ?? ""),
          shown: cut + (tail.textContent ?? ""),
          lines: Math.round(l.getBoundingClientRect().height / line),
          gap: tail.getBoundingClientRect().left - (head.getBoundingClientRect().left + drawn),
        };
      }),
  );
}

/** One line, the middle elided at most once with "…" (no dots, no space), the start and end of the
 * value as they are, and the ellipsis flush with the tail. */
export function expectIdentifiersOneLine(list: IdentifierLine[]) {
  expect(list.length, "identifiers measured").toBeGreaterThan(0);
  for (const id of list) {
    expect(id.lines, `${id.value}: lines`).toBe(1);
    expect(id.shown.split("…").length, `${id.shown}: one ellipsis at most`).toBeLessThanOrEqual(2);
    expect(id.shown, `${id.shown}: no ASCII dots or spaces at the cut`).not.toMatch(/\.\.\.|… | …/);
    const [start, end = ""] = id.shown.split("…");
    expect(id.value.startsWith(start) && id.value.endsWith(end), `${id.shown} is ${id.value} cut in its middle`).toBe(true);
    expect(Math.abs(id.gap), `${id.shown}: gap at the cut`).toBeLessThanOrEqual(1.5);
  }
}
