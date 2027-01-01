import { expect, test, type Page } from "./base";
import { trackPageErrors } from "../helpers";
import { fromMore, horizontalOverflow, openPhone, settle, tab } from "./phone";

// The More hub as a phone app: the profile (or the way to join) first, the everyday group with
// CoinJoin in it, the wallet's state, then Advanced; Settings, Tools, Help & support and Advanced as
// lists pushed over the hub, nothing opening in place; one search over all of it. And the top bar's leading slot:
// the profile for one wallet, the switcher only for two or more.

async function noSideways(page: Page) {
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
}

/** The test ids of the rows the hub shows, in order. */
const hubRows = (page: Page) => page.getByTestId("page-more").locator('[data-testid^="more-"]:is(button)').evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));

test("the hub: Join first, the everyday group with Spend & buy, the wallet, then Tools (Advanced would hold it alone); nothing twice", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "funded-no-coinjoin");
  await tab(page, "more");
  // Opened this soon after the start, the hub may draw once its chunk is in.
  await expect(page.getByTestId("more-joinDashPay")).toBeVisible();
  const rows = await hubRows(page);
  expect(rows.slice(0, 6)).toEqual(["more-joinDashPay", "more-marketplace", "more-explore", "more-settings-security", "more-settings", "more-help"]);
  // Advanced would hold Tools alone here: Tools is on the hub (audit C-39).
  expect(rows.at(-1)).toBe("more-tools");
  await expect(page.getByTestId("more-advanced")).toHaveCount(0);
  expect(new Set(rows).size).toBe(rows.length);
  await expect(page.getByTestId("more-explore")).toHaveText("Spend & buy");
  await expect(page.getByTestId("more-coinJoin")).toHaveCount(0);
  await expect(page.getByTestId("more-tools-psbt")).toHaveCount(0);
  // Every row is a phone's press.
  for (const id of rows) {
    const box = (await page.getByTestId(id!).boundingBox())!;
    expect(box.height, id!).toBeGreaterThanOrEqual(44);
  }
  await noSideways(page);
  expect(errors).toEqual([]);
});

test("the profile card never offers Join while DashPay is still starting, nor for a username in contest", async ({ page }) => {
  for (const scenario of ["dashpay-starting", "dashpay-contest-pending"]) {
    await openPhone(page, scenario);
    await tab(page, "more");
    await expect(page.getByTestId("more-joinDashPay"), scenario).toHaveCount(0);
    await page.getByTestId("more-profile").tap();
    await expect(page.getByTestId("page-profile"), scenario).toBeVisible();
  }
});

/** Show masternodes On, so Advanced holds Masternodes and Tools. */
async function masternodesOn(page: Page) {
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-show-masternodes-row").tap();
  await page.getByTestId("settings-show-masternodes-on").tap();
  await page.getByTestId("compact-back").tap();
}

test("Advanced is a list pushed over the hub: nothing moves under the row, Back and Tools come back to it", async ({ page }) => {
  await openPhone(page);
  await masternodesOn(page);
  await tab(page, "more");
  await settle(page);
  const before = (await page.getByTestId("more-advanced").boundingBox())!;
  await page.getByTestId("more-advanced").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Advanced");
  await expect(page.getByTestId("more-list-advanced").getByTestId("more-tools")).toBeVisible();
  await expect(page.getByTestId("more-search")).toHaveCount(0);
  await page.getByTestId("more-tools").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Tools");
  await page.goBack();
  await expect(page.getByTestId("more-list-advanced")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("more-search")).toBeVisible();
  await settle(page);
  expect(await page.getByTestId("more-advanced").boundingBox()).toEqual(before);
});

test("a wallet with its own masternode finds Masternodes at More's top, not under Advanced", async ({ page }) => {
  await openPhone(page, "governance");
  await tab(page, "more");
  await expect(page.getByTestId("more-masternodes")).toBeVisible();
  await expect(page.getByTestId("more-masternodes")).toContainText("Masternodes and governance");
  await page.getByTestId("more-masternodes").tap();
  await page.getByTestId("page-masternodes").waitFor();
  // In More's tab: the bar stays, More current.
  await expect(page.getByTestId("tab-more")).toHaveAttribute("aria-current", "page");
});

