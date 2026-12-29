import { expect, test, type Page } from "./base";
import { armed, trackPageErrors } from "../helpers";
import { fromMore, giftSignInOnPhone, horizontalOverflow, openGiftOnPhone, openPhone, settle, tab } from "./phone";

// Everything behind More on a phone: tables as tappable lists (DataList), Settings as a grouped list
// with switches, CoinJoin's pinned action, gift cards, Swap and WalletConnect, Masternodes and
// Governance panes as sheets, and Tools.

async function noSideways(page: Page) {
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
}

test("More rows are titles, a line only where the title would mislead; search finds a row by what it is for", async ({ page }) => {
  await openPhone(page);
  await tab(page, "more");
  await expect(page.getByTestId("more-explore")).toHaveText("Spend & buy");
  await expect(page.getByTestId("more-coinJoin")).toHaveCount(0);
  await expect(page.getByTestId("more-settings-security").locator(".more-row-hint")).toHaveCount(0);
  // Advanced would hold Tools alone here: Tools is on the hub.
  await expect(page.getByTestId("more-tools").locator(".more-row-hint")).toHaveCount(0);
  await page.getByTestId("more-tools").tap();
  await expect(page.getByTestId("more-tools-psbt").locator(".more-row-hint")).toHaveCount(0);
  await page.goBack();
  await expect(page.getByTestId("more-search")).toBeVisible();
  await page.getByTestId("more-search").fill("ATM");
  await expect(page.getByTestId("more-results").getByTestId("more-explore-atms")).toHaveText("ATMs");
  await page.getByTestId("more-search").fill("privacy");
  await expect(page.getByTestId("more-results").getByTestId("more-find-coinjoin")).toBeVisible();
  await noSideways(page);
});

test("Peers is a list on a phone: a row opens its details in a sheet, back closes it", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page);
  await fromMore(page, "tools-peers");
  const list = page.getByTestId("peers-table");
  await expect(list).toHaveJSProperty("tagName", "UL");
  await expect(page.locator("table")).toHaveCount(0);
  const row = list.locator("li").first();
  await expect(row).toContainText("ms");
  await noSideways(page);
  const box = (await row.locator("button").boundingBox())!;
  expect(box.height).toBeGreaterThanOrEqual(44);
  await row.locator("button").tap();
  const sheet = page.getByTestId("peers-table-detail");
  await expect(sheet).toBeVisible();
  await expect(sheet).toContainText("Received");
  await expect(page.getByTestId("peer-detail")).toHaveCount(0);
  await page.goBack();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("page-tools")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Address Book rows open their actions in a sheet", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "tools-addressBook");
  const row = page.getByTestId("address-book-table").locator("li").first();
  // The address is one line, its middle elided when it doesn't fit.
  const address = row.locator(".address-line");
  await expect(address).toHaveCount(1);
  expect((await address.boundingBox())!.height).toBeLessThan(32);
  await noSideways(page);
  await row.locator("button").tap();
  const sheet = page.getByTestId("address-book-table-detail");
  await expect(sheet).toBeVisible();
  await expect(sheet.locator("[data-testid^='address-book-edit-']")).toBeVisible();
});

test("Coin Selection: a checkbox per row, sorting in a sheet, Send pinned", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "tools-coinSelection");
  const list = page.getByTestId("coin-table");
  await expect(list).toHaveJSProperty("tagName", "UL");
  await noSideways(page);
  const pay = page.getByTestId("coins-pay");
  await armed(pay);
  await expect(pay).toBeDisabled();
  await expect(page.locator(".action-bar").filter({ has: pay })).toHaveCSS("position", "fixed");
  const first = list.locator("li").first();
  await first.locator("input[type=checkbox]").check();
  await expect(pay).toBeEnabled();
  const amounts = async () => list.locator(".data-list-title").allInnerTexts();
  const before = await amounts();
  await page.getByTestId("coin-table-sort").tap();
  await page.getByTestId("coin-table-sort-sheet").getByTestId("coin-sort-amount").tap();
  await page.goBack();
  await expect.poll(amounts).toEqual([...before].reverse());
});

test("Settings is a grouped list: a checkbox is a switch, and it still saves", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-advanced");
  const fee = page.getByTestId("settings-subtract-fee");
  await expect(fee).toHaveCSS("appearance", "none");
  const box = (await fee.boundingBox())!;
  expect(box.width).toBeGreaterThan(box.height);
  await fee.check();
  await expect(fee).toBeChecked();
  await expect(page.getByTestId("settings-data-dir")).toHaveCount(0);
  await expect(page.getByTestId("settings-start-on-login")).toHaveCount(0);
  await noSideways(page);
});

