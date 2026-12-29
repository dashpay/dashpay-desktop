import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { pressStart, seedExplainerDismissed, STATES } from "./coinjoin";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// U-06: the CoinJoin Home card, the CoinJoin page and Settings ▸ CoinJoin on the fixture backend
// (docs/design/U-06-coinjoin.md): every state, Start / Stop Mixing, the level, a lock while
// mixing, the settings form, and failures, in the light theme with 0 serious axe issues.

async function open(page: Page, scenario: string, theme: Theme = "light", extra = "") {
  await seedExplainerDismissed(page);
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

async function navigate(page: Page, route: "coinJoin" | "home" | "settings") {
  await page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
  // A menu or link focuses the page's title in the next frame (shellBridge `focusPage`); a fill
  // racing that frame loses its text when the title takes focus.
  await expect(page.getByTestId(`page-${route}`).locator("h1")).toBeFocused();
}

async function openPage(page: Page, scenario: string, theme: Theme = "light", extra = "") {
  const errors = await open(page, scenario, theme, extra);
  await navigate(page, "coinJoin");
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
  return errors;
}

async function openSettings(page: Page, scenario: string, theme: Theme = "light") {
  const errors = await open(page, scenario, theme);
  await navigate(page, "settings");
  await page.getByTestId("settings-tabs-coinjoin").click();
  await expect(page.getByTestId("settings-coinjoin")).toBeVisible();
  return errors;
}

/** Records every value the page gives the checkbox `testId` from now on, through the setter React
 * already wraps on it. The returned read waits until the settings were read again after the last
 * write, then one more task so that read's render has run (the query notifies on a timeout). The
 * fixture answers without a timer here (no `delay`), so once the read is called its answer and
 * that timeout are already queued. */
async function recordChecked(page: Page, testId: string) {
  const shown = await page.evaluateHandle((testId) => {
    const el = document.querySelector<HTMLInputElement>(`[data-testid="${testId}"]`)!;
    const { get, set } = Object.getOwnPropertyDescriptor(el, "checked") ?? Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "checked")!;
    const shown: boolean[] = [];
    Object.defineProperty(el, "checked", {
      configurable: true,
      get,
      set(v: boolean) {
        shown.push(v);
        set!.call(this, v);
      },
    });
    return shown;
  }, testId);
  return async () => {
    await expect
      .poll(() => page.evaluate(() => window.__dwFixture!.calls.lastIndexOf("coinjoin_settings") > window.__dwFixture!.calls.lastIndexOf("set_coinjoin_settings")))
      .toBe(true);
    return shown.evaluate(async (s) => {
      await new Promise((r) => setTimeout(r, 0));
      return s;
    });
  };
}

const status = (page: Page) => page.getByTestId("coinjoin-status");
const card = (page: Page) => page.getByTestId("coinjoin-card");
const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_mixing" || c === "stop_mixing"));

/** What the engine's refresher would do: the mixer moves on, and `coinJoin` says so. */
const mixerMoves = (page: Page, patch: Record<string, unknown>) =>
  page.evaluate(
    ({ walletId, patch }) => {
      const f = window.__dwFixture!;
      Object.assign(f.world.coinjoin.mixers[walletId], patch);
      f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId });
    },
    { walletId: FIXTURE_WALLET_ID, patch },
  );

/** A funding step: denominations made, the status left idle (D16). */
const FUNDING_STEP = { progress: { overallPercent: 4, denominatedPercent: 40, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 } };
/** Past D16's START_WINDOW_MS (20 s; src/coinjoin/model.ts, whose imports the e2e runner does not load). */
const PAST_START_WINDOW_MS = 21_000;

