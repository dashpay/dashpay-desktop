import { expect, test, type Page } from "./base";
import { fixtureUrl } from "../helpers";
import { openActivity, openPhone, settle } from "./phone";

// A phone's filter sheet shows the type and the date; the tax category and the minimum amount sit
// behind "More filters", the last row before the buttons. They open above the row: the row and the
// buttons stay under the thumb, the rows above rise with the sheet's top edge, and where the sheet is
// at its tallest its body scrolls instead. Closed, they are out of the tab order and the
// accessibility tree. A set tax category or minimum keeps them open.

const sheet = (page: Page) => page.getByTestId("tx-filter-sheet");
const more = (page: Page) => page.getByTestId("tx-filter-more");
const groups = (page: Page) => page.getByTestId("tx-filter-more-groups");

async function openSheet(page: Page) {
  await page.getByTestId("tx-filter-open").tap();
  await sheet(page).waitFor();
  await settle(page);
}

async function closeSheet(page: Page) {
  await page.getByTestId("tx-filter-done").tap();
  await expect(sheet(page)).toHaveCount(0);
}

/** One record per painted frame (read after the frame's own work), from now until `stop`. */
async function startFrames(page: Page) {
  await page.evaluate(() => {
    type Frame = { t: number; sheetTop: number; typeInContent: number; rowTop: number; actionsBottom: number; scroll: number };
    const w = window as unknown as { __frames: Frame[]; __recording: boolean };
    w.__frames = [];
    w.__recording = true;
    const read = () => {
      const panel = document.querySelector<HTMLElement>('[data-testid="tx-filter-sheet"]')!;
      const body = panel.querySelector<HTMLElement>(".sheet-body")!;
      const type = panel.querySelector<HTMLElement>('[data-testid="tx-filter-type"]')!;
      const row = panel.querySelector<HTMLElement>('[data-testid="tx-filter-more"]')!;
      const actions = panel.querySelector<HTMLElement>(".filter-sheet-actions")!;
      const top = panel.getBoundingClientRect().top;
      w.__frames.push({
        t: performance.now(),
        sheetTop: top,
        typeInContent: type.getBoundingClientRect().top - top + body.scrollTop,
        rowTop: row.getBoundingClientRect().top,
        actionsBottom: actions.getBoundingClientRect().bottom,
        scroll: body.scrollTop,
      });
    };
    const tick = () =>
      requestAnimationFrame(() =>
        setTimeout(() => {
          if (!w.__recording) return;
          read();
          tick();
        }, 0),
      );
    read();
    tick();
  });
}

/** Once the groups' change has run to its end (their own height let go), two frames more. */
async function settled(page: Page) {
  await page.waitForFunction(() => document.querySelector<HTMLElement>('[data-testid="tx-filter-more-groups"]')!.style.height === "");
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.waitForTimeout(50);
}

async function stopFrames(page: Page) {
  await settled(page);
  return page.evaluate(() => {
    const w = window as unknown as { __frames: { t: number; sheetTop: number; typeInContent: number; rowTop: number; actionsBottom: number; scroll: number }[]; __recording: boolean };
    w.__recording = false;
    return w.__frames;
  });
}

type Frames = Awaited<ReturnType<typeof stopFrames>>;

/** Whether a recording has a frame drawn 50 ms or more after the one before: a 200 ms change can
 * then pass with no frame in between (WebKit in the test container under load). */
const starved = (frames: { t: number }[]) => frames.some((f, i) => i > 0 && f.t - frames[i - 1].t >= 50);

/** Every frame: the row and the buttons where they were; the type group at its place in the
 * content; the sheet's top edge moving one way only; a frame drawn in between, unless starved. */
function holdsStill(frames: Frames, direction: "up" | "down") {
  const first = frames[0];
  if (!starved(frames)) expect(new Set(frames.map((f) => `${Math.round(f.sheetTop)}/${Math.round(f.scroll)}`)).size, JSON.stringify(frames)).toBeGreaterThanOrEqual(3);
  for (const f of frames) {
    expect(Math.abs(f.rowTop - first.rowTop), JSON.stringify(f)).toBeLessThanOrEqual(1);
    expect(Math.abs(f.actionsBottom - first.actionsBottom), JSON.stringify(f)).toBeLessThanOrEqual(1);
    expect(Math.abs(f.typeInContent - first.typeInContent), JSON.stringify(f)).toBeLessThanOrEqual(1);
  }
  for (let i = 1; i < frames.length; i++) {
    const d = frames[i].sheetTop - frames[i - 1].sheetTop;
    if (direction === "up") expect(d, JSON.stringify(frames.map((f) => f.sheetTop))).toBeLessThanOrEqual(0.5);
    else expect(d, JSON.stringify(frames.map((f) => f.sheetTop))).toBeGreaterThanOrEqual(-0.5);
  }
}

