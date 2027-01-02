import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";
import { openIdentities } from "./identities";
import { IDENTITY } from "../src/fixture/dashpay";
import { WORK_IDENTITY } from "../src/fixture/identities";

// A username is given to another identity from where the identity's usernames are listed: My
// profile ▸ Usernames and Settings ▸ Advanced ▸ Identities ▸ Keys. Both open the username
// marketplace's transfer sheet. `dashpay-identities`: the main identity holds @alicework (primary)
// and @aliceatwork; Alice's own identity is the wallet's second.

const nameRow = (page: Page, name: string) => page.locator(`[data-testid=profile-name-row][data-name="${name}"]`);
const identityRow = (page: Page, identity: string) => page.locator(`[data-testid=identity-row][data-identity="${identity}"]`);
const sheet = (page: Page) => page.getByTestId("marketplace-transfer-sheet");

async function openProfile(page: Page, theme: (typeof FUNCTIONAL_THEMES)[number] = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-identities", theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("profile-name-row")).toHaveCount(2);
  return errors;
}

async function findRecipient(page: Page, typed: string) {
  await page.getByTestId("marketplace-transfer-recipient").fill(typed);
  await page.getByTestId("marketplace-transfer-next").click();
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`${theme}: My profile offers Transfer on each username, and its sheets pass axe`, async ({ page }) => {
    const errors = await openProfile(page, theme);
    await expect(page.getByRole("button", { name: "Transfer @alicework" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Transfer @aliceatwork" })).toBeVisible();
    await expect(nameRow(page, "aliceatwork").getByRole("button")).toHaveText(["Set as primary", "Transfer"]);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await nameRow(page, "aliceatwork").getByTestId("profile-transfer-name").click();
    await expect(sheet(page).getByRole("heading")).toHaveText("Transfer aliceatwork");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await findRecipient(page, "@marta");
    await expect(sheet(page)).toContainText("Give aliceatwork to @marta?");
    expect(await seriousAxeViolations(page)).toEqual([]);
    // Escape leaves without a transfer.
    await page.keyboard.press("Escape");
    await expect(sheet(page)).toHaveCount(0);
    await expect(page.getByTestId("profile-name-row")).toHaveCount(2);
    expect(errors).toEqual([]);
  });
}

test("My profile: a username is transferred to a user found by name, and leaves the list", async ({ page }) => {
  const errors = await openProfile(page);
  await nameRow(page, "aliceatwork").getByTestId("profile-transfer-name").click();
  await findRecipient(page, "@nobody");
  await expect(page.getByTestId("marketplace-transfer-not-found")).toHaveText("No DashPay user is named @nobody.");
  await findRecipient(page, WORK_IDENTITY);
  await expect(page.getByTestId("marketplace-transfer-not-found")).toHaveText("That identity already owns this username.");
  await findRecipient(page, "@marta");
  await expect(sheet(page)).toContainText("Give aliceatwork to @marta?");
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.marta);
  // Another username stays: nothing says this is the only one.
  await expect(page.getByTestId("marketplace-transfer-last")).toHaveCount(0);
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("toast")).toHaveText("aliceatwork was transferred.");
  await expect(page.getByTestId("profile-name-row")).toHaveCount(1);
  // The button that opened the sheet left with its row: focus stays in the Usernames card.
  await expect(page.getByTestId("profile-marketplace")).toBeFocused();
  await expect(nameRow(page, "alicework").getByTestId("profile-name-primary")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "marketplace_transfer").length)).toBe(1);
  expect(errors).toEqual([]);
});

test("My profile: transferring the primary username makes the other one primary", async ({ page }) => {
  await openProfile(page);
  await nameRow(page, "alicework").getByTestId("profile-transfer-name").click();
  await findRecipient(page, IDENTITY.marta);
  await expect(sheet(page)).toContainText(`Give alicework to ${IDENTITY.marta}?`);
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(page.getByTestId("profile-name-row")).toHaveCount(1);
  await expect(nameRow(page, "aliceatwork").getByTestId("profile-name-primary")).toBeVisible();
  await expect(page.getByTestId("profile-username")).toHaveText("@aliceatwork");
});

