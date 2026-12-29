import { expect, test, type Locator, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl, openTransfer } from "./helpers";
import { SHEETS } from "./masternodeSheets";

// A PIN wallet in the window layout (a tablet or a small window): every masternode sheet's PIN step is
// drawn under its choice and brought into view, each key on screen and under nothing, so a click at
// its centre reaches it. And a step open while the layout crosses to a phone and back (or the other
// way) stays the same step: what was typed stays, and the request it answers is the one it was opened
// for.

const PIN = "123456";
const PIN_WALLET = "&device=ios&unlock=pin-nobio";

/** Keys of the pad `pad` whose centre does not reach the key: off screen, or under something. */
const missedKeys = (page: Page, pad: string) =>
  page.getByTestId(`${pad}-keys`).evaluate((keys) =>
    [...keys.querySelectorAll<HTMLElement>("button")]
      .filter((k) => {
        const b = k.getBoundingClientRect();
        const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
        return !hit || !(hit === k || k.contains(hit));
      })
      .map((k) => k.dataset.testid ?? k.textContent),
  );

async function open(page: Page, scenario: string, size: { width: number; height: number }, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.setViewportSize(size);
  await page.goto(fixtureUrl(scenario, "light", `${PIN_WALLET}${extra}`));
  await page.locator('[data-testid="toolbar"], [data-testid="compact-topbar"]').first().waitFor();
}

async function pressWhenArmed(target: Locator) {
  await expect(target).toBeVisible({ timeout: 20_000 });
  await expect(target).toBeEnabled({ timeout: 20_000 });
  await expect(target).not.toHaveAttribute("data-arming");
  await target.click();
}

/** Waits for the page's animations (a step's entrance, a sheet's growth) to end. */
const rest = (page: Page) =>
  page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));

/** What the user chose in a sheet: its fields and the state of its choices. */
const choiceOf = (sheet: Locator) =>
  sheet.evaluate((s) => [
    ...[...s.querySelectorAll<HTMLInputElement>("input, textarea, select")].map((f) => `${f.dataset.testid ?? f.name}=${f.type === "checkbox" || f.type === "radio" ? f.checked : f.value}`),
    ...[...s.querySelectorAll<HTMLElement>("[aria-pressed], [aria-checked], [aria-selected]")].map((e) => `${e.dataset.testid ?? e.textContent}:${e.getAttribute("aria-pressed") ?? e.getAttribute("aria-checked") ?? e.getAttribute("aria-selected")}`),
  ]);

/** From the press on, each drawn frame: the sheet's box, and the step's parts not wholly in view
 * (outside the window or the sheet body's visible box). */
const recordFrames = (target: Locator, pad: string) =>
  target.evaluate((el, pad) => {
    const sheet = el.closest<HTMLElement>(".sheet")!;
    const w = window as unknown as { __frames: { sheet: number[]; step: boolean; out: string[] }[]; __recording: boolean };
    w.__frames = [];
    w.__recording = true;
    const parts = [`${pad}-summary`, `${pad}-line`, `${pad}-dots`, `${pad}-status`, `${pad}-keys`, `${pad}-back`];
    const look = () => {
      const r = sheet.getBoundingClientRect();
      const body = sheet.querySelector<HTMLElement>(":scope > .sheet-body")!.getBoundingClientRect();
      const step = document.querySelector(`[data-testid="${pad}-step"]`);
      const keys = [...document.querySelectorAll<HTMLElement>(`[data-testid="${pad}-keys"] button`)].map((k) => k.dataset.testid!);
      const out = step
        ? [...parts, ...keys].filter((id) => {
            const e = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
            if (!e) return id !== `${pad}-line`;
            const b = e.getBoundingClientRect();
            const top = Math.max(0, body.top) - 0.5;
            const bottom = Math.min(innerHeight, body.bottom) + 0.5;
            return b.height > 0 && (b.top < top || b.bottom > bottom || b.left < -0.5 || b.right > innerWidth + 0.5);
          })
        : [];
      w.__frames.push({ sheet: [r.left, r.top, r.right, r.bottom].map((v) => Math.round(v)), step: !!step, out });
    };
    const frame = () => {
      if (!w.__recording) return;
      setTimeout(look, 0);
      requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  }, pad);

const stopFrames = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __frames: { sheet: number[]; step: boolean; out: string[] }[]; __recording: boolean };
    w.__recording = false;
    return w.__frames;
  });

