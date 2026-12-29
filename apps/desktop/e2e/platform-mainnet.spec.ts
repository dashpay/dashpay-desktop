import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, openTransfer, trackPageErrors, transferSourceNotOffered } from "./helpers";
import { callsOf } from "./transfer";

// The Platform addresses' funds paths on mainnet. This version has them on (the engine's flag
// `platform_address_sends`): Receive ▸ Platform shows the address, Move and Pay are offered, Dash wallet
// → Platform and Shielded → Platform run, and a top-up can pay from Platform or Shielded. A build that
// keeps them off (`addressSendsOff=yes`) shows the plain line in place of each control, the held line
// while the addresses hold Dash, and a held move's exit. Each state is shot in light and dark.

const PAYEE = "dash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
// A made-up mainnet-style Platform address for the fixture's receive address: no funds are tied to it.
const RECEIVE = "dash1k9w4v7d2n8x3c5m0q6z8r2t4y6u8p0s2a4d6f8h0";
const OFF = "This version can move and send from Platform addresses on test networks only.";
const HELD = /^[\d.]+ DASH is on Platform\. It's still yours, but this version can only move it on test networks\.$/;
const EXIT =
  "An earlier payment or move from Platform hasn't finished. You can move these funds to your Dash wallet instead. Only one of the two can go through: if the move does, the earlier one doesn't.";

async function open(page: Page, scenario: string, theme: "light" | "dark" = "light", sendsOff = false) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, `&network=mainnet${sendsOff ? "&addressSendsOff=yes" : ""}`));
  await page.getByTestId("hero").waitFor();
  return errors;
}

async function shot(page: Page, name: string) {
  await fontsReady(page);
  await page.screenshot({ path: test.info().outputPath(`${name}.png`), animations: "disabled", caret: "hide" });
}

async function done(page: Page, errors: string[]) {
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
}

