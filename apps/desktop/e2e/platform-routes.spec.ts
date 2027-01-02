import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { armed, authorize, finishFromBalance, fixtureUrl, openTransfer, pendingCaption, platformMoveWhy, trackPageErrors } from "./helpers";

// 0.2 X1b slice 1 on the fixture backend: Receive on Platform, and Pay ▸ To an address paying a
// Platform address from the Platform balance (quote with the fee bound, Max, confirm, outcomes,
// the shared hold, refused recipients). The rules are unit-tested (platform/send, fixture/pending).

const PAYEE = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("hero").waitFor();
  return errors;
}

const approvalUsed = (page: Page) => page.evaluate(() => window.__dwFixture!.world.grants.some((g) => g.used));

async function payTo(page: Page, address: string) {
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(address);
  await page.locator("[data-testid=platform-send-intro], [data-testid=platform-send-empty]").first().waitFor();
}

test.describe("Receive on Platform", () => {
  test("is collapsed, and shows the bare Platform address with a QR and Copy once opened", async ({ page }) => {
    const errors = await open(page, "funded");
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("receive-qr").waitFor();
    await expect(page.getByTestId("platform-receive-address")).toBeHidden();
    await page.getByTestId("platform-receive-toggle").click();
    await expect(page.getByTestId("platform-receive-address")).toHaveText("tdash1k9w4v7d2n8x3c5m0q6z8r2t4y6u8p0s2a4d6f8h0");
    await expect(page.getByTestId("platform-receive-qr")).toBeVisible();
    await expect(page.getByTestId("platform-receive-copy")).toBeEnabled();
    await expect(page.getByTestId("platform-receive-warning")).toContainText("cannot pay this address");
    // One read of the Platform addresses when it opens.
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_addresses_sync").length)).toBe(1);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test("is not shown while the build has no Platform addresses", async ({ page }) => {
    await page.goto(fixtureUrl("pools-absent", "light"));
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("receive-qr").waitFor();
    await expect(page.getByTestId("platform-receive")).toHaveCount(0);
  });
});

