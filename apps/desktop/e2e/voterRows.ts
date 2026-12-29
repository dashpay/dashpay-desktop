import { expect, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl } from "./helpers";
import { fromMore } from "./mobile/phone";
import { LONG_WALLET, lineFits, settled } from "./sheetFits";

// The rows of "Your masternodes" in a proposal's pane and a contested username's pane: a 64-character node name
// beside the service the masternode list gives it, here an IPv6 address and port. The name wraps where it must; the
// service is never broken. The window and phone specs run these in every language.

export const IPV6 = "[2001:db8:85a3::8a2e:370:7334]:19999";
export const LANGS = ["en", "ar", "de", "es", "fr", "it", "pl", "uk", "ja", "ko", "pt-BR", "ru", "tr", "zh-Hans"];

export type Pane = "proposal" | "name";
export type Where = { page: Page; phone: boolean; lang: string; extra?: string; theme?: "light" | "dark" };

const ROWS: Record<Pane, string> = {
  proposal: '[data-testid="proposal-pane-masternodes"] > li',
  name: '[data-testid="name-pane-masternodes"] > li',
};

export type Voters = { label: string; service: string | null };
export const LONG_VOTERS: Voters = { label: LONG_WALLET, service: IPV6 };
/** Labels for rows without a service: the fixture's own name, a two-word label, one-word labels of 8 to 24 characters
 * and a 64-character one with no space. */
export const NO_SERVICE_LABELS = [null, "Home node", "Brussels", "Luxembourgnd", "Amsterdamnode", "Frankfurtmainnod", "Bremerhavenlighthousenod", LONG_WALLET];

/** Every voting masternode of this pane gets `label` and `service` in the wallet's masternode list, as the list can
 * hold them; the list is then read again. */
async function setVoters(page: Page, pane: Pane, voters: Voters) {
  await page.evaluate(
    ({ pane, label, service }) => {
      const f = window.__dwFixture!;
      const w = f.world;
      const hashes = pane === "proposal" ? w.governance.masternodes.map((m) => m.proTxHash) : w.governance.names.names.voters.map((v) => v.proTxHash);
      const template = w.masternodes.rows[0];
      for (const proTxHash of hashes) {
        const i = w.masternodes.rows.findIndex((r) => r.proTxHash === proTxHash);
        if (i >= 0) w.masternodes.rows[i] = { ...w.masternodes.rows[i], label, service };
        else w.masternodes.rows.push({ ...template, proTxHash, label, service, payouts30d: 0, payoutsIncomplete: false, lastPayout: null });
      }
      f.emit({ kind: "masternodes", network: w.launch.network.dirName });
    },
    { pane, ...voters },
  );
}

/** The pane open with its voting rows drawn, in a window or a phone's sheet; `voters` null keeps the fixture's own
 * (no service, "Masternode 1a2b3c4d"). */
export async function openPane(w: Where, pane: Pane, voters: Voters | null = LONG_VOTERS) {
  const { page, phone } = w;
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(pane === "proposal" ? "governance" : "names", w.theme ?? "light", `${phone ? (w.extra ?? "") : ""}${w.lang === "en" ? "" : `&lang=${w.lang}`}`));
  await page.locator(phone ? '[data-testid="compact-topbar"]' : '[data-testid="toolbar"]').waitFor();
  // The language asked for is the one drawn: a tag the app doesn't know would fall back to English unseen.
  await expect(page.locator("html")).toHaveAttribute("lang", w.lang === "en" ? /^en/ : w.lang);
  if (voters) await setVoters(page, pane, voters);
  if (phone) await fromMore(page, "masternodes");
  else await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("page-masternodes").waitFor();
  const tab = page.getByTestId(pane === "proposal" ? "masternodes-tabs-governance" : "masternodes-tabs-names");
  if (phone) await tab.tap();
  else await tab.click();
  if (phone) {
    const row = pane === "proposal" ? "proposal-row-dash-incubator-nov" : `name-row-${await page.evaluate(() => window.__dwFixture!.world.governance.names.names.contests[0].label)}`;
    await page.getByTestId(row).tap();
  }
  if (voters) await expect(page.locator(ROWS[pane]).first()).toContainText(voters.service ?? voters.label);
  else await page.locator(ROWS[pane]).first().waitFor();
  await page.evaluate(() => document.fonts.ready);
}

