import { expect, test, type Page } from "@playwright/test";
import type { SendRouteView } from "../src/api/generated/types";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, trackPageErrors } from "./helpers";

// What a payment from Shielded says from its hand-off on (src/screens/pay/SendRoute.tsx, RoutePending.tsx): on its way
// until the network answers, then sent or not, or that nobody can tell, with Resume and Cancel.

const TO = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const TXID = "5e".repeat(32);

/** A payment from Shielded was started and handed over; its sheet is open. */
async function handedOver(page: Page) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-address").fill(TO);
  await page.getByTestId("pay-from-shielded").getByRole("radio").check();
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sending");
  await answer(page, { kind: "sending", txid: TXID });
  return errors;
}

const answer = (page: Page, state: SendRouteView["state"], auto?: SendRouteView["auto"]) =>
  page.evaluate(([s, a]) => window.__dwFixture!.answerRoute("route-1", s!, a ?? undefined), [state, auto ?? null] as const);

const calls = (page: Page, command: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, command);

test.describe("the sheet of a payment that is handed over", () => {
  test("says Sending until the network took it, then Sent", async ({ page }) => {
    const errors = await handedOver(page);
    const sheet = page.getByTestId("pay-route-sheet");
    await page.waitForTimeout(3_500);
    await expect(sheet.getByRole("heading", { name: "Sending payment" })).toBeVisible();
    await expect(page.getByTestId("pay-route-done")).toHaveCount(0);
    await answer(page, { kind: "sent", txid: TXID });
    await expect(sheet.getByRole("heading", { name: "Payment sent" })).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("stays on Sending while no peer took it: the next pass sends it", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "ready" }, { kind: "armed" });
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sending");
    await expect(page.getByTestId("pay-route-resume")).toHaveCount(0);
  });

  test("says that it was not sent once the network refused it", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "ready" }, { kind: "refused", error: { code: "send.broadcast_rejected", message: "fixture: no", data: null } });
    await expect(page.getByTestId("pay-route-progress-text")).toContainText("The payment was not sent.");
    await expect(page.getByTestId("pay-route-resume")).toBeVisible();
    await page.getByTestId("pay-route-close").click();
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("route-refused")).toContainText("Couldn't send");
    await expect(page.locator('[data-txid="route:route-1"]')).toContainText("Not sent");
  });

  test("says that nobody can tell when no answer came, and Resume sends the same payment again", async ({ page }) => {
    const errors = await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    const sheet = page.getByTestId("pay-route-sheet");
    await expect(sheet.getByRole("heading", { name: "Payment status unknown" })).toBeVisible();
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText("This payment may have been sent. The app can't tell yet. Resume sends the same payment again, so the recipient can't be paid twice.");
    await expect(page.getByTestId("pay-route-done")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    const finished = await calls(page, "send_route_finish");
    await page.getByTestId("pay-route-resume").click();
    await expect(sheet.getByRole("heading", { name: "Payment sent" })).toBeVisible();
    expect([await calls(page, "send_route_resume"), (await calls(page, "send_route_finish")) - finished]).toEqual([1, 0]);
    expect(errors).toEqual([]);
  });

  test("a Cancel confirmed after the payment was handed over cancels nothing, and asks again in the right words", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-ready", "light"));
    await page.locator('[data-txid="route:route-1"]').click();
    const sheet = page.getByTestId("route-sheet");
    await sheet.getByTestId("route-sheet-cancel").click();
    await expect(page.getByTestId("pay-route-cancel-ask")).toContainText("The recipient won't be paid.");
    await expect(page.getByTestId("pay-route-cancel-ask-cancel")).toHaveText("Keep it");
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(sheet.getByRole("heading", { name: "Payment status unknown" })).toBeVisible();
    await expect(sheet.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", "unknown");
    await sheet.getByTestId("route-sheet-cancel").click();
    await expect(page.getByTestId("pay-route-cancel-ask")).toContainText("you could pay twice");
  });

  test("Cancel from the sheet that sent it asks as Abandon does, and never says Sending meanwhile", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await page.getByTestId("pay-route-cancel").click();
    await expect(page.getByTestId("pay-route-cancel-ask")).toContainText("you could pay twice");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("send_route_cancel"));
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-resume")).toBeDisabled();
    await expect(page.getByTestId("pay-route-resume")).toHaveText("Resume");
    await release.evaluate((resume) => resume());
    await expect(page.getByTestId("pay-route-progress-text")).toContainText("Payment cancelled.");
  });

  for (const from of ["pay-from-auto", "pay-from-shielded", "pay-from-core"])
    test(`closed before the answer, Home says that nobody can tell, and the next payment is not stopped: ${from}`, async ({ page }) => {
      await handedOver(page);
      // Shielded's change from the payment is found once `found` says so.
      const found = (yes: boolean) =>
        page.evaluate((yes) => {
          const { world, emit } = window.__dwFixture!;
          world.pending.shielded!.refreshUntil = yes ? undefined : Date.now() + 3_600_000;
          emit({ kind: "platform", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, change: { domain: "shielded" } });
        }, yes);
      await found(false);
      await expect(page.getByTestId("pay-route-progress-note")).toHaveText("You can close this. The payment keeps going.");
      await page.getByTestId("pay-route-close").click();
      await answer(page, { kind: "unknown", txid: TXID, held: true });
      await page.getByTestId("sidebar-home").click();
      await expect(page.getByTestId("route-unknown")).toContainText("Can't tell yet whether 0.50 tDASH was sent");
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-amount").fill("0.2");
      await page.getByTestId("pay-address").fill(TO);
      await page.getByTestId(from).getByRole("radio").check();
      if (from !== "pay-from-core") {
        await expect(page.getByTestId("pay-footer")).toContainText("Waiting for the Shielded balance to refresh after your last move.");
        await expect(page.getByTestId("pay-continue")).toBeDisabled();
        await found(true);
      }
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
    });
});

