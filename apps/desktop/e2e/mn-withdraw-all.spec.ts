import { expect, test, type Page } from "@playwright/test";
import { CLUB, DEPOT, EVONODE_KEY_FILE, EXITED, GUILD, KEY_DEPOT_OWNER, KEY_EXITED_OWNER, KEY_PAYOUT } from "../src/fixture/masternodes";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";

const shots = process.env.DW_ROUTE_SHOTS;
/** Both themes when the run writes the pull request's screenshots. */
const THEMES = shots ? (["light", "dark"] as const) : FUNCTIONAL_THEMES;

async function open(page: Page, theme: "light" | "dark", scenario: string) {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("sidebar-masternodes").click();
  return errors;
}

async function shot(page: Page, name: string, theme: string) {
  if (!shots || test.info().project.name !== "chromium") return;
  await fontsReady(page);
  await page.screenshot({ path: `${shots}/${name}-${theme}.png`, animations: "disabled" });
}

const menu = async (page: Page, item: "import" | "withdrawAll") => {
  await page.getByTestId("mn-page-more").click();
  await page.getByTestId(`mn-page-more-${item}`).click();
};

const calls = (page: Page, name: string) => page.evaluate((command) => window.__dwFixture!.calls.filter((call) => call === command).length, name);
const withdrawals = (page: Page) => page.evaluate(() => window.__dwFixture!.world.masternodes.withdrawals);

