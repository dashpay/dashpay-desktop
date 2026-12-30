import { expect, test, type Page } from "./base";
import { LANGS } from "../languageFit";
import { enableCoinJoin, openPhone, settle } from "./phone";
import { expectSameParts, partBoxes, type Box } from "./moneyGeometry";

// The owner, on Transfer: "This ui needs improvements. Namely the uncentered 'to'" and "Avoid layout
// shifts between these two states" (empty, and after Max). The acceptance tests: From and To are rows of
// one height with their words centred and the swap on the line between them; and the sheet's parts keep
// their boxes (±0.5 px) from empty through a digit, Max, eight decimals, an amount over the balance, and
// a swapped route. Both phones and an SE, text size 1, 1.3 and 1.6, right to left, dark.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

// A ResizeObserver loop (a fit that resizes what it watches, against the sheet's own holds) fails the test it shows in:
// as the console reports it, as an uncaught error, or as the window's error event.
const loops = new WeakMap<Page, string[]>();
test.beforeEach(async ({ page }) => {
  const seen: string[] = [];
  loops.set(page, seen);
  const note = (text: string) => /ResizeObserver loop/i.test(text) && seen.push(text);
  page.on("console", (m) => m.type() === "error" && note(m.text()));
  page.on("pageerror", (e) => note(e.message));
  await page.exposeFunction("__dwResizeLoop", (text: string) => note(text));
  await page.addInitScript(() => window.addEventListener("error", (e) => (window as unknown as { __dwResizeLoop: (t: string) => void }).__dwResizeLoop(String(e.message))));
});
test.afterEach(async ({ page }) => {
  expect(loops.get(page) ?? [], "no ResizeObserver loop").toEqual([]);
});

const PARTS = {
  sheet: '[data-testid="transfer-sheet"]',
  ends: ".transfer-ends",
  from: '[data-testid="transfer-from"]',
  to: '[data-testid="transfer-to"]',
  swap: ".transfer-swap",
  amount: ".ph-amount-row",
  fee: '[data-testid="transfer-fee"]',
  go: '[data-testid="transfer-continue"]',
};

/** The safe areas the re-audit measured with (an iPhone's notch and home indicator, Android's status and gesture
 * bars), unless a test gives its own (an SE: 20 and 0). */
const insets = (extra: string) => (/safeTop=/.test(extra) ? extra : `${extra}${os(test.info().project.name) === "ios" ? "&safeTop=47&safeBottom=34" : "&safeTop=24&safeBottom=16"}`);

const PHONES = [
  [375, 667, "SE", "ios", "&safeTop=20&safeBottom=0"],
  [390, 844, "390×844", "ios", "&safeTop=47&safeBottom=34"],
  [360, 740, "360×740", "android", "&safeTop=24&safeBottom=16"],
  [360, 640, "360×640", "android", "&safeTop=24&safeBottom=16"],
] as const;
const mayStopOnARow = (device: string, scale: string) => device === "360×640" || (scale === "1.3" && device === "SE");

async function open(page: Page, extra = "", theme: "light" | "dark" = "light", mixing = false) {
  await openPhone(page, "funded", theme, `${insets(extra)}${mixing ? "&coinjoin=on" : ""}`, os(test.info().project.name));
  if (mixing) await enableCoinJoin(page);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  if (mixing) {
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId });
    });
    await settle(page);
  }
}

async function key(page: Page, text: string) {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await settle(page);
}

async function clear(page: Page) {
  await page.getByTestId("transfer-amount").fill("");
  await settle(page);
}

const parts = (page: Page) => partBoxes(page.locator("body"), PARTS);
const mid = (b: Box) => b.y + b.height / 2;

/** "the uncentered 'to'": each end's label and its words share the row's centre; the rows are one
 * height; the swap's centre is on the line between them. */
async function expectEndsCentred(page: Page) {
  const m = await page.evaluate(() => {
    const box = (e: Element | null) => (e ? e.getBoundingClientRect() : null);
    const end = (id: string) => {
      const row = document.querySelector(`[data-testid="transfer-${id}"]`)!;
      const label = row.querySelector(".transfer-end-label");
      const words = [...row.querySelectorAll(":scope > .transfer-end-pool, :scope > .transfer-end-balance, :scope > .transfer-from-gap:not(.is-empty)")].map(box).filter((r) => r && r.height > 0) as DOMRect[];
      const r = box(row)!;
      return { row: { top: r.top, bottom: r.bottom }, label: box(label)!, top: Math.min(...words.map((w) => w.top)), bottom: Math.max(...words.map((w) => w.bottom)) };
    };
    const swap = box(document.querySelector(".transfer-swap"))!;
    const caption = box(document.querySelector('[data-testid="transfer-from-gap"]:not(.is-empty)'));
    // How far From's caption keeps from the swap across the row (negative: under it); null when they share no line.
    const clear = caption && caption.height > 0 && caption.bottom > swap.top && caption.top < swap.bottom ? Math.max(caption.left - swap.right, swap.left - caption.right) : null;
    return { from: end("from"), to: end("to"), swap: { top: swap.top, bottom: swap.bottom }, clear };
  });
  for (const id of ["from", "to"] as const) {
    const e = m[id];
    const rowMid = (e.row.top + e.row.bottom) / 2;
    expect(Math.abs((e.label.top + e.label.bottom) / 2 - rowMid), `${id}: label on the row's centre`).toBeLessThanOrEqual(1);
    expect(Math.abs((e.top + e.bottom) / 2 - rowMid), `${id}: words on the row's centre`).toBeLessThanOrEqual(1);
  }
  const [fromHeight, toHeight] = [m.from.row.bottom - m.from.row.top, m.to.row.bottom - m.to.row.top];
  // One height while everything fits; a sheet laid out tighter (`data-tight`) gives To its own two lines' height, never
  // more than From's.
  if ((await page.getByTestId("transfer-sheet").getAttribute("data-tight")) === null) expect(Math.abs(fromHeight - toHeight), "From and To one height").toBeLessThanOrEqual(0.5);
  else expect(toHeight, "To no taller than From").toBeLessThanOrEqual(fromHeight + 0.5);
  expect(Math.abs((m.swap.top + m.swap.bottom) / 2 - m.from.row.bottom), "the swap on the line between them").toBeLessThanOrEqual(0.5);
  if (m.clear !== null) expect(m.clear, "From's caption clear of the swap").toBeGreaterThanOrEqual(3.5);
}