// The window sizes: the app's smallest window (920×600, tauri.conf.json), tablets both ways and
// common laptop windows. A window has one text size (the OS text size scales only the phone layout,
// `--compact-text-scale`); ×1.5, the largest the app follows, is run too and changes nothing here.
const WINDOWS = [
  { width: 920, height: 600 },
  { width: 1024, height: 768 },
  { width: 1180, height: 820 },
  { width: 820, height: 1180 },
  { width: 1280, height: 800 },
  { width: 1440, height: 900 },
];

for (const size of WINDOWS)
  for (const scale of [1, 1.5])
    for (const sheet of SHEETS)
      test(`${size.width}×${size.height} at text ×${scale}, a PIN wallet: ${sheet.name} asks its choice, then its PIN step opens under it, whole in view from its first frame`, async ({ page }) => {
        await open(page, sheet.scenario, size, scale === 1 ? "" : `&textScale=${scale}`);
        await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
        const target = await sheet.go(page);
        await expect(target).toBeVisible({ timeout: 20_000 });
        await expect(target).toBeEnabled({ timeout: 20_000 });
        await expect(target).not.toHaveAttribute("data-arming");
        const panel = page.locator(".sheet").filter({ has: target });
        await rest(page);
        const chosen = await choiceOf(panel);
        // The parts of the choice whose content spills out of their box (onto what follows them): the
        // step drawn under the choice adds none (a wizard squeezed by it put its footer on its rows).
        const spilling = () =>
          panel.evaluate((s) =>
            [...s.querySelectorAll<HTMLElement>(":scope > .sheet-body > :not(.sheet-credential), :scope > .sheet-body > :not(.sheet-credential) *")]
              .filter((e) => e.clientHeight > 0 && getComputedStyle(e).overflowY === "visible" && e.scrollHeight > e.clientHeight + 1)
              .map((e) => e.dataset.testid ?? e.className.toString()),
          );
        const spiltBefore = new Set(await spilling());
        await recordFrames(target, sheet.pad);
        await target.click();
        const step = page.getByTestId(`${sheet.pad}-step`);
        await expect(page.getByTestId(`${sheet.pad}-key-1`)).toBeEnabled({ timeout: 20_000 });
        await rest(page);
        await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
        const frames = await stopFrames(page);
        const drawn = frames.filter((f) => f.step);
        expect(drawn.length, "frames drawn with the step").toBeGreaterThan(0);
        // Every part of the step (what it approves, the dots, the wrong-PIN line, every key and Back)
        // is in view in every frame it is drawn: the user never scrolls to reach it.
        for (const [i, f] of drawn.entries()) expect(f.out, `parts out of view in frame ${i + 1} with the step`).toEqual([]);
        // The sheet grows once, if at all: its sides stay, its top never comes down, its bottom never
        // goes up.
        for (const [i, f] of frames.slice(1).entries()) {
          const was = frames[i].sheet;
          expect([f.sheet[0], f.sheet[2]], `sides at frame ${i + 2}`).toEqual([was[0], was[2]]);
          expect(f.sheet[1], `top at frame ${i + 2}`).toBeLessThanOrEqual(was[1]);
          expect(f.sheet[3], `bottom at frame ${i + 2}`).toBeGreaterThanOrEqual(was[3]);
        }
        expect(await missedKeys(page, sheet.pad), "keys a click at their centre misses").toEqual([]);
        expect((await spilling()).filter((e) => !spiltBefore.has(e)), "parts of the choice the step squeezed").toEqual([]);
        // The step says what its PIN approves, as a phone's does, and focus is in it.
        await expect(page.getByTestId(`${sheet.pad}-summary`)).toBeVisible();
        expect(await page.getByTestId(`${sheet.pad}-summary`).innerText()).not.toBe("");
        expect(await step.evaluate((s) => s.contains(document.activeElement))).toBe(true);
        // A wrong PIN says so in view, under nothing.
        for (const d of "000000") await page.getByTestId(`${sheet.pad}-key-${d}`).click();
        await expect(page.getByTestId(`${sheet.pad}-status`)).toHaveText(/Wrong PIN/, { timeout: 20_000 });
        await rest(page);
        const status = (await page.getByTestId(`${sheet.pad}-status`).boundingBox())!;
        expect(status.y, "the wrong-PIN line in view").toBeGreaterThanOrEqual(0);
        expect(status.y + status.height, "the wrong-PIN line in view").toBeLessThanOrEqual(size.height);
        expect(await missedKeys(page, sheet.pad), "keys missed after a wrong PIN").toEqual([]);
        // Escape goes back to the choice, as it was.
        await page.keyboard.press("Escape");
        await expect(step).toHaveCount(0);
        await expect(target).toBeVisible();
        expect(await choiceOf(panel), "the choice, kept").toEqual(chosen);
        // Pressed again, the PIN typed by clicks goes through.
        await pressWhenArmed(target);
        await expect(page.getByTestId(`${sheet.pad}-key-1`)).toBeEnabled({ timeout: 20_000 });
        for (const d of PIN) await page.getByTestId(`${sheet.pad}-key-${d}`).click();
        await expect(step).toHaveCount(0, { timeout: 20_000 });
      });

