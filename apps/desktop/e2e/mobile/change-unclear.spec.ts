import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// A change of what opens the wallet that the disk did not confirm: either the old or the new may open it after a
// restart (docs/design/MOBILE-UNLOCK.md). The sheet says to keep both, and goes on saying it until it is closed.

const NEW = "Fixture pass 42!";

async function newPassphrase(page: Page, testId: string) {
  await page.getByTestId(`${testId}-new`).fill(NEW);
  await page.getByTestId(`${testId}-repeat`).fill(NEW);
  await page.getByTestId(`${testId}-submit`).tap();
}

async function advanced(page: Page, row: string) {
  await page.getByTestId("settings-protection-advanced").tap();
  await page.getByTestId(row).tap();
}

const CHANGES: Record<string, { unlock: string; go: (page: Page) => Promise<void>; sheet: string }> = {
  "PIN to passphrase": {
    unlock: "pin-nobio",
    go: async (page) => {
      await advanced(page, "settings-use-passphrase");
      await enterPin(page, "settings-pin", PIN);
      await newPassphrase(page, "settings-pin-passphrase");
    },
    sheet: "settings-pin",
  },
  "passphrase to PIN": {
    unlock: "passphrase",
    go: async (page) => {
      await advanced(page, "settings-use-pin");
      await page.getByTestId("settings-pin-current-field").fill("demo");
      await page.getByTestId("settings-pin-current-submit").tap();
      await enterPin(page, "settings-pin", PIN);
      await enterPin(page, "settings-pin", PIN);
    },
    sheet: "settings-pin",
  },
  "phone's lock to passphrase": {
    unlock: "device",
    go: async (page) => {
      await page.getByTestId("settings-change-passphrase").tap();
      await newPassphrase(page, "settings-change");
    },
    sheet: "settings-change",
  },
  "passphrase to passphrase": {
    unlock: "passphrase",
    go: async (page) => {
      await page.getByTestId("settings-change-passphrase").tap();
      await page.getByTestId("settings-change-current").fill("demo");
      await newPassphrase(page, "settings-change");
    },
    sheet: "settings-change",
  },
};

for (const [name, change] of Object.entries(CHANGES))
  test(`${name}, not confirmed by the disk: keep both, until the sheet is closed`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&unlock=${change.unlock}`);
    await fromMore(page, "settings-security");
    await page.evaluate(() => void (window.__dwFixture!.world.changeUnclear = true));
    await change.go(page);
    const said = page.getByTestId(`${change.sheet}-unclear`);
    await expect(said).toContainText("Keep both the old and the new PIN or passphrase. Close and reopen the app. If it doesn't accept one, use the other.");
    await expect(page.locator("[data-testid$=pin-keys]")).toHaveCount(0);
    await expect(page.getByTestId(`${change.sheet}-sheet`).locator("input")).toHaveCount(0);
    await expect(page.getByTestId(`${change.sheet}-unclear-close`)).toBeFocused();
    await page.getByTestId(`${change.sheet}-unclear-close`).tap();
    await expect(page.getByTestId(`${change.sheet}-sheet`)).toHaveCount(0);
  });
