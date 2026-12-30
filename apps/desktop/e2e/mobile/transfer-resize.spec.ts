import { expect, test, type Page } from "./base";
import { failOnResizeLoops, resizeLoops } from "../resizeLoops";
import { enableCoinJoin, openPhone, settle } from "./phone";

// Transfer's sheet lays itself out tighter, and stops on a row's edge, as its room changes. It must do that before the
// frame is painted and never from inside a ResizeObserver callback for a box another callback of the same frame was
// already given: that leaves a notification undelivered ("ResizeObserver loop …"). Two things change the room while the
// sheet is open: the window narrowing (a phone turned, a split view) and a line under the amount growing as it is typed.
// For each, every state of every route, on the three phone projects: no loop, and every painted frame at a width is
// that width's one layout (no frame of the layout before the sheet fitted).

failOnResizeLoops();

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const insets = () => (os(test.info().project.name) === "ios" ? "&safeTop=47&safeBottom=34" : "&safeTop=24&safeBottom=16");

const WIDE = { width: 412, height: 800 };
const NARROW = { width: 360, height: 740 };
// Shorter than 700: the keypad's keys are smaller there, so the keypad's height changes with the window's.
const SHORT = { width: 412, height: 690 };

async function pick(page: Page, end: "from" | "to", pool: string) {
  if ((await page.getByTestId(`transfer-${end}`).getAttribute("data-pool")) === pool) return;
  await page.getByTestId(`transfer-${end}`).tap();
  await page.getByTestId(`transfer-picker-${pool}`).tap();
  await expect(page.getByTestId(`transfer-${end}`)).toHaveAttribute("data-pool", pool);
  await settle(page);
}

async function key(page: Page, text: string) {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await settle(page);
}

/** The sheet's words, until they hold for ten frames: a quote or a plan still arriving changes them. */
async function wordsSettled(page: Page) {
  await page.waitForFunction(
    () =>
      new Promise<boolean>((done) => {
        const words = () => document.querySelector<HTMLElement>('[data-testid="transfer-body"]')?.innerText ?? "";
        const first = words();
        let n = 0;
        const next = () => (words() !== first ? done(false) : ++n >= 10 ? done(true) : requestAnimationFrame(next));
        requestAnimationFrame(next);
      }),
    undefined,
    { timeout: 10_000 },
  );
}

/** Records what each frame paints of the sheet: the size of the viewport it is laid out in (WebKit can lay a frame out at
 * the new width and the old height, a viewport of its own), the sheet's text (a hash), the step, the scroll, the room
 * added round the amount, the held form, and where the sheet and its rows stand. Read in a ResizeObserver made after
 * the sheet's own and given only boxes the fits resize, so as the last of a frame's deliveries, once every fit of that
 * frame has run: what the frame paints.
 * One line per frame that resized any of them; `stop` returns them. */
