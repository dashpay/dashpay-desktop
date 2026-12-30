import { expect, test, type Page } from "@playwright/test";
import type { Route } from "../src/api/generated/types";
import { authorize, fixtureUrl, openTransfer, selectWallet, trackPageErrors, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// Switching screens keeps each one as the user left it (#2165): only the shown page is in the
// document, the others wait out of it with what they held.

async function open(page: Page, scenario = "funded") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

const shownPage = (page: Page) => page.locator("main");

test("Send keeps its recipient and amount after Receive and back", async ({ page }) => {
  const errors = await open(page);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-address").waitFor();
  await expect(shownPage(page)).toHaveCount(1);
  await expect(page.getByTestId("pay-address")).toHaveCount(0);
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue(PAYEE);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
  expect(errors).toEqual([]);
});

test("Activity keeps its search and where it was scrolled", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 600 });
  await open(page);
  await page.getByTestId("sidebar-activity").click();
  const search = page.getByTestId("tx-search").locator("input");
  await page.getByTestId("tx-list").waitFor();
  await shownPage(page).evaluate((main) => (main.scrollTop = 300));
  await expect.poll(() => shownPage(page).evaluate((main) => main.scrollTop)).toBe(300);
  await page.getByTestId("sidebar-home").click();
  await expect(page.getByTestId("page-activity")).toHaveCount(0);
  await page.getByTestId("sidebar-activity").click();
  await expect.poll(() => shownPage(page).evaluate((main) => main.scrollTop)).toBe(300);
  await search.fill("zzz-no-such-payment");
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("sidebar-activity").click();
  await expect(search).toHaveValue("zzz-no-such-payment");
});

test("another wallet starts Send over", async ({ page }) => {
  await open(page, "two-wallets");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-amount").fill("0.25");
  await selectWallet(page, { index: 1 });
  await selectWallet(page, { index: 0 });
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

const shell = (page: Page, route: Route) => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);

async function reviewPayment(page: Page) {
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.25");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
}

test("Send left by a menu while its confirmation is open starts over", async ({ page }) => {
  await open(page);
  await reviewPayment(page);
  await shell(page, "home");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await shell(page, "pay");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
});

test("Send left after its confirmation closed keeps the form", async ({ page }) => {
  await open(page);
  await reviewPayment(page);
  await page.getByTestId("pay-confirm").getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await shell(page, "home");
  await shell(page, "pay");
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
});

test("Home's See all opens the whole history, without the search left on Activity", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-activity").click();
  const search = page.getByTestId("tx-search").locator("input");
  await search.fill("zzz-no-such-payment");
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("history-header").getByRole("button").click();
  await expect(search).toHaveValue("");
});

for (const answer of ["sent", "unknown"] as const)
  test(`a payment that settles (${answer}) while Send is hidden is not offered again`, async ({ page }) => {
    await open(page);
    if (answer === "unknown") await page.evaluate(() => (window.__dwFixture!.world.send.broadcast = "unknown"));
    await reviewPayment(page);
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    if (await passphrase.count()) await passphrase.fill("demo");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
    await page.getByTestId("pay-confirm-send").click();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);
    // The payment goes on behind a closed sheet.
    await page.getByTestId("pay-confirm").getByRole("button", { name: "Close", exact: true }).click();
    await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
    await expect(page.getByTestId("pay-sending")).toHaveCount(0);
    await page.getByTestId("sidebar-receive").click();
    await release.evaluate((resume) => resume());
    await page.getByTestId("sidebar-pay").click();
    if (answer === "unknown") await page.getByTestId("pay-result-close").click();
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
  });

// "unknown" is toasted and drops the flow back to its form at once, so Transfer really takes it over.
for (const answer of ["sent", "unknown"] as const)
test(`a send from Shielded that settles (${answer}) while Send is hidden, Transfer opened meanwhile, is not offered again`, async ({ page }) => {
  await open(page);
  if (answer === "unknown") await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
  const shieldedTo = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(shieldedTo);
  await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").click();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_send"));
  await authorize(page, page.getByTestId("shielded-go"));
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shielded_send"))).toBe(true);
  await page.getByTestId("shielded-sheet").getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.getByTestId("shielded-sheet")).toHaveCount(0);
  await page.getByTestId("sidebar-home").click();
  await release.evaluate((resume) => resume());
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-cancel").click();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("a hand-off from Send to a Swap left on Review starts Sell over with the new address and amount", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1.5 DASH");
  await page.getByTestId("sidebar-pay").click();
  const handedOff = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
  await page.getByTestId("pay-address").fill(handedOff);
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-prefill-banner")).toBeVisible();
  await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText(handedOff);
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("0.5 DASH");
  // The payment is Swap's now: Send does not offer it again.
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

