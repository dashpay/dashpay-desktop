import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import type { SyncStatus, ToolsTab } from "../src/api/generated/types";
import { motion } from "../src/styles/tokens.generated";

export type Theme = "light" | "dark";
export const THEMES: Theme[] = ["light", "dark"];
/**
 * Functional flows are appearance-independent. Keep their matrix small and let
 * the dedicated accessibility, layout, and screenshot suites exercise both
 * themes.
 */
export const FUNCTIONAL_THEMES: Theme[] = ["light"];
export const SCREENS = ["overview", "transactions", "txDetail", "unlock"] as const;
export type Screen = (typeof SCREENS)[number];

export async function lockEnrolled(page: Page, legacy = false) {
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate((old) => {
    const world = window.__dwFixture!.world;
    world.deviceProvider = "Touch ID";
    world.lastPassphraseAt = Math.floor(Date.now() / 1000);
    world.lock = { ...world.lock, quickUnlockEnrolled: true, legacyQuickUnlock: old };
  }, legacy);
  await page.getByTestId("toolbar-lock").click();
  await page.getByTestId("lock-field").waitFor();
}

/** Opens the fixture app's `funded` wallet and shows `screen`. */
export async function show(page: Page, screen: Screen, theme: Theme) {
  await page.goto(fixtureUrl("funded", theme));
  await page.getByTestId("hero").waitFor();
  if (screen === "transactions" || screen === "txDetail") {
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
  }
  if (screen === "txDetail") {
    await page.locator("[data-txid]").first().click();
    await page.getByTestId("tx-detail-facts").waitFor();
  }
  if (screen === "unlock") {
    await page.getByTestId("toolbar-lock").click();
    await page.getByTestId("lock-screen").waitFor();
  }
  await fontsReady(page);
}

/** Pauses the page's clock 100 ms past its own time. A loaded page can take longer than that to take the call, its
 * clock already past the point ("Cannot fast-forward to the past"): then 100 ms past its time again. */
export async function pauseSoon(page: Page) {
  for (let attempt = 1; ; attempt++) {
    try {
      return await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 100);
    } catch (e) {
      if (attempt >= 5 || !String(e).includes("fast-forward to the past")) throw e;
    }
  }
}

/** The fixture build's URL for a scenario (src/fixture/index.ts `fixtureOptionsFromUrl`). */
export function fixtureUrl(scenario: string, theme: Theme, extra = ""): string {
  return `/?scenario=${scenario}&theme=${theme}${extra}`;
}

/** Spend & buy with a gift card provider on: a mainnet window (`EXPLORE_NETWORK` in the fixture URL)
 * with PiggyCards turned on in Settings, open at Stores' controls. */
export const EXPLORE_NETWORK = "&network=mainnet";
export async function openExplore(page: Page) {
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("page-explore").getByTestId("explore-scope")).toBeVisible();
}

/** Fills a search field and waits until the field holds the text, refilling if a remount of the
 * screen under it dropped the value (WebKit under load). */
export async function fillSearch(field: Locator, text: string) {
  await field.fill(text);
  await expect
    .poll(async () => {
      const value = await field.inputValue().catch(() => "");
      if (value !== text) await field.fill(text).catch(() => undefined);
      return field.inputValue().catch(() => "");
    })
    .toBe(text);
}

/** Picks Swap's coin (its row's test id) from the list its "You get" or "Pay with" row opens. */
export async function chooseCoin(page: Page, coin: string | RegExp, search?: string) {
  await page.getByTestId("dex-asset-fold").click();
  const list = page.getByTestId("dex-asset-popover");
  await expect(list).toBeVisible();
  if (search) await fillSearch(page.getByLabel("Search coins"), search);
  await list.getByTestId(coin).first().click();
  await expect(list).toHaveCount(0);
}

/** Collects the page's uncaught errors; the returned list fills as they happen. */
export function trackPageErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