async function walk(page: Page) {
  await expectEndsCentred(page);
  const empty = await parts(page);
  for (const step of [
    async () => key(page, "1"),
    async () => (await clear(page), await page.getByTestId("transfer-max").tap(), await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true"), await settle(page)),
    async () => (await clear(page), await key(page, "0.12345678")),
    async () => (await clear(page), await key(page, "99")),
  ]) {
    await step();
    // Measured with the fee (or why it cannot go) in its slot, not before its quote arrives.
    await expect(page.getByTestId("transfer-fee")).toHaveText(/\S/);
    await settle(page);
    expectSameParts(empty, await parts(page));
    await expectEndsCentred(page);
  }
  // A swapped route (From Shielded, no caption): the same boxes. On a short phone the swap is under the header with
  // From: scrolled back into view first, as a finger does.
  await clear(page);
  await page.locator('[data-testid="transfer-sheet"] .sheet-body').evaluate((b) => b.scrollTo({ top: 0 }));
  await page.locator(".transfer-swap").tap();
  await settle(page);
  expectSameParts(empty, await parts(page));
  await expectEndsCentred(page);
}

for (const scale of ["1", "1.3", "1.6"])
  test(`From and To centred, nothing moves from empty to Max and on (text size ${scale})`, async ({ page }) => {
    await open(page, `&textScale=${scale}`);
    await walk(page);
  });

/** Each end's label and the lines of words it is drawn beside: only lines that show text, so a held empty line
 * counts for nothing (it once pushed To's "Shielded" 9 px above its label). And every part of the two rows:
 * its top, its bottom and its end edge (the words are end-aligned; a figure's width changes as it is typed). */
async function endLines(page: Page) {
  return page.evaluate(() => {
    const end = (id: string) => {
      const row = document.querySelector(`[data-testid="transfer-${id}"]`)!;
      const label = row.querySelector(".transfer-end-label")!.getBoundingClientRect();
      const lines = [...row.querySelectorAll(":scope > :is(.transfer-end-pool, .transfer-end-balance, .field-hint)")]
        .filter((e) => (e.textContent ?? "").trim() !== "" && e.getBoundingClientRect().height > 0)
        .map((e) => e.getBoundingClientRect());
      return {
        label: (label.top + label.bottom) / 2,
        stack: (Math.min(...lines.map((r) => r.top)) + Math.max(...lines.map((r) => r.bottom))) / 2,
        lines: lines.length,
      };
    };
    const rtl = getComputedStyle(document.querySelector(".transfer-ends")!).direction === "rtl";
    const parts = Object.fromEntries(
      [...document.querySelectorAll(".transfer-ends *")]
        .filter((e) => e.getBoundingClientRect().height > 0 && !e.closest(".dropdown-menu"))
        .map((e, i) => {
          const r = e.getBoundingClientRect();
          return [`${i} ${e.tagName.toLowerCase()}.${[...e.classList].join(".")}`, { top: r.top, bottom: r.bottom, end: rtl ? r.left : r.right }];
        }),
    );
    return { from: end("from"), to: end("to"), parts };
  });
}

function expectLabelsOnTheirLines(m: Awaited<ReturnType<typeof endLines>>, state: string) {
  for (const id of ["from", "to"] as const) expect(Math.abs(m[id].label - m[id].stack), `${state}: ${id}'s label on its lines' centre`).toBeLessThanOrEqual(1);
  expect(m.to.lines, `${state}: To has two lines`).toBe(2);
}

for (const scale of ["1", "1.3"])
  test(`To has two lines at rest and typed, its label on their centre, and nothing in From or To moves (text size ${scale})`, async ({ page }) => {
    await open(page, `&textScale=${scale}`);
    const to = page.getByTestId("transfer-to").locator(".transfer-end-balance");
    // At rest: Shielded's own balance, as From shows its own.
    await expect(to).toHaveText("1.25 tDASH");
    const rest = await endLines(page);
    expectLabelsOnTheirLines(rest, "at rest");
    await key(page, "0.5");
    await expect(to).toHaveText(/^\+0\.4\d* tDASH$/);
    await settle(page);
    const typed = await endLines(page);
    expectLabelsOnTheirLines(typed, "typed");
    expect(Object.keys(typed.parts), "the same parts").toEqual(Object.keys(rest.parts));
    // Not a pixel: the bottom-anchored sheet's layout rounds to 1/64 px at some text sizes.
    for (const [k, b] of Object.entries(rest.parts))
      for (const edge of ["top", "bottom", "end"] as const) expect(Math.abs(typed.parts[k][edge] - b[edge]), `${k}: ${edge} does not move`).toBeLessThanOrEqual(0.05);
  });

/** Picks a pool for one end from its menu, as a finger does. */
async function pick(page: Page, end: "from" | "to", pool: string) {
  if ((await page.getByTestId(`transfer-${end}`).getAttribute("data-pool")) === pool) return;
  // A phone offers Mixing after the wallet asked for CoinJoin and its setting is enabled.
  await page.getByTestId(`transfer-${end}`).tap();
  await page.getByTestId(`transfer-picker-${pool}`).tap();
  await expect(page.getByTestId(`transfer-${end}`)).toHaveAttribute("data-pool", pool);
  await settle(page);
}

// Every route that takes an amount: Shield, Top Up (to Platform), Unshield, Shielded to Platform, Platform to
// Shielded. Picking one under the finger moves nothing: the limit's line is held on every route (B2-13).
const AMOUNT_ROUTES = [["core", "shielded"], ["core", "platform"], ["shielded", "core"], ["shielded", "platform"], ["platform", "shielded"]] as const;

for (const scale of ["1", "1.3"])
  test(`every amount route keeps the sheet and its parts where they are (text size ${scale})`, async ({ page }) => {
    await open(page, `&textScale=${scale}`);
    const first = await parts(page);
    for (const [from, to] of AMOUNT_ROUTES) {
      await pick(page, "from", from);
      await pick(page, "to", to);
      await expect(page.getByTestId("transfer-limit")).toBeAttached();
      await settle(page);
      expectSameParts(first, await parts(page));
    }
  });

// Move money's Transfer opens as Home's shortcut does: the keypad comes up with the sheet, without a tap on the
// field, from Home or from another tab, so the first key moves nothing (B2-06: it opened without the keypad and
// leapt 258 px on the first tap). Frame by frame from the tap, the sheet's height (its slide is a transform) and
// whether the keypad is up are the shortcut's: the keypad waits for the slide to end on both, and where the sheet
// cannot hold everything over it (a 360×740 with its system bars) the sheet takes its height then, as the shortcut's.
async function openFrames(page: Page, tap: () => Promise<void>) {
  await page.evaluate(() => {
    const w = window as unknown as { frames_: string[] };
    w.frames_ = [];
    // From the tap until 30 frames after the keypad came up (a busy machine slides slowly).
    let after = 0;
    const until = performance.now() + 8000;
    const sample = () => {
      const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]');
      const keypad = document.querySelector('[data-testid="amount-keypad"]') !== null;
      if (sheet) w.frames_.push(`${sheet.offsetHeight}${keypad ? " keypad" : ""}`);
      if (keypad) after++;
      if (after < 30 && performance.now() < until) requestAnimationFrame(sample);
      else w.frames_.push("done");
    };
    requestAnimationFrame(sample);
  });
  await tap();
  await page.waitForFunction(() => (window as unknown as { frames_: string[] }).frames_.at(-1) === "done", undefined, { timeout: 10_000 });
  await settle(page);
  // Each state once, in order: how many frames a slide takes is the machine's.
  return (await page.evaluate(() => (window as unknown as { frames_: string[] }).frames_)).filter((f, i, all) => f !== all[i - 1] && f !== "done");
}

