import { expect, type Page } from "@playwright/test";
import { enabledNow, fixtureUrl, fontsReady, type Theme } from "../helpers";
import type { CoinJoinStatus } from "../../src/api/generated/types";
import { hasMixed } from "../../src/history/activityTypes";

/** Opens the fixture app in the phone layout and waits for the shell (or onboarding). */
export async function openPhone(page: Page, scenario = "funded", theme: Theme = "light", extra = "", os: "ios" | "android" = "ios") {
  await page.goto(fixtureUrl(scenario, theme, `&device=${os}${extra}`));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.locator('[data-testid="compact-topbar"], [data-testid="onboarding"], [data-testid="lock-screen"]').first().waitFor();
}

/** The user leaves the app and comes back, as the phone shell says (`presence`). After Lock wallet the
 * lock screen waits for a tap; once the user has been away it asks the phone by itself again, as after
 * an automatic lock (docs/design/MOBILE-UNLOCK.md, "Lock screen"). */
export async function leaveAndReturn(page: Page) {
  await page.evaluate(() => {
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
    window.__dwFixture!.shellEvent({ kind: "presence", state: "front" });
  });
}

/** Back in the app minutes later, the network up again: prices that old are read again. */
export const comeBack = (page: Page) =>
  page.evaluate(() => {
    const now = Date.now;
    Date.now = () => now.call(Date) + 300_000;
    let hidden = true;
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => (hidden ? "hidden" : "visible") });
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event("offline"));
    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event("online"));
  });

/** Taps a tab in the bottom tab bar. */
export async function tab(page: Page, name: "home" | "activity" | "contacts" | "more") {
  await page.getByTestId(`tab-${name}`).tap();
}

/** Opens Activity and waits for its list. */
export async function openActivity(page: Page) {
  await tab(page, "activity");
  await page.getByTestId("tx-list").waitFor();
}

/** Opens a More row by its test id suffix (`settings-general`, `coinJoin`, …), wherever the hub holds
 * it: on the hub, or in its Settings, Tools, Help & support or Advanced list. */
/** Whether the shown wallet asked for CoinJoin, from its status as the fixture answers it. */
async function askedCoinJoin(page: Page): Promise<boolean> {
  const status = await page.evaluate(() => {
    const w = window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> } };
    return w.__TAURI_INTERNALS__.invoke("coinjoin_status", { walletId: window.__dwFixture!.world.wallets[0].summary.walletId });
  });
  return hasMixed(status as CoinJoinStatus);
}

/** The shown wallet mixed before and holds nothing from it now: its CoinJoin status says it asked for CoinJoin
 * (app/coinJoinAsked.ts), so a phone offers Transfer's Mixing as main did; no balance changes. Returns once the app
 * has read the status again. */
export async function mixedBefore(page: Page) {
  if (await askedCoinJoin(page)) return;
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "coinjoin_status").length);
  const before = await page.evaluate(() => {
    const f = window.__dwFixture!;
    const walletId = f.world.wallets[0].summary.walletId;
    f.world.coinjoin.mixers[walletId] = {
      state: "idle", stopReason: null, status: { kind: "idle" },
      progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 2 },
      sessions: [], queueSize: 0,
    } as never;
    const n = f.calls.filter((c) => c === "coinjoin_status").length;
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId });
    return n;
  });
  await expect.poll(reads).toBeGreaterThan(before);
  expect(await askedCoinJoin(page)).toBe(true);
  await settle(page);
}

/** Enables CoinJoin for a wallet that has already asked for it, for Transfer geometry and motion
 * tests that intentionally exercise the Mixing form while the setting is on. */
export async function enableCoinJoin(page: Page) {
  await mixedBefore(page);
  const settingsReads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "coinjoin_settings").length);
  const before = await settingsReads();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const walletId = f.world.wallets[0].summary.walletId;
    // Keep the mixer running while the phone guard refreshes so it cannot turn the setting off.
    // Zero progress leaves the funded fixture's Core balance available to the form.
    f.world.coinjoin.settings = { ...f.world.coinjoin.settings, enabled: true, targetAmountDash: 2 };
    f.world.coinjoin.mixers[walletId] = {
      state: "mixing",
      stopReason: null,
      status: { kind: "idle" },
      progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 },
      sessions: [],
      queueSize: 0,
    } as never;
    f.emit({ kind: "eventsOverflowed" });
  });
  await expect.poll(settingsReads).toBeGreaterThan(before);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.enabled)).toBe(true);
  await settle(page);
}