test("My profile: giving away the only username says so first, then the profile has none", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-one-username", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await nameRow(page, "alice").getByTestId("profile-transfer-name").click();
  await findRecipient(page, "@marta");
  await expect(page.getByTestId("marketplace-transfer-last")).toHaveText("This is your only username. Without one, nobody can find you by name.");
  await expect(sheet(page).locator(".sheet-warning")).toHaveCount(1);
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(page.getByTestId("profile-name-row")).toHaveCount(0);
  await expect(page.getByTestId("profile-choose-name")).toBeVisible();
  expect(errors).toEqual([]);
});

test("My profile: a transfer the identity's credits can't cover stays in its sheet and says so", async ({ page }) => {
  await openProfile(page);
  await page.evaluate((id) => void (window.__dwFixture!.world.dashpay.identities.find((i) => i.identity === id)!.balance = "1000"), WORK_IDENTITY);
  await nameRow(page, "aliceatwork").getByTestId("profile-transfer-name").click();
  await findRecipient(page, "@marta");
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(page.getByTestId("marketplace-trade-problem")).toHaveText("Your DashPay balance is too low. Top it up and try again.");
  await expect(sheet(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("profile-name-row")).toHaveCount(2);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`${theme}: Settings ▸ Advanced ▸ Identities transfers a username from an identity's detail`, async ({ page }) => {
    test.slow();
    const errors = await openIdentities(page, "dashpay-identities", theme);
    await identityRow(page, WORK_IDENTITY).getByTestId("identity-keys").click();
    await expect(page.getByTestId("identity-name")).toHaveCount(2);
    await expect(page.getByTestId("identity-detail").getByRole("button", { name: "Transfer @alicework" })).toBeVisible();
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    // To the wallet's other identity, by its ID: the name is that identity's at once.
    await page.locator("[data-testid=identity-name]", { hasText: "@aliceatwork" }).getByTestId("identity-transfer-name").click();
    await expect(sheet(page).getByRole("heading")).toHaveText("Transfer aliceatwork");
    // Escape closes the transfer sheet alone; the detail under it stays.
    await page.keyboard.press("Escape");
    await expect(sheet(page)).toHaveCount(0);
    await expect(page.getByTestId("identity-detail")).toBeVisible();
    await page.locator("[data-testid=identity-name]", { hasText: "@aliceatwork" }).getByTestId("identity-transfer-name").click();
    await findRecipient(page, IDENTITY.alice);
    await expect(sheet(page)).toContainText(`Give aliceatwork to ${IDENTITY.alice}?`);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
    await expect(sheet(page)).toHaveCount(0);
    await expect(page.getByTestId("toast")).toHaveText("aliceatwork was transferred.");
    // The detail stays open on what the identity holds now.
    await expect(page.getByTestId("identity-name")).toHaveText(["@aliceworkMain nameTransfer"]);
    await expect(page.getByTestId("identity-detail-close")).toBeFocused();
    await page.getByTestId("identity-detail-close").click();
    await identityRow(page, IDENTITY.alice).getByTestId("identity-keys").click();
    await expect(page.getByTestId("identity-name")).toHaveCount(2);
    await expect(page.getByTestId("identity-detail-names")).toContainText("@aliceatwork");
    expect(errors).toEqual([]);
  });
}

test("My wallets verifies a picked identity, including one without a username, and refreshes the receiving wallet", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-two-wallets", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(({ bob, marta }) => {
    const f = window.__dwFixture!;
    const walletId = f.world.wallets[1].summary.walletId;
    const dp = f.world.dashpayOf![walletId];
    const row = dp.identities[0];
    dp.identities = [
      { ...row, identity: bob, mainName: "bob", names: ["bob"], profile: null },
      { ...row, index: 1, isMain: false, identity: marta, mainName: null, names: [], profile: null },
    ];
    dp.status = { kind: "ready", main: bob };
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "identities" } });
    f.shellCommand({ kind: "navigate", route: "profile" });
  }, IDENTITY);
  await nameRow(page, "alice").getByTestId("profile-transfer-name").click();
  const choices = sheet(page).getByTestId("marketplace-transfer-wallet");
  await expect(choices).toHaveCount(2);
  await expect(choices.first()).toContainText("Savings");
  await expect(choices.first()).toContainText("@bob");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("identity_find"));
  await choices.first().click();
  await expect(choices.last()).toBeDisabled();
  await expect(page.getByTestId("marketplace-transfer-recipient")).not.toBeEditable();
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.bob);
  await sheet(page).getByRole("button", { name: "Back" }).click();
  await choices.last().click();
  await expect(sheet(page)).toContainText("Savings");
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.marta);
  await expect(page.getByTestId("marketplace-transfer-last")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.includes("marketplace_transfer"))).toBe(false);
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(page.getByTestId("profile-choose-name")).toBeVisible();
  await expect.poll(() => page.evaluate(() => {
    const world = window.__dwFixture!.world;
    return world.dashpayOf![world.wallets[1].summary.walletId].identities.map((i) => i.mainName);
  })).toEqual(["bob", "alice"]);
  expect(errors).toEqual([]);
});