for (const tab of ["home", "activity"])
  test(`Move money's Transfer from ${tab}: the keypad up as from Home's shortcut, frame by frame, the first key moves nothing`, async ({ page }) => {
    await openPhone(page, "funded", "light", insets(""), os(test.info().project.name));
    const byShortcut = await openFrames(page, () => page.getByTestId("shortcut-transfer").tap());
    const shortcut = await parts(page);
    await page.getByTestId("transfer-cancel").evaluate((b: HTMLElement) => b.click());
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    if (tab !== "home") {
      await page.getByTestId(`tab-${tab}`).tap();
      await settle(page);
    }
    await page.getByTestId("tab-money").tap();
    await settle(page);
    const byMoveMoney = await openFrames(page, () => page.getByTestId("money-transfer").tap());
    expect(byMoveMoney, "the sheet's height and the keypad, frame by frame, as from the shortcut").toEqual(byShortcut);
    expect(byMoveMoney.at(-1), "the keypad up at the end").toMatch(/ keypad$/);
    await expect(page.getByTestId("transfer-amount")).toBeFocused();
    const opened = await parts(page);
    expectSameParts(shortcut, opened);
    await key(page, "1");
    expectSameParts(opened, await parts(page));
  });

// More than From holds, where From's figure bounds the move (the Dash wallet, Shielded once settled): the fee line says
// so with that figure, To keeps its balance (it never promises a refused amount), and the figure typed back is no
// refusal: the short figure is cut down. From Platform only the quote can say (its figure is a withdrawal's): the
// engine's refusal, and To still promises nothing.
for (const [from, to] of [["core", "shielded"], ["shielded", "core"], ["platform", "shielded"]] as const)
  test(`more than the ${from} balance: refused, To promises nothing${from === "platform" ? " (the quote's words)" : ", and From's figure itself passes"}`, async ({ page }) => {
    await open(page);
    await pick(page, "from", from);
    await pick(page, "to", to);
    const own = await page.getByTestId("transfer-from").locator(".transfer-end-balance").innerText();
    const toLine = page.getByTestId("transfer-to").locator(".transfer-end-balance");
    const toBalance = await toLine.innerText();
    const fee = page.getByTestId("transfer-fee");
    await key(page, "9000");
    const name = { core: "Dash", shielded: "Shielded", platform: "Platform" }[from];
    if (from === "platform") await expect(fee).toHaveText(/^Not enough on Platform: /);
    else await expect(fee).toHaveText(`More than your ${name} balance (${own})`);
    await expect(fee).toHaveClass(/form-problem/);
    await expect(toLine).toHaveText(toBalance);
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    if (from === "platform") return;
    await clear(page);
    await key(page, own.split(" ")[0]);
    await expect(fee).toHaveText(/\S/);
    await expect(fee).not.toHaveText(/More than your/);
  });

// From Platform, From's figure is what a withdrawal can take; a Shield keeps back less, so its Max can come to more.
// Max is never refused as "more than your balance": it reaches the review (the funds review's M1).
test("Platform to Shielded: Max above Platform's figure is no refusal; To says it, Continue reaches the review", async ({ page }) => {
  await openPhone(page, "platform-withdrawal-keeps-more", "light", insets(""), os(test.info().project.name));
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  await pick(page, "from", "platform");
  await pick(page, "to", "shielded");
  const shown = Number((await page.getByTestId("transfer-from").locator(".transfer-end-balance").innerText()).split(" ")[0]);
  await page.getByTestId("transfer-max").tap();
  await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true");
  const filled = Number(await page.getByTestId("transfer-amount").inputValue());
  expect(filled, "Max above the figure From shows").toBeGreaterThan(shown);
  await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee /);
  await expect(page.getByTestId("transfer-to").locator(".transfer-end-balance")).toHaveText(/^\+/);
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await page.getByTestId("transfer-continue").tap();
  await expect(page.locator(".review-summary")).toBeVisible();
});

