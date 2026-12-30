import { expect, test } from "./base";
import { openActivity, openPhone, settle } from "./phone";
import { failOnResizeLoops } from "../resizeLoops";

failOnResizeLoops();

// On a phone, as in the window: the wallet's own moves are named Shield, Unshield, Top Up and Withdraw in
// Activity and its details sheet, never "Internal transfer".

// Each move's name, its icon (the same in the row and its details sheet) and its sign: every move between
// the wallet's own balances has the transfer icon and no sign; a payment to yourself keeps the sign of the
// fee it paid.
const NAMES: [string, string, string, RegExp][] = [
  ["11", "Shield", "internalTransfer", /^\d/],
  ["12", "Unshield", "internalTransfer", /^\d/],
  ["13", "Top Up", "internalTransfer", /^\d/],
  ["14", "Top Up", "internalTransfer", /^\d/],
  ["15", "Withdraw", "internalTransfer", /^\d/],
  ["16", "Received", "received", /^\+/],
  ["17", "Unshield", "internalTransfer", /^\d/],
  ["18", "Sent to yourself", "internalTransfer", /^[-−]/],
  // No record names it, but it is the payout of the Platform move Activity shows beside it.
  ["19", "Withdraw", "internalTransfer", /^\d/],
];

for (const theme of ["light", "dark"] as const)
  test(`Activity and every details sheet name each move, never Internal transfer (${theme})`, async ({ page }) => {
    await openPhone(page, "move-names", theme);
    await openActivity(page);
    for (const [n, name, icon, sign] of NAMES) {
      const row = page.locator(`button.tx-row[data-txid="${n.repeat(32)}"]`);
      await expect(row.locator(".tx-row-title")).toHaveText(name);
      await expect(row).toHaveAttribute("data-icon", icon);
      // An own move carries no pool chip: its name says where the money went.
      if (["Shield", "Unshield", "Top Up", "Withdraw"].includes(name)) await expect(row.locator(".chip", { hasText: /Shielded|Platform/ })).toHaveCount(0);
      // A lock's figure is what arrived where it went; an identity's top-up shows what was locked for it.
      const moved = { "11": "4.998", "13": "0.9994", "14": "0.20" }[n];
      if (moved) await expect(row.locator(".tx-row-amount")).toHaveAttribute("title", new RegExp(`^\u2066?${moved.replace(".", "\\.")}`));
      // A figure under the short form's step is a bound, drawn isolated: "⁦−⁠<0.0001⁩".
      await expect(row.locator(".tx-row-amount")).toHaveText(new RegExp(`^\u2066?${sign.source.slice(1)}`));
    }
    await expect(page.locator("main")).not.toContainText(/internal transfer/i);
    for (const [n, name, icon, sign] of NAMES) {
      await page.locator(`button.tx-row[data-txid="${n.repeat(32)}"]`).tap();
      await settle(page);
      await expect(page.getByTestId("tx-detail-title")).toHaveText(name);
      await expect(page.getByTestId("tx-detail-summary")).toHaveAttribute("data-icon", icon);
      await expect(page.getByTestId("tx-detail-amount")).toHaveText(sign);
      await expect(page.getByRole("dialog")).not.toContainText(/internal transfer/i);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("tx-detail-title")).toHaveCount(0);
    }
  });

test("someone else's payment to a done move's address, before its payout is mined, stays Received on Home and in Activity", async ({ page }) => {
  await openPhone(page, "move-names-stranger-payout", "light");
  const own = page.locator(`button.tx-row[data-txid="${"19".repeat(32)}"]`);
  const payer = page.locator(`button.tx-row[data-txid="${"1a".repeat(32)}"]`);
  for (const where of ["Home", "Activity"]) {
    if (where === "Activity") await openActivity(page);
    // The move whose payout is listed is named: every read has answered.
    await expect(own.locator(".tx-row-title")).toHaveText("Withdraw");
    await expect(payer.locator(".tx-row-title")).toHaveText("Received");
    await expect(payer).toHaveAttribute("data-icon", "received");
    await expect(payer.locator(".tx-row-amount")).toHaveText(/^\+/);
    await payer.tap();
    await settle(page);
    await expect(page.getByTestId("tx-detail-title")).toHaveText("Received");
    await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\+/);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("tx-detail-title")).toHaveCount(0);
  }
});

test("the details sheet's held heading has the size of the one it settles to: nothing under it moves", async ({ page }) => {
  // Platform's activity read never answers: the heading holds, then settles at the cap.
  await openPhone(page, "move-names", "light", "&hold=platform_activity");
  await openActivity(page);
  await page.locator(`button.tx-row[data-txid="${"19".repeat(32)}"]`).tap();
  await settle(page);
  const summary = page.getByTestId("tx-detail-summary");
  // The sheet rises from the bottom: a heading that shrinks moves its top edge and everything above the facts.
  const place = async () => ({
    sheet: (await page.getByRole("dialog").boundingBox())?.y,
    summary: (await summary.boundingBox())?.height,
    amount: (await page.getByTestId("tx-detail-amount").boundingBox())?.y,
    facts: (await page.getByTestId("tx-detail-facts").boundingBox())?.y,
  });
  await expect(summary).toHaveAttribute("aria-busy", "true");
  // A phone holds the sheet back for its transaction for a moment, then slides it up: measure it risen.
  await settle(page);
  const held = await place();
  await expect(page.getByTestId("tx-detail-title")).toHaveText("Received", { timeout: 4_000 });
  await expect(summary).not.toHaveAttribute("aria-busy", "true");
  expect(await place()).toEqual(held);
});