test("the default sheet: type and date, then More filters as the last row before the buttons; the rest out of the tab order and the accessibility tree", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await expect(page.getByTestId("tx-filter-type")).toBeVisible();
  await expect(page.getByTestId("tx-filter-date")).toBeVisible();
  await expect(more(page)).toHaveText("More filters");
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
  await expect(groups(page)).toBeHidden();
  await expect(page.getByTestId("tx-filter-tax-income")).toBeHidden();
  await expect(page.getByTestId("tx-filter-min")).toBeHidden();
  const tree = await sheet(page).ariaSnapshot();
  expect(tree).not.toContain("Tax category");
  expect(tree).not.toContain("Minimum amount");
  const place = await page.evaluate(() => {
    const row = document.querySelector<HTMLElement>('[data-testid="tx-filter-more"]')!;
    const list = row.closest(".filter-sheet")!;
    const body = row.closest(".sheet-body")!;
    const r = row.getBoundingClientRect();
    const style = getComputedStyle(body);
    const inner = body.getBoundingClientRect().width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
    return { last: list.lastElementChild === row, next: list.nextElementSibling?.classList.contains("filter-sheet-actions"), height: r.height, width: r.width, inner };
  });
  expect(place.last).toBe(true);
  expect(place.next).toBe(true);
  expect(place.height).toBeGreaterThanOrEqual(44);
  expect(Math.abs(place.width - place.inner)).toBeLessThanOrEqual(1);
});

// At 360 × 640 the sheet reaches its tallest and its body scrolls; at 390 × 844 the sheet grows.
for (const [name, size, extra, tallest] of [
  ["360 × 640", { width: 360, height: 640 }, "", true],
  ["360 × 640, text ×1.3", { width: 360, height: 640 }, "&textScale=1.3", true],
  ["390 × 844", { width: 390, height: 844 }, "", false],
] as const)
  for (const theme of ["light", "dark"] as const)
    test(`${name}, ${theme}: More filters opens and closes above the row; the row and the buttons hold still every frame`, async ({ page }) => {
      await page.setViewportSize(size);
      await openPhone(page, "funded", theme, extra);
      await openActivity(page);
      await openSheet(page);
      await startFrames(page);
      await more(page).tap();
      const opening = await stopFrames(page);
      await expect(more(page)).toHaveAttribute("aria-expanded", "true");
      await expect(page.getByTestId("tx-filter-tax-income")).toBeVisible();
      holdsStill(opening, "up");
      const scrolled = Math.max(...opening.map((f) => f.scroll));
      if (tallest) expect(scrolled).toBeGreaterThan(0);
      else expect(scrolled).toBe(0);
      await settled(page);
      await startFrames(page);
      await more(page).tap();
      const closing = await stopFrames(page);
      await expect(more(page)).toHaveAttribute("aria-expanded", "false");
      await expect(groups(page)).toBeHidden();
      holdsStill(closing, "down");
    });

const count = (page: Page) => page.getByTestId("tx-filter-more-count");

/** The label's first line box and the row's height, to hold still as the count comes and goes. */
const labelBox = (page: Page) =>
  more(page).evaluate((row) => {
    const range = document.createRange();
    range.selectNodeContents(row.querySelector("span")!);
    const r = range.getClientRects()[0];
    return { left: r.left, top: r.top, height: row.getBoundingClientRect().height };
  });

function sameBox(a: { left: number; top: number; height: number }, b: typeof a) {
  for (const k of ["left", "top", "height"] as const) expect(Math.abs(a[k] - b[k]), `${k} ${JSON.stringify([a, b])}`).toBeLessThanOrEqual(0.5);
}