for (const theme of FUNCTIONAL_THEMES) {
  for (const [state, { scenario, extra, start, title, home }] of Object.entries(STATES)) {
    test(`U-06 ${state} ${theme}: page and Home card, 0 serious axe issues`, async ({ page }) => {
      // Pressing Start first adds a page visit to the two axe runs: 11–13 s alone, 25–27 s in six
      // WebKit workers at load 130, past 30 s once (D14).
      if (start) test.slow();
      const errors = await open(page, scenario, theme, extra);
      if (start) await pressStart(page);
      await expect(page.getByTestId("history-header")).toBeVisible();
      if (home) {
        await expect(card(page)).toHaveAttribute("data-state", state);
        // The card's heading also holds the Experimental label: the title is its button.
        await expect(card(page).getByTestId("coinjoin-card-open")).toHaveText(title);
        await fontsReady(page);
        expect(await seriousAxeViolations(page)).toEqual([]);
      } else await expect(card(page)).toHaveCount(0);
      await navigate(page, "coinJoin");
      await expect(status(page)).toHaveAttribute("data-state", state);
      await expect(page.getByTestId("coinjoin-status-title")).toHaveText(title);
      await fontsReady(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }

  test(`U-06 Settings ▸ CoinJoin and Session details ${theme}: 0 serious axe issues`, async ({ page }) => {
    const errors = await openPage(page, "coinjoin-mixing", theme);
    await page.getByTestId("coinjoin-details-open").click();
    await expect(page.getByTestId("coinjoin-sessions").locator("tbody tr")).toHaveCount(1);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await navigate(page, "settings");
    await page.getByTestId("settings-tabs-coinjoin").click();
    await expect(page.getByTestId("settings-coinjoin-mixing")).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("a watch-only wallet never prompts to enable CoinJoin", async ({ page }) => {
  await openPage(page, "watch-only");
  await expect(status(page)).toHaveAttribute("data-state", "watchOnly");
  await expect(page.getByTestId("coinjoin-action")).toHaveCount(0);
});

test("acceptance: mixing starts and stops from the page", async ({ page }) => {
  const errors = await openPage(page, "funded");
  await expect(status(page)).toHaveAttribute("data-state", "disabled");
  await page.getByTestId("coinjoin-action").click();
  const enabled = page.getByTestId("settings-coinjoin-enabled");
  await expect(enabled).not.toBeChecked();
  await enabled.check();
  await expect(enabled).toBeEnabled();
  expect(await calls(page)).toEqual([]);
  await navigate(page, "coinJoin");
  await expect(status(page)).toHaveAttribute("data-state", "off");
  await expect(page.getByTestId("coinjoin-action")).toHaveText("Start mixing");
  await page.getByTestId("coinjoin-action").click();
  await expect(status(page)).toHaveAttribute("data-state", "starting");
  await expect(page.getByTestId("coinjoin-action")).toHaveText("Stop mixing");
  // The first step makes denominations and leaves the status idle (then waits a block): it has
  // begun, so not Starting… any more (D16, review Sol r1 #1).
  await mixerMoves(page, FUNDING_STEP);
  await expect(status(page)).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-status-title")).toHaveText("Mixing");
  await expect(page.getByTestId("coinjoin-status-line")).toHaveCount(0);
  // Then the mixer joins a queue.
  await mixerMoves(page, { status: { kind: "waitingInQueue" }, progress: { overallPercent: 12.5, denominatedPercent: 40, partiallyMixedPercent: 10, mixedPercent: 5, averageRounds: 0.4 } });
  await expect(status(page)).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-status-percent")).toHaveText("4%");
  await expect(page.getByTestId("coinjoin-status-line")).toHaveText("Waiting for other people to mix with.");
  // Stop asks first (D8); Cancel keeps mixing.
  await page.getByTestId("coinjoin-action").click();
  await expect(page.getByTestId("coinjoin-stop-sheet")).toBeVisible();
  await page.getByTestId("coinjoin-stop-sheet").getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByTestId("coinjoin-stop-sheet")).toHaveCount(0);
  await expect(status(page)).toHaveAttribute("data-state", "mixing");
  await page.getByTestId("coinjoin-action").click();
  await page.getByTestId("coinjoin-stop-confirm").click();
  await expect(status(page)).toHaveAttribute("data-state", "off");
  // 0.1.x row 25: the user's own Stop reads "Mixing stopped", not "Not started".
  await expect(page.getByTestId("coinjoin-status-title")).toHaveText("Mixing stopped");
  await expect(page.getByTestId("coinjoin-status-line")).toHaveCount(0);
  await expect(page.getByTestId("coinjoin-action")).toHaveText("Start mixing");
  expect(await calls(page)).toEqual(["start_mixing", "stop_mixing"]);
  expect(await page.evaluate((w) => window.__dwFixture!.world.coinjoin.mixers[w].stopReason, FIXTURE_WALLET_ID)).toBe("userRequested");
  // A desktop's Stop leaves CoinJoin on (a phone's turns it off).
  expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.enabled)).toBe(true);
  expect(errors).toEqual([]);
});

test("D1: the Home card shows while mixing, opens the page, and stops with a confirmation", async ({ page }) => {
  await open(page, "coinjoin-mixing");
  await expect(card(page)).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-card-percent")).toHaveText("30%");
  await expect(page.getByTestId("coinjoin-card-mixed")).toContainText(" of ");
  await page.getByTestId("coinjoin-card-action").click();
  await page.getByTestId("coinjoin-stop-confirm").click();
  // A stop the user asked for is not news: the card goes.
  await expect(card(page)).toHaveCount(0);
  await open(page, "coinjoin-paused");
  await page.getByTestId("coinjoin-card-open").click();
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
  await expect(status(page)).toHaveAttribute("data-state", "paused");
  await expect(page.getByTestId("coinjoin-status-line")).toHaveText("Looking for a masternode to mix with…");
});

test("D3: a target lowered below the mixed balance shows the target as mixed (review Sol r1 #2)", async ({ page }) => {
  const errors = await openSettings(page, "coinjoin-finished");
  await page.getByTestId("settings-coinjoin-targetAmountDash").fill("2");
  await page.getByTestId("settings-coinjoin-save").click();
  await expect(page.getByTestId("settings-coinjoin-done")).toHaveText("Saved.");
  // All 30 DASH stay mixed; mixing aims for 2.
  await navigate(page, "home");
  await expect(page.getByTestId("coinjoin-card-percent")).toHaveText("100%");
  await expect(page.getByTestId("coinjoin-card-mixed")).toHaveText(/^2(\.0+)? tDASH of 2(\.0+)? tDASH$/);
  await navigate(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-status-mixed")).toHaveText(/^2(\.0+)? tDASH of 2(\.0+)? tDASH$/);
  expect(errors).toEqual([]);
});

test("D16: Stop and Start in a funding step's block: Starting… for a while, then Mixing, waiting (review Sol r2 #1)", async ({ page }) => {
  await page.clock.install();
  const errors = await openPage(page, "coinjoin-enabled");
  await page.getByTestId("coinjoin-action").click();
  await expect(status(page)).toHaveAttribute("data-state", "starting");
  await mixerMoves(page, FUNDING_STEP);
  await expect(status(page)).toHaveAttribute("data-state", "mixing");
  await page.getByTestId("coinjoin-action").click();
  await page.getByTestId("coinjoin-stop-confirm").click();
  await expect(status(page)).toHaveAttribute("data-state", "off");
  // Started again before a block: the engine waits for one, idle, and nothing moves.
  await page.getByTestId("coinjoin-action").click();
  await expect(status(page)).toHaveAttribute("data-state", "starting");
  await page.clock.runFor(PAST_START_WINDOW_MS);
  await expect(status(page)).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-status-title")).toHaveText("Mixing");
  await expect(page.getByTestId("coinjoin-status-line")).toHaveText("Waiting for the next mixing step");
  await navigate(page, "home");
  await expect(card(page)).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-card-line")).toHaveText("Waiting for the next mixing step");
  // The next step moves something: the line goes.
  await mixerMoves(page, { status: { kind: "waitingInQueue" } });
  await expect(page.getByTestId("coinjoin-card-line")).toHaveText("Waiting for other people to mix with.");
  expect(errors).toEqual([]);
});

test("D16: a balance read only after Start is not the mixer's step (review Sol r2 P3)", async ({ page }) => {
  await page.clock.install();
  const errors = await openPage(page, "coinjoin-enabled", "light", "&fail=balance:none");
  await expect(status(page)).toHaveAttribute("data-state", "off");
  await page.getByTestId("coinjoin-action").click();
  await expect(status(page)).toHaveAttribute("data-state", "starting");
  // The balance arrives late: Home shows it, and the card still says Starting….
  await page.evaluate((walletId) => {
    const f = window.__dwFixture!;
    f.fail("balance", null);
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId, balances: null });
  }, FIXTURE_WALLET_ID);
  await navigate(page, "home");
  await expect(page.getByTestId("hero-amount")).not.toHaveClass(/hero-unknown/);
  await expect(card(page)).toHaveAttribute("data-state", "starting");
  // Only the window ends it.
  await page.clock.runFor(PAST_START_WINDOW_MS);
  await expect(card(page)).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-card-line")).toHaveText("Waiting for the next mixing step");
  expect(errors).toEqual([]);
});

test("discreet mode masks mixed of total", async ({ page }) => {
  await open(page, "coinjoin-mixing");
  await expect(page.getByTestId("coinjoin-card-mixed")).toContainText("tDASH");
  await page.getByTestId("hero-amount").click();
  await expect(page.getByTestId("coinjoin-card-mixed")).not.toContainText(/\d/);
});

test("a lock while mixing stops it; mixing-only unlock lets it start again (S10, D6)", async ({ page }) => {
  const errors = await open(page, "coinjoin-mixing");
  await expect(card(page)).toHaveAttribute("data-state", "mixing");
  await page.getByTestId("toolbar-lock").click();
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-mixing-only").check();
  await page.getByTestId("lock-submit").click();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(card(page)).toHaveAttribute("data-state", "locked");
  await expect(page.getByTestId("coinjoin-card-line")).toHaveText("Mixing stopped because the wallet was locked.");
  // Dismiss hides this stop (D1).
  await page.getByTestId("coinjoin-card-dismiss").click();
  await expect(card(page)).toHaveCount(0);
  await navigate(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-lock-line")).toHaveText("Unlocked for mixing only.");
  await page.getByTestId("coinjoin-action").click();
  await expect(status(page)).toHaveAttribute("data-state", "starting");
  // Mixing again ends that dismissal, though Home did not see it run: the next lock is news again.
  await page.getByTestId("toolbar-lock").click();
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-mixing-only").check();
  await page.getByTestId("lock-submit").click();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await navigate(page, "home");
  await expect(card(page)).toHaveAttribute("data-state", "locked");
  expect(errors).toEqual([]);
});

test("auto lock while mixing locks for everything but mixing; the passphrase brings the wallet back still mixing", async ({ page }) => {
  await page.clock.install();
  const errors = await open(page, "coinjoin-mixing");
  await expect(card(page)).toHaveAttribute("data-state", "mixing");
  await navigate(page, "settings");
  await page.getByTestId("settings-tabs-security").click();
  await page.getByTestId("settings-auto-lock").selectOption("60");
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.settings.ui.autoLockSecs)).toBe(60);
  await page.clock.runFor(61_000);
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect(page.getByText("Locked automatically. Mixing continues.")).toBeVisible();
  await expect(page.getByTestId("lock-mixing-continues")).toHaveText("Mixing continues while locked.");
  const mixer = () => page.evaluate(() => Object.values(window.__dwFixture!.world.coinjoin.mixers).map((m) => m.state));
  expect(await mixer()).toEqual(["mixing"]);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-submit").click();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await navigate(page, "home");
  await expect(card(page)).toHaveAttribute("data-state", "mixing");
  // The Lock button still stops mixing and locks fully.
  await page.getByTestId("toolbar-lock").click();
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect(page.getByTestId("lock-mixing-continues")).toHaveCount(0);
  expect(await mixer()).toEqual(["idle"]);
  expect(errors).toEqual([]);
});

test("D9: a refused start says why and keeps the state", async ({ page }) => {
  await openPage(page, "coinjoin-enabled");
  // CoinJoin turned off behind the page's back: the engine refuses.
  await page.evaluate(() => void (window.__dwFixture!.world.coinjoin.settings.enabled = false));
  await page.getByTestId("coinjoin-action").click();
  await expect(page.getByTestId("coinjoin-problem")).toHaveText("CoinJoin is turned off in Settings ▸ CoinJoin.");
  // The status is read again: Open Settings now.
  await expect(status(page)).toHaveAttribute("data-state", "disabled");
  await page.getByTestId("coinjoin-action").click();
  await expect(page.getByTestId("settings-coinjoin")).toBeVisible();
  await expect(page.getByTestId("settings-coinjoin-enabled")).not.toBeChecked();
});

test("S12: too little to mix, Start is disabled", async ({ page }) => {
  await openPage(page, "coinjoin-empty");
  await expect(page.getByTestId("coinjoin-action")).toBeDisabled();
  await expect(page.getByTestId("coinjoin-status-line")).toHaveText("You need at least 0.00140001 tDASH to mix.");
});

test("D2: the level writes the network's rounds; another value is Custom", async ({ page }) => {
  await openPage(page, "coinjoin-enabled");
  const radio = (id: string) => page.getByTestId(`coinjoin-level-${id}`).locator("input");
  await expect(radio("intermediate")).toBeChecked();
  await page.getByTestId("coinjoin-level-advanced").click();
  await expect(radio("advanced")).toBeChecked();
  expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.rounds)).toBe(8);
  await expect(page.getByTestId("coinjoin-level-custom")).toHaveCount(0);
  await openPage(page, "coinjoin-custom");
  await expect(page.getByTestId("coinjoin-level-custom")).toContainText("Custom: 6 rounds");
  await expect(radio("intermediate")).not.toBeChecked();
  await expect(radio("advanced")).not.toBeChecked();
});