for (const theme of ["light", "dark"] as const) {
  test.describe(`Platform addresses on mainnet (${theme})`, () => {
    test("Receive ▸ Platform shows the address, its QR code and Copy", async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await page.evaluate((address) => void (window.__dwFixture!.world.pending.platform!.receive.address = address), RECEIVE);
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("receive-qr").waitFor();
      await page.getByTestId("platform-receive-toggle").click();
      await expect(page.getByTestId("platform-receive-address")).toHaveText(RECEIVE);
      await expect(page.getByTestId("platform-receive-qr")).toBeVisible();
      await expect(page.getByTestId("platform-receive-copy")).toBeEnabled();
      await expect(page.getByTestId("platform-receive-mainnet-off")).toHaveCount(0);
      await shot(page, `${theme}-receive-on`);
      expect(await callsOf(page, "platform_receive_address")).toBeGreaterThan(0);
      await done(page, errors);
    });

    test("Platform → Dash wallet offers Move", async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-mainnet-off")).toHaveCount(0);
      await expect(page.getByTestId("transfer-mainnet-exit")).toHaveCount(0);
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await page.getByTestId("transfer-to").click();
      await expect(page.getByTestId("transfer-picker-platform")).toHaveCount(0);
      await page.getByTestId("transfer-to").click();
      await shot(page, `${theme}-transfer-on`);
      await done(page, errors);
    });

    test("Pay to a Platform address offers the Platform send", async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").fill(PAYEE);
      await expect(page.getByTestId("platform-send-intro")).toBeVisible();
      await expect(page.getByTestId("pay-amount")).toBeVisible();
      await expect(page.getByTestId("platform-send-mainnet-off")).toHaveCount(0);
      // The From step offers Platform: it never reads "Not available on this network yet." for this payee.
      await expect(page.getByTestId("pay-from-platform")).not.toHaveAttribute("data-disabled");
      await expect(page.getByTestId("pay-from-platform-reason")).toHaveCount(0);
      await shot(page, `${theme}-pay-on`);
      await done(page, errors);
    });

    test("Dash wallet → Platform offers the add, and the lock is applied once", async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await openTransfer(page, "coreToPlatform");
      await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
      await page.getByTestId("transfer-to").click();
      await expect(page.getByTestId("transfer-picker-platform-chip")).toHaveCount(0);
      await page.getByTestId("transfer-to").click();
      await page.getByTestId("transfer-amount").fill("0.01");
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await shot(page, `${theme}-transfer-add-on`);
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId("platform-fund-go"));
      await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
      expect(await callsOf(page, "platform_fund")).toBe(1);
      await done(page, errors);
    });

    test("Shielded → Platform offers the move", async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await openTransfer(page, "shieldedToPlatform");
      await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
      await page.getByTestId("transfer-amount").fill("0.5");
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await shot(page, `${theme}-transfer-unshield-on`);
      await done(page, errors);
    });

    test("a top-up can pay from Platform or Shielded, and pays from Platform", async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl("dashpay-registered", theme, "&network=mainnet"));
      await page.getByTestId("toolbar").waitFor();
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
      await page.getByTestId("profile-top-up").click();
      await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "amount");
      await expect(page.getByTestId("topup-source-platform").locator("input")).not.toBeDisabled();
      await expect(page.getByTestId("topup-source-shielded").locator("input")).not.toBeDisabled();
      await page.getByTestId("topup-source-platform").click();
      await shot(page, `${theme}-topup-sources`);
      await page.getByTestId("topup-preset-5000000").click();
      await page.getByTestId("topup-next").click();
      await authorize(page, page.getByTestId("topup-pay"));
      await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
      expect(await callsOf(page, "credits_top_up_from_platform")).toBe(1);
      await done(page, errors);
    });
  });

  test.describe(`Platform addresses on mainnet, in a build that keeps them off (${theme})`, () => {
    test("Platform → Dash wallet says the balance is still there, and offers no Move", async ({ page }) => {
      const errors = await open(page, "funded", theme, true);
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-mainnet-off")).toHaveText(HELD);
      await expect(page.getByTestId("transfer-continue")).toHaveCount(0);
      await expect(page.getByTestId("transfer-amount")).toHaveCount(0);
      await page.getByTestId("transfer-to").click();
      await expect(page.getByTestId("transfer-picker-platform")).toHaveCount(0);
      await page.getByTestId("transfer-to").click();
      await shot(page, `${theme}-transfer-held-line`);
      expect(await callsOf(page, "platform_move_to_core_quote")).toBe(0);
      await done(page, errors);

      await page.getByTestId("transfer-from").click();
      await page.getByTestId("transfer-picker-core").click();
      await page.getByTestId("transfer-to").click();
      await expect(page.getByTestId("transfer-picker-platform-chip")).toHaveText("Test networks only");
    });

    test("an empty balance is not offered as the source", async ({ page }) => {
      const errors = await open(page, "platform-empty", theme, true);
      await transferSourceNotOffered(page, "platform");
      await shot(page, `${theme}-transfer-off`);
      await done(page, errors);
    });

    test("a held move is offered as its exit, and the screen falls back once it settles", async ({ page }) => {
      const errors = await open(page, "platform-move-failed-may-land", theme, true);
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-mainnet-exit")).toHaveText(EXIT);
      await expect(page.getByTestId("transfer-mainnet-rest")).toHaveCount(0);
      await expect(page.getByTestId("transfer-continue")).toHaveText("Move to Dash wallet");
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await shot(page, `${theme}-transfer-held-exit`);
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId("platform-move-go"));
      await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
      expect(await callsOf(page, "platform_move_to_core")).toBe(1);
      await done(page, errors);
    });

    test("a held move's details offer no Cancel: it waits for Platform", async ({ page }) => {
      const errors = await open(page, "platform-move-failed-may-land", theme, true);
      await page.getByTestId("sidebar-activity").click();
      await page.getByTestId("tx-list").waitFor();
      await page.locator('button[data-txid="platform:moveToCore:pm-held:mayland"]').click();
      await page.getByTestId("source-detail").waitFor();
      await expect(page.getByTestId("source-detail-status")).toHaveText("May still go through");
      await expect(page.getByTestId("source-detail-cancel")).toHaveCount(0);
      await shot(page, `${theme}-held-move-no-cancel`);
      expect(await callsOf(page, "platform_cancel_quote")).toBe(0);
      await done(page, errors);
    });

    test("a held move with more on the addresses names the rest", async ({ page }) => {
      const errors = await open(page, "platform-move-held-and-rest", theme, true);
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-mainnet-rest")).toHaveText("The rest of your Platform balance, 0.10 DASH, is still yours. This version can only move it on test networks.");
      await expect(page.getByTestId("transfer-mainnet-exit")).toHaveText(`${EXIT} The rest of your Platform balance, 0.10 DASH, is still yours. This version can only move it on test networks.`);
      // The exit takes the held move's inputs only (0.4, its fee included): the rest stays.
      await expect(page.getByTestId("transfer-amount")).toHaveValue("0.40");
      await shot(page, `${theme}-transfer-held-exit-rest`);
      await done(page, errors);
    });

    test("one hold of several records is one exit, counted, with one button", async ({ page }) => {
      const errors = await open(page, "platform-move-held-several", theme, true);
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-mainnet-exit")).toHaveText(/^2 payments or moves you made earlier from your Platform balance haven't finished, /);
      await expect(page.getByTestId("transfer-continue")).toHaveText("Move to Dash wallet");
      await expect(page.getByRole("button", { name: "Move to Dash wallet" })).toHaveCount(1);
      await shot(page, `${theme}-transfer-held-exit-several`);
      await done(page, errors);
    });

    test("Receive ▸ Platform shows the line, with no address, QR code or Copy", async ({ page }) => {
      const errors = await open(page, "funded", theme, true);
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("receive-qr").waitFor();
      await page.getByTestId("platform-receive-toggle").click();
      await expect(page.getByTestId("platform-receive-mainnet-off")).toHaveText("Platform addresses don't work on this network yet. Use your Dash address.");
      await expect(page.getByTestId("platform-receive-address")).toHaveCount(0);
      await expect(page.getByTestId("platform-receive-qr")).toHaveCount(0);
      await expect(page.getByTestId("platform-receive-copy")).toHaveCount(0);
      await shot(page, `${theme}-receive-off`);
      expect(await callsOf(page, "platform_receive_address")).toBe(0);
      await done(page, errors);
    });

    test("Pay to a Platform address shows the line, with no Max or Review", async ({ page }) => {
      const errors = await open(page, "funded", theme, true);
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").fill(PAYEE);
      await expect(page.getByTestId("platform-send-mainnet-off")).toHaveText(OFF);
      await expect(page.getByTestId("pay-max")).toHaveCount(0);
      await expect(page.getByTestId("pay-continue")).toHaveCount(0);
      await shot(page, `${theme}-pay-off`);
      expect(await callsOf(page, "platform_send_quote")).toBe(0);
      await done(page, errors);
    });
  });
}
