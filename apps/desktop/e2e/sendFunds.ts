import { expect, type Page } from "@playwright/test";
import { seededRoute } from "../src/fixture/sendRoute";
import { fixtureUrl } from "./helpers";

/** How long a payment may take once what moved for it has reached the Dash wallet. */
export const REACHED = 15_000;

/** The Dash wallet holds one coin of `duffs` it can spend (0: nothing); the Shielded balance stays. */
export async function dashWalletHolds(page: Page, duffs: number) {
  await page.evaluate((duffs) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c, i) => (i === 0 && duffs > 0 ? { ...c, amount: duffs, spendable: true, reserved: false, userLocked: false } : { ...c, spendable: false }));
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  }, duffs);
}

/** The balance the user picks under From; `auto` is the wallet's own choice. */
export const pick = (page: Page, source: "auto" | "shielded" | "core" | "platform" | "mixed") => page.getByTestId(`pay-from-${source}`).click();

/** A two-step payment from Platform to `address` is under way; `news`: the open form hears of it. */
export async function twoStepTo(page: Page, address: string, news = false) {
  const route = seededRoute("platform", { kind: "moving" }, "yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6");
  await page.evaluate(
    ({ route, news }) => {
      const f = window.__dwFixture!;
      const { walletId } = f.world.wallets[0].summary;
      f.world.sendRoutes = { [walletId]: [route] };
      if (news) f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "shielded" } });
    },
    { route: { ...route, recipient: address }, news },
  );
}

/** Clicks a balance once the balances stand still: a row that comes above them moves the others away under the click. */
export async function pickSettled(page: Page, source: "core" | "shielded" | "platform") {
  const row = page.getByTestId(`pay-from-${source}`);
  let last = -1;
  await expect(async () => {
    const y = (await row.boundingBox())!.y;
    const moved = y !== last;
    last = y;
    expect(moved).toBe(false);
  }).toPass({ intervals: [150] });
  await expect(async () => {
    await row.click();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", source, { timeout: 500 });
  }).toPass();
}

export const made = (page: Page, of: string[]) => page.evaluate((of) => window.__dwFixture!.calls.filter((c) => of.includes(c)), of);

/** What the last move brought reaches the Dash wallet, at the address it paid. */
export async function landed(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const move = f.world.pending.shielded!.activity[0];
    const amount = Number(BigInt(move.credits) / 1000n);
    const txid = "5d".repeat(32);
    const unconfirmed = w.rows.find((r) => r.status.kind === "unconfirmed")!;
    w.rows.unshift({ ...unconfirmed, txid, txType: "platformTransfer", category: "platform", amount, label: null });
    w.coins = [...w.coins, { ...w.coins[0], outpoint: { txid, vout: 0 }, address: move.counterparty!, amount, confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, isChange: false, spendable: true, reserved: false, userLocked: false }];
    for (const p of f.world.pending.shielded!.purchases ?? []) p.arrived = true;
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
}

/** Send, open with `to` and `amount` entered; the Dash wallet holds `duffs` (`null`: the page and its wallet as they are). */
export async function sendTo(page: Page, to: string, amount: string, duffs: number | null) {
  if (duffs !== null) {
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, duffs);
  }
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(to);
  if (amount !== "") await page.getByTestId("pay-amount").fill(amount);
}