test("Masternodes shown without one of the wallet's own stays under Advanced", async ({ page }) => {
  await openPhone(page, "mn-empty");
  await tab(page, "more");
  await expect(page.getByTestId("page-more").getByTestId("more-masternodes")).toHaveCount(0);
  await page.getByTestId("more-advanced").tap();
  await expect(page.getByTestId("more-masternodes")).toBeVisible();
});

test("Swap is in Spend & buy on mainnet and on testnet, where its page is a preview that never swaps", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await tab(page, "more");
  await page.getByTestId("more-explore").tap();
  await expect(page.getByTestId("more-swap")).toHaveText("Swap");
  await openPhone(page);
  await tab(page, "more");
  await page.getByTestId("more-search").fill("swap");
  const row = page.getByTestId("more-results").getByTestId("more-swap");
  await expect(row).not.toContainText("Mainnet only");
  await row.tap();
  await expect(page.getByTestId("dex-portal")).toBeVisible();
});

test("search finds what sits under Advanced, in Tools and in Settings", async ({ page }) => {
  await openPhone(page, "funded-no-coinjoin");
  await tab(page, "more");
  const search = page.getByTestId("more-search");
  await search.fill("privacy");
  await expect(page.getByTestId("more-results").getByTestId("more-find-coinjoin")).toBeVisible();
  await search.fill("psbt");
  await expect(page.getByTestId("more-results").getByTestId("more-tools-psbt")).toContainText("Tools");
  await search.fill("mix");
  await expect(page.getByTestId("more-results").getByTestId("more-find-coinjoin")).toContainText("Advanced");
  await page.getByTestId("more-results").getByTestId("more-find-coinjoin").tap();
  await expect(page.getByTestId("settings-coinjoin-open")).toBeInViewport();
  await page.getByTestId("settings-coinjoin-open").tap();
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
});

test("a wallet that asked for CoinJoin (it holds CoinJoin coins) keeps it in the everyday group, in Settings and in search", async ({ page }) => {
  await openPhone(page, "tools-coinjoin");
  await tab(page, "more");
  await expect(page.getByTestId("more-coinJoin")).toBeVisible();
  expect((await hubRows(page)).slice(0, 7)).toEqual(["more-joinDashPay", "more-marketplace", "more-explore", "more-coinJoin", "more-settings-security", "more-settings", "more-help"]);
  await expect(page.getByTestId("more-coinJoin")).toHaveText("CoinJoin");
  const search = page.getByTestId("more-search");
  await search.fill("coinjoin settings");
  await expect(page.getByTestId("more-results").getByTestId("more-find-coinjoin")).toHaveCount(0);
  await page.getByTestId("more-results").getByTestId("more-settings-coinjoin").tap();
  await expect(page.getByTestId("settings-coinjoin")).toBeVisible();
});

test("a mixing session keeps no record that the wallet asked for CoinJoin", async ({ page }) => {
  await openPhone(page, "coinjoin-mixing", "light", "&coinjoin=on");
  await tab(page, "more");
  await expect(page.getByTestId("more-coinJoin")).toHaveText("CoinJoin");
  expect(await page.evaluate(() => Object.keys(localStorage).filter((k) => /coinjoin/i.test(k) && !k.startsWith("dashpay.coinjoin.explainer.seen:")))).toEqual([]);
});

test("Settings is a list over the hub: a page opened from it comes back to it, the tab to the hub", async ({ page }) => {
  await openPhone(page);
  await tab(page, "more");
  await page.getByTestId("more-settings").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Settings");
  await expect(page.getByTestId("more-settings-general")).toBeVisible();
  await expect(page.getByTestId("more-search")).toHaveCount(0);
  await page.getByTestId("more-settings-about").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("About");
  await page.goBack();
  await expect(page.getByTestId("more-list-settings")).toBeVisible();
  await expect(page.getByTestId("compact-title")).toHaveText("Settings");
  await page.goBack();
  await expect(page.getByTestId("more-search")).toBeVisible();
  // A tap on More's tab always lands on the hub.
  await page.getByTestId("more-settings").tap();
  await page.getByTestId("tab-more").tap();
  await expect(page.getByTestId("more-search")).toBeVisible();
});

test("Help & support: contact support in a sheet, links open outside, the version copies", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "help-contact");
  await expect(page.getByTestId("contact-support")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("contact-support")).toHaveCount(0);
  for (const id of ["more-help-issues", "more-help-website", "more-help-sourceCode", "more-help-version"]) await expect(page.getByTestId(id)).toBeVisible();
  await expect(page.getByTestId("more-help-issues")).toContainText("never share your recovery phrase");
  await noSideways(page);
});

