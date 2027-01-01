import { expect, test, type Page } from "./base";
import { APPROVALS, coinArrives, ended, endsAtPress, EXPIRED, paid, paidShielded, SEND_EXPIRED } from "../approvalExpired";
import { armed, authorize, openTransfer } from "../helpers";
import { dashWalletHolds } from "../sendFunds";
import { openPhone, settle } from "./phone";

// Where an approval runs out just as a payment is sent, a phone says so in words too, and the next press asks again.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHIELDED_ADDRESS = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

/** The press asked again: the phone's own prompt, then the PIN pad this test cancels it for. */
async function asksAgain(page: Page) {
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  await authorize(page, "pending");
}

for (const code of APPROVALS)
  test(`Send says that the approval ran out, and the next press asks again and pays once: ${code}`, async ({ page }, info) => {
    await openPhone(page, "funded", "light", "&prompt=cancel", os(info.project.name));
    await page.getByTestId("hero").waitFor();
    await endsAtPress(page, "send_route_start", code);
    await dashWalletHolds(page, 500_000_000);
    await page.getByTestId("shortcut-send").tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
    const go = page.getByTestId("pay-route-go");
    await authorize(page, go);
    await expect(page.getByTestId("pay-route-refused")).toHaveText(SEND_EXPIRED);
    expect(await paid(page)).toEqual({ asked: 1, payments: 0 });
    await settle(page);
    await ended(page, "send_route_start");
    await armed(go);
    await go.tap();
    await asksAgain(page);
    await expect(page.getByTestId("pay-route-progress")).toBeVisible();
    await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
    await expect(page.getByTestId("pay-route-done")).toBeVisible({ timeout: 15_000 });
    expect(await paid(page)).toEqual({ asked: 2, payments: 1 });
  });

test("a coin that arrives during the review of a payment to a Shielded address: Review shows the new fee and total, and it pays once at the next press", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&prompt=cancel", os(info.project.name));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
  const fee = page.getByTestId("pay-route-fee");
  await expect(fee).toBeVisible();
  const total = page.getByTestId("pay-route-total");
  const before = [await fee.innerText(), await total.innerText()];
  const { payments } = await paidShielded(page);
  await coinArrives(page);
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-refused")).toHaveText(EXPIRED);
  await expect(page.getByTestId("pay-route-go")).toHaveCount(0);
  await settle(page);
  await armed(page.getByTestId("pay-route-review-again"));
  await page.getByTestId("pay-route-review-again").tap();
  await expect(page.getByTestId("pay-route-go")).toBeVisible();
  await expect(fee).not.toHaveText(before[0]);
  await expect(total).not.toHaveText(before[1]);
  await armed(page.getByTestId("pay-route-go"));
  expect(await paidShielded(page)).toEqual({ asked: 1, payments });
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => paidShielded(page)).toEqual({ asked: 2, payments: payments + 1 });
});

test("Transfer says that the approval ran out, and the next one asks again", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&prompt=cancel", os(info.project.name));
  await page.getByTestId("hero").waitFor();
  await endsAtPress(page, "shield_from_core");
  const review = async () => {
    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").fill("0.01");
    await page.getByTestId("transfer-continue").and(page.locator(":enabled")).tap();
    await armed(page.getByTestId("shielded-go"));
  };
  await review();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-refusal")).toHaveText(EXPIRED);
  await settle(page);
  await ended(page, "shield_from_core");
  await page.getByTestId("shielded-close").tap();
  await review();
  await page.getByTestId("shielded-go").tap();
  await asksAgain(page);
  await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "done", { timeout: 15_000 });
});
