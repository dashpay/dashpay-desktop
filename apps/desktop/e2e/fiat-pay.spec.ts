import { expect, test, type Page } from "@playwright/test";
import type { World } from "../src/fixture/scenarios";
import { ENTRY_TEXT } from "../src/fiat/entryText";
import { exact, short } from "../src/format/amount";
import { fiatText, minorToDuffs } from "../src/format/fiat";
import { authorize, fixtureUrl, trackPageErrors, sendFromDash } from "./helpers";

// MP-01 slice (c) on the fixture backend: the fiat toggle of Pay's amount field (to an address and to
// a contact) and of Receive's request amount, and the values beside the amounts on Confirm. Fiat is
// converted to duffs in the renderer, half to even; the engine sees only the DASH text it parses.

const PRICE = "49.0967";
/** A Mainnet P2PKH address the fixture accepts. */
const MAIN_PAYEE = "XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
const duffsOf = (minor: bigint) => Number(minorToDuffs(minor, PRICE, "USD"));
const dash = (duffs: number) => `${short(duffs, false)} DASH`;

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

const world = <T>(page: Page, read: (w: World) => T) => page.evaluate(`(${read.toString()})(window.__dwFixture.world)`) as Promise<T>;

async function payToAddress(page: Page) {
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(MAIN_PAYEE);
}

/** The price over 30 minutes old, announced as the engine's `rates` event. */
async function ageThePrice(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.rates.cached = f.world.rates.cached.map((r) => ({ ...r, rateAt: r.rateAt - 3600 }));
    f.world.rates.serves = null;
    f.emit({ kind: "rates" });
  });
}

/** That price fetched again. */
async function freshPrice(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.rates.cached = f.world.rates.cached.map((r) => ({ ...r, rateAt: r.rateAt + 3600 }));
    f.emit({ kind: "rates" });
  });
}

/** A new fresh price, announced as the engine's `rates` event. */
async function newPrice(page: Page, price: string, code = "USD") {
  await page.evaluate(({ price, code }) => {
    const f = window.__dwFixture!;
    f.world.rates.cached = f.world.rates.cached.map((r) => (r.code === code ? { ...r, price } : r));
    f.emit({ kind: "rates" });
  }, { price, code });
}

/** Waits until no engine command has been called for a while. */
async function quiet(page: Page) {
  let last = -1;
  await expect
    .poll(
      async () => {
        const n = await page.evaluate(() => window.__dwFixture!.calls.length);
        const still = n === last;
        last = n;
        return still;
      },
      { intervals: [750], timeout: 15_000 },
    )
    .toBe(true);
}

/** Prices turned on or off through the engine's command, as Settings does, while a form is open. */
async function setPrices(page: Page, enabled: boolean, currency = "USD") {
  await page.evaluate(
    ({ enabled, currency }) =>
      (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<unknown> } }).__TAURI_INTERNALS__.invoke("set_rates_settings", {
        settings: { enabled, currency, disclosed: true },
      }),
    { enabled, currency },
  );
}

test("10.00 USD fills the DASH line, and Confirm shows those duffs as the amount, its value beside", async ({ page }) => {
  const errors = await open(page, "fiat");
  await payToAddress(page);
  const duffs = duffsOf(1000n);
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount-toggle")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByText("Amount (USD)")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("10.00");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(duffs));
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-amount")).toContainText(exact(duffs, false, "DASH"));
  await expect(page.getByTestId("pay-confirm-fiat")).toHaveText(fiatText(duffs, PRICE, "USD", "en-US")!);
  await expect(page.getByTestId("pay-confirm-total-fiat")).toHaveText(/^\$\d+\.\d\d$/);
  await expect(page.getByTestId("pay-confirm-fee-fiat")).toBeVisible();
  expect(errors).toEqual([]);
});

test("in DASH the field shows its value; switching alone never changes the amount", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount").fill("1.23456789");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(fiatText(123_456_789, PRICE, "USD", "en-US")!);
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("60.61");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(123_456_789));
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("1.23456789");
});

