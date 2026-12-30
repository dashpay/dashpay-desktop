import { mkdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// A connected sync that has not moved for minutes: Home says so and offers Repair's reset, in place of
// the notice about older payments, which the reset helps too. The sync progress sheet says and offers the same.
// DW_ROUTE_SHOTS=<dir> (passed through by scripts/e2e-docker.sh) also writes each screenshot there.

const shots = process.env.DW_ROUTE_SHOTS;
const TEXT = "DashPay is connected, but syncing hasn't moved for a while. Restart DashPay Desktop first. If that doesn't help, reset chain data and resync. Your wallets and keys are kept. A resync can take a while, and you can't send until it finishes.";

async function open(page: Page, scenario: string, theme: Theme, extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("hero").waitFor();
  return errors;
}

const resets = (page: Page) => page.evaluate(() => window.__dwFixture!.world.tools.resets);

async function shoot(page: Page, name: string) {
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  await fontsReady(page);
  await page.screenshot({ path: `${shots}/${name}.png` });
}

for (const theme of shots ? (["light", "dark"] as const) : FUNCTIONAL_THEMES) {
  test(`Home says that the sync is stuck, and the reset ends it (${theme})`, async ({ page }) => {
    const errors = await open(page, "sync-stuck", theme);
    const notice = page.getByTestId("sync-stuck-notice");
    await expect(notice.getByRole("heading")).toHaveText("Sync is stuck");
    await expect(page.getByTestId("sync-stuck-text")).toHaveText(TEXT);
    await shoot(page, `desktop-home-${theme}`);
    await page.getByTestId("sync-stuck-reset").click();
    await page.getByTestId("sync-stuck-confirm-ok").click();
    await expect(notice).toHaveCount(0);
    expect(await resets(page)).toBe(1);
    expect(errors).toEqual([]);
  });

  test(`the sync progress sheet says and offers it too, also after Not now (${theme})`, async ({ page }) => {
    const errors = await open(page, "sync-stuck", theme);
    await page.getByTestId("sync-stuck-not-now").click();
    await page.getByTestId("status-sync-trigger").click();
    await expect(page.getByTestId("sync-sheet-stuck")).toHaveText(TEXT);
    await expect(page.getByTestId("sync-sheet-stalled")).toHaveCount(0);
    await shoot(page, `desktop-sheet-${theme}`);
    await page.getByTestId("sync-sheet-stuck-reset").click();
    expect(await resets(page)).toBe(0);
    await page.getByTestId("sync-sheet-stuck-confirm-cancel").click();
    await expect(page.getByTestId("sync-sheet-stuck-confirm")).toHaveCount(0);
    expect(await resets(page)).toBe(0);
    await page.getByTestId("sync-sheet-stuck-reset").click();
    await page.getByTestId("sync-sheet-stuck-confirm-ok").click();
    await expect(page.getByTestId("sync-sheet-stuck")).toHaveCount(0);
    await expect(page.getByTestId("sync-sheet")).toBeVisible();
    expect(await resets(page)).toBe(1);
    expect(errors).toEqual([]);
  });
}

test("a reset refused in the sheet says so there, not on Home", async ({ page }) => {
  await open(page, "sync-stuck", "light", "&fail=reset_chain_data:none");
  await page.getByTestId("status-sync-trigger").click();
  await page.getByTestId("sync-sheet-stuck-reset").click();
  await expect(page.getByTestId("sync-stuck-confirm")).toHaveCount(0);
  await page.getByTestId("sync-sheet-stuck-confirm-ok").click();
  await expect(page.getByTestId("sync-sheet-stuck-error")).toBeVisible();
  await expect(page.getByTestId("sync-stuck-error")).toHaveCount(0);
  await expect(page.getByTestId("sync-sheet-stuck-reset")).toBeEnabled();
});

test("one notice when both reasons are there, and Not now hides only that one", async ({ page }) => {
  await open(page, "sync-stuck-history-gap", "light");
  await expect(page.getByTestId("sync-stuck-notice")).toBeVisible();
  await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
  await page.getByTestId("sync-stuck-not-now").click();
  await expect(page.getByTestId("sync-stuck-notice")).toHaveCount(0);
  await expect(page.getByTestId("history-gap-notice")).toBeVisible();
});

test("a sync that moves again takes the notice away", async ({ page }) => {
  await open(page, "sync-stuck", "light");
  await expect(page.getByTestId("sync-stuck-notice")).toBeVisible();
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    world.sync = { ...world.sync, stuck: false, secondsSinceProgress: 0 };
    window.__dwFixture!.emit({ kind: "sync", network: "testnet", status: world.sync });
  });
  await expect(page.getByTestId("sync-stuck-notice")).toHaveCount(0);
});

test("a reset that fails says so on the notice, until the sync is through", async ({ page }) => {
  await open(page, "sync-stuck", "light", "&fail=reset_chain_data:none");
  await page.getByTestId("sync-stuck-reset").click();
  await page.getByTestId("sync-stuck-confirm-ok").click();
  await expect(page.getByTestId("sync-stuck-error")).toBeVisible();
  await expect(page.getByTestId("sync-stuck-reset")).toBeEnabled();
  const now = (change: object) =>
    page.evaluate((change) => {
      const { world } = window.__dwFixture!;
      world.sync = { ...world.sync, ...change };
      window.__dwFixture!.emit({ kind: "sync", network: "testnet", status: world.sync });
    }, change);
  await now({ stuck: false });
  await expect(page.getByTestId("sync-stuck-error")).toBeVisible();
  await now({ caughtUp: true, secondsSinceProgress: null });
  await expect(page.getByTestId("sync-stuck-notice")).toHaveCount(0);
});