test("D11: Settings ▸ CoinJoin checks, saves and restores the network's options", async ({ page }) => {
  const errors = await openSettings(page, "coinjoin-mixing");
  const field = (f: string) => page.getByTestId(`settings-coinjoin-${f}`);
  const settings = () => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings);
  await expect(field("save")).toBeDisabled();
  await expect(field("maxSessions")).toBeDisabled();
  await field("rounds").fill("20");
  await field("save").click();
  await expect(page.getByTestId("settings-coinjoin-problem")).toHaveText("Mixing rounds must be a whole number from 2 to 16.");
  await expect(field("rounds")).toHaveAttribute("aria-invalid", "true");
  expect((await settings()).rounds).toBe(4);
  await field("rounds").fill("6");
  await field("targetAmountDash").fill("2,500");
  await field("save").click();
  await expect(page.getByTestId("settings-coinjoin-done")).toHaveText("Saved.");
  expect(await settings()).toMatchObject({ rounds: 6, targetAmountDash: 2500 });
  await expect(field("rounds")).toHaveValue("6");
  // The level shows the custom value.
  await navigate(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-level-custom")).toContainText("Custom: 6 rounds");
  // Turning CoinJoin off stops the mixing wallet. The box stays off while its write and the read
  // after it land: it once flipped back on for the frame before that read reached the form.
  await navigate(page, "settings");
  const shown = await recordChecked(page, "settings-coinjoin-enabled");
  await field("enabled").uncheck();
  await expect(field("enabled")).not.toBeChecked();
  expect(await page.evaluate((w) => window.__dwFixture!.world.coinjoin.mixers[w].stopReason, FIXTURE_WALLET_ID)).toBe("disabled");
  expect(await shown()).not.toContain(true);
  // Restore defaults from an enabled network.
  await field("enabled").check();
  await field("restore").click();
  await page.getByTestId("settings-coinjoin-restore-confirm").click();
  await expect(page.getByTestId("settings-coinjoin-done")).toHaveText("Saved.");
  expect(await settings()).toMatchObject({ enabled: false, rounds: 4, targetAmountDash: 1000 });
  await expect(field("enabled")).not.toBeChecked();
  expect(errors).toEqual([]);
});

