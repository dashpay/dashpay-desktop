import { expect, test, type Page } from "@playwright/test";
import { authorize, dashArrived, fixtureUrl, FUNCTIONAL_THEMES, type Theme } from "./helpers";
import { windowCheckout } from "./giftCheckout";
import { CHECKOUT_KINDS } from "./giftCheckoutUnit";
import { cardsrelayOrder, dashWalletHolds, reaches } from "./giftShielded";

// A payment that first moves Dash to the Dash wallet needs the sync: without it nothing sees that Dash land. Its
// review says so before anything is approved, and a sync that stops after the move ends the wait with the reason.

const DASH_ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const STARTING = "The wallet is still starting. You can send this payment in a moment.";
const LATE = "The wallet is taking longer than usual to start. Nothing was paid. You can wait here or try again later.";
const CHECKING = "The wallet is checking its stored blocks. This can take a few minutes. You can send this payment after that.";
const STOPPED = "Syncing has stopped, so this payment can't be sent. Nothing was paid. To start the sync again, restart the app.";
const MOVED = "Nothing was paid from this wallet. The Dash for this card is in your Dash wallet or on its way there. It shows once the sync runs. Pay for the card only once it is there. To start the sync again, restart the app.";
const MOVES = ["authorize", "authorize_set", "unshield_to_core", "shielded_move", "platform_move_to_core", "send_route_start"];

type State = "ready" | "starting" | "checking" | "stopped" | "rescanning" | "rescanInterrupted" | "rescanFirst" | "onHold" | "unread";
const RESCANNING = "The wallet is still syncing. Try again once it has finished.";
const RESCANS = [
  ["rescanning", RESCANNING],
  ["rescanInterrupted", "The last check was interrupted. Finish it in Repair ▸ Rescan before sending."],
  ["rescanFirst", "Your Dash is held until a check finishes. Run Rescan from the wallet's birth in Repair."],
] as const;
const UNREAD = "Can't check right now whether the wallet is syncing. Nothing was paid. Try again in a moment.";
const sync = (page: Page, state: State) => page.evaluate((state) => void (window.__dwFixture!.world.paymentSync = state), state);
const moves = (page: Page) => page.evaluate((of) => window.__dwFixture!.calls.filter((c) => of.includes(c)), MOVES);

/** Send's review of 0.1 to a Dash address from `source`. */
async function reviewSend(page: Page, theme: Theme, source: "core" | "shielded" | "platform", state: State, before?: () => Promise<void>) {
  await page.goto(fixtureUrl("funded", theme, `&paymentSync=${state}`));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-address").fill(DASH_ADDRESS);
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
  await page.getByTestId(`pay-from-${source}`).getByRole("radio").check();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await before?.();
  await page.getByTestId("pay-continue").click();
}

const hold = (page: Page) => page.getByTestId("pay-sync-hold");
/** This wallet's scan of the chain is `behind` blocks short of the tip, or done (0). */
const scanBehind = (page: Page, behind: number) =>
  page.evaluate((behind) => {
    const { world, emit } = window.__dwFixture!;
    world.wallets[0].scanHeight = world.sync.tipHeight! - behind;
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  }, behind);

