import { expect, type Page } from "@playwright/test";
import { CONNECT_APP_OWNER, CONNECT_LINKS } from "../src/fixture/connect";
import { IDENTITY } from "../src/fixture/dashpay";
import { SIGN_APP_OWNER, SIGN_LINKS } from "../src/fixture/sign";

/** What may run past its box on purpose, so the text check below skips it (all else in a sheet, its body included,
 * is held to its own box):
 * - text cut with an ellipsis (`text-overflow: ellipsis`);
 * - an address line's head (`.address-line-head`), which an ellipsis or a clip cuts, as the result's txid line does;
 * - screen-reader text (`.sr-only`, or the same pattern by hand: absolute, 1 × 1 px and `clip-path: inset(50%)`), and
 *   hidden copies that hold a place (`aria-hidden`, `visibility: hidden`);
 * - a row that scrolls sideways by design, named here. */
const SIDEWAYS_SCROLLERS = [".tabs", ".filter-chips", ".data-table", ".table-card", ".active-filters", ".tool-chips", ".pay-frequent-chips", ".phrase-suggestions", ".hero-breakdown", ".identity-keys-wrap"];

/** What of an open sheet runs past its sides: its body scrolling sideways (unless `text` alone is asked), every
 * drawn element outside it, and text that runs past its own box (which moves no element's box). `root` holds another
 * box to its sides the same way, such as a card on a page. */
export function sheetOverruns(page: Page, only?: "text", root = ".sheet") {
  return page.evaluate(([sideways, only, root]) => {
    const out: string[] = [];
    for (const sheet of document.querySelectorAll<HTMLElement>(root)) {
      const s = sheet.getBoundingClientRect();
      const body = sheet.querySelector<HTMLElement>(".sheet-body");
      if (only !== "text") {
        if (body && body.scrollWidth > body.clientWidth) out.push(`${sheet.dataset.testid} body scrolls ${body.scrollWidth} in ${body.clientWidth}`);
        for (const el of sheet.querySelectorAll<HTMLElement>("*")) {
          const r = el.getBoundingClientRect();
          if (r.width === 0 || getComputedStyle(el).visibility === "hidden" || el.closest('[aria-hidden="true"]')) continue;
          if (r.right > s.right + 1 || r.left < s.left - 1) out.push(`${sheet.dataset.testid} ${el.tagName.toLowerCase()}.${(el.getAttribute("class") ?? "").split(" ")[0]} ${Math.round(r.left)}–${Math.round(r.right)} past ${Math.round(s.left)}–${Math.round(s.right)}`);
        }
      }
      // Text past its bounds: the glyphs' boxes against the nearest box that is not inline, and against the sheet's
      // body (a block may grow wider than the body to hold a word that can't break; the text then stays in its block).
      const walk = document.createTreeWalker(sheet, NodeFilter.SHOW_TEXT);
      for (let t = walk.nextNode(); t; t = walk.nextNode()) {
        if (!t.textContent!.trim()) continue;
        let exempt = false;
        for (let e: HTMLElement | null = t.parentElement; e && e !== sheet; e = e.parentElement) {
          const cs = getComputedStyle(e);
          if (cs.textOverflow === "ellipsis" || cs.visibility === "hidden" || e.getAttribute("aria-hidden") === "true" || e.classList.contains("sr-only") || (cs.clipPath === "inset(50%)" && cs.position === "absolute" && e.getBoundingClientRect().width <= 1 && e.getBoundingClientRect().height <= 1) || e.classList.contains("address-line-head") || sideways.some((x) => e!.matches(x))) exempt = true;
        }
        if (exempt) continue;
        let block = t.parentElement!;
        while (block !== sheet && getComputedStyle(block).display.startsWith("inline")) block = block.parentElement!;
        const own = block.getBoundingClientRect();
        const bound = (t.parentElement!.closest(".sheet-body") ?? sheet).getBoundingClientRect();
        const b = { left: Math.max(own.left, bound.left), right: Math.min(own.right, bound.right) };
        const range = document.createRange();
        range.selectNodeContents(t);
        for (const r of range.getClientRects())
          if (r.width > 0 && (r.right > b.right + 1 || r.left < b.left - 1)) {
            out.push(`${sheet.dataset.testid} ${block.tagName.toLowerCase()}.${(block.getAttribute("class") ?? "").split(" ")[0]} text ${Math.round(r.left)}–${Math.round(r.right)} past ${Math.round(b.left)}–${Math.round(b.right)}`);
            break;
          }
      }
    }
    return [...new Set(out)];
  }, [SIDEWAYS_SCROLLERS, only, root] as const);
}