// Wallets without a PIN in a window ask as main does: no PIN step, no mark or height kept on the sheet.
// (Their sheets were compared box by box and word by word with main's for these 14 sheets.)
for (const wallet of [
  { name: "a passphrase wallet", extra: "" },
  { name: "a biometric-only wallet", extra: "&device=ios&unlock=biometric&prompt=cancel" },
  { name: "a device-unlock wallet", extra: "&device=ios&unlock=device&prompt=cancel" },
])
  for (const sheet of SHEETS)
    test(`1024×768, ${wallet.name}: ${sheet.name} opens no PIN step and keeps no place`, async ({ page }) => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await page.setViewportSize({ width: 1024, height: 768 });
      await page.goto(fixtureUrl(sheet.scenario, "light", wallet.extra));
      await page.getByTestId("toolbar").waitFor();
      const target = await sheet.go(page);
      await pressWhenArmed(target);
      const panel = page.locator(".sheet").filter({ has: target });
      await page.waitForTimeout(800);
      await expect(page.locator("[data-testid$=-pin-step]")).toHaveCount(0);
      await expect(page.locator("[data-testid$=-pin-keys]")).toHaveCount(0);
      expect(await panel.evaluate((s) => ({ step: "pinStep" in (s as HTMLElement).dataset, minHeight: (s as HTMLElement).style.minHeight }))).toEqual({ step: false, minHeight: "" });
    });

/** Marks the step element, so a later read tells whether it is the same one. */
const markStep = (step: Locator) => step.evaluate((e) => void ((e as unknown as { __was: true }).__was = true));
const sameStep = (step: Locator) => step.evaluate((e) => (e as unknown as { __was?: true }).__was === true);

const WINDOW = { width: 1024, height: 768 };
const PHONE = { width: 390, height: 844 };

type Cross = { name: string; scenario: string; pad: string; step: string; go: (page: Page) => Promise<Locator>; done: (page: Page) => Promise<void> };
const CROSSES: Cross[] = [
  {
    name: "Shield",
    scenario: "funded",
    pad: "grant-sheet-pin",
    step: "grant-sheet",
    go: async (page) => {
      await openTransfer(page, "coreToShielded");
      await page.getByTestId("transfer-amount").fill("0.01");
      await page.getByTestId("transfer-continue").click();
      await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "confirm");
      return page.getByTestId("shielded-go");
    },
    done: async (page) => {
      await expect(page.getByTestId("grant-sheet")).toHaveCount(0, { timeout: 20_000 });
      await expect(page.getByTestId("shielded-body")).not.toHaveAttribute("data-step", "confirm");
    },
  },
  {
    name: "Create a proposal",
    scenario: "governance",
    pad: "create-pin",
    step: "create-pin-step",
    go: SHEETS.find((s) => s.pad === "create-pin")!.go,
    done: async (page) => {
      await expect(page.getByTestId("create-pin-step")).toHaveCount(0, { timeout: 20_000 });
    },
  },
];

