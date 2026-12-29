import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { seedExplainerDismissed } from "./coinjoin";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// Resume mixing from Home: the Mixing tile and the Mixing balance sheet start the mixer again with
// the saved settings in one click, or say why they cannot. And the Mixing card: no line while the
// masternode reports all is well, plain words for a problem, a percentage that is the amount mixed.

async function open(page: Page, scenario: string, theme: Theme = "light") {
  await seedExplainerDismissed(page);
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

const tile = (page: Page) => page.getByTestId("breakdown-mixing");
const tileSubtitle = (page: Page) => tile(page).locator(".breakdown-subtitle");
const tileResume = (page: Page) => page.getByTestId("breakdown-mixing-resume");
const sheet = (page: Page) => page.getByTestId("balance-info-sheet");
const calls = (page: Page) =>
  page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_mixing" || c === "stop_mixing" || c === "set_coinjoin_settings"));
const settings = (page: Page) => page.evaluate(() => JSON.stringify(window.__dwFixture!.world.coinjoin.settings));

for (const theme of FUNCTIONAL_THEMES) {
  test(`the Mixing tile resumes mixing in one click with the saved settings (${theme})`, async ({ page }) => {
    const errors = await open(page, "coinjoin-resume", theme);
    const before = await settings(page);
    await expect(tileSubtitle(page)).toHaveText("Mixing stopped");
    await expect(tileResume(page)).toHaveText("Resume mixing");
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await tileResume(page).click();
    // The tile shows the mixer's real state, and the Home card is back.
    await expect(tileSubtitle(page)).toHaveText("Starting…");
    await expect(tileResume(page)).toHaveCount(0);
    await expect(page.getByTestId("coinjoin-card")).toHaveAttribute("data-state", "starting");
    expect(await calls(page)).toEqual(["start_mixing"]);
    expect(await settings(page)).toBe(before);
    expect(errors).toEqual([]);
  });

  test(`the Mixing balance sheet resumes mixing too (${theme})`, async ({ page }) => {
    const errors = await open(page, "coinjoin-resume", theme);
    await tile(page).click();
    await expect(sheet(page).getByTestId("balance-info-mixing-state")).toHaveText("Mixing stopped");
    await expect(sheet(page).getByTestId("balance-info-resume-why")).toHaveCount(0);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet(page).getByTestId("balance-info-resume").click();
    await expect(sheet(page).getByTestId("balance-info-mixing-state")).toHaveText("Starting…");
    await expect(sheet(page).getByTestId("balance-info-resume")).toHaveCount(0);
    expect(await calls(page)).toEqual(["start_mixing"]);
    expect(errors).toEqual([]);
  });
}

test("a resume the engine refuses opens the sheet, which says why; the tile keeps the real state", async ({ page }) => {
  const errors = await open(page, "coinjoin-resume");
  // A move of mixed coins started behind the page's back: the engine refuses the start.
  await page.evaluate((w) => void (window.__dwFixture!.world.coinjoin.sweeping = [w]), FIXTURE_WALLET_ID);
  await tileResume(page).click();
  await expect(sheet(page).getByTestId("balance-info-resume-problem")).toHaveText("Wait for the move of your mixed coins to finish, then start mixing.");
  await expect(sheet(page).getByTestId("balance-info-mixing-state")).toHaveText("Mixing stopped");
  await expect(sheet(page).getByTestId("balance-info-resume")).toBeEnabled();
  await expect(tileSubtitle(page)).toHaveText("Mixing stopped");
  expect(await calls(page)).toEqual(["start_mixing"]);
  expect(errors).toEqual([]);
});

test("while syncing, Resume mixing says the mixer waits for the sync", async ({ page }) => {
  await open(page, "coinjoin-resume-syncing");
  await expect(tileResume(page)).toHaveText("Resume mixing");
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    wallet.coins = wallet.coins.filter((coin) => !coin.coinjoinDenominated);
    fixture.emit({ kind: "coinJoin", network: fixture.world.launch.network.dirName, walletId: wallet.summary.walletId });
  });
  await expect(tile(page)).toContainText("loading");
  await expect(tileResume(page)).toBeVisible();
  await page.getByTestId("toolbar-discreet").click();
  for (const pool of ["mixing", "mixed"]) await expect(page.getByTestId(`breakdown-${pool}`)).toContainText("#.##");
  await tile(page).click();
  await expect(sheet(page).getByTestId("balance-info-resume-why")).toHaveText(
    "Mixing resumes once the wallet has synced.",
  );
  await sheet(page).getByTestId("balance-info-resume").click();
  await expect(sheet(page).getByTestId("balance-info-mixing-state")).toHaveText("Starting…");
});

