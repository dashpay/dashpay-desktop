import { FIXTURE_FILES } from "../src/fixture/settings";
import { places } from "./alsoInCore";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test, type Page } from "@playwright/test";
import type { Route } from "../src/api/generated/types";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seedExplainerDismissed } from "./coinjoin";
import { EARLIER_STATES, saidNotArrived } from "./earlierPayment";
import { FINISH_STATES } from "./finishReview";
import { authorize, dashArrived, endOldAddresses, fixtureUrl, savePlatformRequest, sendFromDash } from "./helpers";
import { JOIN_STATES } from "./joinStates";
import { expectLanguagesFit } from "./languageFit";
import { OLD_IDENTITY_STEPS } from "./oldIdentity";
import { PAYMENT_QUESTIONS } from "./paymentQuestions";
import { TAKEOVER_STEPS } from "./takeoverSteps";
import { askToSign, SIGN_STATES } from "./signSheets";
import { WAIT_STATES } from "./searchWaits";
import { STATES as SWEPT, type State } from "./sweepStates";
import { TREZOR_STATES } from "./trezorStates";
import { NAME_STATES } from "./approvalNames";

/** Tools ▸ Repair with an "Add from Dash wallet" whose own payment is recorded and in no block, or stopped. */
const stuckAdd = (state: "recorded" | "stopped" | "uncounted" | "abandonable", then?: (page: Page) => Promise<void>): State => ({
  scenario: "coinjoin-move",
  go: async (page) => {
    await page.evaluate((s) => void (window.__dwFixture!.world.pending.platform!.fundUnknown = s), state);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" }));
    await page.getByTestId("repair-stuck-paddr/0/funding").waitFor();
    await then?.(page);
  },
});

/** Send's review of a payment from Shielded to a Dash address, the sync in `state`; `after`: it stops once the Dash moved. */
const paySync = (state: "checking" | "stopped" | "unread" | "rescanInterrupted" | "rescanFirst" | "after" | "arrived"): State => ({
  scenario: "funded",
  extra: state === "after" || state === "arrived" ? "" : `&paymentSync=${state}`,
  go: async (page) => {
    await page.getByTestId("sidebar-pay").click();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-continue").click();
    if (state !== "after" && state !== "arrived") return page.getByTestId("pay-sync-hold").waitFor();
    await page.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
    await authorize(page, page.getByTestId("pay-route-go"));
    if (state === "arrived") await page.evaluate(dashArrived);
    await page.evaluate(() => void (window.__dwFixture!.world.paymentSync = "stopped"));
    await page.getByText(state === "arrived" ? "Not paid yet. The Dash for this payment is in your Dash wallet." : "Not paid yet. The Dash for this payment may be on its way").waitFor();
  },
});

/** Two payments into Shielded whose Dash was used, with no sign that they arrived. */
const unconfirmed = (go: (page: Page) => Promise<void>): State => ({ scenario: "shielded-payment-unconfirmed", clock: true, go });
const UNCONFIRMED_ROW = `[data-txid="${"c0ffee05".repeat(8)}"]`;

// Every screen and sheet of the window holds its text in every shipped language, at the usual size and at the
// smallest. DW_LANG_SHOTS=<dir> also writes <dir>/window/<state>/<size>-<lang>.png.