for (const cross of CROSSES)
  for (const [from, to] of [
    [WINDOW, PHONE],
    [PHONE, WINDOW],
  ])
    test(`${cross.name}: a PIN step opened at ${from.width}×${from.height} stays the same step through ${to.width}×${to.height} and back, and answers the request it was opened for`, async ({ page }) => {
      const errors: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      await open(page, cross.scenario, from);
      const compact = (size: { width: number }) => size === PHONE;
      const layoutIs = (size: { width: number }) => (compact(size) ? expect(page.locator("html")).toHaveAttribute("data-layout", "compact") : expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact"));
      await layoutIs(from);
      await page.evaluate(() => {
        const w = window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown, o: unknown) => unknown }; __asks: string[] };
        w.__asks = [];
        const invoke = w.__TAURI_INTERNALS__.invoke;
        w.__TAURI_INTERNALS__.invoke = (c, a, o) => {
          if (c.startsWith("authorize")) w.__asks.push(c);
          return invoke(c, a, o);
        };
      });
      await pressWhenArmed(await cross.go(page));
      const step = page.getByTestId(cross.step);
      await expect(page.getByTestId(`${cross.pad}-key-1`)).toBeEnabled({ timeout: 20_000 });
      await markStep(step);
      for (const d of PIN.slice(0, 3)) await page.getByTestId(`${cross.pad}-key-${d}`).click();
      for (const size of [to, from]) {
        await page.setViewportSize(size);
        await layoutIs(size);
        await rest(page);
        await expect(step, `the step at ${size.width}×${size.height}`).toBeVisible();
        expect(await sameStep(step), `the same step at ${size.width}×${size.height}`).toBe(true);
        expect(await missedKeys(page, cross.pad), `keys missed at ${size.width}×${size.height}`).toEqual([]);
      }
      expect(await page.evaluate(() => (window as unknown as { __asks: string[] }).__asks), "nothing asked before the PIN is whole").toEqual([]);
      for (const d of PIN.slice(3)) await page.getByTestId(`${cross.pad}-key-${d}`).click();
      await cross.done(page);
      expect(await page.evaluate(() => (window as unknown as { __asks: string[] }).__asks), "one request, asked once").toHaveLength(1);
      expect(errors).toEqual([]);
    });

// A window's grant step is drawn under its review and does not close for it, as on main; a change of
// that review is noted, and once the layout crosses to a phone, where the step takes the review's
// place, the step closes back to the review and nothing is asked.
for (const first of [WINDOW, PHONE])
  test(`Shield, a step opened at ${first.width}×${first.height}: its review changes in the window, and on the phone the step closes back to it, nothing asked`, async ({ page }) => {
    await open(page, "funded", first);
    await page.evaluate(() => {
      const w = window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown, o: unknown) => unknown }; __asks: string[] };
      w.__asks = [];
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (c, a, o) => {
        if (c.startsWith("authorize")) w.__asks.push(c);
        return invoke(c, a, o);
      };
    });
    await pressWhenArmed(await CROSSES[0].go(page));
    const step = page.getByTestId("grant-sheet");
    await expect(page.getByTestId("grant-sheet-pin-key-1")).toBeEnabled({ timeout: 20_000 });
    if (first === PHONE) await page.setViewportSize(WINDOW);
    await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
    await rest(page);
    await page.evaluate(() => {
      for (const m of document.querySelectorAll("[data-step-summary]")) m.setAttribute("data-step-summary", "Shield 9.99 tDASH");
    });
    await page.waitForTimeout(300);
    await expect(step, "in a window the step stays, as on main").toBeVisible();
    await page.setViewportSize(PHONE);
    await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
    await expect(step).toHaveCount(0, { timeout: 5_000 });
    await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "confirm");
    expect(await page.evaluate(() => (window as unknown as { __asks: string[] }).__asks)).toEqual([]);
  });
