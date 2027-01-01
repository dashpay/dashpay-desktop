import { expect, test } from "@playwright/test";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES } from "./helpers";

// Sync progress (IOS-023): the status bar's sync item opens a sheet with each phase's own progress.

test("the open sheet waits for a stall reading and clears the warning on recovery", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("empty-syncing", "light"));
  await page.getByTestId("toolbar").waitFor();
  const report = (secondsSinceProgress: number) =>
    page.evaluate((seconds) => {
      const fx = window.__dwFixture!;
      fx.world.sync = { ...fx.world.sync, secondsSinceProgress: seconds };
      fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: fx.world.sync });
    }, secondsSinceProgress);
  await report(0);
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-sheet-phases")).toBeVisible();
  const warning = page.getByTestId("sync-sheet-stalled");
  await page.clock.runFor(75_000);
  await expect(warning).toHaveCount(0);
  await report(45);
  await expect(warning).toHaveCount(0);
  await page.clock.runFor(20_000);
  await expect(warning).toContainText("No progress for 1 minute");
  await report(0);
  await expect(warning).toHaveCount(0);
});

for (const theme of FUNCTIONAL_THEMES)
  test(`the status bar's sync item shows each phase, ${theme}`, async ({ page }, info) => {
    await page.goto(fixtureUrl("empty-syncing", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("status-sync").click();
    const sheet = page.getByTestId("sync-sheet");
    await expect(sheet).toBeVisible();
    await expect(page.getByTestId("sync-phase-headers")).toContainText("Done");
    await expect(page.getByTestId("sync-phase-filters")).toContainText("(60%)");
    await expect(page.getByTestId("sync-phase-masternodes")).toContainText("0 of");
    await expect(page.getByTestId("sync-peers")).toBeVisible();
    await page.evaluate(() => {
      const fx = window.__dwFixture!;
      fx.world.sync = { ...fx.world.sync, secondsSinceProgress: 180 };
      fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: fx.world.sync });
    });
    await expect(page.getByTestId("sync-sheet-stalled")).toContainText("No progress for 3 minutes", { timeout: 15_000 });
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `sync-sheet-${theme}.png`) });
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
  });

// Every sync the user waits on: the bar names the one still running, Sync progress lists each, and a
// Shielded account that waits for an unlock is Synced in the bar while its row says why.
test("the bar says Syncing Shielded and Sync progress lists each sync", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-syncing", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Syncing Shielded…");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-sheet-state")).toHaveText("Syncing Shielded…");
  await expect(page.getByTestId("sync-item-core")).toContainText("Done");
  await expect(page.getByTestId("sync-item-platform")).toContainText("Done");
  await expect(page.getByTestId("sync-item-shielded")).toContainText("42% scanned");
});

test("a Shielded account waiting for an unlock is Synced in the bar and says why in Sync progress", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-locked", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Up to date");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-shielded")).toContainText("Unlock to sync");
});

test("a failed Shielded pass is never Synced, and the bar clears once a pass succeeds", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-pass-failed", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Shielded isn't synced yet");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-shielded")).toContainText("Not synced yet. It tries again shortly.");
});

test("a failed Platform-address pass of the wallet is never Synced", async ({ page }) => {
  await page.goto(fixtureUrl("platform-addresses-failed", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Platform isn't synced yet");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-platform")).toContainText("Not synced yet. It tries again shortly.");
});

test("a DashPay start Platform left unanswered says it tries again, not at the next start", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-look-failed", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("dashpay-card")).toContainText("DashPay Desktop looks again shortly.");
  await expect(page.getByTestId("status-state")).toHaveText("Platform isn't synced yet");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-platform")).toContainText("Not synced yet. It tries again shortly.");
});

test("Platform waits for the Dash network while that still syncs, and nothing reads as failed", async ({ page }) => {
  await page.goto(fixtureUrl("platform-waits-for-network", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-core")).toContainText("Syncing…");
  await expect(page.getByTestId("sync-item-platform")).toContainText("Waiting for the Dash network");
  await expect(page.getByTestId("dashpay-card")).toContainText("Waiting for the Dash network");
  await expect(page.getByTestId("sync-sheet")).not.toContainText(/tries again|finish/);
});

test("a Shielded sync status that cannot be read is never Synced", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-sync-unread", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Couldn't check Shielded's sync");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-shielded")).toContainText("Couldn't check this sync. It tries again shortly.");
});

test("a wallet unlocked for mixing only is Synced in the bar and asks for the full unlock in Sync progress", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-mixing-only", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Up to date");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-shielded")).toContainText("Unlock fully to sync");
});

test("a failed Platform-address pass is never Synced while DashPay waits for an unlock", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-identity-unsettled-addresses-failed", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Platform isn't synced yet");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-platform")).toContainText("Not synced yet. It tries again shortly.");
});

test("Sync progress asks for the full unlock on Platform once its address pass is done", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-identity-unsettled", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Up to date");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-platform")).toContainText("Unlock fully to sync");
});

// rc.63 field report: a wallet with many transactions read "stuck" for hours. The percentage counts the
// blocks to look through, the sheet says what runs, and nothing asks for a restart.
test("a long look through past blocks says what it does, how far it is and to keep the app open", async ({ page }) => {
  await page.goto(fixtureUrl("sync-long-scan", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-bar")).toContainText("32%");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-sheet-state")).toContainText("32%");
  await expect(page.getByTestId("sync-sheet-scan")).toContainText("Keep DashPay Desktop open");
  await expect(page.getByTestId("sync-sheet-went-back")).toHaveCount(0);
  await expect(page.getByTestId("sync-phase-filters")).toContainText("1,052,000 of 1,352,000");
  await expect(page.getByTestId("sync-phase-filters")).not.toContainText("%");
  await expect(page.getByTestId("sync-blocks-read")).toContainText("12,840");
  await expect(page.getByTestId("sync-sheet-stalled")).toHaveCount(0);
});

test("a computer is not told to stay on the screen: its sync goes on behind other windows", async ({ page }) => {
  await page.goto(fixtureUrl("sync-long-scan", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.waitForTimeout(6_000);
  await expect(page.getByTestId("status-bar")).toContainText("32%");
  await expect(page.getByTestId("keep-on-screen")).toHaveCount(0);
  await page.evaluate(() => {
    const fx = window.__dwFixture!;
    fx.world.sync = { ...fx.world.sync, scan: null };
    fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: fx.world.sync });
  });
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-sheet-state")).toBeVisible();
  await expect(page.getByTestId("sync-sheet-scan")).toHaveCount(0);
  await expect(page.getByTestId("sync-sheet-keep-open")).toHaveCount(0);
});

test("a look that began again further back says so", async ({ page }) => {
  await page.goto(fixtureUrl("sync-scan-went-back", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-sheet-went-back")).toContainText("Older blocks are being checked again");
});

test("contacts still to set up are counted down in Sync progress, and a paused try says when it goes on", async ({ page }) => {
  await page.goto(fixtureUrl("platform-contacts-building", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Syncing Platform…");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-platform")).toContainText("Setting up contacts (56 left)");
  await page.goto(fixtureUrl("platform-contacts-paused", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("status-state")).toHaveText("Platform isn't synced yet");
  await page.getByTestId("status-sync").click();
  await expect(page.getByTestId("sync-item-platform")).toContainText("2 contacts aren't set up yet. It tries again in a few minutes.");
});