/** What is wrong with the drawn voting rows under `rows`, each holding `service` when given: the service split or past
 * its row, the name side narrower than the service, the vote's status squeezed below its one-line width (unless it
 * has the row), broken inside a word, off the row's inline end when on a line of its own, or over the name; a row
 * over the next. */
function rowFaults([rows, service]: readonly [string, string | null]): string[] {
  const out: string[] = [];
  const lis = [...document.querySelectorAll<HTMLElement>(rows)];
  const rtl = getComputedStyle(lis[0]).direction === "rtl";
  lis.forEach((li, i) => {
    const box = li.getBoundingClientRect();
    const name = li.querySelector<HTMLElement>(":scope > span:first-child")!.getBoundingClientRect();
    const statusEl = li.querySelector<HTMLElement>(":scope > span:last-child")!;
    const status = statusEl.getBoundingClientRect();
    if (service) {
      const at = [...li.querySelectorAll("*"), li].flatMap((el) => [...el.childNodes]).find((n) => n.nodeType === Node.TEXT_NODE && n.nodeValue?.includes(service));
      if (!at) out.push(`row ${i}: no service whole in one run of text`);
      else {
        const range = document.createRange();
        const from = at.nodeValue!.indexOf(service);
        range.setStart(at, from);
        range.setEnd(at, from + service.length);
        const rects = [...range.getClientRects()].filter((r) => r.width > 0.5);
        if (new Set(rects.map((r) => Math.round(r.top))).size !== 1) out.push(`row ${i}: the service on more than one line`);
        const width = Math.max(...rects.map((r) => r.right)) - Math.min(...rects.map((r) => r.left));
        for (const r of rects) if (r.left < box.left - 1 || r.right > box.right + 1) out.push(`row ${i}: the service past its row`);
        if (name.width < width - 1) out.push(`row ${i}: the name side (${name.width.toFixed(0)}) narrower than the service (${width.toFixed(0)})`);
      }
    }
    const probe = statusEl.cloneNode(true) as HTMLElement;
    probe.style.cssText = "position:absolute;visibility:hidden;white-space:nowrap;width:max-content";
    li.append(probe);
    const own = probe.getBoundingClientRect().width;
    probe.remove();
    if (status.width < Math.min(own, box.width) - 1) out.push(`row ${i}: the status squeezed (${status.width.toFixed(0)} of its ${own.toFixed(0)} px)`);
    // Each character's line: a new line starts only at a space.
    const walker = document.createTreeWalker(statusEl, NodeFilter.SHOW_TEXT);
    let last: { top: number; ch: string } | null = null;
    for (let t = walker.nextNode(); t; t = walker.nextNode())
      for (let k = 0; k < t.nodeValue!.length; k++) {
        const ch = t.nodeValue![k];
        const range = document.createRange();
        range.setStart(t, k);
        range.setEnd(t, k + 1);
        const r = [...range.getClientRects()].find((q) => q.width > 0);
        if (!r) {
          // The space a line breaks at is drawn with no width.
          if (last && /\s/.test(ch)) last.ch = ch;
          continue;
        }
        if (last && Math.abs(r.top - last.top) > 2 && !/\s/.test(last.ch) && !/\s/.test(ch)) out.push(`row ${i}: the status broken inside a word ("${last.ch}|${ch}")`);
        last = { top: r.top, ch };
      }
    const wrapped = status.top > name.top + 2;
    // A window's row: the status on the name's line, or on its own at the end. A phone stacks it under the name.
    const stacked = getComputedStyle(li).flexDirection === "column";
    if (!stacked && wrapped && Math.abs(rtl ? status.left - box.left : box.right - status.right) > 1) out.push(`row ${i}: the status on its own line off the row's inline end`);
    if (!stacked && !wrapped && (rtl ? status.right > name.left + 1 : status.left < name.right - 1)) out.push(`row ${i}: the status over the name`);
    if (i + 1 < lis.length && box.bottom > lis[i + 1].getBoundingClientRect().top + 0.5) out.push(`row ${i}: over the next row`);
  });
  return out;
}

