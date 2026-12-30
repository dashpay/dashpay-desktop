import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme, openPaySection, sendFromDash } from "./helpers";

// Lane F: the confirm sheet says a normal or selected payment is not private while CoinJoin
// mixes or the wallet holds fully mixed coins, and only when the payment spends a coin that is
// not fully mixed.

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function setUp(page: Page, theme: Theme, state: "idle" | "mixing", mixedCoins: number) {
  await page.goto(fixtureUrl("funded", theme));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(
    ([state, mixedCoins]) => {
      const w = window.__dwFixture!.world;
      const wallet = w.wallets[0];
      const c = wallet.coins[0];
      const coin = (vout: number, amount: number, extra: object) => ({ ...c, outpoint: { ...c.outpoint, vout }, amount, spendable: true, confirmations: 10, ...extra });
      wallet.coins = [
        coin(0, 50_000_000, { coinjoinDenominated: false, coinjoinRounds: null }),
        ...Array.from({ length: mixedCoins as number }, (_, i) => coin(i + 1, 10_000_100, { coinjoinDenominated: true, coinjoinRounds: 8 })),
      ];
      w.coinjoin.settings.enabled = true;
      w.coinjoin.mixers[wallet.summary.walletId] = {
        state: state as "idle" | "mixing",
        stopReason: null,
        status: { kind: state === "mixing" ? "mixingInProgress" : "idle" },
        progress: mixedCoins
          ? { overallPercent: 50, denominatedPercent: 100, partiallyMixedPercent: 50, mixedPercent: 50, averageRounds: 4 }
          : { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 },
        sessions: [],
        queueSize: 0,
      };
    },
    [state, mixedCoins] as const,
  );
  await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId }); })()`);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
}

async function review(page: Page) {
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
}

const NOTE =
  "These coins aren't mixed, so this payment can be traced. To pay privately, choose Fully mixed funds only.";

for (const theme of FUNCTIONAL_THEMES) {
  test(`UNMIXED a normal payment while mixing says it is not private, ${theme}`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await setUp(page, theme, "mixing", 2);
    // A normal payment while the mixer runs is the user's own choice of the Dash wallet.
    await expect(page.getByTestId("pay-from").getByRole("radio", { name: /Mixed/ })).toBeVisible();
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.2");
    await review(page);
    await expect(page.getByTestId("pay-confirm-unmixed")).toHaveText(NOTE);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await fontsReady(page);
    await page.getByTestId("pay-confirm").screenshot({ path: artifactPath(info, `${theme}-pay-confirm-unmixed.png`) });
    expect(errors).toEqual([]);
  });
}

test("UNMIXED nothing is said in a wallet that does not mix, or for a fully mixed payment", async ({ page }) => {
  await setUp(page, "light", "idle", 0);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.2");
  await review(page);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-unmixed")).toHaveCount(0);

  await setUp(page, "light", "mixing", 2);
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-mixed").check();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.05");
  await review(page);
  await expect(page.getByTestId("pay-confirm-unmixed")).toHaveCount(0);
});

// Coin control spends the send account's coins: a BIP44 denomination dash-qt mixed is one.
test("UNMIXED selected coins: silent for a mixed denomination alone, said once an unmixed coin is in", async ({ page }) => {
  await setUp(page, "light", "mixing", 1);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const { summary, coins } = f.world.wallets[0];
    f.world.coinjoin.restoredOutpoints = [`${coins[1].outpoint.txid}:${coins[1].outpoint.vout}`];
    f.emit({ kind: "balances", walletId: summary.walletId, network: f.world.launch.network.dirName, balances: summary.balances! });
  });
  await page.getByTestId("pay-amount").fill("0.05");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  await page.getByRole("checkbox", { name: /^Use 0\.100001 / }).check();
  await page.getByTestId("coins-done").click();
  await review(page);
  await expect(page.getByTestId("pay-confirm-unmixed")).toHaveCount(0);
  await expect(page.getByTestId("pay-confirm-fully-mixed")).toHaveText("This payment also spends fully mixed coins.");
  await page.getByTestId("pay-confirm-cancel").click();
  await page.getByTestId("coin-choose").click();
  await page.getByRole("checkbox", { name: /^Use 0\.50/ }).check();
  await page.getByTestId("coins-done").click();
  await review(page);
  // Beside the fully mixed one, the advice says only some of the coins are not mixed.
  await expect(page.getByTestId("pay-confirm-fully-mixed")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-unmixed")).toHaveText(`Some of these coins aren't mixed${NOTE.slice("These coins aren't mixed".length)}`);
});
