import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, openTransfer, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// Issue 809: a Shielded payment Platform refused at broadcast may still go through, so its notes
// stay held, out of the balance. Home's Shielded row, Pay from Shielded and Activity say so, and
// nothing offers "Try again" for it.

const SHIELDED_TO = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

/** Pay to a Shielded address: left to the wallet, Shielded pays. */
async function payFromShielded(page: Page) {
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(SHIELDED_TO);
  await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("pay-shielded-memo")).toBeVisible();
}

async function shot(page: Page, name: string) {
  const dir = process.env.DW_SHOTS;
  if (dir) {
    await fontsReady(page);
    await page.screenshot({ path: `${dir}/${name}.png` });
  }
}

async function open(page: Page, scenario: string, theme: Theme) {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme));
  await expect(page.getByTestId("hero-breakdown")).toBeVisible();
  return errors;
}

const heldRow = (page: Page, n: number) => page.locator(`button.tx-row[data-txid="shielded:sent:sh-held-${n}:mayland"]`);

test.describe("Shielded funds held for a payment that may still go through", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`Home, Pay from Shielded and Activity explain one hold (${theme})`, async ({ page }) => {
      const errors = await open(page, "shielded-held", theme);
      const row = page.getByTestId("breakdown-shielded");
      await expect(row.locator(".breakdown-subtitle")).toBeEmpty();
      await expect(row).toHaveAttribute("tabindex", "0");
      await row.focus();
      await expect(row.getByRole("tooltip")).toContainText("held for a payment");
      await shot(page, `${theme}-home-held-one`);

      await payFromShielded(page);
      await expect(page.getByTestId("pay-shielded-held")).toContainText(
        "is held for a payment that may still go through. If the network shows it can no longer go through, the amount comes back to your Shielded balance. DashPay Desktop keeps checking while it's open.",
      );
      await expect(page.getByTestId("pay-address-form")).not.toContainText(/try again/i);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await shot(page, `${theme}-send-held-one`);

      await page.getByTestId("sidebar-activity").click();
      await page.getByTestId("tx-list").waitFor();
      await expect(heldRow(page, 1)).toContainText("May still go through");
      await expect(heldRow(page, 1)).not.toContainText("Not accepted");
      await shot(page, `${theme}-activity-held`);
      await heldRow(page, 1).click();
      await expect(page.getByTestId("source-detail-status")).toHaveText("May still go through");
      await expect(page.getByTestId("source-detail")).not.toContainText(/try again/i);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await shot(page, `${theme}-activity-held-detail`);
      expect(errors).toEqual([]);
    });

    test(`two holds are counted (${theme})`, async ({ page }) => {
      const errors = await open(page, "shielded-held-two", theme);
      const row = page.getByTestId("breakdown-shielded");
      await expect(row).toHaveAttribute("tabindex", "0");
      await row.focus();
      await expect(page.getByRole("tooltip")).toContainText("held for 2 payments");
      await shot(page, `${theme}-home-held-two`);
      await payFromShielded(page);
      await expect(page.getByTestId("pay-shielded-held")).toContainText("is held for 2 payments that may still go through. If the network shows one can no longer go through, its part comes back to your Shielded balance.");
      await shot(page, `${theme}-send-held-two`);
      expect(errors).toEqual([]);
    });
  }

  test("nothing held: the Shielded row and Pay's form are as before", async ({ page }) => {
    await open(page, "funded", "light");
    await expect(page.getByTestId("breakdown-shielded").locator("[role=tooltip]")).toHaveCount(0);
    await payFromShielded(page);
    await expect(page.getByTestId("pay-shielded-held")).toHaveCount(0);
  });

  test("discreet mode keeps the held amount to itself", async ({ page }) => {
    await open(page, "shielded-held", "light");
    await page.getByTestId("hero-amount").click();
    await expect(page.getByTestId("breakdown-shielded").locator("[role=tooltip]")).toHaveCount(0);
    await expect(page.getByTestId("breakdown-shielded")).not.toContainText("held");
  });

  test("the hold's line clears once the hold ends, with no restart", async ({ page }) => {
    await open(page, "shielded-held", "light");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("held for a payment");
    // A scan that sees the held notes spent: the spend is still listed, holding nothing.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      s.held = s.held!.map((h) => ({ ...h, credits: "0" }));
      s.heldCredits = "0";
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await expect(page.getByTestId("breakdown-shielded").locator("[role=tooltip]")).toHaveCount(0);
  });

  for (const theme of FUNCTIONAL_THEMES) {
    test(`a held pool-floor refusal explains the pool floor and hold instead of generic pending (${theme})`, async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await page.evaluate(() => {
        window.__dwFixture!.world.pending.shielded!.poolTooSmallHeld = true;
      });
      await openTransfer(page, "shieldedToCore");
      await page.getByTestId("transfer-amount").fill("0.1");
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId("shielded-go"));
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Shielded pool too small");
      await expect(page.getByTestId("shielded-outcome-text")).toContainText("Not enough people use Shielded yet for this.");
      await expect(page.getByTestId("shielded-outcome-text")).toContainText("returns to Shielded once it's safe");
      await expect(page.getByTestId("shielded-outcome-text")).toContainText("Don't send it again until it's back.");
      await expect(page.getByTestId("shielded-outcome-text")).not.toContainText("try again later");
      await expect(page.getByTestId("shielded-outcome-title")).not.toHaveText("Not confirmed yet");
      expect(await seriousAxeViolations(page)).toEqual([]);
      await shot(page, `${theme}-shielded-pool-floor-held`);
      await page.getByTestId("shielded-done").click();
      await expect(page.getByTestId("breakdown-shielded")).toContainText("held for a payment");
      expect(errors).toEqual([]);
    });
  }

  test("a generic pending payment from Shielded closes with do-not-resend guidance in the toast and Activity detail", async ({ page }) => {
    const errors = await open(page, "funded", "light");
    await page.evaluate(() => {
      window.__dwFixture!.world.pending.shielded!.next = "unknown";
    });
    await payFromShielded(page);
    await page.getByTestId("pay-amount").fill("0.1");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-sheet")).toHaveCount(0);
    await expect(page.locator(".toast")).toHaveText("Sending… Don't send it again: Activity shows it until it's confirmed.");
    // It may still go through: Pay's form clears, so Review can't send it again as it stood.
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await page.getByTestId("sidebar-activity").click();
    const row = page.locator('[data-txid^="shielded:sent:"]').first();
    await expect(row).toContainText("Sending…");
    await expect(row).toContainText("Pending");
    await row.click();
    await expect(page.getByTestId("source-detail-title")).toHaveText("Sending…");
    await expect(page.getByTestId("source-detail-status")).toHaveText("Pending");
    await expect(page.getByTestId("source-detail-pending-note")).toHaveText("Don't send it again: Activity shows it until it's confirmed.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
});