test("closed over a set tax category or minimum, the row counts them and says so; open or cleared, no count", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await expect(count(page)).toHaveCount(0);
  const bare = await labelBox(page);
  await more(page).tap();
  await page.getByTestId("tx-filter-tax-income").check();
  await expect(count(page)).toHaveCount(0);
  await more(page).tap();
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
  await expect(count(page)).toHaveText("· 1");
  await expect(more(page)).toHaveAccessibleName("More filters, 1 on");
  await settled(page);
  sameBox(await labelBox(page), bare);
  await more(page).tap();
  await expect(count(page)).toHaveCount(0);
  await expect(more(page)).toHaveAccessibleName("More filters");
  await page.getByTestId("tx-filter-min").fill("1");
  await more(page).tap();
  await expect(count(page)).toHaveText("· 2");
  await expect(more(page)).toHaveAccessibleName("More filters, 2 on");
  await settled(page);
  sameBox(await labelBox(page), bare);
  await page.getByTestId("tx-filter-reset").tap();
  await expect(count(page)).toHaveCount(0);
  await expect(more(page)).toHaveAccessibleName("More filters");
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
});

test("a set tax category or minimum opens the sheet with More filters open; Clear all leaves it open", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await more(page).tap();
  await page.getByTestId("tx-filter-tax-income").check();
  await more(page).tap();
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
  await closeSheet(page);
  await openSheet(page);
  await expect(more(page)).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByTestId("tx-filter-tax-income")).toBeChecked();
  await page.getByTestId("tx-filter-reset").tap();
  await expect(page.getByTestId("tx-filter-tax-all")).toBeChecked();
  await expect(more(page)).toHaveAttribute("aria-expanded", "true");
  await expect(groups(page)).toBeVisible();
});

test("the minimum alone opens the sheet with More filters open; with both set, removing the tax chip leaves it open, removing both closes it", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await more(page).tap();
  await page.getByTestId("tx-filter-min").fill("1");
  await closeSheet(page);
  await expect(page.getByTestId("tx-active-min")).toBeVisible();
  await openSheet(page);
  await expect(more(page)).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByTestId("tx-filter-min")).toHaveValue("1");
  await page.getByTestId("tx-filter-tax-income").check();
  await closeSheet(page);
  await openSheet(page);
  await expect(more(page)).toHaveAttribute("aria-expanded", "true");
  await closeSheet(page);
  await page.getByTestId("tx-active-tax").tap();
  await expect(page.getByTestId("tx-active-tax")).toHaveCount(0);
  await openSheet(page);
  await expect(more(page)).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByTestId("tx-filter-tax-all")).toBeChecked();
  await closeSheet(page);
  await page.getByTestId("tx-active-min").tap();
  await expect(page.getByTestId("tx-active-min")).toHaveCount(0);
  await openSheet(page);
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
  await expect(count(page)).toHaveCount(0);
});

for (const entry of ["0", "abc"])
  test(`a minimum of "${entry}" filters nothing: no chip, no count on Filters or on the closed row; the sheet still opens with it shown`, async ({ page }) => {
    await openPhone(page);
    await openActivity(page);
    await openSheet(page);
    await more(page).tap();
    await page.getByTestId("tx-filter-min").fill(entry);
    await more(page).tap();
    await settled(page);
    await page.waitForTimeout(600);
    await expect(count(page)).toHaveCount(0);
    await expect(more(page)).toHaveAccessibleName("More filters");
    await closeSheet(page);
    await expect(page.getByTestId("tx-active-min")).toHaveCount(0);
    await expect(page.getByTestId("tx-filter-open")).toHaveAccessibleName("Filters");
    await openSheet(page);
    await expect(more(page)).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByTestId("tx-filter-min")).toHaveValue(entry);
  });

test("a tax category set in the window's bar opens More filters when the window narrows to a phone", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-tax").click();
  await page.getByTestId("tx-tax-income").click();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.getByTestId("tx-filter-open").click();
  await sheet(page).waitFor();
  await expect(more(page)).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByTestId("tx-filter-tax-income")).toBeChecked();
});

for (const [what, testId] of [
  ["the minimum", "tx-filter-min"],
  ["a tax category", "tx-filter-tax-expense"],
] as const)
  test(`closing More filters while ${what} has focus moves focus to the row, not to the page`, async ({ page }) => {
    await openPhone(page);
    await openActivity(page);
    await openSheet(page);
    await more(page).tap();
    await settled(page);
    await page.getByTestId(testId).focus();
    await expect(page.getByTestId(testId)).toBeFocused();
    // A click that moves no focus itself (a tap focuses the button in Chromium).
    await more(page).dispatchEvent("click");
    await expect(groups(page)).toBeHidden();
    await expect(more(page)).toBeFocused();
  });

const checkedTaxRingless = (page: Page) =>
  page.evaluate(() => {
    const at = document.activeElement as HTMLElement | null;
    return { id: at?.dataset.testid ?? at?.tagName, ring: at?.matches(":focus-visible") ?? null };
  });

