import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { PAYEE } from "./wallet";
import { artifactPath, authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// Pay ▸ To a contact ▸ From (C-funding D-C5, P13–P16) on the fixture backend
// (src/fixture/payFromBalance.test.ts): the Dash wallet each time, each source with its balance or
// its reason, a payment from the Platform or the Shielded balance through its confirm and result,
// and the locked banner an unknown one leaves.

const world = <T>(page: Page, fn: (w: NonNullable<Window["__dwFixture"]>["world"]) => T) =>
  page.evaluate(`(${fn.toString()})(window.__dwFixture.world)`) as Promise<T>;

async function openBob(page: Page, theme: Theme = "light", extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", theme, extra));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await page.getByTestId("pay-from").waitFor();
  return errors;
}

async function reviewFromPlatform(page: Page, amount = "0.1") {
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("pay-balance-confirm").waitFor();
}

async function payFromPlatform(page: Page) {
  await reviewFromPlatform(page);
  await authorize(page, page.getByTestId("pay-balance-go"));
  await page.getByTestId("pay-balance-outcome-title").waitFor();
}

type Frame = { title: string | null; text: string | null; status: string | null; line: string; height: number | null; buttons: string[] };

/** From now on, every frame: what the result in the balance sheet says, what a screen reader hears
 * of it, the form's line behind it, the sheet's height and its buttons with where they are. */
async function sampleResult(page: Page) {
  await page.evaluate(() => {
    const frames: Frame[] = [];
    (window as unknown as { __frames: Frame[] }).__frames = frames;
    const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
    const heard = (el: HTMLElement | null | undefined) => {
      if (!el) return null;
      const copy = el.cloneNode(true) as HTMLElement;
      copy.querySelectorAll('[aria-hidden="true"]').forEach((n) => n.remove());
      return copy.textContent;
    };
    const tick = () => {
      const sheet = q("pay-balance-sheet");
      const body = q("pay-balance-body");
      frames.push({
        title: q("pay-balance-outcome-title")?.textContent ?? null,
        text: q("pay-balance-outcome-text")?.textContent ?? null,
        status: heard(body?.querySelector<HTMLElement>('[role="status"]')),
        line: q("pay-lock-resolve")?.textContent ?? "",
        height: sheet ? sheet.getBoundingClientRect().height : null,
        buttons: [...(body?.querySelectorAll<HTMLElement>(".sheet-actions button") ?? [])].map((b) => `${b.textContent}@${Math.round(b.getBoundingClientRect().left)},${Math.round(b.getBoundingClientRect().top)}`),
      });
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

/** The frames that showed a result, each change once. Every one of them agrees with the form: the
 * line behind an open sheet says nothing, so it can never say another outcome than the sheet. */
async function results(page: Page) {
  const frames = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
  const shown = frames.filter((f) => f.title !== null);
  for (const f of shown) expect(f.line, `the form's line behind "${f.title}"`).toBe("");
  return shown.filter((f, i) => i === 0 || JSON.stringify(f) !== JSON.stringify(shown[i - 1]));
}

/** Waits until the result is no longer unknown, or the form behind it says something. */
const settles = (page: Page) =>
  expect.poll(() => page.evaluate(() => {
    const last = (window as unknown as { __frames: Frame[] }).__frames.at(-1);
    return !!last && last.title !== null && (last.title !== "Payment status unknown" || last.line !== "");
  }), { timeout: 15_000 }).toBe(true);

/** Sends, and runs `beforeReply` once the payment is out, before its reply: the payment itself reads the lists that
 * settle a lost reply before it goes out. */
async function sendAnd<T>(page: Page, beforeReply: () => Promise<T>): Promise<T> {
  const reply = await page.evaluateHandle(() => window.__dwFixture!.hold("contact_pay"));
  const paid = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "contact_pay").length);
  const before = await paid();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect.poll(paid).toBe(before + 1);
  const got = await beforeReply();
  await reply.evaluate((go) => go());
  return got;
}

const failActivity = (page: Page, on = true) => page.evaluate((on) => window.__dwFixture!.fail("platform_activity", on ? "feature" : null), on);

/** Sends, and keeps every `read` that could settle the lost reply waiting until the unknown result has been drawn: a
 * busy engine may draw nothing for longer than a read takes. */
async function loseReply(page: Page, read: "platform_activity" | "dashpay_contact") {
  await sampleResult(page);
  const release = await sendAnd(page, () => page.evaluateHandle((read) => window.__dwFixture!.hold(read, undefined, true), read));
  await expect.poll(() => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames.at(-1)?.title), { timeout: 15_000 }).toBe(UNKNOWN.title);
  await release.evaluate((go) => go());
  await settles(page);
}

const UNKNOWN = { title: "Payment status unknown", text: "We couldn't confirm this payment. It may still go through. Don't pay again until it's settled." };
const SENT = { title: "Payment sent", text: "The payment is on its way to Bob Builder’s wallet." };
const NOT_SENT = { title: "Payment not sent", text: "The payment was not sent. You can pay this contact again." };

/** A lost reply's result changes only its words when it settles: the sheet keeps its height and its
 * buttons keep their places, and none of them pays. */
function settledInPlace(shown: Frame[], settled: { title: string; text: string }, finish: string) {
  expect(shown.map((f) => [f.title, f.text])).toEqual([[UNKNOWN.title, UNKNOWN.text], [settled.title, settled.text]]);
  expect(shown.map((f) => f.status)).toEqual([UNKNOWN.title + UNKNOWN.text, settled.title + settled.text]);
  expect(shown[1].height).toBe(shown[0].height);
  const at = (f: Frame) => f.buttons.map((b) => b.split("@")[1]);
  expect(at(shown[1])).toEqual(at(shown[0]));
  expect(shown.map((f) => f.buttons.map((b) => b.split("@")[0]))).toEqual([["Show in Activity", "Close"], ["Show in Activity", finish]]);
}

test("PAY-FROM the form opens on any balance, every source listed with its balance or reason", async ({ page }) => {
  const errors = await openBob(page);
  const from = page.getByTestId("pay-from");
  await expect(from.getByRole("radio", { name: /Any balance/ })).toBeChecked();
  // Every source can be picked; one that cannot pay says why beside it.
  await expect(from.getByRole("radio", { name: /Mixed/ })).toBeEnabled();
  await expect(page.getByTestId("pay-from-platform-balance")).toHaveText("0.40 tDASH");
  await expect(page.getByTestId("pay-from-shielded-balance")).toHaveText("1.25 tDASH");
  await expect(page.getByTestId("pay-from-shielded-reason")).toHaveCount(0);
  await expect(from.getByRole("radio", { name: /Shielded balance/ })).toBeEnabled();
  // Left to the wallet, and with the Dash wallet picked, the form has Max.
  await expect(page.getByTestId("pay-max")).toBeVisible();
  await page.getByTestId("pay-from-core").locator("input").check();
  await expect(page.getByTestId("pay-max")).toBeVisible();
  expect(await seriousAxeViolations(page)).toEqual([]);
  // Platform: no Max, no "subtract fee", no coin control.
  await page.getByTestId("pay-from-platform").locator("input").check();
  await expect(page.getByTestId("pay-max")).toHaveCount(0);
  await expect(page.getByTestId("pay-subtract-fee")).toHaveCount(0);
  // Never remembered: the next form opens on any balance again.
  await page.getByTestId("pay-payee-change").click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-from").getByRole("radio", { name: /Any balance/ })).toBeChecked();
  expect(errors).toEqual([]);
});

test("PAY-FROM pays a contact from the Platform balance", async ({ page }) => {
  const errors = await openBob(page);
  await reviewFromPlatform(page);
  await expect(page.getByTestId("pay-balance-confirm")).toHaveText(
    "Send 0.10 tDASH to Bob Builder from your Platform balance. They receive about 0.09999774 tDASH. Network fee 0.00002 tDASH.",
  );
  // What tells two contacts of one name apart, and the whole debit: the amount and the fee.
  await expect(page.getByTestId("pay-balance-payee")).toHaveText("Bob Builder@bob");
  await expect(page.getByTestId("pay-balance-total")).toHaveText("About 0.10002 tDASH leaves your Platform balance: 0.10 tDASH to Bob Builder and about 0.00002 tDASH in Platform fees.");
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  await expect(page.getByTestId("pay-balance-outcome-text")).toHaveText("The payment is on its way to Bob Builder’s wallet.");
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  // The next payment opens on any balance again (P16).
  await expect(page.getByTestId("pay-from").getByRole("radio", { name: /Any balance/ })).toBeChecked();
  // Activity names who was paid, on the row itself (P10).
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator('[data-txid^="platform:contactPayment:"]').first();
  await expect(row.locator(".tx-row-title")).toHaveText("Paid from Platform");
  await expect(row.locator(".tx-row-party")).toHaveText(["Bob Builder", "@bob"]);
  await expect(row.locator(".tx-row-party").first()).toBeVisible();
  expect(errors).toEqual([]);
});

for (const network of ["mainnet", "testnet"]) test(`PAY-FROM pays a contact directly from Shielded on ${network}`, async ({ page }) => {
  const errors = await openBob(page, "light", `&network=${network}`);
  const unit = network === "mainnet" ? "DASH" : "tDASH";
  await page.getByTestId("pay-from-shielded").locator("input").check();
  await expect(page.getByTestId("pay-problem")).toHaveCount(0);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-balance-confirm")).toContainText(`Send 0.10 ${unit} to Bob Builder from your Shielded balance.`);
  await expect(page.getByTestId("pay-balance-total")).toContainText(`leaves your Shielded balance: 0.10 ${unit} to Bob Builder`);
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  await expect(page.getByTestId("pay-balance-outcome-text")).toHaveText("The payment is on its way to Bob Builder’s wallet.");
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("send_route_start");
  expect(await world(page, (w) => w.pending.shielded!.activity[0])).toMatchObject({ kind: "withdrawal", status: "confirmed", credits: "10000000000", contact: { username: "bob" } });
  expect(errors).toEqual([]);
});

test("PAY-FROM a Shielded payment refused for an unrecorded spend can be sent anyway", async ({ page }) => {
  const errors = await openBob(page);
  await world(page, (w) => {
    w.pending.shielded!.unrecorded = [{ activityId: "sh-9", since: 1_700_000_000 }];
  });
  await page.getByTestId("pay-from-shielded").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-refusal")).toHaveText("A shielded payment from before the restart may still go through. Confirm to send anyway.");
  await expect(page.getByTestId("pay-balance-unrecorded")).toBeVisible();
  await authorize(page, page.getByTestId("pay-balance-anyway"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  expect(errors).toEqual([]);
});

test("PAY-FROM a lost Shielded reply settles from the contact's payments, never from Platform activity", async ({ page }) => {
  const errors = await openBob(page);
  await page.getByTestId("pay-from-shielded").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  // The payout is sent, but its reply is lost.
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
  });
  // The read after the loss finds it: the result says so in place, and the form says nothing behind it.
  await loseReply(page, "dashpay_contact");
  settledInPlace(await results(page), SENT, "Done");
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText("The payment was sent. You can pay this contact again.");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  expect(errors).toEqual([]);
});

test("PAY-FROM a lost Platform reply that a read finds sent becomes Payment sent in place", async ({ page }) => {
  const errors = await openBob(page);
  await reviewFromPlatform(page);
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
  });
  await loseReply(page, "platform_activity");
  settledInPlace(await results(page), SENT, "Done");
  await expect(page.getByTestId("pay-balance-details")).toHaveCount(0);
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-balance-sheet")).toHaveCount(0);
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText("The payment was sent. You can pay this contact again.");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-banner")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("PAY-FROM a lost Platform reply that a read finds never sent becomes Payment not sent in place; Back keeps the amount", async ({ page }) => {
  const errors = await openBob(page);
  await reviewFromPlatform(page);
  // Nothing is recorded, then the reply is lost.
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
    w.pending.platform!.nextPayout = "notSent";
  });
  await loseReply(page, "platform_activity");
  settledInPlace(await results(page), NOT_SENT, "Back to payment");
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-balance-sheet")).toHaveCount(0);
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText(NOT_SENT.text);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
  await expect(page.getByTestId("pay-from").getByRole("radio", { name: /Platform balance/ })).toBeChecked();
  await expect(page.getByTestId("pay-banner")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("PAY-FROM an earlier payment the screen never read is not taken for a later one that was never sent", async ({ page }) => {
  const errors = await openBob(page);
  // The read after the first payment fails, so the screen's own list is from before it.
  await failActivity(page);
  await payFromPlatform(page);
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText(SENT.title);
  await page.getByTestId("pay-balance-done").click();
  await reviewFromPlatform(page, "0.05");
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
    w.pending.platform!.nextPayout = "notSent";
  });
  await failActivity(page, false);
  await loseReply(page, "platform_activity");
  settledInPlace(await results(page), NOT_SENT, "Back to payment");
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText(NOT_SENT.text);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.05");
  expect(errors).toEqual([]);
});