for (const theme of FUNCTIONAL_THEMES) {
  for (const source of ["shielded", "platform"] as const) {
    test(`Send from ${source} waits for the sync, and goes once it runs (${theme})`, async ({ page }) => {
      await reviewSend(page, theme, source, "starting");
      const go = page.getByTestId("pay-route-go");
      await expect(hold(page)).toHaveText(STARTING);
      await expect(go).toBeDisabled();
      // Said once, and as the button's own reason.
      await expect(page.getByTestId("pay-route-sheet").getByText(STARTING)).toHaveCount(1);
      await expect(go).toHaveAccessibleDescription(STARTING);
      await expect(page.getByTestId("pay-route-back")).toBeEnabled();
      await sync(page, "checking");
      await expect(hold(page)).toHaveText(CHECKING);
      await expect(go).toBeDisabled();
      await sync(page, "stopped");
      await expect(hold(page)).toHaveText(STOPPED);
      await expect(go).toBeDisabled();
      expect(await moves(page)).toEqual([]);
      await sync(page, "ready");
      await expect(hold(page)).toHaveCount(0);
      await authorize(page, go);
      await expect(page.getByTestId("pay-route-sheet").getByRole("heading", { name: "Payment sent" })).toBeVisible({ timeout: 15_000 });
    });
  }

  test(`a gift card paid from Shielded waits for the sync, and is paid once it runs (${theme})`, async ({ page }) => {
    await cardsrelayOrder(page, theme, 0);
    await sync(page, "starting");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(hold(page)).toHaveText(STARTING);
    const go = page.getByTestId("pay-confirm-send");
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await expect(go).toBeDisabled();
    await expect(page.getByTestId("pay-confirm").getByText(STARTING)).toHaveCount(1);
    await expect(go).toHaveAccessibleDescription(STARTING);
    // Enter in the field sends as the button does: not now either.
    await page.getByTestId("pay-confirm-passphrase").press("Enter");
    await sync(page, "stopped");
    await expect(hold(page)).toHaveText(STOPPED);
    await expect(go).toBeDisabled();
    await expect(page.getByTestId("pay-confirm-cancel")).toBeEnabled();
    expect(await moves(page)).toEqual([]);
    await sync(page, "ready");
    await expect(hold(page)).toHaveCount(0);
    await go.click();
    await expect.poll(() => moves(page)).toEqual(["authorize_set", "unshield_to_core"]);
    await reaches(page, 12_545_678);
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  });

  test(`a sync that stops after the move ends the wait with where the Dash is (${theme})`, async ({ page }) => {
    await cardsrelayOrder(page, theme, 0);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect.poll(() => moves(page)).toEqual(["authorize_set", "unshield_to_core"]);
    await sync(page, "stopped");
    const refused = page.getByRole("dialog", { name: "Payment not sent" });
    await expect(refused.getByRole("alert")).toHaveText(MOVED, { timeout: 15_000 });
    await refused.getByRole("button", { name: "Back to payment" }).click();
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    // The next review counts on that Dash: it waits for the sync too, and moves nothing again.
    await expect(hold(page)).toHaveText(STOPPED);
    await expect(page.getByTestId("pay-confirm-send")).toBeDisabled();
    await sync(page, "ready");
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await reaches(page, 12_545_678);
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
    expect((await moves(page)).filter((c) => c === "unshield_to_core")).toHaveLength(1);
  });

  test(`Send whose sync stops after the move says so, and Resume comes after a restart (${theme})`, async ({ page }) => {
    await reviewSend(page, theme, "shielded", "ready");
    await page.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
    await authorize(page, page.getByTestId("pay-route-go"));
    const sheet = page.getByTestId("pay-route-sheet");
    await expect(sheet.getByRole("heading", { name: "Sending payment" })).toBeVisible();
    await sync(page, "stopped");
    await expect(sheet).toContainText("Not paid yet. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs, and the payment goes on by itself or when you choose Resume. To start the sync again, restart the app.");
    await expect(sheet.getByRole("heading", { name: "Payment pending" })).toBeVisible();
  });
}

// An order's own refusals say to check the order first. A sync that stopped refused nothing at the seller: its words
// stand alone, whichever company's order it is.
for (const kind of CHECKOUT_KINDS)
  test(`a ${kind} order whose sync stops after the move says where the Dash is, and nothing else`, async ({ page }) => {
    await windowCheckout(page, kind, "dash");
    await dashWalletHolds(page, 0);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect.poll(() => moves(page)).toEqual(["authorize_set", "unshield_to_core"]);
    await sync(page, "stopped");
    await expect(page.getByRole("dialog", { name: "Payment not sent" }).getByRole("alert")).toHaveText(MOVED, { timeout: 15_000 });
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_prepare" || c.endsWith("broadcast")))).toEqual([]);
  });

test("a start that takes longer than usual says so after a minute", async ({ page }) => {
  await page.clock.install();
  await reviewSend(page, "light", "shielded", "starting");
  await expect(hold(page)).toHaveText(STARTING);
  await page.clock.fastForward(61_000);
  await expect(hold(page)).toHaveText(LATE);
  await expect(page.getByTestId("pay-route-go")).toBeDisabled();
  await sync(page, "ready");
  await page.clock.runFor(2_000);
  await expect(hold(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-route-go")).toBeEnabled();
});

test("a sync that stops as Send is pressed refuses the move, and nothing was paid", async ({ page }) => {
  await reviewSend(page, "light", "shielded", "ready");
  // The review has read "ready" and does not learn better before the engine's refusal.
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    (window as unknown as { answer: () => void }).answer = f.hold("payment_sync", undefined, true);
    f.world.paymentSync = "stopped";
  });
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-refused")).toHaveText(STOPPED);
  expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity.filter((a) => a.kind === "withdrawal" && a.status === "pending").length)).toBe(0);
  // The review learns of it: one sentence, and none once the sync runs again.
  await page.evaluate(() => (window as unknown as { answer: () => void }).answer());
  await expect(hold(page)).toHaveText(STOPPED);
  await expect(page.getByText(STOPPED)).toHaveCount(1);
  await sync(page, "ready");
  await expect(page.getByTestId("pay-route-go")).toBeEnabled();
  await expect(page.getByText(STOPPED)).toHaveCount(0);
});

