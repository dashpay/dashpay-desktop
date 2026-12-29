import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
// Every tab's page, scrolled to its end, ends clear of the tab bar: on iOS clear of the floating
// capsule and, where the scrim shows (no pinned action bar), the 16 pt fade above it too, so nothing
// is hidden or faded at a page's foot.

const CASES: [string, string, (p: Page) => Promise<void>][] = [
  ["home", "fiat", async () => {}],
  ["activity", "fiat", async (p) => void (await p.getByTestId("tab-activity").tap(), await p.getByTestId("tx-list").waitFor())],
  ["contacts", "dashpay-registered", async (p) => void (await p.getByTestId("tab-contacts").tap(), await p.getByTestId("page-contacts").waitFor())],
  ["join", "fiat", async (p) => void (await p.getByTestId("tab-contacts").tap(), await p.getByTestId("page-joinDashPay").waitFor())],
  ["more", "dashpay-registered", async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("page-more").waitFor())],
  ["more-settings", "fiat", async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-settings").tap(), await p.getByTestId("more-list-settings").waitFor())],
  ["more-tools", "fiat", async (p) => { await fromMore(p, "tools"); await p.getByTestId("more-list-tools").waitFor(); }],
];
for (const [name, sc, go] of CASES) test(`${name} ends clear of the tab bar`, async ({ page }, info) => {
  await openPhone(page, sc, "light", "&safeTop=62&safeBottom=34", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-bar").waitFor();
  await go(page);
  await settle(page);
  const r = await page.evaluate(async () => {
    // A page may still be filling in (Home reads more pages of activity until it has enough rows):
    // scroll every scroller to its end until no scroller grows for a few frames.
    const frame = () => new Promise((done) => requestAnimationFrame(done));
    let heights = "";
    for (let quiet = 0, n = 0; quiet < 4 && n < 120; n++) {
      const now: number[] = [];
      for (const el of document.querySelectorAll<HTMLElement>("*")) {
        const c = getComputedStyle(el);
        if ((c.overflowY === "auto" || c.overflowY === "scroll") && el.scrollHeight > el.clientHeight + 2) {
          el.scrollTop = el.scrollHeight;
          now.push(el.scrollHeight);
        }
      }
      quiet = now.join() === heights ? quiet + 1 : 0;
      heights = now.join();
      await frame();
    }
    return new Promise<{ bar: number; last: number; text: string; scrim: boolean }>((res) => requestAnimationFrame(() => requestAnimationFrame(() => {
      const bar = document.querySelector('[data-testid="tab-bar"]')!.getBoundingClientRect();
      let worst = { b: 0, t: "" };
      const main = document.querySelector(".app-page > main") ?? document.body;
      for (const el of main.querySelectorAll<HTMLElement>("h1,h2,h3,p,span,button,a,li")) {
        const rr = el.getBoundingClientRect();
        if (!rr.height || !(el.textContent ?? "").trim() || el.closest('[data-testid="tab-bar"]')) continue;
        const cs = getComputedStyle(el); if (cs.visibility === "hidden" || cs.display === "none") continue;
        if (rr.bottom > worst.b && rr.top < window.innerHeight) worst = { b: rr.bottom, t: (el.textContent ?? "").trim().slice(0, 30) };
      }
      const scrim = document.querySelector<HTMLElement>(".tab-bar-scrim");
      res({ bar: bar.top, last: worst.b, text: worst.t, scrim: !!scrim && getComputedStyle(scrim).display !== "none" });
    })));
  });
  const clearance = r.scrim ? 16 : 0;
  expect(r.last, `"${r.text}" ends at ${Math.round(r.last)}, the bar starts at ${Math.round(r.bar)}`).toBeLessThanOrEqual(r.bar - clearance + 0.5);
});