test("PAY-FROM a lost reply settled while the wallet was locked reads the same on the sheet and the form from the first frame", async ({ page }) => {
  const errors = await openBob(page);
  await reviewFromPlatform(page);
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
  });
  await sendAnd(page, () => failActivity(page));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText(UNKNOWN.title);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await failActivity(page, false);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("toolbar").waitFor();
  await sampleResult(page);
  // Send comes back with its payment's result still open.
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await settles(page);
  const shown = await results(page);
  expect(shown.map((f) => f.title).filter((t, i, all) => i === 0 || t !== all[i - 1]).at(-1)).toBe(SENT.title);
  expect(new Set(shown.map((f) => f.height)).size).toBe(1);
  expect(errors).toEqual([]);
});

test("PAY-FROM a lost reply keeps the contact held until a later read settles it", async ({ page }) => {
  const errors = await openBob(page);
  await reviewFromPlatform(page);
  // The payout is recorded and sent, but its reply is lost, and the reads that would settle it fail.
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
  });
  await sampleResult(page);
  await sendAnd(page, () => failActivity(page));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment status unknown");
  // Long enough for the read after the loss to fail: the result stays unknown, and so does the form.
  await page.waitForTimeout(1_000);
  expect((await results(page)).map((f) => [f.title, f.text])).toEqual([[UNKNOWN.title, UNKNOWN.text]]);
  await page.getByTestId("pay-balance-done").click();
  // No reference and no engine lock: the form still holds the contact, and Check again with the
  // read still failing settles nothing.
  await expect(page.getByTestId("pay-banner-text")).toHaveText("A payment to this contact from your Platform balance may have been sent.");
  await expect(page.getByTestId("pay-from")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveCount(0);
  await page.getByTestId("pay-banner-check").click();
  await expect(page.getByTestId("pay-banner-check")).toBeEnabled();
  await expect(page.getByTestId("pay-banner")).toBeVisible();
  await expect(page.getByTestId("pay-from")).toHaveCount(0);
  // Check again after the read answers: the payout was recorded sent.
  await failActivity(page, false);
  await page.getByTestId("pay-banner-check").click();
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText("The payment was sent. You can pay this contact again.");
  await expect(page.getByTestId("pay-banner")).toHaveCount(0);
  await expect(page.getByTestId("pay-from")).toBeVisible();
  expect(errors).toEqual([]);
});