test("switched before the DASH typed is read, the field still shows its value", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await expect(page.getByTestId("pay-continue")).toBeVisible();
  const read = await page.evaluateHandle(() => window.__dwFixture!.hold("parse_amount", undefined, true));
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await read.evaluate((go) => go());
  await expect(page.getByTestId("pay-amount")).toHaveValue("12.27");
  await expect(page.getByTestId("pay-amount-other")).toHaveText("0.25 DASH");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("switched while an earlier DASH text is still being read, the field shows the value of the one typed last", async ({ page }) => {
  // Before the page: a clock put in later can't cancel the delay the form opened with, which then empties what it read.
  await page.clock.install();
  await open(page, "fiat");
  await payToAddress(page);
  await expect(page.getByTestId("pay-continue")).toBeVisible();
  const read = await page.evaluateHandle(() => window.__dwFixture!.hold("parse_amount", undefined, true));
  await page.getByTestId("pay-amount").fill("0.25");
  await page.clock.runFor(1_000);
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1_000);
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-amount-toggle").click();
  await read.evaluate((go) => go());
  await page.clock.runFor(20);
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await page.clock.runFor(1_000);
  await page.clock.resume();
  await expect(page.getByTestId("pay-amount")).toHaveValue("24.55");
  await expect(page.getByTestId("pay-amount-other")).toHaveText("0.50 DASH");
});

test("switched while the field still stands on an earlier DASH answer, it shows the value of what is typed now", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount").fill("0.2");
  await expect(page.getByTestId("pay-amount-other")).toHaveText("$9.82");
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1_000);
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await page.clock.runFor(1_000);
  await page.clock.resume();
  await expect(page.getByTestId("pay-amount")).toHaveValue("12.27");
  await expect(page.getByTestId("pay-amount-other")).toHaveText("0.25 DASH");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await newPrice(page, "60.0000");
  await expect(page.getByTestId("pay-amount")).toHaveValue("15.00");
  await expect(page.getByTestId("pay-amount-other")).toHaveText("0.25 DASH");
});

test("fiat that is not an amount is refused, and nothing is estimated", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("10.001");
  await expect(page.getByText(ENTRY_TEXT.invalid("USD"))).toBeVisible();
  await expect(page.getByTestId("pay-amount-other")).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("a stale price disables the toggle and says why", async ({ page }) => {
  await open(page, "fiat-stale");
  await payToAddress(page);
  await expect(page.getByTestId("pay-amount-toggle")).toBeDisabled();
  await expect(page.getByTestId("pay-amount-other-why")).toHaveText(ENTRY_TEXT.notFresh);
  await page.getByTestId("pay-amount").fill("1");
  await expect(page.getByTestId("pay-amount-other")).toHaveClass(/is-stale/);
});

test("a new fresh price converts the typed fiat again; an open Confirm keeps its amount", async ({ page }) => {
  const errors = await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("10.00");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(duffsOf(1000n)));
  const at = (price: string) => Number(minorToDuffs(1000n, price, "USD"));
  await newPrice(page, "51.2345");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(at("51.2345")));
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
  await page.getByTestId("pay-continue").click();
  const amount = exact(at("51.2345"), false, "DASH");
  await expect(page.getByTestId("pay-confirm-amount")).toContainText(amount);
  await expect(page.getByTestId("pay-confirm-fiat")).toHaveText(fiatText(at("51.2345"), "51.2345", "USD", "en-US")!);
  // Another price while Confirm is open: the form behind converts again but re-estimates nothing
  // while the sheet is up, and only the values beside Confirm's amounts move. What is sent is
  // Confirm's amount.
  await newPrice(page, "60.0000");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(at("60.0000")));
  await expect(page.getByTestId("pay-confirm-fiat")).toHaveText(fiatText(at("51.2345"), "60.0000", "USD", "en-US")!);
  await quiet(page);
  expect(
    await page.evaluate(
      (duffs) => Object.values(window.__dwFixture!.world.send.drafts).some((d) => d.recipients[0]?.amount === duffs),
      at("60.0000"),
    ),
  ).toBe(false);
  await expect(page.getByTestId("pay-confirm-amount")).toContainText(amount);
  await expect(page.getByTestId("pay-confirm-amount")).not.toContainText(exact(at("60.0000"), false, "DASH"));
  const before = await world(page, (w) => w.wallets[0].rows.length);
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => world(page, (w) => w.wallets[0].rows.length)).toBe(before + 1);
  const sent = await world(page, (w) => w.wallets[0].rows[0]);
  expect(-sent.amount - (sent.fee ?? 0)).toBe(at("51.2345"));
  expect(errors).toEqual([]);
});

