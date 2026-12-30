import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { STATES as COINJOIN, pressStart, seedExplainerDismissed } from "./coinjoin";
import { CARDS, payFrom, payFromDashWallet, platformRunFails, privacyTip, shieldedRunFails } from "./dashpay";
import { openConnect, quoted } from "./connect";
import { contrast } from "./contrast";
import type { ConnectOutcome } from "../src/fixture/connect";
import { fileDialogAnswers, WIDE_PNG } from "./editProfile";
import { authorize, fixtureUrl, fontsReady, lockEnrolled, openTransfer, SCREENS, sendFromDash, SHELL_WIDTHS, show, THEMES, type Theme } from "./helpers";
import { openIdentities } from "./identities";
import { IDENTITY } from "../src/fixture/dashpay";
import { showSettingsView, type SettingsView } from "./settings";
import { showWalletView, type WalletView } from "./wallet";

// Visual baselines of the four gate screens, U-03's wallet screens, U-04's settings and U-05's Tools tabs in light and dark
// (Chromium). Opt-in with DW_VISUAL=1: pixels are only comparable inside the pinned Playwright image (scripts/e2e-docker.sh and the
// CI job's container), where fonts, Chromium and its software rasteriser are fixed.
test.skip(process.env.DW_VISUAL !== "1", "visual baselines run in the Playwright image only (DW_VISUAL=1)");
test.skip(({ browserName }) => browserName !== "chromium", "baselines are Chromium's");

for (const theme of THEMES) {
  for (const screen of SCREENS) {
    test(`visual ${screen} ${theme}`, async ({ page }) => {
      await show(page, screen, theme);
      await expect(page).toHaveScreenshot(`${theme}-${screen}.png`, { animations: "disabled", caret: "hide" });
      if (screen === "txDetail") {
        const copy = page.getByTestId("tx-detail-facts").getByRole("button", { name: "Copy address", exact: true });
        const icon = copy.locator(".copy-icon");
        await expect(icon).not.toHaveCSS("mask-image", "none");
        await expect(icon).toHaveCSS("background-color", await icon.evaluate((node) => getComputedStyle(node).color));
        expect(await contrast(icon, "mask")).toBeGreaterThanOrEqual(3);

        const normal = await copy.evaluate((node) => getComputedStyle(node).backgroundColor);
        await copy.hover();
        await expect(copy).not.toHaveCSS("background-color", normal);
        expect(await contrast(icon, "mask")).toBeGreaterThanOrEqual(3);

        await page.mouse.move(0, 0);
        await page.keyboard.press("Tab");
        await copy.focus();
        await expect(copy).toHaveCSS("outline-style", "solid");
        await expect(copy).toHaveCSS("outline-width", "2px");
        expect(await contrast(icon, "mask")).toBeGreaterThanOrEqual(3);

        await page.emulateMedia({ forcedColors: "active", colorScheme: "light" });
        const forcedForeground = await copy.evaluate((button) => getComputedStyle(button).color);
        await expect(icon).toHaveCSS("background-color", forcedForeground);
        expect(await contrast(icon, "mask")).toBeGreaterThanOrEqual(3);
      }
    });
  }
}

// U-02: onboarding, the lock screen's wait, Forgot passphrase and Show Recovery Phrase, on fixture
// phrases only. The verify step's positions and chips are drawn at random, so they are masked.
const ONBOARDING: Record<string, (page: Page) => Promise<void>> = {
  welcome: async (page) => {
    await page.getByTestId("onboarding-welcome").waitFor();
  },
  passphrase: async (page) => {
    await page.getByTestId("onboarding-create").click();
    await page.getByTestId("onboarding-passphrase-new").fill("Fixture pass 42!");
  },
  phrase: async (page) => {
    await page.getByTestId("onboarding-create").click();
    await page.getByTestId("onboarding-passphrase-new").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-repeat").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-submit").click();
    await page.getByTestId("onboarding-phrase-words").waitFor();
  },
  verify: async (page) => {
    await ONBOARDING.phrase(page);
    await page.getByTestId("onboarding-written-down").check();
    await page.getByTestId("onboarding-phrase-continue").click();
    await page.getByTestId("onboarding-verifyPhrase").waitFor();
  },
  restore: async (page) => {
    await page.getByTestId("onboarding-restore").click();
    await page.getByTestId("restore-input").fill("enjoy congxx lay");
    await page.getByTestId("restore-problem").waitFor();
  },
};

const LATER: Record<string, { scenario: string; go: (page: Page) => Promise<void> }> = {
  // 0.2 X1b: Receive on Platform open, Pay from Platform with its quote, and its confirm.
  "platform-receive": {
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("receive-qr").waitFor();
      await page.getByTestId("platform-receive-toggle").click();
      await page.getByTestId("platform-receive-qr").waitFor();
    },
  },
  "platform-pay": {
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
      await page.getByTestId("platform-send-intro").waitFor();
      await page.getByTestId("pay-amount").fill("0.01");
      await page.getByTestId("pay-fee-line").waitFor();
    },
  },
  "platform-pay-confirm": {
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
      await page.getByTestId("platform-send-intro").waitFor();
      await page.getByTestId("pay-amount").fill("0.01");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("platform-send-confirm").waitFor();
    },
  },
  "platform-fund": {
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "coreToPlatform");
      await page.getByTestId("transfer-amount").fill("0.5");
      await page.getByTestId("transfer-continue").click();
      await page.getByTestId("platform-fund-confirm").waitFor();
      await expect(page.getByTestId("platform-fund-confirm")).toContainText(/You’ll receive (about|at least)/);
    },
  },
  // Every sync the user waits on: the bar while Shielded's first scan runs, Sync progress then and
  // once synced, a failed pass, and Receive's Shielded tab with its address while syncing and locked.
  "status-shielded-syncing": { scenario: "shielded-syncing", go: (page) => expect(page.getByTestId("status-state")).toHaveText("Syncing Shielded…") },
  "status-shielded-incomplete": { scenario: "shielded-pass-failed", go: (page) => expect(page.getByTestId("status-state")).toHaveText("Shielded isn't synced yet") },
  "sync-items-syncing": {
    scenario: "shielded-syncing",
    go: async (page) => {
      await page.getByTestId("status-sync").click();
      await expect(page.getByTestId("sync-item-shielded")).toContainText("scanned");
    },
  },
  "sync-items-synced": {
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("status-sync").click();
      await expect(page.getByTestId("sync-item-shielded")).toContainText("Done");
    },
  },
  "status-platform-incomplete": { scenario: "platform-addresses-failed", go: (page) => expect(page.getByTestId("status-state")).toHaveText("Platform isn't synced yet") },
  "sync-items-failed": {
    scenario: "shielded-pass-failed",
    go: async (page) => {
      await page.getByTestId("status-sync").click();
      await expect(page.getByTestId("sync-item-shielded")).toContainText("Not synced yet");
    },
  },
  "sync-items-network": {
    scenario: "platform-waits-for-network",
    go: async (page) => {
      await page.getByTestId("status-sync").click();
      await expect(page.getByTestId("sync-item-platform")).toContainText("Waiting for the Dash network");
    },
  },
  "sync-items-unread": {
    scenario: "shielded-sync-unread",
    go: async (page) => {
      await page.getByTestId("status-sync").click();
      await expect(page.getByTestId("sync-item-shielded")).toContainText("Couldn't check this sync");
    },
  },
  "sync-items-watch-only": {
    scenario: "shielded-watch-only",
    go: async (page) => {
      await page.getByTestId("status-sync").click();
      await expect(page.getByTestId("sync-item-shielded")).toContainText("Not available in a watch-only wallet");
    },
  },
  "receive-shielded-watch-only": {
    scenario: "shielded-watch-only",
    go: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      await page.getByTestId("shielded-receive-watch-only").waitFor();
    },
  },
  "receive-shielded-syncing": {
    scenario: "shielded-syncing",
    go: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      await page.getByTestId("shielded-receive-scan").waitFor();
      await page.getByTestId("shielded-receive-address").waitFor();
    },
  },
  "receive-shielded-locked": {
    scenario: "shielded-locked",
    go: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      await page.getByTestId("shielded-receive-locked").waitFor();
    },
  },
  "receive-shielded-mixing-only": {
    scenario: "shielded-mixing-only",
    go: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      await page.getByTestId("shielded-receive-locked").waitFor();
    },
  },
  "transfer-shielded-mixing-only": {
    scenario: "shielded-mixing-only",
    go: async (page) => {
      await openTransfer(page, "coreToShielded");
      await page.getByTestId("transfer-unavailable").waitFor();
    },
  },
  "transfer-empty-amount": {
    scenario: "funded",
    go: (page) => openTransfer(page, "coreToShielded"),
  },
  "transfer-to-picker": {
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "coreToShielded");
      await page.getByTestId("transfer-to").click();
      await expect(page.getByTestId("transfer-picker")).toBeVisible();
    },
  },
  "lock-device": {
    scenario: "funded",
    go: async (page) => {
      await lockEnrolled(page);
      await page.getByTestId("lock-device").waitFor();
    },
  },
  "lock-wait": { scenario: "locked-throttled", go: (page) => page.getByTestId("lock-error").getByText("try again").waitFor() },
  // Auto lock while mixing: locked, and mixing goes on.
  "lock-mixing": { scenario: "coinjoin-locked-mixing", go: (page) => page.getByTestId("lock-mixing-continues").waitFor() },
  forgot: {
    scenario: "locked-two-wallets",
    go: async (page) => {
      await page.getByTestId("lock-forgot").click();
      await page.getByTestId("forgot-wallet").first().click();
      await page.getByTestId("forgot-consequences").waitFor();
    },
  },
  "recovery-phrase": {
    scenario: "funded",
    go: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "recoveryPhrase" }));
      await page.getByTestId("recovery-passphrase-field").fill("demo");
      await page.keyboard.press("Enter");
      await page.getByTestId("recovery-words").waitFor();
    },
  },
};

async function shoot(page: Page, name: string, theme: Theme) {
  await fontsReady(page);
  await expect(page).toHaveScreenshot(`${theme}-${name}.png`, {
    animations: "disabled",
    caret: "hide",
    mask: [page.locator(".verify-slots, .verify-chips, [data-testid=recovery-words]")],
  });
}

for (const theme of THEMES) {
  for (const [name, go] of Object.entries(ONBOARDING)) {
    test(`visual onboarding-${name} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("no-wallet", theme));
      await go(page);
      await shoot(page, `onboarding-${name}`, theme);
    });
  }
  for (const [name, { scenario, go }] of Object.entries(LATER)) {
    test(`visual ${name} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.locator("[data-testid=hero], [data-testid=lock-screen]").first().waitFor();
      await go(page);
      await shoot(page, name, theme);
    });
  }
}