for (const source of ["shielded", "platform"] as const)
  test(`Send from ${source} waits for a rescan, and goes by itself once it is over`, async ({ page }) => {
    await reviewSend(page, "light", source, "rescanning");
    const go = page.getByTestId("pay-route-go");
    for (const [state, text] of RESCANS) {
      await sync(page, state);
      await expect(hold(page)).toHaveText(text);
      await expect(go).toBeDisabled();
      await expect(go).toHaveAccessibleDescription(text);
      await expect(page.getByTestId("pay-route-back")).toBeEnabled();
    }
    expect(await moves(page)).toEqual([]);
    await sync(page, "ready");
    await expect(hold(page)).toHaveCount(0);
    await authorize(page, go);
    await expect(page.getByTestId("pay-route-sheet").getByRole("heading", { name: "Payment sent" })).toBeVisible({ timeout: 15_000 });
  });

for (const source of ["shielded", "platform"] as const)
  test(`Send from ${source} waits for a restored wallet's first scan, and is sent once it is done`, async ({ page }) => {
    await reviewSend(page, "light", source, "ready", () => scanBehind(page, 2_000));
    const go = page.getByTestId("pay-route-go");
    await expect(hold(page)).toHaveText(RESCANNING);
    await expect(go).toBeDisabled();
    await expect(go).toHaveAccessibleDescription(RESCANNING);
    await expect(page.getByTestId("pay-route-back")).toBeEnabled();
    // The scan itself waits for Wi-Fi: that is what the user can change.
    await sync(page, "onHold");
    await expect(hold(page)).toHaveText(ON_HOLD);
    await expect(go).toBeDisabled();
    await sync(page, "ready");
    await expect(hold(page)).toHaveText(RESCANNING);
    expect(await moves(page)).toEqual([]);
    await scanBehind(page, 0);
    await expect(hold(page)).toHaveCount(0);
    await authorize(page, go);
    await expect(page.getByTestId("pay-route-sheet").getByRole("heading", { name: "Payment sent" })).toBeVisible({ timeout: 15_000 });
  });

test("a gift card paid from Shielded waits for a rescan, and is paid once it is over", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await sync(page, "rescanning");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(hold(page)).toHaveText(RESCANNING);
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await expect(page.getByTestId("pay-confirm-send")).toBeDisabled();
  expect(await moves(page)).toEqual([]);
  await sync(page, "ready");
  await expect(hold(page)).toHaveCount(0);
  await page.getByTestId("pay-confirm-send").click();
  await reaches(page, 12_545_678);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
});

for (const [state, text] of RESCANS)
  test(`a rescan that starts between the review and Send refuses the move: ${state}`, async ({ page }) => {
    await reviewSend(page, "light", "shielded", "ready");
    await expect(page.getByTestId("pay-route-go")).toBeEnabled();
    // The review has read "ready" and learns no better before the engine's refusal.
    await page.evaluate((state) => {
      const f = window.__dwFixture!;
      (window as unknown as { answer: () => void }).answer = f.hold("payment_sync", undefined, true);
      f.world.paymentSync = state;
    }, state);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toHaveText(text);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity.filter((a) => a.kind === "withdrawal" && a.status === "pending").length)).toBe(0);
    await page.evaluate(() => (window as unknown as { answer: () => void }).answer());
    await expect(hold(page)).toHaveText(text);
    await expect(page.getByText(text)).toHaveCount(1);
    await sync(page, "ready");
    await expect(page.getByTestId("pay-route-go")).toBeEnabled();
    await expect(page.getByText(text)).toHaveCount(0);
  });

test("a rescan that starts after the Dash moved says where it is, and the next payment moves nothing again", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => moves(page)).toEqual(["authorize_set", "unshield_to_core"]);
  await sync(page, "rescanning");
  await reaches(page, 12_545_678);
  const refused = page.getByRole("dialog", { name: "Payment not sent" });
  await expect(refused.getByRole("alert")).toContainText("The wallet is catching up.", { timeout: 15_000 });
  await expect(refused.getByRole("alert")).toContainText("The DASH for this card is in your Dash wallet now, or on its way there.");
  await sync(page, "ready");
  await refused.getByRole("button", { name: "Back to payment" }).click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect((await moves(page)).filter((c) => c === "unshield_to_core")).toHaveLength(1);
});