test("a new price that makes the typed fiat too large clears the DASH amount and keeps Review closed", async ({ page }) => {
  const errors = await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("4000000000");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(duffsOf(400_000_000_000n)));
  // Over 81M DASH: the estimate refuses it, for a reason about the DASH amount.
  await expect(page.getByTestId("pay-problem")).toBeVisible();
  await newPrice(page, "40.0000");
  await expect(page.getByText(ENTRY_TEXT.tooLarge)).toBeVisible();
  await expect(page.getByTestId("pay-amount-other")).toHaveCount(0);
  await expect(page.getByTestId("pay-problem")).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  expect(errors).toEqual([]);
});

// The unit under what is typed is the user's alone to change.
for (const form of [
  { name: "Pay", go: payToAddress, id: "pay-amount", next: "pay-continue" },
  { name: "Receive", go: (page: Page) => page.getByTestId("sidebar-receive").click(), id: "request-amount", next: "request-create" },
])
  for (const [text, typed, minor] of [["25", 0, 2500n], ["25", 1, 2500n], ["0.50", 2, 50n], ["0.50", 4, 50n]] as const)
    test(`${form.name}: a price that gets too old after ${typed} keys of ${text} leaves the field in USD with every key, and no DASH amount until there is a new one`, async ({ page }) => {
      await open(page, "fiat");
      await form.go(page);
      const amount = page.getByTestId(form.id);
      const press = async (text: string) => {
        for (const key of text) await page.keyboard.press(key === "." ? "Period" : `Digit${key}`);
      };
      await page.getByTestId(`${form.id}-toggle`).click();
      await amount.click();
      await press(text.slice(0, typed));
      await ageThePrice(page);
      await press(text.slice(typed));
      await expect(amount).toHaveValue(text);
      await expect(page.getByText("Amount (USD)")).toBeVisible();
      await expect(page.getByText(ENTRY_TEXT.notFresh)).toBeVisible();
      await expect(page.getByTestId(`${form.id}-other`)).toHaveCount(0);
      await quiet(page);
      await expect(page.getByTestId(form.next)).toBeDisabled();
      await freshPrice(page);
      await expect(page.getByTestId(`${form.id}-other`)).toHaveText(dash(duffsOf(minor)));
      await expect(amount).toHaveValue(text);
      await expect(page.getByTestId(form.next)).toBeEnabled();
    });

