import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { artifactPath, authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, openPaySection, trackPageErrors, type Theme } from "./helpers";
import { dashWalletHolds } from "./sendFunds";

// Pay ▸ every source to every kind of address: each of the twelve pairs is selectable and says how
// it pays. Shielded or Platform to a Dash address, or the Dash wallet to a Shielded one, is one payment
// under one authorization, routed by destination; a source that pays an address through that address's
// own balance offers the move first. A started route opens its own sheet; after that it lives in history
// and Home (route-pending.spec.ts), never as a card on Pay.

const ADDRESSES = {
  core: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf",
  shielded: "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2",
  platform: "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h",
} as const;
type Dest = keyof typeof ADDRESSES;
const SOURCES = ["core", "mixed", "shielded", "platform"] as const;
type Source = (typeof SOURCES)[number];

/** How the form pays `source` → `dest` (sendMatrix.ts). */
const HOW: Record<`${Source}→${Dest}`, "direct" | "twoStep" | "moveFirst"> = {
  "core→core": "direct", "core→shielded": "direct", "core→platform": "moveFirst",
  "mixed→core": "direct", "mixed→shielded": "moveFirst", "mixed→platform": "moveFirst",
  "shielded→core": "twoStep", "shielded→shielded": "direct", "shielded→platform": "moveFirst",
  "platform→core": "twoStep", "platform→shielded": "moveFirst", "platform→platform": "direct",
};


async function payTo(page: Page, scenario: string, theme: Theme, address: string, amount = "", extra = "") {
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  if (amount) await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("pay-address").fill(address);
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
}

/** A coin's row in the coin list, by its amount. */
const coinRow = (page: Page, amount: string) => page.getByTestId("coin-table").locator("tbody tr").filter({ hasText: amount });

/** Send with the coins of these amounts chosen in Advanced, before any recipient. */
async function chooseCoins(page: Page, theme: Theme, amounts: string[]) {
  await page.goto(fixtureUrl("shielded-empty", theme));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  for (const amount of amounts) await coinRow(page, amount).locator("input").check();
  await page.getByTestId("coins-done").click();
  await expect(page.getByTestId("coins-sheet")).toHaveCount(0);
}

async function payShielded(page: Page, amount: string) {
  await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("pay-address").fill(ADDRESSES.shielded);
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
}