async function sampleFrames(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __frames?: Map<number, string>; __frameNo?: number; __sampler?: ResizeObserver; __sampling?: boolean };
    w.__frames = new Map();
    w.__frameNo = 0;
    w.__sampling = true;
    const tick = () => {
      if (!w.__sampling) return;
      w.__frameNo!++;
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    const r = (sel: string) => {
      const el = document.querySelector(sel);
      if (!el) return "-";
      const b = el.getBoundingClientRect();
      return `${b.top.toFixed(1)}/${b.bottom.toFixed(1)}`;
    };
    const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!;
    const body = sheet.querySelector<HTMLElement>(".sheet-body")!;
    const words = () => {
      let h = 5381;
      // The text, shown or not: a step that hides a line (From's caption, the money under the digits) is layout, not words.
      for (const c of sheet.textContent ?? "") h = ((h * 33) ^ c.charCodeAt(0)) >>> 0;
      return h.toString(16);
    };
    const record = () => {
      w.__frames!.set(
        w.__frameNo!,
        [
          `${document.documentElement.clientWidth}x${document.documentElement.clientHeight}`,
          `words ${words()}`,
          `tight ${sheet.dataset.tight ?? 0}`,
          `scroll ${body.scrollTop.toFixed(1)}`,
          `style ${((sheet.querySelector<HTMLElement>(".transfer-mixing-step") ?? sheet.querySelector<HTMLElement>('[data-testid="transfer-body"] form'))?.style.cssText ?? "").replace(/\s+/g, "")}`,
          `sheet ${r('[data-testid="transfer-sheet"]')}`,
          `from ${r('[data-testid="transfer-from"]')}`,
          `to ${r('[data-testid="transfer-to"]')}`,
          `row ${r(".transfer-amount-row")}`,
          `line ${r('[data-testid="mix-amount-line"]')}`,
        ].join(" "),
      );
    };
    (w as unknown as { __record: () => string }).__record = () => (record(), w.__frames!.get(w.__frameNo!)!);
    w.__sampler = new ResizeObserver(record);
    // Only boxes inside the sheet's body: a shallower one (the scrim, the sheet) would be given to this observer in a
    // frame's first delivery and lower its depth, so that a fit resizing the sheet in that frame would no longer leave a
    // notice undelivered, and the loop this file looks for would not show.
    for (const sel of ['[data-testid="transfer-body"]', ".transfer-ends", ".transfer-amount-row", '[data-testid="mix-amount-line"]']) {
      const el = document.querySelector(sel);
      if (el) w.__sampler.observe(el);
    }
  });
  // The frames, and a last reading taken once the page has settled: a fit that came a frame late by a scroll alone
  // resizes nothing the sampler watches, and shows only there.
  return async () => {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done)))));
    return page.evaluate(() => {
      const w = window as unknown as { __frames?: Map<number, string>; __sampler?: ResizeObserver; __sampling?: boolean; __record: () => string };
      const frames = [...(w.__frames ?? new Map()).values()];
      const settled = w.__record();
      w.__sampling = false;
      w.__sampler?.disconnect();
      return { frames, settled };
    });
  };
}

/** Each frame painted at one size with one text is one layout: the last one's at that size (a frame with other words
 * is other content, not a fit: the Mix form empties its line under the amount for a frame as it reads its amount again
 * after a width change, as main does). At every size the frames were laid out at, WebKit's frame at the new width and
 * the old height among them; and the last frame at the window's new size is what the page settled on. */
function oneLayoutEach(sampled: { frames: string[]; settled: string }, size: { width: number; height: number }, when: string) {
  const { frames, settled } = sampled;
  const sizeOf = (f: string) => f.split(" ")[0];
  const words = (f: string) => f.split(" ")[2];
  const target = `${size.width}x${size.height}`;
  const at = frames.filter((f) => sizeOf(f) === target);
  expect(sizeOf(settled), `${when}: the page settled at ${size.width}×${size.height}`).toBe(target);
  const layout = (f: string) => f.replace(/ words \S+/, "");
  // Where the window's new size resized no box in the sheet's body (taller, with room to spare), nothing was fitted and
  // the sheet only moved: the step, the scroll and the room are those of the last frame painted.
  const fits = (f: string) => f.match(/tight \S+ scroll \S+ style \S*/)![0];
  // Words that came after the last frame (a quote's line under Continue) are content, not a fit.
  const last = at.at(-1) ?? frames.at(-1)!;
  if (words(settled) === words(last)) {
    if (at.length === 0) expect(fits(settled), `${when}: nothing refitted at ${size.width}×${size.height}`).toBe(fits(last));
    else expect(layout(last), `${when}: the last frame at ${size.width}×${size.height} is the settled page`).toBe(layout(settled));
  }
  for (const group of new Set(frames.map(sizeOf))) {
    const inGroup = frames.filter((f) => sizeOf(f) === group);
    const last = inGroup.at(-1)!;
    expect([...new Set(inGroup.filter((f) => words(f) === words(last)))], `${when}: every frame at ${group} is that size's layout`).toEqual([last]);
  }
}