export async function fromMore(page: Page, row: string) {
  await tab(page, "more");
  await page.getByTestId("page-more").waitFor();
  const target = page.getByTestId(`more-${row}`);
  // A wallet that never asked for CoinJoin finds it only under Settings ▸ Advanced (app/coinJoinAsked.ts);
  // one that asked gets More's row once its status is read.
  const coinJoinRow = row === "coinJoin" || row === "settings-coinjoin";
  const asked = coinJoinRow && (await askedCoinJoin(page));
  if (asked) await expect(page.getByTestId("more-coinJoin")).toBeVisible();
  if (coinJoinRow && !asked) {
    await page.getByTestId("more-search").fill("CoinJoin");
    await page.getByTestId("more-results").getByTestId("more-find-coinjoin").tap();
    await page.getByTestId("settings-coinjoin-open").tap();
    if (row === "coinJoin") return;
    await page.getByTestId("coinjoin-open-settings").tap();
    return;
  }
  // CoinJoin's settings open from CoinJoin's page; the hub's search finds them too.
  if (row === "settings-coinjoin") {
    await page.getByTestId("more-search").fill("CoinJoin settings");
    return page.getByTestId("more-results").getByTestId("more-settings-coinjoin").tap();
  }
  // Under Advanced, unless it would hold Tools alone: then Tools is on the hub. Masternodes too moves to the hub
  // once the wallet's own are read. Either may move under the tap: then it is looked for from the hub again.
  if (row === "tools" || row.startsWith("tools-") || row === "masternodes" || row === "walletConnect") {
    const advanced = page.getByTestId("more-advanced");
    const inside = row.startsWith("tools-") ? page.getByTestId("more-tools") : target;
    await expect(async () => {
      if (!(await inside.isVisible())) {
        if (await advanced.isVisible()) await advanced.tap({ timeout: 5_000 });
        else await tab(page, "more");
      }
      await inside.tap({ timeout: 5_000 });
    }).toPass();
    if (inside !== target) await target.tap();
    return;
  }
  if (!(await target.isVisible())) {
    // Stores, ATMs, Buy Dash and Swap are in Spend & buy's list.
    const section = row.startsWith("settings-") ? "settings" : row.startsWith("help-") ? "help" : row.startsWith("explore-") || row === "swap" ? "explore" : null;
    if (section) await page.getByTestId(`more-${section}`).tap();
    else {
      // Not on the hub here (Swap off mainnet): search finds it.
      await page.getByTestId("more-search").fill(row);
      return page.getByTestId("more-results").getByTestId(`more-${row}`).tap();
    }
  }
  await target.tap();
}

/** What is wider than the screen: the document or a page that scrolls sideways, and any element
 * past the screen's edge that no scroll strip of its own holds. */
export async function horizontalOverflow(page: Page): Promise<string[]> {
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
  return page.evaluate(() => {
    const width = document.documentElement.clientWidth;
    const out: string[] = [];
    if (document.documentElement.scrollWidth > width + 1) out.push(`document ${document.documentElement.scrollWidth} > ${width}`);
    for (const main of document.querySelectorAll<HTMLElement>(".app-page > main, .sheet-body"))
      if (main.scrollWidth > main.clientWidth + 1) out.push(`${main.className} scrolls sideways: ${main.scrollWidth} > ${main.clientWidth}`);
    const inStrip = (el: HTMLElement) => {
      for (let a = el.parentElement; a && !a.matches(".app-page > main, .sheet-body"); a = a.parentElement) {
        const x = getComputedStyle(a).overflowX;
        if (x === "auto" || x === "scroll" || x === "hidden" || x === "clip") return true;
      }
      return false;
    };
    for (const el of document.querySelectorAll<HTMLElement>("main *, .sheet *")) {
      const r = el.getBoundingClientRect();
      if (r.width <= 1 || r.height <= 1 || (r.right <= width + 1 && r.left >= -1)) continue;
      if (getComputedStyle(el).position === "fixed" || inStrip(el)) continue;
      out.push(`${el.tagName.toLowerCase()}.${[...el.classList].join(".")} [${Math.round(r.left)}, ${Math.round(r.right)}]`);
    }
    return out.slice(0, 10);
  });
}