for (const theme of FUNCTIONAL_THEMES) {
  for (const dest of Object.keys(ADDRESSES) as Dest[]) {
    test(`SEND-MATRIX every source can be picked for a ${dest} address (${theme})`, async ({ page }, info) => {
      const errors = trackPageErrors(page);
      await payTo(page, "coinjoin-mixing", theme, ADDRESSES[dest]);
      for (const source of SOURCES) {
        const row = page.getByTestId(`pay-from-${source}`);
        const radio = row.getByRole("radio");
        await expect(radio).toBeEnabled();
        await radio.check();
        await expect(radio).toBeChecked();
        const how = HOW[`${source}→${dest}`];
        await expect(page.getByTestId("pay-route-warning")).toHaveCount(0);
        await expect(page.getByTestId(`pay-from-${source}-next`)).toHaveCount(how === "moveFirst" ? 1 : 0);
        if (how === "moveFirst") await expect(page.getByTestId(`pay-from-${source}-reason`)).toContainText("directly");
        await fontsReady(page);
        await page.screenshot({ path: artifactPath(info, `send-matrix-${theme}-${source}-to-${dest}.png`), fullPage: true });
      }
      expect(errors).toEqual([]);
    });
  }

  for (const source of ["shielded", "platform"] as const) {
    test(`SEND-MATRIX ${source} to a Dash address takes one authorization, and its sheet follows it (${theme})`, async ({ page }, info) => {
      const errors = trackPageErrors(page);
      await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
      await page.getByTestId(`pay-from-${source}`).getByRole("radio").check();
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      await expect(page.getByTestId("pay-address-form")).not.toContainText(/directly|step [12]|merchant/i);
      if (source === "shielded") await page.getByTestId("pay-amount").press("Enter");
      else await page.getByTestId("pay-continue").click();
      const sheet = page.getByTestId("pay-route-sheet");
      await expect(sheet.getByRole("heading", { name: "Confirm payment" })).toBeVisible();
      await expect(page.getByTestId("pay-route-confirm-to")).toHaveText(ADDRESSES.core);
      await expect(page.getByTestId("pay-route-confirm-amount")).toContainText("0.1");
      await expect(page.getByTestId("pay-route-fee")).toContainText("tDASH");
      await expect(page.getByTestId("pay-route-total")).toContainText("0.1");
      // What is paid, to whom, the fee and the total: nothing about steps.
      await expect(sheet).not.toContainText(/credit|step [12]|two-step|finish|automatic/i);
      await expect(page.getByTestId("pay-route-go")).toHaveText("Send");
      await fontsReady(page);
      await page.screenshot({ path: artifactPath(info, `send-route-${theme}-confirm-${source}.png`), fullPage: true });
      await page.evaluate(() => { window.__dwFixture!.world.sendRoutePaysAfterMs = null; });
      await authorize(page, page.getByTestId("pay-route-go"));
      // One sheet from Send to the result: sending, then sent, with no card behind it meanwhile.
      const progress = page.getByTestId("pay-route-progress");
      await expect(progress).toHaveAttribute("data-state", "sending");
      await expect(sheet).toContainText("Sending payment");
      await expect(page.getByTestId("pay-route-row")).toHaveCount(0);
      expect(await page.evaluate(() => window.__dwFixture!.payRoute("route-1"))).toBe(true);
      await expect(progress).toHaveAttribute("data-state", "sent");
      await expect(sheet).toContainText("Payment sent");
      await expect(page.getByTestId("pay-route-progress-text")).toHaveText(`Sent to ${ADDRESSES.core}`);
      await expect(sheet).not.toContainText(/credit|step [12]|finish|resume/i);
      await expect(page.getByTestId("pay-route-done")).toBeFocused();
      await page.getByTestId("pay-route-done").click();
      await expect(sheet).toHaveCount(0);
      // Done leaves nothing of the payment on Send.
      await expect(page.getByTestId("pay-routes")).toHaveCount(0);
      await expect(page.getByTestId("pay-amount")).toHaveValue("");
      const calls = await page.evaluate(() => window.__dwFixture!.calls);
      expect(calls.filter((call) => call === "authorize_set")).toHaveLength(1);
      expect(calls.filter((call) => call === "send_route_start")).toHaveLength(1);
      expect(calls.filter((call) => call === "send_route_dismiss")).toHaveLength(1);
      expect(errors).toEqual([]);
    });
  }

  test(`SEND-MATRIX a payment lands on its own, and Escape on its result leaves nothing behind (${theme})`, async ({ page }) => {
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    // The fixture pays it a moment later, as the engine does: no click in between.
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_dismiss"))).toHaveLength(1);
  });

  test(`SEND-MATRIX a payment that lands before Send's own answer shows sent at once, and Done leaves nothing behind (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    // The engine answers Start only once its own records are settled; the recipient is paid before.
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      (window as unknown as { releaseStart: () => void }).releaseStart = fixture.hold("send_route_start");
    });
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(progress).toHaveAttribute("data-state", "sent");
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(`Sent to ${ADDRESSES.core}`);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_start"))).toHaveLength(1);
    await page.getByTestId("pay-route-done").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    // Start still runs: the paid route is forgotten when it ends, and its card never shows meanwhile.
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_dismiss"))).toHaveLength(0);
    await page.evaluate(() => (window as unknown as { releaseStart: () => void }).releaseStart());
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_dismiss").length)).toBe(1);
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
    // The next payment's confirmation starts clean.
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-address").fill(ADDRESSES.core);
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm")).toBeVisible();
    await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  for (const code of ["internal", "platform.unavailable"]) test(`SEND-MATRIX a payment that landed stays sent when Send's own answer fails with ${code} (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await page.evaluate((failure) => {
      const fixture = window.__dwFixture!;
      fixture.world.sendRouteStartFailure = { code: failure, message: "settling failed", data: null } as never;
      (window as unknown as { releaseStart: () => void }).releaseStart = fixture.hold("send_route_start");
    }, code);
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(progress).toHaveAttribute("data-state", "sent");
    await page.evaluate(() => (window as unknown as { releaseStart: () => void }).releaseStart());
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_routes").length)).toBeGreaterThan(2);
    // Neither "status unknown" nor the confirmation with Send on it again.
    await expect(progress).toHaveAttribute("data-state", "sent");
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    await expect(page.getByTestId("pay-route-go")).toHaveCount(0);
    await page.getByTestId("pay-route-done").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_dismiss").length)).toBe(1);
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_start"))).toHaveLength(1);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a payment that fails as it lands stays sent, before the sheet's next read (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      fixture.world.sendRoutePaysAfterMs = null;
      fixture.world.sendRouteStartFailure = { code: "internal", message: "settling failed", data: null } as never;
      (window as unknown as { releaseStart: () => void }).releaseStart = fixture.hold("send_route_start");
    });
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(progress).toHaveAttribute("data-state", "sending");
    // Paid with no event to say so: what the sheet last read still says it is on its way.
    await page.evaluate(() => {
      const routes = Object.values(window.__dwFixture!.world.sendRoutes ?? {})[0]!;
      routes[0] = { ...routes[0]!, state: { kind: "sent", txid: "5e".repeat(32) }, auto: { kind: "off" } };
      (window as unknown as { releaseStart: () => void }).releaseStart();
    });
    await expect(progress).toHaveAttribute("data-state", "sent");
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    await expect(page.getByTestId("pay-route-go")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX an earlier payment of the same amount to the same address is not taken for the new one (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.evaluate(() => { window.__dwFixture!.world.sendRoutePaysAfterMs = null; });
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(page.getByTestId("pay-route-progress-note")).toHaveText("You can close this. The payment keeps going.");
    await page.getByTestId("pay-route-close").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.payRoute("route-1"));
    // The first payment is paid (its history row keeps it; Pay has no card).
    await expect.poll(() => page.evaluate(() => Object.values(window.__dwFixture!.world.sendRoutes!)[0][0].state.kind)).toBe("sent");
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-address").fill(ADDRESSES.core);
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    // The first payment's change comes back with the refresh after it.
    await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
    await page.getByTestId("pay-continue").click();
    await page.evaluate(() => {
      (window as unknown as { releaseStart: () => void }).releaseStart = window.__dwFixture!.hold("send_route_start");
    });
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(progress).toHaveAttribute("data-state", "sending");
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_routes").length);
    const before = await reads();
    await expect.poll(reads, { timeout: 15_000 }).toBeGreaterThan(before + 1);
    await expect(progress).toHaveAttribute("data-state", "sending");
    await page.evaluate(() => (window as unknown as { releaseStart: () => void }).releaseStart());
    await expect(page.getByTestId("pay-route-progress-note")).toHaveText("You can close this. The payment keeps going.");
    await page.evaluate(() => window.__dwFixture!.payRoute("route-2"));
    await expect(progress).toHaveAttribute("data-state", "sent");
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX with the payments unreadable at Send, the sheet waits for Send's own answer (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      fixture.fail("send_routes", "feature");
      (window as unknown as { releaseStart: () => void }).releaseStart = fixture.hold("send_route_start");
    });
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(progress).toHaveAttribute("data-state", "sending");
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("send_route_start"))).toBe(true);
    await page.evaluate(() => window.__dwFixture!.fail("send_routes", null));
    await page.waitForFunction(() => Object.values(window.__dwFixture!.world.sendRoutes ?? {})[0]?.some((route) => route.state.kind === "sent"));
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_routes").length);
    const before = await reads();
    await expect.poll(reads, { timeout: 15_000 }).toBeGreaterThan(before + 1);
    await expect(progress).toHaveAttribute("data-state", "sending");
    await page.evaluate(() => (window as unknown as { releaseStart: () => void }).releaseStart());
    await expect(progress).toHaveAttribute("data-state", "sent");
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a payment keeps one footprint from sending to sent (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.evaluate(() => { window.__dwFixture!.world.sendRoutePaysAfterMs = null; });
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(progress).toHaveAttribute("data-state", "sending");
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText(`Sending to ${ADDRESSES.core}`);
    await expect(page.getByTestId("pay-route-progress-note")).toHaveText("You can close this. The payment keeps going.");
    // Focus stayed in the sheet when Send went away, on the one thing to do there.
    await expect(page.getByTestId("pay-route-close")).toBeFocused();
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-sheet-sending.png`), fullPage: true });
    const sending = await page.getByTestId("pay-route-sheet").boundingBox();
    const closeAt = await page.getByTestId("pay-route-close").boundingBox();
    // The network pays it: the sheet turns to its result where it stands.
    expect(await page.evaluate(() => window.__dwFixture!.payRoute("route-1"))).toBe(true);
    await expect(progress).toHaveAttribute("data-state", "sent");
    await expect(page.getByTestId("pay-route-progress-note")).toHaveText("");
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-sheet-sent.png`), fullPage: true });
    expect(await page.getByTestId("pay-route-sheet").boundingBox()).toEqual(sending);
    expect(await page.getByTestId("pay-route-done").boundingBox()).toEqual(closeAt);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a payment left while it sends goes on in its history row (${theme})`, async ({ page }) => {
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await page.evaluate(() => { window.__dwFixture!.world.sendRoutePaysAfterMs = null; });
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sending");
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    // No card on Pay: the payment goes on in its history row, whose sheet shows it on its way.
    await page.getByTestId("sidebar-home").click();
    const row = page.locator('[data-txid="route:route-1"]');
    await expect(row).toContainText("Pending");
    await row.click();
    const facts = page.getByTestId("route-sheet-facts");
    await expect(facts).toHaveAttribute("data-auto", "armed");
    await expect(facts).toHaveAttribute("data-state", "moving");
    await expect(page.getByTestId("route-sheet-to")).toContainText(ADDRESSES.core);
    await expect(page.getByTestId("route-sheet-finish")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_dismiss"))).toHaveLength(0);
  });

  test(`SEND-MATRIX a payment that needs the user says so in its sheet and resumes there (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await page.evaluate(() => { window.__dwFixture!.world.sendRoutePaysAfterMs = null; });
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    const progress = page.getByTestId("pay-route-progress");
    await expect(progress).toHaveAttribute("data-state", "sending");
    // The funds arrived, but nothing sends them on its own any more (a lock took the authorization).
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      const routes = Object.values(fixture.world.sendRoutes!)[0];
      routes[0] = { ...routes[0], state: { kind: "ready" }, arrivedDuffs: routes[0].step1ExpectedDuffs, auto: { kind: "off" } };
      fixture.emit({ kind: "historyChanged", network: fixture.world.launch.network.dirName, walletId: routes[0] && Object.keys(fixture.world.sendRoutes!)[0], txids: [] });
    });
    await expect(progress).toHaveAttribute("data-state", "stopped");
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment pending");
    await expect(page.getByTestId("pay-route-progress-text")).toHaveText("Resume this payment to send it to the recipient.");
    await expect(page.getByTestId("pay-route-resume")).toBeFocused();
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-sheet-resume.png`), fullPage: true });
    await authorize(page, page.getByTestId("pay-route-resume"), { or: page.locator('[data-testid="pay-route-progress"][data-state="sent"]') });
    await expect(progress).toHaveAttribute("data-state", "sent");
    // Resume's own answer showed it sent: no second Resume, and no refusal under a paid payment.
    await expect(page.getByTestId("pay-route-resume")).toHaveCount(0);
    await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
    await page.getByTestId("pay-route-done").click();
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_finish"))).toHaveLength(1);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a payment refused at Send goes back to its confirmation with the reason, and keeps the form (${theme})`, async ({ page }) => {
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await page.getByTestId("pay-continue").click();
    await page.evaluate(() => window.__dwFixture!.fail("send_route_start", "feature"));
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toBeVisible();
    await expect(page.getByTestId("pay-route-confirm")).toBeVisible();
    await expect(page.getByTestId("pay-route-progress")).toHaveCount(0);
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    await page.getByTestId("pay-route-back").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
    await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESSES.core);
  });

  test(`SEND-MATRIX Dash wallet pays a Shielded address with no Shielded balance (${theme})`, async ({ page }) => {
    await payTo(page, "shielded-empty", theme, ADDRESSES.shielded, "0.1");
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-from-core-next")).toHaveCount(0);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText(ADDRESSES.shielded);
    await expect(page.getByTestId("pay-route-confirm-from")).toHaveText("Dash wallet");
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    const pool = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!);
    expect(pool.balance).toBe("0");
    expect(pool.activity[0]).toMatchObject({ counterparty: ADDRESSES.shielded, credits: "10000000000", direction: "out" });
  });

  test(`SEND-MATRIX coin control pays a Shielded address from the chosen coins (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await chooseCoins(page, theme, ["2.5"]);
    await payShielded(page, "0.1");
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    // The choice stays in sight, the Dash wallet's figure is the chosen coin's, and Review is open.
    await expect(page.getByText("Clear your coin selection")).toHaveCount(0);
    await expect(page.getByTestId("pay-route-coins").getByTestId("coin-chosen")).toHaveText(/^1 coin · /);
    await expect(page.getByTestId("pay-from-core-balance")).toHaveText("2.50 tDASH");
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText(ADDRESSES.shielded);
    await expect(page.getByTestId("pay-route-confirm-from")).toHaveText("Dash wallet");
    await expect(page.getByTestId("pay-route-confirm-coins")).toHaveText("Only your selected coin");
    // Refused at Send: Back is the form as it was, the choice still made.
    await page.evaluate(() => window.__dwFixture!.fail("shield_payment", "feature"));
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toBeVisible();
    await page.getByTestId("pay-route-back").click();
    await expect(page.getByTestId("pay-route-coins").getByTestId("coin-chosen")).toHaveText(/^1 coin · /);
    await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESSES.shielded);
    await page.evaluate(() => window.__dwFixture!.fail("shield_payment", null));
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    // The payment was authorized for the chosen coin's plan, and paid the recipient.
    const paid = await page.evaluate(() => {
      const { world } = window.__dwFixture!;
      const plans = world.grants.map((g) => g.grant.purpose).flatMap((p) => (p.kind === "shieldPayment" ? [p.plan] : []));
      return { plan: plans.at(-1), row: world.pending.shielded!.activity[0] };
    });
    expect(paid.plan).toMatch(/:coins:[0-9a-f]{64}:\d+$/);
    expect(paid.row).toMatchObject({ counterparty: ADDRESSES.shielded, credits: "10000000000", direction: "out" });
    // Sent: the next payment starts without the spent choice.
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await page.getByTestId("sidebar-pay").click();
    await expect(page.getByTestId("pay-route-coins")).toHaveCount(0);
    await openPaySection(page, "pay-more-options");
    await expect(page.getByTestId("coin-choice-any")).toBeChecked();
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a payment to a Shielded address is worked out again when the wallet's coins change (${theme})`, async ({ page }) => {
    const lock = (on: boolean) =>
      page.evaluate((on) => {
        const f = window.__dwFixture!;
        const wallet = f.world.wallets[0];
        for (const c of wallet.coins) if (c.confirmations > 0 && c.amount > 19_698_287) Object.assign(c, { userLocked: on, spendable: !on });
        f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
      }, on);
    const problem = page.getByTestId("pay-problem");
    const review = page.getByTestId("pay-continue");
    await chooseCoins(page, theme, ["2.50"]);
    await payShielded(page, "0.3");
    await expect(review).toBeEnabled();
    await lock(true);
    await expect(problem).toHaveText("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.");
    await expect(review).toBeDisabled();
    await lock(false);
    await expect(review).toBeEnabled();
    // From any coins: what is left is too little, until more is there.
    await page.getByTestId("pay-route-coins").getByTestId("coin-choice-any").check();
    await expect(review).toBeEnabled();
    await lock(true);
    await expect(review).toBeDisabled();
    await expect(problem).toBeVisible();
    await lock(false);
    await expect(problem).toHaveCount(0);
    await expect(review).toBeEnabled();
  });

  for (const from of ["chosen", "any"] as const)
    test(`SEND-MATRIX from ${from} coins, a payment to a Shielded address asks the network again only when what can pay changes (${theme})`, async ({ page }) => {
      const asked = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shield_payment_quote").length);
      /** The engine says that coins changed: each one's confirmations, and what `hold` says of the chosen one. */
      const event = (hold: boolean | null) =>
        page.evaluate((hold) => {
          const f = window.__dwFixture!;
          const wallet = f.world.wallets[0];
          for (const c of wallet.coins) if (c.confirmations > 0) c.confirmations++;
          if (hold !== null) Object.assign(wallet.coins.find((c) => c.amount === 250_000_000)!, { userLocked: hold, spendable: !hold });
          const at = { walletId: wallet.summary.walletId, network: f.world.launch.network.dirName };
          f.emit({ kind: "balances", ...at, balances: wallet.summary.balances! });
          f.emit({ kind: "coinJoin", ...at });
        }, hold);
      const review = page.getByTestId("pay-continue");
      const coinsRead = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "utxos").length);
      /** The page has read the coins again after each of `acts`, and had the time to ask for a quote. */
      const afterCoins = async (...acts: (() => Promise<void>)[]) => {
        for (const act of acts) {
          const read = await coinsRead();
          await act();
          await expect.poll(coinsRead).toBeGreaterThan(read);
        }
        await page.waitForTimeout(400);
      };
      await chooseCoins(page, theme, ["2.50"]);
      await payShielded(page, "0.3");
      await expect(review).toBeEnabled();
      if (from === "any") {
        await page.getByTestId("pay-route-coins").getByTestId("coin-choice-any").check();
        await expect(review).toBeEnabled();
      }
      const before = await asked();
      // A quote asked for now would be held, and Review with it.
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shield_payment_quote", undefined, true));
      await afterCoins(...Array.from({ length: 10 }, () => () => event(null)));
      await expect(review).toBeEnabled();
      expect(await asked()).toBe(before);
      // The chosen coin is locked: Review waits for the answer.
      await event(true);
      await expect(review).toBeDisabled();
      await expect.poll(asked).toBe(before + 1);
      await release.evaluate((r) => r());
      if (from === "chosen") await expect(page.getByTestId("pay-problem")).toContainText("A selected coin can't pay a Shielded address.");
      await event(false);
      await expect(review).toBeEnabled();
      // The review keeps its own copy: nothing is asked behind it, whatever changes.
      await review.click();
      await expect(page.getByTestId("pay-route-sheet")).toBeVisible();
      const open = await asked();
      await afterCoins(() => event(true), () => event(false), () => event(true));
      await expect(page.getByTestId("pay-route-sheet")).toBeVisible();
      expect(await asked()).toBe(open);
    });

  test(`SEND-MATRIX from any coins, a payment to a Shielded address leaves held ones out and is refused only while the free ones don't cover it (${theme})`, async ({ page }) => {
    const calls = (name: string) => page.evaluate((name) => window.__dwFixture!.calls.filter((c) => c === name).length, name);
    type Change = "reserve" | "lock others" | "unlock others" | "spend" | "arrive alone" | "confirm" | "lock" | "unlock";
    const change = (what: Change) =>
      page.evaluate((what) => {
        const f = window.__dwFixture!;
        const wallet = f.world.wallets[0];
        const paid = wallet.coins.find((c) => c.amount === 19_698_287)!;
        const arrived = () => wallet.coins.find((c) => c.amount === 51_234_567)!;
        if (what === "reserve") Object.assign(paid, { reserved: true, spendable: false });
        if (what === "lock others" || what === "unlock others") for (const c of wallet.coins) if (c !== paid) c.userLocked = what === "lock others";
        if (what === "spend") wallet.coins = wallet.coins.filter((c) => c !== paid);
        if (what === "arrive alone") wallet.coins = [{ ...wallet.coins[0], outpoint: { txid: "e5".repeat(32), vout: 0 }, amount: 51_234_567, confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, spendable: false }];
        if (what === "lock" || what === "unlock") arrived().userLocked = what === "lock";
        if (what === "confirm") Object.assign(arrived(), { confirmations: 1, spendable: true });
        f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
      }, what);
    const review = page.getByTestId("pay-continue");
    await page.goto(fixtureUrl("shielded-empty", theme));
    await page.getByTestId("hero-amount").waitFor();
    await page.getByTestId("sidebar-pay").click();
    await payShielded(page, "0.3");
    await expect(review).toBeEnabled();
    const locked = (amount: string) => `Another ${amount} tDASH is locked or held. You can unlock coins in Coin selection.`;
    const steps: [Change, string | null][] = [
      ["reserve", null],
      ["lock others", locked("30.39698287")],
      ["unlock others", null],
      ["spend", null],
      ["arrive alone", "Another 0.51234567 tDASH isn't available yet. Try again later."],
      ["confirm", null],
      ["lock", locked("0.51234567")],
      ["unlock", null],
    ];
    const problem = page.getByTestId("pay-problem");
    for (const [what, refusal] of steps) {
      const asked = await calls("shield_payment_quote");
      await change(what);
      await expect.poll(() => calls("shield_payment_quote"), what).toBe(asked + 1);
      await expect(review)[refusal ? "toBeDisabled" : "toBeEnabled"]();
      if (refusal) await expect(problem).toContainText(refusal);
      else await expect(problem).toHaveCount(0);
      await page.waitForTimeout(400);
      expect(await calls("shield_payment_quote"), what).toBe(asked + 1);
    }
  });

  for (const from of ["core", "platform"] as const)
    test(`SEND-MATRIX a payment whose figures were refused behind its review is worked out again once the review is closed, from ${from} (${theme})`, async ({ page }) => {
      const [quote, pay] = from === "core" ? (["shield_payment_quote", "shield_payment"] as const) : (["send_route_quote", "send_route_start"] as const);
      const asked = () => page.evaluate((quote) => window.__dwFixture!.calls.filter((c) => c === quote).length, quote);
      await payTo(page, "shielded-empty", theme, from === "core" ? ADDRESSES.shielded : ADDRESSES.core, "0.1");
      await page.getByTestId(`pay-from-${from}`).getByRole("radio").check();
      const review = page.getByTestId("pay-continue");
      const sheet = page.getByTestId("pay-route-sheet");
      await expect(review).toBeEnabled();
      const before = await asked();
      const refuse = async (cls: "feature" | "budget") => {
        await review.click();
        await page.evaluate(([pay, cls]) => window.__dwFixture!.fail(pay, cls), [pay, cls] as const);
        await authorize(page, page.getByTestId("pay-route-go"));
        await expect(page.getByTestId("pay-route-refused")).toBeVisible();
        expect(await asked()).toBe(before);
      };
      // Closed without a payment, or refused for another reason: the figures still hold, and the payment can be tried again.
      for (const act of [() => review.click(), () => refuse("feature")]) {
        await act();
        await page.getByTestId("pay-route-back").click();
        await expect(sheet).toHaveCount(0);
        await expect(review).toBeEnabled();
        await page.waitForTimeout(400);
        expect(await asked()).toBe(before);
      }
      await refuse("budget");
      const release = await page.evaluateHandle((quote) => window.__dwFixture!.hold(quote, undefined, true), quote);
      await page.getByTestId("pay-route-back").click();
      await expect(sheet).toHaveCount(0);
      await expect(review).toBeDisabled();
      await expect.poll(asked).toBe(before + 1);
      await release.evaluate((r) => r());
      await expect(review).toBeEnabled();
      await page.waitForTimeout(400);
      expect(await asked()).toBe(before + 1);
    });

  test(`SEND-MATRIX chosen coins that cannot pay a Shielded address say why, and the choice changes in place (${theme})`, async ({ page }) => {
    // Chosen for a payment that takes both. The one still unconfirmed cannot fund the lock.
    await chooseCoins(page, theme, ["0.19698287", "0.2"]);
    await payShielded(page, "0.19698287");
    const chooser = page.getByTestId("pay-route-coins");
    await expect(chooser.getByTestId("coin-chosen")).toHaveText(/^2 coins · /);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await expect(page.getByTestId("pay-problem")).toHaveText("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.");
    // One of them is locked: the other, still unconfirmed, is no figure the lock could take.
    const lock = (on: boolean) =>
      page.evaluate((on) => {
        const f = window.__dwFixture!;
        const wallet = f.world.wallets[0];
        Object.assign(wallet.coins.find((c) => c.amount === 19_698_287)!, { userLocked: on, spendable: !on });
        f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
      }, on);
    await lock(true);
    await expect(page.getByTestId("pay-from-core-balance")).toHaveCount(0);
    await expect(page.getByTestId("pay-problem")).toHaveText("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.");
    await lock(false);
    await expect(page.getByTestId("pay-from-core-balance")).toContainText("0.39");
    // The list lets it go, doesn't take it again and says why.
    await chooser.getByTestId("coin-choose").click();
    const waiting = coinRow(page, "0.2");
    await waiting.locator("input").uncheck();
    await expect(waiting.locator("input")).toBeDisabled();
    await expect(waiting).toContainText("Not locked yet");
    await expect(page.getByTestId("coin-summary")).toHaveCount(0);
    await page.getByTestId("coins-done").click();
    // The whole coin: the lock's fee and the pool's come on top.
    await expect(page.getByTestId("pay-problem")).toHaveText("Your selected coins hold 0.19698287 tDASH. This payment takes 0.19749487 tDASH with the fee.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    // The wallet's coins are all spent while the list is open: it says so and lets the choice go.
    await chooser.getByTestId("coin-choose").click();
    const spend = (all: boolean) =>
      page.evaluate((all) => {
        const f = window.__dwFixture!;
        const wallet = f.world.wallets[0];
        const kept = window as unknown as { coins?: typeof wallet.coins };
        if (all) [kept.coins, wallet.coins] = [wallet.coins, []];
        else wallet.coins = kept.coins!;
        f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
      }, all);
    await spend(true);
    const sheet = page.getByTestId("coins-sheet");
    await expect(sheet).toContainText("A selected coin is no longer available. Choose the coins again.");
    await page.getByTestId("coins-select-all").click();
    await expect(sheet).toContainText("This wallet has no coins yet.");
    await spend(false);
    await coinRow(page, "0.19698287").locator("input").check();
    await page.getByTestId("coins-done").click();
    // None chosen asks for coins; any funds pays, and the chooser stays where it was.
    await chooser.getByTestId("coin-choose").click();
    await coinRow(page, "0.19698287").locator("input").uncheck();
    await page.getByTestId("coins-done").click();
    await expect(page.getByTestId("pay-problem")).toHaveText("Choose the coins to send with.");
    await chooser.getByTestId("coin-choice-any").check();
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await expect(chooser).toBeVisible();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-from")).toHaveText("Dash wallet");
    await expect(page.getByTestId("pay-route-confirm-coins")).toHaveCount(0);
  });

  test(`SEND-MATRIX Max from the Dash wallet to a Shielded address fills in all it can send (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "shielded-empty", theme, ADDRESSES.shielded);
    const max = page.getByTestId("pay-max");
    const amount = page.getByTestId("pay-amount");
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    await expect(max).toBeEnabled();
    await max.click();
    await expect(amount).toHaveValue(/^\d+\.\d+$/);
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    // A little more is refused: nothing it could send is left behind.
    const most = Number(await amount.inputValue());
    expect(most).toBeGreaterThan(0);
    await amount.fill((most + 0.001).toFixed(8));
    await expect(page.getByTestId("pay-problem")).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await max.click();
    await expect(amount).toHaveValue(String(most));
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX Max of chosen coins to a Shielded address is what those coins can send (${theme})`, async ({ page }) => {
    await chooseCoins(page, theme, ["0.19698287"]);
    await page.getByTestId("pay-address").fill(ADDRESSES.shielded);
    await expect(page.getByText("Checking recipient…")).toHaveCount(0);
    await expect(page.getByTestId("pay-route-coins")).toBeVisible();
    const max = page.getByTestId("pay-max");
    await max.click();
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.19647087");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    // None chosen: there is no most to send.
    const chooser = page.getByTestId("pay-route-coins");
    await chooser.getByTestId("coin-choose").click();
    await coinRow(page, "0.19698287").locator("input").uncheck();
    await page.getByTestId("coins-done").click();
    await expect(max).toBeDisabled();
    await expect(max).toHaveAttribute("title", "Choose the coins to send with.");
  });

  test(`SEND-MATRIX Max to a Shielded address stays for an amount that no balance holds (${theme})`, async ({ page }) => {
    await payTo(page, "funded", theme, ADDRESSES.shielded);
    await dashWalletHolds(page, 100_000_000);
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    await page.getByTestId("pay-amount").fill("9");
    await expect(page.getByTestId("pay-problem")).toBeVisible();
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^1\.24/);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test(`SEND-MATRIX Max to a Shielded address with nothing in the Dash wallet says so (${theme})`, async ({ page }) => {
    await payTo(page, "shielded-empty", theme, ADDRESSES.shielded);
    await dashWalletHolds(page, 0);
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await expect(page.getByTestId("pay-from-core-balance")).toHaveText(/^0\.00 /);
    await page.getByTestId("pay-max").click();
    await expect(page.locator(".pay-amount-main")).toContainText("No spendable Dash is available.");
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
  });

  test(`SEND-MATRIX Max left to the wallet is the Dash wallet's where one Shielded payment carries less (${theme})`, async ({ page }) => {
    // Shielded holds 7.5 in nine notes, of which one payment takes six: not quite 6.
    await payTo(page, "shielded-nine-notes", theme, ADDRESSES.shielded);
    await dashWalletHolds(page, 700_000_000);
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^6\.99/);
    await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Dash wallet.");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test(`SEND-MATRIX a Max whose balance was changed meanwhile fills in nothing (${theme})`, async ({ page }) => {
    await payTo(page, "funded", theme, ADDRESSES.shielded);
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shield_payment_quote", undefined, true));
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-max").locator(".spinner")).toBeVisible();
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await release.evaluate((r) => r());
    await page.waitForTimeout(600);
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
  });

  test(`SEND-MATRIX for a Shielded address the list offers only coins that can pay it (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("shielded-empty", theme));
    await page.getByTestId("hero-amount").waitFor();
    // As after a restore: a mixed coin on an ordinary account, which a normal payment takes.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const wallet = f.world.wallets[0];
      const mixed = wallet.coins.find((c) => c.amount === 250_000_000)!;
      Object.assign(mixed, { coinjoinDenominated: true, coinjoinRounds: 4 });
      f.world.coinjoin.restoredOutpoints = [`${mixed.outpoint.txid}:${mixed.outpoint.vout}`];
      f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
    });
    await page.getByTestId("sidebar-pay").click();
    await openPaySection(page, "pay-more-options");
    await page.getByTestId("coin-choice-selected").check();
    const table = page.getByTestId("coin-table");
    const [mixed, waiting] = [coinRow(page, "2.50"), coinRow(page, "0.2")];
    await expect(mixed).toContainText("4 mixing rounds");
    await expect(table.locator("tbody input:disabled")).toHaveCount(0);
    await mixed.locator("input").check();
    await page.getByTestId("coins-done").click();
    await payShielded(page, "0.1");
    await expect(page.getByTestId("pay-problem")).toContainText("A selected coin can't pay a Shielded address.");
    await page.getByTestId("pay-route-coins").getByTestId("coin-choose").click();
    await expect(mixed).toContainText("CoinJoin coin");
    await expect(waiting).toContainText("Not locked yet");
    await expect(table.locator("tbody input:disabled")).toHaveCount(1);
    // Select all lets it go and takes the coins that can pay.
    await page.getByTestId("coins-select-all").click();
    await expect(table.locator("tbody input:disabled")).toHaveCount(2);
    await expect(mixed.locator("input")).not.toBeChecked();
    const rows = await table.locator("tbody tr").count();
    await expect(table.locator("tbody input:checked")).toHaveCount(rows - 2);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("coins-done").click();
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  for (const outcome of ["pending", "unknown"]) test(`SEND-MATRIX a Shielded payment with ${outcome} status cannot be submitted twice (${theme})`, async ({ page }) => {
    await payTo(page, "shielded-empty", theme, ADDRESSES.shielded, "0.1", outcome === "unknown" ? "&fail=shield_payment:none" : "");
    if (outcome === "pending") await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.shield = "proofWaiting"; });
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText(outcome === "pending" ? "Payment pending" : "Payment status unknown");
    await expect(page.getByTestId("pay-route-back")).toHaveCount(0);
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "shield_payment"))).toHaveLength(1);
    if (outcome === "pending") {
      // Home's Shielded row holds the payment, to its recipient, with the Finish that pays it under its plan.
      await page.getByTestId("sidebar-home").click();
      await page.getByTestId("breakdown-shielded").click();
      const row = page.getByTestId("pending-shielded").getByTestId("pending-row");
      await expect(row).toContainText(ADDRESSES.shielded);
      await expect(row.locator(".address-line")).toHaveCount(0);
      await authorize(page, row.getByTestId("pending-finish"));
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Payment sent");
      const pool = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!);
      expect(pool.balance).toBe("0");
      expect(pool.activity[0]).toMatchObject({ kind: "sent", counterparty: ADDRESSES.shielded, direction: "out" });
    }
  });

  test(`SEND-MATRIX a refused automatic payment says why and can be resumed (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("two-step-auto-refused", theme));
    await page.getByTestId("hero-amount").waitFor();
    await page.getByTestId("route-refused-action").click();
    const refused = page.getByTestId("route-sheet-refused");
    await expect(refused).toHaveText("Couldn't send automatically. The network rejected the transaction. The payment was not sent.");
    await expect(refused).not.toContainText("send.");
    await expect(page.getByTestId("route-sheet-cancel")).toBeEnabled();
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-auto-refused.png`), fullPage: true });
    const facts = page.getByTestId("route-sheet-facts");
    // With the signing window open, a payment's grant may need no passphrase.
    await authorize(page, page.getByTestId("route-sheet-finish"), { or: page.locator('[data-testid="route-sheet-facts"][data-state="sent"]') });
    await expect(facts).toHaveAttribute("data-state", "sent");
    await expect(refused).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a start refused for another open payment opens that payment's sheet (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await payTo(page, "two-step-moving", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await page.getByTestId("pay-continue").click();
    const refused = page.getByTestId("pay-route-refused");
    await authorize(page, page.getByTestId("pay-route-go"), { or: refused });
    await expect(refused).toHaveText("Another payment is pending. Wait for it to finish or cancel it first.");
    await expect(page.getByTestId("pay-route-back")).toHaveCount(0);
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-refused-open.png`), fullPage: true });
    await page.getByTestId("pay-route-show-open").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await expect(page.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", "moving");
    await expect(page.getByTestId("route-sheet-cancel")).toBeEnabled();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_start").length)).toBe(1);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX the two-step route pays one recipient, and says to remove the others (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await payTo(page, "funded", theme, ADDRESSES.core, "0.1");
    await page.getByTestId("pay-add-recipient").click();
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await expect(page.getByTestId("pay-more-2")).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await expect(page.getByTestId("pay-address-form")).toContainText("Remove the other recipients to send from your Platform balance.");
    await page.getByTestId("pay-amount").press("Enter");
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  // Pay keeps no card for any route state: one line (Home's pattern) for each payment that needs the
  // user, a payment waiting on Finish as soon as it is ready; Details opens the payment's sheet.
  const LINES: [string, string | null][] = [
    ["two-step-ready", "route-waiting"],
    ["two-step-moving", null],
    ["two-step-ready-auto", null],
    ["two-step-auto-refused", "route-refused"],
    ["two-step-finish-short", "route-short"],
    ["two-step-ready-short", "route-short"],
    ["two-step-cancelled-unknown", null],
    ["two-step-not-moved-unknown", "route-notMoved"],
  ];
  for (const [scenario, line] of LINES) {
    test(`SEND-MATRIX Pay shows no two-step card, and one line only where the user is needed: ${scenario} (${theme})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("hero-amount").waitFor();
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").waitFor();
      await expect(page.getByTestId("pay-routes")).toHaveCount(0);
      await expect(page.getByTestId("route-sheet")).toHaveCount(0);
      await expect(page.locator("main")).not.toContainText(/two-step|Finish/i);
      const lines = page.getByTestId("pay-route-lines").locator(".transfer-attention-line");
      if (line === null) {
        await expect(page.getByTestId("pay-route-lines")).toHaveCount(0);
      } else {
        await expect(lines).toHaveCount(1);
        await expect(lines.first()).toHaveAttribute("data-testid", line);
        await page.getByTestId(`${line}-action`).click();
        await expect(page.getByTestId("route-sheet-to")).toHaveText(ADDRESSES.core);
      }
      expect(errors).toEqual([]);
    });
  }

  test(`SEND-MATRIX a payment waiting on Finish asks on Pay at once, and its sheet pays it once (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("two-step-ready", theme));
    await page.getByTestId("hero-amount").waitFor();
    await page.getByTestId("sidebar-pay").click();
    const line = page.getByTestId("route-waiting");
    await expect(line).toHaveText(/^Payment of 0\.25\S* tDASH is waiting for you/);
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-pay-waiting.png`), fullPage: true });
    await page.getByTestId("route-waiting-action").click();
    const sheet = page.getByTestId("route-sheet");
    await authorize(page, sheet.getByTestId("route-sheet-finish"));
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText("Payment sent.");
    await sheet.getByRole("button", { name: "Close" }).click();
    await expect(page.getByTestId("pay-route-lines")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_finish").length)).toBe(1);
    expect(errors).toEqual([]);
  });

  test(`SEND-MATRIX a two-step payment a relaunch left ready finishes from its history row and pays once (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("two-step-ready", theme));
    await page.getByTestId("hero-amount").waitFor();
    await page.locator('[data-txid="route:route-1"]').click();
    const sheet = page.getByTestId("route-sheet");
    await expect(page.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", "ready");
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-resume-home.png`), fullPage: true });
    await authorize(page, sheet.getByTestId("route-sheet-finish"));
    await expect(page.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", "sent");
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText("Payment sent.");
    await expect(sheet.getByTestId("route-sheet-finish")).toHaveCount(0);
    await page.screenshot({ path: artifactPath(info, `send-route-${theme}-sent.png`), fullPage: true });
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_finish").length)).toBe(1);
    expect(errors).toEqual([]);
  });

  const KNOWN: [string, string, string, string][] = [
    ["two-step-ready-short", "route-short-action", "ready", "There are fewer funds available than expected."],
    ["two-step-not-moved-unknown", "route-notMoved-action", "notMoved", "Nothing was sent to the recipient. Check your Shielded balance before trying again."],
  ];
  for (const [scenario, action, state, text] of KNOWN) {
    test(`SEND-MATRIX a two-step payment says only what is known: ${scenario} (${theme})`, async ({ page }, info) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("hero-amount").waitFor();
      await page.getByTestId(action).click();
      await expect(page.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", state);
      await expect(page.getByTestId("route-sheet-text")).toContainText(text);
      await expect(page.getByTestId("route-sheet-text")).not.toContainText("The funds are in your Dash wallet");
      await fontsReady(page);
      await page.screenshot({ path: artifactPath(info, `send-route-${theme}-${scenario}.png`), fullPage: true });
      expect(errors).toEqual([]);
    });
  }

  test(`SEND-MATRIX a cancelled payment asks for nothing: no pending row and no line on Home (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("two-step-cancelled-unknown", theme));
    await page.getByTestId("hero-amount").waitFor();
    await expect(page.locator('[data-txid="route:route-1"]')).toHaveCount(0);
    await expect(page.locator('[data-testid^="route-"][data-testid$="-action"]')).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

const OWN = ["core", "mixed", "shielded", "platform"] as const;
const OWN_TO = ["core", "mixing", "shielded", "platform"] as const;

for (const theme of FUNCTIONAL_THEMES) {
  test(`SEND-MYSELF Myself opens the move between own balances, and every pair it lists moves or says why (${theme})`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("coinjoin-mixing", theme));
    await page.getByTestId("hero-amount").waitFor();
    await page.getByTestId("sidebar-pay").click();
    const myself = page.getByTestId("pay-myself");
    await expect(myself).toHaveText("Myself");
    await fontsReady(page);
    await page.locator(".pay-recipient-actions").screenshot({ path: artifactPath(info, `send-myself-${theme}-row.png`) });
    await myself.click();
    const sheet = page.getByTestId("transfer-sheet");
    await expect(sheet).toBeVisible();
    // Still on Send: no address was needed, and the form is where it was.
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await page.screenshot({ path: artifactPath(info, `send-myself-${theme}-open.png`) });
    let pairs = 0;
    for (const from of OWN) {
      await page.getByTestId("transfer-from").click();
      const fromItem = page.getByTestId(`transfer-picker-${from}`);
      // An empty balance is listed but not offered as the source.
      if ((await fromItem.count()) === 0 || (await fromItem.isDisabled())) {
        await page.getByTestId("transfer-from").click();
        continue;
      }
      await fromItem.click();
      for (const to of OWN_TO) {
        if (to === from) continue;
        await page.getByTestId("transfer-to").click();
        const toItem = page.getByTestId(`transfer-picker-${to}`);
        if ((await toItem.count()) === 0) {
          await page.getByTestId("transfer-to").click();
          continue;
        }
        await toItem.click();
        pairs += 1;
        // A way to move (an enabled field or button), or the reason it can't: never a dead end.
        await expect
          .poll(async () => (await sheet.locator("input:not([disabled]), .dash-button-filledBlue:not([disabled]), [role=status], .dash-button-why, .field-hint").count()) > 0, { message: `${from} → ${to}` })
          .toBe(true);
      }
    }
    expect(pairs).toBeGreaterThanOrEqual(6);
    expect(errors).toEqual([]);
  });

  test(`SEND-MYSELF a pair that moves first opens that move on Send (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("hero-amount").waitFor();
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(ADDRESSES.platform);
    await expect(page.getByText("Checking recipient…")).toHaveCount(0);
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await page.getByTestId("pay-from-core-next").click();
    await expect(page.getByTestId("transfer-sheet")).toBeVisible();
    await expect(page.getByTestId("transfer-from")).toContainText("Dash");
    await expect(page.getByTestId("transfer-to")).toContainText("Platform");
    await expect(page.getByTestId("page-pay")).toBeVisible();
  });
}