/** Waits for web fonts, so text metrics and screenshots are final. */
export async function fontsReady(page: Page) {
  await page.evaluate(() => document.fonts.ready);
}

const repo = resolve(import.meta.dirname, "../../..");

/** Writes into docs/screenshots/gate when DW_WRITE_SCREENSHOTS=1, else into the test output. */
export function artifactPath(info: TestInfo, name: string): string {
  if (process.env.DW_WRITE_SCREENSHOTS === "1") {
    const p = resolve(repo, "docs/screenshots/gate", `playwright-${info.project.name}`, name);
    mkdirSync(dirname(p), { recursive: true });
    return p;
  }
  return info.outputPath(name);
}

export function writeJson(path: string, value: unknown) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(value, null, 2));
}

/** A focused control's own opacity and ring: a ring that dims with the control is hard to see. */
export const focusRing = (control: Locator) =>
  control.evaluate((el) => ({ opacity: Number(getComputedStyle(el).opacity), focusVisible: el.matches(":focus-visible"), outline: getComputedStyle(el).outlineStyle }));

/** Whether `button` is there and enabled right now. A bare `isEnabled()` waits for a button that has
 * just gone (a step its biometric answered), past the poll that asked. */
export async function enabledNow(button: Locator): Promise<boolean> {
  return button.isEnabled({ timeout: 250 }).catch(() => false);
}

/** Waits until a review's confirming action has armed (`DashButton`'s `arm`, QT-059): a key press on
 * it does nothing before then. A tap or click waits for it by itself (it is `aria-disabled`). */
export async function armed(action: Locator) {
  await expect(action).not.toHaveAttribute("data-arming");
}

/** Runs `bring` (the press that brings a review up), then presses the action `testId` the moment it
 * shows, as the second tap of a double tap would, forced past its arm; how long after it showed. */
export async function pressAsItShows(page: Page, testId: string, bring: () => Promise<void>, press: (action: Locator) => Promise<void>): Promise<number> {
  await page.evaluate((id) => {
    const w = window as unknown as { __shownAt: number | null };
    w.__shownAt = null;
    new MutationObserver((_, o) => {
      if (!document.querySelector(`[data-testid="${id}"]`)) return;
      w.__shownAt = performance.now();
      o.disconnect();
    }).observe(document.body, { childList: true, subtree: true });
  }, testId);
  await bring();
  const action = page.getByTestId(testId);
  await action.waitFor();
  await press(action);
  return page.evaluate(() => performance.now() - (window as unknown as { __shownAt: number }).__shownAt);
}

/** What asks for the grant: an action (pressed once it has armed: tapped on a touch screen, else
 * clicked), or the press itself (a key, a form's Enter); `"pending"`: the request a test has just
 * looked at, already asked and waiting (a computer's step stays until answered). */
export type GrantPress = Locator | (() => Promise<unknown>) | "pending";

type GrantState = { asked: number; settled: number; device: boolean; pad: boolean; field: boolean };

/** The fixture's grant counts and the credential step waiting for an answer, read at one moment. */
const grantState = (page: Page): Promise<GrantState> =>
  page.evaluate(() => {
    const { asked, settled } = window.__dwFixture!.grants();
    const usable = (sel: string) => {
      const el = document.querySelector<HTMLElement>(sel);
      return !!el && el.getClientRects().length > 0 && !el.closest("[inert]") && !(el as HTMLButtonElement).disabled && el.getAttribute("aria-disabled") !== "true";
    };
    return {
      asked,
      settled,
      device: usable('[data-testid="grant-sheet-device"]') || usable('[data-testid="grant-sheet-biometric"]'),
      pad: usable('[data-testid="grant-sheet-pin-key-1"]'),
      field: usable('[data-testid="grant-sheet"] input[type=password]'),
    };
  });