test("a block announced before its header keeps the CoinJoin tiles and Resume mixing in place", async ({ page }) => {
  const errors = await open(page, "coinjoin-restarted");
  await expect(tileResume(page)).toBeVisible();
  const resume = await tileResume(page).elementHandle();
  const tip = await page.evaluate(() => window.__dwFixture!.world.sync.tipHeight!);
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "wallet_scan_height").length);
  for (const phase of ["headers", "filters", null] as const) {
    const before = await reads();
    await page.evaluate(({ phase, tip }) => {
      const fixture = window.__dwFixture!;
      const sync = fixture.world.sync;
      fixture.world.wallets[0].scanHeight = phase === null ? tip + 1 : tip;
      fixture.world.sync = {
        ...sync,
        tipHeight: phase === "headers" ? tip : tip + 1,
        caughtUp: phase === null,
        activePhase: phase,
        phases: sync.phases.map((row) => {
          const done = phase === null || (phase === "filters" && row.phase === "headers");
          return { ...row, targetHeight: tip + 1, currentHeight: done ? tip + 1 : tip, done };
        }),
      };
      fixture.emit({ kind: "sync", network: fixture.world.launch.network.dirName, status: fixture.world.sync });
    }, { phase, tip });
    await expect.poll(reads).toBeGreaterThan(before);
    expect(await resume.evaluate((button) => button.isConnected)).toBe(true);
    await expect(page.getByTestId("breakdown-mixed")).toContainText("0.20");
    await expect(page.getByTestId("hero-sync-line")).toHaveText("");
  }
  expect(errors).toEqual([]);
});

test("scanning past CoinJoin rounds does not offer Resume mixing until the wallet catches up", async ({ page }) => {
  const errors = await open(page, "coinjoin-restarted");
  const mixed = page.getByTestId("breakdown-mixed");
  const total = page.getByTestId("hero-amount");
  await expect(tileResume(page)).toBeVisible();
  const initial = (await total.textContent())!;
  await tile(page).click();
  await expect(sheet(page).getByTestId("balance-info-resume")).toBeVisible();
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    fixture.world.wallets[0].scanHeight = 1;
    fixture.emit({ kind: "sync", network: fixture.world.launch.network.dirName, status: fixture.world.sync });
  });
  await expect(page.getByTestId("hero-sync-line")).toContainText("Syncing, balance may change");
  await expect(sheet(page).getByTestId("balance-info-resume")).toHaveCount(0);
  await page.keyboard.press("Escape");
  for (const confirmed of [false, true]) {
    await page.evaluate((confirmed) => {
      const fixture = window.__dwFixture!;
      const wallet = fixture.world.wallets[0];
      const coins = wallet.coins.filter((coin) => coin.coinjoinDenominated);
      for (const coin of coins) Object.assign(coin, { confirmations: confirmed ? 1 : 0, instantLocked: false });
      const change = coins.reduce((sum, coin) => sum + coin.amount, 0) * (confirmed ? 1 : -1);
      const balance = wallet.summary.balances!;
      wallet.summary.balances = { ...balance, confirmed: balance.confirmed + change, total: balance.total + change, coinjoin: balance.coinjoin + change };
      fixture.emit({ kind: "balances", network: fixture.world.launch.network.dirName, walletId: wallet.summary.walletId, balances: wallet.summary.balances });
    }, confirmed);
    if (confirmed) await expect(total).toHaveText(initial);
    else await expect(total).not.toHaveText(initial);
    await expect(mixed).toHaveCount(0);
    await expect(tile(page)).toHaveCount(0);
    await expect(tileResume(page)).toHaveCount(0);
    await expect(page.getByTestId("hero-breakdown")).not.toHaveAttribute("data-action-row");
  }
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    delete fixture.world.wallets[0].scanHeight;
    fixture.emit({ kind: "sync", network: fixture.world.launch.network.dirName, status: fixture.world.sync });
  });
  await expect(mixed).toContainText("0.20");
  await expect(tileResume(page)).toBeVisible();
  await expect(total).toHaveText(initial);
  expect(errors).toEqual([]);
});