// Platform to the Dash wallet moves the whole balance: as on the amount routes, the fee line says the fee alone (in money
// as a phone says it) and To says what arrives, once.
test("Platform to the Dash wallet: the fee line says the fee alone, To what arrives", async ({ page }) => {
  await open(page);
  await pick(page, "from", "platform");
  await pick(page, "to", "core");
  const fee = page.getByTestId("transfer-fee");
  await expect(fee).toHaveText(/^Fee /);
  const to = page.getByTestId("transfer-to").locator(".transfer-end-balance");
  await expect(to).toHaveText(/^\+\d/);
  const arrives = (await to.innerText()).slice(1).split(" ")[0];
  expect(await fee.innerText(), "the fee line without what arrives").not.toContain(arrives);
});

// To = Mixing says what arrives only for an amount the Mix form takes; an amount it refuses leaves To on its balance.
test("Mixing: To says +amount only for an amount the form takes", async ({ page }) => {
  await open(page, "", "light", true);
  await pick(page, "to", "mixing");
  const toLine = page.getByTestId("transfer-to").locator(".transfer-end-balance");
  const balance = await toLine.innerText();
  expect(balance).toMatch(/^\d/);
  await page.getByTestId("mix-amount-amount").fill("9000");
  await expect(page.getByTestId("mix-amount-line")).toHaveText(/\S/);
  await expect(page.getByTestId("mix-amount-start")).toBeDisabled();
  await expect(toLine).toHaveText(balance);
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("mix-amount-start")).toBeEnabled();
  await expect(toLine).toHaveText(/^\+3(\.0+)? tDASH$/);
});

// To = Mixing: the first digit leaves the action row one height: Start's "enter an amount" is not drawn, as under
// Continue. (The Mix form's own line, under the amount, is the CoinJoin form's to hold; with it held, nothing on this
// step moves on the first key.)
for (const scale of ["1", "1.3"])
  test(`Mixing: the first key leaves the action row one height (text size ${scale})`, async ({ page }) => {
    await open(page, `&textScale=${scale}`, "light", true);
    await pick(page, "to", "mixing");
    await page.getByTestId("mix-amount-amount").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    const actions = page.getByTestId("transfer-body").locator(".topup-form > .sheet-actions");
    const height = () => actions.evaluate((el) => el.getBoundingClientRect().height);
    const before = await height();
    await key(page, "3");
    await expect(page.getByTestId("mix-amount-start")).toBeEnabled();
    await settle(page);
    expect(Math.abs((await height()) - before), "the action row's height").toBeLessThanOrEqual(0.5);
  });

// The Mixing step has no Cancel of its own on a phone: the sheet's × and Escape close it, as Cancel did.
for (const how of ["×", "Escape"] as const)
  test(`Mixing: no Cancel on the step; ${how} closes it`, async ({ page }) => {
    await open(page, "", "light", true);
    await pick(page, "to", "mixing");
    await expect(page.getByTestId("mix-amount-start")).toBeVisible();
    await expect(page.getByTestId("mix-amount-cancel")).toBeHidden();
    if (how === "×") await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).tap();
    else await page.keyboard.press("Escape");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  });

// Picking Mixing for To leaves the sheet where it stood on the amount route: its step keeps that route's height (the
// room over Start, which its line takes as it grows), so the sheet's top does not move, with the keypad up as the
// field is tapped too.
for (const [width, height, device, system, extra] of PHONES)
  for (const scale of ["1", "1.3"])
    test(`Mixing, ${device} at text size ${scale}: picked, the sheet stays where the amount route had it`, async ({ page }) => {
      test.skip(os(test.info().project.name) !== system);
      await page.setViewportSize({ width, height });
      await open(page, `&textScale=${scale}${extra}`, "light", true);
      const top = () => page.getByTestId("transfer-sheet").evaluate((el) => el.getBoundingClientRect().top);
      const before = await top();
      await pick(page, "to", "mixing");
      expect(Math.abs((await top()) - before), "the sheet's top, Mixing picked").toBeLessThanOrEqual(0.5);
      await page.getByTestId("mix-amount-amount").tap();
      await settle(page);
      expect(Math.abs((await top()) - before), "the sheet's top, the field tapped").toBeLessThanOrEqual(0.5);
    });

// Picked with the keypad down (the sheet taller), then the keypad up: the step holds no more than the body has room for,
// and settles: frame after frame, nothing it sets changes.
test("Mixing picked with the keypad down, then the keypad up: the held room settles", async ({ page }) => {
  test.skip(os(test.info().project.name) !== "android");
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, "&safeTop=24&safeBottom=16", "light", true);
  await page.locator("#transfer-sheet-title").tap();
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await settle(page);
  await pick(page, "to", "mixing");
  await page.getByTestId("mix-amount-amount").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  const frames = await page.evaluate(
    () =>
      new Promise<string[]>((done) => {
        const seen: string[] = [];
        const step = document.querySelector<HTMLElement>(".transfer-mixing-step")!;
        const body = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"] .sheet-body')!;
        const sample = () => {
          seen.push(`${step.style.cssText} ${body.scrollTop}`);
          if (seen.length < 30) requestAnimationFrame(sample);
          else done(seen);
        };
        requestAnimationFrame(sample);
      }),
  );
  expect(new Set(frames).size, `one state in 30 frames: ${[...new Set(frames)].join(" / ")}`).toBe(1);
  const start = await page.getByTestId("mix-amount-start").boundingBox();
  const pad = await page.getByTestId("amount-keypad").boundingBox();
  expect(start!.y + start!.height).toBeLessThanOrEqual(pad!.y + 0.5);
});