const ROUTES = [
  ["Shield", "core", "shielded"],
  ["Unshield", "shielded", "core"],
  ["Top Up", "core", "platform"],
  ["Mixing", "core", "mixing"],
] as const;

for (const unit of ["dash", "microDash"] as const)
  for (const scale of ["1", "1.3"] as const)
    for (const [name, from, to] of ROUTES)
      test(`${name} in ${unit} at text size ${scale}: narrowed 412 → 360 and shortened 800 → 690, and back, in each state, no ResizeObserver loop, each painted frame one layout`, async ({ page }) => {
        test.slow();
        await page.setViewportSize(WIDE);
        await openPhone(page, "funded", "light", `${unit === "dash" ? "" : `&unit=${unit}`}&textScale=${scale}${insets()}${to === "mixing" ? "&coinjoin=on" : ""}`, os(test.info().project.name));
        if (to === "mixing") await enableCoinJoin(page);
        await page.getByTestId("shortcut-transfer").tap();
        await page.getByTestId("amount-keypad").waitFor();
        await settle(page);
        await pick(page, "from", from);
        await pick(page, "to", to);
        const mixing = to === "mixing";
        const field = page.getByTestId(mixing ? "mix-amount-amount" : "transfer-amount");
        const max = page.getByTestId(mixing ? "mix-amount-max" : "transfer-max");
        if (mixing) {
          await field.tap();
          await page.getByTestId("amount-keypad").waitFor();
          await settle(page);
        }
        const clear = async () => (await field.fill(""), await settle(page));
        const long = unit === "dash" ? "30.19698" : "30196982.87";
        for (const [state, enter] of [
          ["at rest", async () => {}],
          ["typed", () => key(page, "1")],
          ["refused", async () => (await clear(), await key(page, unit === "dash" ? "9999" : "99999999"))],
          ["Max", async () => (await clear(), await max.tap(), await settle(page))],
          ["cleared", clear],
          ["a long amount", async () => (await clear(), await key(page, long))],
        ] as const) {
          await enter();
          await wordsSettled(page);
          for (const [size, back] of [
            [NARROW, WIDE],
            [WIDE, NARROW],
            [SHORT, WIDE],
            [WIDE, SHORT],
          ] as const) {
            const stop = await sampleFrames(page);
            await page.setViewportSize(size);
            await settle(page);
            const sampled = await stop();
            const when = `${state}, ${back.width}×${back.height} → ${size.width}×${size.height}`;
            expect.soft(await resizeLoops(page), `${when}: no ResizeObserver loop`).toEqual([]);
            oneLayoutEach(sampled, size, when);
          }
        }
      });

// The second trigger: the Mix form's line under the amount growing as an amount is typed. Typed "3", the plan sentence
// takes its lines; then the line grows by several more in one change (held five lines tall here, standing in for a form
// whose line outgrows the height it holds, as a long refusal does), on a phone short enough that the step has to lay
// out tighter or scroll for it. No loop; every frame painted with the grown line is already the fitted layout, the
// line whole over Start.
for (const [width, height, scale] of [[375, 667, "1"], [375, 667, "1.3"], [360, 740, "1"], [360, 740, "1.3"]] as const)
  test(`Mixing, ${width}×${height} at text size ${scale}: the line under the amount grows by several lines, no ResizeObserver loop, no frame unfitted`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "funded", "light", `&textScale=${scale}${insets()}&coinjoin=on`, os(test.info().project.name));
    await enableCoinJoin(page);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await pick(page, "to", "mixing");
    await page.getByTestId("mix-amount-amount").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    const line = page.getByTestId("mix-amount-line");
    const lineHeight = () => line.evaluate((el) => el.getBoundingClientRect().height);
    await key(page, "3");
    await expect(line).toHaveText(/\S/);
    await wordsSettled(page);
    const typed = await lineHeight();
    const stop = await sampleFrames(page);
    await line.evaluate((el) => (el.style.minHeight = "calc(5 * var(--dw-type-footnote-line))"));
    await settle(page);
    const { frames, settled } = await stop();
    const grown = await lineHeight();
    expect(grown, "the line grew").toBeGreaterThan(typed + 1);
    expect(await resizeLoops(page), "no ResizeObserver loop").toEqual([]);
    const withGrown = frames.filter((f) => {
      const m = f.match(/line (-?[\d.]+)\/(-?[\d.]+)/);
      return !!m && Math.abs(Number(m[2]) - Number(m[1]) - grown) <= 0.5;
    });
    expect(withGrown.length, "frames painted with the grown line").toBeGreaterThan(0);
    expect([...new Set(withGrown)], "every frame with the grown line is the settled layout").toEqual([withGrown.at(-1)]);
    expect(withGrown.at(-1)!.replace(/ words \S+/, ""), "the last frame is the settled page").toBe(settled.replace(/ words \S+/, ""));
    const start = await page.getByTestId("mix-amount-start").boundingBox();
    const box = await line.boundingBox();
    expect(box!.y + box!.height, "the line whole over Start").toBeLessThanOrEqual(start!.y + 0.5);
  });