const WALLET: WalletView[] = ["pay", "payConfirm", "payResult", "payResultFailed", "receive", "activityTable"];

for (const theme of THEMES) {
  for (const view of WALLET) {
    test(`visual ${view} ${theme}`, async ({ page }) => {
      await showWalletView(page, view, theme);
      if (view === "payConfirm") await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
      await expect(page).toHaveScreenshot(`${theme}-${view}.png`, { animations: "disabled", caret: "hide" });
    });
  }
}

// U-05: each Tools tab on the funded fixture; the console after a command, PSBT with one loaded.
const TOOLS: Record<string, (page: Page) => Promise<void>> = {
  information: (page) => page.getByTestId("tools-information").waitFor(),
  console: async (page) => {
    await page.getByTestId("console-line").fill("getblockcount");
    await page.getByTestId("console-run").click();
    await page.getByTestId("console-entry-reply").waitFor();
  },
  peers: (page) => page.getByTestId("peers-table").waitFor(),
  repair: (page) => page.getByTestId("tools-repair").waitFor(),
  addressBook: (page) => page.getByTestId("address-book-table").waitFor(),
  signVerify: (page) => page.getByTestId("tools-signVerify").waitFor(),
  psbt: async (page) => {
    await page.getByTestId("psbt-paste").fill(Buffer.from("psbt\xffunsigned", "latin1").toString("base64"));
    await page.getByTestId("psbt-load-text").click();
    await page.getByTestId("psbt-lines").waitFor();
  },
  coinSelection: (page) => page.getByTestId("coin-table").waitFor(),
};

for (const theme of THEMES) {
  for (const [tab, ready] of Object.entries(TOOLS)) {
    test(`visual tools-${tab} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("funded", theme));
      await page.getByTestId("toolbar").waitFor();
      await page.evaluate((t) => window.__dwFixture!.shellCommand({ kind: "tools", tab: t as never }), tab);
      await ready(page);
      await shoot(page, `tools-${tab}`, theme);
    });
  }
}

// MIX-SHIELD: Repair's card for a move into Shielded that may have been sent, alone, and its question.
for (const theme of THEMES) {
  test(`visual tools-repair-stuck-shield ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("coinjoin-move", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => {
      window.__dwFixture!.world.coinjoin.drainUnknown = "stuck";
      window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" });
    });
    const card = page.getByTestId("repair-stuck-shields");
    await card.waitFor();
    await card.scrollIntoViewIfNeeded();
    await fontsReady(page);
    await expect(card).toHaveScreenshot(`${theme}-tools-repair-stuck-shield.png`, { animations: "disabled", caret: "hide" });
    await page.getByTestId("repair-resolve-shield/0/funding").click();
    const sheet = page.getByTestId("repair-confirm");
    await sheet.waitFor();
    await fontsReady(page);
    await expect(sheet).toHaveScreenshot(`${theme}-tools-repair-stuck-shield-confirm.png`, { animations: "disabled", caret: "hide" });
  });

  // A shield from the main balance: Repair sends every spendable coin of it.
  test(`visual tools-repair-stuck-shield-plain ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("coinjoin-move", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => {
      window.__dwFixture!.world.pending.shielded!.shieldUnknown = true;
      window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" });
    });
    const card = page.getByTestId("repair-stuck-shields");
    await card.waitFor();
    await card.scrollIntoViewIfNeeded();
    await fontsReady(page);
    await expect(card).toHaveScreenshot(`${theme}-tools-repair-stuck-shield-plain.png`, { animations: "disabled", caret: "hide" });
    await page.getByTestId("repair-resolve-shield/1/funding").click();
    const sheet = page.getByTestId("repair-confirm");
    await sheet.waitFor();
    await fontsReady(page);
    await expect(sheet).toHaveScreenshot(`${theme}-tools-repair-stuck-shield-plain-confirm.png`, { animations: "disabled", caret: "hide" });
  });
}

// DP6-03: Information's DashPay card alone (the tab's own shot ends above it), running on SPV
// quorum keys and in the degraded mode.
for (const theme of THEMES) {
  for (const scenario of ["dashpay-info-spv", "dashpay-info-degraded"]) {
    test(`visual tools-dashpay-card ${scenario} ${theme}`, async ({ page }) => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("toolbar").waitFor();
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "information" }));
      const card = page.getByTestId("information-dashpay");
      await expect(card.getByTestId("information-dashpay-rows")).toBeVisible();
      await card.scrollIntoViewIfNeeded();
      await fontsReady(page);
      await expect(card).toHaveScreenshot(`${theme}-tools-dashpay-card-${scenario}.png`, { animations: "disabled", caret: "hide" });
    });
  }
}

// MP-01: Home with prices on Mainnet (fresh, stale, unavailable, the one-time disclosure),
// Settings ▸ General's Local currency card with its picker, Activity's rows and table with their
// values, and the transaction detail with its price stamp and value now.
const FIAT_HOME = ["fiat", "fiat-stale", "fiat-unavailable", "fiat-disclosure"];

for (const theme of THEMES) {
  for (const scenario of FIAT_HOME) {
    test(`visual home-${scenario} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("hero").waitFor();
      await page.locator("[data-testid=hero-fiat-row], [data-testid=rates-consent-card]").first().waitFor();
      await shoot(page, `home-${scenario}`, theme);
    });
  }
  test(`visual settings-currency ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("fiat", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    const card = page.getByTestId("settings-currency");
    await card.getByTestId("settings-currency-USD").waitFor();
    await card.scrollIntoViewIfNeeded();
    await fontsReady(page);
    await expect(card).toHaveScreenshot(`${theme}-settings-currency.png`, { animations: "disabled", caret: "hide" });
  });
  for (const mode of ["list", "table"] as const) {
    test(`visual activity-fiat-${mode} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("fiat", theme));
      await page.getByTestId("hero").waitFor();
      await page.getByTestId("sidebar-activity").click();
      await page.getByTestId(`tx-mode-${mode}`).click();
      await page.locator(mode === "table" ? "[data-testid=tx-table-value]" : ".tx-row-fiat").first().waitFor();
      await page.mouse.move(0, 0);
      await shoot(page, `activity-fiat-${mode}`, theme);
    });
  }
  // Pay to an address with 10.00 typed in USD, its Confirm with the values, and a Receive request in USD.
  for (const view of ["pay-fiat", "pay-confirm-fiat", "receive-fiat"] as const) {
    test(`visual ${view} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("fiat", theme));
      await page.getByTestId("hero").waitFor();
      const where = view === "receive-fiat" ? "request" : "pay";
      if (where === "pay") {
        await page.getByTestId("sidebar-pay").click();
        await page.getByTestId("pay-address").fill("XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd");
        if (view === "pay-confirm-fiat") await sendFromDash(page);
      } else {
        await page.getByTestId("sidebar-receive").click();
      }
      await page.getByTestId(`${where}-amount-toggle`).click();
      await page.getByTestId(`${where}-amount`).fill(where === "pay" ? "10.00" : "25.50");
      await page.getByTestId(`${where}-amount-other`).waitFor();
      if (view === "pay-confirm-fiat") {
        await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
        await page.getByTestId("pay-continue").click();
        await page.getByTestId("pay-confirm-passphrase").waitFor();
        await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
      } else if (where === "pay") {
        await page.getByTestId("pay-fee-line").waitFor();
      } else {
        await page.getByTestId("request-create").and(page.locator(":enabled")).waitFor();
      }
      await page.mouse.move(0, 0);
      await shoot(page, view, theme);
    });
  }
  // Receive's stored requests with their value now.
  test(`visual receive-requests-fiat ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("fiat", theme));
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("request-label").fill("Dinner");
    await page.getByTestId("request-amount").fill("1.5");
    await page.getByTestId("request-create").and(page.locator(":enabled")).waitFor();
    await page.getByTestId("request-create").click();
    await page.getByTestId("request-sheet").waitFor();
    await page.keyboard.press("Escape");
    await page.getByTestId("request-sheet").waitFor({ state: "detached" });
    await page.locator("[data-testid^=request-fiat-]").first().waitFor();
    // The form resets once the sheet closes and focus comes back: wait for the reset form to settle
    // (empty fields, and Create request enabled again once the amount check catches up), then blur,
    // so the shot has no focus ring.
    await expect(page.getByTestId("request-label")).toHaveValue("");
    await expect(page.getByTestId("request-amount")).toHaveValue("");
    await expect(page.getByTestId("request-create")).toBeEnabled();
    await page.evaluate(() => new Promise(requestAnimationFrame));
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    await page.mouse.move(0, 0);
    await shoot(page, "receive-requests-fiat", theme);
  });
  test(`visual tx-detail-fiat ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("fiat", theme));
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("sidebar-activity").click();
    await page.locator(".tx-row").first().click();
    await page.getByTestId("tx-detail-fiat-then").waitFor();
    await page.getByTestId("tx-detail-value-now").waitFor();
    await shoot(page, "tx-detail-fiat", theme);
  });
}

const SETTINGS: SettingsView[] = ["general", "security", "wallets", "backups", "advanced", "about", "exportSheet"];

/** Advanced's cards are in and its page is at the top. Identities lands after a click has scrolled
 * Export into view, so the page behind the export sheet would otherwise rest at a different place each run. */
async function settleAdvanced(page: Page) {
  await page.getByTestId("identities-none").waitFor();
  await page.getByTestId("settings-experimental-reset").waitFor();
  const scroller = page.locator("main.page");
  await scroller.evaluate((el) => el.scrollTo(0, 0));
  await expect
    .poll(() => scroller.evaluate((el) => new Promise<number>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(el.scrollTop))))))
    .toBe(0);
}

for (const theme of THEMES) {
  for (const view of SETTINGS) {
    test(`visual settings-${view} ${theme}`, async ({ page }) => {
      await showSettingsView(page, view, theme);
      if (view === "advanced" || view === "exportSheet") await settleAdvanced(page);
      await expect(page).toHaveScreenshot(`${theme}-settings-${view}.png`, { animations: "disabled", caret: "hide" });
    });
  }
}

// DP6-01: Settings ▸ Advanced ▸ Identities: the list (L4), an identity's keys and a found identity.
const IDENTITIES: Record<string, (page: Page) => Promise<void>> = {
  list: async () => {},
  detail: async (page) => {
    await page.locator(`[data-testid=identity-row][data-identity="${IDENTITY.alice}"]`).getByTestId("identity-keys").click();
    await page.getByTestId("identity-detail-keys").waitFor();
  },
  found: async (page) => {
    await page.getByTestId("identities-look-up").click();
    await page.getByTestId("identity-find-field").fill("bob");
    await page.getByTestId("identity-find-submit").click();
    await page.getByTestId("identity-found-keys").waitFor();
  },
};

for (const theme of THEMES) {
  for (const [view, go] of Object.entries(IDENTITIES)) {
    test(`visual identities-${view} ${theme}`, async ({ page }) => {
      await openIdentities(page, "dashpay-identities", theme);
      await page.getByTestId("identity-row").first().waitFor();
      await page.getByTestId("connected-apps-empty").waitFor();
      await go(page);
      await page.mouse.move(0, 0);
      await shoot(page, `identities-${view}`, theme);
    });
  }
}

// DP2-07: Contacts with Hidden open and a contact selected.
for (const theme of THEMES) {
  test(`visual contacts ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("contacts-group-hidden").getByRole("button").click();
    await page.getByTestId("contact-row").filter({ hasText: "Carol" }).click();
    await page.getByTestId("contact-detail").waitFor();
    // DP2-09's pane, read in full: the private details and the (empty) activity.
    await page.getByTestId("contact-private").waitFor();
    await page.getByTestId("contact-activity-empty").waitFor();
    // No row under the pointer.
    await page.mouse.move(0, 0);
    await shoot(page, "contacts", theme);
  });
}

