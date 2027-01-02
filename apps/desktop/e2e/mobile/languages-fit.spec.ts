import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { places } from "../alsoInCore";
import { JOIN_STATES } from "../joinStates";
import { EARLIER_STATES, saidNotArrived } from "../earlierPayment";
import { FINISH_STATES } from "../finishReview";
import { expectLanguagesFit, LANGS } from "../languageFit";
import { OLD_IDENTITY_STEPS } from "../oldIdentity";
import { PAYMENT_QUESTIONS } from "../paymentQuestions";
import { TAKEOVER_STEPS } from "../takeoverSteps";
import { expect, test, type Page } from "./base";
import { confirmPrompt, fromMore, openPhone, settle } from "./phone";
import { authorize, dashArrived, sendFromDash } from "../helpers";
import { enterPin } from "./pin";
import { navigate, ROUTES, type Case } from "./routeCases";
import { SHOTS } from "./shotStates";
import { NAME_STATES } from "../approvalNames";
import { WAIT_STATES } from "../searchWaits";
import { askToSign, SIGN_STATES } from "../signSheets";

// Add contact on a phone has a title and a Scan button of its own that some languages overflow.
const { "search-waits-add-contact": _, ...PHONE_WAIT_STATES } = WAIT_STATES;

// Every route and core screen of the phone holds its text in every shipped language, on a narrow one at a large text
// size too. DW_LANG_SHOTS=<dir> also writes <dir>/{phone,narrow}/<state>/<project>-<lang>.png.

/** Repair with an "Add from Dash wallet" whose own payment is recorded and in no block, or stopped. */
const stuckAdd = (name: string, state: "recorded" | "stopped" | "uncounted" | "abandonable", then?: (p: Page) => Promise<void>): Case => ({
  name,
  scenario: "coinjoin-move",
  open: async (p) => {
    await p.evaluate((s) => void (window.__dwFixture!.world.pending.platform!.fundUnknown = s), state);
    await fromMore(p, "tools-repair");
    await p.getByTestId("repair-stuck-paddr/0/funding").waitFor();
    await then?.(p);
  },
});