export async function settle(page: Page) {
  // A page whose code is still loading draws its skeleton (app/lazyScreens.ts): wait for the page.
  await expect(page.getByTestId("page-skeleton")).toHaveCount(0, { timeout: 15_000 });
  await fontsReady(page);
  // Sheets slide up in 240 ms; let every animation end (a spinner's never does).
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
  // Its PIN and amount keys take taps a drawn frame later (src/components/sheetArrival.ts).
  await expect(page.locator(".sheet[data-arriving]")).toHaveCount(0);
}

/** Sends from the review sheet as the wallet confirms: the phone's prompt on a device-protected
 * wallet (the fixture phone's default), else the passphrase `demo` typed first. */
export async function confirmSend(page: Page) {
  const send = page.getByTestId("pay-confirm-send");
  const pad = page.getByTestId("pay-confirm-pin-keys");
  await send.or(pad).first().waitFor({ timeout: 15_000 });
  // A PIN wallet without its biometric: the last digit sends.
  if (await pad.isVisible()) {
    await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
    return tapPin(page, "pay-confirm-pin");
  }
  await expect(send).toBeEnabled({ timeout: 15_000 });
  const field = page.getByTestId("pay-confirm-passphrase");
  if (await field.isVisible()) await field.fill("demo");
  await send.tap();
}

/** Taps the fixture PIN (`123456`) on the pad whose test ids start with `pad`. */
export async function tapPin(page: Page, pad: string, digits = "123456") {
  for (const d of digits) await page.getByTestId(`${pad}-key-${d}`).tap();
}

/** Answers a `PassphrasePrompt` (testId `prefix`): its device or biometric button, else its PIN
 * pad, else `demo` in its field. */
export async function confirmPrompt(page: Page, prefix: string) {
  const deviceButton = page.getByTestId(`${prefix}-device`).or(page.getByTestId(`${prefix}-biometric`));
  const pad = page.getByTestId(`${prefix}-pin-keys`);
  const field = page.getByTestId(`${prefix}-field`);
  await deviceButton.or(pad).or(field).first().waitFor();
  // A review's own step asks the phone's biometric at once: it ends the step, or leaves the pad.
  const gone = async () => (await deviceButton.count()) + (await pad.count()) + (await field.count()) === 0;
  await expect
    .poll(async () => (await gone()) || (await pad.isVisible()) || (await field.isVisible()) || (await enabledNow(deviceButton)), { timeout: 15_000 })
    .toBe(true);
  if (await gone()) return;
  if (await pad.isVisible()) return tapPin(page, `${prefix}-pin`);
  if (await deviceButton.isVisible()) return deviceButton.tap();
  await field.fill("demo");
  await field.press("Enter");
}

/** Onboarding's protect step the phone's way: the fixture PIN twice and its biometric where
 * offered, else a passphrase. */
export async function protectWallet(page: Page) {
  const pad = page.getByTestId("onboarding-pin-keys");
  const field = page.getByTestId("onboarding-passphrase-new");
  await pad.or(field).first().waitFor();
  if (await pad.isVisible()) {
    await tapPin(page, "onboarding-pin");
    await page.getByRole("heading", { name: "Confirm PIN" }).waitFor();
    await tapPin(page, "onboarding-pin");
    const yes = page.getByTestId("onboarding-biometric-yes");
    // Create and restore ask "Use Face ID?" where the phone has it.
    await yes.or(page.getByTestId("onboarding-backup-now")).first().waitFor({ timeout: 5_000 }).catch(() => undefined);
    if (await yes.isVisible().catch(() => false)) await yes.tap();
    return;
  }
  await field.fill("Fixture pass 42!");
  await page.getByTestId("onboarding-passphrase-repeat").fill("Fixture pass 42!");
  await page.getByTestId("onboarding-passphrase-submit").tap();
}