// The Contacts search when no contact matches: others on DashPay as the result, across the page,
// with their pictures; and the one card when no one matches anywhere.
for (const theme of THEMES) {
  test(`visual contacts-search-network ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-avatars", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
    await page.getByTestId("contacts-search").locator("input").fill("234");
    await expect(page.getByTestId("network-row")).toHaveCount(3);
    await page.getByTestId("network-row").nth(1).waitFor();
    await page.getByTestId("contacts-no-saved-match").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "contacts-search-network", theme);
  });

  test(`visual contacts-search-none ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
    await page.getByTestId("contacts-search").locator("input").fill("zzz");
    await page.getByTestId("contacts-no-match").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "contacts-search-none", theme);
  });
}

// DP1-08: every Home card state and identity chip (element shots), the Join DashPay page's
// readiness states, the voting info and the FAQ.
const SHOT = { animations: "disabled", caret: "hide" } as const;

const JOIN: Record<string, { scenario: string; ready: string }> = {
  joined: { scenario: "dashpay-registered", ready: "join-share" },
  join: { scenario: "dashpay-no-identity", ready: "join-create" },
  // C-funding F16: no balance can pay.
  "join-shortfall": { scenario: "empty-activity", ready: "join-shortfall" },
  "join-waiting": { scenario: "dashpay-waiting-for-sync", ready: "join-waiting" },
  "join-watch-only": { scenario: "dashpay-watch-only", ready: "join-watch-only" },
  "join-voting": { scenario: "dashpay-contest-pending", ready: "dashpay-card" },
  // DP1-09 D4 reversed: the voting card's instant username.
  "join-voting-instant": { scenario: "dashpay-contest-no-temporary", ready: "dashpay-card-secondary" },
  "join-voting-instant-short": { scenario: "dashpay-contest-instant-short", ready: "dashpay-card-secondary" },
  "join-voting-instant-ok": { scenario: "dashpay-instant-ok", ready: "dashpay-card" },
  "join-voting-instant-failed": { scenario: "dashpay-instant-failed", ready: "dashpay-card-secondary" },
};

/** Step 1 for the contested "alice", then its instant offer (DP1-09 D4 reversed). */
async function instantOffered(page: Page) {
  await page.getByTestId("join-create").click();
  await payFromDashWallet(page);
  await page.getByTestId("registration-name-field").fill("alice");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  await page.getByTestId("instant-offer").waitFor();
}

/** The instant form, its suggestion checked. */
async function instantForm(page: Page) {
  await instantOffered(page);
  await page.getByTestId("instant-offer-create").click();
  await expect(page.getByTestId("registration-instant-check")).toHaveText("Username available");
}

// DP1-09: the registration wizard's two steps and a registration's screens on the Join page.
const REGISTRATION: Record<string, { scenario: string; reach: (page: Page) => Promise<unknown> }> = {
  // D4 reversed: the instant username's offer, its form with each check, and Confirm with it.
  "instant-offer": { scenario: "dashpay-no-identity", reach: instantOffered },
  "instant-form": { scenario: "dashpay-no-identity", reach: instantForm },
  "instant-form-contested": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await instantForm(page);
      await page.getByTestId("registration-instant-field").fill("alicia");
      await expect(page.getByTestId("registration-instant-check")).toHaveAttribute("data-kind", "contested");
    },
  },
  "instant-form-rules": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await instantForm(page);
      await page.getByTestId("registration-instant-field").fill("a-");
      await expect(page.getByTestId("registration-instant-check")).toHaveAttribute("data-kind", "rules");
    },
  },
  "instant-form-taken": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await instantForm(page);
      await page.getByTestId("registration-instant-field").fill("alice3");
      await expect(page.getByTestId("registration-instant-check")).toHaveText("Username taken");
    },
  },
  "confirm-instant": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await instantForm(page);
      await page.getByTestId("registration-next").click();
      await page.getByTestId("registration-fee").waitFor();
      // Confirm & pay appears where Next was pressed: not under the pointer.
      await page.mouse.move(0, 0);
    },
  },
  "voting-instant": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await instantForm(page);
      await page.getByTestId("registration-next").click();
      await authorize(page, page.getByTestId("registration-pay"));
      await page.evaluate(() => {
        const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
        while (window.__dwFixture!.advanceRegistration(d));
      });
      await expect(page.getByTestId("registration-lines")).toContainText("Until then, friends can find you as");
    },
  },
  "voting-instant-failed": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.evaluate(() => (window.__dwFixture!.world.dashpay.temporaryRefused = true));
      await instantForm(page);
      await page.getByTestId("registration-next").click();
      await authorize(page, page.getByTestId("registration-pay"));
      await page.evaluate(() => {
        const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
        while (window.__dwFixture!.advanceRegistration(d));
      });
      await page.getByTestId("registration-instantRetry").waitFor();
    },
  },
  // C-funding F19: "Make your username private", Shielded first; Platform behind Advanced, opened.
  "pay-with": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await expect(page.getByTestId("pay-with-shielded-note")).toBeVisible();
      await expect(page.getByTestId("pay-with-core-balance")).toBeVisible();
      await page.getByTestId("privacy-advanced").click();
      await expect(page.getByTestId("pay-with-platform-balance")).toBeVisible();
      await page.mouse.move(0, 0);
    },
  },
  // Dash wallet short of the cost: its reason and the ready Shielded source selected.
  "pay-with-short": {
    scenario: "empty",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await expect(page.getByTestId("pay-with-core-reason")).toBeVisible();
      await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
      await expect(page.getByTestId("registration-next")).toBeEnabled();
    },
  },
  // C-funding F16: the tip cards that replace the sources while Shielded cannot pay.
  "privacy-nothing": { scenario: "dashpay-no-identity", reach: (page) => privacyTip(page, { balance: "0", notes: undefined }, "nothing") },
  "privacy-partly": { scenario: "dashpay-no-identity", reach: (page) => privacyTip(page, { balance: "1000000000", notes: undefined }, "partly") },
  "privacy-resting": { scenario: "dashpay-no-identity", reach: (page) => privacyTip(page, { restingUntil: 1_900_000_000 }, "resting") },
  "privacy-pool": { scenario: "dashpay-no-identity", reach: (page) => privacyTip(page, { poolNotes: 120 }, "pool") },
  // On mainnet Shielded and the Dash wallet pay for a username; Platform is off (flag platform_registration).
  "privacy-mainnet": {
    scenario: "dashpay-no-identity-mainnet",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await expect(page.getByTestId("pay-with-core-balance")).toBeVisible();
      await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
      await expect(page.getByTestId("privacy-advanced")).toHaveCount(0);
      await page.mouse.move(0, 0);
    },
  },
  name: {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await page.getByTestId("registration-name-field").fill("alice");
      await expect(page.getByTestId("registration-availability")).toHaveText(/Fee: about/);
    },
  },
  confirm: {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.getByTestId("registration-next").click();
      await page.getByTestId("registration-fee").waitFor();
    },
  },
  // C-funding F20: Confirm paid from the Shielded balance.
  "confirm-shielded": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFrom(page, "shielded");
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.getByTestId("registration-next").click();
      await page.getByTestId("registration-fee").waitFor();
    },
  },
  // C-funding F9: Confirm paid from the Platform balance.
  "confirm-platform": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFrom(page, "platform");
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.getByTestId("registration-next").click();
      await page.getByTestId("registration-fee").waitFor();
    },
  },
  progress: { scenario: "dashpay-registering", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=progress]").waitFor() },
  paused: { scenario: "dashpay-registration-paused", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=paused]").waitFor() },
  retry: { scenario: "dashpay-registering-paused", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=retry]").waitFor() },
  held: { scenario: "dashpay-registering-held", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=held]").waitFor() },
  "shielded-recheck": { scenario: "dashpay-registering-shielded-recheck", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=paused]").waitFor() },
  repair: { scenario: "dashpay-registration-needs-finish", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=repair]").waitFor() },
  stopped: { scenario: "dashpay-registration-stopped", reach: (page) => page.locator("[data-testid=registration-screen][data-kind=stopped]").waitFor() },
  refunded: { scenario: "dashpay-no-identity", reach: (page) => platformRunFails(page, "alice-77", "paidFailure") },
  "shielded-consumed": { scenario: "dashpay-no-identity", reach: (page) => shieldedRunFails(page, "alice-77", "consumed") },
  "shielded-elsewhere": { scenario: "dashpay-no-identity", reach: (page) => shieldedRunFails(page, "alice-77", "elsewhere") },
  "shielded-not-found": { scenario: "dashpay-no-identity", reach: (page) => shieldedRunFails(page, "alice-77", "notFound") },
  "start-not-found": {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.evaluate(() => (window.__dwFixture!.world.dashpay.elsewhere = "notFound"));
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.getByTestId("registration-next").click();
      await authorize(page, page.getByTestId("registration-pay"));
      await page.getByTestId("registration-error").waitFor();
      await page.mouse.move(0, 0);
    },
  },
  "quote-changed": { scenario: "dashpay-no-identity", reach: (page) => platformRunFails(page, "alice-77", "replanRefused") },
  // PRODUCT #4: the welcome, after a new username's run to its end.
  welcome: {
    scenario: "dashpay-no-identity",
    reach: async (page) => {
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.getByTestId("registration-next").click();
      await authorize(page, page.getByTestId("registration-pay"));
      await page.evaluate(() => {
        const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
        while (window.__dwFixture!.advanceRegistration(d));
      });
      await page.locator("[data-testid=registration-screen][data-kind=done]").waitFor();
      // No step under the pointer.
      await page.mouse.move(0, 0);
    },
  },
};

