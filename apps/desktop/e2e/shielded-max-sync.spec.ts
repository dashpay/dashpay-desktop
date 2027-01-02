import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, openTransfer, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";
import { callsOf, hold, lastGrant, release } from "./transfer";

// Pay ▸ From Shielded: Max to another Shielded address in Pay's own form, and the status reads while a
// pass runs. The fixture's last pass ended 20 s before FIXTURE_NOW, so the clock is pinned to it.

const TO = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

async function shot(page: Page, name: string) {
  const dir = process.env.DW_SHOTS;
  if (dir) {
    await fontsReady(page);
    await page.screenshot({ path: `${dir}/${name}.png` });
  }
}

/** Pay, with Shielded picked in From and Pay to still empty. */
async function openPay(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-from-shielded").getByRole("radio").check();
  return errors;
}

/** Pay to the Shielded address `TO`: From is Shielded. */
async function payTo(page: Page, scenario: string, theme: Theme = "light") {
  const errors = await openPay(page, scenario, theme);
  await page.getByTestId("pay-address").fill(TO);
  await expect(page.getByTestId("pay-shielded-memo")).toBeVisible();
  await expect(page.getByTestId("pay-max")).toBeEnabled();
  return errors;
}

/** The amount field's error line, or "" when it has none. */
async function amountProblem(page: Page) {
  const id = await page.getByTestId("pay-amount").getAttribute("aria-describedby");
  const error = id ? page.locator(`[id="${id}"].field-error`) : null;
  return error && (await error.count()) ? (await error.textContent())!.trim() : "";
}

/** Records every footer text the form commits from now until it is read, painted or not. */
async function recordFooter(page: Page) {
  await page.evaluate(() => {
    const read = () => document.querySelector('[data-testid="pay-footer"] #pay-reason')?.textContent ?? "";
    const seen = [read()];
    (window as unknown as { __footer: string[] }).__footer = seen;
    new MutationObserver(() => seen.push(read())).observe(document.body, { subtree: true, childList: true, characterData: true });
  });
}

const footerTexts = (page: Page) => page.evaluate(() => (window as unknown as { __footer: string[] }).__footer);

