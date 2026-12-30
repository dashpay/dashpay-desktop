import { mkdirSync, writeFileSync } from "node:fs";
import { expect, test, type Locator, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { openActivity, openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// With a unit smaller than a Dash its name is written beside the figure, which is wider than the
// mark. At both phone widths, at text ×1 and ×1.3, in mDASH, μDASH and duffs on both networks, every
// amount on Home, in History, a transaction's heading, the Send review and Receive's request stays
// inside its page or sheet: no clip, no ellipsis, no text under it.
// DW_FIT_OUT=1 also writes each screen's measures to glyph-measure/.

const UNITS = [
  { unit: "milliDash", scale: 1_000 },
  { unit: "microDash", scale: 1_000_000 },
  { unit: "duffs", scale: 100_000_000 },
] as const;
type Unit = (typeof UNITS)[number];
const NETWORKS = ["testnet", "mainnet"] as const;
const TEXT = [1, 1.3] as const;

const typed = (dash: number, u: Unit) => String(Math.round(dash * u.scale * 1e8) / 1e8);

async function openIn(page: Page, scenario: string, u: Unit, network: string, text: number) {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", `${network === "mainnet" ? "&network=mainnet" : ""}${text === 1 ? "" : `&textScale=${text}`}`);
  await page.evaluate((unit) => {
    const f = window.__dwFixture!;
    f.world.settings.ui = { ...f.world.settings.ui, unit: unit as typeof f.world.settings.ui.unit };
    f.relaunch();
  }, u.unit);
  await page.locator('[data-testid="compact-topbar"]').first().waitFor();
}

async function keys(page: Page, text: string) {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

interface Fit {
  where: string;
  text: string;
  lines: number;
  gutter: [number, number];
  problems: string[];
}

/** Each visible amount in `scope`: inside its page's or sheet's content box, not clipped or cut
 * with an ellipsis by an ancestor, and with no other text drawn over it. */
async function measure(scope: Locator): Promise<Fit[]> {
  await settle(scope.page());
  return scope.locator(".amount").filter({ visible: true }).evaluateAll((els) =>
    els.map((el) => {
      const problems: string[] = [];
      const r = el.getBoundingClientRect();
      const box = (el.closest(".sheet-body, .app-page > main, main") as HTMLElement | null) ?? document.documentElement;
      const bs = getComputedStyle(box);
      const br = box.getBoundingClientRect();
      const left = Math.max(0, br.left + box.clientLeft + parseFloat(bs.paddingLeft));
      const right = Math.min(innerWidth, br.left + box.clientLeft + box.clientWidth - parseFloat(bs.paddingRight));
      if (r.left < left - 0.5 || r.right > right + 0.5) problems.push(`outside [${Math.round(left)}, ${Math.round(right)}]: [${Math.round(r.left)}, ${Math.round(r.right)}]`);
      for (let a: HTMLElement | null = el as HTMLElement; a && a !== box.parentElement; a = a.parentElement) {
        const s = getComputedStyle(a);
        const over = a.scrollWidth > a.clientWidth + 1;
        if (s.textOverflow === "ellipsis" && over) problems.push(`ellipsis on ${a.className || a.tagName}`);
        if (a !== el && s.overflowX !== "visible" && s.display !== "contents") {
          const ar = a.getBoundingClientRect();
          const l = ar.left + a.clientLeft;
          if (r.left < l - 0.5 || r.right > l + a.clientWidth + 0.5) problems.push(`clipped by ${a.className || a.tagName}`);
        } else if (a === el && s.overflowX !== "visible" && over) problems.push("clipped by itself");
      }
      const mine = [...el.querySelectorAll(".amount-number, .glyph, .amount-unit")].flatMap((part) => [...part.getClientRects()]).filter((q) => q.width > 0.5);
      const row = (el.parentElement?.closest(".tx-row, .detail-row, li, .breakdown-row, [data-testid^='breakdown-'], .hero, dl > div") as HTMLElement | null) ?? el.parentElement!;
      const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if (el.contains(n) || !n.textContent?.trim()) continue;
        const parent = n.parentElement!;
        if (parent.closest(".sr-only") || getComputedStyle(parent).visibility === "hidden") continue;
        const range = document.createRange();
        range.selectNodeContents(n);
        for (const q of range.getClientRects())
          for (const m of mine) {
            const w = Math.min(q.right, m.right) - Math.max(q.left, m.left);
            const h = Math.min(q.bottom, m.bottom) - Math.max(q.top, m.top);
            if (w > 1 && h > 1) problems.push(`under "${n.textContent.trim().slice(0, 24)}"`);
          }
      }
      const tagged = el.closest("[data-testid]");
      return {
        where: `${tagged?.getAttribute("data-testid") ?? "?"} ${el.className}`.trim(),
        text: (el as HTMLElement).innerText.replace(/\s+/g, " ").trim(),
        lines: new Set(mine.map((q) => Math.round(q.top))).size,
        gutter: [Math.round(r.left - left), Math.round(right - r.right)] as [number, number],
        problems: [...new Set(problems)],
      };
    }),
  );
}

async function check(scope: Locator, screen: string, tag: string) {
  const fits = await measure(scope);
  expect(fits.length, `${screen}: amounts shown`).toBeGreaterThan(0);
  if (process.env.DW_FIT_OUT) {
    mkdirSync("glyph-measure", { recursive: true });
    writeFileSync(`glyph-measure/${tag}-${screen}.json`, JSON.stringify(fits));
  }
  for (const f of fits) expect.soft(f.problems, `${screen}: ${f.where} "${f.text}"`).toEqual([]);
}

for (const u of UNITS)
  for (const network of NETWORKS)
    for (const text of TEXT)
      test.describe(`${u.unit} on ${network} at text ×${text}`, () => {
        const tag = (project: string, flow: string) => `${project}-${u.unit}-${network}-${text}-${flow}`;

        test("Home, an Activity row and a transaction's heading", async ({ page }, info) => {
          await openIn(page, "funded", u, network, text);
          await page.getByTestId("hero-amount").locator(".amount").waitFor();
          await check(page.locator(".page-overview"), "home", tag(info.project.name, "home"));
          // Scrolled, the bar shows the total: its buttons stay whole beside it, each at least its 36 px disc.
          await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
          await expect(page.locator(".compact-topbar[data-mini]")).toHaveCount(1);
          const bar = await page.evaluate(() => {
            const total = document.querySelector('[data-testid="compact-total"]')!.getBoundingClientRect();
            const buttons = [...document.querySelectorAll(".compact-topbar-end .compact-icon-button")].map((b) => b.getBoundingClientRect());
            return { narrowest: Math.min(...buttons.map((b) => b.width)), under: buttons.some((b) => b.left < total.right && b.right > total.left) };
          });
          expect.soft(bar, "the bar's buttons beside its total").toMatchObject({ under: false });
          expect.soft(bar.narrowest, "the bar's buttons beside its total").toBeGreaterThanOrEqual(36);
          await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, 0));
          await openActivity(page);
          const row = page.locator(".tx-row").first();
          await check(page.getByTestId("tx-list"), "activity", tag(info.project.name, "home"));
          await row.tap();
          await page.getByTestId("tx-detail-amount").waitFor();
          await check(page.locator(":is(.sheet-body, main)", { has: page.getByTestId("tx-detail-amount") }).last(), "tx-detail", tag(info.project.name, "home"));
        });

        test("Receive's request", async ({ page }, info) => {
          await openIn(page, "funded", u, network, text);
          await page.getByTestId("tab-money").tap();
          await page.getByTestId("money-receive").tap();
          await page.getByTestId("receive-qr").waitFor();
          await page.getByTestId("request-fold").tap();
          await page.getByTestId("request-amount").tap();
          await keys(page, typed(1.5, u));
          await page.getByTestId("request-create").tap();
          await page.getByTestId("request-ask").waitFor();
          await check(page.getByTestId("request-ask"), "request", tag(info.project.name, "receive"));
        });

        test("the Send review", async ({ page }, info) => {
          await openIn(page, "funded", u, network, text);
          await page.getByTestId("tab-money").tap();
          await page.getByTestId("money-send").tap();
          await page.getByTestId("pay-address").fill(network === "mainnet" ? "XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd" : "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
          await sendFromDash(page);
          await page.getByTestId("pay-amount").tap();
          await keys(page, typed(0.25, u));
          await page.getByTestId("pay-fee-line").waitFor();
          await page.getByTestId("pay-continue").tap();
          await page.getByTestId("pay-confirm").waitFor();
          await check(page.getByTestId("pay-confirm"), "send-review", tag(info.project.name, "send"));
        });
      });
