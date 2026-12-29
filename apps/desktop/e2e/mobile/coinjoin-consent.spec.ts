import { expect, test, type Page } from "./base";
import { FIXTURE_WALLET_ID } from "../../src/fixture/scenarios";
import { armed, fixtureUrl, pressAsItShows } from "../helpers";
import { fromMore, openPhone, tab } from "./phone";

// On a phone mixing is off by default, and a press on Mix that names an amount is the only consent:
// a refused start leaves CoinJoin off, Stop turns it off, a run ends at its target, nothing resumes
// after a restart, and DashPay's join flow never starts mixing by itself.

const enabled = (page: Page) => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.enabled);
const target = (page: Page) => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.targetAmountDash);
const starts = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_mixing").length);
const title = (page: Page) => page.getByTestId("coinjoin-status-title");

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

async function mix(page: Page, amount: string) {
  await page.getByTestId("mix-amount-amount").fill(amount);
  await page.getByTestId("mix-amount-start").tap();
  // The first Mix shows how CoinJoin works, with its own Start mixing: armed, so the Mix tap cannot press it.
  const start = page.getByTestId("coinjoin-explainer-start");
  await start.waitFor();
  await armed(start);
  await start.tap();
}

test("a Mix the engine refuses leaves CoinJoin off and the target where it was", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "coinJoin");
  await expect(title(page)).toHaveText("Mixing is off");
  const before = await target(page);
  // A move of mixed coins runs: the engine refuses the start (coinjoin.move_running).
  await page.evaluate((w) => (window.__dwFixture!.world.coinjoin.sweeping = [w]), FIXTURE_WALLET_ID);
  await mix(page, "3");
  await expect(page.getByTestId("mix-amount-line")).toHaveClass(/form-problem/);
  expect(await enabled(page)).toBe(false);
  expect(await target(page)).toBe(before);
  await expect(title(page)).toHaveText("Mixing is off");
});

test("a double tap on Mix does not also press Start mixing under it", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "coinJoin");
  await page.getByTestId("mix-amount-amount").fill("3");
  const after = await pressAsItShows(page, "coinjoin-explainer-start", () => page.getByTestId("mix-amount-start").tap(), (go) => go.dispatchEvent("click"));
  expect(after).toBeLessThan(600);
  const start = page.getByTestId("coinjoin-explainer-start");
  await armed(start);
  await expect(start).toBeVisible();
  expect(await starts(page)).toBe(0);
  expect(await enabled(page)).toBe(false);
  await start.tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  expect(await starts(page)).toBe(1);
});

test("Stop ends the run and turns CoinJoin off: the page says Mixing is off", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "coinJoin");
  await mix(page, "3");
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  expect(await enabled(page)).toBe(true);
  await page.getByTestId("coinjoin-action").tap();
  await page.getByTestId("coinjoin-stop-confirm").tap();
  await expect(title(page)).toHaveText("Mixing is off");
  await expect.poll(() => enabled(page)).toBe(false);
  expect(await starts(page)).toBe(1);
});

test("a run ends when it reaches the amount Mix named; a payment from Mixed afterwards starts nothing", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "coinJoin");
  await mix(page, "3");
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  expect(await target(page)).toBe(3);
  // Fully mixed covers the target: the renderer stops the run and turns CoinJoin off.
  await mixerMoves(page, { progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 } });
  await expect(title(page)).toHaveText("Mixing is off");
  await expect.poll(() => enabled(page)).toBe(false);
  expect(await page.evaluate((w) => window.__dwFixture!.world.coinjoin.mixers[w].state, FIXTURE_WALLET_ID)).toBe("idle");
  // A payment spends mixed coins: the mixed share falls below the target again. Nothing refills it.
  await mixerMoves(page, { progress: { overallPercent: 20, denominatedPercent: 20, partiallyMixedPercent: 20, mixedPercent: 1, averageRounds: 4 } });
  await page.waitForTimeout(500);
  expect(await enabled(page)).toBe(false);
  expect(await starts(page)).toBe(1);
  await expect(title(page)).toHaveText("Mixing is off");
});

test("a wallet left with CoinJoin on and nothing running (a killed start, a desktop's restore) reads off and is turned off; its coins stay", async ({ page }) => {
  await openPhone(page, "coinjoin-resume", "light", "&coinjoin=on");
  await expect.poll(() => enabled(page)).toBe(false);
  const coins = await page.evaluate((w) => window.__dwFixture!.world.wallets.find((x) => x.summary.walletId === w)!.coins.length, FIXTURE_WALLET_ID);
  await fromMore(page, "coinJoin");
  await expect(title(page)).toHaveText("Mixing is off");
  await expect(page.getByTestId("coinjoin-in-amount")).toHaveText(/ in CoinJoin$/);
  await expect(page.getByTestId("coinjoin-return-open")).toHaveText("Return to wallet");
  expect(await page.evaluate((w) => window.__dwFixture!.world.wallets.find((x) => x.summary.walletId === w)!.coins.length, FIXTURE_WALLET_ID)).toBe(coins);
  // Home offers no resume: nothing mixes without a press that names an amount.
  await tab(page, "home");
  await expect(page.locator('[data-testid="breakdown-mixing-resume"][data-kind="resume"], [data-testid="balance-info-resume"][data-kind="resume"]')).toHaveCount(0);
  expect(await starts(page)).toBe(0);
});

test("DashPay's join flow on a phone never starts mixing: with CoinJoin off there is no Mix Dash first", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity-mainnet", "light", "&coinjoin=on");
  await expect.poll(() => enabled(page)).toBe(false);
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  const core = page.getByTestId("pay-with-core").getByRole("radio");
  await expect(core.or(page.getByTestId("registration-name-field"))).toBeVisible();
  if (await core.isVisible()) {
    await core.check();
    await page.getByTestId("registration-next").tap();
  }
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
  await expect(page.getByTestId("mix-dash-first")).toHaveCount(0);
  expect(await starts(page)).toBe(0);
});

test("a tablet, or a phone in landscape, wider than the phone layout: the same one Mix turns CoinJoin on, and no switch fights it", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto(fixtureUrl("funded", "light", "&device=ios"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
  await expect(title(page)).toHaveText("Mixing is off");
  await mix(page, "3");
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  expect(await enabled(page)).toBe(true);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-tabs-coinjoin").click();
  await page.getByTestId("settings-coinjoin-rounds").waitFor();
  await expect(page.getByTestId("settings-coinjoin-enabled")).toHaveCount(0);
});
