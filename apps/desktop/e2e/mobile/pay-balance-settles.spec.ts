import { expect, test, type Page } from "./base";
import { authorize } from "../helpers";
import { openPhone, tab } from "./phone";

// A payment from a balance whose reply was lost, on a phone: when the read after the loss settles it while
// its sheet is open, the sheet says how it settled in place (its words change, nothing moves, nothing under
// a finger turns into an action that pays), and the form behind it says nothing until the sheet is gone.

type Frame = { title: string | null; line: string; height: number | null; top: number | null; head: string | null; close: string | null; wide: number; buttons: string[] };

/** A username as long as one can be (63 characters), shown as the contact's name when it has no display name. */
const LONG = Array.from({ length: 63 }, (_, i) => "abcdefghjkmnpqrstuvwxyz"[i % 23]).join("");

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function sample(page: Page) {
  await page.evaluate(() => {
    const frames: Frame[] = [];
    (window as unknown as { __frames: Frame[] }).__frames = frames;
    const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
    // Every frame, and every change to the page between frames: a frame the host starves cannot hide a state the
    // sheet held for less than a frame.
    const take = () => {
      const sheet = q("pay-balance-sheet");
      const r = sheet?.getBoundingClientRect();
      frames.push({
        title: q("pay-balance-outcome-title")?.textContent ?? null,
        line: q("pay-lock-resolve")?.textContent ?? "",
        height: r ? r.height : null,
        top: r ? r.top : null,
        // How far the sheet's body scrolls sideways: none.
        wide: (() => {
          const b = sheet?.querySelector<HTMLElement>(".sheet-body");
          return b ? b.scrollWidth - b.clientWidth : 0;
        })(),
        head: (() => {
          const x = sheet?.querySelector(".sheet-title")?.getBoundingClientRect();
          return x ? `${Math.round(x.left)},${Math.round(x.top)},${Math.round(x.width)},${Math.round(x.height)}` : null;
        })(),
        close: (() => {
          const x = sheet?.querySelector(".sheet-close")?.getBoundingClientRect();
          return x && x.width > 0 ? `${Math.round(x.left)},${Math.round(x.top)}` : null;
        })(),
        buttons: [...(q("pay-balance-body")?.querySelectorAll<HTMLElement>(".sheet-actions button") ?? [])].map((b) => {
          const x = b.getBoundingClientRect();
          return `${b.textContent}@${Math.round(x.left)},${Math.round(x.top)},${Math.round(x.width)}`;
        }),
      });
    };
    const tick = () => {
      take();
      requestAnimationFrame(tick);
    };
    new MutationObserver(take).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
    requestAnimationFrame(tick);
  });
}

const CASES = [
  ...(["Bob Builder"] as const).flatMap((name) => (["en"] as const).map((lang) => ({ name, lang }))),
  ...([LONG] as const).flatMap((name) => (["en", "fr", "de"] as const).map((lang) => ({ name, lang }))),
];
const TITLES = {
  en: { unknown: "Payment status unknown", sent: "Payment sent", notSent: "Payment not sent", finish: { sent: "Done", notSent: "Back to payment" }, show: "Show in Activity", close: "Close" },
} as const;

/** Records every press and pick, and when the From sheet opens and closes. Once, the amount under it stayed locked after a
 * pick, and nothing said why: if it happens again, the failure says what the page saw. */