// Mixing's held form is taken off to the fraction of a pixel where the body cannot hold it (narrowed with the keypad up,
// text size 1.3, no status or home bar): the sheet then stands at its full height, its top on the top of the room the
// scrim leaves it. Taken off by `scrollHeight`, which rounds, it came off a fraction too far and the sheet stopped short.
for (const unit of ["dash", "microDash"] as const)
  test(`Mixing in ${unit} at text size 1.3, narrowed 412 → 360 with the keypad up: the sheet at its full height, not a fraction short`, async ({ page }) => {
    await page.setViewportSize(WIDE);
    await openPhone(page, "funded", "light", `${unit === "dash" ? "" : `&unit=${unit}`}&textScale=1.3&coinjoin=on`, os(test.info().project.name));
    await enableCoinJoin(page);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await pick(page, "to", "mixing");
    await page.getByTestId("mix-amount-amount").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await page.setViewportSize(NARROW);
    await settle(page);
    const short = await page.evaluate(() => {
      const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!;
      const scrim = sheet.closest<HTMLElement>(".sheet-scrim")!;
      return sheet.getBoundingClientRect().top - scrim.getBoundingClientRect().top - parseFloat(getComputedStyle(scrim).paddingTop);
    });
    expect(short, "how far the sheet's top stands below the top of its room").toBeLessThanOrEqual(0.01);
  });

// Mixing marks the swap covered while the header covers it, as the amount routes do: scrolled through the step, at a
// phone too short for From and To both, the mark follows the swap's place under the header.
for (const scale of ["1.3"] as const)
  test(`Mixing, 360×640 at text size ${scale}: the swap's covered mark follows the header as the step scrolls`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "funded", "light", `&textScale=${scale}${insets()}&coinjoin=on`, os(test.info().project.name));
    await enableCoinJoin(page);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await pick(page, "to", "mixing");
    await page.getByTestId("mix-amount-amount").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    const marks = await page.evaluate(async () => {
      const body = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"] .sheet-body')!;
      const ends = body.querySelector<HTMLElement>(".transfer-ends")!;
      const swap = ends.querySelector<HTMLElement>(".transfer-swap")!;
      const frame = () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
      const out: { at: number; covered: boolean; marked: boolean }[] = [];
      // The user's own scroll (a finger on the body), which the step leaves where it is.
      body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
      const end = body.scrollHeight - body.clientHeight;
      for (const at of [0, end / 2, end, 0]) {
        body.scrollTop = at;
        await frame();
        out.push({ at: body.scrollTop, covered: swap.getBoundingClientRect().top < body.getBoundingClientRect().top - 0.5, marked: ends.hasAttribute("data-swap-covered") });
      }
      return out;
    });
    expect(marks.some((m) => m.covered), "the step scrolls far enough for the header to cover the swap").toBe(true);
    for (const m of marks) expect(m.marked, `scrolled ${m.at}: marked as the swap is covered`).toBe(m.covered);
  });