/** The payee's lines in an open sheet (its name, and the @username or wallet under it). */
export const PAYEE_NAMES = ".sheet .pay-payee-names > :is(.pay-payee-name, .contact-row-username:not(.pay-payee-address))";

/** The other lines in a sheet that name someone and wrap to stay inside it, Add contact's link card among them. */
export const NAME_LINES = [
  PAYEE_NAMES,
  ".sheet :is(.connect-owner-value, .sheet-text.verbatim)",
  '.sheet :is([data-testid="connect-returns-to"], [data-testid="connect-walletconnect-origin"], [data-testid="connect-return-failed"])',
  '.sheet :is([data-testid="sign-returns-to"], [data-testid="sign-return-failed"], [data-testid="sign-wrong-wallet"], [data-testid="disconnect-returns-to"])',
  '.sheet[data-testid="settings-remove-sheet"] .sheet-warning',
  ".sheet .my-code-who > :is(.my-code-name, .my-code-username)",
  ':is([data-testid="add-contact-checking"], [data-testid="add-contact-username"])',
].join(", ");

/** The lines `selector` finds (by default the payee's) that are not drawn whole: cut by their ellipsis or clip. The
 * text check above lets an ellipsis cut text on purpose; these lines must never be cut. */
export function namesCut(page: Page, selector = PAYEE_NAMES) {
  return page.evaluate((selector) =>
    [...document.querySelectorAll<HTMLElement>(selector)]
      .filter((e) => e.getClientRects().length > 0 && e.scrollWidth > e.clientWidth + 1)
      .map((e) => `${e.closest("[data-testid]")?.getAttribute("data-testid")} ${e.className} cut: ${e.scrollWidth} in ${e.clientWidth}`),
  selector);
}

/** A username as long as one can be (63 characters), with nowhere to break. */
export const LONG_NAME = Array.from({ length: 63 }, (_, i) => "abcdefghjkmnpqrstuvwxyz"[i % 23]).join("");

/** A wallet name as long as a wallet's name may be (64 characters), with nowhere to break. */
export const LONG_WALLET = `${LONG_NAME}z`;

/** A host with a 63-character label, as a link's return address or an app's origin may name. */
export const LONG_HOST = `${LONG_NAME}.example`;

/** Names wallet `index` `name`, as a rename does. */
export async function nameWallet(page: Page, index: number, name: string) {
  await page.evaluate(([i, n]) => {
    const f = window.__dwFixture!;
    f.world.wallets[i].summary = { ...f.world.wallets[i].summary, name: n, customName: n };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[i].summary.walletId });
  }, [index, name] as const);
}

/** `identity` found under that username, as an app's owner is. */
export async function longOwner(page: Page, identity: string) {
  await page.evaluate(([id, n]) => {
    window.__dwFixture!.world.dashpay!.directory.push({ identity: id, username: n, displayName: null, avatarUrl: null, relation: "stranger", unverified: false });
  }, [identity, LONG_NAME] as const);
}

/** The wallet's own identity under that username, first of its names; `bare`, with no profile, so the name heads it. */
export async function longSelf(page: Page, bare = false) {
  await page.evaluate(([n, bare]) => {
    const f = window.__dwFixture!;
    const own = f.world.dashpay!.identities.find((i) => i.isMain)!;
    own.names = [n, ...own.names];
    own.mainName = n;
    if (bare) own.profile = null;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
  }, [LONG_NAME, bare] as const);
}

/** Bob, shown by that username: no display name, no profile. */
export async function longBob(page: Page) {
  await page.evaluate((n) => {
    const c = window.__dwFixture!.world.dashpay!.contacts.find((x) => x.summary.username === "bob")!;
    c.summary = { ...c.summary, username: n, displayName: null };
    c.profile = null;
    c.usernames = [n];
  }, LONG_NAME);
}