async function openJoin(page: Page, scenario: string, theme: Theme) {
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
}

for (const theme of THEMES) {
  for (const [state, { scenario, extra }] of Object.entries(CARDS)) {
    test(`visual dashpay-card-${state} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme, extra));
      const card = page.getByTestId("dashpay-card");
      await card.waitFor();
      await fontsReady(page);
      await expect(card).toHaveScreenshot(`${theme}-dashpay-card-${state}.png`, SHOT);
    });
  }
  test(`visual wallet-switcher-closed ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-two-wallets", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const w = f.world;
      const thirdId = "c3".repeat(32);
      w.wallets[0].summary = { ...w.wallets[0].summary, name: "Wallet 1", customName: null };
      w.wallets[1].summary = { ...w.wallets[1].summary, name: "Savings" };
      w.wallets.push({
        ...w.wallets[1],
        summary: { ...w.wallets[1].summary, walletId: thirdId, name: "Wallet 3", customName: null },
      });
      w.dashpayOf = {
        ...(w.dashpayOf ?? {}),
        [thirdId]: { ...w.dashpay, status: { kind: "noIdentity", reason: null }, identities: [], contacts: [], journal: [] },
      };
      f.emit({ kind: "walletCreated", network: "testnet", walletId: thirdId });
    });
    const picker = page.getByTestId("toolbar-wallet-picker");
    await expect(picker).toContainText("alice.dash");
    await fontsReady(page);
    await expect(page.getByTestId("toolbar")).toHaveScreenshot(`${theme}-wallet-switcher-closed.png`, SHOT);
  });
  test(`visual wallet-switcher-open ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-two-wallets", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const w = f.world;
      const thirdId = "c3".repeat(32);
      w.wallets[0].summary = { ...w.wallets[0].summary, name: "Wallet 1", customName: null };
      w.wallets[1].summary = { ...w.wallets[1].summary, name: "Savings" };
      w.wallets.push({
        ...w.wallets[1],
        summary: { ...w.wallets[1].summary, walletId: thirdId, name: "Wallet 3", customName: null },
      });
      w.dashpayOf = {
        ...(w.dashpayOf ?? {}),
        [thirdId]: { ...w.dashpay, status: { kind: "noIdentity", reason: null }, identities: [], contacts: [], journal: [] },
      };
      f.emit({ kind: "walletCreated", network: "testnet", walletId: thirdId });
    });
    const picker = page.getByTestId("toolbar-wallet-picker");
    await expect(picker).toContainText("alice.dash");
    // Home's total behind the menu, not its loading skeleton.
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("page-home").locator(".hero-skeleton")).toHaveCount(0);
    await picker.click();
    await page.getByTestId("toolbar-wallet-menu").waitFor();
    await fontsReady(page);
    await expect(page).toHaveScreenshot(`${theme}-wallet-switcher-open.png`, { ...SHOT, clip: { x: 0, y: 0, width: 1000, height: 340 } });
  });
  for (const [name, { scenario, ready }] of Object.entries(JOIN)) {
    test(`visual dashpay-${name} ${theme}`, async ({ page }) => {
      await openJoin(page, scenario, theme);
      if (name === "joined") await expect(page.getByTestId(ready)).toBeEnabled();
      else await page.getByTestId(ready).waitFor();
      await shoot(page, `dashpay-${name}`, theme);
    });
  }
  test(`visual dashpay-voting-info ${theme}`, async ({ page }) => {
    await openJoin(page, "dashpay-contest-pending", theme);
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("dashpay-card-action").click();
    await page.getByTestId("voting-info").waitFor();
    await shoot(page, "dashpay-voting-info", theme);
  });
  test(`visual dashpay-faq ${theme}`, async ({ page }) => {
    await openJoin(page, "dashpay-no-identity", theme);
    await page.getByTestId("join-faq").click();
    await page.getByTestId("dashpay-faq-item").first().locator("summary").click();
    // No question under the pointer.
    await page.mouse.move(0, 0);
    await shoot(page, "dashpay-faq", theme);
  });
  for (const [name, { scenario, reach }] of Object.entries(REGISTRATION)) {
    test(`visual dashpay-registration-${name} ${theme}`, async ({ page }) => {
      await openJoin(page, scenario, theme);
      await reach(page);
      await shoot(page, `dashpay-registration-${name}`, theme);
    });
  }
}

// DP5-03: the claim screen (the inviter's card; already claimed) and the claim's step 2 with the request's recipient,
// each opened from the launch's "Links you opened".
const CLAIM: Record<string, { scenario: string; reach: (page: Page) => Promise<unknown> }> = {
  invited: { scenario: "invitation-valid", reach: (page) => page.getByTestId("claim-inviter").waitFor() },
  claimed: { scenario: "invitation-claimed", reach: (page) => page.locator("[data-testid=claim][data-state=claimed]").waitFor() },
  confirm: {
    scenario: "invitation-valid",
    reach: async (page) => {
      await page.getByTestId("claim-accept").click();
      await page.getByTestId("registration-name-field").fill("carol-77");
      await expect(page.getByTestId("registration-next")).toBeEnabled();
      await page.getByTestId("registration-next").click();
      await page.getByTestId("claim-recipient-text").waitFor();
    },
  },
};

for (const theme of THEMES) {
  for (const [name, { scenario, reach }] of Object.entries(CLAIM)) {
    test(`visual dashpay-claim-${name} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      const sheet = page.getByTestId("saved-links");
      await sheet.getByTestId("saved-link").filter({ hasText: "DashPay invitation" }).getByTestId("saved-link-open").click();
      await expect(sheet).toHaveCount(0);
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `dashpay-claim-${name}`, theme);
    });
  }
}

// DP2-08: Add Contact with a search hit's card (Send), and My QR.
for (const theme of THEMES) {
  test(`visual add-contact ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("contacts-add").click();
    await page.getByRole("searchbox", { name: "Search username" }).fill("ma");
    await page.getByTestId("add-contact-hit").filter({ hasText: "Marta" }).click();
    await page.getByTestId("add-contact-send").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "add-contact", theme);
  });

  test(`visual add-contact-my-qr ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("contacts-add").click();
    await page.getByTestId("add-contact-tabs-myQr").click();
    await page.getByTestId("add-contact-qr").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "add-contact-my-qr", theme);
  });
}

// DP2-09: the bell's popover over Home, and the Notifications page.
for (const theme of THEMES) {
  test(`visual bell ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("hero").waitFor();
    // DP3-07: Home's frequent strip lands after the hero; the popover covers part of it.
    await page.getByTestId("home-frequent").waitFor();
    await page.getByTestId("toolbar-bell").click();
    await page.getByTestId("bell-new").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "bell", theme);
  });

  test(`visual notifications ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "notifications" }));
    await page.getByTestId("notifications-earlier").waitFor();
    await shoot(page, "notifications", theme);
  });
}

// DP3-06: Pay ▸ To a contact: the chooser (frequent strip and picker), the form with a payee, and
// "Accept and pay"'s confirm sheet for a contact request.
async function openPayContact(page: Page, theme: Theme) {
  await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().waitFor();
  await page.getByTestId("pay-picker-contacts").waitFor();
}

async function payContactForm(page: Page, name: string) {
  await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) }).click();
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
}

for (const theme of THEMES) {
  test(`visual pay-contact ${theme}`, async ({ page }) => {
    await openPayContact(page, theme);
    await page.mouse.move(0, 0);
    await shoot(page, "pay-contact", theme);
  });

  test(`visual pay-contact-form ${theme}`, async ({ page }) => {
    await openPayContact(page, theme);
    await payContactForm(page, "Bob Builder");
    await page.mouse.move(0, 0);
    await shoot(page, "pay-contact-form", theme);
  });

  // Send to a username who publishes a payment address: the contact's form, the address never shown.
  test(`visual pay-username ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill("dashpay://user?id=MALLoRyCRFtBn7r9fqD4ZcVaxu3Rx1oEkJ38EN6Hbnm&username=mallory");
    await page.getByTestId("pay-recipient-note").waitFor();
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "pay-username", theme);
  });

  // They publish a Shielded address only and this wallet's Shielded balance is empty: the Dash wallet pays it.
  test(`visual pay-username-dash-wallet ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    const statusReads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_status").length);
    const before = await statusReads();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const id = "MALLoRyCRFtBn7r9fqD4ZcVaxu3Rx1oEkJ38EN6Hbnm";
      f.world.dashpay.tips![id] = { ...f.world.dashpay.tips![id], core: null, platform: null };
      f.world.pending.shielded!.balance = "0";
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    // Send opens once the emptied Shielded balance has been read, so its tile never shows the balance it had.
    await expect.poll(statusReads).toBeGreaterThan(before);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill("dashpay://user?id=MALLoRyCRFtBn7r9fqD4ZcVaxu3Rx1oEkJ38EN6Hbnm&username=mallory");
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-from-shielded-balance")).toHaveText("0.00 tDASH");
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "pay-username-dash-wallet", theme);
  });

  test(`visual pay-contact-accept ${theme}`, async ({ page }) => {
    await openPayContact(page, theme);
    await payContactForm(page, "Grace Hopper");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").waitFor();
    await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
    await shoot(page, "pay-contact-accept", theme);
  });
}

// DP3-07: Home with the frequent strip and contact rows, Activity's list with them, and the
// detail naming the contact (View contact), on `dashpay-history-contacts`.
async function openHistoryContacts(page: Page, theme: Theme) {
  await page.goto(fixtureUrl("dashpay-history-contacts", theme));
  await page.getByTestId("home-frequent-chip").first().waitFor();
}

for (const theme of THEMES) {
  test(`visual home-contacts ${theme}`, async ({ page }) => {
    await openHistoryContacts(page, theme);
    await page.mouse.move(0, 0);
    await shoot(page, "home-contacts", theme);
  });

  test(`visual activity-contacts ${theme}`, async ({ page }) => {
    await openHistoryContacts(page, theme);
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "activity-contacts", theme);
  });

  test(`visual tx-detail-contact ${theme}`, async ({ page }) => {
    await openHistoryContacts(page, theme);
    await page.locator(".tx-row").filter({ hasText: "Coffee refund" }).click();
    await page.getByTestId("tx-detail-view-contact").waitFor();
    await shoot(page, "tx-detail-contact", theme);
  });
}

// U-06: the CoinJoin Home card in each state it shows, the page (disabled, off, mixing, paused, locked) and
// Settings ▸ CoinJoin.
const COINJOIN_PAGES = ["disabled", "off", "mixing", "paused", "locked"] as const;