// The Mixing step with the keypad up, with the re-audit's safe areas, whatever height the Mix form holds for its line
// under the amount (as it is, and held at one, two and three lines; the CoinJoin form holds it). In this order, what
// must be in view: Start, pinned over the keypad as Continue is; the line under the amount, whole over Start (what the
// mix may take, or why it cannot); the amount; To; From. Where all of them cannot be (text size 1.3 on an SE or a
// 360×740, a 360×640), the header lies on a row's edge, From out first, never through a row. At rest, after the first
// key and for a refusal; the first key moves nothing while the line's text fits the height held for it.
for (const [width, height, device, system, extra] of PHONES)
  for (const scale of ["1", "1.3"])
    for (const lines of [0, 1, 2, 3])
      test(`Mixing, ${device} at text size ${scale}, ${lines ? `the line held at ${lines}` : "the line as it is"}: Start, the line, the amount, To and From in that order`, async ({ page }) => {
        test.skip(os(test.info().project.name) !== system);
        await page.setViewportSize({ width, height });
        await open(page, `&textScale=${scale}${extra}`, "light", true);
        if (lines) await page.addStyleTag({ content: `[data-testid="mix-amount-line"] { min-height: calc(${lines} * var(--dw-type-footnote-line)); }` });
        await pick(page, "to", "mixing");
        await page.getByTestId("mix-amount-amount").tap();
        await page.getByTestId("amount-keypad").waitFor();
        await settle(page);
        // Read after two frames: the step brings the line up as its size changes, in the frame it changes, before paint.
        const measure = () =>
          page.evaluate(async () => {
            await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
            const r = (sel: string) => {
              const b = document.querySelector(sel)!.getBoundingClientRect();
              return { top: b.top, bottom: b.bottom };
            };
            const line = document.querySelector('[data-testid="mix-amount-line"]')!;
            const ends = r(".transfer-ends");
            return {
              header: r('[data-testid="transfer-sheet-header"]').bottom,
              ends,
              from: r('[data-testid="transfer-from"]'),
              to: r('[data-testid="transfer-to"]'),
              amount: r('[data-testid="mix-amount-amount"]'),
              start: r('[data-testid="mix-amount-start"]'),
              line: r('[data-testid="mix-amount-line"]'),
              pad: r('[data-testid="amount-keypad"]').top,
              // Whether the line's text fits the height held for it (a stub shorter than the plan sentence grows).
              held: line.scrollHeight <= parseFloat(getComputedStyle(line).minHeight) + 0.5,
            };
          });
        const inOrder = (m: Awaited<ReturnType<typeof measure>>, when: string) => {
          const at = `header ${m.header} from ${m.from.top}..${m.from.bottom} to ${m.to.top}..${m.to.bottom} amount ${m.amount.top}..${m.amount.bottom} line ${m.line.top}..${m.line.bottom} start ${m.start.top}`;
          const shows = (b: { top: number; bottom: number }) => b.top >= m.header - 0.5 && b.bottom <= m.start.top + 0.5;
          expect(m.start.bottom, `${when}: Start over the keypad`).toBeLessThanOrEqual(m.pad + 0.5);
          expect(shows(m.line), `${when}: the line whole between the header and Start (${at})`).toBe(true);
          expect(shows(m.amount), `${when}: the amount in view`).toBe(true);
          if (mayStopOnARow(device, scale) && !shows(m.from)) {
            // From out first, To next: the header on the line between them or on the card's foot, never through a row.
            const edge = Math.min(Math.abs(m.from.bottom - m.header), Math.abs(m.ends.bottom - m.header), Math.abs(m.ends.top - m.header));
            expect(edge, `${when}: the header's edge on a row's edge (${at})`).toBeLessThanOrEqual(1);
            if (Math.abs(m.from.bottom - m.header) <= 1) expect(shows(m.to), `${when}: To in view`).toBe(true);
          } else {
            expect(shows(m.to), `${when}: To in view`).toBe(true);
            expect(shows(m.from), `${when}: From in view`).toBe(true);
          }
        };
        const first = await measure();
        if (lines) inOrder(first, "at rest");
        else expect(first.start.bottom, "at rest: Start over the keypad").toBeLessThanOrEqual(first.pad + 0.5);
        await key(page, "3");
        await expect(page.getByTestId("mix-amount-start")).toBeEnabled();
        await expect(page.getByTestId("mix-amount-line")).toHaveText(/\S/);
        await settle(page);
        const keyed = await measure();
        inOrder(keyed, "the plan");
        // Start is pinned: it never moves. With the plan sentence inside the height held for it, nothing else does.
        for (const part of lines && keyed.held ? (["ends", "amount", "start"] as const) : (["start"] as const))
          for (const edge of ["top", "bottom"] as const) expect(Math.abs(keyed[part][edge] - first[part][edge]), `${part} ${edge} on the first key`).toBeLessThanOrEqual(0.5);
        await page.getByTestId("mix-amount-amount").fill("");
        await key(page, "9000");
        await expect(page.getByTestId("mix-amount-start")).toBeDisabled();
        await expect(page.getByTestId("mix-amount-line")).toHaveText(/\S/);
        await settle(page);
        inOrder(await measure(), "a refusal");
      });