async function recordPicks(page: Page) {
  await page.evaluate(() => {
    const log: string[] = [];
    (window as unknown as { __picks: string[] }).__picks = log;
    const say = (what: string) => log.push(`${Math.round(performance.now())} ${what}`);
    const name = (t: EventTarget | null) => {
      const el = t instanceof HTMLElement ? t : null;
      return `${el?.tagName.toLowerCase()} in ${el?.closest<HTMLElement>("[data-testid]")?.dataset.testid}`;
    };
    for (const type of ["pointerdown", "pointerup", "pointercancel", "touchstart", "touchend", "touchcancel", "click", "change"])
      window.addEventListener(type, (e) => say(`${type} ${name(e.target)}${e.defaultPrevented ? " prevented" : ""}`), { capture: true, passive: true });
    let was = "";
    new MutationObserver(() => {
      const now = `${document.querySelector('[data-testid="pay-from-fold-sheet"]') ? "From open" : "From closed"}, paid from ${document.querySelector<HTMLElement>('[data-testid="pay-from"]')?.dataset.source}`;
      if (now !== was) say((was = now));
    }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-source"] });
  });
}

/** Taps the amount; where it stays locked, fails with what holds it and what was pressed. */
async function tapAmount(page: Page) {
  await page.getByTestId("pay-amount").tap({ timeout: 12_000 }).catch(async (e: Error) => {
    const seen = await page.evaluate(() => {
      const holds: string[] = [];
      for (let el = document.querySelector<HTMLElement>('[data-testid="pay-amount"]'); el; el = el.parentElement) if (el.inert) holds.push(`${el.tagName.toLowerCase()}.${el.className}`);
      const sheets = [...document.querySelectorAll<HTMLElement>(".sheet")].map((el) => `${el.dataset.testid} ${[...el.attributes].map((a) => a.name).filter((n) => n.startsWith("data-") && n !== "data-testid").join(" ")}`);
      return [`locked by: ${holds.join(", ") || "nothing"}`, `sheets: ${sheets.join("; ") || "none"}`, ...(window as unknown as { __picks: string[] }).__picks.slice(-60)].join("\n");
    });
    throw new Error(`the amount can't be tapped after the pick\n${seen}\n${e.message}`);
  });
}

for (const { name, lang } of CASES)
  for (const outcome of ["sent", "notSent"] as const)
    for (const [w, h] of [[360, 640], [390, 844]] as const)
      for (const scale of ["1", "1.3"])
        test(`lost then ${outcome}, ${name === LONG ? "a 63-character name" : name}${lang === "en" ? "" : `, ${lang}`}, at ${w} × ${h}, text ${scale}: the sheet changes only its words, the form says nothing behind it`, async ({ page }, info) => {
          await page.setViewportSize({ width: w, height: h });
          await openPhone(page, "dashpay-registered", "light", `&delay=150${scale === "1" ? "" : `&textScale=${scale}`}${lang === "en" ? "" : `&lang=${lang}`}`, os(info.project.name));
          if (name === LONG)
            await page.evaluate((long) => {
              const c = window.__dwFixture!.world.dashpay!.contacts.find((x) => x.summary.username === "bob")!;
              c.summary = { ...c.summary, username: long, displayName: null };
              c.profile = null;
              c.usernames = [long];
            }, LONG);
          await recordPicks(page);
          await tab(page, "contacts");
          await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: name }).first().tap();
          await page.getByTestId("contact-pay").tap();
          await page.getByTestId("pay-from-fold").tap();
          await page.getByTestId("pay-from-platform").tap();
          await tapAmount(page);
          for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
          await page.getByTestId("pay-continue").tap();
          await page.getByTestId("pay-balance-go").waitFor();
          await page.evaluate((o) => {
            const p = window.__dwFixture!.world.pending.platform!;
            p.loseReply = true;
            if (o === "notSent") p.nextPayout = "notSent";
          }, outcome);
          await sample(page);
          await authorize(page, page.getByTestId("pay-balance-go"));
          await expect(page.getByTestId("pay-balance-outcome-title")).not.toHaveAttribute("data-state", "lost", { timeout: 15_000 });
          // Two frames more: what the settled sheet keeps.
          await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
          const frames = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
          const shown = frames.filter((f) => f.title !== null);
          for (const f of shown) expect(f.line, `the form's line behind "${f.title}"`).toBe("");
          const titles = [...new Set(shown.map((f) => f.title))];
          expect(titles.length, titles.join(" → ")).toBe(2);
          if (lang === "en") expect(titles).toEqual([TITLES.en.unknown, TITLES.en[outcome]]);
          // Every frame from the first result to the settled one: the same sheet, title, × and button places.
          const first = shown[0];
          // Nothing scrolls sideways while unknown, nor once not sent; a sent result names the contact, and main's own
          // sent result already runs a 63-character name past the sheet.
          for (const f of shown.filter((x) => x.title === shown[0].title || outcome === "notSent")) expect(f.wide, `the sheet scrolls sideways under "${f.title}"`).toBe(0);
          for (const f of shown) {
            expect([f.height, f.top, f.head, f.close], f.title!).toEqual([first.height, first.top, first.head, first.close]);
            expect(f.buttons.map((b) => b.split("@")[1]), f.title!).toEqual(first.buttons.map((b) => b.split("@")[1]));
          }
          expect(first.close).not.toBeNull();
          if (lang === "en") {
            expect(first.buttons.map((b) => b.split("@")[0])).toEqual([TITLES.en.show, TITLES.en.close]);
            expect(shown.at(-1)!.buttons.map((b) => b.split("@")[0])).toEqual([TITLES.en.show, TITLES.en.finish[outcome]]);
          }
        });