test("restoring defaults warns and stops active mixing", async ({ page }) => {
  await openSettings(page, "coinjoin-mixing");
  await page.getByTestId("settings-coinjoin-restore").click();
  await expect(page.getByTestId("settings-coinjoin-restore-sheet")).toContainText("Mixing stops in every wallet on this network.");
  await page.getByTestId("settings-coinjoin-restore-confirm").click();
  await expect(page.getByTestId("settings-coinjoin-enabled")).not.toBeChecked();
  expect(await page.evaluate((w) => window.__dwFixture!.world.coinjoin.mixers[w], FIXTURE_WALLET_ID)).toMatchObject({ state: "idle", stopReason: "disabled" });
});

test("D11: the same value typed differently is nothing to save (review Sol r2 P3)", async ({ page }) => {
  const errors = await openSettings(page, "funded");
  const field = (f: string) => page.getByTestId(`settings-coinjoin-${f}`);
  const settings = () => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings);
  await field("rounds").fill("04");
  await field("targetAmountDash").fill("1,000");
  await expect(field("save")).toBeDisabled();
  await expect(field("revert")).toBeVisible();
  await field("rounds").fill("05");
  await expect(field("save")).toBeEnabled();
  await field("save").click();
  await expect(field("done")).toHaveText("Saved.");
  expect(await settings()).toMatchObject({ rounds: 5, targetAmountDash: 1000 });
  expect(errors).toEqual([]);
});

