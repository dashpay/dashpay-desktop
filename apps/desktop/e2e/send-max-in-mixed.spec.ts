import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { prepared } from "./sendAnyPlace";
import { pick } from "./sendFunds";
import { PAYEE } from "./wallet";

// All of the Dash wallet's coins are in Mixed while CoinJoin runs: Max of Any balance or the Dash wallet has nothing to
// send. It says where the Dash is and how to send it, not that there is none (#3244).
const SAYS = "The Dash you can send is in Mixed. To send it, choose Mixed under From.";
const NONE = "No spendable Dash is available.";
const amount = (page: Page) => page.getByTestId("pay-amount");
const max = (page: Page) => page.getByTestId("pay-max");
const from = (page: Page) => page.getByTestId("pay-from");
const form = (page: Page) => page.getByTestId("pay-address-form");

type Shielded = "is being bound" | "isn't read";
async function open(page: Page, shielded: Shielded, set: { confirming?: boolean; sendable?: boolean; extra?: string } = {}) {
  await page.goto(fixtureUrl("coins-all-mixed", "light", `${shielded === "isn't read" ? "&hold=shielded_status" : ""}${set.extra ?? ""}`));
  await page.getByTestId("shortcut-send").waitFor();
  await page.evaluate(({ binding, confirming, sendable }) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const network = f.world.launch.network.dirName;
    const { walletId } = w.summary;
    f.world.coinjoin.mixers[walletId] = {
      state: "mixing", stopReason: null, status: { kind: "idle" },
      progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
      sessions: [], queueSize: 0,
    } as never;
    if (!confirming) {
      Object.assign(w.summary.balances!, { unconfirmed: 0 });
      w.rows = w.rows.filter((r) => r.status.kind !== "unconfirmed");
      w.coins = w.coins.filter((c) => c.confirmations > 0);
    }
    if (!sendable) w.coins = w.coins.map((c) => ({ ...c, spendable: false }));
    if (binding) Object.assign(f.world.pending.shielded!, { account: "binding", ready: false });
    f.emit({ kind: "coinJoin", network, walletId });
    f.emit({ kind: "balances", network, walletId, balances: null });
    f.emit({ kind: "platform", network, walletId, change: { domain: "shielded" } });
  }, { binding: shielded === "is being bound", confirming: !!set.confirming, sendable: set.sendable !== false });
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-mixed-balance")).not.toHaveText(/^0\.00/);
  await expect(page.getByTestId("pay-from-core-balance")).toHaveText(/^0\.00/);
}

for (const shielded of ["is being bound", "isn't read"] as const) {
  test(`Max says that the Dash is in Mixed, and Mixed sends it: Shielded ${shielded}`, async ({ page }) => {
    await open(page, shielded);
    await expect(from(page)).toHaveAttribute("data-source", "auto");
    await max(page).click();
    await expect(form(page)).toContainText(SAYS);
    await expect(form(page)).not.toContainText(NONE);
    await pick(page, "mixed");
    await expect(form(page)).not.toContainText(SAYS);
    await expect(form(page)).not.toContainText(NONE);
    await max(page).click();
    await expect(amount(page)).toHaveValue(/^30\.19/);
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(from(page)).toHaveAttribute("data-source", "mixed");
    await expect(amount(page)).toHaveValue(/^30\.19/);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
  });

  test(`the same from the Dash wallet, for an address, also while other Dash confirms: Shielded ${shielded}`, async ({ page }) => {
    await open(page, shielded, { confirming: true });
    await page.getByTestId("pay-address").fill(PAYEE);
    await pick(page, "core");
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await max(page).click();
    await expect(form(page)).toContainText(SAYS);
    await expect(form(page)).not.toContainText("still confirming");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  });

  test(`the sentence goes once Shielded can pay, and Max is of what Any balance holds then: Shielded ${shielded}`, async ({ page }) => {
    await open(page, shielded);
    await max(page).click();
    await expect(form(page)).toContainText(SAYS);
    await prepared(page, shielded === "isn't read" ? "isn't read yet" : "isn't bound yet");
    await expect(page.getByTestId("pay-from-auto-balance")).toHaveText(/^1\.2/);
    await expect(form(page)).not.toContainText(SAYS);
    await expect(form(page)).not.toContainText(NONE);
    await expect(from(page)).toHaveAttribute("data-source", "auto");
    await max(page).click();
    await expect(amount(page)).toHaveValue(/^1\.2/);
    await expect(form(page)).not.toContainText(SAYS);
    await expect(form(page)).not.toContainText(NONE);
  });

  test(`Max of the Dash wallet pressed while what it can send is still read answers all the same: Shielded ${shielded}`, async ({ page }) => {
    await open(page, shielded, { extra: "&hold=max_spendable" });
    await pick(page, "core");
    await max(page).click();
    await page.waitForTimeout(300);
    await expect(form(page)).not.toContainText(SAYS);
    await page.evaluate(() => window.__dwFixture!.release("max_spendable"));
    await expect(form(page)).toContainText(SAYS);
  });

  test(`where Mixed can't be picked to pay either, Max doesn't send anybody there: Shielded ${shielded}`, async ({ page }) => {
    await open(page, shielded, { sendable: false });
    await max(page).click();
    await expect(form(page)).toContainText(NONE);
    await expect(form(page)).not.toContainText("choose Mixed");
    await expect(page.getByTestId("pay-from-mixed")).toHaveAttribute("data-blocked", "true");
  });
}

// Around the moment the address is read the form starts on Mixed by itself. A balance picked before, while or after it
// does stays picked: `turns` of the browser's queue lie between the drawn address and the pick.
for (const source of ["core", "platform", "shielded"] as const)
  test(`a balance picked in the instant the address is read stays picked, though the form was about to start on Mixed: ${source}`, async ({ page }) => {
    test.slow();
    for (let turns = 0; turns < 8; turns++) {
      await open(page, "is being bound");
      await expect(from(page)).toHaveAttribute("data-source", "auto");
      await page.evaluate(({ source, turns }) => {
        const pick = (left: number) => {
          if (left === 0) return document.querySelector<HTMLInputElement>(`[data-testid="pay-from-${source}"] input`)!.click();
          const next = new MessageChannel();
          next.port1.onmessage = () => pick(left - 1);
          next.port2.postMessage(null);
        };
        const seen = new MutationObserver(() => {
          if (!document.querySelector('[data-testid="pay-recipient-chip"]')) return;
          seen.disconnect();
          pick(turns);
        });
        seen.observe(document.body, { subtree: true, childList: true });
      }, { source, turns });
      await page.getByTestId("pay-address").fill(PAYEE);
      await expect(from(page), `${turns} turns after the address`).toHaveAttribute("data-source", source);
      await page.waitForTimeout(300);
      await expect(from(page), `${turns} turns after the address`).toHaveAttribute("data-source", source);
    }
  });