test.describe("Pay from Shielded: Max", () => {
  /** Max's quotes of a send to `TO`, then the form's own quote of the amount it filled. */
  async function max(page: Page, filled: string, maxQuotes: number) {
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(filled);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await expect.poll(() => callsOf(page, "shielded_send_quote")).toBe(maxQuotes + 1);
    expect(await amountProblem(page)).toBe("");
    await expect(page.getByTestId("pay-amount")).toHaveAttribute("aria-invalid", "false");
  }

  for (const theme of FUNCTIONAL_THEMES) {
    test(`fills the balance less the fee once an address is typed (${theme})`, async ({ page }) => {
      const errors = await openPay(page, "funded", theme);
      await expect(page.getByTestId("pay-max")).toBeDisabled();
      await shot(page, `${theme}-send-empty`);
      await page.getByTestId("pay-address").fill(TO);
      await expect(page.getByTestId("pay-max")).toBeEnabled();
      await shot(page, `${theme}-send-form`);
      // 1.25 less the v13 two-action fee of 162,851,200 credits (0.001628512 tDASH), floored to whole duffs.
      await max(page, "1.24837148", 2);
      await shot(page, `${theme}-send-max`);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });

    test(`Confirm quotes Max's amount again and sends no more than that quote (${theme})`, async ({ page }) => {
      const errors = await payTo(page, "funded", theme);
      await max(page, "1.24837148", 2);
      await page.getByTestId("pay-continue").click();
      // Max takes all it can (124,999,999,200 of 1.25 tDASH: the last 800 credits are under a duff): the
      // Total rounds up to what the grant binds, and reads as the balance shown, never above it.
      await expect(page.getByTestId("shielded-quote-total")).toContainText("1.25");
      await shot(page, `${theme}-send-max-confirm`);
      if (theme === "dark") return;
      await authorize(page, page.getByTestId("shielded-go"));
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
      expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "124999999200", to: { kind: "shielded", to: TO, credits: "124837148000" } });
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance)).toBe("800");
      expect(errors).toEqual([]);
    });
  }

  test("a slow quote shows Max working and the form checking, then fills", async ({ page }) => {
    const errors = await payTo(page, "funded");
    await hold(page, "shielded_send_quote");
    await page.getByTestId("pay-max").click();
    const maxButton = page.getByTestId("pay-max");
    await expect(maxButton).toHaveAttribute("aria-busy", "true");
    await expect(maxButton.locator(".spinner")).toBeVisible();
    await expect(page.getByTestId("pay-incomplete")).toHaveText("Checking the payment…");
    await recordFooter(page);
    await release(page);
    await expect(page.getByTestId("pay-amount")).toHaveValue("1.24837148");
    await expect(maxButton.locator(".spinner")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await footerTexts(page)).not.toContain("Enter an address and an amount first.");
    expect(errors).toEqual([]);
  });

  for (const theme of FUNCTIONAL_THEMES) {
    test(`over three notes takes the fee of all three: one more quote, and the send spends the balance exactly (${theme})`, async ({ page }) => {
      const errors = await payTo(page, "shielded-three-notes", theme);
      // 1.25 less the v13 three-action fee of 194,276,800 credits (0.001942768 tDASH), floored to whole duffs.
      await max(page, "1.24805723", 3);
      await shot(page, `${theme}-send-max-three-notes`);
      if (theme === "dark") return;
      await page.getByTestId("pay-continue").click();
      // The Total rounds up to what the grant binds and reads as the balance shown (1.25); the fee takes the
      // part-duff.
      await expect(page.getByTestId("shielded-quote-fee")).toContainText("0.00194277");
      await expect(page.getByTestId("shielded-quote-total")).toContainText("1.25");
      await authorize(page, page.getByTestId("shielded-go"));
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
      expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "124999999800", to: { kind: "shielded", to: TO, credits: "124805723000" } });
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance)).toBe("200");
      expect(errors).toEqual([]);
    });
  }

  test("Transfer's Shielded → Dash wallet Max over three notes takes the fee of all three", async ({ page }) => {
    await page.goto(fixtureUrl("shielded-three-notes", "light"));
    await openTransfer(page, "shieldedToCore");
    await page.getByTestId("transfer-max").click();
    // 1.25 less v13 three-action withdrawal fee (194,276,800 + 112,340,000 = 306,616,800 credits), floored to whole duffs.
    await expect(page.getByTestId("transfer-amount")).toHaveValue("1.24693383");
    // The move's refusal names the most it moves: Max takes it at the second quote.
    expect(await callsOf(page, "unshield_quote")).toBe(2);
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  });

  test("Max to a Dash address includes the withdrawal and payment fees", async ({ page }) => {
    await openPay(page, "funded");
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    // What each balance can pay is read for the tiles; Max itself asks for no withdrawal by itself.
    await expect(page.getByTestId("pay-from-auto-balance")).toHaveText(/\d/);
    const read = await callsOf(page, "unshield_quote");
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue("1.24684808");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await callsOf(page, "shielded_send_quote")).toBe(0);
    expect(await callsOf(page, "unshield_quote")).toBe(read);
    expect(await callsOf(page, "send_route_quote")).toBeGreaterThanOrEqual(2);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-total")).toContainText("1.25");
  });

  test("a slow quote of Max to a Dash address shows the form checking, then fills", async ({ page }) => {
    const errors = await openPay(page, "funded");
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await expect(page.getByTestId("pay-max")).toBeEnabled();
    await hold(page, "send_route_quote");
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-max").locator(".spinner")).toBeVisible();
    await expect(page.getByTestId("pay-incomplete")).toHaveText("Checking the payment…");
    await recordFooter(page);
    await release(page);
    await expect(page.getByTestId("pay-amount")).toHaveValue("1.24684808");
    await expect(page.getByTestId("pay-max").locator(".spinner")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await footerTexts(page)).not.toContain("Enter an address and an amount first.");
    expect(errors).toEqual([]);
  });

  test("Max fits a fragmented withdrawal and the final Dash fee", async ({ page }) => {
    await openPay(page, "funded");
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.notes = Array(10).fill("12500000000"); });
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-max").click();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-total")).toContainText("0.75");
  });

  test("a routed payment requires an explicit Send anyway for an unrecorded spend", async ({ page }) => {
    await openPay(page, "shielded-unrecorded");
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-unrecorded")).toBeVisible();
    await page.getByTestId("pay-route-back").click();
    expect(await callsOf(page, "send_route_start")).toBe(0);
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByRole("button", { name: "Send anyway" }));
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
    expect(await callsOf(page, "send_route_start")).toBe(1);
  });

  test("says why when the balance does not cover the fee, and fills nothing", async ({ page }) => {
    await payTo(page, "shielded-below-fee");
    await page.getByTestId("pay-max").click();
    await expect.poll(() => amountProblem(page)).toMatch(/^Not enough in Shielded: .* needed with the fee, .* available\.$/);
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
    await expect(page.getByTestId("pay-amount")).toHaveAttribute("aria-invalid", "true");
    await shot(page, "light-send-max-below-fee");
    // Typing clears the refusal.
    await page.getByTestId("pay-amount").fill("0.0001");
    await expect.poll(() => amountProblem(page)).toBe("");
  });
});

test.describe("Pay from Shielded: status reads", () => {
  for (const theme of FUNCTIONAL_THEMES)
    test(`a pass that runs holds nothing back, and the form passes axe (${theme})`, async ({ page }) => {
      const errors = await payTo(page, "shielded-scanning", theme);
      await page.getByTestId("pay-amount").fill("0.2");
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      await shot(page, `${theme}-send-scanning`);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });

  test("re-reads the status while a pass runs, and stops once it has ended", async ({ page }) => {
    await payTo(page, "shielded-scanning");
    // The reads are 5 s apart: each call moves the page's timers on by a second, beside the real time that passes.
    const later = async () => {
      await page.clock.runFor(1_000);
      return callsOf(page, "shielded_status");
    };
    const atStart = await callsOf(page, "shielded_status");
    await expect.poll(later, { timeout: 15_000 }).toBeGreaterThan(atStart);
    await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.scanning = false));
    const flipped = await callsOf(page, "shielded_status");
    // One read sees the pass ended; then the reads stop.
    await expect.poll(later, { timeout: 15_000 }).toBeGreaterThan(flipped);
    const reads = await callsOf(page, "shielded_status");
    await page.clock.runFor(6_000);
    expect(await callsOf(page, "shielded_status")).toBe(reads);
  });
});