test("D11: Parallel sessions typed, then multi-session off: nothing to save (review Sol r1 #3)", async ({ page }) => {
  const errors = await openSettings(page, "funded");
  const field = (f: string) => page.getByTestId(`settings-coinjoin-${f}`);
  const settings = () => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings);
  await field("multisession").click();
  await expect(field("maxSessions")).toBeEnabled();
  await field("maxSessions").fill("6");
  await expect(field("save")).toBeEnabled();
  // A refused turn-off keeps multi-session on and what was typed.
  await page.evaluate(() => window.__dwFixture!.fail("set_coinjoin_settings", "none"));
  await field("multisession").click();
  await expect(page.getByTestId("settings-coinjoin-problem")).toBeVisible();
  await expect(field("multisession")).toBeChecked();
  await expect(field("maxSessions")).toHaveValue("6");
  await expect(field("save")).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.fail("set_coinjoin_settings", null));
  // Turning multi-session off drops what was typed: Save has nothing to write.
  await field("multisession").click();
  await expect(field("multisession")).not.toBeChecked();
  await expect(field("maxSessions")).toBeDisabled();
  await expect(field("maxSessions")).toHaveValue("4");
  await expect(field("save")).toBeDisabled();
  await expect(field("revert")).toHaveCount(0);
  // On again, a typed value saves.
  await field("multisession").click();
  await expect(field("maxSessions")).toBeEnabled();
  await expect(field("maxSessions")).toHaveValue("4");
  await field("maxSessions").fill("6");
  await field("save").click();
  await expect(field("done")).toHaveText("Saved.");
  expect(await settings()).toMatchObject({ multiSession: true, maxSessions: 6 });
  expect(errors).toEqual([]);
});