/** Presses `press` and sees the grant it asks for through: answers the credential step if one waits
 * (the device or biometric button once, else the fixture PIN, else `passphrase`) and returns when
 * every request since the press has ended. It never needs to see the step: a phone's automatic
 * prompt may end it before anything here looks. */
export async function authorize(page: Page, press: GrantPress, opts: string | { passphrase?: string; or?: Locator } = {}) {
  const { passphrase = "demo", or } = typeof opts === "string" ? { passphrase: opts } : opts;
  let from: number;
  if (press === "pending") {
    await expect.poll(async () => { const s = await grantState(page); return s.asked > s.settled; }, { timeout: 20_000 }).toBe(true);
    from = (await grantState(page)).asked - 1;
  } else {
    from = (await grantState(page)).asked;
    if (typeof press === "function") await press();
    else {
      await armed(press);
      if (await page.evaluate(() => navigator.maxTouchPoints > 0)) await press.tap();
      else await press.click();
    }
    if (!or)
      await expect
        .poll(async () => (await grantState(page)).asked > from, { timeout: 20_000, message: "the press asked for no grant (nothing reached GrantModel.obtain)" })
        .toBe(true);
  }
  let usedDevice = false;
  for (;;) {
    const s = await grantState(page);
    if ((s.asked > from || (or && (await or.isVisible()))) && s.settled >= s.asked) return;
    const act = s.device && !usedDevice ? "device" : s.pad ? "pad" : s.field ? "field" : "none";
    if (act === "device") {
      usedDevice = true;
      await page.getByTestId("grant-sheet-device").or(page.getByTestId("grant-sheet-biometric")).click({ timeout: 2_000 }).catch(() => undefined);
    } else if (act === "pad") {
      for (const d of FIXTURE_PIN) await page.getByTestId(`grant-sheet-pin-key-${d}`).click({ timeout: 2_000 }).catch(() => undefined);
    } else if (act === "field") {
      const field = page.getByTestId("grant-sheet").locator("input[type=password]");
      await field.fill(passphrase, { timeout: 2_000 }).catch(() => undefined);
      await field.press("Enter", { timeout: 2_000 }).catch(() => undefined);
    }
    // Then wait for the next change: an answer taken, a request ended, a step shown (or `or`).
    await expect.poll(async () => JSON.stringify(await grantState(page)) !== JSON.stringify(s) || (!!or && s.asked === s.settled && (await or.isVisible())), { timeout: 20_000, intervals: [25, 50, 100] }).toBe(true);
  }
}

const FIXTURE_PIN = "123456";

/** Switches the active wallet through the header wallet switcher menu. */
export async function selectWallet(page: Page, target: { label?: string; id?: string; index?: number }) {
  const trigger = page.getByTestId("toolbar-wallet-picker");
  await trigger.click();
  const menu = page.getByTestId("toolbar-wallet-menu");
  await menu.waitFor();
  if (target.id !== undefined) {
    await menu.locator(`[role="menuitemradio"][data-wallet-id="${target.id}"]`).click();
  } else if (target.label !== undefined) {
    await menu.getByRole("menuitemradio", { name: target.label }).click();
  } else if (target.index !== undefined) {
    await menu.getByRole("menuitemradio").nth(target.index).click();
  }
}

/** Opens My Profile via the header wallet switcher menu. */
export async function openProfileFromHeader(page: Page) {
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-menu-profile").click();
}

/** Opens a Tools tab as the menu does. The command focuses the page's heading on the next frame;
 * under load that frame came after the tab showed and took the focus from a fill in progress,
 * which then typed nowhere (U-05 D25). So the focus is let go first and the heading's is waited for. */
export async function openToolsTab(page: Page, tab: ToolsTab) {
  await page.evaluate((t) => {
    (document.activeElement as HTMLElement | null)?.blur();
    window.__dwFixture!.shellCommand({ kind: "tools", tab: t });
  }, tab);
  await expect(page.getByTestId(`tools-tabs-${tab}`)).toHaveAttribute("aria-selected", "true");
  await page.waitForFunction(() => {
    const main = document.querySelector<HTMLElement>(".app-pages main");
    return document.activeElement !== null && document.activeElement === (main?.querySelector("h1") ?? main);
  });
}