test("Report a problem shares the report with the app's log, a feature request without it, and the sheet keeps its place", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __shared: unknown[] };
    w.__shared = [];
    navigator.share = async (data) => void w.__shared.push(data);
  });
  await openPhone(page);
  await fromMore(page, "help-contact");
  const report = page.getByTestId("contact-support-diagnostics");
  const withLog = page.getByTestId("contact-support-intro-log");
  await expect(withLog).toBeVisible();
  await expect(page.getByTestId("contact-support-intro")).toBeHidden();
  await expect(report).toContainText("Logs: attached.");
  await settle(page);
  const before = await report.boundingBox();
  await page.getByTestId("contact-support-share").tap();
  await page.getByTestId("contact-support-kind").tap();
  await page.getByTestId("contact-support-kind-menu").waitFor();
  await page.getByRole("option").nth(1).tap();
  await expect(withLog).toBeHidden();
  await expect(page.getByTestId("contact-support-intro")).toBeVisible();
  await expect(report).toContainText("Logs: not attached.");
  expect(await report.boundingBox()).toEqual(before);
  await page.getByTestId("contact-support-share").tap();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __shared: { supportLog?: boolean }[] }).__shared.map((s) => s.supportLog))).toEqual([true, false]);
});

test("Report a problem names the issues page when the browser doesn't open", async ({ page }) => {
  await openPhone(page);
  await page.evaluate(() => (window.__dwFixture!.world.linkOpenFails = true));
  await fromMore(page, "help-contact");
  await expect(page.getByTestId("contact-support-link-failed")).toHaveCount(0);
  await page.getByTestId("contact-support-issues").tap();
  await expect(page.getByTestId("contact-support-link-failed")).toContainText("github.com/dashpay/dashpay-desktop/issues");
  await page.evaluate(() => (window.__dwFixture!.world.linkOpenFails = false));
  await page.getByTestId("contact-support-issues").tap();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.linksOpened)).toEqual(["issues", "issues"]);
  await expect(page.getByTestId("contact-support-link-failed")).toHaveCount(0);
});

test("the top bar: nothing for one wallet without DashPay, the profile once joined, the switcher for two", async ({ page }) => {
  await openPhone(page);
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("toolbar-wallet-picker")).toHaveCount(0);
  await expect(page.getByTestId("compact-profile")).toHaveCount(0);

  await openPhone(page, "fiat-contacts");
  const profile = page.getByTestId("compact-profile");
  await expect(profile).toHaveAccessibleName("My profile, @alice");
  const box = (await profile.boundingBox())!;
  expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
  await profile.tap();
  await expect(page.getByTestId("compact-title")).toHaveText("My profile");

  await openPhone(page, "two-wallets");
  const picker = (await page.getByTestId("toolbar-wallet-picker").boundingBox())!;
  expect(Math.min(picker.width, picker.height)).toBeGreaterThanOrEqual(44);
  await page.getByTestId("toolbar-wallet-picker").tap();
  const menu = page.getByTestId("toolbar-wallet-menu");
  await expect(menu).toBeVisible();
  await expect(menu.getByTestId("toolbar-menu-manage-wallets")).toBeVisible();
  await expect(menu.getByTestId("toolbar-menu-marketplace")).toHaveCount(0);
});

test("General: each choice is a row with its value that opens a sheet, and the pick saves", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-general");
  // No segmented control: the network picker is in Advanced.
  await expect(page.locator(".page-settings .segmented")).toHaveCount(0);
  await expect(page.getByTestId("page-settings")).not.toContainText("sidebar");
  await expect(page.getByTestId("page-settings")).not.toContainText("coming soon");
  await expect(page.getByTestId("page-settings")).not.toContainText("…");
  const row = page.getByTestId("settings-theme-row");
  await expect(row).toContainText("System");
  await row.tap();
  const sheet = page.getByTestId("settings-theme-row-sheet");
  await expect(sheet.getByRole("radio", { name: "System" })).toHaveAttribute("aria-checked", "true");
  await sheet.getByTestId("settings-theme-dark").tap();
  await expect(sheet).toHaveCount(0);
  await expect(row).toContainText("Dark");
  const language = page.getByTestId("settings-language-row");
  await expect(language).toContainText("System (English)");
  // General keeps the look and the language; Show Masternodes is in Advanced.
  await expect(page.getByTestId("settings-show-masternodes-row")).toHaveCount(0);
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-show-masternodes-row").tap();
  await expect(page.getByTestId("settings-show-masternodes-row-sheet").getByRole("radio", { name: "Auto" })).toBeVisible();
  await page.goBack();
  await noSideways(page);
});