/** The CoinJoin page's move card, where it shows, knows whether Shielded is offered. */
const moveCardSettled = (page: Page) => page.waitForFunction(() => document.querySelector("[data-testid=coinjoin-move][data-shielded=loading]") === null);

for (const theme of THEMES) {
  for (const [state, { scenario, start, home }] of Object.entries(COINJOIN)) {
    if (!home) continue;
    test(`visual coinjoin-card-${state} ${theme}`, async ({ page }) => {
      if (start) await seedExplainerDismissed(page);
      await page.goto(fixtureUrl(scenario, theme));
      if (start) {
        await page.getByTestId("toolbar").waitFor();
        await pressStart(page);
      }
      const card = page.getByTestId("coinjoin-card");
      await card.waitFor();
      await fontsReady(page);
      await expect(card).toHaveScreenshot(`${theme}-coinjoin-card-${state}.png`, SHOT);
    });
  }
  for (const state of COINJOIN_PAGES) {
    test(`visual coinjoin-page-${state} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(COINJOIN[state].scenario, theme));
      await page.getByTestId("toolbar").waitFor();
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
      await page.locator(`[data-testid=coinjoin-status][data-state=${state}]`).waitFor();
      if (state !== "disabled") await page.getByTestId("coinjoin-levels").locator("fieldset").waitFor();
      await moveCardSettled(page);
      // Below the status bar otherwise: the move card's buttons in view.
      if (state === "mixing" || state === "paused") await page.getByTestId("coinjoin-move").scrollIntoViewIfNeeded();
      await shoot(page, `coinjoin-page-${state}`, theme);
    });
  }
  // "Move mixed coins" (IOS-057): the plan, the refusal while mixing, a partial outcome;
  // into Shielded, the quote and the consolidation round.
  for (const [name, scenario, button, ready] of [
    ["move-mixed-confirm", "coinjoin-move", "coinjoin-move-open", "[data-testid=move-mixed-body][data-step=confirm]"],
    ["move-mixed-mixing", "coinjoin-move-mixing", "coinjoin-move-open", "[data-testid=move-mixed-body][data-step=mixing]"],
    ["move-mixed-shield", "coinjoin-move", "coinjoin-move-shield", "[data-testid=move-mixed-body][data-step=confirm]"],
    ["move-mixed-combine", "coinjoin-move-many", "coinjoin-move-shield", "[data-testid=move-mixed-body][data-step=combine]"],
  ] as const) {
    test(`visual ${name} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("toolbar").waitFor();
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
      await page.getByTestId(button).click();
      await page.locator(ready).waitFor();
      await moveCardSettled(page);
      await shoot(page, name, theme);
    });
  }
  test(`visual move-mixed-partial ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("coinjoin-move-partial", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
    await page.getByTestId("coinjoin-move-open").click();
    await authorize(page, page.getByTestId("move-mixed-confirm"));
    await page.locator("[data-testid=move-mixed-body][data-outcome=partial]").waitFor();
    await moveCardSettled(page);
    await shoot(page, "move-mixed-partial", theme);
  });
  test(`visual settings-coinjoin ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await page.getByTestId("settings-tabs-coinjoin").click();
    await page.getByTestId("settings-coinjoin-mixing").waitFor();
    await shoot(page, "settings-coinjoin", theme);
  });
}

// DP1-10: My Profile's states (the design's state inventory) and the top-up sheet's steps.
async function openProfile(page: Page, scenario: string, theme: Theme) {
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
}

const PROFILE: Record<string, { scenario: string; ready: string }> = {
  registered: { scenario: "dashpay-registered", ready: "profile-outcomes" },
  "no-profile": { scenario: "dashpay-no-identity", ready: "dashpay-card" },
  "no-username": { scenario: "dashpay-no-username", ready: "profile-choose-name" },
  "credits-low": { scenario: "dashpay-credits-low", ready: "profile-credits-estimate" },
  "credits-empty": { scenario: "dashpay-low-credits", ready: "profile-credits-estimate" },
  "credits-unknown": { scenario: "dashpay-credits-unknown", ready: "profile-credits" },
  "top-up-pending": { scenario: "dashpay-top-up-pending", ready: "profile-pending-finish" },
  "top-up-unknown": { scenario: "dashpay-top-up-unknown", ready: "profile-pending-arrived" },
  "top-up-stuck": { scenario: "dashpay-top-up-stuck", ready: "profile-stuck" },
  "contest-open": { scenario: "dashpay-contest-pending", ready: "profile-tally" },
  "contest-instant": { scenario: "dashpay-contest-no-temporary", ready: "profile-instant" },
  "contest-won": { scenario: "dashpay-contest-won", ready: "profile-tally" },
  "contest-lost": { scenario: "dashpay-contest-lost", ready: "profile-tally" },
  "contest-locked": { scenario: "dashpay-contest-locked", ready: "profile-tally" },
  // DP1-09 D4 reversed: the request's instant states and the won card with the instant name kept.
  "contest-instant-short": { scenario: "dashpay-contest-instant-short", ready: "profile-instant-top-up" },
  "contest-instant-failed": { scenario: "dashpay-instant-failed", ready: "profile-instant-retry" },
  "contest-instant-ok": { scenario: "dashpay-instant-ok", ready: "profile-tally" },
  "contest-won-instant": { scenario: "dashpay-instant-won", ready: "profile-tally" },
};

for (const theme of THEMES) {
  for (const [name, { scenario, ready }] of Object.entries(PROFILE)) {
    test(`visual profile-${name} ${theme}`, async ({ page }) => {
      await openProfile(page, scenario, theme);
      await page.getByTestId(ready).waitFor();
      // The outcome rows land after the page (D12).
      if (scenario === "dashpay-registered") await page.getByTestId("profile-outcomes").waitFor();
      await page.mouse.move(0, 0);
      await shoot(page, `profile-${name}`, theme);
    });
  }

  // PRODUCT #12: Share username's sheet over My Profile.
  test(`visual profile-share ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-registered", theme);
    await page.getByTestId("profile-outcomes").waitFor();
    await page.getByTestId("profile-share").click();
    await page.getByTestId("profile-share-sheet").getByTestId("add-contact-qr").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-share", theme);
  });

  // My Profile's Tokens card, the token sheet with its transfers, and the add sheet.
  const TOKENS: Record<string, { scenario: string; ready: string }> = {
    "tokens-empty": { scenario: "dashpay-registered", ready: "tokens-empty" },
    tokens: { scenario: "dashpay-tokens", ready: "tokens-list" },
    "tokens-unreadable": { scenario: "dashpay-tokens-unreadable", ready: "tokens-list" },
    "tokens-error": { scenario: "dashpay-tokens-error", ready: "tokens-retry" },
  };
  for (const [name, { scenario, ready }] of Object.entries(TOKENS)) {
    test(`visual profile-${name} ${theme}`, async ({ page }) => {
      await openProfile(page, scenario, theme);
      await page.getByTestId(ready).waitFor();
      await page.getByTestId("profile-tokens").scrollIntoViewIfNeeded();
      await page.mouse.move(0, 0);
      await shoot(page, `profile-${name}`, theme);
    });
  }
  test(`visual profile-token-sheet ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-tokens", theme);
    await page.getByTestId("tokens-row").first().click();
    await page.getByTestId("token-sheet").getByTestId("tokens-transfer").first().waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-token-sheet", theme);
  });
  test(`visual profile-token-sheet-no-history ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-tokens", theme);
    await page.getByTestId("tokens-row").nth(1).click();
    await expect(page.getByTestId("token-history")).toHaveAttribute("data-state", "notKept");
    await page.mouse.move(0, 0);
    await shoot(page, "profile-token-sheet-no-history", theme);
  });
  test(`visual profile-token-sheet-unreadable ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-tokens-unreadable", theme);
    await page.getByTestId("tokens-row").last().click();
    await page.getByTestId("token-unreadable").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-token-sheet-unreadable", theme);
  });
  test(`visual profile-token-sheet-unverified ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-tokens-unverified", theme);
    await page.getByTestId("tokens-row").last().click();
    await expect(page.getByTestId("token-unreadable")).toHaveAttribute("data-reason", "unverified");
    await page.mouse.move(0, 0);
    await shoot(page, "profile-token-sheet-unverified", theme);
  });
  test(`visual profile-token-add ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-tokens", theme);
    await page.getByTestId("tokens-add").click();
    await page.getByTestId("token-add-input").fill("not-a-token");
    await expect(page.getByTestId("token-add-problem")).not.toBeEmpty();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-token-add", theme);
  });

  // Add extra username flow and primary-name chooser on My Profile.
  test(`visual profile-extra-username ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-one-username", theme);
    await page.getByTestId("profile-add-username").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-extra-name-entry", theme);

    await page.getByTestId("profile-add-username").click();
    await page.getByTestId("registration-name-field").fill("alice2");
    await expect(page.getByTestId("registration-availability")).toHaveText("Username available");
    await page.mouse.move(0, 0);
    await shoot(page, "profile-extra-name-step", theme);

    await page.getByTestId("registration-next").click();
    await expect(page.getByTestId("registration-cost")).toContainText("0.02 tDASH");
    await page.mouse.move(0, 0);
    await shoot(page, "profile-extra-name-confirm", theme);

    await authorize(page, page.getByTestId("registration-pay"));
    await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "extraDone");
    await page.mouse.move(0, 0);
    await shoot(page, "profile-extra-name-done", theme);

    await page.getByTestId("registration-profile").click();
    await page.getByTestId("profile-set-primary").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-primary-chooser", theme);

    await page.getByTestId("profile-add-username").click();
    await page.getByTestId("registration-name-field").fill("diana");
    await expect(page.getByTestId("registration-contested")).toBeVisible();
    await page.getByTestId("registration-next").click();
    await page.getByTestId("instant-offer-decline").click();
    await page.getByTestId("registration-confirm-contested").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-extra-name-confirm-contested", theme);
  });

  test(`visual profile-top-up ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-registered", theme);
    await page.getByTestId("profile-top-up").click();
    await page.getByTestId("topup-next").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-top-up-amount", theme);
    await page.getByTestId("topup-next").click();
    await page.getByTestId("topup-quote").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-top-up-confirm", theme);
    await authorize(page, page.getByTestId("topup-pay"));
    await page.getByTestId("topup-done").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-top-up-done", theme);
  });

  // DP6-02: the withdraw sheet's form, quote and outcome.
  test(`visual profile-withdraw ${theme}`, async ({ page }) => {
    await openProfile(page, "dashpay-registered", theme);
    await page.getByTestId("profile-withdraw").click();
    await expect(page.getByTestId("withdraw-next")).toBeEnabled();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-withdraw-form", theme);
    await page.getByTestId("withdraw-next").click();
    await page.getByTestId("withdraw-quote").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-withdraw-confirm", theme);
    await authorize(page, page.getByTestId("withdraw-go"));
    await page.getByTestId("withdraw-done").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "profile-withdraw-done", theme);
  });
}