test("PAY-FROM a new payment's confirm, after Check again settled a lost one, moves nothing on the form and says the line once", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  const errors = await openBob(page);
  await reviewFromPlatform(page);
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
  });
  await sendAnd(page, () => failActivity(page));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText(UNKNOWN.title);
  await page.getByTestId("pay-balance-done").click();
  await failActivity(page, false);
  await page.getByTestId("pay-banner-check").click();
  const line = page.getByTestId("pay-lock-resolve");
  await expect(line).toHaveText("The payment was sent. You can pay this contact again.");
  // A second payment from the Platform balance, up to its confirm and back.
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.05");
  await page.getByTestId("pay-fee-line").waitFor();
  const boxes = () => page.evaluate(() => ["pay-from", "pay-continue"].map((id) => {
    const r = document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
    return [id, Math.round(r.top), Math.round(r.height)].join(" ");
  }));
  const before = await boxes();
  await page.evaluate(() => {
    const said: string[] = [];
    (window as unknown as { __said: string[] }).__said = said;
    const tick = () => {
      said.push(document.querySelector('[data-testid="pay-lock-resolve"]')?.textContent ?? "");
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("pay-balance-confirm").waitFor();
  expect(await boxes()).toEqual(before);
  await page.getByTestId("pay-balance-cancel").click();
  await expect(page.getByTestId("pay-balance-sheet")).toHaveCount(0);
  expect(await boxes()).toEqual(before);
  expect([...new Set(await page.evaluate(() => (window as unknown as { __said: string[] }).__said))]).toEqual(["The payment was sent. You can pay this contact again."]);
  expect(errors).toEqual([]);
});

test("PAY-FROM a lost result for a contact shown by a long username scrolls nothing sideways while it is unknown", async ({ page }) => {
  const LONG = Array.from({ length: 63 }, (_, i) => "abcdefghjkmnpqrstuvwxyz"[i % 23]).join("");
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light", "&delay=150"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate((n) => {
    const f = window.__dwFixture!;
    const c = f.world.dashpay!.contacts.find((x) => x.summary.username === "bob")!;
    c.summary = { ...c.summary, username: n, displayName: null };
    c.profile = null;
    c.usernames = [n];
    // The recent contacts may have been read by now, under the old name.
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay!.identities[0].identity } });
  }, LONG);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").filter({ hasText: LONG.slice(0, 10) }).first().click();
  await page.getByTestId("pay-from").waitFor();
  await reviewFromPlatform(page);
  await world(page, (w) => {
    w.pending.platform!.loseReply = true;
  });
  // Every frame from the result's first to its settled one: how far its body scrolls sideways.
  await page.evaluate(() => {
    const seen: [string, number][] = [];
    (window as unknown as { __wide: [string, number][] }).__wide = seen;
    const take = () => {
      const body = document.querySelector<HTMLElement>('[data-testid="pay-balance-sheet"] .sheet-body');
      const title = document.querySelector('[data-testid="pay-balance-outcome-title"]')?.textContent;
      if (body && title) seen.push([title, body.scrollWidth - body.clientWidth]);
    };
    const tick = () => {
      take();
      requestAnimationFrame(tick);
    };
    // Every change to the page too: a starved frame cannot hide the unknown state.
    new MutationObserver(take).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
    requestAnimationFrame(tick);
  });
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText(SENT.title, { timeout: 15_000 });
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const seen = await page.evaluate(() => (window as unknown as { __wide: [string, number][] }).__wide);
  expect(seen.some(([t]) => t === UNKNOWN.title), "an unknown frame was drawn").toBe(true);
  // Main's own sent result already runs this name past the sheet; the unknown one, holding it hidden, does not.
  expect(seen.filter(([t, w]) => t === UNKNOWN.title && w !== 0)).toEqual([]);
  expect(errors).toEqual([]);
});

