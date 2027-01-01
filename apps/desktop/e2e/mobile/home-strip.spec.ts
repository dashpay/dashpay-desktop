import { expect, test, type Page } from "./base";
import { LANGS } from "../languageFit";
import { failOnResizeLoops } from "../resizeLoops";
import { openPhone, settle } from "./phone";

failOnResizeLoops();

// On a short phone Home's balances are side by side. Whatever the amounts, their unit, the text size and the language,
// each is whole and clear of every glyph and text around it: one that is cut or touches a glyph can be misread.

type Balances = { wrong: string[]; smallest: number };

/** What is wrong with the balances now drawn: a glyph or text over another, closer than 4 px to the next balance's on its
 * line, or out of the strip; and the smallest size of an amount or of the line under it. */
const read = (page: Page): Promise<Balances> =>
  page.getByTestId("hero-breakdown").evaluate((strip) => {
    type Part = { cell: number; says: string; box: DOMRect };
    const parts: Part[] = [];
    const cells = [...strip.querySelectorAll(".breakdown-cell")];
    cells.forEach((el, cell) => {
      for (const glyph of el.querySelectorAll(".breakdown-icon, .glyph")) parts.push({ cell, says: glyph.matches(".glyph") ? "its Dash sign" : "its glyph", box: glyph.getBoundingClientRect() });
      const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let node = walk.nextNode(); node; node = walk.nextNode()) {
        const of = node.parentElement!;
        // Text for a screen reader alone is a pixel wide; a balance being hidden or shown is drawn twice.
        if (!node.textContent!.trim() || !of.checkVisibility({ opacityProperty: true, visibilityProperty: true }) || of.closest("[inert]") || of.getBoundingClientRect().width <= 1) continue;
        const range = document.createRange();
        range.selectNodeContents(node);
        for (const box of range.getClientRects()) if (box.width > 1 && box.height > 3) parts.push({ cell, says: `“${node.textContent!.trim()}”`, box });
      }
    });
    const drawn = parts.filter((p) => p.box.width > 0);
    const wrong: string[] = [];
    const line = strip.getBoundingClientRect();
    if (cells.length === 0) wrong.push("no balance is drawn");
    if (strip.scrollWidth > strip.clientWidth) wrong.push(`the strip scrolls sideways: ${strip.scrollWidth} in ${strip.clientWidth}`);
    for (const p of drawn) if (p.box.left < line.left || p.box.right > line.right) wrong.push(`${p.says} of balance ${p.cell} leaves the strip`);
    drawn.forEach((a, i) => {
      for (const b of drawn.slice(i + 1)) {
        const high = Math.min(a.box.bottom, b.box.bottom) - Math.max(a.box.top, b.box.top);
        if (high < 4) continue;
        const gap = Math.max(a.box.left, b.box.left) - Math.min(a.box.right, b.box.right);
        if (gap < (a.cell === b.cell ? -1 : 4)) wrong.push(`${a.says} of balance ${a.cell} is ${Math.round(gap)} px from ${b.says} of balance ${b.cell}`);
      }
    });
    return { wrong, smallest: Math.min(...[...strip.querySelectorAll<HTMLElement>(".breakdown-amounts .amount, .breakdown-subtitle")].filter((el) => el.innerText.trim()).map((el) => parseFloat(getComputedStyle(el).fontSize))) };
  });

const SCALES = [1, 1.15, 1.3, 1.5];
const open = async (page: Page, width: number, scale: number, extra = "") => {
  await page.setViewportSize({ width, height: 640 });
  await openPhone(page, "funded", "light", `&textScale=${scale}${extra}`);
  await expect(page.getByTestId("breakdown-platform")).toBeVisible();
};