test("opening More filters moves focus to the tax category's choice: by touch with no ring, by keyboard, and by an assistive click", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await more(page).tap();
  await expect(page.getByTestId("tx-filter-tax-all")).toBeFocused();
  expect(await checkedTaxRingless(page)).toEqual({ id: "tx-filter-tax-all", ring: false });
  await settled(page);
  await more(page).tap();
  await settled(page);
  await expect(more(page)).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("tx-filter-tax-all")).toBeFocused();
  await settled(page);
  await page.getByTestId("tx-filter-tax-income").check();
  await more(page).dispatchEvent("click");
  await settled(page);
  await more(page).dispatchEvent("click");
  await expect(page.getByTestId("tx-filter-tax-income")).toBeFocused();
});

for (const how of ["a script's click", "an assistive click"] as const)
  test(`opened by ${how}, the groups open from their top in every frame drawn`, async ({ page }) => {
    await openPhone(page);
    await openActivity(page);
    await openSheet(page);
    // Read as each frame is about to be drawn: a size observer runs after layout, before paint. Every
    // frame moves the opening on by 20 ms, however long it took: a busy machine draws the same steps.
    const drawn = await page.evaluate(async (how) => {
      const g = document.querySelector<HTMLElement>('[data-testid="tx-filter-more-groups"]')!;
      const row = document.querySelector<HTMLButtonElement>('[data-testid="tx-filter-more"]')!;
      const seen: { height: number; top: number }[] = [];
      const sizes = new ResizeObserver(() => seen.push({ height: g.clientHeight, top: g.scrollTop }));
      sizes.observe(g);
      const request = window.requestAnimationFrame;
      let now = performance.now();
      let frame = 0;
      await new Promise((opened) => {
        window.requestAnimationFrame = (step) =>
          request.call(window, (at) => {
            if (at !== frame) now += 20;
            frame = at;
            step(now);
            // At its full height, once this frame is drawn too.
            if (!g.hidden && g.style.height === "") setTimeout(opened, 0);
          });
        if (how === "a script's click") row.click();
        else row.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 0 }));
      });
      window.requestAnimationFrame = request;
      sizes.disconnect();
      return seen;
    }, how);
    const say = JSON.stringify(drawn);
    const whole = drawn[drawn.length - 1].height;
    expect(drawn.filter((f) => f.height > 0 && f.height < whole).length, say).toBeGreaterThanOrEqual(3);
    for (const f of drawn) expect(f.top, say).toBe(0);
    await expect(page.getByTestId("tx-filter-tax-all")).toBeFocused();
  });

test("two presses in one task open and close More filters", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await more(page).evaluate((row: HTMLButtonElement) => {
    row.click();
    row.click();
  });
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
  await settled(page);
  await expect(groups(page)).toBeHidden();
});

/** Per painted frame, from now until `stopGroups`: the groups' height (0 while hidden), the row's top
 * and the buttons' bottom; and whether the groups were ever drawn taking no presses. `pressMidway`
 * presses the row again as the first step of the opening is written, part way open. */
async function startGroups(page: Page, pressMidway = false) {
  await page.evaluate((pressMidway) => {
    type W = { __g: { t: number; h: number; row: number; actions: number }[]; __on: boolean; __inertShown: boolean; __pressedAt: number | null; __whole: number; __watch: MutationObserver };
    const w = window as unknown as W;
    const g = document.querySelector<HTMLElement>('[data-testid="tx-filter-more-groups"]')!;
    const row = document.querySelector<HTMLButtonElement>('[data-testid="tx-filter-more"]')!;
    const actions = document.querySelector<HTMLElement>(".filter-sheet-actions")!;
    w.__g = [];
    w.__on = true;
    w.__inertShown = false;
    w.__pressedAt = null;
    let pressed = !pressMidway;
    w.__watch = new MutationObserver(() => {
      if (g.inert && !g.hidden) w.__inertShown = true;
      const h = parseFloat(g.style.height);
      if (!pressed && h > 0) {
        pressed = true;
        w.__pressedAt = h;
        w.__whole = g.scrollHeight;
        row.click();
      }
    });
    w.__watch.observe(g, { attributes: true });
    const read = () => w.__g.push({ t: performance.now(), h: g.hidden ? 0 : g.getBoundingClientRect().height, row: row.getBoundingClientRect().top, actions: actions.getBoundingClientRect().bottom });
    const tick = () =>
      requestAnimationFrame(() =>
        setTimeout(() => {
          if (!w.__on) return;
          read();
          tick();
        }, 0),
      );
    read();
    tick();
  }, pressMidway);
}