test("PAY-FROM a chosen balance that empties holds Review with its reason, never pays from the Dash wallet", async ({ page }) => {
  const errors = await openBob(page);
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.platform!.addresses = f.world.pending.platform!.addresses.map((a) => ({ ...a, credits: "0" }));
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } });
  });
  await expect(page.getByTestId("pay-from-platform-reason")).toHaveText("No balance to send from.");
  await expect(page.getByTestId("pay-from").getByRole("radio", { name: /Platform balance/ })).toBeChecked();
  await expect(page.getByTestId("pay-problem")).toHaveText("No balance to send from.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  // Still the Platform form: no Max or coin control of the Dash wallet's.
  await expect(page.getByTestId("pay-max")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
  expect(errors).toEqual([]);
});

test("PAY-FROM the form quotes again after a refused attempt and once a held transfer settles", async ({ page }) => {
  await openBob(page);
  const quotes = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "contact_pay_quote").length);
  // A transfer holds the balance: the quote is refused until it settles, with no edit of the amount.
  await world(page, (w) => {
    const p = w.pending.platform!;
    p.activity = [{ id: "held-1", kind: "moveToCore", state: "pending", credits: "1000000000", address: null, to: "yheld", expectedDuffs: null, feeCredits: null, at: 1, mayLand: true, estimated: false }, ...p.activity];
  });
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await expect(page.getByTestId("pay-problem")).toHaveText("Another Platform transfer is still being confirmed. Try again when it is done.");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.platform!.activity = f.world.pending.platform!.activity.filter((a) => a.id !== "held-1");
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } });
  });
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  // A refused attempt (a grant too small) closes to a new quote, not the one it was refused under.
  await page.evaluate(() => window.__dwFixture!.fail("contact_pay", "budget"));
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-refusal")).toBeVisible();
  const before = await quotes();
  await page.getByTestId("pay-balance-close").click();
  await expect.poll(quotes).toBeGreaterThan(before);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("PAY-FROM retries the contact check before returning to review", async ({ page }) => {
  await openBob(page);
  await reviewFromPlatform(page);
  const pays = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "contact_pay").length);
  await world(page, (w) => {
    const dashpay = w.dashpay!;
    dashpay.contacts.find((c) => c.summary.displayName === "Bob Builder")!.summary.unverified = true;
    dashpay.unverifiedPrepare = "contextUnavailable";
  });
  // Pay checks the unverified contact against Platform, which cannot answer: nothing is paid, and the
  // sheet waits with Try again, not a refusal.
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-updating")).toHaveAttribute("role", "status");
  await expect(page.getByTestId("pay-balance-refusal")).toHaveCount(0);
  expect(await pays()).toBe(1);
  // The quote checks the payee as a draft does, without Pay's check: Try again returns to review.
  await page.getByTestId("pay-balance-retry").click();
  await expect(page.getByTestId("pay-balance-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-balance-updating")).toHaveCount(0);
  // Pay again while Platform still cannot answer: the same wait, still no dead end.
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-updating")).toHaveAttribute("role", "status");
  await expect(page.getByTestId("pay-balance-refusal")).toHaveCount(0);
  expect(await pays()).toBe(2);
  // Once Platform answers, Try again returns to review and Pay goes through.
  await world(page, (w) => {
    w.dashpay!.unverifiedPrepare = undefined;
  });
  await page.getByTestId("pay-balance-retry").click();
  await expect(page.getByTestId("pay-balance-confirm")).toBeVisible();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  expect(await pays()).toBe(3);
});

