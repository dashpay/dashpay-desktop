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

const WAITS = "Waiting for another payment to finish sending.";
const MAY = "This payment may have been sent";
const GAVE_UP = "Not cancelled: another payment was still being sent. Try again.";
/** Cancel waits for another payment until `ends`. */
const cancelWaits = (page: Page, ends: "goes" | "busy" | null) => page.evaluate((ends) => void (window.__dwFixture!.world.sendRouteCancel = { ends }), ends);
const boxes = (page: Page, ids: string[]) => Promise.all(ids.map((id) => page.getByTestId(id).boundingBox()));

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

  test("a Cancel that waits for another payment says so, its buttons stay where they are, and its sheet can be closed", async ({ page }) => {
    const errors = await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    const text = page.getByTestId("pay-route-progress-text");
    await expect(text).toContainText(MAY);
    const buttons = ["pay-route-close", "pay-route-cancel", "pay-route-resume"];
    const before = await boxes(page, buttons);
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-resume")).toBeDisabled();
    await expect(page.getByTestId("pay-route-cancel")).toBeDisabled();
    await expect(text).toContainText(MAY);
    await expect(text).toHaveText(WAITS);
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("role", "status");
    expect(await boxes(page, buttons)).toEqual(before);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("pay-route-close").click();
    await expect(page.getByTestId("pay-route-progress")).toHaveCount(0);

    expect(await calls(page, "send_route_cancel")).toBe(1);

    // Opened again from Home it says the same, and nothing else starts beside it.
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("route-unknown-action").click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText(WAITS);
    await expect(sheet.getByTestId("route-sheet-cancel")).toBeDisabled();
    await expect(sheet.getByTestId("route-sheet-finish")).toBeDisabled();
    await cancelWaits(page, "goes");
    await expect(sheet.getByTestId("route-sheet-text")).toContainText("Payment cancelled.");
    expect(await calls(page, "send_route_cancel")).toBe(1);
    expect(errors).toEqual([]);
  });

  test("given up while its sheet is open, a Cancel leaves focus on Close, and the reason stays with the payment", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(WAITS);
    await expect(page.getByTestId("pay-route-close")).toBeFocused();
    await cancelWaits(page, "busy");
    await expect(page.getByTestId("pay-route-refused")).toContainText(GAVE_UP);
    await expect(page.getByTestId("pay-route-resume")).toBeEnabled();
    await expect(page.getByTestId("pay-route-close")).toBeFocused();
  });

  test("a Cancel that worked shows at once, before the payment is read again, and leaves focus on Close", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(WAITS);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("send_routes", undefined, true));
    await cancelWaits(page, "goes");
    const ended = async () => {
      await expect(page.getByTestId("pay-route-progress-text")).toContainText("Payment cancelled.");
      for (const id of ["pay-route-resume", "pay-route-cancel"]) await expect(page.getByTestId(id)).toHaveCount(0);
      await expect(page.getByTestId("pay-route-close")).toBeFocused();
    };
    await ended();
    await release.evaluate((read) => read());
    await page.waitForTimeout(300);
    await ended();
  });

  test("a Cancel that gave up says so at once, before the payment is read again", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(WAITS);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("send_routes", undefined, true));
    await cancelWaits(page, "busy");
    await expect(page.getByTestId("pay-route-refused")).toContainText(GAVE_UP);
    await expect(page.getByTestId("pay-route-progress-text")).toContainText(MAY);
    await expect(page.getByTestId("pay-route-resume")).toBeEnabled();
    await release.evaluate((read) => read());
  });

  for (const ends of ["goes", "busy"] as const)
    test(`what Cancel came to shows at once where the payment was opened from Home, too: ${ends}`, async ({ page }) => {
      await handedOver(page);
      await answer(page, { kind: "unknown", txid: TXID, held: true });
      await page.getByTestId("pay-route-close").click();
      await page.getByTestId("sidebar-home").click();
      await page.getByTestId("route-unknown-action").click();
      await cancelWaits(page, null);
      await page.getByTestId("route-sheet-cancel").click();
      await page.getByTestId("pay-route-cancel-yes").click();
      const text = page.getByTestId("route-sheet-text");
      await expect(text).toHaveText(WAITS);
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("send_routes", undefined, true));
      await cancelWaits(page, ends);
      await expect(text).toContainText(ends === "goes" ? "Payment cancelled." : MAY);
      await expect(page.getByTestId("route-sheet-refused")).toHaveCount(ends === "goes" ? 0 : 1);
      await expect(page.getByTestId("route-sheet-finish")).toHaveCount(ends === "goes" ? 0 : 1);
      await release.evaluate((read) => read());
    });

  for (const sheet of ["Send's", "Home's"])
    test(`a Cancel refused as the payment was being handed over never says that it was sent once no answer came: ${sheet}`, async ({ page }) => {
      const own = sheet === "Send's";
      if (own) {
        await handedOver(page);
        await answer(page, { kind: "unknown", txid: TXID, held: true });
      } else {
        await page.goto(fixtureUrl("two-step-ready", "light"));
        await page.locator('[data-txid="route:route-1"]').click();
      }
      await page.getByTestId(own ? "pay-route-cancel" : "route-sheet-cancel").click();
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("send_route_cancel"));
      await answer(page, { kind: "sending", txid: TXID });
      await page.getByTestId("pay-route-cancel-yes").click();
      await expect.poll(() => calls(page, "send_route_cancel")).toBe(1);
      await answer(page, { kind: "unknown", txid: TXID, held: true });
      await release.evaluate((refuse) => refuse());
      const may = page.getByTestId(own ? "pay-route-progress-text" : "route-sheet-text");
      const refusal = page.getByTestId(own ? "pay-route-refused" : "route-sheet-refused");
      await expect(may).toContainText(MAY);
      await expect(page.getByTestId(own ? "pay-route-resume" : "route-sheet-finish")).toBeEnabled();
      await expect(refusal).toHaveCount(0);

      // Another call, and the payment is opened again.
      await page.getByTestId(own ? "pay-route-resume" : "route-sheet-finish").click();
      await expect.poll(() => calls(page, "send_route_resume")).toBe(1);
      await expect(page.getByTestId(own ? "pay-route-progress" : "route-sheet-facts")).toHaveAttribute("data-state", "sent");
      await answer(page, { kind: "unknown", txid: TXID, held: true });
      await expect(may).toContainText(MAY);
      if (own) await page.getByTestId("pay-route-close").click();
      else await page.getByTestId("route-sheet").getByRole("button", { name: "Close" }).first().click();
      await expect(may).toHaveCount(0);
      await page.getByTestId("sidebar-home").click();
      await page.getByTestId("route-unknown-action").click();
      await expect(page.getByTestId("route-sheet-text")).toContainText(MAY);
      await expect(page.getByTestId("route-sheet-refused")).toHaveCount(0);
    });

  test("a payment that turns out sent while its Cancel waits says so on Send's sheet too", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(WAITS);
    await answer(page, { kind: "sent", txid: TXID });
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
    const done = page.getByTestId("pay-route-done");
    const before = await done.boundingBox();
    await cancelWaits(page, "goes");
    await page.waitForTimeout(300);
    expect(await done.boundingBox()).toEqual(before);
    await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
  });

  test("given up after Send's sheet was closed, a Cancel's reason is there when the payment is opened again", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(WAITS);
    await page.getByTestId("pay-route-close").click();
    await cancelWaits(page, "busy");
    // Another payment is looked at and left.
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-amount").fill("0.2");
    await page.getByTestId("pay-address").fill(TO);
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-route-back").click();
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("route-unknown-action").click();
    await expect(page.getByTestId("route-sheet-refused")).toContainText(GAVE_UP);
    await expect(page.getByTestId("route-sheet-text")).toContainText(MAY);
  });

  test("a Cancel that is over at once says nothing of waiting", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    await page.evaluate((waits) => {
      const seen = ((window as unknown as { __said: string[] }).__said = []) as string[];
      new MutationObserver(() => document.body.textContent!.includes(waits) && seen.push(waits)).observe(document.body, { subtree: true, childList: true, characterData: true });
    }, WAITS);
    await cancelWaits(page, null);
    await page.getByTestId("pay-route-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await cancelWaits(page, "goes");
    await expect(page.getByTestId("pay-route-progress-text")).toContainText("Payment cancelled.");
    await page.waitForTimeout(1_200);
    expect(await page.evaluate(() => (window as unknown as { __said: string[] }).__said)).toEqual([]);
  });

  test("while Resume hands a payment over, its sheet stays", async ({ page }) => {
    await handedOver(page);
    await answer(page, { kind: "unknown", txid: TXID, held: true });
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("send_route_resume"));
    await page.getByTestId("pay-route-resume").click();
    await expect(page.getByTestId("pay-route-close")).toBeDisabled();
    await page.getByTestId("pay-route-sheet").getByRole("button", { name: "Close" }).first().click({ force: true });
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("pay-route-progress")).toBeVisible();
    await release.evaluate((resume) => resume());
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

  test("a Cancel that waits, left and given up on another page, says so when its payment is opened again", async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await page.getByTestId("hero").waitFor();
    const activity = page.getByTestId("page-activity").locator(`[data-txid="${TXID}"]`);
    await page.getByTestId("sidebar-activity").click();
    await activity.click();
    const sheet = page.getByTestId("route-sheet");
    const text = sheet.getByTestId("route-sheet-text");
    const buttons = ["route-sheet-cancel", "route-sheet-finish"];
    await expect(text).toContainText(MAY);
    const before = await boxes(page, buttons);
    await cancelWaits(page, null);
    await sheet.getByTestId("route-sheet-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(sheet.getByTestId("route-sheet-cancel")).toBeDisabled();
    await expect(text).toContainText(MAY);
    await expect(text).toHaveText(WAITS);
    await expect(text).toHaveAttribute("role", "status");
    expect(await boxes(page, buttons)).toEqual(before);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
    await expect(activity).toContainText("Status unknown");

    // Opened again it still waits, and nothing else starts beside it.
    await activity.click();
    await expect(text).toHaveText(WAITS);
    for (const id of buttons) await expect(sheet.getByTestId(id)).toBeDisabled();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await page.getByTestId("sidebar-receive").click();
    await cancelWaits(page, "busy");
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("route-unknown")).toBeVisible();
    await page.getByTestId("sidebar-activity").click();
    await expect(activity).toContainText("Status unknown");
    await activity.click();
    await expect(sheet.getByTestId("route-sheet-refused")).toContainText(GAVE_UP);
    await expect(text).toContainText(MAY);
    for (const id of buttons) await expect(sheet.getByTestId(id)).toBeEnabled();
    expect(await calls(page, "send_route_cancel")).toBe(1);
    expect(await calls(page, "send_route_resume")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("a Cancel that gives up while the app is locked says so once it is unlocked and the payment is opened", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await page.getByTestId("route-unknown-action").click();
    await cancelWaits(page, null);
    await page.getByTestId("route-sheet-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(page.getByTestId("route-sheet-text")).toHaveText(WAITS);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    const locked = page.getByTestId("lock-screen");
    await expect(locked).toBeVisible();
    await cancelWaits(page, "busy");
    await page.waitForTimeout(300);
    for (const text of [GAVE_UP, WAITS, MAY]) await expect(page.getByText(text)).toHaveCount(0);
    await page.getByTestId("lock-field").fill("demo");
    await page.getByTestId("lock-submit").click();
    await expect(locked).toHaveCount(0);
    const refused = page.getByTestId("route-sheet-refused");
    if (!(await refused.isVisible())) await page.getByTestId("route-unknown-action").click();
    await expect(refused).toContainText(GAVE_UP);
    await expect(page.getByTestId("route-sheet-finish")).toBeEnabled();
    expect(await calls(page, "send_route_cancel")).toBe(1);
  });

  test("a payment that turns out sent while its Cancel waits says so at once", async ({ page }) => {
    await page.goto(fixtureUrl("two-step-unknown", "light"));
    await page.getByTestId("route-unknown-action").click();
    const text = page.getByTestId("route-sheet-text");
    await cancelWaits(page, null);
    await page.getByTestId("route-sheet-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(text).toHaveText(WAITS);
    await answer(page, { kind: "sent", txid: TXID });
    await expect(text).toHaveText("Payment sent.");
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