test.describe("a payment without an answer, after a restart", () => {
  test("its row says so and opens it, and Cancel asks as Abandon does", async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("route-unknown")).toContainText("Can't tell yet whether 0.25 tDASH was sent");
    const row = page.locator(`[data-txid="${TXID}"]`);
    await expect(row).toContainText("Status unknown");
    await expect(row).not.toContainText("Pending");
    await row.click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByRole("heading", { name: "Payment status unknown" })).toBeVisible();
    await expect(sheet.getByTestId("route-sheet-finish")).toHaveText("Resume");
    await expect(sheet.getByTestId("route-sheet-dismiss")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet.getByTestId("route-sheet-cancel").click();
    const ask = page.getByTestId("pay-route-cancel-ask");
    await expect(ask.getByRole("heading", { name: "Cancel this payment?" })).toBeVisible();
    await expect(ask.locator(".sheet-text")).toHaveText("It may still go through. Before paying again, make sure it can no longer confirm, or you could pay twice.");
    await expect(page.getByTestId("pay-route-cancel-yes")).toHaveText("Cancel payment");
    await expect(page.getByTestId("pay-route-cancel-ask-cancel")).toHaveText("Keep it");
    await page.getByTestId("pay-route-cancel-ask-cancel").click();
    await expect(sheet.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", "unknown");
    await sheet.getByTestId("route-sheet-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(sheet.getByTestId("route-sheet-text")).toContainText("Payment cancelled.");
    expect(errors).toEqual([]);
  });

  test("Resume from the row's sheet sends it", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await page.getByTestId("route-unknown-action").click();
    await page.getByTestId("route-sheet-finish").click();
    await expect(page.getByTestId("route-sheet-text")).toHaveText("Payment sent.");
  });

  test("Resume that finds no peer says so, and leaves Resume and Cancel", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await page.getByTestId("route-unknown-action").click();
    await answer(page, { kind: "unknown", txid: TXID, held: true }, { kind: "refused", error: { code: "send.no_peers", message: "fixture: no peers", data: null } });
    await expect(page.getByTestId("route-sheet-refused")).toHaveText("Not connected to the Dash network. Try again once the wallet is online.");
    await expect(page.getByTestId("route-sheet-text")).toContainText("This payment may have been sent.");
    await expect(page.getByTestId("route-sheet-finish")).toBeEnabled();
    await expect(page.getByTestId("route-sheet-cancel")).toBeEnabled();
  });

  test("one an earlier version sent shows on Home as soon as the engine has it read again", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await expect(page.getByTestId("route-unknown")).toBeVisible();
    await answer(page, { kind: "sending", txid: TXID });
    await expect(page.getByTestId("route-unknown")).toHaveCount(0);
    await expect(page.locator(`[data-txid="${TXID}"]`)).toContainText("Pending");
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await expect(page.getByTestId("route-unknown")).toBeVisible();
  });

  test("one whose transaction is gone offers no Resume, and Dismiss asks first", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-unknown-gone", "light"));
    await page.getByTestId("route-unknown-action").click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText("This payment may have been sent. The app can't tell, and it can't send the payment again.");
    await expect(sheet.getByTestId("route-sheet-finish")).toHaveCount(0);
    await expect(sheet.getByTestId("route-sheet-cancel")).toHaveCount(0);
    await sheet.getByTestId("route-sheet-dismiss").click();
    const ask = page.getByTestId("pay-route-cancel-ask");
    await expect(ask.getByRole("heading", { name: "Dismiss this payment?" })).toBeVisible();
    await expect(ask).toContainText("you could pay twice");
    await expect(page.getByTestId("pay-route-cancel-yes")).toHaveText("Dismiss");
    await expect(page.getByTestId("pay-route-cancel-ask-cancel")).toHaveText("Keep it");
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("route-unknown")).toHaveCount(0);
  });
});