// DP4-03: Edit Profile's steps over My Profile, and each list with avatars (D21).
const EDIT_PROFILE: Record<string, { scenario: string; reach: (page: Page) => Promise<void> }> = {
  form: { scenario: "dashpay-avatar", reach: (p) => p.getByTestId("edit-profile-remove").waitFor() },
  changed: {
    scenario: "dashpay-avatar",
    reach: async (p) => {
      await p.getByTestId("edit-profile-remove").click();
      await p.getByTestId("edit-profile-name").fill("Alice Pleasance Liddell of Oxford");
      await p.getByTestId("edit-profile-name-count").filter({ hasText: "At most" }).waitFor();
    },
  },
  url: {
    scenario: "dashpay-avatar",
    reach: async (p) => {
      await p.getByTestId("edit-profile-url").click();
      await p.getByTestId("edit-profile-url-field").fill("https://example.org/missing.png");
      await p.getByTestId("edit-profile-url-fetch").click();
      await p.getByTestId("edit-profile-step-error").waitFor();
    },
  },
  gravatar: {
    scenario: "dashpay-avatar",
    reach: async (p) => {
      await p.getByTestId("edit-profile-gravatar").click();
      await p.getByTestId("edit-profile-gravatar-field").waitFor();
    },
  },
  crop: {
    scenario: "dashpay-avatar-upload",
    reach: async (p) => {
      await fileDialogAnswers(p, WIDE_PNG);
      await p.getByTestId("edit-profile-file").click();
      await expect(p.getByTestId("edit-profile-crop-frame")).toHaveAttribute("data-crop", "10,0,40");
    },
  },
  "new-picture": {
    scenario: "dashpay-registered",
    reach: async (p) => {
      await p.getByTestId("edit-profile-url").click();
      await p.getByTestId("edit-profile-url-field").fill("https://example.org/me.png");
      await p.getByTestId("edit-profile-url-fetch").click();
      await p.getByTestId("edit-profile-undo").waitFor();
    },
  },
  error: {
    scenario: "dashpay-profile-save-error",
    reach: async (p) => {
      await p.getByTestId("edit-profile-name").fill("Alice");
      await authorize(p, p.getByTestId("edit-profile-save"));
      await p.getByTestId("edit-profile-error").waitFor();
    },
  },
  discard: {
    scenario: "dashpay-avatar",
    reach: async (p) => {
      await p.getByTestId("edit-profile-name").fill("Alice");
      await p.getByTestId("edit-profile-cancel").click();
      await p.getByTestId("edit-profile-keep").waitFor();
    },
  },
  "pictures-off": { scenario: "dashpay-pictures-off", reach: (p) => p.getByTestId("edit-profile-pictures-off").waitFor() },
};

/** Where each list with avatars is, in `dashpay-avatars`. */
const AVATAR_LISTS: Record<string, (page: Page) => Promise<void>> = {
  home: (p) => p.getByTestId("home-frequent-chip").first().locator(".contact-avatar[data-picture]").waitFor(),
  activity: async (p) => {
    await p.getByTestId("sidebar-activity").click();
    await p.getByTestId("tx-list").locator(".contact-avatar[data-picture]").first().waitFor();
  },
  contacts: async (p) => {
    await p.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await p.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).click();
    await p.getByTestId("contact-detail").locator(".contact-avatar[data-picture]").first().waitFor();
  },
  pay: async (p) => {
    await p.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await p.getByTestId("pay-contacts").click();
    await p.getByTestId("pay-picker-row").first().locator(".contact-avatar[data-picture]").waitFor();
  },
  bell: async (p) => {
    await p.getByTestId("home-frequent").waitFor();
    await p.getByTestId("toolbar-bell").click();
    await p.getByTestId("bell-event").locator(".contact-avatar[data-picture]").first().waitFor();
  },
  notifications: async (p) => {
    await p.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "notifications" }));
    await p.getByTestId("notifications-earlier").waitFor();
    await p.getByTestId("bell-event").first().waitFor();
  },
};

for (const theme of THEMES) {
  for (const [name, { scenario, reach }] of Object.entries(EDIT_PROFILE)) {
    test(`visual edit-profile-${name} ${theme}`, async ({ page }) => {
      await openProfile(page, scenario, theme);
      await page.getByTestId("profile-edit").click();
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `edit-profile-${name}`, theme);
    });
  }
  for (const [name, reach] of Object.entries(AVATAR_LISTS)) {
    test(`visual avatars-${name} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("dashpay-avatars", theme));
      await page.getByTestId("toolbar").waitFor();
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `avatars-${name}`, theme);
    });
  }
}

// DP5-01: "Links you opened" over Home, as a launch offers it.
for (const theme of THEMES) {
  test(`visual saved-links ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("saved-links", theme));
    await page.getByTestId("saved-links").getByTestId("saved-link").nth(2).waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "saved-links", theme);
  });
}

// MG-09: Masternodes ▸ Governance: the list with its pane, the vote sheet, Mine, the numbers sheet
// and the create wizard's three steps. The fixture's chain times are FIXTURE_NOW's, so the clock is pinned.
async function openGovernance(page: Page, scenario: string, theme: Theme) {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("proposal-pane-chip").waitFor();
}

for (const theme of THEMES) {
  test(`visual governance ${theme}`, async ({ page }) => {
    await openGovernance(page, "governance", theme);
    await page.mouse.move(0, 0);
    await shoot(page, "governance-list", theme);
    await page.getByTestId("governance-filter-mine").click();
    await page.getByTestId("mine-list").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "governance-mine", theme);
    await page.getByTestId("governance-more").click();
    await page.getByTestId("governance-more-numbers").click();
    await page.getByTestId("numbers-votes").waitFor();
    await shoot(page, "governance-numbers", theme);
  });

  test(`visual governance-vote ${theme}`, async ({ page }) => {
    await openGovernance(page, "governance-vote-refused", theme);
    await page.getByTestId("proposal-row-dashcon-2027-venue").click();
    await page.getByTestId("proposal-vote").click();
    await page.getByTestId("vote-outcome-yes").click();
    await page.getByTestId("vote-privacy").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "governance-vote", theme);
    await page.getByTestId("vote-passphrase").fill("demo");
    await page.getByTestId("vote-send").click();
    await page.getByTestId("vote-result").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "governance-vote-result", theme);
  });

  test(`visual governance-create ${theme}`, async ({ page }) => {
    await openGovernance(page, "governance", theme);
    await page.getByTestId("governance-create").click();
    await page.getByTestId("create-name").fill("desktop-translations");
    await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
    await shoot(page, "governance-create-details", theme);
    await page.getByTestId("create-continue").click();
    await page.getByTestId("create-count").click();
    await page.getByTestId("create-count-3").click();
    await page.getByTestId("create-amount").fill("12.5");
    await expect(page.getByTestId("create-total")).toContainText("37.5");
    await page.mouse.move(0, 0);
    await shoot(page, "governance-create-payments", theme);
    await page.getByTestId("create-continue").click();
    await page.getByTestId("create-review").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "governance-create-review", theme);
  });
}

// MG-11: Masternodes ▸ Username voting: the list with its pane, the vote sheet with a voter at its
// limit, and the result with an unconfirmed vote.
for (const theme of THEMES) {
  test(`visual names ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("names-vote-mixed", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("masternodes-tabs-names").click();
    await page.getByTestId("name-pane-lead").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "names-list", theme);
    await page.getByTestId("name-vote").click();
    await page.getByTestId("name-choice-abstain").click();
    await page.getByTestId("name-vote-privacy").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "names-vote", theme);
    await page.getByTestId("name-vote-passphrase").fill("demo");
    await page.getByTestId("name-vote-send").click();
    await page.getByTestId("name-vote-result").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "names-vote-result", theme);
  });
}

// MG-10 S1: Masternodes ▸ My masternodes, under MG-00's frame names. `mn-banned` selects Office,
// `mn-v24-payouts` Home with its flagged payouts, `mn-locked` Club with its unlock line.
const MY_MASTERNODES: Record<string, string | null> = {
  "mn-list": null,
  "mn-empty": null,
  "mn-banned": null,
  "mn-watchonly": null,
  "mn-locked": "c1",
  "mn-v24-payouts": "4e",
};
for (const theme of THEMES) {
  for (const [scenario, pick] of Object.entries(MY_MASTERNODES)) {
    test(`visual ${scenario} ${theme}`, async ({ page }) => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("toolbar").waitFor();
      await page.getByTestId("sidebar-masternodes").click();
      if (pick) await page.getByTestId(`mn-row-${pick.repeat(32)}`).click();
      await page.getByTestId(scenario === "mn-empty" ? "mn-empty" : "mn-facts").waitFor();
      await page.mouse.move(0, 0);
      await shoot(page, scenario, theme);
    });
  }
}

// Import keys, and Withdraw all rewards over three evonodes: two that sign with their payout keys and one with
// its owner key, whose payout address the wallet can't check.
for (const theme of THEMES) {
  test(`visual mn-import-keys ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("mn-evonodes", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-page-more").click();
    await page.getByRole("menuitem", { name: "Import keys" }).click();
    await page.getByTestId("mn-import-keys-input").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "mn-import-keys", theme);
  });

  test(`visual mn-withdraw-all ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("mn-evonodes-keys", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-summary-withdraw-all").click();
    await page.getByTestId("mn-withdraw-all-total").waitFor();
    await page.mouse.move(0, 0);
    await shoot(page, "mn-withdraw-all", theme);
  });
}

// Masternode keys (MG-10 §1.5): the operator segment with its first keypair open, its secret hidden.
for (const theme of THEMES) {
  test(`visual mn-keys ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("mn-list", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-page-more").click();
    await page.getByRole("menuitem", { name: "Masternode keys" }).click();
    await page.getByTestId("mn-keys-role-operator").click();
    await page.getByTestId("mn-key-0-show").click();
    await page.getByTestId("mn-key-0-reveal").waitFor();
    await expect(page.getByTestId("mn-key-1-match")).not.toHaveText("Checking…");
    await page.mouse.move(0, 0);
    await shoot(page, "mn-keys", theme);
  });
}

// MG-10 S2: the registration wizard's steps and the In progress group, under
// MG-00's frame names. `reg-review` is the hosted FundNew masternode on testnet, which can register,
// `reg-operator-evo` the self-run evonode.
async function openMasternodes(page: Page, scenario: string, theme: Theme) {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("page-masternodes").waitFor();
}