// A phone with the keypad up (B2-06), with the safe areas the re-audit measured with: at text size 1 on every phone (an
// SE and up), and at 1.3 on a 390×844 iPhone, From and To are both whole between the header and the keypad at open.
// Where they cannot be (an SE and a 360×740 Android at 1.3, a 360×640 Android), the header's edge lies on a row's edge
// (the card's top, the line between From and To, or the card's bottom), never through a row, From out first, and the
// amount row stands centred between the card and the fee line. Either way the amount row, the limit's line, both fee
// lines and Continue are whole over the keypad, and the first key moves nothing.
for (const [width, height, device, system, extra] of PHONES)
  for (const scale of ["1", "1.3"])
    test(`${device}, text size ${scale}: ${mayStopOnARow(device, scale) ? "the header on a row's edge" : "From and To in view at open"}; the amount to Continue whole over the keypad`, async ({ page }) => {
      test.skip(os(test.info().project.name) !== system);
      await page.setViewportSize({ width, height });
      await open(page, `&textScale=${scale}${extra}`);
      const measure = () =>
        page.evaluate(() => {
          const r = (sel: string) => document.querySelector(sel)!.getBoundingClientRect();
          const header = r('[data-testid="transfer-sheet-header"]').bottom;
          const pad = r('[data-testid="amount-keypad"]').top;
          const ends = r(".transfer-ends");
          const from = r('[data-testid="transfer-from"]');
          const box = (sel: string) => {
            const b = r(sel);
            return { top: b.top, bottom: b.bottom, inView: b.top >= header - 0.5 && b.bottom <= pad + 0.5 };
          };
          return {
            header,
            fromTop: from.top,
            edges: [ends.top, from.bottom, ends.bottom],
            ends: box(".transfer-ends"),
            // The blank over the amount row (to the card) and under it (to the fee line, the limit's empty line counted),
            // and the room added under it.
            gaps: {
              above: r(".ph-amount-row").top - ends.bottom,
              below: r('[data-testid="transfer-fee"]').top - r(".ph-amount-row").bottom,
              added: parseFloat(getComputedStyle(document.querySelector(".ph-amount-row")!).marginBottom) || 0,
            },
            whole: {
              amount: box(".ph-amount-row"),
              limit: box('[data-testid="transfer-limit"]'),
              fee: box('[data-testid="transfer-fee"]'),
              continue: box('[data-testid="transfer-continue"]'),
            },
          };
        });
      const first = await measure();
      if (mayStopOnARow(device, scale)) {
        if (first.fromTop < first.header - 1) {
          expect(Math.min(...first.edges.map((e) => Math.abs(e - first.header))), "the header's edge on a row's edge").toBeLessThanOrEqual(1);
          // The room round the amount row centres it between the card and the fee line; room too small to centre it
          // goes over it, never leaving more blank over it than under it.
          const { above, below, added } = first.gaps;
          expect(Math.abs(above - below) <= 1 || (added < 0.5 && above <= below + 0.5), `the amount row centred between the card and the fee line (${above} over, ${below} under)`).toBe(true);
        }
      } else expect(first.ends.inView, "From and To whole between the header and the keypad").toBe(true);
      for (const [name, b] of Object.entries(first.whole)) expect(b.inView, `${name} whole between the header and the keypad`).toBe(true);
      await key(page, "1");
      const keyed = await measure();
      for (const name of Object.keys(first.whole) as (keyof typeof first.whole)[]) {
        expect(Math.abs(keyed.whole[name].top - first.whole[name].top), `${name} does not move on the first key`).toBeLessThanOrEqual(0.05);
        expect(Math.abs(keyed.whole[name].bottom - first.whole[name].bottom), `${name} does not move on the first key`).toBeLessThanOrEqual(0.05);
      }
      expect(Math.abs(keyed.fromTop - first.fromTop), "From does not move on the first key").toBeLessThanOrEqual(0.05);
    });