for (const width of [320, 360])
  for (const scale of SCALES) {
    test(`three balances side by side are whole and apart in every language, ${width} wide, text ×${scale}`, async ({ page }) => {
      await open(page, width, scale);
      const found: string[] = [];
      for (const lang of ["en", ...LANGS]) {
        await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await settle(page);
        found.push(...(await read(page)).wrong.map((what) => `${lang}: ${what}`));
      }
      expect(found).toEqual([]);
    });

    test(`long amounts step down or take a second line, never too small, ${width} wide, text ×${scale}`, async ({ page }) => {
      test.slow(); // it opens Home four times, with five balances each
      const found: string[] = [];
      for (const [unit, extra] of [["dash", ""], ["dash in Arabic", "&lang=ar"], ["milliDash", "&unit=milliDash"], ["duffs", "&unit=duffs"]]) {
        await open(page, width, scale, extra);
        const amount = page.getByTestId("breakdown-core").locator(".breakdown-amounts .amount-number");
        let before = await amount.innerText();
        for (const confirmed of [3_019_698_287, 123_456_789_012, 12_345_678_901_234]) {
          await page.evaluate((duffs) => {
            const f = window.__dwFixture!;
            const { summary } = f.world.wallets[0];
            summary.balances = { ...summary.balances!, confirmed: duffs };
            f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: summary.walletId, balances: summary.balances });
          }, confirmed);
          if (confirmed !== 3_019_698_287) await expect(amount).not.toHaveText(before);
          before = await amount.innerText();
          await settle(page);
          const { wrong, smallest } = await read(page);
          found.push(...wrong.map((what) => `${confirmed} in ${unit}: ${what}`));
          if (smallest < 11) found.push(`${confirmed} in ${unit}: an amount is ${smallest} px high`);
        }
        // With a payment on its way the line under a balance has an amount too.
        const pending = page.getByTestId("breakdown-core").locator(".breakdown-subtitle");
        for (const unconfirmed of [150_000_000, 123_456_789_012]) {
          const said = (await pending.textContent())!;
          await page.evaluate((duffs) => {
            const f = window.__dwFixture!;
            const { summary } = f.world.wallets[0];
            summary.balances = { ...summary.balances!, confirmed: 3_019_698_287, unconfirmed: duffs };
            f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: summary.walletId, balances: summary.balances });
          }, unconfirmed);
          await expect(pending).not.toHaveText(said);
          await expect(pending).not.toHaveText("");
          await settle(page);
          const { wrong, smallest } = await read(page);
          found.push(...wrong.map((what) => `${unconfirmed} on its way in ${unit}: ${what}`));
          if (smallest < 11) found.push(`${unconfirmed} on its way in ${unit}: an amount is ${smallest} px high`);
        }
        // Hidden and shown again: the balances have the room they had.
        const shown = await page.getByTestId("hero-breakdown").innerText();
        for (const hidden of [true, false]) {
          await page.getByTestId("compact-discreet").tap();
          await expect(page.getByTestId("compact-discreet")).toHaveAttribute("aria-pressed", String(hidden));
          await expect(page.getByTestId("hide-leaving")).toHaveCount(0);
          if (hidden) expect(await page.getByTestId("hero-breakdown").innerText()).not.toBe(shown);
          await settle(page);
          found.push(...(await read(page)).wrong.map((what) => `${hidden ? "hidden" : "shown again"} in ${unit}: ${what}`));
        }
        expect(await page.getByTestId("hero-breakdown").innerText()).toBe(shown);
      }
      expect(found).toEqual([]);
    });
  }

/** From the page's first frame, counts those drawn with the balances, and of them those in the web font (`inFont`), and notes
 * each in which they do not fit: the strip scrolls sideways, or two balances on a line touch. Read by an observer made anew
 * in every frame, so after the page's own have fitted it. */