/** A phone's new wallet offers its backup first: "Back up now" to reach the phrase. */
export async function backUpNow(page: Page) {
  const now = page.getByTestId("onboarding-backup-now");
  const phrase = page.getByTestId("onboarding-showPhrase");
  await now.or(phrase).first().waitFor();
  if (await now.isVisible()) await now.tap();
  await phrase.waitFor();
}

/** Spend & buy ▸ Stores ▸ My gift cards ▸ Accounts: signs up to PiggyCards, then back on Stores
 * listing every scope. The setting is turned on first (Settings ▸ General). */
export async function giftSignInOnPhone(page: Page) {
  await page.getByTestId("explore-scope-all").tap();
  await page.getByTestId("explore-my-cards").tap();
  await page.getByTestId("gift-accounts-toggle").tap();
  await page.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await page.getByLabel("I accept the PiggyCards terms and conditions").check();
  await page.getByRole("button", { name: "Send email code" }).tap();
  await page.getByLabel("Email code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify email" }).tap();
  await page.getByTestId("piggy-account-panel").getByRole("button", { name: "Sign out" }).waitFor();
  await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).tap();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("explore-merchants").waitFor();
}

/** Starts buying a merchant's gift card on a phone: its Stores row, then its card's Buy (a
 * merchant only a provider lists opens its purchase at once). */
export async function openGiftOnPhone(page: Page, key: string) {
  await page.locator(`[data-testid="explore-merchant-row"][data-gift-key="${key}"]`).tap();
  const pane = page.getByTestId("gift-purchase-pane");
  const buy = page.getByTestId("explore-merchant-sheet").getByTestId("explore-buy-gift-card");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) {
    await expect(buy).toBeEnabled();
    await buy.tap();
  }
  await expect(pane).toBeVisible();
}

/** An opened overlay (sheet, popover, menu, tooltip, toast) sits wholly inside the screen: its box,
 * after any animation, within the viewport (1 px of rounding allowed). With `safe`, also clear of
 * the safe areas: a sheet below the status bar (its foot may run under the home indicator, which
 * its own padding clears), anything else between both. Returns its box. */
export async function expectInViewport(page: Page, overlay: import("@playwright/test").Locator, safe?: "sheet" | "float") {
  await expect(overlay).toBeVisible();
  await settle(page);
  const box = await overlayBox(overlay);
  expect(box.left, "left edge").toBeGreaterThanOrEqual(-1);
  expect(box.top, "top edge").toBeGreaterThanOrEqual(-1 + (safe ? box.safeTop : 0));
  expect(box.right, "right edge").toBeLessThanOrEqual(box.width + 1);
  expect(box.bottom, "bottom edge").toBeLessThanOrEqual(box.height + 1 - (safe === "float" ? box.safeBottom : 0));
  return box;
}

/** A control the user can press where it is: wholly on screen and above the home indicator, not
 * covered at its centre (by the tab bar or anything else), and at least a finger tall (44 pt on
 * iOS, 48 dp on Android). */
export async function expectReachable(page: Page, control: import("@playwright/test").Locator) {
  await expect(control).toBeVisible();
  await settle(page);
  const box = await overlayBox(control);
  expect(box.top, "top edge").toBeGreaterThanOrEqual(box.safeTop - 1);
  expect(box.bottom, "bottom edge, above the home indicator").toBeLessThanOrEqual(box.height - box.safeBottom + 1);
  expect(box.left, "left edge").toBeGreaterThanOrEqual(-1);
  expect(box.right, "right edge").toBeLessThanOrEqual(box.width + 1);
  const android = (await page.locator("html").getAttribute("data-os")) === "android";
  expect(box.bottom - box.top, "height").toBeGreaterThanOrEqual(android ? 48 : 44);
  const hit = await control.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return top !== null && (el === top || el.contains(top));
  });
  expect(hit, "nothing covers it").toBe(true);
}