/** Frames that come late, on demand: once `late(true)` runs, each `requestAnimationFrame`
 * callback waits `ms` first, as WebKit's frames do under load (BL-165). `settled()` switches it
 * off and waits until none is pending (a late frame may ask for another: that one is not late);
 * `window.__lateRan` counts the late callbacks run so far. Install before the page loads. */
export async function lateFrames(page: Page, ms = 500) {
  await page.addInitScript((ms) => {
    const w = window as unknown as { __late: boolean; __latePending: number; __lateRan: number };
    const raf = window.requestAnimationFrame.bind(window);
    w.__late = false;
    w.__latePending = 0;
    w.__lateRan = 0;
    window.requestAnimationFrame = (f) => {
      if (!w.__late) return raf(f);
      w.__latePending += 1;
      window.setTimeout(() => raf((t) => (w.__latePending -= 1, (w.__lateRan += 1), f(t))), ms);
      return 0;
    };
  }, ms);
  return {
    late: (on: boolean) => page.evaluate((on) => void ((window as unknown as { __late: boolean }).__late = on), on),
    settled: async () => {
      await page.evaluate(() => void ((window as unknown as { __late: boolean }).__late = false));
      await expect.poll(() => page.evaluate(() => (window as unknown as { __latePending: number }).__latePending)).toBe(0);
    },
  };
}

export type TransferRoute = "coreToShielded" | "coreToPlatform" | "coreToMixing" | "shieldedToCore" | "shieldedToPlatform" | "platformToCore" | "platformToShielded";

/** Opens `row`'s list and picks `option`. The row is brought into view a frame before the press: pressed in the frame that
 * scrolls it, as a script can and a finger can't, its list would close on that scroll. */
async function pickFrom(page: Page, row: string, option: string) {
  const choice = page.getByTestId(option);
  if (!(await choice.isVisible())) {
    await page.getByTestId(row).scrollIntoViewIfNeeded();
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    await page.getByTestId(row).click();
  }
  await choice.click();
}

/** The main wallet's CoinJoin account holds one coin of `duffs` and nothing else, as the collateral mixing leaves. */
export const oneCoinJoinCoin = (page: Page, duffs: number) => coinJoinCoins(page, duffs, 1);

/** Everything in CoinJoin is `count` coins of `duffs`. */
export async function coinJoinCoins(page: Page, duffs: number, count: number) {
  await page.evaluate(([duffs, count]) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const mixed = w.coins.filter((c) => c.coinjoinRounds !== null);
    const coins = Array.from({ length: count }, (_, i) => ({ ...mixed[0], outpoint: { ...mixed[0].outpoint, vout: mixed[0].outpoint.vout + i }, amount: duffs, coinjoinDenominated: false, coinjoinRounds: 0 }));
    w.coins = [...w.coins.filter((c) => c.coinjoinRounds === null), ...coins];
    f.emit({ kind: "balances", walletId: w.summary.walletId, network: f.world.launch.network.dirName, balances: w.summary.balances! });
    f.emit({ kind: "coinJoin", walletId: w.summary.walletId, network: f.world.launch.network.dirName });
  }, [duffs, count] as const);
}