const navigate = (page: Page, route: Route) => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);
const openSync = async (page: Page) => (await page.getByTestId("status-sync").click(), page.getByTestId("sync-sheet").waitFor());
const STATES: Record<string, State> = {
  ...SWEPT,
  ...JOIN_STATES,
  ...Object.fromEntries(
    Object.entries(places(async (page, tab) => (await navigate(page, "settings"), await page.getByTestId(`settings-tabs-${tab}`).click()))).map(([name, { scenario, go }]): [string, State] => [`also-in-core-${name}`, { scenario, go: async (page) => void (await go(page)) }]),
  ),
  "settings-about-candidates": {
    scenario: "funded",
    extra: "&updates=available&updateCandidate=1.2.3-rc.2&updateTrack=candidate",
    go: async (page) => (await navigate(page, "settings"), await page.getByTestId("settings-tabs-about").click(), await page.getByTestId("settings-updates-candidates").waitFor()),
  },
  "swap-form": { scenario: "funded", extra: "&network=mainnet", go: async (page) => (await navigate(page, "swap"), await page.getByTestId("dex-start-buy").click(), await page.getByText("Enter an amount to get a quote.").first().waitFor()) },
  "sync-scan": { scenario: "sync-long-scan", go: (page) => page.getByTestId("status-sync-trigger").locator("progress").waitFor() },
  "sync-checking": { scenario: "sync-checking-blocks", go: (page) => page.getByTestId("hero-sync-line").waitFor() },
  "import-refused": {
    scenario: "funded",
    go: async (page) => {
      await navigate(page, "settings");
      await page.getByTestId("settings-tabs-backups").click();
      await page.getByTestId("settings-import-file").click();
      await page.evaluate((p) => (window.__dwFixture!.world.tools.files.open = { name: p, data: "" }), FIXTURE_FILES.walletDatNonHd);
      await page.getByTestId("settings-import-path").fill(FIXTURE_FILES.walletDatNonHd);
      await page.getByTestId("settings-import-inspect").click();
      await page.getByTestId("settings-import-error").waitFor();
    },
  },
  "repair-own-payment": stuckAdd("recorded"),
  "sheet-stop-payment": stuckAdd("recorded", async (page) => (await page.getByTestId("repair-resolve-paddr/0/funding").click(), await page.getByTestId("repair-confirm").waitFor())),
  "repair-payment-stopped": stuckAdd("stopped"),
  "repair-coins-uncounted": stuckAdd("uncounted"),
  // Dash Platform pays no address of the old types any more.
  "pay-old-platform-address": {
    scenario: "platform-old-addresses",
    go: async (page) => (await page.getByTestId("sidebar-pay").click(), await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h"), await page.getByTestId("pay-problem").waitFor()),
  },
  "sheet-cancel-closed": {
    scenario: "platform-payout-failed-may-land",
    go: async (page) => {
      await page.getByTestId("sidebar-activity").click();
      await page.locator('button[data-txid="platform:contactPayment:cp-held:mayland"]').click();
      await endOldAddresses(page);
      await page.getByTestId("source-detail-cancel").click();
      await page.getByText("This can't be cancelled any more.").waitFor();
    },
  },
  "sheet-request-ended": {
    scenario: "funded",
    go: async (page) => {
      await savePlatformRequest(page);
      await endOldAddresses(page, true);
      await page.getByTestId("sidebar-receive").click();
      await page.locator('[data-testid^="request-show-"]').first().click();
      await page.getByText("This request can't be paid any more.").waitFor();
    },
  },
  "repair-spend-abandonable": stuckAdd("abandonable"),
  "sheet-pay-sync-checking": paySync("checking"),
  "sheet-pay-sync-stopped": paySync("stopped"),
  "sheet-pay-sync-rescan-interrupted": paySync("rescanInterrupted"),
  "sheet-pay-sync-rescan-first": paySync("rescanFirst"),
  "sheet-pay-sync-unread": paySync("unread"),
  "sheet-pay-sync-after": paySync("after"),
  "sheet-pay-sync-arrived": paySync("arrived"),
  "payment-unconfirmed-home": unconfirmed((page) => page.getByTestId("pending-unconfirmed").first().waitFor()),
  "payment-unconfirmed-list": unconfirmed(async (page) => (await page.getByTestId("breakdown-shielded").click(), await page.getByTestId("pending-unconfirmed-note").first().waitFor())),
  "payment-unconfirmed-details": unconfirmed(async (page) => (await page.locator(UNCONFIRMED_ROW).first().click(), await page.getByTestId("tx-detail-unconfirmed").waitFor())),
  "payment-unconfirmed-said": unconfirmed(async (page) => (await page.locator(UNCONFIRMED_ROW).first().click(), await saidNotArrived(page))),
  "sheet-swap-services": { scenario: "funded", extra: "&network=mainnet&services=ask", go: async (page) => (await navigate(page, "swap"), await page.getByTestId("dex-start-buy").click(), await page.getByTestId("swap-services").waitFor()) },
  "sheet-gift-services": { scenario: "funded", extra: "&network=mainnet&services=ask", go: async (page) => (await page.getByTestId("sidebar-explore").click(), await page.getByTestId("gift-services").waitFor()) },
  // The status bar's title, DashPay's card and each reason in Sync progress.
  "home-platform-not-synced": { scenario: "dashpay-look-failed", go: (page) => page.getByTestId("dashpay-card").waitFor() },
  "home-shielded-not-synced": { scenario: "shielded-pass-failed", go: (page) => page.getByTestId("hero").waitFor() },
  "home-waits-for-network": { scenario: "platform-waits-for-network", go: (page) => page.getByTestId("dashpay-card").waitFor() },
  "home-shielded-syncing": { scenario: "shielded-syncing", go: (page) => page.getByTestId("hero").waitFor() },
  "home-voting-shielded-syncing": { scenario: "governance-shielded-syncing", clock: true, go: (page) => page.getByTestId("status-governance").waitFor() },
  "home-voting-shielded-not-synced": { scenario: "governance-shielded-failed", clock: true, go: (page) => page.getByTestId("status-governance").waitFor() },
  "sheet-sync-not-synced": { scenario: "shielded-pass-failed", go: openSync },
  "sheet-sync-next-start": { scenario: "dashpay-seed-unverified", go: openSync },
  "sheet-sync-waits-for-network": { scenario: "platform-waits-for-network", go: openSync },
  "tools-dashpay-look-failed": { scenario: "dashpay-look-failed", go: async (page) => (await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "information" })), page.getByTestId("information-dashpay-line").waitFor()) },
  "sheet-invitation": { scenario: "dashpay-no-identity", go: async (page) => (await navigate(page, "joinDashPay"), await page.getByTestId("join-invitation").click(), await page.getByTestId("claim-paste-field").waitFor()) },
  "sheet-remove-backups-unread": { scenario: "two-wallets", extra: "&fail=automatic_backups:rpc", go: async (page) => (await navigate(page, "settings"), await page.getByTestId("settings-tabs-wallets").click(), await page.locator(".settings-wallet").first().getByRole("button", { name: "Remove wallet" }).click(), await page.getByTestId("settings-remove-keeps").waitFor()) },
  // A tablet with a PIN: this layout names no backups folder there.
  "sheet-wipe-tablet-backups-unread": { scenario: "funded", extra: "&device=ios&fail=backups:rpc", go: async (page) => (await navigate(page, "settings"), await page.getByTestId("settings-tabs-security").click(), await page.getByTestId("settings-wipe").click(), await page.getByTestId("settings-wipe-keeps").getByText("Backup files may stay behind.").waitFor()) },
  "sheet-withdraw-all-newer-platform": {
    scenario: "mn-evonodes-keys",
    clock: true,
    go: async (page) => {
      await page.getByTestId("sidebar-masternodes").click();
      await page.evaluate(() => void (window.__dwFixture!.world.masternodes.newerPlatform = true));
      await page.getByTestId("mn-summary-withdraw-all").click();
      await page.getByTestId("mn-withdraw-all").getByText("Update DashPay Desktop to use the owner key").waitFor();
    },
  },
  ...Object.fromEntries(Object.entries({ ...EARLIER_STATES, ...FINISH_STATES, ...WAIT_STATES }).map(([name, go]): [string, State] => [name, { scenario: "dashpay-registered", go }])),
  ...NAME_STATES,
  ...PAYMENT_QUESTIONS,
  ...Object.fromEntries(
    Object.entries(OLD_IDENTITY_STEPS).map(([step, go]): [string, State] => [
      `sheet-old-identity-${step}`,
      { scenario: "dashpay-one-username", go: async (page) => (await navigate(page, "profile"), await go(page)) },
    ]),
  ),
  ...Object.fromEntries(
    Object.entries(TAKEOVER_STEPS).map(([step, go]): [string, State] => [
      `sheet-takeover-${step}`,
      { scenario: "dashpay-no-identity", go: async (page) => (await navigate(page, "joinDashPay"), await go(page)) },
    ]),
  ),
  ...Object.fromEntries(Object.entries(SIGN_STATES).map(([name, sheet]) => [name, { scenario: "dashpay-registered", go: (page) => askToSign(page, sheet) }])),
  ...TREZOR_STATES,
};

const SIZES = [
  { width: 1280, height: 820 },
  { width: 920, height: 600 },
];

for (const [name, state] of Object.entries(STATES))
  for (const size of SIZES)
    test(`${name} holds every language's text at ${size.width}`, async ({ page }, info) => {
      test.slow();
      await seedExplainerDismissed(page);
      if (state.clock) await page.clock.setFixedTime(FIXTURE_NOW);
      await page.setViewportSize(size);
      await page.goto(fixtureUrl(state.scenario, "light", state.extra ?? ""));
      await page.locator("[data-testid=toolbar], [data-testid=lock-screen], [data-testid=onboarding-welcome]").first().waitFor();
      await state.go(page);
      await page.mouse.move(0, 0);
      const dir = process.env.DW_LANG_SHOTS && info.project.name === "webkit" ? join(process.env.DW_LANG_SHOTS, "window", name) : null;
      if (dir) mkdirSync(dir, { recursive: true });
      // There the status bar's voting item gives way so that the sync's text stays whole.
      await expectLanguagesFit(page, dir ? (lang) => page.screenshot({ path: join(dir, `${size.width}-${lang}.png`), animations: "disabled" }) : undefined, name.startsWith("home-voting-") ? /^(cut|out of its control): status-governance / : undefined);
    });