/** No two of the controls a finger can press under `scope` (buttons, links, fields, anything with a button's
 * role) overlap: each press lands on one control. Boxes are as laid out, a press area larger than the glyph
 * included; `tolerance` in CSS px. */
export async function expectTargetsApart(scope: import("@playwright/test").Locator, tolerance = 0.5) {
  const overlaps = await scope.evaluate((root, tol) => {
    const els = [...root.querySelectorAll<HTMLElement>("button, a[href], input:not([type=hidden]), select, textarea, [role=button]")].filter((e) => {
      const r = e.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== "hidden";
    });
    const out: string[] = [];
    const name = (e: HTMLElement) => e.dataset.testid ?? e.getAttribute("aria-label") ?? e.textContent?.trim().slice(0, 30) ?? e.tagName;
    for (let i = 0; i < els.length; i++)
      for (let j = i + 1; j < els.length; j++) {
        if (els[i].contains(els[j]) || els[j].contains(els[i])) continue;
        const a = els[i].getBoundingClientRect();
        const b = els[j].getBoundingClientRect();
        const x = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const y = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        if (x > tol && y > tol) out.push(`${name(els[i])} × ${name(els[j])}: ${x.toFixed(1)} × ${y.toFixed(1)}`);
      }
    return out;
  }, tolerance);
  expect(overlaps, "overlapping targets").toEqual([]);
}

/** An element's box with the screen's size and its safe-area insets (the app's `--safe-*`). */
export async function overlayBox(overlay: import("@playwright/test").Locator, timeout?: number) {
  return overlay.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const probe = document.createElement("div");
    probe.style.cssText = "position:fixed;left:0;width:0;top:var(--safe-top,0px);bottom:var(--safe-bottom,0px);visibility:hidden;pointer-events:none";
    document.body.append(probe);
    const p = probe.getBoundingClientRect();
    probe.remove();
    return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: window.innerWidth, height: window.innerHeight, safeTop: p.top, safeBottom: window.innerHeight - p.bottom };
  }, undefined, { timeout });
}

/** Picks `date` ("YYYY-MM-DD") in a DateField (components/DateField.tsx) whose test id is `testId`:
 * its sheet's title opens the years, then a year its months, then a month its days. */
export async function pickDate(page: Page, testId: string, date: string) {
  const [year, month] = date.split("-").map(Number);
  await page.getByTestId(testId).tap();
  await page.getByTestId(`${testId}-title`).tap();
  const yearButton = page.getByTestId(`${testId}-year-${year}`);
  for (let i = 0; i < 20 && !(await yearButton.isVisible()); i++) {
    const first = Number((await page.getByTestId(`${testId}-sheet`).locator("[data-testid*='-year-']").first().getAttribute("data-testid"))!.split("-year-")[1]);
    await page.getByTestId(year < first ? `${testId}-prev` : `${testId}-next`).tap();
  }
  await yearButton.tap();
  await page.getByTestId(`${testId}-month-${month}`).tap();
  await page.getByTestId(`${testId}-day-${date}`).tap();
  await expect(page.getByTestId(`${testId}-sheet`)).toHaveCount(0);
}

/** A held finger on `testId` (700 ms): CDP touch in Chromium, touch pointer events in WebKit. */
export async function longPress(page: Page, testId: string) {
  const box = (await page.getByTestId(testId).boundingBox())!;
  const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  const cdp = page.context().browser()?.browserType().name() === "chromium" ? await page.context().newCDPSession(page) : null;
  if (cdp) {
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [at] });
    await page.waitForTimeout(700);
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    return;
  }
  // WebKit: pointer events with a touch pointer type, as a held finger sends them.
  await page.getByTestId(testId).evaluate(async (el, p) => {
    const init = { bubbles: true, cancelable: true, pointerType: "touch", isPrimary: true, pointerId: 7, clientX: p.x, clientY: p.y };
    el.dispatchEvent(new PointerEvent("pointerdown", init));
    await new Promise((r) => setTimeout(r, 700));
    el.dispatchEvent(new PointerEvent("pointerup", init));
    el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, clientX: p.x, clientY: p.y }));
  }, at);
}