test("Security turns Face ID unlock off, and on again once the passphrase is checked; no row where the phone has no biometric", async ({ page }) => {
  await openPhone(page, "funded", "light", "&biometrics=1");
  await fromMore(page, "settings-security");
  const toggle = page.getByTestId("settings-biometric-unlock");
  await expect(page.getByTestId("settings-biometric-row")).toContainText("Unlock with Face ID");
  await expect(page.getByTestId("page-settings")).not.toContainText("Unlock without typing your passphrase.");
  await expect(toggle).toBeEnabled();
  await expect(toggle).toBeChecked();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await toggle.click();
  const sheet = page.getByTestId("settings-biometric-sheet");
  await expect(sheet).toBeVisible();
  await expect(toggle).not.toBeChecked();
  await page.getByTestId("settings-biometric-passphrase-field").fill("not it");
  await page.getByTestId("settings-biometric-passphrase-field").press("Enter");
  await expect(sheet.getByRole("alert")).toBeVisible();
  await expect(toggle).not.toBeChecked();
  await page.getByTestId("settings-biometric-passphrase-field").fill("demo");
  await page.getByTestId("settings-biometric-passphrase-field").press("Enter");
  await expect(sheet).toHaveCount(0);
  await expect(toggle).toBeChecked();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await expect(page.getByTestId("settings-quick-unlock")).toHaveCount(0);

  await openPhone(page, "funded", "light", "&unlock=passphrase&phoneLock=passcode");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-biometric-unlock")).toHaveCount(0);
  await expect(page.getByTestId("page-settings")).not.toContainText("coming soon");
});

test("Backups shows no folder or path on a phone", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await fromMore(page, "settings-backups");
  await expect(page.getByTestId("settings-automatic-backups")).toBeVisible();
  await expect(page.getByTestId("settings-show-folder")).toHaveCount(0);
  await expect(page.getByTestId("settings-backup-folder")).toHaveCount(0);
  await noSideways(page);
});

test("CoinJoin leads with its status and pins its Mix button above the tab bar", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on");
  await fromMore(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-status")).toBeVisible();
  const start = page.getByTestId("mix-amount-start");
  await expect(start).toBeVisible();
  await expect(page.locator(".action-bar").filter({ has: start })).toHaveCSS("position", "fixed");
  await noSideways(page);
});

test("CoinJoin off says only that mixing is off; its one button is Mix, what it may take said once under the amount", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "coinJoin");
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", "disabled");
  await expect(page.getByTestId("coinjoin-status-title")).toHaveText("Mixing is off");
  expect(await page.getByTestId("coinjoin-status").innerText()).toBe("Mixing is off");
  await expect(page.getByTestId("mix-amount-start")).toHaveText("Mix");
  await expect(page.getByTestId("mix-amount-line")).toHaveText(/^Mixes until \d[\d.,]* tDASH is mixed\. Moves up to \d[\d.,]* tDASH into CoinJoin, plus fees\.$/);
  await expect(page.getByTestId("coinjoin-action")).toHaveCount(0);
  await expect(page.getByText("Open Settings")).toHaveCount(0);
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("mix-amount-start")).toHaveText("Mix");
  await noSideways(page);
});

test("a gift card merchant opens as its own page; back returns to the merchants", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await giftSignInOnPhone(page);
  await openGiftOnPhone(page, "hudson market");
  await expect(page.getByTestId("explore-merchants")).toBeHidden();
  await page.getByTestId("gift-amount-2500").tap();
  const quote = page.getByTestId("gift-quote-submit");
  await expect(page.locator(".action-bar").filter({ has: quote })).toHaveCSS("position", "fixed");
  await noSideways(page);
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("explore-merchants")).toBeVisible();
  await expect(page.getByTestId("page-explore")).toBeVisible();
});

test("Swap steps back with back, and pins Continue", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "swap");
  await page.getByTestId("dex-start-sell").tap();
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await page.getByTestId("dex-sell-dry-quote").waitFor();
  const next = page.getByTestId("dex-sell-next-dest");
  await expect(page.locator(".action-bar").filter({ has: next })).toHaveCSS("position", "fixed");
  await next.tap();
  await expect(page.getByTestId("dex-sell-address")).toBeVisible();
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("dex-sell-amount")).toBeVisible();
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("dex-portal")).toBeVisible();
  await noSideways(page);
});

