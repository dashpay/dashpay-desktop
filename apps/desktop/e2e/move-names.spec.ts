import { expect, test } from "@playwright/test";
import { fixtureUrl, THEMES, trackPageErrors } from "./helpers";

// The wallet's own moves are named Shield, Unshield, Top Up and Withdraw in History, its search and the
// details sheet, one a restore names from Shielded's scan included. An asset unlock the engine names no
// move for is "Received" (someone else's payment from Platform arrives as one too). "Internal transfer"
// is shown for none of them.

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
  ["18", "Sent to yourself", "internalTransfer", /^\u2066?[-−]/],
  // No record names it, but it is the payout of the Platform move Activity shows beside it.
  ["19", "Withdraw", "internalTransfer", /^\d/],
];

for (const theme of THEMES)
  test(`History and every details sheet name each move, never Internal transfer (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("move-names", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    for (const [n, name, icon, sign] of NAMES) {
      const row = page.locator(`button.tx-row[data-txid="${n.repeat(32)}"]`);
      await expect(row.locator(".tx-row-title")).toHaveText(name);
      await expect(row).toHaveAttribute("data-icon", icon);
      await expect(row.locator(".tx-row-amount")).toHaveText(sign);
      // An own move carries no pool chip: its name says where the money went.
      if (["Shield", "Unshield", "Top Up", "Withdraw"].includes(name)) await expect(row.locator(".chip", { hasText: /Shielded|Platform/ })).toHaveCount(0);
      // A lock's figure is what arrived where it went; an identity's top-up shows what was locked for it.
      const moved = { "11": "4.998", "13": "0.9994", "14": "0.20" }[n];
      if (moved) await expect(row.locator(".tx-row-amount")).toHaveAttribute("title", new RegExp(`^\u2066?${moved.replace(".", "\\.")}`));
    }
    await expect(page.getByTestId("tx-list")).not.toContainText(/internal transfer/i);
    for (const [n, name, icon, sign] of NAMES) {
      await page.locator(`button.tx-row[data-txid="${n.repeat(32)}"]`).click();
      await expect(page.getByTestId("tx-detail-title")).toHaveText(name);
      await expect(page.getByTestId("tx-detail-summary")).toHaveAttribute("data-icon", icon);
      await expect(page.getByTestId("tx-detail-amount")).toHaveText(sign);
      await expect(page.getByRole("dialog")).not.toContainText(/internal transfer/i);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("tx-detail-title")).toHaveCount(0);
    }
    expect(errors).toEqual([]);
  });

test("History's search finds a move by its name", async ({ page }) => {
  await page.goto(fixtureUrl("move-names", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  const search = page.getByTestId("tx-search").locator("input");
  const shown = page.locator("button.tx-row .tx-row-title");
  await search.fill("withdraw");
  await expect(shown).toHaveText(["Withdraw"]);
  await search.fill("unshield");
  await expect(shown).toHaveText(["Unshield"]);
  await search.fill("top up");
  await expect(shown).toHaveText(["Top Up", "Top Up"]);
  // A filtered list names a payout as "All" and its details sheet do.
  await search.fill("yMoveNamesPayout001");
  await expect(shown).toHaveText(["Withdraw"]);
  await page.locator("button.tx-row").first().click();
  await expect(page.getByTestId("tx-detail-title")).toHaveText("Withdraw");
});

test("a details sheet holds only the name and icon, for a moment at most, while a slow read may name the move", async ({ page }) => {
  // Platform's activity read never answers: nothing has read it when the sheet opens.
  await page.goto(fixtureUrl("move-names", "light", "&hold=platform_activity"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator(`button.tx-row[data-txid="${"19".repeat(32)}"]`);
  await expect(row.locator(".tx-row-title")).toHaveText("Received");
  await row.click();
  const summary = page.getByTestId("tx-detail-summary");
  await expect(summary).toHaveAttribute("aria-busy", "true");
  await expect(summary.locator(".tx-detail-title-skeleton")).toBeVisible();
  await expect(page.getByTestId("tx-detail-amount")).toBeVisible();
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\d/);
  const held = await summary.boundingBox();
  // The cap: the neutral name shows though the read never answers.
  await expect(page.getByTestId("tx-detail-title")).toHaveText("Received", { timeout: 4_000 });
  await expect(summary).not.toHaveAttribute("aria-busy", "true");
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\+/);
  expect((await summary.boundingBox())?.height).toBe(held?.height);
});

test("a details sheet whose read failed shows the name it has at once", async ({ page }) => {
  await page.goto(fixtureUrl("move-names", "light", "&fail=platform_activity:none"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await page.locator(`button.tx-row[data-txid="${"19".repeat(32)}"]`).click();
  await expect(page.getByTestId("tx-detail-title")).toHaveText("Received", { timeout: 1_000 });
  await expect(page.getByTestId("tx-detail-summary")).not.toHaveAttribute("aria-busy", "true");
});

for (const theme of THEMES)
  test(`someone else's payment to a done move's address, before its payout is mined, stays Received on Home and in History (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("move-names-stranger-payout", theme));
    await page.getByTestId("toolbar").waitFor();
    const own = (scope: string) => page.locator(`${scope} button.tx-row[data-txid="${"19".repeat(32)}"]`);
    const payer = (scope: string) => page.locator(`${scope} button.tx-row[data-txid="${"1a".repeat(32)}"]`);
    for (const [open, scope] of [[null, "main"], ["sidebar-activity", "[data-testid=tx-list]"]] as const) {
      if (open) await page.getByTestId(open).click();
      // The move whose payout is listed is named: every read has answered.
      await expect(own(scope).locator(".tx-row-title")).toHaveText("Withdraw");
      await expect(payer(scope).locator(".tx-row-title")).toHaveText("Received");
      await expect(payer(scope)).toHaveAttribute("data-icon", "received");
      await expect(payer(scope).locator(".tx-row-amount")).toHaveText(/^\+/);
      await payer(scope).click();
      await expect(page.getByTestId("tx-detail-title")).toHaveText("Received");
      await expect(page.getByTestId("tx-detail-summary")).toHaveAttribute("data-icon", "received");
      await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\+/);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("tx-detail-title")).toHaveCount(0);
    }
    expect(errors).toEqual([]);
  });