test("D11: the engine's refusal shows its message", async ({ page }) => {
  await openSettings(page, "funded");
  await page.evaluate(() => window.__dwFixture!.fail("set_coinjoin_settings", "none"));
  await page.getByTestId("settings-coinjoin-multisession").click();
  await expect(page.getByTestId("settings-coinjoin-problem")).toBeVisible();
  await expect(page.getByTestId("settings-coinjoin-multisession")).not.toBeChecked();
});

test("the first Start Mixing press explains CoinJoin and remembers dismissal after reload", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("coinjoin-enabled", "light"));
  await page.getByTestId("toolbar").waitFor();
  await navigate(page, "coinJoin");
  const start = page.getByTestId("coinjoin-action");
  const explainer = page.getByTestId("coinjoin-explainer");
  await expect(start).toBeEnabled();
  await expect(explainer).toHaveCount(0);
  await start.click();
  await expect(explainer).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_mixing"))).toEqual([]);
  await page.getByTestId("coinjoin-explainer-close").click();
  await expect(start).toBeFocused();
  await page.reload();
  await page.getByTestId("toolbar").waitFor();
  await navigate(page, "coinJoin");
  await start.click();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await expect(explainer).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("starting from the first-use explainer starts mixing once", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light"));
  await page.getByTestId("toolbar").waitFor();
  await navigate(page, "coinJoin");
  await page.getByTestId("coinjoin-action").click();
  await page.getByTestId("coinjoin-explainer-start").click();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  expect(await calls(page)).toEqual(["start_mixing"]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`mix an amount from the CoinJoin page ${theme}: the default target comes down to the amount, mixing starts, the form clears, Home shows Mixing`, async ({ page }) => {
    const errors = await open(page, "coinjoin-enabled", theme);
    expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.targetAmountDash)).toBe(1000);
    await navigate(page, "coinJoin");
    await expect(page.getByTestId("coinjoin-mix-amount")).toBeVisible();
    await page.getByTestId("mix-amount-amount").fill("3");
    await expect(page.getByTestId("mix-amount-line")).toContainText("Mixes until 3.00 tDASH is fully mixed.");
    await expect(page.getByTestId("mix-amount-line")).toContainText("Mixing may use up to");
    await page.getByTestId("mix-amount-start").click();
    await expect(page.getByTestId("mix-amount-line")).toContainText("Mixing started");
    expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.targetAmountDash)).toBe(3);
    expect(await calls(page)).toEqual(["start_mixing"]);
    await expect(page.getByTestId("mix-amount-amount")).toHaveValue("");
    // With the form empty again, its one button is the page's own: Stop mixing.
    await expect(page.getByTestId("mix-amount-start")).toHaveCount(0);
    await expect(page.getByTestId("coinjoin-action")).toHaveText("Stop mixing");
    await navigate(page, "home");
    await expect(page.getByTestId("breakdown-mixing")).toBeVisible();
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("the first mix-an-amount start explains CoinJoin, then starts from the explainer", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light"));
  await page.getByTestId("toolbar").waitFor();
  await navigate(page, "coinJoin");
  await page.getByTestId("mix-amount-amount").fill("3");
  await page.getByTestId("mix-amount-start").click();
  await expect(page.getByTestId("coinjoin-explainer")).toBeVisible();
  expect(await calls(page)).toEqual([]);
  await page.getByTestId("coinjoin-explainer-start").click();
  await expect(page.getByTestId("mix-amount-line")).toContainText("Mixing started");
  expect(await calls(page)).toEqual(["start_mixing"]);
  await page.getByTestId("mix-amount-amount").fill("1");
  await expect(page.getByTestId("mix-amount-line")).not.toContainText("Mixing started");
});

