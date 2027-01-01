import type { Page } from "@playwright/test";
import { FIXTURE_FILES } from "../src/fixture/settings";
import { CORE_ONLY_PHRASE, SECOND_PHRASE } from "../src/fixture/vault";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";

// Where the app says what Dash Core can miss when it has the same wallet, in a window and on a phone.

export const ALSO_IN_CORE =
  "If you use this wallet in Dash Core too, Dash Core can miss payments you make here. It can then show too much Dash, and a payment from it may never confirm. Before you pay from Dash Core, unlock the wallet there and choose Window ▸ Repair ▸ Rescan Chain.";

/** In their place for an export as a dumpwallet file. */
export const ONLY_THESE_KEYS =
  "From this file, Dash Core takes only the keys your wallet has now. It won't see Dash at addresses the wallet makes later. To use the wallet in both, export it in another format.";

export const notes = (page: Page) => page.locator('[data-testid$="also-in-core"], [data-testid$="core-note"]');

export const openExport = async (page: Page) => {
  await page.getByTestId("settings-export").click();
  await page.getByTestId("settings-export-sheet").getByRole("note").first().waitFor();
};
export const exportsAs = (page: Page, format: "dumpwallet" | "descriptors" | "walletdat") => page.getByTestId(`settings-export-${format}`).click();
type Go = (page: Page) => Promise<unknown>;
const withPassphrase: Go = async (page) => {
  await page.getByTestId("settings-export-passphrase-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("settings-export-passphrase-submit").click();
};
/** Exports; `answer`: how a phone answers the sheet's prompt. */
export const exported = async (page: Page, answer: Go = withPassphrase) => {
  await answer(page);
  await page.getByTestId("settings-export-done").waitFor();
};

type File = keyof typeof FIXTURE_FILES;
const picks = (page: Page, file: File) => page.evaluate((name) => void (window.__dwFixture!.world.tools.files.open = { name, data: "" }), FIXTURE_FILES[file]);

/** Settings ▸ Backups ▸ Import a wallet file, at what the file is. */
export async function importFile(page: Page, file: File) {
  await page.getByTestId("settings-import-file").click();
  await picks(page, file);
  await page.getByTestId("settings-import-browse").click();
  await page.getByTestId("settings-import-inspect").and(page.locator(":enabled")).click();
  await page.getByTestId("settings-import-kind").waitFor();
}

/** Add wallet ▸ Restore from a file, from its first step, at what the file is. */
export async function restoreFile(page: Page, file: File) {
  await picks(page, file);
  await page.getByTestId("restore-file-choose").click();
  const go = page.getByTestId("restore-file-inspect");
  await page.getByTestId("restore-file-kind").or(go.and(page.locator(":enabled"))).first().waitFor();
  if (await go.isVisible()) await go.click();
  await page.getByTestId("restore-file-kind").waitFor();
}

export const coreOnlyPhrase = (page: Page) => page.getByTestId("restore-input").fill(CORE_ONLY_PHRASE);
export const ordinaryPhrase = (page: Page) => page.getByTestId("restore-input").fill(SECOND_PHRASE);

/** Each place, from where the app starts. `settings`: opens that page of Settings. `answer`: a phone's PIN.
 * `button`: what goes on from there, or what is under the note in a phone's sheet of options. */
export const places = (settings: (page: Page, tab: "backups" | "advanced") => Promise<unknown>, answer?: Go): Record<string, { scenario: string; go: Go; note: string; button: string; says?: string }> => {
  const toRestoreFile = async (page: Page) => {
    if (answer) await page.getByTestId("onboarding-advanced").click();
    await page.getByTestId("onboarding-restore-file").click();
  };
  const toPhrase = (page: Page) => page.getByTestId("onboarding-restore").click();
  return {
    export: {
      scenario: "funded",
      note: "settings-export-core-note",
      button: answer ? "settings-export-passphrase-pin-key-0" : "settings-export-passphrase-submit",
      go: async (page) => (await settings(page, "advanced"), await openExport(page), await exportsAs(page, "walletdat")),
    },
    exported: {
      scenario: "funded",
      note: "settings-export-done-core-note",
      button: "settings-export-close",
      go: async (page) => (await settings(page, "advanced"), await openExport(page), await exportsAs(page, "descriptors"), await exported(page, answer)),
    },
    "export-dumpwallet": {
      scenario: "funded",
      note: "settings-export-core-note",
      button: answer ? "settings-export-passphrase-pin-key-0" : "settings-export-passphrase-submit",
      says: ONLY_THESE_KEYS,
      go: async (page) => (await settings(page, "advanced"), await openExport(page)),
    },
    import: {
      scenario: "funded",
      note: "settings-import-also-in-core",
      button: "settings-import-run",
      go: async (page) => (await settings(page, "backups"), await importFile(page, "walletDatBdb")),
    },
    "import-keys": { scenario: "funded", note: "settings-keys-also-in-core", button: "settings-keys-import", go: async (page) => (await settings(page, "backups"), await page.getByTestId("settings-import-keys").click()) },
    "restore-file": { scenario: "no-wallet", note: "restore-file-also-in-core", button: "restore-file-restore", go: async (page) => (await toRestoreFile(page), await restoreFile(page, "walletDat")) },
    "restore-phrase": {
      scenario: "no-wallet",
      note: "restore-also-in-core",
      button: "restore-finish",
      go: async (page) => (await toPhrase(page), await coreOnlyPhrase(page), await page.getByTestId("restore-core-confirm").check()),
    },
    "restore-option": {
      scenario: "no-wallet",
      note: "restore-option-also-in-core",
      button: answer ? "restore-scan-height" : "restore-finish",
      go: async (page) => (await toPhrase(page), await ordinaryPhrase(page), await page.getByTestId("restore-advanced").click(), await page.getByTestId("restore-core-compat").check()),
    },
  };
};