async function shootStep(page: Page, name: string, theme: Theme) {
  await page.mouse.move(0, 0);
  await shoot(page, name, theme);
}

for (const theme of THEMES) {
  test(`visual reg-wizard ${theme}`, async ({ page }) => {
    await openMasternodes(page, "reg", theme);
    await page.getByTestId("mn-set-up").click();
    await page.getByTestId("reg-step-type").waitFor();
    await shootStep(page, "reg-type", theme);
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-collateral-existing").click();
    await page.getByTestId("reg-coins").waitFor();
    await shootStep(page, "reg-collateral", theme);
    await page.getByTestId("reg-collateral-fund-new").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
    await page.getByTestId("reg-service").fill("1.2.3.20:19999");
    await page.getByTestId("reg-share").fill("2.5");
    await page.getByTestId("reg-share").blur();
    await shootStep(page, "reg-operator", theme);
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-owner").waitFor();
    await shootStep(page, "reg-keys", theme);
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-review").waitFor();
    await page.getByTestId("reg-register").waitFor();
    await shootStep(page, "reg-review", theme);
  });

  test(`visual reg-operator-evo ${theme}`, async ({ page }) => {
    await openMasternodes(page, "reg", theme);
    await page.getByTestId("mn-set-up").click();
    await page.getByTestId("reg-kind-evonode").click();
    await page.getByTestId("reg-runner-self").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-step-collateral").waitFor();
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-node-wallet")).not.toHaveText("…");
    await page.getByTestId("reg-service").fill("1.2.3.20:19999");
    await page.getByTestId("reg-service").blur();
    await shootStep(page, "reg-operator-evo", theme);
  });

  test(`visual mn-inprogress ${theme}`, async ({ page }) => {
    await openMasternodes(page, "mn-ops", theme);
    await page.getByTestId("mn-facts").waitFor();
    await page.getByTestId("mn-group-in-progress").scrollIntoViewIfNeeded();
    await shootStep(page, "mn-inprogress", theme);
  });
}

// A restore's transfers on their way: Shielded's sheet with them, Home's one line for those the network
// gave no answer for, and the Details sheet with a lock this version can't finish.
for (const theme of THEMES) {
  for (const scenario of ["recovery-one", "recovery-restored-mixed"]) {
    test(`visual pending-sheet ${scenario} ${theme}`, async ({ page }) => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("breakdown-shielded").click();
      const sheet = page.getByTestId("balance-info-sheet");
      await expect(sheet.getByTestId("pending-shielded")).toBeVisible();
      await fontsReady(page);
      await expect(sheet).toHaveScreenshot(`${theme}-pending-sheet-${scenario}.png`, SHOT);
    });
  }
  for (const scenario of ["recovery-checking", "recovery-auto-unresolved"]) {
    test(`visual transfer-attention ${scenario} ${theme}`, async ({ page }) => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await page.goto(fixtureUrl(scenario, theme));
      const card = page.getByTestId("transfer-attention");
      await expect(card.getByTestId("restored-checking")).toBeVisible();
      await fontsReady(page);
      await expect(card).toHaveScreenshot(`${theme}-transfer-attention-${scenario}.png`, SHOT);
    });
  }
  test(`visual unfinished-sheet recovery-unsupported ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("recovery-unsupported", theme));
    await page.getByTestId("breakdown-shielded").click();
    await page.getByTestId("unfinished-details").click();
    const sheet = page.getByTestId("unfinished-sheet");
    await expect(sheet.getByTestId("unfinished-row").first()).toBeVisible();
    await page.mouse.move(0, 0);
    await fontsReady(page);
    await expect(sheet).toHaveScreenshot(`${theme}-unfinished-sheet-recovery-unsupported.png`, SHOT);
  });
}

for (const theme of THEMES) {
  test(`visual protocol-advisory ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("protocol-upgraded", theme));
    const banner = page.getByTestId("protocol-advisory-banner");
    await expect(banner).toBeVisible();
    await page.mouse.move(0, 0);
    await fontsReady(page);
    await expect(banner).toHaveScreenshot(`${theme}-protocol-advisory-banner.png`, SHOT);
    await shoot(page, "home-protocol-advisory", theme);
  });
}

// "Sign in to an app": the sheet with its quote, signed in, the sheet on mainnet, a send that failed, a
// refusal, a failed approval, and keys not confirmed in time.
const approveConnect = async (page: Page) => {
  await quoted(page);
  await authorize(page, page.getByTestId("connect-approve"));
};
const CONNECT: Record<string, { outcome: ConnectOutcome; returnsTo?: string | null; extra?: string; reach: (page: Page) => Promise<unknown> }> = {
  sheet: { outcome: "ok", reach: quoted },
  "sheet-end": { outcome: "ok", reach: async (page) => (await quoted(page), page.getByTestId("connect-approve").scrollIntoViewIfNeeded()) },
  "expiry-custom": {
    outcome: "ok",
    reach: async (page) => {
      await quoted(page);
      await page.getByTestId("connect-expiry-preset-custom").click();
      await page.getByTestId("connect-expiry-date").fill("2026-11-20");
      await quoted(page);
      await page.getByTestId("connect-approve").scrollIntoViewIfNeeded();
    },
  },
  "expiry-error": {
    outcome: "ok",
    reach: async (page) => {
      await quoted(page);
      await page.getByTestId("connect-expiry-preset-custom").click();
      await page.getByTestId("connect-expiry-date").fill("2027-10-07");
      await page.getByTestId("connect-expiry-problem").waitFor();
      await page.getByTestId("connect-approve").scrollIntoViewIfNeeded();
    },
  },
  done: { outcome: "ok", reach: async (page) => (await approveConnect(page), page.getByTestId("connect-done").waitFor()) },
  "sheet-mainnet": { outcome: "ok", extra: "&network=mainnet", reach: quoted },
  "sheet-end-mainnet": {
    outcome: "ok",
    extra: "&network=mainnet",
    reach: async (page) => (await quoted(page), page.getByTestId("connect-approve").scrollIntoViewIfNeeded()),
  },
  "send-failed": { outcome: "sendFailed", reach: async (page) => (await approveConnect(page), page.getByTestId("connect-send-failed").waitFor()) },
  refused: { outcome: "stale", reach: (page) => page.getByTestId("connect-refusal").waitFor() },
  failed: { outcome: "failed", reach: async (page) => (await approveConnect(page), page.getByTestId("connect-refusal").waitFor()) },
  "not-confirmed": { outcome: "notConfirmed", reach: async (page) => (await approveConnect(page), page.getByTestId("connect-quote-error").scrollIntoViewIfNeeded()) },
  "quote-retry": { outcome: "quoteOffline", reach: (page) => page.getByTestId("connect-quote-retry").scrollIntoViewIfNeeded() },
  credits: { outcome: "credits", reach: (page) => page.getByTestId("topup-quote").waitFor() },
  "denied-typed": {
    outcome: "notConfirmed",
    returnsTo: null,
    reach: async (page) => {
      await approveConnect(page);
      await page.getByTestId("connect-quote-error").waitFor();
      await page.getByTestId("connect-deny").click();
      await page.getByTestId("connect-denied").waitFor();
    },
  },
};

for (const theme of THEMES) {
  for (const [name, { outcome, returnsTo, extra, reach }] of Object.entries(CONNECT)) {
    test(`visual connect-${name} ${theme}`, async ({ page }) => {
      await openConnect(page, outcome, theme, returnsTo, extra);
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `connect-${name}`, theme);
    });
  }
}

// Settings ▸ Advanced ▸ Connected apps & Disconnect: list, empty, confirm with fee,
// passphrase prompt, error, and after disconnect.
const CONNECTED_APPS: Record<string, { scenario: string; extra?: string; reach: (page: Page) => Promise<unknown> }> = {
  list: {
    scenario: "dashpay-connected-apps",
    reach: async (page) => {
      await page.getByTestId("connected-app-row").first().waitFor();
      await page.getByTestId("connected-apps-card").scrollIntoViewIfNeeded();
    },
  },
  "list-mainnet": {
    scenario: "dashpay-connected-apps",
    extra: "&network=mainnet",
    reach: async (page) => {
      await page.getByTestId("connected-app-row").first().waitFor();
      await page.getByTestId("connected-apps-card").scrollIntoViewIfNeeded();
    },
  },
  empty: {
    scenario: "dashpay-connected-apps-empty",
    reach: async (page) => {
      await page.getByTestId("connected-apps-empty").waitFor();
      await page.getByTestId("connected-apps-card").scrollIntoViewIfNeeded();
    },
  },
  confirm: {
    scenario: "dashpay-connected-apps",
    reach: async (page) => {
      await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
      await page.getByTestId("disconnect-fee").filter({ hasText: "DASH." }).waitFor();
    },
  },
  passphrase: {
    scenario: "dashpay-connected-apps",
    reach: async (page) => {
      await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
      await page.getByTestId("disconnect-fee").filter({ hasText: "DASH." }).waitFor();
      await page.getByTestId("disconnect-confirm").click();
      await page.getByTestId("grant-sheet-field").waitFor();
    },
  },
  error: {
    scenario: "dashpay-connected-apps",
    reach: async (page) => {
      await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
      await page.getByTestId("disconnect-fee").filter({ hasText: "DASH." }).waitFor();
      await page.evaluate(() => {
        window.__dwFixture!.world.disconnectOutcome = "notConfirmed";
      });
      await authorize(page, page.getByTestId("disconnect-confirm"));
      await page.getByTestId("disconnect-error").waitFor();
    },
  },
  after: {
    scenario: "dashpay-connected-apps",
    reach: async (page) => {
      await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
      await page.getByTestId("disconnect-fee").filter({ hasText: "DASH." }).waitFor();
      await authorize(page, page.getByTestId("disconnect-confirm"));
      await page.getByTestId("connected-apps-done").waitFor();
      await expect(page.getByTestId("connected-app-row")).toHaveCount(1);
      await expect(page.getByTestId("connected-apps-refresh")).toHaveText("Refresh");
      await page.getByTestId("connected-apps-card").scrollIntoViewIfNeeded();
    },
  },
};

for (const theme of THEMES) {
  for (const [name, { scenario, extra, reach }] of Object.entries(CONNECTED_APPS)) {
    test(`visual connected-apps-${name} ${theme}`, async ({ page }) => {
      await openIdentities(page, scenario, theme, extra);
      await page.getByTestId("connected-apps-card").waitFor();
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `connected-apps-${name}`, theme);
    });
  }
}

