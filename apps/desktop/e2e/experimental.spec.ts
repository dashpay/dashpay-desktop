import { expect, test } from "@playwright/test";
import { fixtureUrl, FUNCTIONAL_THEMES } from "./helpers";

for (const theme of FUNCTIONAL_THEMES) {
  test(`Settings ▸ Advanced exposes experimental overrides on mainnet with risk confirmation and persists changes (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-settings").click();
    await page.getByTestId("settings-tabs-advanced").click();

    const card = page.getByTestId("settings-experimental");
    await expect(card).toBeVisible();
    await expect(page.getByTestId("settings-experimental-mainnet-warning")).toBeVisible();
    await expect(page.getByTestId("settings-experimental-active-warning")).toHaveCount(0);
    await expect(page.getByTestId("settings-experimental-note-coinjoinConversions")).toContainText("link");
    await expect(page.getByTestId("settings-experimental-note-identityToPlatformAddresses")).toHaveText("Not yet reviewed for mainnet.");

    const protx = page.getByTestId("settings-experimental-protxSending");
    const shared = page.getByTestId("settings-experimental-sharedMasternodeSends");
    const coinjoin = page.getByTestId("settings-experimental-coinjoinConversions");
    const identityToPlatform = page.getByTestId("settings-experimental-identityToPlatformAddresses");
    const platformSends = page.getByTestId("settings-experimental-platformAddressSends");
    const shieldedSpends = page.getByTestId("settings-experimental-shieldedSpends");
    const ctxReq = page.getByTestId("settings-experimental-ctxRequestPay");
    const reset = page.getByTestId("settings-experimental-reset");

    // Mainnet defaults: protx/shared/coinjoin/identityToPlatform off, platformAddressSends/shieldedSpends/ctxRequestPay on.
    await expect(protx).not.toBeChecked();
    await expect(shared).not.toBeChecked();
    await expect(coinjoin).not.toBeChecked();
    await expect(identityToPlatform).not.toBeChecked();
    await expect(ctxReq).toBeChecked();
    await expect(platformSends).toBeChecked();
    await expect(shieldedSpends).toBeChecked();
    await expect(reset).toBeDisabled();
    await expect(page.getByTestId("settings-experimental-state-protxSending")).toHaveText("Default: off");
    await expect(page.getByTestId("settings-experimental-state-shieldedSpends")).toHaveText("Default: on");

    // Turning a mainnet default-off feature ON requires confirmation; Cancel leaves it off.
    await coinjoin.click();
    const confirmSheet = page.getByTestId("settings-experimental-confirm");
    await expect(confirmSheet).toBeVisible();
    await expect(confirmSheet).toContainText("coordinator can link");
    await page.getByTestId("settings-experimental-confirm-cancel").click();
    await expect(confirmSheet).toHaveCount(0);
    await expect(coinjoin).not.toBeChecked();
    await expect(page.getByTestId("settings-experimental-active-warning")).toHaveCount(0);

    // Confirming enables the mainnet override and displays the persistent active-override warning.
    await protx.click();
    await expect(confirmSheet).toBeVisible();
    await expect(confirmSheet).toContainText("issue 438");
    await page.getByTestId("settings-experimental-confirm-confirm").click();
    await expect(confirmSheet).toHaveCount(0);
    await expect(protx).toBeChecked();
    await expect(page.getByTestId("settings-experimental-state-protxSending")).toHaveText("Overridden");
    await expect(page.getByTestId("settings-experimental-active-warning")).toBeVisible();
    await expect(reset).toBeEnabled();

    // Turning a mainnet default-on feature OFF saves immediately with no confirmation.
    await shieldedSpends.uncheck();
    await expect(confirmSheet).toHaveCount(0);
    await expect(shieldedSpends).not.toBeChecked();
    await expect(page.getByTestId("settings-experimental-state-shieldedSpends")).toHaveText("Overridden");

    // Restore defaults resets both back to mainnet defaults without confirmation.
    await reset.click();
    await expect(protx).not.toBeChecked();
    await expect(shieldedSpends).toBeChecked();
    await expect(page.getByTestId("settings-experimental-state-protxSending")).toHaveText("Default: off");
    await expect(page.getByTestId("settings-experimental-state-shieldedSpends")).toHaveText("Default: on");
    await expect(page.getByTestId("settings-experimental-active-warning")).toHaveCount(0);
    await expect(reset).toBeDisabled();
  });
}

test("Settings ▸ Advanced exposes testnet defaults and lets features be overridden off with settings-aware copy", async ({ page }) => {
  await page.goto(fixtureUrl("sh-capability-active", "light", "&network=testnet"));
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-advanced").click();

  await expect(page.getByTestId("settings-experimental-mainnet-warning")).toHaveCount(0);
  const protx = page.getByTestId("settings-experimental-protxSending");
  const shared = page.getByTestId("settings-experimental-sharedMasternodeSends");
  const ctxReq = page.getByTestId("settings-experimental-ctxRequestPay");

  // On testnet these default to ON.
  await expect(protx).toBeChecked();
  await expect(shared).toBeChecked();
  await expect(ctxReq).toBeChecked();
  await expect(page.getByTestId("settings-experimental-state-sharedMasternodeSends")).toHaveText("Default: on");

  // Override shared masternodes OFF on testnet.
  await shared.uncheck();
  await expect(shared).not.toBeChecked();
  await expect(page.getByTestId("settings-experimental-state-sharedMasternodeSends")).toHaveText("Overridden");

  // Masternodes ▸ Shared landing explains it is disabled in Settings (not a mainnet restriction).
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-off")).toContainText("Disabled in Settings for this network.");
  await page.getByTestId("sh-start").getByRole("button", { name: "Close" }).click();

  // Toggle back ON clears the override without confirmation.
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-advanced").click();
  await shared.check();
  await expect(page.getByTestId("settings-experimental-confirm")).toHaveCount(0);
  await expect(page.getByTestId("settings-experimental-state-sharedMasternodeSends")).toHaveText("Default: on");
  await expect(page.getByTestId("settings-experimental-reset")).toBeDisabled();
});

test("Overriding shared masternode sends on mainnet enables shared setup in Masternodes", async ({ page }) => {
  await page.goto(fixtureUrl("sh-capability-active", "light", "&network=mainnet"));
  // On mainnet by default, shared setup is held off.
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-off")).toBeVisible();
  await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeDisabled();
  await page.getByTestId("sh-start").getByRole("button", { name: "Close" }).click();

  // Enable shared masternode transactions in Settings ▸ Advanced (with mainnet confirmation).
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-advanced").click();
  await page.getByTestId("settings-experimental-sharedMasternodeSends").click();
  await page.getByTestId("settings-experimental-confirm-confirm").click();

  // Return to Masternodes: shared setup is now unlocked on mainnet.
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-off")).toHaveCount(0);
  await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeEnabled();
});

test("Disabling Platform address transfers on mainnet shows Settings-disabled copy on Receive", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-advanced").click();
  await page.getByTestId("settings-experimental-platformAddressSends").uncheck();
  await expect(page.getByTestId("settings-experimental-active-warning")).toHaveCount(0);

  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("platform-receive-toggle").click();
  await expect(page.getByTestId("platform-receive-mainnet-off")).toHaveText("Disabled in Settings for this network.");
});