test.describe("Pay from Platform", () => {
  test("pays a Platform address: the fee and its band, the confirm, the result and Activity", async ({ page }) => {
    const errors = await open(page, "funded");
    await payTo(page, PAYEE);
    await expect(page.getByTestId("platform-send-intro")).toBeVisible();
    await expect(page.getByTestId("pay-label")).toHaveCount(0);
    await expect(page.getByTestId("pay-advanced")).toHaveCount(0);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-fee-line")).toHaveText("Platform fee usually about 0.000065 tDASH");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("platform-send-confirm-to")).toHaveText(PAYEE);
    await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText("0.01 tDASH");
    // The grant binds the amount and the transfer's fee bound: "up to", whatever the fee's address holds.
    await expect(page.getByTestId("platform-send-confirm")).toContainText("Platform fee, up to");
    await expect(page.getByTestId("platform-send-confirm-fee")).toHaveText("0.000715 tDASH");
    await expect(page.getByTestId("platform-send-confirm-fee-source")).not.toBeEmpty();
    await expect(page.getByTestId("platform-send-confirm")).toContainText("Total, up to");
    await expect(page.getByTestId("platform-send-confirm-total")).toHaveText("0.010715 tDASH");
    await expect(page.getByTestId("platform-send-retry-note")).toHaveCount(0);
    await expect(page.getByTestId("platform-send-fee-source")).toContainText("usually about 0.000065 tDASH, and at most 0.000715 tDASH.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    await expect(page.getByTestId("platform-send-outcome-text")).toContainText("About 0.010065 tDASH left your Platform balance");
    await page.getByTestId("platform-send-done").click();
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.getByText("Sent to a Platform address")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("Platform Pay closes during submission and sends exactly once", async ({ page }) => {
    await open(page, "funded");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("platform_send"));
    const sheet = page.getByTestId("platform-send-sheet");
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-body")).toHaveAttribute("data-step", "running");
    await expect(sheet.getByRole("button", { name: "Close", exact: true })).toBeEnabled();
    await sheet.getByRole("button", { name: "Close", exact: true }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await release.evaluate((resume) => resume());
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await page.getByTestId("sidebar-activity").click();
    await expect(page.getByText("Sent to a Platform address")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send"))).toHaveLength(1);
  });

  test("ROW73 a send that leaves less than its amount shows no refusal behind its result, and Done starts a new payment", async ({ page }) => {
    await open(page, "funded");
    await payTo(page, PAYEE);
    // 0.25 of the 0.4 Platform balance: what is left could not pay the same amount again.
    await page.getByTestId("pay-amount").fill("0.25");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    // The payment's events reach the form behind the result: wait until the app is quiet again.
    const calls = () => page.evaluate(() => [...window.__dwFixture!.calls]);
    const at = (await calls()).lastIndexOf("platform_send");
    expect(at).toBeGreaterThanOrEqual(0);
    let last = -1;
    await expect
      .poll(
        async () => {
          const n = (await calls()).length;
          const quiet = n === last;
          last = n;
          return quiet;
        },
        { intervals: [750], timeout: 15_000 },
      )
      .toBe(true);
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await expect(page.locator(".field-error")).toHaveCount(0);
    // A send that went ends the form at once.
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
    await page.getByTestId("platform-send-done").click();
    await expect(page.getByTestId("platform-send-sheet")).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    expect((await calls()).filter((c) => c === "platform_send")).toHaveLength(1);
  });

  test("Max sends everything and says the fee comes out of the amount", async ({ page }) => {
    await open(page, "funded");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-fee-line")).toHaveText("Platform fee usually about 0.000065 tDASH, from the amount");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText("0.40 tDASH, everything");
    await expect(page.getByTestId("platform-send-confirm-fee")).toHaveText("usually about 0.000065 tDASH");
    await expect(page.getByTestId("platform-send-confirm-fee-source")).toHaveCount(0);
    await expect(page.getByTestId("platform-send-confirm-recipient")).toHaveText("0.399935 tDASH");
    await expect(page.getByTestId("platform-send-confirm-total")).toHaveText("0.40 tDASH");
    await expect(page.getByText("Recipient gets, about")).toBeVisible();
    await expect(page.getByTestId("platform-send-fee-from-amount")).toContainText("so the recipient gets a little less");
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    // The send emptied the balance: the result stays until it is closed.
    await page.getByTestId("platform-send-done").click();
    await expect(page.getByTestId("platform-send-sheet")).toHaveCount(0);
  });

  test("an unanswered send waits for Platform, and holds the next send and Move until it settles", async ({ page }) => {
    await open(page, "platform-send-pending");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Waiting for Platform");
    await expect(page.getByTestId("platform-send-outcome-text")).toContainText("Don't pay again");
    await page.getByTestId("platform-send-done").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(page.getByTestId("pay-problem")).toContainText("isn't confirmed yet");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("platform-card")).toHaveCount(0);
    const platform = page.getByTestId("breakdown-platform");
    await expect(platform.locator(".amount-number")).toHaveText("0.40");
    await expect(platform.locator(".breakdown-subtitle")).toHaveText("Outgoing pending · cached balance");
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
    // Transfer from Platform waits, says why, and links to Activity.
    expect(await platformMoveWhy(page)).toBeTruthy();
    await openTransfer(page, "platformToCore");
    await page.getByTestId("platform-move-view").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await page.getByTestId("tx-list").waitFor();

    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const send = f.world.pending.platform!.activity.find((op) => op.kind === "send" && op.state === "pending")!;
      f.landPlatformSend(send.id);
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
    });
    await page.getByTestId("sidebar-home").click();
    await expect(platform.locator(".amount-number")).toHaveText("0.3899");
    await expect(platform.locator(".breakdown-subtitle")).toBeEmpty();
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.03 tDASH");
  });

  test("a send that did not go through in time says it may still go through, keeps the form, and shows in Activity", async ({ page }) => {
    await open(page, "platform-send-failed");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Did not go through");
    await expect(page.getByTestId("platform-send-outcome-text")).toContainText("may still go through");
    await expect(page.getByTestId("platform-send-view")).toBeVisible();
    await expect(page.getByTestId("platform-send-retry")).toHaveText("Retry this payment");
    // The form keeps what was typed.
    await page.getByTestId("platform-send-done").click();
    await expect(page.getByTestId("pay-address")).toHaveValue(PAYEE);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.01");
    // Activity shows it as unconfirmed, never as not accepted.
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.getByText("Sent to a Platform address")).toBeVisible();
    await expect(page.getByText("May still go through")).toBeVisible();
    await expect(page.getByText("Not accepted")).toHaveCount(0);
  });

  test("a payment that is not the held one is refused on the form, before any passphrase", async ({ page }) => {
    await open(page, "platform-send-failed");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Did not go through");
    await page.getByTestId("platform-send-done").click();
    await page.getByTestId("pay-address").fill("tdash1sq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
    await page.getByTestId("platform-send-intro").waitFor();
    await expect(page.getByTestId("pay-problem")).toContainText("Wait for it, or retry that same payment");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  });

  test("Retry this payment quotes the same payment again and sends it once", async ({ page }) => {
    await open(page, "platform-send-failed");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Did not go through");
    await page.getByTestId("platform-send-retry").click();
    await expect(page.getByTestId("platform-send-confirm-to")).toHaveText(PAYEE);
    await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText("0.01 tDASH");
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send").length)).toBe(2);
    await page.getByTestId("platform-send-done").click();
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.getByText("Replaced by a retry")).toBeVisible();
    await expect(page.getByText("May still go through")).toHaveCount(0);
  });

  test("a held send that failed by height shows as 'May still go through' in Activity, also in a fresh session", async ({ page }) => {
    await open(page, "platform-send-failed-may-land");
    const activity = async () => {
      await page.getByTestId("sidebar-activity").click();
      await page.getByTestId("tx-list").waitFor();
      await expect(page.getByText("Sent to a Platform address")).toBeVisible();
      await expect(page.getByText("May still go through")).toBeVisible();
      await expect(page.getByText("Not accepted")).toHaveCount(0);
    };
    await activity();
    await page.reload();
    await page.getByTestId("hero").waitFor();
    await activity();
  });

  test("the held send's exact retry is quoted and sent once from the form", async ({ page }) => {
    await open(page, "platform-send-failed-may-land");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send").length)).toBe(1);
  });

  test("Retry this payment after the held send landed pays once and says the payment went through", async ({ page }) => {
    await open(page, "platform-send-failed");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Did not go through");
    // Platform takes the held payment after all, before Activity has been read again.
    const credits = () => page.evaluate(() => window.__dwFixture!.world.pending.platform!.addresses.reduce((n, a) => n + BigInt(a.credits), 0n).toString());
    await page.evaluate(() => {
      const p = window.__dwFixture!.world.pending.platform!;
      window.__dwFixture!.landPlatformSend(p.activity.find((a) => a.kind === "send")!.id);
    });
    expect(await credits()).toBe("38993500000");
    await page.getByTestId("platform-send-retry").click();
    await expect(page.getByTestId("platform-send-retry-note")).toHaveText("This retries your earlier payment. If that one went through, nothing more is sent.");
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    await expect(page.getByTestId("platform-send-outcome-text")).toContainText("left your Platform balance");
    // Paid once: the recipient's debit was taken by the landed send only.
    expect(await credits()).toBe("38993500000");
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter((a) => a.kind === "send").map((a) => a.state))).toEqual(["done"]);
  });

  test("a payment whose fee source changed since its review is refused unsigned, and reviewing it again names the new one", async ({ page }) => {
    await open(page, "funded");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    const [first, second] = await page.evaluate(() => window.__dwFixture!.world.pending.platform!.addresses.map((a) => a.address));
    await expect(page.getByTestId("platform-send-confirm-fee-source")).toHaveText(first);
    // A payment to the other address while Confirm is open makes it the better fee source.
    await page.evaluate(() => {
      window.__dwFixture!.world.pending.platform!.addresses[1].credits = "50000000000";
    });
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-refusal")).toHaveText("Balances changed since you reviewed this payment; review it again.");
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter((a) => a.kind === "send").length)).toBe(0);
    await page.getByTestId("platform-send-refused-back").click();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("platform-send-confirm-fee-source")).toHaveText(second);
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter((a) => a.kind === "send").length)).toBe(1);
  });

  test("a result sheet follows Activity: the held payment went through, so no Retry is offered", async ({ page }) => {
    await open(page, "platform-send-failed");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-retry")).toBeVisible();
    await page.evaluate(() => {
      const p = window.__dwFixture!.world.pending.platform!;
      window.__dwFixture!.landPlatformSend(p.activity.find((a) => a.kind === "send")!.id);
      // The engine's signal that Platform activity changed.
      const w = window.__dwFixture!.world;
      window.__dwFixture!.emit({ kind: "platform", network: w.launch.network.dirName, walletId: w.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
    });
    await expect(page.getByTestId("platform-send-outcome-text")).toHaveText("Dash Platform confirmed the payment.");
    await expect(page.getByTestId("platform-send-retry")).toHaveCount(0);
  });

  test("the form offers Retry that payment for an earlier payment that may still go through, also after a reload", async ({ page }) => {
    await open(page, "platform-send-failed-may-land");
    await payTo(page, PAYEE);
    await expect(page.getByTestId("platform-send-earlier")).toContainText(`An earlier payment of 0.01 tDASH to ${PAYEE} may still go through.`);
    await page.reload();
    await page.getByTestId("hero").waitFor();
    await payTo(page, PAYEE);
    await expect(page.getByTestId("platform-send-earlier")).toContainText("may still go through");
    await page.getByTestId("platform-send-retry-held").click();
    await expect(page.getByTestId("platform-send-confirm-to")).toHaveText(PAYEE);
    await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText("0.01 tDASH");
    await expect(page.getByTestId("platform-send-retry-note")).toBeVisible();
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send").length)).toBe(1);
    await page.getByTestId("platform-send-done").click();
    await expect(page.getByTestId("platform-send-earlier")).toHaveCount(0);
  });

  test("a held move leaves Move offered, and moving again goes through", async ({ page }) => {
    await open(page, "platform-move-failed-may-land");
    await openTransfer(page, "platformToCore");
    await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    await expect(page.getByTestId("platform-move-view")).toHaveCount(0);
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
  });

  test("a held send has no Home card, and the move Transfer offers is its exit", async ({ page }) => {
    await open(page, "platform-send-failed-may-land");
    await expect(page.getByTestId("platform-card-send-held")).toHaveCount(0);
    await expect(page.getByTestId("platform-card")).toHaveCount(0);
    await openTransfer(page, "platformToCore");
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("platform-move-exit-send")).toContainText("may still go through");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_move_to_core").length)).toBe(0);
  });

  test("a held move refuses Pay from Platform with the move's own way out", async ({ page }) => {
    await open(page, "platform-move-failed-may-land");
    await payTo(page, PAYEE);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-problem")).toHaveText("A move to your Dash wallet may still go through. Wait for it, or move again from Transfer.");
    await expect(page.getByTestId("platform-send-earlier")).toHaveCount(0);
  });

  test("a held send keeps Pay from Platform back", async ({ page }) => {
    await open(page, "platform-send-held");
    await payTo(page, PAYEE);
    await expect(page.getByTestId("pay-problem")).toContainText("isn't confirmed yet");
    await expect(page.getByTestId("platform-send-waiting-view")).toBeVisible();
  });

  test("an empty Platform balance says paying from the Dash wallet is not supported", async ({ page }) => {
    await open(page, "platform-empty");
    await payTo(page, PAYEE);
    await expect(page.getByTestId("platform-send-empty")).toHaveText(/Platform balance is empty/);
    await expect(page.getByTestId("pay-max")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toHaveCount(0);
  });

  test("refuses one of the wallet's own addresses and an amount below the minimum; a shielded address stays refused", async ({ page }) => {
    await open(page, "funded");
    await payTo(page, "tdash1k9w4v7d2n8x3c5m0q6z8r2t4y6u8p0s2a4d6f8h0");
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-problem")).toHaveText("This is one of your own Platform addresses.");
    await page.getByTestId("pay-address").fill(PAYEE);
    await page.getByTestId("pay-amount").fill("0.000001");
    await expect(page.getByTestId("pay-problem")).toContainText("must be at least");
    await page.getByTestId("pay-address").fill(SHIELDED);
    await expect(page.getByTestId("pay-recipient").getByText("This is a shielded address.")).toBeVisible();
    await expect(page.getByTestId("platform-send-intro")).toHaveCount(0);
  });
});