for (const answer of ["done", "pending"] as const)
test(`a Platform send that settles (${answer}) while Send is hidden is not offered again`, async ({ page }) => {
  await open(page);
  await page.evaluate((a) => (window.__dwFixture!.world.pending.platform!.nextSend = a), answer);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
  await page.getByTestId("platform-send-intro").waitFor();
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("platform_send"));
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-body")).toHaveAttribute("data-step", "running");
  await page.getByTestId("platform-send-sheet").getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.getByTestId("sidebar-receive").click();
  await release.evaluate((resume) => resume());
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send").length)).toBe(1);
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("a send from Shielded still authorizing when Send is left, settled unknown with Transfer opened meanwhile, is not offered again", async ({ page }) => {
  // No passphrase sheet: the authorization runs behind the Shielded sheet, at its confirm step.
  await open(page, "funded-signing-window");
  await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
  await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").click();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
  await page.getByTestId("shielded-go").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("authorize"))).toBe(true);
  await page.getByTestId("shielded-sheet").getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.getByTestId("shielded-sheet")).toHaveCount(0);
  await page.getByTestId("sidebar-home").click();
  await release.evaluate((resume) => resume());
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shielded_send"))).toBe(true);
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-cancel").click();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("Activity shown again after its history was read anew goes back to where it was scrolled", async ({ page }) => {
  await page.clock.install();
  await page.setViewportSize({ width: 1280, height: 600 });
  await open(page);
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await shownPage(page).evaluate((main) => (main.scrollTop = 300));
  await expect.poll(() => shownPage(page).evaluate((main) => main.scrollTop)).toBe(300);
  await page.getByTestId("sidebar-receive").click();
  // Hidden past the cache's lifetime, Activity's history is read again when it shows.
  await page.clock.runFor(6 * 60_000);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("history_page"));
  await page.getByTestId("sidebar-activity").click();
  await release.evaluate((resume) => resume());
  await page.getByTestId("tx-list").waitFor();
  await expect.poll(() => shownPage(page).evaluate((main) => main.scrollTop)).toBe(300);
});

test("a pending Platform send whose result was closed, settled while Send is hidden, is not offered again", async ({ page }) => {
  await open(page);
  await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextSend = "pending"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
  await page.getByTestId("platform-send-intro").waitFor();
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-body")).toHaveAttribute("data-step", "done");
  await page.getByTestId("platform-send-done").click();
  await expect(page.getByTestId("platform-send-sheet")).toHaveCount(0);
  await page.getByTestId("sidebar-receive").click();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const p = f.world.pending.platform!;
    p.activity = p.activity.map((a) => (a.state === "pending" ? { ...a, state: "done", mayLand: false } : a));
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "addresses" } } as never);
  });
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

async function settlePlatformSends(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const p = f.world.pending.platform!;
    p.activity = p.activity.map((a) => (a.kind === "send" && a.mayLand ? { ...a, state: "done", mayLand: false } : a));
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "addresses" } } as never);
  });
}

const PLATFORM_TO = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";

async function platformSendTo(page: Page, scenario: string, nextSend?: "pending", to = PLATFORM_TO) {
  await open(page, scenario);
  if (nextSend) await page.evaluate((n) => (window.__dwFixture!.world.pending.platform!.nextSend = n), nextSend);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(to);
  await page.getByTestId("platform-send-intro").waitFor();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-body")).toHaveAttribute("data-step", "done");
}

test("a Platform send that may still land, retried and cancelled, then landed while Send is hidden, is not offered again", async ({ page }) => {
  await platformSendTo(page, "platform-send-failed");
  await page.getByTestId("platform-send-retry").click();
  await page.getByTestId("platform-send-cancel").click();
  await expect(page.getByTestId("platform-send-sheet")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.01");
  await page.getByTestId("sidebar-receive").click();
  await settlePlatformSends(page);
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

// Upper case: a QR code's bech32m, which the engine answers in lower case.
for (const to of [PLATFORM_TO, PLATFORM_TO.toUpperCase()])
test(`a pending Platform send whose result was closed ends the form once it lands, Send shown or not (${to === PLATFORM_TO ? "lower" : "upper"} case)`, async ({ page }) => {
  await platformSendTo(page, "funded", "pending", to);
  await page.getByTestId("platform-send-done").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.01");
  await settlePlatformSends(page);
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("a Platform send that went leaves no trace on a new payment to the same address", async ({ page }) => {
  await platformSendTo(page, "platform-send-failed");
  await page.getByTestId("platform-send-retry").click();
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
  await page.getByTestId("platform-send-done").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
  await page.getByTestId("platform-send-intro").waitFor();
  await page.getByTestId("pay-amount").fill("0.02");
  await settlePlatformSends(page);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.02");
  await expect(page.getByTestId("pay-address")).toHaveValue("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
});

test("a pending Platform send whose address was entered again keeps Send out until it lands", async ({ page }) => {
  await platformSendTo(page, "funded", "pending");
  await page.getByTestId("platform-send-done").click();
  await page.getByTestId("pay-address").fill("");
  await page.getByTestId("pay-address").fill(PLATFORM_TO);
  await page.getByTestId("platform-send-intro").waitFor();
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("sidebar-home").click();
  await settlePlatformSends(page);
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("a pending Platform send whose address was entered again ends the form once it lands while Send shows", async ({ page }) => {
  await platformSendTo(page, "funded", "pending");
  await page.getByTestId("platform-send-done").click();
  await page.getByTestId("pay-address").fill("");
  await page.getByTestId("pay-address").fill(PLATFORM_TO);
  await page.getByTestId("platform-send-intro").waitFor();
  await page.getByTestId("pay-amount").fill("0.01");
  await settlePlatformSends(page);
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("Send left mid-edit while a Platform send may land starts over", async ({ page }) => {
  await platformSendTo(page, "funded", "pending");
  await page.getByTestId("platform-send-done").click();
  await page.getByTestId("pay-address").fill(PLATFORM_TO.slice(0, 20));
  await expect(page.getByTestId("platform-send-intro")).toHaveCount(0);
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-address")).toHaveValue("");
});