/** Home's Transfer shortcut, choosing the requested source and destination pools. */
export async function openTransfer(page: Page, route: TransferRoute) {
  const body = page.getByTestId("transfer-body");
  let presses = 0;
  await expect(async () => {
    if (!(await body.isVisible())) {
      await page.getByTestId("shortcut-transfer").click({ timeout: 2_000 });
      if (++presses > 1) console.log(`Transfer's shortcut needed press ${presses}`);
    }
    await body.waitFor({ timeout: 2_000 });
  }).toPass({ timeout: 15_000 });
  if (route === "platformToCore" || route === "platformToShielded" || route === "shieldedToCore" || route === "shieldedToPlatform") {
    const pool = route === "platformToCore" || route === "platformToShielded" ? "platform" : "shielded";
    await pickFrom(page, "transfer-from", `transfer-picker-${pool}`);
    if ((await body.getAttribute("data-route")) !== route)
      await pickFrom(page, "transfer-to", route === "shieldedToPlatform" ? "transfer-picker-platform" : route === "platformToShielded" ? "transfer-picker-shielded" : "transfer-picker-core");
  } else if ((await body.getAttribute("data-route")) !== route) {
    await pickFrom(page, "transfer-to", route === "coreToShielded" ? "transfer-picker-shielded" : route === "coreToMixing" ? "transfer-picker-mixing" : "transfer-picker-platform");
  }
  await expect(body).toHaveAttribute("data-route", route);
}

/** Whether Transfer offers `pool` as the source (an empty pool is not offered); the sheet closes again. */
export async function transferSourceOffered(page: Page, pool: "shielded" | "platform"): Promise<boolean> {
  await page.getByTestId("shortcut-transfer").click();
  await page.getByTestId("transfer-body").waitFor();
  await page.getByTestId("transfer-from").click();
  // A window's list disables the item; a phone's Dropdown sets aria-disabled: isEnabled reads both.
  const offered = await page.getByTestId(`transfer-picker-${pool}`).isEnabled();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-picker")).toHaveCount(0);
  await page.getByTestId("transfer-cancel").click();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  return offered;
}

/** Transfer does not offer `pool` as the source: it has nothing to move. Its From row is shown,
 * not chosen, and the swap does not make it the source either. */
export async function transferSourceNotOffered(page: Page, pool: "shielded" | "platform") {
  await page.getByTestId("shortcut-transfer").click();
  await page.getByTestId("transfer-body").waitFor();
  await page.getByTestId("transfer-from").click();
  await expect(page.getByTestId(`transfer-picker-${pool}`)).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-picker")).toHaveCount(0);
  await expect(page.getByTestId("transfer-from")).not.toHaveAttribute("data-pool", pool);
  if ((await page.getByTestId("transfer-to").getAttribute("data-pool")) === pool) await expect(page.getByTestId("transfer-swap")).toBeDisabled();
}

/** Platform → Dash wallet through Transfer, at the move's own confirmation. */
export async function moveFromPlatform(page: Page) {
  await openTransfer(page, "platformToCore");
  await page.getByTestId("transfer-continue").click();
  await expect(page.getByTestId("platform-move-body")).toBeVisible();
}

/** What Transfer from Platform says while it can't move (Continue waits); the sheet is closed after. */
export async function platformMoveWhy(page: Page): Promise<string | null> {
  if (!(await transferSourceOffered(page, "platform"))) return null;
  await openTransfer(page, "platformToCore");
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  const why = await page.getByTestId("transfer-unavailable").textContent();
  await page.getByTestId("transfer-cancel").click();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  return why;
}

export async function makeWalletWatchOnly(page: Page) {
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    wallet.summary = { ...wallet.summary, watchOnly: true };
    fixture.emit({ kind: "walletLoadChanged", network: fixture.world.launch.network.dirName, walletId: wallet.summary.walletId, loaded: true });
  });
}

/** A window's payment review: opens its Details, which hold how the fee was set, the coins and Create unsigned. */
export async function openConfirmDetails(page: Page) {
  await page.getByTestId("pay-confirm-details").click();
  const details = page.getByTestId("pay-confirm-details-sheet");
  await expect(details).toBeVisible();
  return details;
}

/** Create unsigned from the review of a payment the wallet can send. */
export async function createUnsignedFromDetails(page: Page) {
  await (await openConfirmDetails(page)).getByTestId("pay-confirm-unsigned").click();
  await expect(page.getByTestId("pay-confirm-details-sheet")).toHaveCount(0);
}