/** Bob, shown by his display name over that username (the payee's second line). */
export async function longBobNamed(page: Page) {
  await page.evaluate((n) => {
    const c = window.__dwFixture!.world.dashpay!.contacts.find((x) => x.summary.username === "bob")!;
    c.summary = { ...c.summary, username: n };
    c.usernames = [n];
  }, LONG_NAME);
}

/** Grace, whose contact request waits, shown by that username. */
export async function longGrace(page: Page) {
  await page.evaluate((n) => {
    const c = window.__dwFixture!.world.dashpay!.contacts.find((x) => x.summary.username === "grace")!;
    c.summary = { ...c.summary, username: n, displayName: null };
    c.profile = null;
    c.usernames = [n];
  }, LONG_NAME);
}

/** Mallory, who is no contact and publishes an address of each kind, found by that username: paid by username. */
export async function longMallory(page: Page) {
  await page.evaluate(([id, n]) => {
    const u = window.__dwFixture!.world.dashpay!.directory.find((x) => x.identity === id)!;
    u.username = n;
    u.displayName = null;
  }, [IDENTITY.mallory, LONG_NAME] as const);
}

/** A link to Mallory by that username. */
export const LONG_MALLORY_LINK = `dashpay://user?id=${IDENTITY.mallory}&username=${LONG_NAME}`;

/** For each control (by test id) in a sheet taller than the screen: the box that scrolls it (one whose overflow
 * scrolls and whose content is taller than it), and whether, scrolled to the end, a hit-test at the control's
 * centre lands on it. Read in the page: Playwright's own viewport check misreads a scrolled sheet on WebKit. */
export async function reachedByScroll(page: Page, ids: string[]) {
  return page.evaluate(async (ids) => {
    const frame = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const out: Record<string, { scrolls: boolean; hit: boolean }> = {};
    for (const id of ids) {
      const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
      let box: HTMLElement | null = el.parentElement;
      while (box && !(/(auto|scroll)/.test(getComputedStyle(box).overflowY) && box.scrollHeight > box.clientHeight + 1)) box = box.parentElement;
      if (box) box.scrollTop = box.scrollHeight;
      await frame();
      const r = el.getBoundingClientRect();
      const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      out[id] = { scrolls: box !== null && box.closest(".sheet") !== null, hit: at !== null && el.contains(at) };
    }
    return out;
  }, ids);
}

/** Hosts and wallet names a button fits as on main: the fixture's own, and one of 30-odd characters with nowhere to break. */
export const MAIN_HOSTS = ["gov.dashhq.example", "governance.dashcentral.example.org"];
export const MAIN_WALLETS = ["Savings", "HouseholdSavingsAccount2024xyz"];

/** A name listed in the fixture's marketplace, as long as DPNS allows. */
export const MARKET_LONG = "averylongusernamewithoutanyplacetobreakit0123456789abcdefghijkm";

/** Nothing past the sheet (or `root`), no name line cut, and each of `whole` in it on its own: a value is looked for
 * with every other of `whole` that holds it taken out (a long host holds the long username it starts with). */
export async function fits(page: Page, where: string, whole: string[], root = ".sheet") {
  await page.evaluate(() => document.fonts.ready);
  expect(await sheetOverruns(page, undefined, root), where).toEqual([]);
  expect(await namesCut(page, NAME_LINES), where).toEqual([]);
  const text = await page.locator(root).last().evaluate((e) => e.textContent ?? "");
  for (const w of whole) {
    const rest = whole.filter((v) => v !== w && v.includes(w)).reduce((t, v) => t.split(v).join(" "), text);
    expect(rest, `${where}: ${w.slice(0, 12)}… on its own`).toContain(w);
  }
}

/** A phone's page slides in from its side, a sheet up from the foot: read them once they have come to rest, their
 * animations done, no transform left on them, and their boxes still for two frames (60 frames at most). Under load
 * WebKit can report a slide finished while the page or sheet still stands where its last frame put it, for 100 ms or
 * more. */