/** Each row's name side holds the 64-character name whole inside its box, and its service and status are drawn right
 * (`rowFaults`). */
export async function votersFit(w: Where, pane: Pane) {
  await lineFits(w.page, `${pane} pane: the node name`, `${ROWS[pane]} > span:first-child`, LONG_WALLET);
  expect(await w.page.evaluate(rowFaults, [ROWS[pane], IPV6] as const), `${pane} pane: the rows`).toEqual([]);
}

/** The width at which a row's status leaves the name's line, and the rows one pixel either side of it and at it: the
 * list is given each width in turn. */
export async function votersFitAroundFlip(w: Where, pane: Pane) {
  const list = w.page.locator(ROWS[pane]).first().locator("xpath=..");
  const flip = await list.evaluate((ul: HTMLElement) => {
    const wrapped = () => [...ul.children].some((li) => li.lastElementChild!.getBoundingClientRect().top > li.firstElementChild!.getBoundingClientRect().top + 2);
    let lo = 120;
    let hi = 2000;
    ul.style.width = `${hi}px`;
    if (wrapped()) return null;
    while (hi - lo > 1) {
      const mid = Math.floor((lo + hi) / 2);
      ul.style.width = `${mid}px`;
      if (wrapped()) lo = mid;
      else hi = mid;
    }
    return hi;
  });
  expect(flip, `${pane} pane: a width at which every status shares its name's line`).not.toBeNull();
  for (const width of [flip! - 1, flip!, flip! + 1]) {
    await list.evaluate((ul: HTMLElement, width) => void (ul.style.width = `${width}px`), width);
    expect(await w.page.evaluate(rowFaults, [ROWS[pane], IPV6] as const), `${pane} pane: the rows at ${width} px (the flip at ${flip})`).toEqual([]);
  }
}

/** Short names (the fixture's own, no service): every status shares its name's line, as before (a row without a
 * service lays out as on main; the probe of this change compares them box for box). */
export async function shortRowsUnwrapped(w: Where, pane: Pane) {
  const faults = await w.page.evaluate((rows) => {
    const out: string[] = [];
    for (const li of document.querySelectorAll<HTMLElement>(rows))
      if (li.lastElementChild!.getBoundingClientRect().top > li.firstElementChild!.getBoundingClientRect().top + 2) out.push(`${li.textContent}: wrapped`);
    return out;
  }, ROWS[pane]);
  expect(faults, `${pane} pane: short-name rows`).toEqual([]);
}

/** Each row's boxes (the row, its name side, its status) as drawn, then with this change's voting-row rules taken out
 * of the page's style sheets: a row without a service lays out as before them. */
export async function rowsAsWithoutTheRules(w: Where, pane: Pane) {
  await settled(w.page);
  const [on, off] = await w.page.evaluate((rows) => {
    // Against the list's own box: taking the rules out restyles the page, which can move a sheet WebKit left a frame short.
    const boxes = () => [...document.querySelectorAll<HTMLElement>(rows)].flatMap((li) => {
      const list = li.parentElement!.getBoundingClientRect();
      return [li, ...li.children].map((el) => {
        const r = el.getBoundingClientRect();
        return [r.left - list.left, r.top - list.top, r.width, r.height].map((v) => v.toFixed(2)).join(",");
      });
    });
    const on = boxes();
    const taken: [CSSStyleRule, string][] = [];
    for (const sheet of document.styleSheets)
      for (const rule of sheet.cssRules)
        if (rule instanceof CSSStyleRule && /mg-voter-/.test(rule.selectorText)) {
          taken.push([rule, rule.style.cssText]);
          rule.style.cssText = "";
        }
    const off = boxes();
    for (const [rule, text] of taken) rule.style.cssText = text;
    return [on, taken.length ? off : ["no rule taken out"]];
  }, ROWS[pane]);
  expect(on, `${pane} pane: the rows' boxes, with and without the voting-row rules`).toEqual(off);
}