/** The review offers no Create unsigned, in its Details neither. */
export async function expectNoCreateUnsigned(page: Page) {
  const details = await openConfirmDetails(page);
  await expect(details.getByTestId("pay-confirm-fee-mode")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-unsigned")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(details).toHaveCount(0);
}

export async function expectWatchOnlyPayment(page: Page) {
  const sheet = page.getByTestId("pay-confirm");
  const note = "This watch-only wallet cannot sign payments.";
  await expect(sheet.getByTestId("pay-confirm-send")).toBeVisible();
  await expect(sheet.getByTestId("pay-confirm-watch-only-status")).toHaveText("");
  await makeWalletWatchOnly(page);
  await expect(sheet.getByTestId("pay-confirm-watch-only")).toHaveText(note);
  await expect(sheet.getByTestId("pay-confirm-watch-only-status")).toHaveText(note);
  await expect(sheet.getByTestId("pay-confirm-total")).toBeVisible();
  await expect(sheet.getByTestId("pay-confirm-send")).toHaveCount(0);
  await expect(sheet.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
  await expectNoCreateUnsigned(page);
  await sheet.getByTestId("pay-confirm-cancel").click();
  await expect(sheet).toHaveCount(0);
}

/** The sheet is drawn where it stays. WebKit, when busy, can end its slide by the clock and draw it part way a moment
 * longer: it looks still, and a press begun there ends on another row as it jumps to its place, so nothing is clicked. */
const inPlace = (sheet: Locator) =>
  expect.poll(() => sheet.evaluate((el) => {
    const at = getComputedStyle(el).transform;
    return at === "none" || Math.abs(new DOMMatrixReadOnly(at).m42) < 0.5;
  })).toBe(true);

/** On Send, for a test about the Dash wallet's payment: picks the Dash wallet where the form is left to the wallet's own
 * choice, which is Shielded first. A balance the test picked itself, or a form with none to pick, stays as it is. */
export async function sendFromDash(page: Page) {
  await page.getByTestId("pay-amount").waitFor();
  const from = page.getByTestId("pay-from");
  if ((await from.count()) === 0 || (await from.getAttribute("data-source")) !== "auto") return;
  const fold = page.getByTestId("pay-from-fold");
  const folded = (await fold.count()) > 0;
  // A tap that puts the keypad away can miss the row, which moves with it.
  if (folded) await expect(async () => {
    if ((await page.getByTestId("pay-from-fold-sheet").count()) === 0) await fold.click();
    await expect(page.getByTestId("pay-from-core")).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 15_000 });
  if (folded) await inPlace(page.getByTestId("pay-from-fold-sheet"));
  await page.getByTestId("pay-from-core").click();
  await expect(from).toHaveAttribute("data-source", "core");
  if (folded) await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
}

/** Pay: opens one of the form's folded sections, "Add note" (`pay-add-note`) or "Advanced"
 * (`pay-more-options`), by its button in the options row, unless it is already open. */
export async function openPaySection(page: Page, section: "pay-add-note" | "pay-more-options") {
  const toggle = page.getByTestId(`${section}-toggle`);
  await toggle.waitFor();
  if ((await toggle.getAttribute("aria-expanded")) !== "true") await toggle.click();
  await expect(page.getByTestId(section)).toBeVisible();
}

/** The page shell's checks: a narrow (the smallest window), the default and a wide window. */
export const SHELL_WIDTHS = { narrow: { width: 920, height: 600 }, default: { width: 1280, height: 820 }, wide: { width: 1920, height: 1080 } } as const;

/** A balance row's pending caption (a transfer on its way to it). */
export const pendingCaption = (page: Page, pool: "shielded" | "platform") => page.getByTestId(`breakdown-${pool}`).locator(".breakdown-subtitle");

/** Opens a balance's sheet and taps the Finish of the transfer on its way that only the user can finish. */
export async function finishFromBalance(page: Page, pool: "shielded" | "platform") {
  await page.getByTestId(`breakdown-${pool}`).click();
  await page.getByTestId("balance-info-sheet").getByTestId("pending-finish").click();
}

/** In the page: the Dash a payment moved first is in, and the payment itself is still to be sent. */
export function dashArrived() {
  const { world, emit } = window.__dwFixture!;
  const { walletId } = world.wallets[0].summary;
  const routes = world.sendRoutes![walletId];
  routes[0] = { ...routes[0], state: { kind: "ready" }, arrivedDuffs: routes[0].step1ExpectedDuffs };
  emit({ kind: "historyChanged", network: world.launch.network.dirName, walletId, txids: [] });
}

/** The map's tile host, stubbed: a style with only a land-coloured background, so a run never
 * depends on live tiles. `DW_LIVE_TILES=1` lets screenshot runs load the real ones. */
export async function stubMapTiles(page: Page) {
  if (process.env.DW_LIVE_TILES === "1") return;
  await page.route("https://tiles.openfreemap.org/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.startsWith("/styles/"))
      return route.fulfill({
        contentType: "application/json",
        // A blank style in the theme's tone that still carries the map's credit.
        body: JSON.stringify({
          version: 8,
          sources: { credit: { type: "geojson", data: { type: "FeatureCollection", features: [] }, attribution: "OpenFreeMap © OpenStreetMap" } },
          layers: [
            { id: "land", type: "background", paint: { "background-color": path.includes("dark") ? "#1f2326" : "#e6ebe4" } },
            { id: "credit", type: "circle", source: "credit" },
          ],
        }),
      });
    return route.fulfill({ status: 404, body: "" });
  });
}

/** Every character of `row`'s value drawn: no one-line elided form (AddressLine), nothing clipped,
 * and (when given) the text present whole. */
export async function expectWhole(row: Locator, text?: string) {
  if (text !== undefined) await expect(row).toContainText(text);
  await expect(row.locator(".address-line")).toHaveCount(0);
  const clipped = await row.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const all = [el, ...Array.from(el.querySelectorAll<HTMLElement>("*"))];
    // Cut by its own box, or drawn past the row's edges (text that overflows visibly).
    const cut = all.filter((e) => e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).overflowX !== "visible");
    const past = all.filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && (r.right > box.right + 1 || r.left < box.left - 1); });
    return [...cut, ...past].map((e) => e.className || e.tagName);
  });
  expect(clipped).toEqual([]);
}

