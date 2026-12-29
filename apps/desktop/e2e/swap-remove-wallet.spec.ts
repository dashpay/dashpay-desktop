import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, network } from "./helpers";
import { FROM, seedSwaps } from "./hiddenSwaps";

// Removing a wallet deletes its swaps' records: with one that isn't finished, Remove wallet and Delete all
// wallet data say so first, and copy what following it takes.
const DEPOSIT = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";

async function open(page: Page, tab: "wallets" | "security", swaps?: readonly string[], query = "&network=mainnet", change: { expiresAt?: number; summary?: { watchOnly?: boolean; hasMnemonic?: boolean } } = {}) {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (text: string) => void ((window as unknown as { copied: string }).copied = text) } });
  });
  await page.goto(fixtureUrl("funded", "light", query));
  await page.getByTestId("toolbar").waitFor();
  await seedSwaps(page, swaps);
  await page.evaluate(({ expiresAt, summary }) => {
    const { world, emit } = window.__dwFixture!;
    const at = { network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId };
    if (expiresAt !== undefined) {
      for (const o of Object.values(world.swapOrders!).flat()) o.expiresAt = expiresAt;
      emit({ kind: "historyChanged", ...at, txids: [] });
    }
    if (summary) {
      Object.assign(world.wallets[0].summary, summary);
      emit({ kind: "walletLoadChanged", ...at, loaded: true });
    }
  }, change);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId(`settings-tabs-${tab}`).click();
}
const copied = (page: Page) => page.evaluate(() => (window as unknown as { copied?: string }).copied ?? "");
const orderReads = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dex_orders").length);
const removeButton = (page: Page) => page.locator('[data-testid$="-remove"]').first();

test("Remove wallet names an unfinished swap from the start, and copies its details", async ({ page }) => {
  await open(page, "wallets", ["sell-pending", "sell-completed", "buy-expired"]);
  await expect.poll(() => orderReads(page)).toBeGreaterThan(0);
  // Read again as the sheet opens: the line is there without it.
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dex_orders", undefined, true));
  await removeButton(page).click();
  const note = page.getByTestId("settings-remove-sheet").getByTestId("unfinished-swaps");
  await expect(note).toContainText("A swap may not be finished, and its details are deleted with the wallet. Copy them first. Any Dash that still arrives here needs the recovery phrase or a backup.");
  await release.evaluate((r) => r());
  await note.getByTestId("unfinished-swaps-copy").click();
  await expect.poll(() => copied(page)).toContain(`Deposit address: ${DEPOSIT}`);
  const text = await copied(page);
  expect(text).toContain(`Swap: ${FROM} DASH → `);
  expect(text).toMatch(/^Memo: =:b:/m);
  expect(text).toMatch(/^Dash transaction: [0-9a-f]{64}$/m);
  expect(text.split("\n\n"), "only the unfinished one").toHaveLength(1);
});

test("Remove wallet says nothing of swaps once they are finished, or on testnet", async ({ page }) => {
  await open(page, "wallets", ["sell-completed", "sell-refunded", "buy-completed", "buy-expired"]);
  await expect.poll(() => orderReads(page)).toBeGreaterThan(0);
  await removeButton(page).click();
  await expect(page.getByTestId("settings-remove-sheet")).toBeVisible();
  await expect(page.getByTestId("unfinished-swaps")).toHaveCount(0);
  await open(page, "wallets", undefined, "");
  await removeButton(page).click();
  await expect(page.getByTestId("settings-remove-sheet")).toBeVisible();
  await expect(page.getByTestId("unfinished-swaps")).toHaveCount(0);
  expect(await orderReads(page)).toBe(0);
});

test("Remove wallet names a purchase past its window that Swap has not asked about since: it may have been paid", async ({ page }) => {
  await open(page, "wallets", ["buy-awaitingDeposit"], undefined, { expiresAt: 1 });
  const expiry = () => page.evaluate(() => {
    const cached = (JSON.parse(window.__dwCachedText!())[0] as [unknown[], { expiresAt: number }[] | null][]).find(([key]) => key[0] === "dex" && key[2] === "orders");
    return cached?.[1]?.[0]?.expiresAt;
  });
  await expect.poll(expiry, "the sheet has the window long closed").toBe(1);
  await removeButton(page).click();
  await expect(page.getByTestId("unfinished-swaps")).toContainText("A swap may not be finished");
});

test("Remove wallet names neither phrase nor backup for a wallet that only watches", async ({ page }) => {
  await open(page, "wallets", ["buy-swapping"], undefined, { summary: { watchOnly: true, hasMnemonic: false } });
  await removeButton(page).click();
  await expect(page.getByTestId("unfinished-swaps").locator("p")).toHaveText("A swap may not be finished, and its details are deleted with the wallet. Copy them first.");
});

test("Remove wallet names a backup alone for a wallet only a backup brings back", async ({ page }) => {
  await open(page, "wallets", ["sell-swapping"], undefined, { summary: { hasMnemonic: false } });
  await removeButton(page).click();
  await expect(page.getByTestId("unfinished-swaps")).toContainText("needs a backup made before, or the file or keys you added its wallet with.");
});

test("Delete all wallet data names the unfinished swaps, and copying them leaves its form alone", async ({ page }) => {
  await open(page, "security");
  await page.getByTestId("settings-wipe").click();
  const note = page.getByTestId("settings-wipe-sheet").getByTestId("unfinished-swaps");
  await expect(note).toContainText("8 swaps may not be finished, and their details are deleted with the wallet.");
  await note.getByTestId("unfinished-swaps-copy").click();
  await expect.poll(async () => (await copied(page)).split("\n\n").length).toBe(8);
  await expect(page.getByTestId("settings-wipe-sentence")).toBeVisible();
  await expect(page.getByTestId("settings-wipe-error")).toHaveCount(0);
});

for (const tab of ["wallets", "security"] as const)
  test(`with no network, ${tab === "wallets" ? "Remove wallet" : "Delete all wallet data"} still names a swap not read before`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
    await page.getByTestId("toolbar").waitFor();
    await network(page, false);
    await seedSwaps(page, ["sell-pending"]);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await page.getByTestId(`settings-tabs-${tab}`).click();
    await (tab === "wallets" ? removeButton(page) : page.getByTestId("settings-wipe")).click();
    await expect(page.getByTestId("unfinished-swaps")).toContainText("A swap may not be finished");
  });
