import { mkdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES } from "./helpers";

const ROUTE_SHOTS = process.env.DW_ROUTE_SHOTS;

const VALID_WC_URI = `wc:${"ab".repeat(32)}@2?relay-protocol=irn&symKey=${"cd".repeat(32)}`;
const wcToggle = (page: Page) => page.getByTestId("settings-walletconnect-toggle");

for (const theme of FUNCTIONAL_THEMES) {
  test(`WalletConnect testnet pair, proposal approval, session list and disconnect (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=testnet"));
    await expect(page.getByTestId("sidebar-home")).toBeVisible();
    await expect(page.getByTestId("sidebar-walletConnect")).toHaveCount(0);

    // Off by default; enable in Settings on testnet.
    await page.getByTestId("sidebar-settings").click();
    await expect(wcToggle(page)).toBeEnabled();
    await expect(wcToggle(page)).not.toBeChecked();
    await wcToggle(page).check();

    // Navigate to WalletConnect page.
    await page.getByTestId("sidebar-walletConnect").click();
    await expect(page.getByTestId("walletconnect-pair-card")).toBeVisible();
    await expect(page.getByTestId("walletconnect-no-sessions")).toBeVisible();

    // Paste a wc: URI -> proposal sheet opens with dapp metadata, verify status, chains & methods.
    await page.getByTestId("walletconnect-uri").fill(VALID_WC_URI);
    await page.getByTestId("walletconnect-pair").click();
    await expect(page.getByTestId("walletconnect-proposal-sheet")).toBeVisible();
    await expect(page.getByTestId("wc-proposal-name")).toHaveText("Fixture Dash Testnet Dapp");
    await expect(page.getByTestId("wc-proposal-url")).toHaveText("https://testnet-dapp.fixture.invalid");
    await expect(page.getByTestId("wc-proposal-verify")).toHaveText("Domain not verified");
    await expect(page.getByTestId("wc-proposal-unverified-note")).toBeVisible();
    await expect(page.getByTestId("wc-proposal-chains").locator('[title="dashevo:dash-testnet-51"]')).toHaveCount(1);
    await expect(page.getByTestId("wc-proposal-methods").locator('[title="dashevo_getIdentities"]')).toHaveCount(1);
    await expect(page.getByTestId("wc-proposal-methods").locator('[title="dashevo_appConnect"]')).toHaveCount(1);
    await expect(page.getByTestId("wc-proposal-methods")).not.toContainText("dashevo_");

    // Approve -> session appears in active sessions list.
    await page.getByTestId("wc-proposal-approve").click();
    await expect(page.getByTestId("walletconnect-proposal-sheet")).toHaveCount(0);
    await expect(page.getByTestId("walletconnect-session")).toHaveCount(1);
    await expect(page.getByTestId("walletconnect-session")).toContainText("Fixture Dash Testnet Dapp");

    // Disconnect -> session removed.
    await page.getByTestId("wc-session-disconnect").click();
    await expect(page.getByTestId("walletconnect-session")).toHaveCount(0);
    await expect(page.getByTestId("walletconnect-no-sessions")).toBeVisible();
  });
}

test("WalletConnect is off by default on mainnet and can be enabled in Settings", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-walletConnect")).toHaveCount(0);
  await page.getByTestId("sidebar-settings").click();
  await expect(page.getByTestId("settings-display")).toBeVisible();
  await expect(page.getByTestId("settings-walletconnect")).toBeVisible();
  await expect(wcToggle(page)).not.toBeChecked();

  // Enabling WalletConnect on mainnet requires confirmation; Cancel leaves it off.
  await wcToggle(page).click();
  const wcConfirm = page.getByTestId("settings-walletconnect-confirm");
  await expect(wcConfirm).toBeVisible();
  await expect(wcConfirm).toContainText("has not completed a mainnet funds review");
  await page.getByTestId("settings-walletconnect-confirm-cancel").click();
  await expect(wcConfirm).toHaveCount(0);
  await expect(wcToggle(page)).not.toBeChecked();
  await expect(page.getByTestId("sidebar-walletConnect")).toHaveCount(0);

  await wcToggle(page).click();
  await page.getByTestId("settings-walletconnect-confirm-confirm").click();
  await expect(page.getByTestId("settings-walletconnect-mainnet-warning")).toBeVisible();
  await expect(page.getByTestId("sidebar-walletConnect")).toBeVisible();
  await page.getByTestId("sidebar-walletConnect").click();
  await expect(page.getByTestId("walletconnect-pair-card")).toBeVisible();
  await page.getByTestId("walletconnect-uri").fill(VALID_WC_URI);
  await page.getByTestId("walletconnect-pair").click();
  await expect(page.getByTestId("walletconnect-proposal-sheet")).toBeVisible();
  await expect(page.getByTestId("wc-proposal-chains").locator('[title="dashevo:evo1"]')).toHaveCount(1);
});

test("WalletConnect shows not configured when DW_WALLETCONNECT_PROJECT_ID is missing", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "dark", "&network=testnet&wcConfigured=no"));
  await page.getByTestId("sidebar-settings").click();
  await wcToggle(page).check();
  await page.getByTestId("sidebar-walletConnect").click();
  await expect(page.getByTestId("walletconnect-not-configured")).toBeVisible();
  await expect(page.getByTestId("walletconnect-not-configured")).toContainText("WalletConnect is not configured.");
});

test("WalletConnect proposal can be rejected without creating a session", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=testnet"));
  await page.getByTestId("sidebar-settings").click();
  await wcToggle(page).check();
  await page.getByTestId("sidebar-walletConnect").click();
  await page.getByTestId("walletconnect-uri").fill(VALID_WC_URI);
  await page.getByTestId("walletconnect-pair").click();
  await expect(page.getByTestId("walletconnect-proposal-sheet")).toBeVisible();
  await page.getByTestId("wc-proposal-reject").click();
  await expect(page.getByTestId("walletconnect-proposal-sheet")).toHaveCount(0);
  await expect(page.getByTestId("walletconnect-no-sessions")).toBeVisible();
});

test("WalletConnect surfaces unreadable saved sessions and resets after confirmation", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=testnet&wcPersistenceBlocked=yes"));
  await page.getByTestId("sidebar-settings").click();
  await wcToggle(page).check();
  await page.getByTestId("sidebar-walletConnect").click();

  await expect(page.getByTestId("walletconnect-persistence-blocked")).toBeVisible();
  await expect(page.getByTestId("walletconnect-persistence-blocked")).toContainText(
    "Couldn't read saved connections. New ones won't be saved.",
  );
  await page.getByTestId("wc-reset-saved-sessions").click();
  await expect(page.getByTestId("wc-reset-confirm-box")).toBeVisible();
  await page.getByTestId("wc-reset-confirm").click();
  await expect(page.getByTestId("walletconnect-persistence-blocked")).toHaveCount(0);
});

test("WalletConnect keeps every dismissed proposal closed until Review reopens it", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=testnet"));
  await page.getByTestId("sidebar-settings").click();
  await wcToggle(page).check();
  await page.getByTestId("sidebar-walletConnect").click();
  const sheet = page.getByTestId("walletconnect-proposal-sheet");

  for (const uri of [VALID_WC_URI, `wc:${"ef".repeat(32)}@2?relay-protocol=irn&symKey=${"cd".repeat(32)}`]) {
    await page.getByTestId("walletconnect-uri").fill(uri);
    await page.getByTestId("walletconnect-pair").click();
    await expect(sheet).toBeVisible();
    await sheet.getByRole("button", { name: "Close" }).click();
    await expect(sheet).toHaveCount(0);
  }
  await expect(page.getByTestId("walletconnect-proposal-item")).toHaveCount(2);
  await expect(sheet).toHaveCount(0);

  await page.getByTestId("wc-proposal-review").first().click();
  await expect(sheet).toBeVisible();
});

test("WalletConnect never moves an open proposal sheet onto a different dapp's proposal", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=testnet"));
  await page.getByTestId("sidebar-settings").click();
  await wcToggle(page).check();
  await page.getByTestId("sidebar-walletConnect").click();
  await page.getByTestId("walletconnect-uri").fill(VALID_WC_URI);
  await page.getByTestId("walletconnect-pair").click();
  const sheet = page.getByTestId("walletconnect-proposal-sheet");
  await expect(page.getByTestId("wc-proposal-name")).toHaveText("Fixture Dash Testnet Dapp");

  await page.evaluate(() => window.__dwFixture!.replaceWalletConnectProposals());
  await expect(page.getByTestId("walletconnect-proposal-gone")).toBeVisible();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("walletconnect-proposal-item")).toHaveCount(1);
  await expect(page.getByTestId("walletconnect-no-sessions")).toBeVisible();

  await page.getByTestId("wc-proposal-review").first().click();
  await expect(page.getByTestId("wc-proposal-name")).toHaveText("Other Fixture Dapp");
  await expect(page.getByTestId("walletconnect-proposal-gone")).toHaveCount(0);
});

test("WalletConnect shows a load failure with a retry instead of the setup hint", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=testnet"));
  await page.getByTestId("sidebar-settings").click();
  await wcToggle(page).check();
  await page.evaluate(() => window.__dwFixture!.fail("walletconnect_status", "rpc"));
  await page.getByTestId("sidebar-walletConnect").click();
  await expect(page.getByTestId("walletconnect-load-error")).toBeVisible();
  await expect(page.getByTestId("walletconnect-not-configured")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.fail("walletconnect_status", null));
  await page.getByTestId("walletconnect-retry").click();
  await expect(page.getByTestId("walletconnect-pair-card")).toBeVisible();
});

for (const status of ["domainMismatch", "scam"] as const) {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`WalletConnect proposal sheet shows warning alert for ${status} (${theme})`, async ({ page }) => {
      await page.goto(fixtureUrl("funded", theme, `&network=testnet&wcVerify=${status}`));
      await page.getByTestId("sidebar-settings").click();
      await wcToggle(page).check();
      await page.getByTestId("sidebar-walletConnect").click();
      await page.getByTestId("walletconnect-uri").fill(VALID_WC_URI);
      await page.getByTestId("walletconnect-pair").click();
      await expect(page.getByTestId("walletconnect-proposal-sheet")).toBeVisible();
      if (ROUTE_SHOTS) {
        await fontsReady(page);
        mkdirSync(ROUTE_SHOTS, { recursive: true });
        await page.screenshot({ path: `${ROUTE_SHOTS}/wc-proposal-${status}-${theme}.png` });
      }
      const warn = page.getByTestId("wc-proposal-verify-warning");
      await expect(warn).toBeVisible();
      await expect(warn).toHaveAttribute("role", "alert");
      await expect(warn).toHaveAttribute("data-status", status);
      await expect(page.getByTestId("wc-proposal-unverified-note")).toHaveCount(0);
      expect(await seriousAxeViolations(page)).toEqual([]);
    });
  }
}

for (const status of ["scam", "domainMismatch"] as const) {
  test(`WalletConnect makes Reject primary and Approve destructive for ${status} proposals`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light", "&network=testnet"));
    await page.getByTestId("hero").waitFor();
    await page.evaluate((verifyStatus) => {
      const w = window.__dwFixture!.world;
      w.walletConnect = {
        ...(w.walletConnect ?? {}),
        proposals: [
          {
            handle: "5001",
            id: "1001",
            pairingTopic: "ab".repeat(32),
            name: "Fixture Suspicious Dapp",
            description: "Testnet dapp requesting DashPay identity access over WalletConnect v2.",
            url: "https://suspicious-dapp.fixture.invalid",
            icon: null,
            verifyStatus,
            chains: ["dashevo:dash-testnet-51"],
            methods: ["dashevo_getIdentities"],
            expiresAt: Math.floor(Date.now() / 1000) + 300,
          },
        ],
      };
    }, status);

    await page.getByTestId("sidebar-settings").click();
    await wcToggle(page).check();
    await page.getByTestId("sidebar-walletConnect").click();
    await expect(page.getByTestId("walletconnect-proposal-sheet")).toBeVisible();

    const reject = page.getByTestId("wc-proposal-reject");
    const approve = page.getByTestId("wc-proposal-approve");
    await expect(reject).toHaveClass(/\bdash-button-filledBlue\b/);
    await expect(reject).toBeFocused();
    await expect(approve).toHaveClass(/\bdash-button-plainRed\b/);
    const rejectBox = await reject.boundingBox();
    const approveBox = await approve.boundingBox();
    expect(rejectBox!.x).toBeGreaterThan(approveBox!.x);

    await reject.click();
    await expect(page.getByTestId("walletconnect-proposal-sheet")).toHaveCount(0);
    await expect(page.getByTestId("walletconnect-no-sessions")).toBeVisible();
  });
}