async function stopGroups(page: Page) {
  await settled(page);
  return page.evaluate(() => {
    const w = window as unknown as { __g: { t: number; h: number; row: number; actions: number }[]; __on: boolean; __inertShown: boolean; __pressedAt: number | null; __whole: number; __watch: MutationObserver };
    w.__on = false;
    w.__watch.disconnect();
    return { frames: w.__g, inertShown: w.__inertShown, pressedAt: w.__pressedAt, whole: w.__whole };
  });
}

test("pressed again mid-way, More filters turns back from where it is, the row and the buttons still", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  const openAndPress = async () => {
    await startGroups(page, true);
    await more(page).tap();
    return stopGroups(page);
  };
  let run = await openAndPress();
  // A page that stalled drew no frame part way open to press in: closed, and opened again.
  for (let again = 0; run.pressedAt === null && again < 4; again++) {
    await more(page).tap();
    await expect(groups(page)).toBeHidden();
    run = await openAndPress();
  }
  const { frames, pressedAt, whole } = run;
  await expect(more(page)).toHaveAttribute("aria-expanded", "false");
  await expect(groups(page)).toBeHidden();
  const say = JSON.stringify({ pressedAt, whole, frames: frames.map((f) => [Math.round(f.t), Math.round(f.h)]) });
  expect(pressedAt, say).not.toBeNull();
  if (!starved(frames)) expect(pressedAt!, say).toBeLessThan(whole - 0.5);
  // From the press on, the groups never grow past where they were: they turned back from there, and
  // unless starved, came down through a frame in between.
  const heights = frames.map((f) => f.h);
  for (const h of heights) expect(h, say).toBeLessThanOrEqual(pressedAt! + 0.5);
  for (let i = heights.indexOf(Math.max(...heights)) + 1; i < heights.length; i++) expect(heights[i], say).toBeLessThanOrEqual(heights[i - 1] + 0.5);
  if (!starved(frames)) expect(heights.some((h) => h > 0.5), say).toBe(true);
  for (const f of frames) {
    expect(Math.abs(f.row - frames[0].row), say).toBeLessThanOrEqual(1);
    expect(Math.abs(f.actions - frames[0].actions), say).toBeLessThanOrEqual(1);
  }
});

test("as More filters closes, its groups take no press; with reduced motion it opens and closes at once", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await openSheet(page);
  await more(page).tap();
  await settled(page);
  await startGroups(page);
  await more(page).tap();
  const closing = await stopGroups(page);
  expect(closing.inertShown).toBe(true);
  const shut = closing.frames;
  if (!starved(shut)) expect(shut.some((f) => f.h > 0.5 && f.h < shut[0].h - 0.5), JSON.stringify(shut)).toBe(true);
  await expect(groups(page)).toBeHidden();
  await page.emulateMedia({ reducedMotion: "reduce" });
  for (const open of [true, false]) {
    await startGroups(page);
    await more(page).tap();
    const { frames } = await stopGroups(page);
    await expect(more(page)).toHaveAttribute("aria-expanded", String(open));
    const whole = Math.max(...frames.map((f) => f.h));
    expect(whole).toBeGreaterThan(0);
    // Every frame drawn shows the groups whole or not at all.
    for (const f of frames) expect([0, whole].some((h) => Math.abs(f.h - h) <= 0.5), JSON.stringify(frames)).toBe(true);
  }
});

for (const lang of ["en", "es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"])
  test(`${lang}: at 360 wide and text ×1.3 the row says More filters on one line, with its count too`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "funded", "light", `&textScale=1.3&lang=${lang}`);
    await openActivity(page);
    await openSheet(page);
    const fit = () =>
      more(page).evaluate((row) => {
        const range = document.createRange();
        range.selectNodeContents(row.querySelector("span")!);
        const r = row.getBoundingClientRect();
        const text = [...range.getClientRects()];
        return { lines: new Set(text.map((x) => Math.round(x.top))).size, inside: text.every((x) => x.left >= r.left - 0.5 && x.right <= r.right + 0.5) };
      });
    expect(await fit()).toEqual({ lines: 1, inside: true });
    await more(page).tap();
    await page.getByTestId("tx-filter-tax-income").check();
    await page.getByTestId("tx-filter-min").fill("1");
    await more(page).tap();
    await expect(count(page)).toHaveText("· 2");
    expect(await fit()).toEqual({ lines: 1, inside: true });
  });
