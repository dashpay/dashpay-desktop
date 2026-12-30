import { expect, test, type Locator, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE, type World } from "../src/fixture/scenarios";
import { armed, fixtureUrl, fontsReady, trackPageErrors, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// H-05: focus never leaves an open modal sheet, with the keyboard alone, whatever in it has focus:
// the dialog itself when it has nothing to press or a pressed button went disabled while its
// action runs. Tab from the dialog goes to its first control, Shift+Tab to its last, and an action
// that fails gives the focus back to its button. Pay links fill the form; the rest is keys.

test.describe.configure({ timeout: 90_000 });

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';

const world = <T>(page: Page, read: (w: World) => T) => page.evaluate(`(${read.toString()})(window.__dwFixture.world)`) as Promise<T>;

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId(scenario === "locked" ? "lock-field" : "toolbar").waitFor();
  await fontsReady(page);
  return errors;
}

/** What has focus: "dialog" (the sheet itself), its first or last control, another control in it by
 * test id, or what outside it has focus. */
const focusIn = (dialog: Locator) =>
  dialog.evaluate((d, selector) => {
    const a = document.activeElement;
    if (a === d) return "dialog";
    if (!a || a === document.body) return "outside: <body>";
    if (!d.contains(a)) return `outside: ${a.getAttribute("data-testid") ?? a.tagName.toLowerCase()}`;
    const items = [...d.querySelectorAll(selector)];
    if (a === items[0]) return "first control";
    if (a === items.at(-1)) return "last control";
    return a.getAttribute("data-testid") ?? a.tagName.toLowerCase();
  }, FOCUSABLE);

/** Presses Tab (Shift+Tab with `back`) until `target` has focus. */
async function tabTo(page: Page, target: Locator, { back = false, max = 60 } = {}) {
  await target.waitFor();
  // A review's confirming action takes no key until it has armed (QT-059).
  await armed(target);
  for (let i = 0; i <= max; i++) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press(back ? "Shift+Tab" : "Tab");
  }
  throw new Error(`${back ? "Shift+Tab" : "Tab"} never reached ${target}`);
}

async function unlock(page: Page) {
  const field = page.getByTestId("lock-field");
  await tabTo(page, field);
  await page.keyboard.type(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
}

/** A pay link fills Pay ▸ To an address with 0.5 to PAYEE; Review is reached with Tab and pressed. */
async function review(page: Page) {
  await page.evaluate((address) => window.__dwFixture!.deliverLinks([{ kind: "pay", uri: { address, amount: 50_000_000, label: null, message: null, memo: null }, username: null }]), PAYEE);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.50");
  await sendFromDash(page);
  const next = page.getByTestId("pay-continue");
  await expect(next).toBeEnabled();
  await tabTo(page, next);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
}

/** Review, the passphrase and Enter: the payment is sent, its broadcast held until `release`. */
async function sendHeld(page: Page) {
  await review(page);
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  await page.keyboard.type(FIXTURE_PASSPHRASE);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);
  return () => release.evaluate((r) => r());
}

const broadcasts = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_broadcast").length);

