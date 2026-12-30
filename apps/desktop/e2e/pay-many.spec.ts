import { mkdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme, openPaySection, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";
import { exact } from "../src/format/amount";

// QT-052 on the fixture: Add recipient pays several addresses in one transaction; the confirm sheet
// lists each with what it receives; one recipient at most subtracts the fee; the signed transaction
// pays each exactly that (src/fixture/send.ts). DW_ROUTE_SHOTS=<dir> (scripts/e2e-docker.sh) also
// writes the shots there.

const SECOND = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const shots = process.env.DW_ROUTE_SHOTS;

async function open(page: Page, scenario = "funded", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
  return errors;
}

async function shot(page: Page, name: string, theme: Theme) {
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  await page.screenshot({ path: `${shots}/${name}-${theme}.png`, fullPage: true });
}

const world = <T>(page: Page, fn: (w: NonNullable<Window["__dwFixture"]>["world"]) => T) =>
  page.evaluate(`(${fn.toString()})(window.__dwFixture.world)`) as Promise<T>;

for (const theme of FUNCTIONAL_THEMES)
  test(`the pay footer stays in the viewport at the default height, with extra recipients (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 820 });
    const errors = await open(page, "funded", theme);
    await page.getByTestId("pay-address").fill(PAYEE);
    const inViewport = async () => {
      const box = (await page.getByTestId("pay-footer").boundingBox())!;
      expect(box.y).toBeGreaterThanOrEqual(0);
      expect(box.y + box.height).toBeLessThanOrEqual(820);
      await expect(page.getByTestId("pay-continue")).toBeVisible();
    };
    await inViewport();
    await page.getByTestId("pay-add-recipient").click();
    await page.getByTestId("pay-add-recipient").click();
    await inViewport();
    expect(errors).toEqual([]);
  });

for (const theme of FUNCTIONAL_THEMES)
  test(`pays two recipients in one transaction ${theme}: each row, the confirm list, the signed outputs`, async ({ page }) => {
    const errors = await open(page, "funded", theme);
    await page.getByTestId("pay-address").fill(PAYEE);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.3");
    await openPaySection(page, "pay-add-note");
    await page.getByTestId("pay-label").fill("Alice");
    await page.getByTestId("pay-add-recipient").click();
    await expect(page.getByTestId("pay-more-2")).toBeVisible();
    await page.getByTestId("pay-more-2-address").fill(SECOND);
    await page.getByTestId("pay-more-2-amount").fill("0.2");
    await page.getByTestId("pay-more-2-label").fill("Bob");
    // One recipient at most subtracts the fee: Bob's turns Alice's off.
    await page.getByTestId("pay-subtract-fee").check();
    await page.getByTestId("pay-more-2-subtract-fee").check();
    await expect(page.getByTestId("pay-subtract-fee")).not.toBeChecked();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await shot(page, "pay-many-form", theme);
    // The fee comes out of Bob's amount, so the total is what was typed, to the duff.
    await page.getByTestId("pay-more-2-amount").fill("0.20000226");
    await expect(page.getByTestId("pay-total").locator(".amount-number")).toHaveText(/^\d+\.\d{6}26$/);
    await page.getByTestId("pay-more-2-amount").fill("0.2");
    await expect(page.getByTestId("pay-total").locator(".amount-number")).toHaveText(/^\d+\.\d{1,4}$/);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-recipient-0")).toContainText("Alice");
    await expect(page.getByTestId("pay-confirm-recipient-0")).toContainText("0.30");
    await expect(page.getByTestId("pay-confirm-recipient-1")).toContainText("Bob");
    await expect(page.getByTestId("pay-confirm-label-source")).toHaveCount(0);
    const fee = Number((await page.getByTestId("pay-confirm-fee").innerText()).replace(/[^0-9.]/g, ""));
    await expect(page.getByTestId("pay-confirm-recipient-1")).toContainText(exact(Math.round((0.2 - fee) * 1e8), false));
    await expect(page.getByTestId("pay-confirm-subtract-many")).toContainText(`of the fee is subtracted from ${SECOND}'s amount`);
    await shot(page, "pay-many-confirm", theme);
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    // "Sent" means the signed outputs kept the sheet's promise (keepsPromise): each paid exactly
    // what its row showed. The draft held both recipients, Bob's subtracting the fee.
    const set = await world(page, (w) => Object.values(w.send.drafts).at(-1)!);
    expect(set.recipients.map((r) => [r.address, r.amount, r.subtractFeeFromAmount])).toEqual([
      [PAYEE, 30_000_000, false],
      [SECOND, 20_000_000, true],
    ]);
    expect(await world(page, (w) => w.grants.at(-1)?.grant.purpose)).toMatchObject({ kind: "payment", maxDuffs: 50_000_000, to: { kind: "draft" } });
    expect(errors).toEqual([]);
  });

test("a duplicate address asks for confirmation, a removed row leaves the payment, and Clear all resets", async ({ page }) => {
  await open(page);
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(PAYEE);
  await page.getByTestId("pay-more-2-amount").fill("0.1");
  // The same address twice: Review asks for confirmation instead of refusing.
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-duplicate-confirm")).toBeVisible();
  // Cancel goes back to the form.
  await page.getByTestId("pay-duplicate-confirm").getByRole("button", { name: /cancel/i }).click();
  await expect(page.getByTestId("pay-duplicate-confirm")).toHaveCount(0);
  // Max waits for every row's amount, and pays around it.
  await page.getByTestId("pay-more-2-address").fill("");
  await page.getByTestId("pay-max").click();
  await expect.poll(async () => Number(await page.getByTestId("pay-amount").inputValue())).toBeGreaterThan(0);
  const max = Number(await page.getByTestId("pay-amount").inputValue());
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-more-2-remove").click();
  await page.getByTestId("pay-max").click();
  await expect.poll(async () => Number(await page.getByTestId("pay-amount").inputValue())).toBeCloseTo(max + 0.1, 6);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(PAYEE);
  await page.getByTestId("pay-more-2-amount").fill("0.1");
  // Clear All resets everything.
  await page.getByTestId("pay-clear-all").click();
  await expect(page.getByTestId("pay-more-2")).toHaveCount(0);
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");

  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toBeVisible();
  await expect(page.getByTestId("pay-add-recipient")).toBeVisible();
});

test("confirming a duplicate address proceeds to the confirm sheet and sends both outputs", async ({ page }) => {
  await open(page);
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(PAYEE);
  await page.getByTestId("pay-more-2-amount").fill("0.2");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-duplicate-confirm")).toBeVisible();
  await page.getByTestId("pay-duplicate-yes").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-recipient-0")).toContainText("0.10");
  await expect(page.getByTestId("pay-confirm-recipient-1")).toContainText("0.20");
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  const set = await world(page, (w) => Object.values(w.send.drafts).at(-1)!);
  expect(set.recipients.map((r) => [r.address, r.amount])).toEqual([
    [PAYEE, 10_000_000],
    [PAYEE, 20_000_000],
  ]);
});