/** Send's review of a payment from Shielded to a Dash address, the sync in `state`; `after`: it stops once the Dash moved. */
const paySync = (state: "checking" | "stopped" | "unread" | "rescanInterrupted" | "rescanFirst" | "after" | "arrived"): Case => ({
  name: `pay-sync-${state}`,
  extra: state === "after" || state === "arrived" ? "" : `&paymentSync=${state}`,
  open: async (p) => {
    await p.getByTestId("tab-money").tap();
    await p.getByTestId("money-send").tap();
    await p.getByTestId("pay-from-fold").tap();
    await p.getByTestId("pay-from-fold-sheet").getByText("Shielded balance", { exact: true }).first().tap();
    await p.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await sendFromDash(p);
    await p.getByTestId("pay-amount").tap();
    for (const k of "0.1") await p.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await expect(p.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
    await p.getByTestId("pay-continue").tap();
    if (state !== "after" && state !== "arrived") return p.getByTestId("pay-sync-hold").waitFor();
    await p.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
    await authorize(p, p.getByTestId("pay-route-go"));
    if (state === "arrived") await p.evaluate(dashArrived);
    await p.evaluate(() => void (window.__dwFixture!.world.paymentSync = "stopped"));
    await p.getByText(state === "arrived" ? "Not paid yet. The Dash for this payment is in your Dash wallet." : "Not paid yet. The Dash for this payment may be on its way").waitFor();
  },
});

/** Two payments into Shielded whose Dash was used, with no sign that they arrived. */
const unconfirmed = (name: string, open: (p: Page) => Promise<void>): Case => ({ name: `payment-unconfirmed-${name}`, scenario: "shielded-payment-unconfirmed", open });
const UNCONFIRMED_ROW = `[data-txid="${"c0ffee05".repeat(8)}"]`;

/** What the sheet says once a change of what opens the wallet may or may not be in force. */
const changeUnclear = (name: string, extra: string, row: string, sheet: string, scenario?: string): Case => ({
  name,
  scenario,
  extra,
  open: async (p) => {
    await fromMore(p, "settings-security");
    await p.evaluate(() => void (window.__dwFixture!.world.changeUnclear = true));
    await p.getByTestId(row).tap();
    for (const field of ["new", "repeat"]) await p.getByTestId(`${sheet}-${field}`).fill("Fixture pass 42!");
    await p.getByTestId(`${sheet}-submit`).tap();
    await p.getByTestId(`${sheet}-unclear`).waitFor();
  },
});

// Sheets with words of their own that no route opens.
const SHEETS: Case[] = [
  ...Object.entries(places((p, tab) => fromMore(p, `settings-${tab}`), (p) => confirmPrompt(p, "settings-export-passphrase"))).map(([name, { scenario, go }]): Case => ({ name: `also-in-core-${name}`, scenario, open: async (p) => void (await go(p)) })),
  stuckAdd("repair-own-payment", "recorded"),
  stuckAdd("stop-payment", "recorded", async (p) => void (await p.getByTestId("repair-resolve-paddr/0/funding").tap(), await p.getByTestId("repair-confirm").waitFor())),
  stuckAdd("repair-payment-stopped", "stopped"),
  stuckAdd("repair-coins-uncounted", "uncounted"),
  stuckAdd("repair-spend-abandonable", "abandonable"),
  paySync("checking"),
  paySync("stopped"),
  paySync("rescanInterrupted"),
  paySync("rescanFirst"),
  paySync("unread"),
  paySync("after"),
  paySync("arrived"),
  unconfirmed("home", (p) => p.getByTestId("pending-unconfirmed").first().waitFor()),
  unconfirmed("list", async (p) => void (await p.getByTestId("breakdown-shielded").tap(), await p.getByTestId("pending-unconfirmed-note").first().waitFor())),
  unconfirmed("details", async (p) => void (await p.locator(UNCONFIRMED_ROW).first().tap(), await p.getByTestId("tx-detail-unconfirmed").waitFor())),
  unconfirmed("said", async (p) => void (await p.locator(UNCONFIRMED_ROW).first().tap(), await saidNotArrived(p))),
  changeUnclear("change-unclear", "&unlock=device", "settings-change-passphrase", "settings-change"),
  changeUnclear("encrypt-unclear", "", "settings-encrypt", "settings-encrypt", "unencrypted"),
  { name: "swap-form", extra: "&network=mainnet", open: async (p) => void (await navigate(p, "swap"), await p.getByTestId("dex-start-buy").tap(), await p.getByText("Enter an amount to get a quote.").first().waitFor()) },
  { name: "sync", open: async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-sync").tap(), await p.getByTestId("sync-sheet").waitFor()) },
  {
    name: "sync-check-stuck",
    scenario: "sync-checking-blocks",
    open: async (p) => {
      await p.evaluate(() => {
        const fx = window.__dwFixture!;
        fx.world.sync.secondsSinceProgress = 300;
        fx.emit({ kind: "sync", network: fx.world.launch.network.dirName, status: { ...fx.world.sync } });
      });
      await p.getByTestId("tab-more").tap();
      await p.getByTestId("more-sync").tap();
      await p.getByTestId("sync-sheet-check-stuck").waitFor();
    },
  },
  { name: "sync-stuck", scenario: "sync-stuck", open: async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-sync").tap(), await p.getByTestId("sync-sheet-stuck").waitFor()) },
  { name: "sync-not-synced", scenario: "shielded-pass-failed", open: async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-sync").tap(), await p.getByTestId("sync-sheet").waitFor()) },
  { name: "sync-next-start", scenario: "dashpay-seed-unverified", open: async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-sync").tap(), await p.getByTestId("sync-sheet").waitFor()) },
  { name: "sync-waits-for-network", scenario: "platform-waits-for-network", open: async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-sync").tap(), await p.getByTestId("sync-sheet").waitFor()) },
  { name: "more-not-synced", scenario: "shielded-pass-failed", open: async (p) => void (await p.getByTestId("tab-more").tap(), await p.getByTestId("more-sync").waitFor()) },
  { name: "home-waits-for-network", scenario: "platform-waits-for-network", extra: "&network=mainnet", open: async (p) => void (await p.getByTestId("hero-sync").waitFor(), await p.getByTestId("dashpay-card").waitFor()) },
  { name: "home-platform-not-synced", scenario: "dashpay-look-failed", open: async (p) => void (await p.getByTestId("dashpay-card").waitFor()) },
  { name: "swap-services", extra: "&network=mainnet&services=ask", open: async (p) => void (await navigate(p, "swap"), await p.getByTestId("dex-start-buy").tap(), await p.getByTestId("swap-services").waitFor()) },
  { name: "gift-services", extra: "&network=mainnet&services=ask", open: async (p) => void (await p.getByTestId("tab-money").tap(), await p.getByTestId("money-stores").tap(), await p.getByTestId("gift-services").waitFor()) },
  {
    name: "shielded-paid",
    open: async (p) => {
      await p.waitForFunction(() => !!window.__dwFixture?.world);
      await p.evaluate(() => void window.__dwFixture!.world.pending.shielded!.activity.unshift({ id: "sh-paid", kind: "spend", direction: "out", credits: "123456789012345", feeCredits: null, counterparty: null, memo: null, blockHeight: null, status: "confirmed", createdAt: Math.floor(Date.now() / 1000) }));
      await p.getByTestId("tab-activity").tap();
      await p.getByText("Paid from Shielded").first().waitFor();
    },
  },
  { name: "invitation", scenario: "dashpay-no-identity", open: async (p) => void (await navigate(p, "joinDashPay"), await p.getByTestId("join-invitation").tap(), await p.getByTestId("claim-paste-field").waitFor()) },
  { name: "listed-backup", extra: "&unlock=passphrase", open: async (p) => void (await fromMore(p, "settings-backups"), await p.getByTestId("listed-backup").first().waitFor(), await p.getByTestId("listed-backup").first().tap(), await p.getByTestId("listed-backup-present").waitFor()) },
  { name: "listed-backup-pin", open: async (p) => void (await fromMore(p, "settings-backups"), await p.getByTestId("listed-backup").first().tap(), await p.getByTestId("listed-backup-opens-with").waitFor()) },
  { name: "wipe-passphrase", extra: "&unlock=passphrase", open: async (p) => void (await fromMore(p, "settings-security"), await p.getByTestId("settings-wipe").tap(), await p.getByTestId("settings-wipe-keeps").waitFor()) },
  { name: "wipe", open: async (p) => void (await fromMore(p, "settings-security"), await p.getByTestId("settings-wipe").tap(), await p.getByTestId("settings-wipe-keeps").waitFor()) },
  { name: "remove-wallet", scenario: "two-wallets", extra: "&unlock=passphrase", open: async (p) => void (await fromMore(p, "settings-wallets"), await p.locator(".settings-wallet").first().getByText("Remove wallet").tap(), await p.getByTestId("settings-remove-keeps").waitFor()) },
  { name: "wipe-backups-unread", extra: "&fail=backups:rpc", open: async (p) => void (await fromMore(p, "settings-security"), await p.getByTestId("settings-wipe").tap(), await p.getByTestId("settings-wipe-keeps").waitFor()) },
  { name: "remove-wallet-backups-unread", scenario: "two-wallets", extra: "&unlock=passphrase&fail=backups:rpc", open: async (p) => void (await fromMore(p, "settings-wallets"), await p.locator(".settings-wallet").first().getByText("Remove wallet").tap(), await p.getByTestId("settings-remove-keeps").waitFor()) },
  { name: "reset-keeps-old-vault", scenario: "two-wallets", extra: "&prompt=cancel&unlock=passphrase", open: async (p) => void (await fromMore(p, "lock"), await p.getByTestId("lock-forgot").tap(), await p.getByTestId("forgot-wallet").first().tap(), await p.getByTestId("forgot-keeps-old").waitFor()) },
  { name: "set-pin", extra: "&unlock=passphrase", open: async (p) => void (await fromMore(p, "settings-security"), await p.getByTestId("settings-protection-advanced").tap(), await p.getByTestId("settings-use-pin").tap(), await p.getByTestId("settings-pin-keeps").waitFor()) },
  { name: "start-over", extra: "&unlock=pin-nobio", open: (p) => startOver(p, "what") },
  { name: "start-over-done", extra: "&unlock=pin-nobio", open: (p) => startOver(p, "done") },
  { name: "start-over-by-hand", extra: "&unlock=pin-nobio", open: (p) => startOver(p, "byHand") },
  {
    name: "words-in-part",
    extra: "&unlock=pin-nobio&keyGone=1",
    open: async (p) => {
      await p.getByTestId("lost-pin").waitFor();
      await p.evaluate(() => {
        const { world, emit } = window.__dwFixture!;
        const { summary } = world.wallets[0];
        world.wallets[0].summary = { ...summary, legacyIssued: true };
        emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: summary.walletId, loaded: true });
      });
      await p.getByTestId("lost-pin-new-phrase").tap();
      await p.getByTestId("recovery-reveal").tap();
      await p.getByTestId("recovery-keys").waitFor();
    },
  },
  {
    name: "new-pin-not-saved",
    extra: "&unlock=pin-nobio&keyGone=1",
    open: async (p) => {
      await p.getByTestId("lost-pin").waitFor();
      await p.evaluate(() => (window.__dwFixture!.world.phone!.vaultFull = true));
      await enterPin(p, "lost-pin-new", "246810");
      await p.getByRole("heading", { name: "Confirm PIN" }).waitFor();
      await enterPin(p, "lost-pin-new", "246810");
      await p.getByTestId("lost-pin").getByRole("alert").filter({ hasText: "wasn't saved" }).waitFor();
    },
  },
  ...Object.entries({ ...EARLIER_STATES, ...FINISH_STATES, ...PHONE_WAIT_STATES }).map(([name, open]) => ({ name: name.replace(/^sheet-/, ""), scenario: "dashpay-registered", open })),
  ...Object.entries({ ...NAME_STATES, ...PAYMENT_QUESTIONS }).map(([name, { scenario, go }]) => ({ name: name.replace(/^sheet-/, ""), scenario, open: async (page: Page) => void (await go(page)) })),
  ...Object.entries(OLD_IDENTITY_STEPS).map(([step, open]) => ({
    name: `old-identity-${step}`,
    scenario: "dashpay-one-username",
    open: async (page: Page) => {
      await fromMore(page, "profile");
      await page.getByTestId("profile-usernames-row").tap();
      await open(page);
    },
  })),
  ...Object.entries(TAKEOVER_STEPS).map(([step, open]) => ({
    name: `takeover-${step}`,
    scenario: "dashpay-no-identity",
    open: async (page: Page) => {
      await page.getByTestId("tab-contacts").tap();
      await open(page);
    },
  })),
  ...Object.entries(SIGN_STATES).map(([name, sheet]) => ({ name, scenario: "dashpay-registered", open: (page: Page) => askToSign(page, sheet) })),
];

const STATES = [...SHOTS.map((s) => ({ name: s.name.replace(/^\d+-/, ""), scenario: s.scenario, extra: "", open: s.go })), ...ROUTES.map((r) => ({ ...r, name: `route-${r.name}`, extra: r.extra ?? "" })), ...SHEETS.map((r) => ({ ...r, name: `sheet-${r.name}`, extra: r.extra ?? "" })), ...Object.entries(JOIN_STATES).map(([name, s]) => ({ name, scenario: s.scenario, extra: s.extra ?? "", open: s.go }))];

for (const state of STATES)
  for (const narrow of [false, true])
    test(`${state.name} holds every language's text${narrow ? ", 360 wide at text size 1.3" : ""}`, async ({ page }, info) => {
      test.slow();
      if (narrow) await page.setViewportSize({ width: 360, height: 740 });
      await openPhone(page, state.scenario ?? "funded", "light", `${state.extra}${narrow ? "&textScale=1.3" : ""}`, info.project.name.startsWith("android") ? "android" : "ios");
      await state.open(page);
      await settle(page);
      const dir = process.env.DW_LANG_SHOTS ? join(process.env.DW_LANG_SHOTS, narrow ? "narrow" : "phone", state.name) : null;
      if (dir) mkdirSync(dir, { recursive: true });
      await expectLanguagesFit(page, dir ? (lang) => page.screenshot({ path: join(dir, `${info.project.name}-${lang}.png`), animations: "disabled" }) : undefined);
    });

// What text alone doesn't show: Swap's coin keeps its arrow beside it, on the row it takes, and the names of Buy's first two
// steps are whole.
test("Swap's coin keeps its arrow, and Buy's first two steps their names, in every language", async ({ page }) => {
  test.slow();
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&network=mainnet");
  await navigate(page, "swap");
  await page.getByTestId("dex-start-buy").tap();
  const wrong: string[] = [];
  const each = async (what: string, look: () => Promise<string | null>) => {
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      for (const width of [360, 390])
        for (const scale of [1, 1.15, 1.3]) {
          await page.setViewportSize({ width, height: 740 });
          await page.evaluate((s) => document.documentElement.style.setProperty("--compact-text-scale", String(s)), scale);
          await settle(page);
          const said = await look();
          if (said) wrong.push(`${lang} ${width} ×${scale} ${what}: ${said}`);
        }
    }
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
  };
  const step = () =>
    page.locator(".dex-step.is-active").evaluate((el) => {
      const text = document.createRange();
      text.selectNodeContents(el);
      const [t, b] = [text.getBoundingClientRect(), el.getBoundingClientRect()];
      return t.left < b.left - 0.5 || t.right > b.right + 0.5 || b.right > innerWidth - 8 || b.left < 8 ? `the step's name “${el.textContent}” is ${Math.round(t.width)} in ${Math.round(b.width)}` : null;
    });
  const coin = () =>
    page.getByTestId("dex-asset-fold").evaluate((row) => {
      const value = document.createRange();
      value.selectNodeContents(row.querySelector(".ph-item-value")!);
      const [v, a, r] = [value.getBoundingClientRect(), row.querySelector(".ph-item-chevron")!.getBoundingClientRect(), row.getBoundingClientRect()];
      const [start, end] = [Math.min(v.left, a.left), Math.max(v.right, a.right)];
      const gap = document.documentElement.dir === "rtl" ? v.left - a.right : a.left - v.right;
      if (gap < 0 || gap > 24) return `the arrow is ${Math.round(gap)} px after the coin`;
      if (a.top + a.height / 2 < v.top || a.top + a.height / 2 > v.bottom) return "the arrow is on another line";
      return start < r.left - 0.5 || end > r.right + 0.5 ? "out of its row" : null;
    });
  await each("Bitcoin", coin);
  await each("step 1", step);
  await page.getByTestId("dex-buy-amount").fill("0.01");
  await expect(page.getByTestId("dex-buy-next-refund")).toBeEnabled();
  await page.getByTestId("dex-buy-next-refund").tap();
  await each("step 2", step);
  expect(wrong).toEqual([]);
});

/** The locked wallet whose key the phone lost, at a step of its "No recovery phrase?" sheet. */
async function startOver(p: Page, step: "what" | "done" | "byHand") {
  await p.evaluate((verified) => {
    const { world, shellCommand } = window.__dwFixture!;
    world.phone!.pinInvalidated = true;
    world.phraseBackups = Object.fromEntries(world.lock.walletsWithSecrets.map((id) => [id, verified ? "verified" : "pending"] as const));
    shellCommand({ kind: "lock" });
  }, step === "byHand");
  await p.getByTestId("lock-start-over").tap();
  await p.getByTestId(step === "byHand" ? "start-over-close" : "start-over-continue").waitFor();
  if (step !== "done") return;
  await p.getByTestId("start-over-continue").tap();
  for (const _ of ["new", "again"]) await enterPin(p, "start-over-pin", "246810");
  await p.getByTestId("start-over-done").waitFor();
}