test("Wallets: no wallet ids, open or close, or start-up list on a phone; rows without ellipses", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await fromMore(page, "settings-wallets");
  const list = page.getByTestId("settings-wallet-list");
  await expect(list.locator("li").first()).toBeVisible();
  await expect(list.locator(".mono")).toHaveCount(0);
  await expect(list.locator('[data-testid$="-close"], [data-testid$="-startup"]')).toHaveCount(0);
  await expect(page.getByTestId("settings-recovery-phrase")).toHaveCount(0);
  await expect(page.getByTestId("page-settings")).not.toContainText("…");
  await noSideways(page);
});

test("CoinJoin settings: steppers and choices, then Save", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-coinjoin");
  const save = page.getByTestId("settings-coinjoin-save");
  await expect(save).toBeHidden();
  await expect(page.locator(".page-settings input[inputmode=numeric]")).toHaveCount(0);
  await page.getByTestId("settings-coinjoin-rounds-row-more").tap();
  await expect(page.getByTestId("settings-coinjoin-rounds-row-value")).toHaveText("5");
  await page.getByTestId("settings-coinjoin-targetAmountDash-row").tap();
  await page.getByTestId("settings-coinjoin-targetAmountDash-100").tap();
  await expect(page.getByTestId("settings-coinjoin-targetAmountDash-row")).toContainText("100");
  await expect(page.getByTestId("settings-coinjoin-maxSessions-row-more")).toBeDisabled();
  await save.tap();
  await expect(page.getByTestId("settings-coinjoin-done")).toBeVisible();
  // Saved: the form shows the engine's values, which are now these.
  await expect(save).toBeHidden();
  await expect(page.getByTestId("settings-coinjoin-rounds-row-value")).toHaveText("5");
  await expect(page.getByTestId("settings-coinjoin-targetAmountDash-row")).toContainText("100");
});

test("About: version and network, licenses on a page of their own; no engine or command line", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-about");
  await expect(page.getByTestId("settings-about-network")).toHaveText(/Testnet/);
  for (const id of ["settings-about-engine", "settings-about-agent", "settings-command-line", "settings-about-license"]) await expect(page.getByTestId(id)).toHaveCount(0);
  await page.getByTestId("settings-about-licenses").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Licenses");
  const licenses = page.getByTestId("settings-licenses");
  await expect(licenses).toContainText("MIT License");
  await expect(licenses.locator("pre")).toHaveCount(0);
  await noSideways(page);
  await page.getByTestId("settings-third-party-licenses").tap();
  await expect(page.getByTestId("third-party-licenses-text")).toContainText("License of: Inter typeface");
  await noSideways(page);
  await page.goBack();
  await expect(page.getByTestId("third-party-licenses")).toHaveCount(0);
  await page.goBack();
  await expect(licenses).toHaveCount(0);
  await expect(page.getByTestId("compact-title")).toHaveText("About");
});

test("No masternodes yet says what the list is for, and offers Track a masternode", async ({ page }) => {
  await openPhone(page, "mn-empty");
  await tab(page, "more");
  await page.getByTestId("more-advanced").tap();
  await page.getByTestId("more-masternodes").tap();
  const empty = page.getByTestId("mn-empty");
  await expect(empty.getByTestId("mn-empty-line")).toHaveText("Masternodes you run show here.");
  await empty.getByTestId("mn-empty-track").tap();
  await expect(page.getByRole("dialog", { name: "Track a masternode" })).toBeVisible();
});

test("a marketplace name opens as its own page: no second Back inside it, the top bar's back returns to the names", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "marketplace");
  const first = page.locator('[data-testid^="marketplace-name-"]').first();
  await first.tap();
  await page.locator(".marketplace-detail").waitFor();
  await expect(page.getByTestId("marketplace-back")).toBeHidden();
  await expect(page.locator(".marketplace-toolbar")).toBeHidden();
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(".marketplace-detail")).toHaveCount(0);
  await expect(page.getByTestId("page-marketplace")).toBeVisible();
});