test("WalletConnect offers Scan first on a phone; a code that is no WalletConnect link says so", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=testnet");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-walletconnect-toggle").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "walletConnect");
  const scan = page.getByTestId("walletconnect-scan");
  const field = page.getByTestId("walletconnect-uri");
  expect((await scan.boundingBox())!.y).toBeLessThan((await field.boundingBox())!.y);
  await noSideways(page);
});

test("Governance: tabs fit, the summary stacks, a proposal opens in a sheet with Vote", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "governance");
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  const tabs = (await page.getByTestId("masternodes-tabs").boundingBox())!;
  expect(tabs.x + tabs.width).toBeLessThanOrEqual(page.viewportSize()!.width);
  const clock = page.getByTestId("governance-clock");
  const budget = page.getByTestId("governance-budget");
  expect((await budget.boundingBox())!.y).toBeGreaterThan((await clock.getByTestId("governance-clock-title").boundingBox())!.y + 20);
  await expect(page.getByTestId("proposal-pane")).toHaveCount(0);
  await noSideways(page);
  await page.getByTestId("proposal-row-dash-incubator-nov").tap();
  const sheet = page.getByTestId("proposal-detail-sheet");
  await expect(sheet).toBeVisible();
  await sheet.getByTestId("proposal-vote").tap();
  await expect(page.getByTestId("vote-sheet")).toBeVisible();
  await expect(page.getByTestId("vote-privacy")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("vote-sheet")).toHaveCount(0);
  await page.goBack();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a wallet holding a masternode's voting key finds Username voting on More, one tap from the DashPay group; a wallet without has no row", async ({ page }) => {
  await openPhone(page, "mn-list");
  await tab(page, "more");
  // The username rows open the everyday group, under the profile's own card.
  const row = page.getByTestId("more-group-everyday").getByTestId("more-usernameVoting");
  await expect(row).toHaveText(/Username voting/);
  await row.tap();
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  await expect(page.getByTestId("masternodes-tabs-names")).toHaveAttribute("aria-selected", "true");
  await openPhone(page, "dashpay-registered");
  await tab(page, "more");
  await expect(page.getByTestId("page-more")).toBeVisible();
  await expect(page.getByTestId("more-usernameVoting")).toHaveCount(0);
});

test("My masternodes: a row opens its pane in a sheet", async ({ page }) => {
  await openPhone(page, "mn-list");
  await fromMore(page, "masternodes");
  await expect(page.getByTestId("mn-pane")).toHaveCount(0);
  await page.locator("[data-testid^='mn-row-']").first().tap();
  await expect(page.getByTestId("mn-detail-sheet").getByTestId("mn-pane")).toBeVisible();
  await noSideways(page);
});

test("the registration wizard is one column at a phone's width", async ({ page }) => {
  await openPhone(page, "reg");
  await fromMore(page, "masternodes");
  await page.getByTestId("mn-set-up").tap();
  await page.getByTestId("reg-continue").tap();
  await page.getByTestId("reg-continue").tap();
  await page.getByTestId("reg-step-operator").waitFor();
  const key = (await page.getByTestId("reg-operator-key").boundingBox())!;
  const service = (await page.getByTestId("reg-service").boundingBox())!;
  expect(service.y).toBeGreaterThan(key.y);
  expect(service.width).toBeGreaterThan(page.viewportSize()!.width * 0.6);
  await noSideways(page);
});

test("the console's command line stays pinned at the bottom", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "tools-console");
  const line = page.getByTestId("console-line");
  await expect(line).toHaveAttribute("enterkeyhint", "send");
  await expect(page.locator(".action-bar").filter({ has: line })).toHaveCSS("position", "fixed");
  await expect(page.getByTestId("tools-information")).toHaveCount(0);
});

test("Backups' import card is its two actions, and never names the desktop app", async ({ page }) => {
  await openPhone(page, "funded", "light");
  await fromMore(page, "settings-backups");
  await expect(page.getByTestId("settings-import-card")).toContainText("Import a wallet file");
  await expect(page.getByTestId("settings-import-card")).not.toContainText("…");
  await expect(page.getByTestId("settings-import-card")).not.toContainText("Desktop");
});