test("PAY-FROM discreet mode keeps the typed cost with its fee and masks the available balance", async ({ page }) => {
  await openBob(page);
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").pressSequentially("0.5");
  const problem = page.getByTestId("pay-problem");
  const needed = "Not enough on Platform: 0.50006 tDASH needed with the fee";
  await expect(problem).toHaveText(`${needed}, 0.40 tDASH available.`);
  await page.getByTestId("toolbar-discreet").click();
  await expect(problem).toHaveText(`${needed}, #.## available.`);
});

test("PAY-FROM below the minimum names it and points to the Dash wallet", async ({ page }) => {
  await openBob(page);
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.000001");
  await expect(page.getByTestId("pay-problem")).toHaveText("The smallest payment from here is 0.0000119 tDASH. Send a smaller amount from your Dash wallet.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("PAY-FROM an unknown payment locks the contact with the Platform banner", async ({ page }) => {
  const errors = await openBob(page);
  await world(page, (w) => {
    w.pending.platform!.nextPayout = "pending";
  });
  await sampleResult(page);
  await payFromPlatform(page);
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment status unknown");
  await expect(page.getByTestId("pay-balance-outcome-text")).toHaveText("We couldn't confirm this payment. It may still go through. Don't pay again until it's settled.");
  await page.waitForTimeout(1_000);
  expect((await results(page)).map((f) => [f.title, f.text, f.buttons.map((b) => b.split("@")[0])])).toEqual([[UNKNOWN.title, UNKNOWN.text, ["Show in Activity", "Close"]]]);
  await page.getByTestId("pay-balance-done").click();
  await expect(page.getByTestId("pay-banner-text")).toHaveText("A payment to this contact from your Platform balance may have been sent.");
  await expect(page.getByTestId("pay-banner-check")).toBeVisible();
  // A payout's reference is no Core transaction.
  await expect(page.getByTestId("pay-banner-show")).toHaveCount(0);
  await expect(page.getByTestId("pay-from")).toHaveCount(0);
  expect(errors).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`PAY-FROM screenshots ${theme}`, async ({ page }, info) => {
    await openBob(page, theme);
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `pay-from-${theme}-form.png`), fullPage: true });
    await page.getByTestId("pay-from-platform").locator("input").check();
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.screenshot({ path: artifactPath(info, `pay-from-${theme}-platform.png`), fullPage: true });
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-balance-confirm").waitFor();
    await page.screenshot({ path: artifactPath(info, `pay-from-${theme}-confirm.png`), fullPage: true });
    await authorize(page, page.getByTestId("pay-balance-go"));
    await page.getByTestId("pay-balance-outcome-title").waitFor();
    await page.screenshot({ path: artifactPath(info, `pay-from-${theme}-sent.png`), fullPage: true });
    await page.getByTestId("pay-balance-done").click();
    await page.getByTestId("pay-from-platform").locator("input").check();
    await world(page, (w) => {
      w.pending.platform!.nextPayout = "pending";
    });
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-balance-go"));
    await page.getByTestId("pay-balance-outcome-title").waitFor();
    await page.screenshot({ path: artifactPath(info, `pay-from-${theme}-unknown.png`), fullPage: true });
    await page.getByTestId("pay-balance-done").click();
    await page.getByTestId("pay-banner").waitFor();
    await page.screenshot({ path: artifactPath(info, `pay-from-${theme}-locked.png`), fullPage: true });
  });
}


test("PAY-FROM mixed coins held after a mixing session: the Mixed row shows them and says they are held, not that there are none", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("coinjoin-held", "light"));
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-mixed-balance")).toHaveText("0.10 tDASH");
  await expect(page.getByTestId("pay-from-mixed-reason")).toHaveText("None of your mixed coins can be sent right now. Some are held after mixing: Return to wallet on the CoinJoin page frees them.");
  await expect(page.getByTestId("pay-from-mixed").getByRole("radio")).toBeEnabled();
  await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
  expect(errors).toEqual([]);
});

test("PAY-FROM an address payment uses the Mixed source", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-core-balance")).toHaveText("0.00 tDASH");
  await expect(page.getByTestId("pay-from-mixed-balance")).toHaveText("0.20 tDASH");
  await page.getByTestId("pay-from-mixed").getByRole("radio").check();
  await expect(page.getByTestId("pay-address-form")).toContainText("Available (fully mixed): 0.20");
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.200002");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await expect(page.getByTestId("pay-address-form")).toContainText("Available: 0.00");
});