export async function settled(page: Page) {
  await page.waitForFunction(() => document.getAnimations().every((a) => a.playState !== "running" || a.effect?.getComputedTiming().iterations === Infinity));
  await page.evaluate(() => new Promise<void>((done) => {
    const moving = () => [document.querySelector("main.page") ?? document.body, ...document.querySelectorAll(".sheet-scrim > .sheet")];
    const at = () =>
      moving()
        .map((el) => {
          const r = el.getBoundingClientRect();
          return `${r.left} ${r.top} ${r.width} ${r.height}`;
        })
        .join("|");
    const placed = () => moving().every((el) => {
      const t = getComputedStyle(el).transform;
      return t === "none" || new DOMMatrix(t).isIdentity;
    });
    let last = at();
    let still = 0;
    let frames = 0;
    const tick = () => {
      const now = at();
      still = now === last ? still + 1 : 0;
      last = now;
      if ((still >= 2 && placed()) || ++frames > 60) done();
      else requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }));
}

/** What of each drawn `selector` is off: `whole` asks for `value` held whole, not cut, and `ellipsis` for a row value cut
 * with its ellipsis by design. Either way its box is on the screen and no text is painted past its box or the screen,
 * a text run counting only where it shows: its rects are cut to the boxes of the elements around it (the line's own
 * included) that clip what runs past them. What a box hides for good (overflow hidden or clip, unless a box that scrolls
 * between lies inside it on that axis) is a fault too: in `whole` any glyph it hides past the glyph's own line box, in
 * `ellipsis` any of what the line's own ellipsis leaves. In `whole` no element inside the line is cut either. Runs in `.address-line-head`, screen-reader text and `aria-hidden` are left out. Nothing around it may scroll
 * sideways (but the rows that do so by design), nor the page. */
async function lineCheck(page: Page, selector: string, mode: "whole" | "ellipsis", value = "") {
  await page.evaluate(() => document.fonts.ready);
  await settled(page);
  return page.evaluate(([selector, mode, value, scrollers]) => {
    const out: string[] = [];
    const els = [...document.querySelectorAll<HTMLElement>(selector)].filter((e) => e.getClientRects().length > 0);
    if (!els.length) out.push(`no drawn ${selector}`);
    if (mode === "whole" && !els.some((e) => (e.textContent ?? "").includes(value))) out.push(`no drawn ${selector} holds the value`);
    for (const el of els) {
      const r = el.getBoundingClientRect();
      const cut = el.scrollWidth > el.clientWidth + 1;
      if (mode === "whole" && cut) out.push(`${selector} cut (${el.scrollWidth}/${el.clientWidth})`);
      // Nor is any element inside it cut (its own ellipsis or clip), on either axis.
      if (mode === "whole")
        for (const d of el.querySelectorAll<HTMLElement>("*")) {
          if (d.closest(".address-line-head, .sr-only, [aria-hidden=true]")) continue;
          const cs = getComputedStyle(d);
          if ((cs.overflowX !== "visible" && d.scrollWidth > d.clientWidth + 1) || (cs.overflowY !== "visible" && d.scrollHeight > d.clientHeight + 1))
            out.push(`${selector} cut inside by ${d.tagName.toLowerCase()}${d.className ? "." + d.className : ""} (${d.scrollWidth}/${d.clientWidth}, ${d.scrollHeight}/${d.clientHeight})`);
        }
      if (mode === "ellipsis" && (!cut || getComputedStyle(el).textOverflow !== "ellipsis")) out.push(`${selector} not cut by its ellipsis`);
      if (r.left < -1 || r.right > innerWidth + 1) out.push(`${selector} past the screen (${r.left.toFixed(0)}..${r.right.toFixed(0)})`);
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let t = walker.nextNode(); t; t = walker.nextNode()) {
        if (!t.nodeValue?.trim() || t.parentElement!.closest(".address-line-head, .sr-only, [aria-hidden=true]")) continue;
        const open = () => ({ l: -Infinity, t: -Infinity, r: Infinity, b: Infinity });
        // `clip`: every box that clips, scrolling ones included (what shows now). `own` and `around`: the boxes that
        // hide what runs past them for good (hidden or clip), at or inside the line and around it, each on its own
        // axis; a box that scrolls between excuses one only if it lies inside it on that axis (what it holds is then
        // read by scrolling it).
        const clip = open(), own = open(), around = open();
        const panes: Record<"l" | "t", [number, number][]> = { l: [], t: [] };
        for (let p: HTMLElement | null = t.parentElement; p; p = p.parentElement) {
          const cs = getComputedStyle(p), q = p.getBoundingClientRect(), cuts = el.contains(p) ? own : around;
          for (const [axis, lo, hi] of [[cs.overflowX, "l", "r"], [cs.overflowY, "t", "b"]] as const) {
            if (axis === "visible") continue;
            const [a, b] = lo === "l" ? [q.left, q.right] : [q.top, q.bottom];
            clip[lo] = Math.max(clip[lo], a); clip[hi] = Math.min(clip[hi], b);
            if ((axis === "hidden" || axis === "clip") && !panes[lo].some(([pa, pb]) => pa >= a - 1 && pb <= b + 1)) { cuts[lo] = Math.max(cuts[lo], a); cuts[hi] = Math.min(cuts[hi], b); }
            if (axis === "auto" || axis === "scroll") panes[lo].push([a, b]);
          }
        }
        // A glyph box may stand past its line box by half their difference on each side; a clip may take that, no more.
        const lh = parseFloat(getComputedStyle(t.parentElement!).lineHeight);
        // Whole: no glyph is hidden by a box that clips. Ellipsis: what the line's own clip leaves is not hidden again
        // by a box around it.
        const cut = mode === "whole" ? { l: Math.max(own.l, around.l), r: Math.min(own.r, around.r), t: Math.max(own.t, around.t), b: Math.min(own.b, around.b) } : around;
        const range = document.createRange();
        range.selectNodeContents(t);
        for (const q of range.getClientRects()) {
          if (q.width <= 0.5) continue;
          const [l, r2, tp, bt] = mode === "whole" ? [q.left, q.right, q.top, q.bottom] : [Math.max(q.left, own.l), Math.min(q.right, own.r), Math.max(q.top, own.t), Math.min(q.bottom, own.b)];
          const slack = Math.max(0, (q.height - (Number.isNaN(lh) ? q.height : lh)) / 2) + 1;
          if (l < cut.l - 1 || r2 > cut.r + 1 || cut.t - tp > slack || bt - cut.b > slack) out.push(`${selector} text hidden by a box that clips (${l.toFixed(0)}..${r2.toFixed(0)} × ${tp.toFixed(0)}..${bt.toFixed(0)} shows ${Math.max(l, cut.l).toFixed(0)}..${Math.min(r2, cut.r).toFixed(0)} × ${Math.max(tp, cut.t).toFixed(0)}..${Math.min(bt, cut.b).toFixed(0)})`);
          const left = Math.max(q.left, clip.l), right = Math.min(q.right, clip.r);
          if (right - left <= 0.5 || Math.min(q.bottom, clip.b) - Math.max(q.top, clip.t) <= 0.5) continue;
          if (left < r.left - 1 || right > r.right + 1) out.push(`${selector} text past its box (${left.toFixed(0)}..${right.toFixed(0)} in ${r.left.toFixed(0)}..${r.right.toFixed(0)})`);
          if (left < -1 || right > innerWidth + 1) out.push(`${selector} text past the screen (${left.toFixed(0)}..${right.toFixed(0)})`);
        }
      }
      for (let p = el.parentElement; p; p = p.parentElement) {
        if (scrollers.some((s) => p!.matches(s))) break;
        const cs = getComputedStyle(p);
        if ((cs.overflowX === "auto" || cs.overflowX === "scroll") && p.scrollWidth > p.clientWidth + 1) out.push(`${p.className || p.tagName} scrolls sideways (${p.scrollWidth}/${p.clientWidth})`);
      }
    }
    const doc = document.scrollingElement!;
    if (mode === "ellipsis" && doc.scrollWidth > doc.clientWidth + 1) out.push(`the page scrolls sideways (${doc.scrollWidth}/${doc.clientWidth})`);
    return [...new Set(out)];
  }, [selector, mode, value, SIDEWAYS_SCROLLERS] as const);
}