test("a price that gets too old while the review is open: the payment goes as reviewed, and nothing of it stays for the next one", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await sendFromDash(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("10.00");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-amount").waitFor();
  await ageThePrice(page);
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").and(page.locator(":enabled")).click();
  await page.getByTestId("pay-result-sent").waitFor();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await freshPrice(page);
  await quiet(page);
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("Max fills DASH from a currency without a price too", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("10.00");
  await ageThePrice(page);
  await expect(page.getByText(ENTRY_TEXT.notFresh)).toBeVisible();
  await page.getByTestId("pay-max").click();
  await expect(page.getByText("Amount (DASH)")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^\d+\.\d+$/);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("Swap: past the amount's step it is the DASH it was, whatever happens to the euro price", async ({ page }) => {
  await open(page, "fiat");
  await setPrices(page, true, "EUR");
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-unit-fiat").click();
  await page.getByTestId("dex-sell-amount").fill("25");
  await page.getByTestId("dex-sell-next-dest").and(page.locator(":enabled")).click();
  await ageThePrice(page);
  await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await page.getByTestId("dex-sell-next-review").and(page.locator(":enabled")).click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  const line = page.getByTestId("dex-sell-summary-line");
  await expect(line).toContainText("DASH");
  const amount = await line.textContent();
  await freshPrice(page);
  await newPrice(page, "80.0000", "EUR");
  await quiet(page);
  await expect(line).toHaveText(amount!);
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

for (const from of ["Shielded", "the Dash wallet"] as const)
  test(`a review from ${from} keeps its DASH amount while the price goes and another one comes, and that amount is sent`, async ({ page }) => {
    await open(page, "fiat");
    await payToAddress(page);
    if (from === "the Dash wallet") await sendFromDash(page);
    await page.getByTestId("pay-amount-toggle").click();
    await page.getByTestId("pay-amount").fill("10.00");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    const review = page.getByRole("dialog", { name: "Confirm payment" });
    const amount = exact(duffsOf(1000n), false, "DASH");
    await expect(review).toContainText(amount);
    await ageThePrice(page);
    await quiet(page);
    await expect(review).toContainText(amount);
    await freshPrice(page);
    await newPrice(page, "60.0000");
    await quiet(page);
    await expect(review).toContainText(amount);
    await expect(review).not.toContainText(exact(Number(minorToDuffs(1000n, "60.0000", "USD")), false, "DASH"));
    if (from === "Shielded") {
      await authorize(page, review.getByRole("button", { name: "Send", exact: true }));
      await expect(page.getByRole("dialog")).toContainText("Payment sent");
      return expect(page.getByRole("dialog")).toContainText(amount);
    }
    await review.locator('input[type="password"]').fill("demo");
    const before = await world(page, (w) => w.wallets[0].rows.length);
    await review.getByRole("button", { name: "Send", exact: true }).click();
    await expect.poll(() => world(page, (w) => w.wallets[0].rows.length)).toBe(before + 1);
    const sent = await world(page, (w) => w.wallets[0].rows[0]);
    expect(-sent.amount - (sent.fee ?? 0)).toBe(duffsOf(1000n));
  });

test("Send to another chain: Max shown in euros is the same exact DASH once the price is gone", async ({ page }) => {
  await open(page, "fiat");
  await setPrices(page, true, "EUR");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await expect(page.getByTestId("pay-external-footer")).toBeVisible();
  await page.getByTestId("pay-max").and(page.locator(":enabled")).click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^\d+\.\d+$/);
  const max = await page.getByTestId("pay-amount").inputValue();
  await page.getByTestId("pay-unit-fiat").click();
  await expect(page.getByText("Amount (EUR)")).toBeVisible();
  const euros = await page.getByTestId("pay-amount").inputValue();
  await ageThePrice(page);
  await expect(page.getByTestId("pay-unit-fiat")).toBeDisabled();
  await expect(page.getByTestId("pay-amount")).toHaveValue(euros);
  await expect(page.getByTestId("pay-amount-other")).toContainText("DASH");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-unit-dash").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(max);
});

for (const form of [
  { name: "Swap", id: "dex-sell-amount", other: "dex-sell-amount-other", fiat: "dex-sell-unit-fiat", next: "dex-sell-next-dest", go: async (page: Page) => { await page.getByTestId("sidebar-swap").click(); await page.getByTestId("dex-start-sell").click(); } },
  { name: "Send to another chain", id: "pay-amount", other: "pay-amount-other", fiat: "pay-unit-fiat", next: "pay-continue-dex", go: async (page: Page) => { await page.getByTestId("sidebar-pay").click(); await page.getByTestId("pay-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"); } },
])
  test(`${form.name}: a DASH amount only shown in euros stays that amount without a price, and one typed in euros then does not count`, async ({ page }) => {
    await open(page, "fiat");
    await setPrices(page, true, "EUR");
    await form.go(page);
    const amount = page.getByTestId(form.id);
    await amount.fill("0.25");
    await page.getByTestId(form.fiat).and(page.locator(":enabled")).click();
    await expect(amount).not.toHaveValue("0.25");
    const euros = await amount.inputValue();
    await ageThePrice(page);
    await expect(page.getByTestId(form.fiat)).toBeDisabled();
    await expect(amount).toHaveValue(euros);
    await expect(page.getByTestId(form.other)).toContainText("0.25 DASH");
    await expect(page.getByTestId(form.next)).toBeEnabled();
    await amount.fill("5");
    await expect(page.getByTestId(form.next)).toBeDisabled();
    await expect(page.locator(".field-error:visible", { hasText: "EUR price is unavailable." }).first()).toBeVisible();
    await expect(page.getByTestId(form.other).filter({ hasText: "DASH" })).toHaveCount(0);
  });

test("a euro user whose price is gone is offered no dollars in its place", async ({ page }) => {
  await open(page, "fiat");
  await setPrices(page, true, "EUR");
  await page.getByTestId("sidebar-swap").click();
  await ageThePrice(page);
  await page.getByTestId("dex-start-sell").click();
  await expect(page.getByTestId("dex-sell-unit-fiat")).toHaveText("EUR");
  await expect(page.getByTestId("dex-sell-unit-fiat")).toBeDisabled();
  await expect(page.getByText("Amount (DASH)")).toBeVisible();
});

test("without a fresh price the user can go on in DASH, which starts empty", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("10.00");
  await ageThePrice(page);
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByText("Amount (DASH)")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-amount-other-note")).toHaveText(ENTRY_TEXT.notKept("USD"));
  await expect(page.getByTestId("pay-amount-toggle")).toBeDisabled();
});

test("a DASH amount only shown in USD stays that amount when the price gets too old", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount").fill("0.25");
  await expect(page.getByTestId("pay-amount-other")).toContainText("$");
  await page.getByTestId("pay-amount-toggle").click();
  await ageThePrice(page);
  await expect(page.getByTestId("pay-amount-other")).toHaveText("0.25 DASH");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
});

test("another currency chosen in Settings doesn't relabel what was typed", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("25");
  await setPrices(page, true, "EUR");
  await expect(page.getByText(ENTRY_TEXT.unavailable)).toBeVisible();
  await expect(page.getByText("Amount (USD)")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue("25");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await setPrices(page, true);
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(duffsOf(2500n)));
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

// A euro has no price in the swap catalog, which is in dollars.
for (const form of [
  { name: "Swap", id: "dex-sell-amount", unit: "dex-sell-unit-fiat", dash: "dex-sell-unit-dash", next: "dex-sell-next-dest", go: async (page: Page) => { await page.getByTestId("sidebar-swap").click(); await page.getByTestId("dex-start-sell").click(); } },
  { name: "Send to another chain", id: "pay-amount", unit: "pay-unit-fiat", dash: "pay-unit-dash", next: "pay-continue-dex", go: async (page: Page) => { await page.getByTestId("sidebar-pay").click(); await page.getByTestId("pay-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"); } },
])
  for (const [text, typed] of [["25", 0], ["25", 1], ["5.50", 2], ["5.50", 4]] as const)
    test(`${form.name}: a euro price that gets too old after ${typed} keys of ${text} leaves the field in EUR with every key, and nothing to go on with`, async ({ page }) => {
      await open(page, "fiat");
      await setPrices(page, true, "EUR");
      await form.go(page);
      const amount = page.getByTestId(form.id);
      const press = async (text: string) => {
        for (const key of text) await page.keyboard.press(key === "." ? "Period" : `Digit${key}`);
      };
      await page.getByTestId(form.unit).click();
      await amount.click();
      await press(text.slice(0, typed));
      await ageThePrice(page);
      await press(text.slice(typed));
      await expect(amount).toHaveValue(text);
      await expect(page.getByText("Amount (EUR)")).toBeVisible();
      await expect(page.getByText("EUR price is unavailable.").first()).toBeVisible();
      await quiet(page);
      await expect(page.getByTestId(form.next)).toBeDisabled();
      await freshPrice(page);
      await expect(amount).toHaveValue(text);
      await expect(page.getByTestId(form.next)).toBeEnabled();
    });

test("Max fills DASH, as always", async ({ page }) => {
  await open(page, "fiat");
  await payToAddress(page);
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount-toggle")).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByText("Amount (DASH)")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^\d+\.\d{2,8}$/);
});

for (const scenario of ["funded", "fiat-off"]) {
  test(`${scenario}: no toggle and no value line`, async ({ page }) => {
    await open(page, scenario);
    await payToAddress(page);
    await page.getByTestId("pay-amount").fill("1");
    await expect(page.getByTestId("pay-amount-toggle")).toHaveCount(0);
    await expect(page.getByTestId("pay-amount-other")).toHaveCount(0);
  });
}

test("discreet mode: no toggle and no value line", async ({ page }) => {
  await open(page, "fiat");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
  await payToAddress(page);
  await page.getByTestId("pay-amount").fill("1");
  await expect(page.getByTestId("pay-amount-toggle")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount-other")).toHaveCount(0);
});

// The contact form shares the amount (`SendAmount`) with Pay to an address. The fixture's contacts pay testnet
// addresses, which a Mainnet session refuses, so this stops at the converted amount; Confirm is the
// first test's.
test("paying a contact takes the amount in fiat too", async ({ page }) => {
  await open(page, "fiat-contacts");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByText("Amount (USD)")).toBeVisible();
  await page.getByTestId("pay-amount").fill("5");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(dash(duffsOf(500n)));
  await page.getByTestId("pay-amount-toggle").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(exact(duffsOf(500n), false, "DASH"));
});

// C5b: fiat whose duffs are past what a number holds exactly (over 90 million DASH) is refused with
// a reason, never left as an empty DASH amount; yen has no minor unit.
const TOO_LARGE = [
  ["fiat", "5000000000"],
  ["fiat", "999999999999999.99"],
  ["fiat-jpy", "1000000000000"],
] as const;
for (const [scenario, text] of TOO_LARGE) {
  test(`C5b ${scenario} ${text}: Pay refuses it, with the reason`, async ({ page }) => {
    await open(page, scenario);
    await payToAddress(page);
    await page.getByTestId("pay-amount-toggle").click();
    await page.getByTestId("pay-amount").fill(text);
    await expect(page.getByText(ENTRY_TEXT.tooLarge)).toBeVisible();
    await expect(page.getByTestId("pay-amount-other")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  });

  test(`C5b ${scenario} ${text}: Receive refuses it and makes no request`, async ({ page }) => {
    await open(page, scenario);
    await page.getByTestId("sidebar-receive").click();
    const before = await world(page, (w) => w.wallets[0].receive.requests.length);
    await page.getByTestId("request-amount-toggle").click();
    await page.getByTestId("request-amount").fill(text);
    await expect(page.getByText(ENTRY_TEXT.tooLarge)).toBeVisible();
    await expect(page.getByTestId("request-create")).toBeDisabled();
    await page.getByTestId("request-amount").press("Enter");
    await page.waitForTimeout(500);
    expect(await world(page, (w) => w.wallets[0].receive.requests.length)).toBe(before);
  });
}

test("C5b: paying a contact refuses a fiat amount too large to convert", async ({ page }) => {
  await open(page, "fiat-contacts");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("5000000000");
  await expect(page.getByText(ENTRY_TEXT.tooLarge)).toBeVisible();
  await expect(page.getByTestId("pay-amount-other")).toHaveCount(0);
});

// Off clears the cached price (rates-engine §1): the value line goes, a field in fiat keeps its unit and what
// was typed with no DASH amount, and on again nothing converts until a new fetch.
for (const form of [
  { name: "Pay", go: payToAddress, id: "pay-amount" },
  { name: "Receive", go: (page: Page) => page.getByTestId("sidebar-receive").click(), id: "request-amount" },
]) {
  test(`${form.name}: prices off while typing in fiat leave the field in USD, with no DASH amount`, async ({ page }) => {
    const errors = await open(page, "fiat");
    await form.go(page);
    await page.getByTestId(`${form.id}-toggle`).click();
    await page.getByTestId(form.id).fill("12.34");
    await expect(page.getByTestId(`${form.id}-other`)).toHaveText(dash(duffsOf(1234n)));

    await setPrices(page, false);
    for (const on of [false, true]) {
      if (on) await setPrices(page, true);
      await expect(page.getByText(ENTRY_TEXT.unavailable)).toBeVisible();
      await expect(page.getByTestId(`${form.id}-other`)).toHaveCount(0);
      await expect(page.getByTestId(form.id)).toHaveValue("12.34");
      await expect(page.getByText("Amount (USD)")).toBeVisible();
    }
    await page.getByTestId(`${form.id}-toggle`).click();
    await expect(page.getByText("Amount (DASH)")).toBeVisible();
    await expect(page.getByTestId(form.id)).toHaveValue("");
    expect(errors).toEqual([]);
  });
}

// Fiat that converts to nothing leaves no DASH amount: going back to DASH says so, never "kept".
for (const form of [
  { name: "Pay", go: payToAddress, id: "pay-amount" },
  { name: "Receive", go: (page: Page) => page.getByTestId("sidebar-receive").click(), id: "request-amount" },
]) {
  test(`${form.name}: leaving fiat that is not an amount says no amount is set`, async ({ page }) => {
    const errors = await open(page, "fiat");
    await form.go(page);
    await page.getByTestId(`${form.id}-toggle`).click();
    await page.getByTestId(form.id).fill("12.345");
    await expect(page.getByText(ENTRY_TEXT.invalid("USD"))).toBeVisible();
    await page.getByTestId(`${form.id}-toggle`).click();
    await expect(page.getByTestId(`${form.id}-other-note`)).toHaveText(ENTRY_TEXT.notKept("USD"));
    await expect(page.getByTestId(form.id)).toHaveValue("");
    await expect(page.getByText("Amount (DASH)")).toBeVisible();
    expect(errors).toEqual([]);
  });
}

test.describe("Receive", () => {
  test("a request amount typed in fiat stores the duffs it converts to", async ({ page }) => {
    await open(page, "fiat");
    await page.getByTestId("sidebar-receive").click();
    const duffs = duffsOf(2550n);
    await page.getByTestId("request-amount-toggle").click();
    await page.getByTestId("request-amount").fill("25.50");
    await expect(page.getByTestId("request-amount-other")).toHaveText(dash(duffs));
    await page.getByTestId("request-create").and(page.locator(":enabled")).waitFor();
    await page.getByTestId("request-create").click();
    await expect.poll(() => world(page, (w) => w.wallets[0].receive.requests[0]?.amount)).toBe(duffs);
  });

  test("each stored request shows its value now; discreet hides it, and prices off remove it", async ({ page }) => {
    const errors = await open(page, "fiat");
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("request-amount").fill("1.5");
    await page.getByTestId("request-create").and(page.locator(":enabled")).waitFor();
    await page.getByTestId("request-create").click();
    await page.keyboard.press("Escape");
    const id = await world(page, (w) => w.wallets[0].receive.requests[0].id);
    const line = page.getByTestId(`request-fiat-${id}`);
    await expect(line).toHaveText(fiatText(150_000_000, PRICE, "USD", "en-US")!);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
    await expect(line).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
    await expect(line).toBeVisible();
    await setPrices(page, false);
    await expect(line).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("fiat that is not an amount never makes an any-amount request", async ({ page }) => {
    await open(page, "fiat");
    await page.getByTestId("sidebar-receive").click();
    const before = await world(page, (w) => w.wallets[0].receive.requests.length);
    await page.getByTestId("request-amount-toggle").click();
    await page.getByTestId("request-amount").fill("25.505");
    await expect(page.getByText(ENTRY_TEXT.invalid("USD"))).toBeVisible();
    await expect(page.getByTestId("request-create")).toBeDisabled();
    await page.getByTestId("request-amount").press("Enter");
    expect(await world(page, (w) => w.wallets[0].receive.requests.length)).toBe(before);
  });
});