/** Where a notice row's buttons sit against its words as drawn: every line of its text (each text
 * node's own boxes, cut to the boxes that clip them) any button overlaps, its focus ring included while
 * it shows one, and how far each button's vertical centre is from the row's. */
export const buttonsOverText = (row: Locator, text: string, buttons: string) =>
  row.evaluate(
    (el, [textSel, buttonSel]) => {
      type Box = { left: number; top: number; right: number; bottom: number };
      const meet = (a: Box, b: Box): Box => ({ left: Math.max(a.left, b.left), top: Math.max(a.top, b.top), right: Math.min(a.right, b.right), bottom: Math.min(a.bottom, b.bottom) });
      const drawn = (b: Box) => b.right - b.left >= 2 && b.bottom - b.top >= 2;
      const clipOf = (from: Element): Box => {
        let box: Box = { left: -Infinity, top: -Infinity, right: Infinity, bottom: Infinity };
        for (let at: Element | null = from; at && at !== el; at = at.parentElement) {
          const s = getComputedStyle(at);
          if (s.overflowX !== "visible" || s.overflowY !== "visible") box = meet(box, at.getBoundingClientRect());
        }
        return box;
      };
      const words: (Box & { text: string })[] = [];
      for (const root of el.querySelectorAll(textSel)) {
        const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        for (let n = walk.nextNode(); n; n = walk.nextNode()) {
          if (!n.textContent?.trim()) continue;
          const range = document.createRange();
          range.selectNodeContents(n);
          const clip = clipOf(n.parentElement!);
          for (const r of range.getClientRects()) {
            const b = meet(r, clip);
            if (drawn(b)) words.push({ ...b, text: n.textContent.trim() });
          }
        }
      }
      const row = el.getBoundingClientRect();
      const centre = (b: Box) => (b.top + b.bottom) / 2;
      return [...el.querySelectorAll(buttonSel)].map((button) => {
        const b = button.getBoundingClientRect();
        const s = getComputedStyle(button);
        const ring = button.matches(":focus-visible") && s.outlineStyle !== "none" ? Number.parseFloat(s.outlineOffset) + Number.parseFloat(s.outlineWidth) : 0;
        const drawnBox = { left: b.left - ring, top: b.top - ring, right: b.right + ring, bottom: b.bottom + ring };
        const over = words.filter((w) => {
          const m = meet(w, drawnBox);
          return m.right - m.left > 0.5 && m.bottom - m.top > 0.5;
        }).map((w) => w.text);
        return { button: (button as HTMLElement).dataset.testid ?? button.className, over, ring, box: { top: b.top, bottom: b.bottom, left: b.left, right: b.right }, offCentre: Math.abs(centre(b) - centre(row)) };
      });
    },
    [text, buttons] as const,
  );

