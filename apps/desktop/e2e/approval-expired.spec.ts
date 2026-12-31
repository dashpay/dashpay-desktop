import { expect, test } from "@playwright/test";
import { APPROVALS, coinArrives, ended, endsAtPress, EXPIRED, paid, paidShielded, SEND_EXPIRED } from "./approvalExpired";
import { armed, authorize, fixtureUrl, openTransfer, trackPageErrors } from "./helpers";
import { dashWalletHolds } from "./sendFunds";

// Payments ask for no passphrase for a while after an unlock. Where that ends just as one is sent, the sheet says so
// in words, and the next press asks for the passphrase.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHIELDED_ADDRESS = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

for (const code of APPROVALS)
  test(`Send says that the approval ran out, and the next press asks for the passphrase and pays once: ${code}`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("hero-amount").waitFor();
    await endsAtPress(page, "send_route_start", code);
    await dashWalletHolds(page, 500_000_000);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    const go = page.getByTestId("pay-route-go");
    await armed(go);
    await go.click();
    await expect(page.getByTestId("pay-route-refused")).toHaveText(SEND_EXPIRED);
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
    expect(await paid(page)).toEqual({ asked: 1, payments: 0 });
    await ended(page, "send_route_start");
    await go.click();
    await expect(page.getByTestId("grant-sheet").locator("input[type=password]")).toBeVisible();
    await authorize(page, "pending");
    await expect(page.getByTestId("pay-route-progress")).toBeVisible();
    await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
    await expect(page.getByTestId("pay-route-done")).toBeVisible({ timeout: 15_000 });
    expect(await paid(page)).toEqual({ asked: 2, payments: 1 });
    expect(errors).toEqual([]);
  });

test("a coin that arrives during the review of a payment to a Shielded address: Review shows the new fee and total, and it pays once at the next press", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  const fee = page.getByTestId("pay-route-fee");
  await expect(fee).toBeVisible();
  const total = page.getByTestId("pay-route-total");
  const before = [await fee.innerText(), await total.innerText()];
  const { payments } = await paidShielded(page);
  await coinArrives(page);
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-refused")).toHaveText(EXPIRED);
  await expect(page.getByTestId("pay-route-go")).toHaveCount(0);
  expect(await paidShielded(page)).toEqual({ asked: 1, payments });
  await armed(page.getByTestId("pay-route-review-again"));
  await page.getByTestId("pay-route-review-again").click();
  await expect(page.getByTestId("pay-route-go")).toBeVisible();
  await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
  await expect(fee).not.toHaveText(before[0]);
  await expect(total).not.toHaveText(before[1]);
  await armed(page.getByTestId("pay-route-go"));
  expect(await paidShielded(page)).toEqual({ asked: 1, payments });
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => paidShielded(page)).toEqual({ asked: 2, payments: payments + 1 });
});

test("Transfer says that the approval ran out, and the next one asks for the passphrase", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await endsAtPress(page, "shield_from_core");
  const review = async () => {
    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").fill("0.01");
    await page.getByTestId("transfer-continue").and(page.locator(":enabled")).click();
    await armed(page.getByTestId("shielded-go"));
    await page.getByTestId("shielded-go").click();
  };
  await review();
  await expect(page.getByTestId("shielded-refusal")).toHaveText(EXPIRED);
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await ended(page, "shield_from_core");
  await page.getByTestId("shielded-close").click();
  await review();
  await expect(page.getByTestId("grant-sheet").locator("input[type=password]")).toBeVisible();
  await authorize(page, "pending");
  await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "done", { timeout: 15_000 });
  expect(errors).toEqual([]);
});