/** Each drawn `selector` holds `value` whole and keeps it on the screen (`lineCheck`). */
export async function lineFits(page: Page, where: string, selector: string, value: string) {
  expect(await lineCheck(page, selector, "whole", value), where).toEqual([]);
}

/** Each drawn `selector` is a row value cut by its ellipsis by design, inside its box and the screen, and the page does
 * not scroll sideways (`lineCheck`). */
export async function ellipsisFits(page: Page, where: string, selector: string) {
  expect(await lineCheck(page, selector, "ellipsis"), where).toEqual([]);
}

/** A button that names `value`: wrapped between words into two lines at most, its label cut at the name's end, the
 * whole label its accessible name, and `value` whole in `line`. */
export async function cutButton(page: Page, id: string, value: string, line: string) {
  const b = page.getByTestId(id);
  await expect(b).toHaveAccessibleName(new RegExp(value));
  const m = await b.evaluate((e) => {
    const cs = getComputedStyle(e);
    const label = e.querySelector(":scope > .dash-button-label-cut") ?? e;
    return { lines: Math.round((e.clientHeight - parseFloat(cs.paddingTop) - parseFloat(cs.paddingBottom)) / parseFloat(cs.lineHeight)), cut: label.scrollWidth > label.clientWidth };
  });
  expect(m.lines, `${id} lines`).toBeLessThanOrEqual(2);
  expect(m.cut, `${id} ends in its ellipsis`).toBe(true);
  await expect(page.getByTestId(line)).toContainText(value);
  expect(await namesCut(page, `[data-testid="${line}"]`)).toEqual([]);
}