test("not enough to mix: the reason in place of the button, and the minimum in the sheet", async ({ page }) => {
  const errors = await open(page, "coinjoin-resume-too-little");
  await expect(tileSubtitle(page)).toHaveText("Mixing stopped");
  await expect(tileResume(page)).toHaveCount(0);
  await expect(page.getByTestId("breakdown-mixing-resume-why")).toHaveText("Not enough to mix");
  await tile(page).click();
  await expect(sheet(page).getByTestId("balance-info-resume-why")).toHaveText("You need at least 0.00140001 tDASH to mix.");
  await expect(sheet(page).getByTestId("balance-info-resume")).toHaveCount(0);
  expect(await calls(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("coins still held from an earlier round: the sheet sends to the CoinJoin page, whose Return to Core still works", async ({ page }) => {
  const errors = await open(page, "coinjoin-resume-held");
  await expect(page.getByTestId("breakdown-mixing-resume-why")).toHaveText("Coins still held");
  await tile(page).click();
  await expect(sheet(page).getByTestId("balance-info-resume-why")).toContainText("is held from an earlier round");
  await sheet(page).getByTestId("balance-info-resume").click();
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
  await expect(page.getByTestId("coinjoin-held-note")).toBeVisible();
  await page.getByTestId("coinjoin-return-open").click();
  await expect(page.getByTestId("return-to-core-sheet")).toBeVisible();
  expect(await calls(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("CoinJoin turned off: the tile says so and the sheet opens Settings ▸ CoinJoin", async ({ page }) => {
  await open(page, "coinjoin-resume-disabled");
  await expect(page.getByTestId("breakdown-mixing-resume-why")).toHaveText("CoinJoin is turned off");
  await tile(page).click();
  await expect(sheet(page).getByTestId("balance-info-resume-why")).toHaveText("CoinJoin is turned off in Settings ▸ CoinJoin.");
  await sheet(page).getByTestId("balance-info-resume").click();
  await expect(page.getByTestId("settings-coinjoin")).toBeVisible();
});

test("the Mixing card shows no line while the masternode reports no error, and plain words for a problem", async ({ page }) => {
  await open(page, "coinjoin-pool-ok");
  await expect(page.getByTestId("coinjoin-card")).toHaveAttribute("data-state", "mixing");
  await expect(page.getByTestId("coinjoin-card-line")).toHaveCount(0);
  await expect(page.getByTestId("coinjoin-card")).not.toContainText("No errors detected");
  await open(page, "coinjoin-pool-problem");
  await expect(page.getByTestId("coinjoin-card-line")).toHaveText("A mixing round ended early. Trying again.");
  await expect(page.getByTestId("coinjoin-card")).not.toContainText("Session not complete");
});

test("the Mixing card's percentage is the amount mixed: 0 % with partly mixed coins and none fully mixed", async ({ page }) => {
  await open(page, "coinjoin-partly-mixed");
  await expect(page.getByTestId("coinjoin-card-percent")).toHaveText("0%");
  await expect(page.getByTestId("coinjoin-card-mixed")).toHaveText(/^0(\.0+)? tDASH of /);
  await page.getByTestId("coinjoin-card-open").click();
  await expect(page.getByTestId("coinjoin-status-percent")).toHaveText("0%");
});