// "Connect an app" entry sheet: empty, pasted valid link, and invalid-link error.
const CONNECT_ENTRY: Record<string, (page: Page) => Promise<unknown>> = {
  empty: async (page) => {
    await page.getByTestId("connect-app-no-return").waitFor();
  },
  pasted: async (page) => {
    await page.getByTestId("connect-app-input").fill("dashpay://connect?v=2&fixture=1");
    await expect(page.getByTestId("connect-app-submit")).toBeEnabled();
  },
  error: async (page) => {
    await page.getByTestId("connect-app-input").fill("https://example.com/not-a-connect-link");
    await page.getByTestId("connect-app-submit").click();
    await page.getByTestId("connect-app-error").waitFor();
  },
};

for (const theme of THEMES) {
  for (const [name, reach] of Object.entries(CONNECT_ENTRY)) {
    test(`visual connect-entry-${name} ${theme}`, async ({ page }) => {
      await openIdentities(page, "dashpay-connected-apps", theme);
      await page.getByTestId("connected-apps-connect").click();
      await page.getByTestId("connect-app-sheet").waitFor();
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `connect-entry-${name}`, theme);
    });
  }
}

// The way out of a held Platform item: Move to Dash wallet on a held payment's details and its
// Confirm line, and the cancel of a held move or contact payment, from Confirm to its outcome.
const openDetails = async (page: Page, txid: string) => {
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await page.locator(`button[data-txid="${txid}"]`).click();
  await page.getByTestId("source-detail").waitFor();
};
const HELD_EXIT: Record<string, { scenario: string; reach: (page: Page) => Promise<unknown> }> = {
  "send-details": { scenario: "platform-send-failed-may-land", reach: (page) => openDetails(page, "platform:send:ps-held:mayland") },
  "send-move-confirm": {
    scenario: "platform-send-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:send:ps-held:mayland");
      await page.getByTestId("source-detail-move-to-core").click();
      await page.getByTestId("transfer-continue").click();
      await page.getByTestId("platform-move-exit-send").waitFor();
      await page.getByTestId("platform-move-quote").waitFor();
    },
  },
  "move-details": { scenario: "platform-move-failed-may-land", reach: (page) => openDetails(page, "platform:moveToCore:pm-held:mayland") },
  "move-cancel-confirm": {
    scenario: "platform-move-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:moveToCore:pm-held:mayland");
      await page.getByTestId("source-detail-cancel").click();
      await page.getByTestId("platform-cancel-body").waitFor();
    },
  },
  "move-cancel-done": {
    scenario: "platform-move-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:moveToCore:pm-held:mayland");
      await page.getByTestId("source-detail-cancel").click();
      await authorize(page, page.getByTestId("platform-cancel-go"));
      await page.getByTestId("platform-cancel-outcome").waitFor();
    },
  },
  "payout-cancel-confirm": {
    scenario: "platform-payout-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:contactPayment:cp-held:mayland");
      await page.getByTestId("source-detail-cancel").click();
      await page.getByTestId("platform-cancel-body").waitFor();
    },
  },
  "cancel-details": { scenario: "platform-cancel-failed-may-land", reach: (page) => openDetails(page, "platform:cancelMove:pc-held:mayland") },
  "cancel-move-confirm": {
    scenario: "platform-cancel-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:cancelMove:pc-held:mayland");
      await page.getByTestId("source-detail-move-to-core").click();
      await page.getByTestId("transfer-continue").click();
      await page.getByTestId("platform-move-exit-send").waitFor();
      await page.getByTestId("platform-move-quote").waitFor();
    },
  },
  "cancel-move-done": {
    scenario: "platform-cancel-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:cancelMove:pc-held:mayland");
      await page.getByTestId("source-detail-move-to-core").click();
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId("platform-move-go"));
      await page.getByTestId("platform-move-outcome-text").waitFor();
    },
  },
  "payout-cancel-move-confirm": {
    scenario: "platform-payout-cancel-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:cancelPayment:pc-held:mayland");
      await page.getByTestId("source-detail-move-to-core").click();
      await page.getByTestId("transfer-continue").click();
      await page.getByTestId("platform-move-exit-send").waitFor();
      await page.getByTestId("platform-move-quote").waitFor();
    },
  },
  "move-resend-refused": {
    scenario: "platform-cancel-failed-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:moveToCore:pm-held:mayland");
      await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.cancelPreCheck = "rulesUnsupported"));
      await page.getByTestId("source-detail-cancel").click();
      await authorize(page, page.getByTestId("platform-cancel-go"));
      await page.getByTestId("platform-cancel-refused").waitFor();
    },
  },
  "move-too-small-cancel": {
    scenario: "platform-move-too-small-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:moveToCore:pm-small:mayland");
      await page.getByTestId("source-detail-cancel").click();
      await page.getByTestId("platform-cancel-quote-error").waitFor();
    },
  },
  "move-too-small-move-confirm": {
    scenario: "platform-move-too-small-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:moveToCore:pm-small:mayland");
      await page.getByTestId("source-detail-cancel").click();
      await page.getByTestId("platform-cancel-quote-error").waitFor();
      await page.getByTestId("source-detail-move-to-core").click();
      await page.getByTestId("transfer-continue").click();
      await page.getByTestId("platform-move-exit-send").waitFor();
      await page.getByTestId("platform-move-quote").waitFor();
    },
  },
  "payout-too-small-cancel": {
    scenario: "platform-payout-too-small-may-land",
    reach: async (page) => {
      await openDetails(page, "platform:contactPayment:cp-small:mayland");
      await page.getByTestId("source-detail-cancel").click();
      await page.getByTestId("platform-cancel-quote-error").waitFor();
    },
  },
};

for (const theme of THEMES) {
  for (const [name, { scenario, reach }] of Object.entries(HELD_EXIT)) {
    test(`visual held-exit-${name} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("hero").waitFor();
      await reach(page);
      await page.mouse.move(0, 0);
      await shoot(page, `held-exit-${name}`, theme);
    });
  }
}

for (const theme of THEMES) {
  test(`visual home mixed and mixing ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("coinjoin-mixing", theme));
    await expect(page.getByTestId("breakdown-mixing")).toBeVisible();
    await shoot(page, "home-mixed-mixing", theme);
    await page.getByTestId("coinjoin-card-action").click();
    await page.getByTestId("coinjoin-stop-confirm").click();
    await expect(page.getByTestId("breakdown-mixed")).toBeVisible();
    await shoot(page, "home-mixed-stopped", theme);
  });

  // Home's Mixing tile once mixing has stopped: Resume mixing, or why not; then its info sheet.
  for (const scenario of ["coinjoin-resume", "coinjoin-resume-too-little", "coinjoin-resume-held", "coinjoin-resume-disabled"]) {
    test(`visual home ${scenario} ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("breakdown-mixing-action").waitFor();
      await page.mouse.move(0, 0);
      await shoot(page, `home-${scenario}`, theme);
      await page.getByTestId("breakdown-mixing").click();
      await page.getByTestId("balance-info-mixing").waitFor();
      await shoot(page, `home-${scenario}-sheet`, theme);
    });
  }

  // The Mixing card: no line for the masternode's "No errors detected.", plain words for a
  // problem, and 0 % while coins are only partly mixed.
  for (const scenario of ["coinjoin-pool-ok", "coinjoin-pool-problem", "coinjoin-partly-mixed"]) {
    test(`visual ${scenario} card ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl(scenario, theme));
      const card = page.getByTestId("coinjoin-card");
      await card.waitFor();
      await fontsReady(page);
      await expect(card).toHaveScreenshot(`${theme}-${scenario}-card.png`, SHOT);
    });
  }

  test(`visual pay and transfer mixed sources ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("coinjoin-move", theme));
    await page.getByTestId("shortcut-send").click();
    const from = page.getByTestId("pay-from");
    await expect(from.getByTestId("pay-from-mixed-balance")).toHaveText("0.20 tDASH");
    await from.getByTestId("pay-from-mixed").getByRole("radio").check();
    await fontsReady(page);
    await expect(from).toHaveScreenshot(`${theme}-pay-mixed-sources.png`, SHOT);
    await page.getByTestId("sidebar-home").click();
    await openTransfer(page, "shieldedToCore");
    await page.getByTestId("transfer-from").click();
    await expect(page.getByTestId("transfer-picker-mixed")).toBeVisible();
    await shoot(page, "transfer-mixed-sources", theme);
  });

  for (const size of [
    { name: "window", viewport: null },
    { name: "phone", viewport: { width: 390, height: 844 } },
  ] as const) {
    test(`visual transfer include mixed ${size.name} ${theme}`, async ({ page }) => {
      if (size.viewport) await page.setViewportSize(size.viewport);
      await page.goto(fixtureUrl("coinjoin-move", theme));
      await openTransfer(page, "coreToShielded");
      const toggle = page.getByTestId("transfer-include-mixed");
      await expect(toggle).toBeVisible();
      await expect(toggle).not.toBeChecked();
      await expect(page.getByTestId("transfer-include-mixed-note")).toBeVisible();
      await shoot(page, `transfer-include-mixed-off-${size.name}`, theme);
      const at = (await toggle.boundingBox())!.y;
      await toggle.check();
      await expect(toggle).toBeChecked();
      // Turning it on moves nothing on the sheet.
      expect((await toggle.boundingBox())!.y).toBe(at);
      await shoot(page, `transfer-include-mixed-on-${size.name}`, theme);
    });
  }
}

// The page shell at a narrow, the default and a wide window: the column, header included, is
// centred in the content area beside the sidebar.
for (const theme of THEMES) {
  for (const [name, size] of Object.entries(SHELL_WIDTHS)) {
    for (const collapsed of [false, true]) {
      test(`visual shell ${name}${collapsed ? " collapsed" : ""} ${theme}`, async ({ page }) => {
        await page.setViewportSize(size);
        await page.goto(fixtureUrl("funded", theme));
        await page.getByTestId("toolbar").waitFor();
        if (collapsed) await page.getByTestId("sidebar-toggle").click();
        await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
        await page.getByTestId("page-settings").locator("h1").waitFor();
        await page.mouse.move(0, 0);
        await shoot(page, `shell-${name}${collapsed ? "-collapsed" : ""}`, theme);
      });
    }
  }
}

for (const theme of THEMES) {
  test(`visual shell collapsed route tooltip ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await expect(page.getByTestId("sidebar-contacts-badge")).toHaveText("2");
    await page.getByTestId("sidebar-toggle").click();
    await page.getByTestId("sidebar-pay").hover();
    await expect(page.locator(".sidebar-tooltip:visible")).toHaveText("Send");
    await shoot(page, "shell-collapsed-tooltip", theme);
  });
}