for (const theme of THEMES) {
  test(`keys of three evonodes are imported at once and all rewards withdrawn with one confirmation ${theme}`, async ({ page }) => {
    const errors = await open(page, theme, "mn-evonodes");
    await menu(page, "import");
    const sheet = page.getByTestId("mn-import-keys-sheet");
    await expect(sheet.getByTestId("mn-import-keys-submit")).toBeDisabled();
    await shot(page, "import", theme);
    await sheet.getByTestId("mn-import-keys-input").fill(EVONODE_KEY_FILE);
    await shot(page, "import-pasted", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet.getByTestId("mn-import-keys-submit").click();
    await expect(sheet.getByTestId("mn-import-result")).toHaveText("Keys added for 3 masternodes.");
    await expect(sheet.getByTestId("mn-import-problems")).toContainText("Line 6: not a private key for this network.");
    await shot(page, "imported", theme);
    for (const secret of [KEY_PAYOUT, KEY_DEPOT_OWNER]) expect(await page.evaluate(() => window.__dwCachedText!())).not.toContain(secret);
    await sheet.getByTestId("mn-import-withdraw").click();

    const all = page.getByTestId("mn-withdraw-all");
    await expect(all.getByTestId(`mn-withdraw-all-node-${CLUB}`)).toContainText("0.42");
    await expect(all.getByTestId(`mn-withdraw-all-node-${DEPOT}`)).toContainText("1.18");
    await expect(all.getByTestId(`mn-withdraw-all-node-${GUILD}`)).toContainText("0.675");
    await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("2.275");
    await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("3 evonodes");
    // Guild signs with its owner key; no warning is shown merely because its payout address is unknown.
    await expect(all.getByTestId(`mn-withdraw-all-node-${GUILD}`)).toContainText("owner key");
    await expect(all.getByTestId(`mn-withdraw-all-node-${GUILD}`)).not.toContainText("not checked");
    await expect(all.getByTestId("mn-withdraw-all-p2sh")).toHaveCount(0);
    await expect(all.getByTestId("mn-withdraw-all-next")).toBeEnabled();
    await shot(page, "choose", theme);
    await all.getByTestId("mn-withdraw-all-to-wallet").click();
    await expect(all.getByTestId("mn-withdraw-all-owner-fixed")).toContainText("1 evonode signs with its owner key");
    await shot(page, "to-wallet", theme);
    await all.getByTestId("mn-withdraw-all-next").click();
    const review = all.getByTestId("mn-withdraw-all-review");
    await expect(review).toContainText("2.275");
    await all.getByTestId("mn-withdraw-all-passphrase").waitFor();
    await shot(page, "review", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await all.getByTestId("mn-withdraw-all-passphrase").fill(FIXTURE_PASSPHRASE);
    await all.getByTestId("mn-withdraw-all-send").click();
    await expect(all.getByTestId("mn-withdraw-all-progress")).toHaveText("3 of 3 withdrawals sent.");
    for (const hash of [CLUB, DEPOT, GUILD]) await expect(all.getByTestId(`mn-withdraw-all-result-${hash}`)).toHaveAttribute("data-status", "sent");
    await shot(page, "sent", theme);
    // One credential check for the three grants, each spent on its own evonode.
    expect(await calls(page, "authorize_set")).toBe(1);
    expect(await calls(page, "authorize")).toBe(0);
    const records = await withdrawals(page);
    expect(records.map((record) => [record.proTxHash, record.key, record.credits])).toEqual([[CLUB, "payout", "42000000000"], [DEPOT, "payout", "118000000000"], [GUILD, "owner", "67500000000"]]);
    // The payout keys pay this wallet; Guild's owner key pays its registered payout address.
    expect(records[0].destination).toBe(records[1].destination);
    expect(records[2].destination).not.toBe(records[0].destination);
    await all.getByTestId("mn-withdraw-all-done").click();
    await expect(all).toHaveCount(0);
    // Each evonode's own Withdraw rewards shows its withdrawal.
    await page.getByTestId(`mn-row-${DEPOT}`).click();
    await page.getByTestId("mn-withdraw-open").click();
    await expect(page.getByTestId("mn-withdraw-sent").first()).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`a locked vault imports no key and starts no withdrawal ${theme}`, async ({ page }) => {
    await open(page, theme, "mn-track-voting-locked");
    await menu(page, "import");
    await expect(page.getByTestId("mn-import-keys-locked")).toContainText("Unlock to import keys.");
    await expect(page.getByTestId("mn-import-keys-input")).toHaveCount(0);
    await shot(page, "import-locked", theme);
    await page.keyboard.press("Escape");
    await menu(page, "withdrawAll");
    await expect(page.getByTestId("mn-withdraw-all-locked")).toContainText("Unlock to check");
    await expect(page.getByTestId("mn-withdraw-all-next")).toHaveCount(0);
    await shot(page, "all-locked", theme);
  });

  test(`an empty My masternodes starts from a key list ${theme}`, async ({ page }) => {
    await open(page, theme, "mn-empty");
    await expect(page.getByTestId("mn-empty-import")).toBeVisible();
    await shot(page, "empty", theme);
    await page.getByTestId("mn-empty-import").click();
    await expect(page.getByTestId("mn-import-keys-input")).toBeFocused();
  });

  test(`a known P2SH payout blocks only that owner-key evonode and warns clearly ${theme}`, async ({ page }) => {
    const errors = await open(page, theme, "mn-evonodes-keys");
    await page.evaluate((hash) => { window.__dwFixture!.world.masternodes.p2shPayouts = [hash]; }, GUILD);
    await page.getByTestId("mn-summary-withdraw-all").click();
    const all = page.getByTestId("mn-withdraw-all");
    const guildRow = all.getByTestId(`mn-withdraw-all-node-${GUILD}`);
    await expect(guildRow).toContainText("Blocked");
    await expect(guildRow).toContainText("registered payout address is P2SH");
    await expect(guildRow.getByRole("checkbox")).toBeDisabled();
    await expect(guildRow.getByRole("checkbox")).not.toBeChecked();
    const warning = all.getByTestId("mn-withdraw-all-p2sh");
    await expect(warning).toContainText("Withdrawal blocked for Evonode 6e6e6e6e");
    await expect(warning).toContainText("Your rewards are safe on Platform.");
    await expect(warning).toContainText("Change its registered payout address to a regular Dash address first");
    await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("2 evonodes");
    await expect(all.getByTestId("mn-withdraw-all-next")).toBeEnabled();
    await shot(page, "p2sh-blocked", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    // Unchecking the remaining healthy evonodes leaves nothing selectable, so Review stays disabled.
    await all.getByTestId(`mn-withdraw-all-node-${CLUB}`).getByRole("checkbox").uncheck();
    await all.getByTestId(`mn-withdraw-all-node-${DEPOT}`).getByRole("checkbox").uncheck();
    await expect(all.getByTestId("mn-withdraw-all-next")).toBeDisabled();
    expect(errors).toEqual([]);
  });

  test(`a newer Platform leaves out the owner-key evonode only ${theme}`, async ({ page }) => {
    const errors = await open(page, theme, "mn-evonodes-keys");
    await page.evaluate(() => { window.__dwFixture!.world.masternodes.newerPlatform = true; });
    await page.getByTestId("mn-summary-withdraw-all").click();
    const all = page.getByTestId("mn-withdraw-all");
    const guildRow = all.getByTestId(`mn-withdraw-all-node-${GUILD}`);
    await expect(guildRow).toContainText("Update DashPay Desktop to use the owner key");
    await expect(guildRow.getByRole("checkbox")).toBeDisabled();
    await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("2 evonodes");
    await shot(page, "newer-platform", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("a key file the app reads itself imports the same keys, and the summary offers the withdrawal", async ({ page }) => {
  const errors = await open(page, "light", "mn-evonodes");
  await menu(page, "import");
  await page.getByTestId("mn-import-keys-file").click();
  await expect(page.getByTestId("mn-import-result")).toHaveText("Keys added for 3 masternodes.");
  expect(await calls(page, "mn_import_keys_file")).toBe(1);
  expect(await calls(page, "mn_import_keys")).toBe(0);
  await page.getByTestId("mn-import-done").click();
  await expect(page.getByTestId("mn-import-keys-sheet")).toHaveCount(0);
  // The first masternode a key was added for is shown, and three evonodes offer the withdrawal beside the summary.
  await expect(page.getByTestId(`mn-row-${CLUB}`)).toHaveAttribute("aria-current", "true");
  await page.getByTestId("mn-summary-withdraw-all").click();
  await expect(page.getByTestId("mn-withdraw-all-total")).toContainText("3 evonodes");
  expect(errors).toEqual([]);
});

test("the same list again adds nothing, and what could not be placed is named by its line", async ({ page }) => {
  await open(page, "light", "mn-evonodes-keys");
  await menu(page, "import");
  await page.getByTestId("mn-import-keys-input").fill(`${EVONODE_KEY_FILE}\n${KEY_PAYOUT}:${DEPOT}\n${KEY_PAYOUT}:${"ab".repeat(32)}`);
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-result")).toHaveText("No key was added. 4 keys were already added.");
  const problems = page.getByTestId("mn-import-problems");
  await expect(problems).toContainText("Line 6: not a private key for this network.");
  await expect(problems).toContainText("Line 7: not an active owner, voting or payout key of this masternode.");
  await expect(problems).toContainText("Line 8: no masternode found with this ProTx hash.");
  await expect(page.getByTestId("mn-import-withdraw")).toHaveCount(0);
});

test("an evonode whose rewards changed after the review is left out, and can be taken again", async ({ page }) => {
  await open(page, "light", "mn-evonodes-keys");
  await page.getByTestId("mn-summary-withdraw-all").click();
  const all = page.getByTestId("mn-withdraw-all");
  await all.getByTestId("mn-withdraw-all-next").click();
  await all.getByTestId("mn-withdraw-all-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.evaluate((hash) => { window.__dwFixture!.world.masternodes.credits[hash] = "118000001000"; }, DEPOT);
  await all.getByTestId("mn-withdraw-all-send").click();
  await expect(all.getByTestId("mn-withdraw-all-progress")).toHaveText("2 of 3 withdrawals sent.");
  await expect(all.getByTestId(`mn-withdraw-all-result-${DEPOT}`)).toContainText("Not sent: its details changed");
  expect((await withdrawals(page)).map((record) => record.proTxHash)).toEqual([CLUB, GUILD]);
  await all.getByTestId("mn-withdraw-all-again").click();
  // Only what was not sent is offered again: the two sent ones are still being checked.
  await expect(all.getByTestId(`mn-withdraw-all-node-${DEPOT}`).getByRole("checkbox")).toBeChecked();
  await expect(all.getByTestId(`mn-withdraw-all-node-${CLUB}`)).toContainText("An earlier withdrawal is still being checked");
  await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("1 evonode");
  await all.getByTestId("mn-withdraw-all-next").click();
  await all.getByTestId("mn-withdraw-all-passphrase").fill(FIXTURE_PASSPHRASE);
  await all.getByTestId("mn-withdraw-all-send").click();
  await expect(all.getByTestId("mn-withdraw-all-progress")).toHaveText("1 of 1 withdrawal sent.");
  expect((await withdrawals(page)).map((record) => [record.proTxHash, record.credits])).toEqual([[CLUB, "42000000000"], [GUILD, "67500000000"], [DEPOT, "118000001000"]]);
});

test("an address that is no Dash address sends nothing, and an unticked evonode is left out", async ({ page }) => {
  await open(page, "light", "mn-evonodes-keys");
  await page.getByTestId("mn-summary-withdraw-all").click();
  const all = page.getByTestId("mn-withdraw-all");
  await all.getByTestId(`mn-withdraw-all-node-${GUILD}`).getByRole("checkbox").uncheck();
  await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("2 evonodes");
  await all.getByTestId("mn-withdraw-all-to-other").click();
  await expect(all.getByTestId("mn-withdraw-all-next")).toBeDisabled();
  await all.getByTestId("mn-withdraw-all-address").fill("not an address");
  await all.getByTestId("mn-withdraw-all-next").click();
  await expect(all.getByTestId("mn-withdraw-all-error")).toContainText("valid Dash address");
  expect(await calls(page, "authorize_set")).toBe(0);
  expect(await withdrawals(page)).toEqual([]);
});

test("an evonode that left the list is imported by its key and its remaining rewards withdrawn", async ({ page }) => {
  const errors = await open(page, "light", "mn-evonode-exited");
  await menu(page, "import");
  // Its hash is no masternode the wallet knows: it is looked up on Platform only once the user says it is a hash.
  await page.getByTestId("mn-import-keys-input").fill(`${KEY_EXITED_OWNER}:${EXITED}`);
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-result")).toHaveText("No key was added.");
  await expect(page.getByTestId("mn-import-problems")).toContainText("Line 1: no masternode found with this ProTx hash. For a masternode that left the masternode list, write the line as WIF key:ProTx hash and tick");
  await page.getByTestId("mn-import-done").click();
  await menu(page, "import");
  await page.getByTestId("mn-import-keys-input").fill(`${KEY_EXITED_OWNER}:${EXITED}`);
  await page.getByTestId("mn-import-keys-unlisted").check();
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-result")).toHaveText("Keys added for 1 masternode.");
  await page.getByTestId("mn-import-done").click();
  // Its own pane offers Withdraw rewards although the list names no evonode here.
  await page.getByTestId(`mn-row-${EXITED}`).click();
  await expect(page.getByTestId("mn-key-added-owner")).toBeVisible();
  await expect(page.getByTestId("mn-withdraw-open")).toBeVisible();
  await menu(page, "withdrawAll");
  const all = page.getByTestId("mn-withdraw-all");
  await expect(all.getByTestId(`mn-withdraw-all-node-${EXITED}`)).toContainText("0.093");
  await expect(all.getByTestId(`mn-withdraw-all-node-${CLUB}`)).toHaveCount(0);
  await all.getByTestId("mn-withdraw-all-next").click();
  await all.getByTestId("mn-withdraw-all-passphrase").fill(FIXTURE_PASSPHRASE);
  await all.getByTestId("mn-withdraw-all-send").click();
  await expect(all.getByTestId("mn-withdraw-all-progress")).toHaveText("1 of 1 withdrawal sent.");
  expect((await withdrawals(page)).map((record) => [record.proTxHash, record.key])).toEqual([[EXITED, "owner"]]);
  expect(errors).toEqual([]);
});

test("when every evonode is blocked by a known P2SH payout, withdrawal cannot proceed", async ({ page }) => {
  await open(page, "light", "mn-evonodes-keys");
  await page.evaluate(({ club, depot, guild }) => {
    const m = window.__dwFixture!.world.masternodes;
    m.attached[club] = [{ role: "owner", keyId: m.expected[club].owner!, check: "unchecked" }];
    m.attached[depot] = m.attached[depot].filter((key) => key.role !== "payout");
    m.p2shPayouts = [club, depot, guild];
  }, { club: CLUB, depot: DEPOT, guild: GUILD });
  await page.getByTestId("mn-summary-withdraw-all").click();
  const all = page.getByTestId("mn-withdraw-all");
  await expect(all.getByTestId("mn-withdraw-all-p2sh")).toContainText("Withdrawal blocked for 3 evonodes");
  await expect(all.getByTestId("mn-withdraw-all-p2sh")).toContainText("Evonode c1c1c1c1");
  await expect(all.getByTestId("mn-withdraw-all-p2sh")).toContainText("Evonode d7d7d7d7");
  await expect(all.getByTestId("mn-withdraw-all-p2sh")).toContainText("Evonode 6e6e6e6e");
  for (const hash of [CLUB, DEPOT, GUILD]) {
    const box = all.getByTestId(`mn-withdraw-all-node-${hash}`).getByRole("checkbox");
    await expect(box).toBeDisabled();
    await expect(box).not.toBeChecked();
  }
  await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("0 evonodes");
  await expect(all.getByTestId("mn-withdraw-all-next")).toBeDisabled();
  expect(await calls(page, "authorize_set")).toBe(0);
});
