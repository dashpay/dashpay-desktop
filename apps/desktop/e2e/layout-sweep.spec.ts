import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seedExplainerDismissed } from "./coinjoin";
import { fixtureUrl, fontsReady, THEMES } from "./helpers";
import { STATES } from "./sweepStates";

// The layout sweep: every screen and the sheets that open over one, at three window sizes, with
// the sidebar open (and collapsed, where the shell can collapse it), in light and dark. Each shot
// also records where the page's header, column and blocks sit, so edges that don't line up can be
// listed without measuring by eye. Opt-in: `scripts/layout-sweep.sh <dir>` runs it in the
// Playwright image and writes each PNG with a .json of its metrics beside it.

const DIR = process.env.DW_SWEEP_DIR;
test.skip(!DIR, "the layout sweep runs only with DW_SWEEP_DIR (scripts/layout-sweep.sh)");
test.skip(({ browserName }) => browserName !== "chromium", "the sweep shoots Chromium");

const SIZES = (process.env.DW_SWEEP_SIZES ?? "1024x700,1280x820,1920x1080").split(",").map((s) => s.split("x").map(Number) as [number, number]);
const SIDEBARS = (process.env.DW_SWEEP_SIDEBAR ?? "open").split(",") as ("open" | "collapsed")[];
const ONLY = process.env.DW_SWEEP_ONLY ? new RegExp(process.env.DW_SWEEP_ONLY) : null;

/** Where the shell, the page and its blocks sit: the left and right edge of each, in px. */
function measure(page: Page) {
  return page.evaluate(() => {
    const box = (el: Element | null) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { left: Math.round(r.left), right: Math.round(r.right), top: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) };
    };
    const name = (el: Element) =>
      `${el.tagName.toLowerCase()}${el.getAttribute("data-testid") ? `[${el.getAttribute("data-testid")}]` : ""}${[...el.classList].map((c) => `.${c}`).join("")}`;
    const visible = (el: Element) => {
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none";
    };
    const framed = (el: Element) => {
      const s = getComputedStyle(el);
      return s.borderTopWidth !== "0px" || s.borderLeftWidth !== "0px" || (s.backgroundColor !== "rgba(0, 0, 0, 0)" && s.backgroundColor !== "transparent");
    };
    const main = document.querySelector(".app-pages main, main.page");
    const column = main?.querySelector(".page-column") ?? main;
    const blocks: { name: string; depth: number; left: number; right: number; width: number; top: number }[] = [];
    const walk = (el: Element, depth: number) => {
      for (const child of el.children) {
        if (!visible(child)) continue;
        const b = box(child)!;
        const wide = column && b.width >= column.getBoundingClientRect().width * 0.3;
        if (depth === 0 || (wide && framed(child))) blocks.push({ name: name(child), depth, left: b.left, right: b.right, width: b.width, top: b.top });
        if (depth < 4) walk(child, depth + 1);
      }
    };
    if (column) walk(column, 0);
    const sheet = document.querySelector("[role=dialog]");
    const inner = (el: Element | null) => {
      const b = box(el);
      if (!b || !el) return null;
      const s = getComputedStyle(el);
      return { ...b, left: b.left + Math.round(parseFloat(s.paddingLeft)), right: b.right - Math.round(parseFloat(s.paddingRight)) };
    };
    return {
      window: { width: innerWidth, height: innerHeight },
      nav: box(document.querySelector("[data-testid=sidebar]")),
      main: box(main),
      column: box(column),
      content: inner(column),
      header: box(main?.querySelector("[data-testid=page-header]") ?? null),
      sideways: [...document.querySelectorAll("body *")]
        .filter((el) => ["auto", "scroll"].includes(getComputedStyle(el).overflowX) && el.scrollWidth > el.clientWidth + 1)
        .map((el) => `${name(el)} ${el.scrollWidth} > ${el.clientWidth}`),
      title: box(main?.querySelector("h1") ?? null),
      sheet: sheet && { name: name(sheet), ...box(sheet)! },
      popover: box(document.querySelector("[data-testid=toolbar-wallet-menu], [data-testid=bell-popover], [role=menu]")),
      scrollWidth: document.scrollingElement!.scrollWidth,
      blocks,
    };
  });
}

/** Collapses the sidebar when the shell offers it; false when it can't. */
async function collapseSidebar(page: Page): Promise<boolean> {
  const toggle = page.locator("[data-testid=sidebar-toggle], [data-testid=sidebar-collapse]").first();
  if ((await toggle.count()) === 0) return false;
  if ((await toggle.getAttribute("aria-expanded")) !== "false") await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  return true;
}

const settle = (page: Page) => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));

for (const sidebar of SIDEBARS) {
  for (const theme of THEMES) {
    for (const [name, state] of Object.entries(STATES)) {
      if (ONLY && !ONLY.test(name)) continue;
      test(`sweep ${name} ${theme} sidebar-${sidebar}`, async ({ page }) => {
        await seedExplainerDismissed(page);
        if (state.clock) await page.clock.setFixedTime(FIXTURE_NOW);
        await page.setViewportSize({ width: SIZES[0][0], height: SIZES[0][1] });
        await page.goto(fixtureUrl(state.scenario, theme, state.extra ?? ""));
        await page.locator("[data-testid=toolbar], [data-testid=lock-screen], [data-testid=onboarding-welcome]").first().waitFor();
        if (sidebar === "collapsed" && state.covered) test.skip(true, "this screen covers the sidebar");
        if (sidebar === "collapsed" && !(await collapseSidebar(page))) test.skip(true, "this build's sidebar does not collapse");
        await state.go(page);
        await page.mouse.move(0, 0);
        const dir = join(DIR!, `sidebar-${sidebar}`, theme);
        mkdirSync(dir, { recursive: true });
        for (const [width, height] of SIZES) {
          await page.setViewportSize({ width, height });
          await settle(page);
          await fontsReady(page);
          const shot = `${name}@${width}x${height}`;
          await page.screenshot({ path: join(dir, `${shot}.png`), animations: "disabled", caret: "hide" });
          const metrics = { ...(await measure(page)), state: name, theme, sidebar, size: `${width}x${height}` };
          writeFileSync(join(dir, `${shot}.json`), JSON.stringify(metrics));
        }
      });
    }
  }
}