test("keyboard only: Tab and Shift+Tab stay on Close while a payment is sending", async ({ page }) => {
  const errors = await open(page, "locked");
  await unlock(page);
  const release = await sendHeld(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await unlock(page);

  const sending = page.getByTestId("pay-sending");
  const close = sending.getByRole("button", { name: "Close", exact: true });
  await expect(close).toBeFocused();
  for (const key of ["Shift+Tab", "Tab", "Tab", "Shift+Tab"]) {
    await page.keyboard.press(key);
    await expect(close, key).toBeFocused();
  }
  await release();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

for (const [scenario, wallet] of [["watch-only", "a watch-only wallet"], ["funded", "a wallet that asks for its passphrase"]])
  test(`keyboard only: a failed Create Unsigned gives the focus back to what opened it (${wallet})`, async ({ page }) => {
    const errors = await open(page, scenario);
    await review(page);
    const sheet = page.getByTestId("pay-confirm");
    await expect(page.getByTestId("pay-confirm-send")).toHaveCount(scenario === "watch-only" ? 0 : 1);
    const watchOnly = scenario === "watch-only";
    const create = page.getByTestId("pay-confirm-unsigned");
    const from = watchOnly ? create : page.getByTestId("pay-confirm-details");
    const toCreate = async () => {
      if (!watchOnly) {
        await tabTo(page, from);
        await page.keyboard.press("Enter");
      }
      await tabTo(page, create);
    };
    await toCreate();
    const release = await page.evaluateHandle(() => {
      window.__dwFixture!.fail("draft_create_unsigned", "rpc");
      return window.__dwFixture!.hold("draft_create_unsigned");
    });
    await page.keyboard.press("Enter");
    if (watchOnly) {
      await expect(create).toBeDisabled();
      await expect.poll(() => focusIn(sheet)).toBe("dialog");
    } else {
      await expect(page.getByTestId("pay-confirm-details-sheet")).toHaveCount(0);
      await expect(from).toBeFocused();
    }
    await release.evaluate((r) => r());
    await expect(page.getByTestId("pay-confirm-error")).not.toBeEmpty();
    await expect(from).toBeEnabled();
    await expect(from).toBeFocused();
    // The keyboard tries again from there.
    await page.evaluate(() => window.__dwFixture!.fail("draft_create_unsigned", null));
    await toCreate();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("tools-tabs-psbt")).toHaveAttribute("aria-selected", "true");
    expect(errors).toEqual([]);
  });

const frames = (page: Page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** Try again pressed with Enter, its broadcast held until the returned release, which waits for the retry to end. */
async function retryHeld(page: Page, result: Locator, answer: "noPeers" | "ok") {
  await page.evaluate((a) => void (window.__dwFixture!.world.send.broadcast = a), answer);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
  const before = await broadcasts(page);
  const tries = Number(await page.getByTestId("pay-result").locator("[data-retries]").getAttribute("data-retries"));
  await page.keyboard.press("Enter");
  await expect.poll(() => broadcasts(page)).toBe(before + 1);
  await expect(page.getByTestId("pay-result-retry")).toBeDisabled();
  await expect.poll(() => focusIn(result)).toBe("dialog");
  return async () => {
    await release.evaluate((r) => r());
    if (answer !== "ok") {
      await expect(page.getByTestId("pay-result").locator("[data-retries]")).toHaveAttribute("data-retries", String(tries + 1));
      await expect(page.getByTestId("pay-result-retry")).toBeEnabled();
      await frames(page);
    }
  };
}

test("keyboard only: an Enter held from the review's passphrase sends once and presses nothing on an unknown result", async ({ page }) => {
  const errors = await open(page, "funded");
  await world(page, (w) => (w.send.broadcast = "unknown"));
  await review(page);
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  await page.keyboard.type(FIXTURE_PASSPHRASE);
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  await page.keyboard.down("Enter");
  const result = page.getByTestId("pay-result");
  await result.waitFor();
  const retry = page.getByTestId("pay-result-retry");
  await expect(retry).toBeFocused();
  for (const until = Date.now() + 1500; Date.now() < until; ) {
    await page.keyboard.down("Enter");
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Enter");
  await page.waitForTimeout(300);
  expect(await broadcasts(page), "broadcasts: the send, none from the held key").toBe(1);
  await expect(retry).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => broadcasts(page)).toBe(2);
  expect(errors).toEqual([]);
});

test("keyboard only: Try again after an unknown outcome keeps focus in the sheet, gives it back to Try again, and leaves it where the user moved it", async ({ page }) => {
  const errors = await open(page, "funded");
  await world(page, (w) => (w.send.broadcast = "unknown"));
  await (await sendHeld(page))();
  const result = page.getByTestId("pay-result");
  const retry = page.getByTestId("pay-result-retry");
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await expect(retry).toBeFocused();

  // A retry that fails is still unknown. With focus left on the dialog, it goes back to Try again.
  let done = await retryHeld(page, result, "noPeers");
  await done();
  await expect(retry).toBeFocused();

  // Shift+Tab while it runs goes to the sheet's last control, and focus stays there when it ends.
  done = await retryHeld(page, result, "noPeers");
  await page.keyboard.press("Shift+Tab");
  await expect.poll(() => focusIn(result)).toBe("last control");
  const moved = await page.evaluate(() => document.activeElement?.outerHTML);
  await done();
  expect(await page.evaluate(() => document.activeElement?.outerHTML)).toBe(moved);

  // Tab while it runs goes to the first.
  await tabTo(page, retry);
  done = await retryHeld(page, result, "ok");
  await page.keyboard.press("Tab");
  await expect.poll(() => focusIn(result)).toBe("first control");
  await done();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

async function openTxDetail(page: Page) {
  await tabTo(page, page.getByTestId("sidebar-activity"));
  await page.keyboard.press("Enter");
  await tabTo(page, page.locator("[data-txid]").first());
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("tx-detail-technical-sheet")).toHaveCount(0);
  // Details open as their own sheet now: a closed <details> with a control inside is put at the end
  // of the sheet, so its hidden control still has to be skipped by the sheet's Tab trap.
  await page.getByTestId("tx-detail").locator(".sheet-body").evaluate((body) => {
    body.insertAdjacentHTML("beforeend", '<details data-testid="closed-disclosure"><summary>More</summary><button type="button">Hidden</button></details>');
  });
  return { sheet: page.getByTestId("tx-detail"), summary: page.getByTestId("closed-disclosure").locator("summary") };
}

test("keyboard only: Tab past a closed disclosure at the end of a sheet wraps to its first control", async ({ page }) => {
  const errors = await open(page, "funded");
  const { sheet, summary } = await openTxDetail(page);
  await tabTo(page, summary);
  await page.keyboard.press("Tab");
  await expect.poll(() => focusIn(sheet)).toBe("first control");
  await page.keyboard.press("Shift+Tab");
  await expect(summary).toBeFocused();
  expect(errors).toEqual([]);
});

test("keyboard only: without checkVisibility, Tab past a closed disclosure still wraps to the first control", async ({ page }) => {
  await page.addInitScript(() => void delete (Element.prototype as Partial<Element>).checkVisibility);
  const errors = await open(page, "funded");
  const { sheet, summary } = await openTxDetail(page);
  await tabTo(page, summary);
  await page.keyboard.press("Tab");
  await expect.poll(() => focusIn(sheet)).toBe("first control");
  expect(errors).toEqual([]);
});

for (const [what, html] of [
  ["a hidden button", '<button type="button" style="visibility: hidden">x</button>'],
  ["a disabled select", "<select disabled><option>x</option></select>"],
  ["a disabled textarea", "<textarea disabled></textarea>"],
  ["a button in a disabled fieldset", '<fieldset disabled><button type="button">x</button></fieldset>'],
  ["an inert button", '<div inert><button type="button">x</button></div>'],
])
  test(`keyboard only: Tab from a sheet's last control wraps to its first when ${what} that takes no focus follows it`, async ({ page }) => {
    const errors = await open(page, "funded");
    const { sheet, summary } = await openTxDetail(page);
    await sheet.locator(".sheet-body").evaluate((body, h) => body.insertAdjacentHTML("beforeend", h), html);
    await tabTo(page, summary);
    await page.keyboard.press("Tab");
    await expect.poll(() => focusIn(sheet)).toBe("first control");
    expect(errors).toEqual([]);
  });

test("keyboard only: a control that handles Tab itself keeps it", async ({ page }) => {
  const errors = await open(page, "funded");
  const { sheet } = await openTxDetail(page);
  await sheet.locator(".sheet-body").evaluate((body) => {
    const input = document.createElement("input");
    input.dataset.testid = "own-tab";
    input.addEventListener("keydown", (e) => e.key === "Tab" && e.preventDefault());
    body.append(input);
  });
  const own = page.getByTestId("own-tab");
  await tabTo(page, own);
  await page.keyboard.press("Tab");
  await expect(own).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(own).toBeFocused();
  expect(errors).toEqual([]);
});

/** The passphrase sheet, typed into with the keyboard and sent with Enter. */
async function passphrase(page: Page) {
  const field = page.getByTestId("grant-sheet").locator("input[type=password]");
  await tabTo(page, field);
  await page.keyboard.type(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
}

test("keyboard: a top-up's result focuses Done, Enter closes it, and the held Enter does not press Top up again", async ({ page }) => {
  const errors = await open(page, "dashpay-registered");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  const topUp = page.getByTestId("profile-top-up");
  await expect(topUp).toBeEnabled();
  await topUp.focus();
  await page.keyboard.press("Enter");
  const body = page.getByTestId("topup-body");
  await expect(body).toHaveAttribute("data-step", "amount");
  await tabTo(page, page.getByTestId("topup-next"));
  await page.keyboard.press("Enter");
  const pay = page.getByTestId("topup-pay");
  await expect(pay).toBeEnabled();
  await tabTo(page, pay);
  await page.keyboard.press("Enter");
  await passphrase(page);
  await expect(body).toHaveAttribute("data-step", "done");

  // The regular top-up has no focusKey: the sheet's watch of its steps moves focus to Done.
  const done = page.getByTestId("topup-done");
  await expect(done).toHaveAttribute("data-result-action", "");
  await expect(done).toBeFocused();

  // Enter held down: its first press closes the result and focus goes back to Top up; the repeats press nothing.
  await page.keyboard.down("Enter");
  await expect(page.getByTestId("topup-sheet")).toHaveCount(0);
  await expect(topUp).toBeFocused();
  for (let i = 0; i < 5; i++) await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  await frames(page);
  await expect(page.getByTestId("topup-sheet")).toHaveCount(0);
  await expect(topUp).toBeFocused();

  // A fresh press does.
  await page.keyboard.press("Enter");
  await expect(body).toHaveAttribute("data-step", "amount");
  expect(errors).toEqual([]);
});

/** Move mixed coins or Return to Core to an unknown outcome, with the keyboard; the resend that
 * follows finds the transaction (resolved), held until the returned release. */
async function unknownOutcome(page: Page, scenario: string, prefix: "move-mixed" | "return-to-core", opener: string) {
  const errors = await open(page, scenario);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
  await page.getByTestId(opener).focus();
  await page.keyboard.press("Enter");
  const body = page.getByTestId(`${prefix}-body`);
  await expect(body).toHaveAttribute("data-step", "confirm");
  await tabTo(page, page.getByTestId(`${prefix}-confirm`));
  await page.keyboard.press("Enter");
  await passphrase(page);
  await expect(body).toHaveAttribute("data-outcome", "unknown");
  await expect(page.getByTestId(`${prefix}-close`)).not.toHaveAttribute("data-result-action");
  await world(page, (w) => void (w.coinjoin.sweepUnknown = {}));
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("resend_mixed_coins"));
  const resend = page.getByTestId(`${prefix}-resend`);
  await resend.focus();
  await page.keyboard.press("Enter");
  await expect(resend).toBeDisabled();
  return { errors, release: () => release.evaluate((r) => r()), sheet: page.getByTestId(`${prefix}-sheet`), close: page.getByTestId(`${prefix}-close`) };
}

test("keyboard: Close that becomes a result's only action leaves focus where the user moved it", async ({ page }) => {
  const { errors, release, sheet, close } = await unknownOutcome(page, "coinjoin-move-unknown", "move-mixed", "coinjoin-move-open");
  // The user moves to the header's close button while the resend runs.
  const x = sheet.locator(".sheet-close");
  await x.focus();
  await expect(x).toBeFocused();
  await release();
  await expect(close).toHaveAttribute("data-result-action", "");
  await frames(page);
  await expect(x).toBeFocused();
  expect(errors).toEqual([]);
});

test("keyboard: Close that becomes a result's only action takes the focus its pressed Resend lost", async ({ page }) => {
  const { errors, release, close } = await unknownOutcome(page, "coinjoin-held-unknown", "return-to-core", "coinjoin-return-open");
  await release();
  await expect(close).toHaveAttribute("data-result-action", "");
  await expect(close).toBeFocused();
  // Enter closes it.
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("return-to-core-sheet")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("keyboard: a focused control that goes disabled leaves focus on the sheet: Escape closes it, Tab stays in it", async ({ page }) => {
  const errors = await open(page, "funded");
  await page.getByTestId("sidebar-activity").click();
  await page.locator("[data-txid]").first().click();
  const sheet = page.getByTestId("tx-detail");
  await expect(sheet).toBeVisible();
  const button = sheet.getByTestId("tx-detail-explorer");
  await button.focus();
  await expect(button).toBeFocused();
  // As a primary does while its action runs ("Checking…"): the browser drops focus to <body>.
  await button.evaluate((el) => ((el as HTMLButtonElement).disabled = true));
  await expect.poll(() => focusIn(sheet)).toBe("dialog");
  await page.keyboard.press("Tab");
  expect(await focusIn(sheet)).not.toMatch(/^outside/);
  await page.keyboard.press("Shift+Tab");
  expect(await focusIn(sheet)).not.toMatch(/^outside/);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  expect(errors).toEqual([]);
});
