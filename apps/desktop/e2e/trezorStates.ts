import type { Page } from "@playwright/test";
import type { State } from "./sweepStates";

// The Trezor's account screens and warnings, for languages-fit.spec.ts.

const settings = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
/** The Trezor step on a custom path, with the device's refusal of it. */
const trezorPath = async (page: Page) => {
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-advanced").locator("summary").click();
  await page.getByTestId("hardware-by-path").click();
  await page.getByTestId("hardware-account").fill("0h/7");
  await page.getByTestId("hardware-connect").click();
  await page.getByTestId("hardware-failure").waitFor();
};
/** Beside a Trezor wallet whose account can't be read, one on account 3 and one on a custom path, in Settings. */
const trezorWallets = async (page: Page) => {
  for (const custom of [false, true]) {
    await page.evaluate((prompts) => {
      const { settings, wallets } = window.__dwFixture!.world;
      settings.trezor = { prompts };
      (settings.trezorPaths ??= {})[wallets[0].summary.walletId] = null;
    }, custom);
    await settings(page);
    await page.getByTestId("settings-tabs-wallets").click();
    await page.getByTestId("settings-add-wallet").click();
    await page.getByTestId("onboarding-trezor").click();
    await page.getByTestId("hardware-advanced").locator("summary").click();
    if (custom) await page.getByTestId("hardware-by-path").click();
    await page.getByTestId("hardware-account").fill(custom ? "0h/7" : "3");
    await page.getByTestId("hardware-connect").click();
    await page.getByTestId("onboarding-open").click();
  }
  await settings(page);
};
const addAccount3 = async (page: Page) => {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "addWallet" }));
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-advanced").locator("summary").click();
  await page.getByTestId("hardware-account").fill("3");
  await page.getByTestId("hardware-connect").click();
};
const removeTrezor = (index: number) => async (page: Page) => {
  await trezorWallets(page);
  await page.getByTestId("settings-tabs-wallets").click();
  await page.locator(".settings-wallet").nth(index).getByRole("button", { name: /remove/i }).click();
  await page.getByTestId("settings-remove-trezor-path").waitFor();
};

export const TREZOR_STATES: Record<string, State> = {
  "trezor-account-number": {
    scenario: "no-wallet",
    go: async (page) => {
      await page.getByTestId("onboarding-trezor").click();
      await page.getByTestId("hardware-advanced").locator("summary").click();
      await page.getByTestId("hardware-account").fill("0");
      await page.getByTestId("hardware-connect").click();
      await page.getByTestId("hardware-account-problem").waitFor();
    },
  },
  "trezor-account-path": { scenario: "no-wallet", go: trezorPath },
  "sheet-remove-trezor-unread": { scenario: "trezor", go: removeTrezor(0) },
  "sheet-remove-trezor-account": { scenario: "trezor", go: removeTrezor(1) },
  "sheet-remove-trezor-path": { scenario: "trezor", go: removeTrezor(2) },
  "trezor-already-added": {
    scenario: "trezor",
    go: async (page) => {
      await addAccount3(page);
      await page.getByTestId("onboarding-open").click();
      await page.evaluate(() => void (window.__dwFixture!.world.wallets[1].summary.trezor = false));
      await addAccount3(page);
      await page.getByTestId("onboarding-failure").waitFor();
    },
  },
  "restore-only-trezor": {
    scenario: "restore-holds-restored",
    go: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "addWallet" }));
      await page.getByTestId("onboarding-welcome-text").waitFor();
    },
  },
  "sheet-wipe-trezors": {
    scenario: "trezor",
    go: async (page) => {
      await trezorWallets(page);
      await page.getByTestId("settings-tabs-security").click();
      await page.getByTestId("settings-wipe").click();
      await page.getByTestId("settings-wipe-trezors").waitFor();
    },
  },
};
