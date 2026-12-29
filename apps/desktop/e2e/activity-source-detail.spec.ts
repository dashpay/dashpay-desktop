import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { FUNCTIONAL_THEMES, fixtureUrl, THEMES, trackPageErrors, type Theme } from "./helpers";

async function activity(page: Page, scenario = "funded", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  return errors;
}

test.describe("Activity: details of a Shielded or Platform-address row", () => {
  test("a new shielded receipt beyond the first page appears in All and Received", async ({ page }) => {
    const errors = await activity(page);
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      const pool = fixture.world.pending.shielded!;
      const [receipt, sent] = pool.activity;
      pool.activity = [
        ...Array.from({ length: 500 }, (_, index) => ({ ...sent, id: `sent-${index}`, createdAt: sent.createdAt! - index })),
        { ...receipt, id: "fresh", blockHeight: null, createdAt: Math.floor(fixture.now.getTime() / 1000) },
      ];
      fixture.emit({ kind: "platform", network: fixture.world.launch.network.dirName, walletId: fixture.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
    });
    const receipt = page.locator('button[data-txid="shielded:received:fresh"]');
    await expect(receipt).toHaveCount(1);
    await page.getByTestId("tx-category-received").click();
    await expect(receipt).toContainText("Received in Shielded");
    await expect(page.locator('button[data-txid^="shielded:sent:"]')).toHaveCount(0);
    await receipt.click();
    await expect(page.getByTestId("source-detail-amount")).toContainText("0.5");
    await page.keyboard.press("Escape");
    await page.getByTestId("tx-min-amount").fill("0.6");
    await expect(receipt).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  for (const theme of THEMES) {
    test(`a received Shielded payment opens its details with the memo (${theme})`, async ({ page }) => {
      const errors = await activity(page, "funded", theme);
      const row = page.locator('button[data-txid="shielded:received:sh-3"]');
      await row.click();
      const sheet = page.getByTestId("source-detail");
      await expect(sheet).toBeVisible();
      await expect(page.getByTestId("tx-detail")).toHaveCount(0);
      await expect(page.getByTestId("source-detail-title")).toHaveText("Received in Shielded");
      await expect(page.getByTestId("source-detail-amount")).toContainText("0.5");
      await expect(page.getByTestId("source-detail-status")).toHaveText("Confirmed");
      await expect(page.getByTestId("source-detail-when")).not.toBeEmpty();
      await expect(page.getByTestId("source-detail-memo")).toContainText("Memo");
      await expect(page.getByTestId("source-detail-memo")).toContainText("Lunch");
      await expect(page.getByTestId("source-detail-block")).toContainText("1,200,100");
      await expect(page.getByTestId("source-detail-counterparty")).toHaveCount(0);
      await expect(sheet.getByRole("alert")).toHaveCount(0);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(sheet).toHaveCount(0);
      await expect(row).toBeFocused();
      expect(errors).toEqual([]);
    });
  }

  test("a sent Shielded payment shows where it went and its fee, and no memo it does not have", async ({ page }) => {
    await activity(page);
    await page.locator('button[data-txid="shielded:sent:sh-2"]').click();
    await expect(page.getByTestId("source-detail-title")).toHaveText("Sent from Shielded");
    await expect(page.getByTestId("source-detail-amount")).toContainText("\u22120.1");
    await expect(page.getByTestId("source-detail-counterparty")).toContainText("To");
    await expect(page.getByTestId("source-detail-counterparty")).toContainText("tdash1zxyz");
    await expect(page.getByTestId("source-detail-counterparty").getByRole("button", { name: "Copy address" })).toBeVisible();
    await expect(page.getByTestId("source-detail-fee")).toContainText("0.0002");
    await expect(page.getByTestId("source-detail-memo")).toHaveCount(0);
  });

  test("a payment to the wallet's own Shielded address shows only its fee as sent (#1963)", async ({ page }) => {
    await activity(page, "shielded-paid-self");
    const row = page.locator('button[data-txid="shielded:sent:sh-paid-self"]');
    await expect(row).toContainText("Sent to yourself");
    await expect(page.locator('button[data-txid="shielded:withdrawal:sh-paid-out"]')).toContainText("Sent from Shielded");
    await row.click();
    await expect(page.getByTestId("source-detail-title")).toHaveText("Sent to yourself");
    await expect(page.getByTestId("source-detail-amount")).toContainText("\u22120.0011414");
    await expect(page.getByTestId("source-detail-memo")).toContainText("Rent");
    await expect(page.getByTestId("source-detail-fee")).toContainText("0.0011414");
  });

  for (const theme of THEMES) {
    test(`a Dash wallet payment to someone else's Shielded address with no kept link lists once, as the Dash wallet's (issue 2551, ${theme})`, async ({ page }) => {
      const errors = await activity(page, "shielded-paid-from-core", theme);
      for (const txid of ["d1".repeat(32), "d2".repeat(32)]) await expect(page.locator(`button[data-txid="${txid}"]`)).toContainText("Sent to Shielded");
      await expect(page.locator('button[data-txid^="shielded:sent:sh-paid-"]')).toHaveCount(0);
      // The Shielded balance's own send to the same address, of the same amount, stays its own row.
      await expect(page.locator('button[data-txid="shielded:sent:sh-2"]')).toContainText("Sent from Shielded");
      await page.locator(`button[data-txid="${"d2".repeat(32)}"]`).click();
      await expect(page.getByTestId("tx-detail-title")).toHaveText("Sent to Shielded");
      await expect(page.getByTestId("tx-tax-select")).toHaveText("Automatic (Transfer out)");
      await page.keyboard.press("Escape");
      // A payment to someone else is a Transfer out, the restored one too: never Internal.
      const payments = ["d1".repeat(32), "d2".repeat(32)].map((txid) => page.locator(`button[data-txid="${txid}"]`));
      for (const [filter, count] of [["transferOut", 1], ["internal", 0]] as const) {
        await page.getByTestId("tx-tax").click();
        await page.getByTestId(`tx-tax-${filter}`).click();
        for (const row of payments) await expect(row).toHaveCount(count);
      }
      await page.getByTestId("tx-tax").click();
      await page.getByTestId("tx-tax-all").click();
      await page.getByTestId("tx-category-shielded").click();
      await expect(page.locator('button[data-txid="shielded:sent:sh-2"]')).toHaveCount(1);
      await expect(page.locator('button[data-txid^="shielded:sent:sh-paid-"]')).toHaveCount(0);
      expect(errors).toEqual([]);
    });
  }

  for (const theme of THEMES) {
    test(`undated Shielded rows are under Date unknown at the end, their windows in their details (${theme})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl("shielded-bounded", theme));
      await page.getByTestId("toolbar").waitFor();
      await expect(page.getByTestId("overview-group-0").locator(".tx-group-day")).toHaveText("October 4");
      await expect(page.getByTestId("overview-group-0").locator(".tx-row-title").filter({ hasText: /^Shield$/ })).not.toHaveCount(0);
      await expect(page.getByTestId("overview-group-1").locator(".tx-group-day")).toHaveText("September 26");
      const unknown = page.getByTestId("overview-group-2");
      await expect(unknown).toHaveAccessibleName("Date unknown");
      await expect(unknown).toContainText("Sent from Shielded");
      // The spend that moved only change: its amount is not known, never "0.00".
      const spend = page.locator('button[data-txid="shielded:spend:sh-change-spend"]');
      await expect(spend).toContainText("Paid from Shielded");
      await expect(spend).toContainText("Amount not known");
      await expect(spend).not.toContainText("0.00");
      await spend.click();
      await expect(page.getByTestId("source-detail-amount")).toHaveCount(0);
      await expect(page.getByTestId("source-detail-amount-unknown")).toBeVisible();
      await expect(page.getByTestId("source-detail-when")).toContainText("Oct 5, 2026");
      await page.keyboard.press("Escape");

      await page.locator('button[data-txid="shielded:sent:sh-bounded-sent"]').click();
      await expect(page.getByTestId("source-detail-title")).toHaveText("Sent from Shielded");
      await expect(page.getByTestId("source-detail-when")).toContainText("After Oct 4, 2026");
      await expect(page.getByTestId("source-detail-fee")).toContainText("0.00211");
      await expect(page.getByTestId("source-detail-counterparty")).toContainText("tdash1zxyz");
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }

  test("a Platform-address receipt shows the address it changed", async ({ page }) => {
    await activity(page);
    await page.locator('button[data-txid="platform:incoming:pa-2"]').click();
    await expect(page.getByTestId("source-detail-title")).toHaveText("Received on Platform");
    await expect(page.getByTestId("source-detail-amount")).toContainText("0.1");
    await expect(page.getByTestId("source-detail-status")).toHaveText("Confirmed");
    await expect(page.getByTestId("source-detail-address")).toContainText("Platform address");
    await expect(page.getByTestId("source-detail-address").locator("bdi[title]")).toHaveAttribute("title", "tdash1q8u4e2c7y5v9nmp3dfz0ht6l2wrk8s4xj7ga5c9e3v0u6y2pnt4qk5m8zr");
    await expect(page.getByTestId("source-detail-block")).toHaveCount(0);
  });

  test("a move to the Dash wallet shows its Core address and fee; the one it replaced has no amount", async ({ page }) => {
    await activity(page, "platform-replaced");
    await page.locator('button[data-txid="platform:moveToCore:pm-retry"]').click();
    await expect(page.getByTestId("source-detail-title")).toHaveText("Withdraw");
    await expect(page.getByTestId("source-detail-amount")).toContainText("0.29998");
    await expect(page.getByTestId("source-detail-to")).toContainText("tdash1");
    await expect(page.getByTestId("source-detail-fee")).toContainText("0.00002");
    await page.keyboard.press("Escape");

    await page.locator('button[data-txid="platform:moveToCore:pm-old:replaced"]').click();
    await expect(page.getByTestId("source-detail-title")).toHaveText("Withdraw");
    await expect(page.getByTestId("source-detail-status")).toHaveText("Replaced by a retry");
    await expect(page.getByTestId("source-detail-status")).not.toHaveClass(/is-problem/);
    await expect(page.getByTestId("source-detail-amount")).toHaveCount(0);
  });

  for (const theme of THEMES) {
    test(`a group that names no winner says so on every row, its debit on the newest only (${theme})`, async ({ page }) => {
      const errors = await activity(page, "platform-settled-unknown", theme);
      const settled = "Settled with another payment or move";
      const text = "Only one of this move and another one from the same Platform addresses went through. Check your Platform balance and Dash wallet before moving again.";
      await expect(page.locator('button[data-txid$=":unknown"]')).toHaveCount(4);
      for (const id of ["pm-exit2", "pm-exit1", "pm-move", "pm-old"]) {
        const row = page.locator(`button[data-txid="platform:moveToCore:${id}:unknown"]`);
        await expect(row).toContainText(settled);
        await expect(row).not.toContainText("Replaced by a retry");
        await expect(row).not.toContainText("Not accepted");
      }
      for (const [id, shown] of [["pm-exit2", 1], ["pm-exit1", 0], ["pm-move", 1], ["pm-old", 0]] as const)
        await expect(page.locator(`button[data-txid="platform:moveToCore:${id}:unknown"] .tx-row-amount`)).toHaveCount(shown);
      // The top-up that did not land is not part of the doubt.
      await expect(page.locator('button[data-txid="platform:toIdentity:pt-topup"]')).toContainText("Top Up");
      await page.screenshot({ path: test.info().outputPath(`${theme}-activity-settled-unknown.png`), animations: "disabled", caret: "hide" });

      await page.locator('button[data-txid="platform:moveToCore:pm-old:unknown"]').click();
      await expect(page.getByTestId("source-detail-title")).toHaveText(settled);
      await expect(page.getByTestId("source-detail-status")).toHaveText(text);
      await expect(page.getByTestId("source-detail-status")).not.toHaveClass(/is-problem/);
      await expect(page.getByTestId("source-detail-amount")).toHaveCount(0);
      await page.screenshot({ path: test.info().outputPath(`${theme}-activity-settled-unknown-older.png`), animations: "disabled", caret: "hide" });
      await page.keyboard.press("Escape");

      await page.locator('button[data-txid="platform:moveToCore:pm-move:unknown"]').click();
      await expect(page.getByTestId("source-detail-status")).toHaveText(text);
      await expect(page.getByTestId("source-detail-amount")).toContainText("0.3");
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }

  test("a failed Shielded payment reads the same word in its details as on its row", async ({ page }) => {
    await activity(page);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      s.activity = s.activity.map((a) => (a.id === "sh-2" ? { ...a, status: "failed" as const } : a));
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
    });
    const row = page.locator('button[data-txid="shielded:sent:sh-2"]');
    await expect(row).toContainText("Not accepted");
    await row.click();
    await expect(page.getByTestId("source-detail-status")).toHaveText("Not accepted");
    await expect(page.getByTestId("source-detail-status")).toHaveClass(/is-problem/);
  });

  for (const theme of THEMES) {
    test(`a refused Shielded payment whose funds stay held may still go through, and offers no retry (${theme})`, async ({ page }) => {
      const errors = await activity(page, "funded", theme);
      const refuse = (status: "pending" | "failed", refusal: "held" | "released") =>
        page.evaluate(
          ([status, refusal]) => {
            const f = window.__dwFixture!;
            const s = f.world.pending.shielded!;
            s.activity = s.activity.map((a) => (a.id === "sh-2" ? { ...a, blockHeight: null, status, refusal } : a));
            f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
          },
          [status, refusal] as const,
        );
      await refuse("pending", "held");
      const held = page.locator('button[data-txid="shielded:sent:sh-2:mayland"]');
      await expect(held).toContainText("May still go through");
      await expect(held).not.toContainText("Not accepted");
      await expect(held).toContainText("\u22120.1");
      await held.click();
      const sheet = page.getByTestId("source-detail");
      await expect(page.getByTestId("source-detail-status")).toHaveText("May still go through");
      await expect(page.getByTestId("source-detail-status")).not.toHaveClass(/is-problem/);
      await expect(page.getByTestId("source-detail-amount")).toContainText("\u22120.1");
      await expect(page.getByTestId("source-detail-refusal")).toContainText("but still may");
      await expect(page.getByTestId("source-detail-refusal")).toContainText("Don't send it again");
      await expect(page.getByTestId("source-detail-refusal")).toContainText("(0.1002 tDASH)");
      await expect(page.getByTestId("source-detail-refusal")).toContainText("stay held until it goes through or no longer can");
      await expect(page.getByTestId("source-detail-refusal")).not.toContainText("the funds become spendable again");
      await expect(sheet.getByRole("button", { name: /retry|try again|send again|pay again/i })).toHaveCount(0);
      expect(await seriousAxeViolations(page)).toEqual([]);

      // Released while its details are open: the same record, now not accepted.
      await refuse("failed", "released");
      await expect(page.getByTestId("source-detail-status")).toHaveText("Not accepted");
      await expect(page.getByTestId("source-detail-status")).toHaveClass(/is-problem/);
      await expect(page.getByTestId("source-detail-refusal")).toHaveText("This payment can no longer go through. Its Shielded funds are spendable again.");
      await page.keyboard.press("Escape");
      await expect(page.locator('button[data-txid="shielded:sent:sh-2"]')).toContainText("Not accepted");
      expect(errors).toEqual([]);
    });
  }

  test("says so when the record leaves the list while its details are open", async ({ page }) => {
    await activity(page);
    await page.locator('button[data-txid="shielded:received:sh-3"]').click();
    await expect(page.getByTestId("source-detail-memo")).toContainText("Lunch");
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.activity = f.world.pending.shielded!.activity.filter((a) => a.id !== "sh-3");
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
    });
    await expect(page.getByTestId("source-detail-gone")).toHaveText("This activity is no longer listed.");
  });
});

for (const theme of FUNCTIONAL_THEMES)
  test(`a receipt worth less than a duff never reads as zero: the list says "<0.0001", and the table, Core's columns, does not list it (${theme})`, async ({ page }) => {
    const errors = await activity(page, "fiat-testnet-home-rows", theme);
    const listed = page.locator('.tx-row[data-txid$=":pa-dust-2"]');
    await expect(listed.locator(".tx-row-amount")).toHaveText(/^\u2066<0\.0001\u2069/);
    await expect(listed.locator(".tx-row-fiat")).toHaveText("\u2066< $0.01\u2069");
    await page.getByTestId("tx-mode-table").click();
    const table = page.getByTestId("tx-table");
    await expect(table.locator("tbody tr").first()).toBeVisible();
    await expect(table.locator('[data-txid$=":pa-dust-2"]')).toHaveCount(0);
    await expect(table.locator("td.num", { hasText: /^[+−-]?0\.0+$/ })).toHaveCount(0);
    expect(errors).toEqual([]);
  });