/** `id`'s box with this branch's rules for the button and its label on, and with them off (as on main); the same box
 * twice where there are no such rules. */
export async function boxWithAndWithoutRule(page: Page, id: string) {
  return page.evaluate(async (id) => {
    const frame = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const rules: CSSStyleRule[] = [];
    for (const sh of document.styleSheets) for (const r of sh.cssRules) if (r instanceof CSSStyleRule && (r.selectorText.includes(`"${id}"`) && r.style.maxWidth === "100%" || r.selectorText.includes("dash-button-label-cut"))) rules.push(r);
    const b = document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
    const box = () => { const r = b.getBoundingClientRect(); return `${r.width.toFixed(1)}×${r.height.toFixed(1)} at ${r.left.toFixed(1)}`; };
    const on = box();
    if (!rules.length) return { on, off: on };
    const selectors = rules.map((r) => r.selectorText);
    for (const r of rules) r.selectorText = ".no-such-element";
    await frame();
    const off = box();
    rules.forEach((r, i) => (r.selectorText = selectors[i]));
    await frame();
    return { on, off };
  }, id);
}

/** The sides of `id`'s box where its focus ring is painted once Tab reaches it, read off the screen 1 to 5 px outside
 * the box, focused against blurred, once the box holds still; `seen` are the sides the sheet leaves on screen. */
