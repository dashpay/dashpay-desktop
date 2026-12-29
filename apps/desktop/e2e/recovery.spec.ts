import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, pendingCaption, trackPageErrors } from "./helpers";
import { hold, release } from "./transfer";

// Transfers a restore found on their way to Shielded or Platform (src/screens/UnfinishedTransfersCard.tsx)
// on the fixture backend (src/fixture/recovery.ts): pending on their balance row, Finish, Check again and
// Details in that balance's sheet, and Home's one line only for what failed, went unanswered or was refused.

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("hero").waitFor();
  return errors;
}

/** Closes the balance's sheet. */
async function closeSheet(page: Page) {
  await page.getByTestId("balance-info-sheet").locator(".sheet-close").click();
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
}

/** Opens a balance's sheet at its transfers. */
async function sheet(page: Page, pool: "shielded" | "platform" = "shielded") {
  await page.getByTestId(`breakdown-${pool}`).click();
  const part = page.getByTestId(`pending-${pool}`);
  await part.waitFor();
  return part;
}

test.describe("a restore's transfers on their way", () => {
  test("recovery-one: pending on Shielded's row with no card; the sheet's Finish adds it and the caption goes", async ({ page }) => {
    const errors = await open(page, "recovery-one");
    await expect(pendingCaption(page, "shielded")).toHaveText("0.50 pending");
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    const part = await sheet(page);
    await expect(part.getByTestId("pending-restored-row")).toContainText("0.50 tDASH pending");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await part.getByTestId("unfinished-finish").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(page.getByTestId("pending-shielded")).toHaveCount(0);
    await closeSheet(page);
    await expect(pendingCaption(page, "shielded")).not.toHaveText(/pending/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("recovery-recoverable: Home's line offers Recover for a refused transfer to Shielded, confirms the fresh amount, and recovers it", async ({ page }) => {
    const errors = await open(page, "recovery-recoverable");
    await expect(page.getByTestId("restored-recoverable")).toContainText("0.30 tDASH left on a refused transfer");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("restored-recoverable-action").click();
    const confirm = page.getByTestId("recover-confirm");
    await expect(confirm.getByTestId("recover-confirm-text")).toHaveText("Move the 0.30 tDASH left on this transfer to your Platform balance? Platform's fee comes out of this amount.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await confirm.getByTestId("recover-confirm-cancel").click();
    await expect(confirm).toHaveCount(0);
    await page.getByTestId("restored-recoverable-action").click();
    await authorize(page, page.getByTestId("recover-confirm-ok"));
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.getByText("Recovered from an unfinished transfer").first()).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("recovery-recoverable-small: Home counts the recoverable row only; Details shows the below-fee row too small", async ({ page }) => {
    await open(page, "recovery-recoverable-small");
    await expect(page.getByTestId("restored-recoverable")).toContainText("0.30 tDASH left on a refused transfer");
    await expect(page.getByTestId("restored-recoverable-action")).toHaveText("Recover");
    await (await sheet(page)).getByTestId("unfinished-details").click();
    const rows = page.getByTestId("unfinished-row");
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0).getByTestId("unfinished-row-state")).toHaveText("Can be recovered");
    await expect(rows.nth(1).getByTestId("unfinished-row-state")).toHaveText("Too small to finish: worth less than the Platform fee");
    await expect(rows.nth(1).getByTestId("unfinished-row-too-small")).toContainText("left on this transfer is less than Platform's fee for moving it, so it can't be recovered.");
    await expect(rows.nth(1).getByTestId("unfinished-row-recover")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test("recovery-recoverable-mainnet: what is left is listed, and there is no Recover anywhere", async ({ page }) => {
    await open(page, "recovery-recoverable-mainnet");
    await expect(page.getByTestId("restored-recoverable")).toContainText("2 refused transfers have");
    await expect(page.getByTestId("restored-recoverable-action")).toHaveText("Details");
    await page.getByTestId("restored-recoverable-action").click();
    const rows = page.getByTestId("unfinished-row");
    await expect(rows).toHaveCount(2);
    await expect(rows.getByTestId("unfinished-row-state")).toHaveText(["Test networks only", "Test networks only"]);
    await expect(page.getByTestId("unfinished-intro-recover")).toHaveText("Platform refused these transfers to Shielded after charging a penalty. What's left is still yours.");
    await expect(page.getByTestId("unfinished-footer-recover")).toHaveCount(0);
    await expect(rows.getByTestId("unfinished-row-amount")).toHaveText(["0.30 DASH left of 0.50 DASH", "0.20 DASH left of 0.40 DASH"]);
    await expect(page.getByTestId("unfinished-row-recover")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test("recovery-recoverable-mixed: the sheet shows only the recover lines, and the refused row what is left", async ({ page }) => {
    await open(page, "recovery-recoverable-mixed");
    await (await sheet(page)).getByTestId("unfinished-details").click();
    const details = page.getByTestId("unfinished-sheet");
    await expect(details.getByTestId("unfinished-intro-recover")).toHaveText(
      "Platform refused these transfers to Shielded after charging a penalty. Recover moves what's left of each to your Platform balance, minus Platform's fee.",
    );
    await expect(details.locator("[data-testid^=unfinished-intro]")).toHaveCount(1);
    await expect(details.getByTestId("unfinished-footer-recover")).toHaveText("Recovering pays only Platform's fee, taken from what's left.");
    await expect(details.getByTestId("unfinished-row-amount")).toHaveText(["0.25 tDASH", "0.30 tDASH left of 0.50 tDASH"]);
    await expect(details).not.toContainText(/funded on Core|already locked/);
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test("recovery-too-small-only: nothing on Home when every refused transfer is below the fee", async ({ page }) => {
    await open(page, "recovery-too-small-only");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
  });

  test("recovery-recover-fails: a recover that may have gone through says so and keeps the lock, and the next one recovers it", async ({ page }) => {
    await open(page, "recovery-recover-fails");
    await page.getByTestId("restored-recoverable-action").click();
    await authorize(page, page.getByTestId("recover-confirm-ok"));
    await expect(page.getByTestId("restored-recoverable")).toContainText("DashPay Desktop can't tell yet whether the recovery went through. Trying again is safe: the same amount can't be recovered twice.");
    await page.getByTestId("restored-recoverable-action").click();
    await authorize(page, page.getByTestId("recover-confirm-ok"));
    await expect(page.getByTestId("restored-recoverable")).toHaveCount(0);
  });

  test("recovery-one: a Finish still pending after a second says it is preparing the transfer", async ({ page }) => {
    const errors = await open(page, "recovery-one");
    const part = await sheet(page);
    await hold(page, "finish_transfer");
    await part.getByTestId("unfinished-finish").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(part.getByTestId("pending-restored-line")).toHaveText("Finishing…");
    await expect(part.getByTestId("transfer-preparing")).toHaveText("Preparing the transfer…");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await release(page);
    await expect(page.getByTestId("pending-shielded")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("recovery-restored-mixed: the sheet's Details lists the three restored locks; Home asks only for the unanswered one", async ({ page }) => {
    await open(page, "recovery-restored-mixed");
    await expect(pendingCaption(page, "shielded")).toHaveText("0.75 pending");
    await expect(page.getByTestId("restored-checking")).toHaveText(/1 transfer couldn't be checked/);
    const part = await sheet(page);
    await expect(part.getByTestId("unfinished-finishAll")).toBeVisible();
    await part.getByTestId("unfinished-details").click();
    await expect(page.getByTestId("unfinished-row")).toHaveCount(3);
    await expect(page.getByTestId("unfinished-sheet")).not.toContainText(/funded on Core|already locked/);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("unfinished-row-finish").first().click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(page.getByTestId("unfinished-row-result").first()).toHaveText("Added to Shielded");
  });

  test("recovery-finish-fails: the failure asks on Home with Retry, and the retry applies", async ({ page }) => {
    await open(page, "recovery-finish-fails");
    await (await sheet(page)).getByTestId("unfinished-finish").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await closeSheet(page);
    await expect(page.getByTestId("restored-failed")).toContainText("Dash Platform did not answer");
    await authorize(page, page.getByTestId("restored-failed-action"));
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    await expect(pendingCaption(page, "shielded")).not.toHaveText(/pending/);
  });

  test("recovery-checking-two: Home's line says the plural for transfers the network gave no answer for", async ({ page }) => {
    await open(page, "recovery-checking-two");
    await expect(page.getByTestId("restored-checking")).toHaveText(/^2 transfers couldn't be checked/);
    await expect(page.getByTestId("restored-checking-action")).toHaveText("Check again");
  });

  test("recovery-restored-many: 49 restored transfers Platform already used: pending while checked, then nothing", async ({ page }) => {
    const errors = await open(page, "recovery-restored-many");
    await expect(pendingCaption(page, "shielded")).toHaveText(/pending$/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expect(pendingCaption(page, "shielded")).not.toHaveText(/pending/);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(0);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("recovery-auto-unresolved: only the transfers the network gave no answer for stay, with Check again", async ({ page }) => {
    const errors = await open(page, "recovery-auto-unresolved");
    await expect(page.getByTestId("restored-checking")).toHaveText(/^2 transfers couldn't be checked/);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await (await sheet(page)).getByTestId("unfinished-details").click();
    await expect(page.getByTestId("unfinished-row")).toHaveCount(2);
    await page.getByTestId("unfinished-close").click();
    await closeSheet(page);
    await page.getByTestId("restored-checking-action").click();
    await page.getByTestId("restore-to-self").click();
    // One grant per transfer, asked one after the other.
    const grant = page.getByTestId("grant-sheet").locator("input[type=password]");
    for (const left of [1, 0]) {
      await grant.fill("demo");
      await grant.press("Enter");
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(left);
    }
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("recovery-auto-ready: the one transfer Platform hasn't added is pending, and the sheet's Finish adds it", async ({ page }) => {
    const errors = await open(page, "recovery-auto-ready");
    await expect(pendingCaption(page, "shielded")).toHaveText("0.50 pending");
    const part = await sheet(page);
    await part.getByTestId("unfinished-finish").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(page.getByTestId("pending-shielded")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test("recovery-checking: Check again reaches the backend, and the second try applies the lock", async ({ page }) => {
    await open(page, "recovery-checking");
    await expect(page.getByTestId("restored-checking")).toHaveText(/^1 transfer couldn't be checked/);
    await page.getByTestId("restored-checking-action").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(page.getByTestId("restored-checking")).toBeVisible();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.recovery.checks)).toBe(1);
    await page.getByTestId("restored-checking-action").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
  });

  for (const [scenario, pool] of [["recovery-restored-finished", "shielded"], ["paddr-recovery-restored-finished", "platform"]] as const) {
    test(`${scenario}: a restored lock Platform already took reads checking, and Check again says it was already added`, async ({ page }) => {
      const errors = await open(page, scenario);
      await expect(page.getByTestId("restored-checking")).toHaveText(/^1 transfer couldn't be checked/);
      await authorize(page, async () => {
        await page.getByTestId("restored-checking-action").click();
        if (scenario === "recovery-restored-finished") await page.getByTestId("restore-to-self").click();
      });
      await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
      expect(await page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(0);
      const part = await sheet(page, pool);
      await expect(part.getByTestId("pending-restored-line")).toHaveText("The network says this was already added. There's nothing left to finish.");
      expect(await seriousAxeViolations(page)).toEqual([]);
      await part.getByTestId("unfinished-dismiss").click();
      await expect(page.getByTestId(`pending-${pool}`)).toHaveCount(0);
      expect(errors).toEqual([]);
    });
  }

  test("recovery-restored-mixed: Check again from Details on a lock Platform already took keeps the row with the network's answer", async ({ page }) => {
    await open(page, "recovery-restored-mixed");
    await page.evaluate(() => {
      const r = window.__dwFixture!.world.pending.recovery;
      r.consumed = r.locks.filter((l) => l.state === "checking").map((l) => l.txid);
    });
    await (await sheet(page)).getByTestId("unfinished-details").click();
    await expect(page.getByTestId("unfinished-row")).toHaveCount(3);
    await page.getByTestId("unfinished-row-checkAgain").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    const row = page.locator('[data-testid="unfinished-row"][data-state="reportedUsed"]');
    await expect(row.getByTestId("unfinished-row-result")).toHaveText("The network says this was already added. There's nothing left to finish.");
    await expect(row.getByTestId("unfinished-row-checkAgain")).toHaveCount(0);
  });

  test("recovery-restored-unapplied: a restored checking lock Platform never took is added by Check again", async ({ page }) => {
    const errors = await open(page, "recovery-restored-unapplied");
    await expect(page.getByTestId("restored-checking")).toHaveText(/^1 transfer couldn't be checked/);
    await page.getByTestId("restored-checking-action").click();
    await authorize(page, page.getByTestId("restore-to-self"));
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(0);
    expect(errors).toEqual([]);
  });

  for (const scenario of ["recovery-restored-unapplied", "recovery-restored-finished"]) {
    test(`${scenario}: Repair leaves a restored Shielded lock for explicit recovery`, async ({ page }) => {
      await open(page, scenario);
      await page.getByTestId("restored-checking").waitFor();
      await page.evaluate(() => {
        (document.activeElement as HTMLElement | null)?.blur();
        window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" });
      });
      await expect(page.getByTestId("tools-tabs-repair")).toHaveAttribute("aria-selected", "true");
      await authorize(page, page.getByTestId("repair-finish-transfers"));
      await expect(page.getByTestId("repair-outcome")).toBeVisible();
      expect(await page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(1);
    });
  }

  test("paddr-recovery-restored: pending on Platform's row, and the sheet's Finish adds it to the Platform address", async ({ page }) => {
    const errors = await open(page, "paddr-recovery-restored");
    await expect(pendingCaption(page, "platform")).toHaveText("0.50 pending");
    await expect(pendingCaption(page, "shielded")).not.toHaveText(/pending/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    const part = await sheet(page, "platform");
    await authorize(page, part.getByTestId("unfinished-finish"));
    await closeSheet(page);
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.8994");
    await expect(pendingCaption(page, "platform")).not.toHaveText(/pending/);
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.locator('[data-txid^="platform:fromCore:"] .tx-row-title').first()).toHaveText("Top Up");
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter((a) => a.kind === "fromCore" && a.state === "done").length)).toBe(1);
    expect(errors).toEqual([]);
  });

  test("paddr-recovery-mixed: each balance shows its own, and each sheet's Finish applies its own", async ({ page }) => {
    const errors = await open(page, "paddr-recovery-mixed");
    await expect(pendingCaption(page, "shielded")).toHaveText(/pending$/);
    await expect(pendingCaption(page, "platform")).toHaveText(/pending$/);
    await authorize(page, (await sheet(page, "platform")).getByTestId("unfinished-finish"));
    await closeSheet(page);
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.6494");
    await (await sheet(page, "shielded")).getByTestId("unfinished-finish").click();
    // A restored Shielded lock's destination is reviewed before its grant.
    await authorize(page, page.getByTestId("restore-to-self"));
    await closeSheet(page);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(0);
    expect(errors).toEqual([]);
  });

  test("Repair ▸ Finish transfers applies a restored Add from Dash wallet lock and names it", async ({ page }) => {
    const errors = await open(page, "paddr-recovery-restored");
    await page.evaluate(() => {
      (document.activeElement as HTMLElement | null)?.blur();
      window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" });
    });
    await expect(page.getByTestId("tools-tabs-repair")).toHaveAttribute("aria-selected", "true");
    await authorize(page, page.getByTestId("repair-finish-transfers"));
    await expect(page.getByTestId("repair-outcome")).toHaveText("1 resumed, 1 completed, 0 still pending. Add from Dash wallet: 1 completed.");
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(0);
    expect(errors).toEqual([]);
  });

  test("paddr-recovery-shielded-unread: the Add from Dash wallet lock is pending and finished while Shielded can't be checked", async ({ page }) => {
    const errors = await open(page, "paddr-recovery-shielded-unread");
    await expect(pendingCaption(page, "platform")).toHaveText("0.50 pending");
    await page.evaluate(() => {
      (document.activeElement as HTMLElement | null)?.blur();
      window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" });
    });
    await expect(page.getByTestId("repair-unfinished-unread")).toHaveText("Shielded transfers couldn't be checked; try again.");
    await authorize(page, page.getByTestId("repair-finish-transfers"));
    await expect(page.getByTestId("repair-outcome")).toHaveText(
      "1 resumed, 1 completed, 0 still pending. Add from Dash wallet: 1 completed. Shielded transfers couldn't be checked; try again.",
    );
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.recovery.locks.length)).toBe(0);
    expect(errors).toEqual([]);
  });

  for (const scenario of ["funded", "recovery-not-active"]) {
    test(`${scenario}: Home shows nothing pending`, async ({ page }) => {
      await open(page, scenario);
      await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
      await expect(pendingCaption(page, "shielded")).not.toHaveText(/pending/);
      await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    });
  }

  test("recovery-confirming: a restored lock waiting for the network is pending, with no action and no card", async ({ page }) => {
    await open(page, "recovery-confirming");
    await expect(pendingCaption(page, "shielded")).toHaveText("0.50 pending");
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    const part = await sheet(page);
    await expect(part.getByRole("button")).toHaveCount(0);
  });
});