// Where the sheet fits over the keypad (every phone at text size 1 but a 360×640; at 1.3 a 390×844 and, at its tightest
// step, a 360×740), every amount route lays out alike: picking one moves nothing, and on each, From, To, the amount row,
// the limit's line, the fee line and Continue are whole at open with nothing scrolled. On one route, empty, typed,
// refused and Max keep one sheet top. The amount's value in money shows wherever the sheet is not at its two tightest
// steps; at them it is gone on every route, and at the last so is From's caption, and neither comes back as routes change
// or digits are typed.
const FITS = PHONES.flatMap(([width, height, device, system, extra]) => (["1", "1.3"] as const).filter((scale) => !mayStopOnARow(device, scale)).map((scale) => [width, height, device, system, extra, scale] as const));
const PICKED_ROUTES = [
  ["core", "shielded", "coreToShielded"],
  ["shielded", "core", "shieldedToCore"],
  ["core", "platform", "coreToPlatform"],
  ["shielded", "platform", "shieldedToPlatform"],
  ["platform", "shielded", "platformToShielded"],
] as const;
for (const [width, height, device, system, extra, scale] of FITS)
  test(`${device} at text size ${scale}: every amount route whole at open, picked without a move, one layout as it is typed`, async ({ page }) => {
    test.skip(os(test.info().project.name) !== system);
    await page.setViewportSize({ width, height });
    await open(page, `&textScale=${scale}${extra}`);
    const state = () =>
      page.evaluate(() => {
        const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!;
        const header = document.querySelector('[data-testid="transfer-sheet-header"]')!.getBoundingClientRect().bottom;
        const pad = document.querySelector('[data-testid="amount-keypad"]')!.getBoundingClientRect().top;
        const shown = (sel: string) => {
          const el = document.querySelector<HTMLElement>(sel);
          return !!el && getComputedStyle(el).display !== "none" && el.getBoundingClientRect().height > 0;
        };
        const whole = Object.fromEntries(
          Object.entries({ from: '[data-testid="transfer-from"]', to: '[data-testid="transfer-to"]', amount: ".ph-amount-row", limit: '[data-testid="transfer-limit"]', fee: '[data-testid="transfer-fee"]', go: '[data-testid="transfer-continue"]' }).map(([name, sel]) => {
            const r = document.querySelector(sel)!.getBoundingClientRect();
            return [name, r.top >= header - 0.5 && r.bottom <= pad + 0.5];
          }),
        );
        return {
          route: document.querySelector('[data-testid="transfer-body"]')!.getAttribute("data-route"),
          top: sheet.getBoundingClientRect().top,
          scroll: sheet.querySelector(".sheet-body")!.scrollTop,
          tight: sheet.dataset.tight ?? "0",
          // The value in money's line under the digits, held while empty: the amount row's second row.
          fiat: getComputedStyle(document.querySelector(".ph-amount-row")!).gridTemplateRows.trim().split(/\s+/).length === 2,
          caption: shown('[data-testid="transfer-from-gap"]'),
          whole,
        };
      });
    const first = await state();
    expect(first.fiat, `the value in money at step ${first.tight}`).toBe(!["4", "5"].includes(first.tight));
    expect(first.caption, `From's caption at step ${first.tight}`).toBe(first.tight !== "5");
    const same = (now: Awaited<ReturnType<typeof state>>, when: string) => {
      expect(Math.abs(now.top - first.top), `${when}: the sheet's top`).toBeLessThanOrEqual(0.5);
      expect(now.scroll, `${when}: nothing scrolled`).toBe(0);
      for (const [name, inView] of Object.entries(now.whole)) expect(inView, `${when}: ${name} whole between the header and the keypad`).toBe(true);
      expect(now.tight, `${when}: the same step`).toBe(first.tight);
      expect(now.fiat, `${when}: the value in money as at open`).toBe(first.fiat);
    };
    for (const [from, to, route] of PICKED_ROUTES) {
      await pick(page, "from", from);
      await pick(page, "to", to);
      const now = await state();
      expect(now.route).toBe(route);
      same(now, route);
    }
    await pick(page, "from", "core");
    await pick(page, "to", "shielded");
    for (const [when, act] of [
      ["typed", () => key(page, "1")],
      ["refused", async () => (await clear(page), await key(page, "99999"), await expect(page.getByTestId("transfer-fee")).toHaveClass(/form-problem/))],
      ["Max", async () => (await clear(page), await page.getByTestId("transfer-max").tap(), await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true"), await settle(page))],
      ["empty", () => clear(page)],
    ] as const) {
      await act();
      await settle(page);
      const now = await state();
      same(now, when);
      expect(now.caption, `${when}: From's caption as at open`).toBe(first.caption);
    }
  });

// With prices, the value in money under the digits says the typed amount wherever the sheet is not at its two
// tightest steps (a 360×740 at 1), and is not drawn at them (a 360×740 at 1.3).
for (const scale of ["1", "1.3"])
  test(`the value in money under the amount, 360×740 at text size ${scale}: ${scale === "1" ? "shown" : "gone at the tightest steps"}`, async ({ page }) => {
    test.skip(os(test.info().project.name) !== "android");
    await page.setViewportSize({ width: 360, height: 740 });
    await openPhone(page, "fiat-testnet", "light", `&textScale=${scale}&safeTop=24&safeBottom=16`, "android");
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await key(page, "1");
    const fiat = page.getByTestId("transfer-amount-fiat");
    await expect(page.getByTestId("transfer-sheet")).toHaveAttribute("data-tight", scale === "1" ? "2" : /^[45]$/);
    if (scale === "1") await expect(fiat).toHaveText(/\d/);
    else await expect(fiat).toBeHidden();
  });

// "0.20 pending" under From stays wherever giving up the value in money already makes everything fit, in every language,
// with CoinJoin's own row in the sheet too.
test("what of the Dash wallet is pending stays under From, 360×780 at text size 1.3, in every language", async ({ page }) => {
  test.slow();
  await page.setViewportSize({ width: 360, height: 780 });
  for (const lang of ["en", ...LANGS]) {
    await openPhone(page, "coinjoin-held", "light", `&coinjoin=on&textScale=1.3&lang=${lang}`);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await expect(page.getByTestId("transfer-coinjoin-free")).toBeVisible();
    await settle(page);
    await expect(page.getByTestId("transfer-from-gap"), lang).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("transfer-from-gap"), lang).toContainText("0.20");
    await expect(page.getByTestId("transfer-continue"), lang).toBeInViewport({ ratio: 1 });
  }
});

// The amount's size follows its room's width alone: with a long amount typed, the sheet's height changing (the keypad
// going and coming back, a route picked) changes neither the amount's size nor the sheet's step.
for (const [width, height, device, system, extra] of PHONES)
  for (const scale of ["1", "1.3"])
    test(`${device} at text size ${scale}: a long amount keeps its size as the sheet's height changes`, async ({ page }) => {
      test.skip(os(test.info().project.name) !== system);
      await page.setViewportSize({ width, height });
      await open(page, `&textScale=${scale}${extra}`);
      const size = () =>
        page.evaluate(() => {
          const field = document.querySelector<HTMLInputElement>('[data-testid="transfer-amount"]')!;
          return {
            size: field.closest<HTMLElement>(".amount-display")!.dataset.size,
            font: getComputedStyle(field).fontSize,
            tight: document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!.dataset.tight ?? "0",
            whole: field.scrollWidth <= field.clientWidth,
          };
        });
      await key(page, "20000.12345678");
      await expect(page.getByTestId("transfer-amount")).toHaveValue("20000.12345678");
      const typed = await size();
      expect(typed.whole, "the amount whole").toBe(true);
      await page.locator("#transfer-sheet-title").tap();
      await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
      await settle(page);
      expect(await size(), "the keypad gone").toEqual(typed);
      await page.getByTestId("transfer-amount").tap();
      await page.getByTestId("amount-keypad").waitFor();
      await settle(page);
      expect(await size(), "the keypad back").toEqual(typed);
      await pick(page, "to", "platform");
      if ((await page.getByTestId("transfer-amount").inputValue()) === "20000.12345678") expect(await size(), "a route picked").toEqual(typed);
      else expect((await size()).tight, "a route picked: the same step").toBe(typed.tight);
    });

// An amount over the balance, typed on, moves nothing: the refusal's words take the lines held for the fee, and while a
// new amount is being read the line keeps the words it had, never the quote's refusal of the amount before (three lines
// at text size 1.3: it once scrolled From under the header). The reading is held open here, so the moment it lost the
// race in is there every time. Straight away and after Max then emptied on the keypad.
for (const [width, height, device, system, extra] of [[390, 844, "390×844", "ios", "&safeTop=47&safeBottom=34"], [360, 740, "360×740", "android", "&safeTop=24&safeBottom=16"]] as const)
  for (const scale of ["1", "1.3"])
    for (const pre of ["straight away", "after Max, cleared"] as const)
      test(`${device} at text size ${scale}: a refused amount typed ${pre} moves nothing`, async ({ page }) => {
        test.skip(os(test.info().project.name) !== system);
        await page.setViewportSize({ width, height });
        const state = () =>
          page.evaluate(() => {
            const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!;
            const r = (sel: string) => document.querySelector(sel)!.getBoundingClientRect();
            return {
              scroll: sheet.querySelector(".sheet-body")!.scrollTop,
              sheet: sheet.getBoundingClientRect().top,
              from: r('[data-testid="transfer-from"]').top,
              amount: r('[data-testid="transfer-amount"]').bottom,
              tight: sheet.dataset.tight ?? "0",
            };
          });
        const same = (now: Awaited<ReturnType<typeof state>>, was: Awaited<ReturnType<typeof state>>, when: string) => {
          expect(now.tight, `${when}: the sheet's step`).toBe(was.tight);
          for (const k of ["scroll", "sheet", "from", "amount"] as const) expect(Math.abs(now[k] - was[k]), `${when}: ${k} (${was[k]} → ${now[k]})`).toBeLessThanOrEqual(0.05);
        };
        const fee = page.getByTestId("transfer-fee");
        await open(page, `&textScale=${scale}${extra}`);
        if (pre !== "straight away") {
          await page.getByTestId("transfer-max").tap();
          await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true");
          await expect(fee).toHaveText(/\S/);
          // Emptied as a person does, on the keypad's Delete.
          for (let i = 0; i < 20 && (await page.getByTestId("transfer-amount").inputValue()) !== ""; i++) await page.getByTestId("amount-key-delete").tap();
          await settle(page);
        }
        await key(page, "9");
        await expect(fee).toHaveText(/\S/);
        await settle(page);
        const valid = await state();
        // 90: over the balance, and quoted (the quote refuses it in its own, longer words).
        await key(page, "0");
        await expect(fee).toHaveText(/^More than your /);
        await settle(page);
        same(await state(), valid, "90, refused");
        // 900, held while it is read.
        await page.evaluate(() => {
          (window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("parse_amount");
        });
        await key(page, "0");
        await expect(page.getByTestId("transfer-amount")).toHaveValue("900");
        await page.waitForTimeout(300);
        await settle(page);
        await expect(fee).toHaveText(/^More than your /);
        same(await state(), valid, "900, being read");
        await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
        await settle(page);
        await page.waitForTimeout(300);
        await expect(fee).toHaveText(/^More than your /);
        same(await state(), valid, "900, read");
      });

test("right to left, dark: the same", async ({ page }) => {
  await open(page, "&lang=ar", "dark");
  await walk(page);
});

test.describe("iPhone SE", () => {
  test.use({ viewport: { width: 375, height: 667 } });
  for (const scale of ["1", "1.3"])
    test(`SE, text size ${scale}: centred, nothing moves, Continue above the keypad`, async ({ page }) => {
      test.skip(os(test.info().project.name) !== "ios");
      await open(page, `&textScale=${scale}&safeTop=20&safeBottom=0`);
      await walk(page);
      // The keypad slides up: both read once it has stopped, in the same frame.
      await settle(page);
      const { go, pad } = await page.evaluate(() => {
        const rect = (sel: string) => {
          const r = document.querySelector(sel)!.getBoundingClientRect();
          return { x: r.x, y: r.y, width: r.width, height: r.height };
        };
        return { go: rect('[data-testid="transfer-continue"]'), pad: rect('[data-testid="amount-keypad"]') };
      });
      expect(go.y + go.height, "Continue whole above the keypad").toBeLessThanOrEqual(pad.y + 0.5);
    });
});

test("closing the keypad moves the sheet, not its parts", async ({ page }) => {
  await open(page);
  await key(page, "1");
  const up = await parts(page);
  await page.locator("#transfer-sheet-title").tap();
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await settle(page);
  const down = await parts(page);
  const rel = (p: Record<string, Box | null>) => Object.fromEntries(Object.entries(p).map(([k, b]) => [k, b && { ...b, y: b.y - p.sheet!.y }]));
  const a = rel(up);
  const b = rel(down);
  delete a.sheet;
  delete b.sheet;
  expectSameParts(a, b);
  expect(mid(down.sheet!)).toBeGreaterThanOrEqual(mid(up.sheet!) - 0.5);
});

test("From's balance is never elided from 1M at text size 1.3 on a 360-wide phone (#2321)", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&textScale=1.3", os(test.info().project.name));
  await page.evaluate(() => {
    const wallet = window.__dwFixture!.world.wallets[0];
    const amount = 119_999_999_000_000;
    wallet.summary.balances!.confirmed = amount;
    wallet.summary.balances!.total = amount;
    wallet.coins[0].amount = amount;
  });
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  const balance = page.getByTestId("transfer-from").locator(".transfer-end-balance");
  await expect(balance).toHaveText(/1[\s\u2009,]200[\s\u2009,]010\.\d{2}\s+tDASH/);
  const metrics = await balance.evaluate((el) => ({
    clientWidth: el.clientWidth,
    scrollWidth: el.scrollWidth,
    textOverflow: getComputedStyle(el).textOverflow,
  }));
  expect(await balance.locator("bdi").evaluate((el) => el.getClientRects().length)).toBe(1);
  expect(metrics.textOverflow).not.toBe("ellipsis");
  expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth + 1);
});