/** The web view says the network is gone, or back. Not Playwright's `setOffline`: that also cuts the page off
 * from its own files, which the app carries with it. */
export async function network(page: Page, online: boolean) {
  await page.evaluate((on) => {
    Object.defineProperty(navigator, "onLine", { configurable: true, get: () => on });
    window.dispatchEvent(new Event(on ? "online" : "offline"));
  }, online);
}

/** What sync says from now on, with `change` in it. */
export async function syncReading(page: Page, change: Partial<SyncStatus> = {}) {
  return page.evaluate((more) => {
    const { world, emit } = window.__dwFixture!;
    world.sync = { ...world.sync, ...more };
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
    return world.sync;
  }, change);
}

/** Keeps the next toast up until the page is left: it goes after 3 s, and a slow machine needs longer to look at it. Only
 * its timer is dropped, the first of that length from here on. */
export async function keepToast(page: Page) {
  await page.evaluate((shown) => {
    const own = window.setTimeout;
    const timeout = own.bind(window) as typeof own;
    window.setTimeout = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => {
      if (ms !== shown) return timeout(f, ms, ...rest);
      window.setTimeout = own;
      return 0;
    }) as typeof window.setTimeout;
  }, motion.toastDuration * 1000);
}

/** The first wallet keeps a payment request on a Platform address of the old types. */
export const savePlatformRequest = (page: Page, label: string | null = "Rent") =>
  page.evaluate((name) => {
    const { world } = window.__dwFixture!;
    const { receive } = world.wallets[0]!;
    receive.requests.unshift({ pool: "platform", includeUsername: false, id: receive.nextRequest++, createdAt: 1_790_000_000, address: world.pending.platform!.receive.address, amount: 25_000_000, label: name, message: "May", username: null, uri: `dash:${world.pending.platform!.receive.address}?amount=0.25${name ? `&label=${name}` : ""}&message=May` });
  }, label);

/** The network goes to protocol version 16 while the app is open, which has read the balance before: Platform pays no
 * address of the old types. `told`: the engine has proved it, and says so as it does (`ProtocolRuntime::record`). */
export const endOldAddresses = (page: Page, told = false) =>
  page.evaluate((says) => {
    const { world, emit } = window.__dwFixture!;
    world.pending.platform!.oldAddressesEnded = true;
    if (says) emit({ kind: "platform", network: world.launch.network.dirName, walletId: world.wallets[0]!.summary.walletId, change: { domain: "startup" } });
  }, told);