test("mix an amount says plainly what the mixer cannot take, and starts nothing", async ({ page }) => {
  const errors = await openPage(page, "coinjoin-enabled");
  await page.getByTestId("mix-amount-amount").fill("0.001");
  await expect(page.getByTestId("mix-amount-line")).toHaveText("Mix whole Dash, such as 2.00 tDASH.");
  await expect(page.getByTestId("mix-amount-start")).toBeDisabled();
  await page.getByTestId("mix-amount-amount").fill("1");
  await expect(page.getByTestId("mix-amount-line")).toHaveText("You need at least 2.00 tDASH to mix.");
  await expect(page.getByTestId("mix-amount-start")).toBeDisabled();
  await page.getByTestId("mix-amount-amount").fill("100000");
  await expect(page.getByTestId("mix-amount-line")).toContainText("available to mix");
  expect(await calls(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("with auto lock on, the page warns of it whether the wallet is fully unlocked or unlocked for mixing only", async ({ page }) => {
  const errors = await openSettings(page, "coinjoin-enabled");
  await page.getByTestId("settings-tabs-security").click();
  await page.getByTestId("settings-auto-lock").selectOption("300");
  await navigate(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-status")).toBeVisible();
  await expect(page.getByTestId("coinjoin-lock-line")).toHaveCount(0);
  await page.getByTestId("toolbar-lock").click();
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-mixing-only").check();
  await page.getByTestId("lock-submit").click();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await navigate(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-lock-line")).toHaveText("Unlocked for mixing only.");
  expect(errors).toEqual([]);
});

test("when CoinJoin is turned off, How CoinJoin works can still be opened (#2315)", async ({ page }) => {
  const errors = await openPage(page, "funded");
  await expect(status(page)).toHaveAttribute("data-state", "disabled");
  const openExplainer = page.getByTestId("coinjoin-explainer-open");
  await expect(openExplainer).toBeVisible();
  await openExplainer.click();
  await expect(page.getByTestId("coinjoin-explainer")).toBeVisible();
  await page.getByTestId("coinjoin-explainer-close").click();
  await expect(page.getByTestId("coinjoin-explainer")).toHaveCount(0);
  await expect(openExplainer).toBeFocused();
  expect(errors).toEqual([]);
});

test("while mixing, Stop stays beside the amount's Start once an amount is typed", async ({ page }) => {
  const errors = await openPage(page, "coinjoin-mixing");
  await expect(status(page)).toHaveAttribute("data-state", "mixing");
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("coinjoin-action")).toHaveText("Stop mixing");
  await expect(page.getByTestId("coinjoin-action")).toBeEnabled();
  await expect(page.getByTestId("mix-amount-start")).toBeVisible();
  expect(await calls(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Enter on a mixing level starts nothing, even with an amount Start would take", async ({ page }) => {
  const errors = await openPage(page, "coinjoin-enabled");
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("mix-amount-start")).toBeEnabled();
  await page.getByTestId("coinjoin-level-advanced").locator("input").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("coinjoin-explainer")).toHaveCount(0);
  expect(await calls(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("with no amount typed, the page says which target Start mixes toward, and not once an amount is typed", async ({ page }) => {
  const errors = await openPage(page, "coinjoin-enabled");
  const line = page.getByTestId("coinjoin-start-toward");
  // The settings' 1,000 DASH target, capped at what this wallet can mix.
  await expect(line).toHaveText(/^Mixes up to 30\.19 tDASH\.$/);
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(line).toHaveCount(0);
  expect(errors).toEqual([]);
});