test("Send waits for the wallet's first answer, says why when there is none, and comes back with one", async ({ page }) => {
  await reviewSend(page, "light", "shielded", "ready", async () => {
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      (window as unknown as { answer: () => void }).answer = f.hold("payment_sync", undefined, true);
      f.world.paymentSync = "unread";
    });
  });
  const go = page.getByTestId("pay-route-go");
  await expect(go).toHaveAttribute("aria-disabled", "true");
  await go.dispatchEvent("click");
  // A second without an answer is told as one that failed is.
  await expect(hold(page)).toHaveText(UNREAD);
  await expect(go).toBeDisabled();
  await page.evaluate(() => (window as unknown as { answer: () => void }).answer());
  // It is asked again every second, and the failure takes a moment each time: the sentence stands meanwhile.
  const gone = await page.evaluate(async () => {
    const slow = setInterval(() => void setTimeout(window.__dwFixture!.hold("payment_sync", undefined, true), 200), 220);
    let gone = 0;
    const seen = new MutationObserver(() => void (gone += document.querySelector('[data-testid="pay-sync-hold"]') ? 0 : 1));
    seen.observe(document.body, { childList: true, subtree: true });
    await new Promise((r) => setTimeout(r, 3_300));
    seen.disconnect();
    clearInterval(slow);
    return gone;
  });
  expect(gone).toBe(0);
  await expect(hold(page)).toHaveText(UNREAD);
  await expect(go).toBeDisabled();
  expect(await moves(page)).toEqual([]);
  await sync(page, "ready");
  await expect(hold(page)).toHaveCount(0);
  await expect(go).toBeEnabled();
});

test("a gift card's review waits for the wallet's answer too", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await sync(page, "unread");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(hold(page)).toHaveText(UNREAD);
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await expect(page.getByTestId("pay-confirm-send")).toBeDisabled();
  await page.getByTestId("pay-confirm-passphrase").press("Enter");
  expect(await moves(page)).toEqual([]);
  await sync(page, "ready");
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
});

test("Send whose Dash arrived says that it isn't sent once the sync stops, in its sheet and on the payment", async ({ page }) => {
  await reviewSend(page, "light", "shielded", "ready");
  await page.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
  await authorize(page, page.getByTestId("pay-route-go"));
  const sheet = page.getByTestId("pay-route-sheet");
  await expect(sheet.getByRole("heading", { name: "Sending payment" })).toBeVisible();
  await page.evaluate(dashArrived);
  await sync(page, "stopped");
  const said = "Not paid yet. The Dash for this payment is in your Dash wallet. The payment goes on by itself once the sync runs, or when you choose Resume. To start the sync again, restart the app.";
  await expect(sheet).toContainText(said);
  await expect(sheet.getByRole("heading", { name: "Payment pending" })).toBeVisible();
  await sheet.getByRole("button", { name: "Close" }).last().click();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await page.locator('[data-txid^="route:"]').first().click();
  await expect(page.getByTestId("route-sheet")).toContainText(said);
  await sync(page, "ready");
  await expect(page.getByTestId("route-sheet")).not.toContainText("Not paid yet.");
});

const ON_HOLD = "Syncing waits for Wi-Fi, so this payment can't be sent. Nothing was paid. To sync again, connect to Wi-Fi, or choose Download now on Home.";
/** The draft whose payment waits for its Dash: a sync that is to wait for Wi-Fi stops only once none does. */
const waits = (page: Page) => page.evaluate(() => window.__dwFixture!.world.paymentWaits);
const waitCalls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => ["draft_waits", "unshield_to_core", "shielded_move", "draft_prepare"].includes(c)));

test("a card's payment says that it waits before its Dash moves, and one that counts on Dash moved earlier does too", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => waitCalls(page)).toEqual(["draft_waits", "unshield_to_core"]);
  expect(await waits(page)).toEqual(expect.any(Number));
  // Given up: the sync may stop.
  await sync(page, "stopped");
  const refused = page.getByRole("dialog", { name: "Payment not sent" });
  await expect(refused.getByRole("alert")).toHaveText(MOVED, { timeout: 15_000 });
  expect(await waits(page)).toBeNull();
  await sync(page, "ready");
  await refused.getByRole("button", { name: "Back to payment" }).click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => waits(page)).toEqual(expect.any(Number));
  await reaches(page, 12_545_678);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await waitCalls(page)).toEqual(["draft_waits", "unshield_to_core", "draft_waits", "draft_waits", "draft_prepare"]);
});

test("a payment that begins while the sync is about to wait for Wi-Fi is refused with that, and nothing moves", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  // The review has read "ready" and learns no better before the engine's refusal.
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.hold("payment_sync", undefined, true);
    f.world.paymentSync = "onHold";
  });
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByRole("dialog", { name: "Payment not sent" }).getByRole("alert")).toHaveText(ON_HOLD);
  expect((await waitCalls(page)).filter((c) => c !== "draft_waits")).toEqual([]);
});

test("a payment from the Dash wallet does not ask", async ({ page }) => {
  await reviewSend(page, "light", "core", "stopped");
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  await expect(hold(page)).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "payment_sync"))).toEqual([]);
});