const watchFrames = (page: Page) =>
  page.addInitScript(() => {
    const seen = { drawn: 0, inFont: 0, wrong: [] as string[] };
    (window as unknown as { __strip: typeof seen }).__strip = seen;
    const look = () => {
      const strip = document.querySelector<HTMLElement>('[data-testid="hero-breakdown"]');
      const cells = [...(strip?.querySelectorAll(".breakdown-cell") ?? [])].map((cell) => cell.getBoundingClientRect());
      if (!strip || cells.length === 0 || strip.clientWidth === 0) return;
      seen.drawn++;
      const type = getComputedStyle(strip.querySelector(".breakdown-amount") ?? strip);
      const size = type.fontSize;
      if ([...document.fonts].some((face) => face.status === "loaded" && face.weight === type.fontWeight)) seen.inFont++;
      if (strip.scrollWidth > strip.clientWidth) seen.wrong.push(`frame ${seen.drawn}: ${strip.scrollWidth} in ${strip.clientWidth}, at ${size}`);
      cells.forEach((a, n) => {
        for (const b of cells.slice(n + 1)) if (Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 4 && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5) seen.wrong.push(`frame ${seen.drawn}: two balances overlap, at ${size}`);
      });
    };
    const probe = document.createElement("div");
    probe.style.cssText = "position:fixed;left:0;top:0;height:1px;width:1px;visibility:hidden";
    let last: ResizeObserver | null = null;
    const frame = () => {
      last?.disconnect();
      if (!probe.isConnected) document.body?.append(probe);
      last = new ResizeObserver(look);
      last.observe(probe);
      requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  });

const drawn = (page: Page) => page.evaluate(() => (window as unknown as { __strip: { drawn: number; inFont: number; wrong: string[] } }).__strip);

/** Opens Home with the web font held back until it is drawn without it; `arriving` runs between the two. */
async function fontLate(page: Page, width: number, extra: string, arriving?: () => Promise<void>) {
  const waiting: (() => void)[] = [];
  let held = true;
  await page.route(/\.woff2?(\?|$)/, async (route) => {
    if (held) await new Promise<void>((go) => waiting.push(go));
    await route.continue();
  });
  await page.setViewportSize({ width, height: 568 });
  // The page's load waits for the font: Home is drawn before it.
  const opened = openPhone(page, "funded", "light", extra);
  await expect(page.getByTestId("breakdown-platform")).toBeVisible({ timeout: 20_000 });
  await page.waitForTimeout(400);
  expect(waiting.length, "fonts held back").toBeGreaterThan(0);
  await arriving?.();
  held = false;
  for (const go of waiting.splice(0)) go();
  await opened;
  await settle(page);
  // An idle WebKit draws nothing, and fits nothing, until it has to: a picture makes it.
  await page.screenshot();
}

// The web font, arriving after Home is drawn, widens the amounts and they step down. The browser reports no loop of the
// observer that fits them (`failOnResizeLoops`). Apart from the test below: what watches the frames there hides a loop.
for (const width of [320, 360])
  test(`a web font that arrives late fits the balances again, with no resize loop, ${width} wide`, async ({ page }) => {
    const amount = page.getByTestId("hero-breakdown").locator(".breakdown-amount").first();
    const wide = () => amount.evaluate((el) => `${getComputedStyle(el).fontSize} ${el.getBoundingClientRect().width.toFixed(1)}`);
    let before = "";
    await fontLate(page, width, "&textScale=1.3", async () => void (before = await wide()));
    expect(await wide(), "drawn in the web font").not.toBe(before);
    expect((await read(page)).wrong).toEqual([]);
  });

// In every frame drawn with the balances they fit, before the web font and from the frame it is first drawn in.
for (const width of [320, 360])
  for (const scale of SCALES)
    for (const unit of ["dash", "milliDash"])
      test(`the balances fit in every frame, the web font late, ${width} wide, text ×${scale}, ${unit}`, async ({ page }, info) => {
        await watchFrames(page);
        let before = { drawn: 0, inFont: 0 };
        await fontLate(page, width, `&textScale=${scale}${unit === "dash" ? "" : `&unit=${unit}`}`, async () => void (before = await drawn(page)));
        expect((await read(page)).wrong).toEqual([]);
        const frames = await drawn(page);
        expect(frames.wrong).toEqual([]);
        expect(before.inFont, "frames in the web font while it is held back").toBe(0);
        const webkit = info.project.name === "iphone-webkit";
        test.skip(webkit && frames.inFont === 0, "this WebKit drew no frame in the web font");
        if (!webkit) expect(before.drawn, "frames before the font").toBeGreaterThan(0);
        expect(frames.inFont, "frames in the web font").toBeGreaterThan(0);
      });