test("giving a username to another account of the same wallet says that it ties the two together", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-two-wallets", "light"));
  await page.getByTestId("toolbar").waitFor();
  const own = (bob: string, account: boolean) =>
    page.evaluate(({ bob, account }) => {
      const f = window.__dwFixture!;
      const [first, second] = f.world.wallets;
      const { walletId } = second.summary;
      second.summary = { ...second.summary, account: account ? { walletId: first.summary.walletId, index: 1, walletName: first.summary.name } : null };
      const dp = f.world.dashpayOf![walletId];
      dp.identities = [{ ...dp.identities[0], identity: bob, mainName: "bob", names: ["bob"], profile: null }];
      f.emit({ kind: "walletsChanged", network: f.world.launch.network.dirName });
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "identities" } });
      f.shellCommand({ kind: "navigate", route: "profile" });
    }, { bob, account });
  const linked = page.getByTestId("marketplace-transfer-linked");
  await own(IDENTITY.bob, true);
  await nameRow(page, "alice").getByTestId("profile-transfer-name").click();
  await sheet(page).getByTestId("marketplace-transfer-wallet").first().click();
  await expect(linked).toHaveText("Both accounts are yours. Anyone can see this transfer, and it ties the two accounts together.");
  await sheet(page).getByRole("button", { name: "Back" }).click();
  await findRecipient(page, "@bob");
  await expect(linked).toBeVisible();
  await sheet(page).getByRole("button", { name: "Back" }).click();
  await findRecipient(page, "@marta");
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.marta);
  await expect(linked).toHaveCount(0);
  await page.keyboard.press("Escape");

  await own(IDENTITY.bob, false);
  await nameRow(page, "alice").getByTestId("profile-transfer-name").click();
  await findRecipient(page, "@bob");
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.bob);
  await expect(linked).toHaveCount(0);
});

test("a second identity in this wallet still needs Platform verification", async ({ page }) => {
  await openProfile(page);
  await nameRow(page, "aliceatwork").getByTestId("profile-transfer-name").click();
  const other = sheet(page).getByTestId("marketplace-transfer-wallet");
  await expect(other).toHaveCount(1);
  await expect(other).toContainText("@alice");
  await page.evaluate((id) => {
    window.__dwFixture!.world.dashpay.identities.find((i) => i.identity === id)!.unverified = true;
  }, IDENTITY.alice);
  await other.click();
  await expect(page.getByTestId("marketplace-transfer-not-found")).toContainText("couldn't prove this identity");
  await expect(page.getByTestId("marketplace-transfer-confirm")).toHaveCount(0);
  await findRecipient(page, "marta.dash");
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.marta);
  expect(await page.evaluate(() => window.__dwFixture!.calls.includes("marketplace_transfer"))).toBe(false);
});