test.describe("Home", () => {
  test("Add from Dash wallet: quote, confirm, applied", async ({ page }) => {
    const errors = await open(page, "funded");
    await openTransfer(page, "coreToPlatform");
    await expect(page.getByTestId("platform-fund-intro")).toBeVisible();
    await page.getByTestId("transfer-amount").fill("0.5");
    await page.getByTestId("transfer-continue").click();
    const confirm = page.getByTestId("platform-fund-confirm");
    await expect(page.getByTestId("platform-fund-confirm-rows")).toContainText(/From\s*Dash\s*To/);
    await expect(page.getByTestId("platform-fund-confirm-to-label")).toHaveText("Your Platform address");
    const to = page.getByTestId("platform-fund-confirm-to");
    await expect(to.locator("bdi")).toHaveAttribute("title", "tdash1k9w4v7d2n8x3c5m0q6z8r2t4y6u8p0s2a4d6f8h0");
    await expect(to.getByRole("button", { name: "Copy address" })).toBeVisible();
    // The address sits on its own line, below its name, never run into it.
    const [label, address] = [await page.getByTestId("platform-fund-confirm-to-label").boundingBox(), await to.boundingBox()];
    expect(address!.y).toBeGreaterThanOrEqual(label!.y + label!.height);
    await expect(confirm.getByTestId("platform-fund-confirm-total")).toContainText("0.500412");
    await expect(confirm).toContainText("Platform fee");
    await expect(confirm).toContainText(/You’ll receive (about|at least)/);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("platform-fund-go"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    await expect(page.getByTestId("platform-fund-body")).toContainText("New balance");
    await page.getByTestId("platform-fund-done").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await expect(pendingCaption(page, "platform")).not.toHaveText(/pending/);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_fund").length)).toBe(1);
    expect(errors).toEqual([]);
  });

  test("an add whose approval ended after the lock says so and finishes the same lock", async ({ page }) => {
    const errors = await open(page, "paddr-fund-approval-ended");
    await openTransfer(page, "coreToPlatform");
    await page.getByTestId("transfer-amount").fill("0.5");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("platform-fund-go"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText("Not added yet");
    await expect(page.getByTestId("platform-fund-outcome-text")).toHaveText(
      "0.50 tDASH isn't added yet. Choose Finish: it adds the same Dash, not more.",
    );
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("platform-fund-outcome-finish"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    await page.getByTestId("platform-fund-done").click();
    await expect(pendingCaption(page, "platform")).not.toHaveText(/pending/);
    const calls = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_fund" || c === "resume_platform_fund"));
    expect(calls).toEqual(["platform_fund", "resume_platform_fund"]);
    expect(errors).toEqual([]);
  });

  test("a Finish refused before its apply offers Finish on the same lock again", async ({ page }) => {
    const errors = await open(page, "paddr-fund-resume-ended");
    await authorize(page, () => finishFromBalance(page, "platform"));
    await expect(page.getByTestId("platform-fund-refusal")).toHaveText(
      "0.50 tDASH isn't added yet. Choose Finish: it adds the same Dash, not more.",
    );
    await expect(page.getByTestId("platform-fund-refused-back")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("platform-fund-refused-finish"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    await page.getByTestId("platform-fund-done").click();
    await expect(pendingCaption(page, "platform")).not.toHaveText(/pending/);
    const calls = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_fund" || c === "resume_platform_fund"));
    expect(calls).toEqual(["resume_platform_fund", "resume_platform_fund"]);
    expect(errors).toEqual([]);
  });

  test("credits moved from Shielded read as Unshield in Activity, never as sent or received", async ({ page }) => {
    const errors = await open(page, "paddr-from-shielded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    const row = page.locator('[data-txid="platform:fromShielded:from-shielded-5a5a"]');
    await expect(row).toContainText("Unshield");
    await expect(row).not.toContainText("Received");
    await expect(row).not.toContainText("Sent");
    expect(errors).toEqual([]);
  });

  test("a lock waiting for its proof is pending on Platform's row, with no card and no Finish", async ({ page }) => {
    const errors = await open(page, "paddr-fund-proof-waiting");
    await expect(pendingCaption(page, "platform")).toHaveText(/pending$/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    await page.getByTestId("breakdown-platform").click();
    await expect(page.getByTestId("pending-row")).toHaveAttribute("data-state", "pending");
    await expect(page.getByTestId("pending-finish")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("an add ready to finish where every payment asks: the Platform sheet's Finish applies it", async ({ page }) => {
    const errors = await open(page, "home-pending-fund-ask");
    await expect(pendingCaption(page, "platform")).toHaveText(/pending$/);
    await authorize(page, () => finishFromBalance(page, "platform"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    await page.getByTestId("platform-fund-done").click();
    await expect(pendingCaption(page, "platform")).not.toHaveText(/pending/);
    expect(errors).toEqual([]);
  });

  test("a lock below the Platform fee says why, has no Finish, and Add from Dash wallet still opens and quotes", async ({ page }) => {
    const errors = await open(page, "paddr-fund-too-small");
    // Nothing to do on Home: Add from Dash wallet names the lock.
    for (const id of ["platform-fund-stuck", "pending-finish", "transfer-attention", "platform-card"]) await expect(page.getByTestId(id)).toHaveCount(0);
    await openTransfer(page, "coreToPlatform");
    const row = page.getByTestId("platform-fund-stuck");
    await expect(row).toHaveText("0.00005 tDASH is worth less than the Platform fee, so it can't be added.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    await page.getByTestId("transfer-amount").fill("0.5");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("platform-fund-confirm")).toContainText(/You’ll receive (about|at least)/);
    await expect(page.getByTestId("platform-fund-quote-error")).toHaveCount(0);
    await expect(page.getByTestId("platform-fund-go")).toBeEnabled();
    expect(errors).toEqual([]);
  });

  test("an amount below the minimum names the minimum in the refusal", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "coreToPlatform");
    await page.getByTestId("transfer-amount").fill("0.0001");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("platform-fund-quote-error")).toHaveText("Too small to add: the smallest amount is 0.00056001 tDASH.");
    await armed(page.getByTestId("platform-fund-go"));
    await expect(page.getByTestId("platform-fund-go")).toBeDisabled();
  });

  test("a lock that may already be applied asks on Home in one line, and Check again resumes it", async ({ page }) => {
    await open(page, "paddr-fund-checking");
    const row = page.getByTestId("pending-checking");
    await expect(row).toContainText(/Can't confirm 0\.50\d* tDASH reached Platform/);
    await expect(page.getByTestId("pending-checking-action")).toHaveText("Check again");
    await authorize(page, page.getByTestId("pending-checking-action"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    await page.getByTestId("platform-fund-done").click();
    await expect(page.getByTestId("pending-checking")).toHaveCount(0);
  });

  test("Check again says that an add Platform took before is there, and asks no more", async ({ page }) => {
    await open(page, "paddr-fund-checking");
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextResume = "alreadyAdded"));
    await authorize(page, page.getByTestId("pending-checking-action"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    await expect(page.getByTestId("platform-fund-outcome-text")).toHaveText("The network says this was already added. There's nothing left to finish.");
    await page.getByTestId("platform-fund-done").click();
    await expect(page.getByTestId("pending-checking")).toHaveCount(0);
  });

  test("Check again under rules this version doesn't know names the update, and the add still waits", async ({ page }) => {
    await open(page, "paddr-fund-checking");
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextResume = "rulesUnsupported"));
    await authorize(page, page.getByTestId("pending-checking-action"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText("Not added yet");
    await expect(page.getByTestId("platform-fund-outcome-text")).toHaveText("Dash Platform has newer rules than this version knows. Update DashPay Desktop.");
    expect(await approvalUsed(page)).toBe(false);
    await page.getByTestId("platform-fund-done").click();
    await expect(page.getByTestId("pending-checking")).toBeVisible();
  });

  test("Check again without an answer of Platform says that the add is still being checked", async ({ page }) => {
    await open(page, "paddr-fund-checking");
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextResume = "unanswered"));
    await authorize(page, page.getByTestId("pending-checking-action"));
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Checking/);
    expect(await approvalUsed(page)).toBe(false);
    await page.getByTestId("platform-fund-done").click();
    await expect(page.getByTestId("pending-checking")).toBeVisible();
  });
});