/** Opens Home's shortcut editor as a phone does: a long press on the first shortcut. */
export async function openShortcutEditor(page: Page) {
  await longPress(page, "shortcut-receive");
  await page.getByTestId("shortcut-editor").waitFor();
}

/** A typical keyboard's height with its suggestion bar: iPhone SE 260, other iPhones 336, a 360-wide Android 300. */
export function keyboardHeight(os: "ios" | "android", screenHeight: number) {
  return os === "android" ? 300 : screenHeight <= 667 ? 260 : 336;
}

/** Opens (`px` > 0) or closes the simulated software keyboard as the app's shells do: both end the
 * page at the keyboard (Android resizes the window; iOS's DevicePlugin.swift pins the web view to the
 * keyboard's top and marks <html data-keyboard>, which can reach the page before the resize), and
 * the home indicator's margin is the keyboard's while it is up (`--native-safe-bottom` 0). */
export async function raiseKeyboard(page: Page, os: "ios" | "android", px: number, full: { width: number; height: number }) {
  const up = px > 0;
  await page.evaluate(
    ({ up, ios }) => {
      const root = document.documentElement;
      const w = window as { __dwSafeBottom?: string };
      if (up) {
        w.__dwSafeBottom ??= root.style.getPropertyValue("--native-safe-bottom");
        root.style.setProperty("--native-safe-bottom", "0px");
        if (ios) root.setAttribute("data-keyboard", "");
      } else if (ios) root.removeAttribute("data-keyboard");
    },
    { up, ios: os === "ios" },
  );
  await page.setViewportSize({ width: full.width, height: full.height - px });
  if (!up)
    await page.evaluate(() => {
      const w = window as { __dwSafeBottom?: string };
      if (w.__dwSafeBottom) document.documentElement.style.setProperty("--native-safe-bottom", w.__dwSafeBottom);
      else document.documentElement.style.removeProperty("--native-safe-bottom");
      delete w.__dwSafeBottom;
    });
  // A loaded WebKit takes the new size a while after setViewportSize returns: wait until the page has it
  // and has drawn two frames with it, so what follows reads what the page painted.
  const height = full.height - px;
  await page.waitForFunction((height) => window.innerHeight === height, height, { timeout: 5_000 }).catch((e: unknown) => {
    throw new Error(`raiseKeyboard: the page never took the height ${height} (innerHeight stayed elsewhere for 5 s)`, { cause: e });
  });
  await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
  await page.waitForTimeout(150);
}

/** Records, just before each paint, the top of the element `testId` (null while it is not drawn): a
 * marker resized in every animation frame wakes a ResizeObserver, whose callback runs after that frame's
 * animation callbacks and layout, so each read is what the frame paints. `stopPaintedTops` ends it. */
export async function startPaintedTops(page: Page, testId: string) {
  await page.evaluate((testId) => {
    const w = window as unknown as { __painted: (number | null)[]; __paintedRun: boolean };
    w.__painted = [];
    w.__paintedRun = true;
    const marker = document.createElement("div");
    marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
    document.body.appendChild(marker);
    new ResizeObserver(() => {
      if (!w.__paintedRun) return;
      const el = document.querySelector(`[data-testid="${testId}"]`);
      w.__painted.push(el && el.getClientRects().length ? Math.round(el.getBoundingClientRect().top) : null);
    }).observe(marker);
    let flip = false;
    const tick = () => {
      if (!w.__paintedRun) return marker.remove();
      flip = !flip;
      marker.style.width = flip ? "2px" : "1px";
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, testId);
}

/** The tops `startPaintedTops` recorded, one a painted frame. */
export async function stopPaintedTops(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __painted: (number | null)[]; __paintedRun: boolean };
    w.__paintedRun = false;
    return w.__painted;
  });
}

/** The wallet's keys are not on this phone, as after a start over. */
export const keysGone = (page: Page) =>
  page.evaluate(() => {
    const { world: w, emit } = window.__dwFixture!;
    const { summary } = w.wallets[0];
    Object.assign(summary, { watchOnly: true, hasMnemonic: false });
    emit({ kind: "walletLoadChanged", network: w.launch.network.dirName, walletId: summary.walletId, loaded: true });
  });