export async function focusRing(page: Page, id: string) {
  const frame = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const button = page.getByTestId(id);
  const still = async () => {
    let last = "";
    for (let i = 0; i < 60; i++) {
      const now = JSON.stringify(await button.boundingBox());
      if (now === last) return now;
      last = now;
      await frame();
    }
    return last;
  };
  let shots: { focused: string; blurred: string; at: Awaited<ReturnType<typeof measure>>; clip: { x: number; y: number; width: number; height: number } } | null = null;
  async function measure() {
    return button.evaluate((e) => {
      const r = e.getBoundingClientRect();
      const seen = { l: 0, t: 0, r: innerWidth, b: innerHeight };
      for (let p = e.parentElement; p; p = p.parentElement) {
        const cs = getComputedStyle(p);
        if (cs.overflowX === "visible" && cs.overflowY === "visible") continue;
        const q = p.getBoundingClientRect();
        Object.assign(seen, { l: Math.max(seen.l, q.left), t: Math.max(seen.t, q.top), r: Math.min(seen.r, q.right), b: Math.min(seen.b, q.bottom) });
      }
      return { x: r.left, y: r.top, w: r.width, h: r.height, seen, focused: e.matches(":focus-visible") };
    });
  }
  for (let attempt = 0; attempt < 4 && !shots; attempt++) {
    await button.focus();
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Tab");
    const before = await still();
    const at = await measure();
    expect(at.focused, `${id} focused from the keyboard`).toBe(true);
    const clip = { x: Math.max(0, at.x - 8), y: Math.max(0, at.y - 8), width: 0, height: 0 };
    clip.width = Math.min(page.viewportSize()!.width, at.x + at.w + 8) - clip.x;
    clip.height = Math.min(page.viewportSize()!.height, at.y + at.h + 8) - clip.y;
    const focused = (await page.screenshot({ clip })).toString("base64");
    await button.blur();
    await frame();
    const blurred = (await page.screenshot({ clip })).toString("base64");
    if (JSON.stringify(await button.boundingBox()) === before) shots = { focused, blurred, at, clip };
  }
  expect(shots, `${id} held still to be read`).not.toBeNull();
  const { focused, blurred, at, clip } = shots!;
  return page.evaluate(async ([focused, blurred, at, clip]) => {
    const pixels = async (png: string) => {
      const img = new Image();
      img.src = `data:image/png;base64,${png}`;
      await img.decode();
      const c = document.createElement("canvas");
      Object.assign(c, { width: img.width, height: img.height });
      const g = c.getContext("2d")!;
      g.drawImage(img, 0, 0);
      return g.getImageData(0, 0, img.width, img.height);
    };
    const [a, b] = [await pixels(focused), await pixels(blurred)];
    const k = a.width / clip.width;
    const changed = ([x, y]: number[]) => {
      const o = (Math.floor((y - clip.y) * k) * a.width + Math.floor((x - clip.x) * k)) * 4;
      return [0, 1, 2].some((c) => Math.abs(a.data[o + c] - b.data[o + c]) > 40);
    };
    const { x, y, w, h, seen } = at;
    const bands: Record<string, number[][]> = { top: [], right: [], bottom: [], left: [] };
    for (let d = 1; d <= 5; d++) {
      for (let t = 4; t < w - 4; t += 2) bands.top.push([x + t, y - d + 0.5]), bands.bottom.push([x + t, y + h + d - 0.5]);
      for (let t = 4; t < h - 4; t += 2) bands.left.push([x - d + 0.5, y + t]), bands.right.push([x + w + d - 0.5, y + t]);
    }
    const out = { seen: [] as string[], painted: [] as string[] };
    for (const [side, points] of Object.entries(bands)) {
      const on = points.filter(([px, py]) => px >= seen.l && px < seen.r && py >= seen.t && py < seen.b);
      if (on.length < points.length / 2) continue;
      out.seen.push(side);
      if (on.filter(changed).length > on.length * 0.15) out.painted.push(side);
    }
    return out;
  }, [focused, blurred, at, clip] as const);
}

/** `id`'s focus ring is painted on every side the sheet leaves on screen, three at least. */
export async function ringShown(page: Page, id: string) {
  const ring = await focusRing(page, id);
  expect(ring.seen.length, `${id}: sides on screen`).toBeGreaterThanOrEqual(3);
  expect(ring.painted, `${id}: focus ring`).toEqual(ring.seen);
}

/** Draws the button labels as an engine without `overflow: clip` does (iOS 15's): the rule's `overflow: hidden` before it. */
export async function withoutClip(page: Page) {
  await page.evaluate(() => {
    for (const sh of document.styleSheets) for (const r of sh.cssRules) if (r instanceof CSSStyleRule && r.selectorText.includes("dash-button-label-cut")) r.style.setProperty("overflow", "hidden");
  });
}

/** App Connect from the fixture app, owned by that username, returning to the long host (or reached through WalletConnect from it). */
export async function connectLong(page: Page, walletConnect = false) {
  await longOwner(page, CONNECT_APP_OWNER);
  await page.evaluate(([link, host, wc]) => {
    const f = window.__dwFixture!;
    f.deliverLinks([wc ? { kind: "appConnect", linkId: link, returnsTo: null, walletConnect: { host, verified: false, walletId: f.world.wallets[0].summary.walletId } } : { kind: "appConnect", linkId: link, returnsTo: host }]);
  }, [CONNECT_LINKS.ok, LONG_HOST, walletConnect] as const);
  await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
  await expect(page.getByTestId("connect-owner")).toContainText(LONG_NAME);
}

/** App Sign from the fixture app, owned by that username, returning to the long host. */
export async function signLong(page: Page, outcome: "ok" | "wrongWallet") {
  await longOwner(page, SIGN_APP_OWNER);
  await page.evaluate(([link, host]) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: link, returnsTo: host }]), [SIGN_LINKS[outcome], LONG_HOST] as const);
  await page.getByTestId("sign-sheet").waitFor();
  await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
  if (outcome === "ok") await expect(page.getByTestId("sign-app-owner")).toContainText(`@${LONG_NAME}`);
}
