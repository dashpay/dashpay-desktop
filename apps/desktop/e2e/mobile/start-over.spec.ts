import { expect, test, type Page } from "./base";
import { FIXTURE_WALLET_ID } from "../../src/fixture/scenarios";
import { MAIN_PHRASE } from "../../src/fixture/vault";
import { seriousAxeViolations } from "../axe";
import { fixtureUrl, trackPageErrors } from "../helpers";
import { seedSwaps } from "../hiddenSwaps";
import { fromMore, horizontalOverflow, keysGone, leaveAndReturn, openPhone } from "./phone";
import { enterPin } from "./pin";

// The phone lost the key of a locked wallet, and its owner has no recovery phrase
// (docs/design/MOBILE-UNLOCK.md, "No recovery phrase"): an empty vault under a new PIN takes the old
// one's place, and the wallet stays, watch-only, until its file, keys or phrase is added.

const NEW = "246810";
const world = <T,>(page: Page, read: string) => page.evaluate(`window.__dwFixture.world.${read}`) as Promise<T>;
const entry = (page: Page) => page.getByTestId("lock-start-over");
const sheet = (page: Page) => page.getByTestId("start-over");

/** Locked, with the PIN's key gone. */
async function lockLost(page: Page, extra = "") {
  await openPhone(page, "funded", "light", `&unlock=pin-nobio${extra}`);
  await page.evaluate(() => {
    const { world: w } = window.__dwFixture!;
    w.phone!.pinInvalidated = true;
    w.phraseBackups = Object.fromEntries(w.lock.walletsWithSecrets.map((id) => [id, "pending" as const]));
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
}

async function startOver(page: Page) {
  await entry(page).tap();
  await page.getByTestId("start-over-continue").tap();
  await enterPin(page, "start-over-pin", NEW);
  await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
  await enterPin(page, "start-over-pin", NEW);
}

test.describe.configure({ timeout: 120_000 });

test("without a recovery phrase a new PIN opens the app, and the wallet waits for its keys", async ({ page }) => {
  const errors = trackPageErrors(page);
  await lockLost(page);
  await expect(page.getByTestId("lock-forgot")).toBeVisible();
  await expect(entry(page)).toHaveText("No recovery phrase?");
  await entry(page).tap();
  const facts = page.getByTestId("start-over-facts");
  for (const words of ["Your Dash isn't lost", "file, keys or recovery phrase", "masternode keys", "until you wipe the wallet"]) await expect(facts).toContainText(words);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await expect(sheet(page)).toHaveCount(0);

  const prompts = await world<number>(page, "phone.prompts");
  await startOver(page);
  await expect(page.getByTestId("start-over-done")).toBeVisible();
  expect(await world<number>(page, "phone.prompts")).toBe(prompts + 1);
  await page.getByTestId("start-over-later").tap();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  expect(await world<boolean>(page, "wallets[0].summary.watchOnly")).toBe(true);
  // No phrase is offered for a wallet that has none here.
  await expect(page.getByTestId("home-phrase-backup")).toHaveCount(0);
  await expect(page.locator(".is-backup-tile")).toHaveCount(0);
  await leaveAndReturn(page);
  await expect(page.getByTestId("lost-pin")).toHaveCount(0);
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
  await expect(entry(page)).toHaveCount(0);
  await enterPin(page, "lock-pin", NEW);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  // Wipe says that the old wallet data goes too.
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-change-pin")).toBeVisible();
  await expect(page.locator("[data-testid=settings-backup-phrase], [data-testid=settings-security-recovery-phrase]")).toHaveCount(0);
  await page.getByTestId("settings-wipe").tap();
  await expect(page.getByTestId("settings-wipe-keeps-copies")).toHaveText("An earlier copy of your wallet data, kept by a restore or a start over, is deleted too.");
  expect(errors).toEqual([]);
});

/** What the locked app finds in its own backup folder. */
const backups = (page: Page, found: "here" | "unknown" | "none") =>
  page.evaluate((found) => {
    const { settings } = window.__dwFixture!.world;
    if (found === "none") settings.backups = [];
    settings.backupsUnread = found === "unknown";
  }, found);
const said = (page: Page) => page.getByTestId("start-over-backup");
const LOOK = "Look for an earlier backup under Settings ▸ Backups. A passphrase the wallet had before may open it.";
/** Back in the app until the sheet says `text` of an earlier backup, or nothing: the page reads the status again on its
 * `visibilitychange`, unless a read is under way. */
const saysOnReturn = (page: Page, text: string | null) =>
  expect(async () => {
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
    if (text === null) await expect(said(page)).toHaveCount(0, { timeout: 1_000 });
    else await expect(said(page)).toHaveText(text, { timeout: 1_000 });
  }).toPass();

test("an earlier backup in the app is named before and after a start over", async ({ page }) => {
  await lockLost(page);
  await entry(page).tap();
  await expect(page.getByTestId("start-over-facts")).toContainText("recovery phrase, or an earlier backup. Without one of them, nobody can move the Dash.");
  await expect(said(page)).toHaveText("There is an earlier backup in the app. A passphrase the wallet had before may open it. One made while the wallet had a PIN can't be opened.");
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await startOver(page);
  await expect(page.getByTestId("start-over-done-backup")).toHaveText(LOOK);
  await page.getByTestId("start-over-later").tap();
  await fromMore(page, "settings-backups");
  await page.getByTestId("listed-backup").first().tap();
  await expect(page.getByTestId("listed-backup-restore")).toBeEnabled();
});

test("without an earlier backup none is named, and one that can't be looked for is not denied", async ({ page }) => {
  await lockLost(page);
  await backups(page, "none");
  await entry(page).tap();
  await saysOnReturn(page, null);
  await expect(page.getByTestId("start-over-facts")).toContainText("file, keys or recovery phrase. Without one of them");
  await backups(page, "unknown");
  await saysOnReturn(page, "The backups in the app can't be read right now, so the app can't tell whether an earlier one is there.");
  await expect(page.getByTestId("start-over-facts")).toContainText("or an earlier backup.");
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await startOver(page);
  await expect(page.getByTestId("start-over-done-backup")).toHaveText(LOOK);
});

test("the way by hand says that deleting the app deletes the earlier backup", async ({ page }) => {
  await lockLost(page);
  await page.evaluate(() => void (window.__dwFixture!.world.phone!.osTooOld = true));
  await entry(page).tap();
  await saysOnReturn(page, "There is an earlier backup in the app. Once the app is open again, a passphrase the wallet had before may open it. One made while the wallet had a PIN can't be opened. Deleting the app deletes the backup.");
  await backups(page, "none");
  await saysOnReturn(page, null);
  await expect(sheet(page)).toContainText("Don't delete it unless you can bring back every wallet in it.");
});

test("the page says that it is working while the phone asks and the answer is out", async ({ page }) => {
  await lockLost(page, "&prompt=hold");
  await startOver(page);
  await expect(page.getByTestId("start-over-working")).toBeVisible();
  await expect(page.getByTestId("start-over-pin-keys")).toBeHidden();
  await expect(sheet(page).getByRole("button", { name: "Close" })).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.answerPrompt("ok"));
  await expect(page.getByTestId("start-over-done")).toBeVisible();
  await expect(page.getByTestId("start-over-working")).toHaveCount(0);
});

test("Add wallet opens the ways to add one", async ({ page }) => {
  await lockLost(page);
  await startOver(page);
  await page.getByTestId("start-over-add").tap();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("onboarding")).toBeVisible();
});

test("the wallet's own phrase gives it its keys back", async ({ page }) => {
  await lockLost(page);
  await startOver(page);
  await page.getByTestId("start-over-add").tap();
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await expect(page.getByTestId("onboarding")).toHaveCount(0, { timeout: 20_000 });
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  expect(await world<number>(page, "wallets.length")).toBe(1);
  expect(await world<boolean>(page, "wallets[0].summary.watchOnly")).toBe(false);
});

test("until its keys are back the wallet says what waits for them, and offers nothing that can only fail", async ({ page }) => {
  await lockLost(page, "&network=mainnet");
  await startOver(page);
  await page.getByTestId("start-over-later").tap();
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  // What the old keys sealed can't be read.
  await page.evaluate(() => {
    for (const c of ["dex_orders", "gift_card_account", "ctx_gift_card_account", "bitrefill_gift_card_account", "bitrefill_gift_card_orders", "cardsrelay_gift_card_account"] as const) window.__dwFixture!.fail(c, "rpc");
  });
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  await expect(page.getByTestId("transfer-sheet")).toContainText("Add this wallet's keys first.");
  await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).tap();
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await expect(page.getByTestId("dex-orders-sealed")).toHaveText("Add this wallet's keys to see its swaps.");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "receive" }));
  await expect(page.getByTestId("receive-address").first()).toBeVisible();
  await expect(page.getByTestId("receive-verify")).toHaveCount(0);
});

test("a payment, a username and a top-up that wait for the keys can't be tapped, and say why", async ({ page }) => {
  const why = "Add this wallet's keys first.";
  await openPhone(page, "two-step-ready");
  await page.locator('[data-txid="route:route-1"]').tap();
  await expect(page.getByTestId("route-sheet-finish")).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("route-sheet-finish")).toBeDisabled();
  await expect(page.getByTestId("route-sheet")).toContainText(why);
  await expect(page.getByTestId("route-sheet-cancel")).toBeEnabled();
  await page.getByTestId("route-sheet").getByRole("button", { name: "Close" }).tap();
  await page.getByTestId("breakdown-core").tap();
  const row = page.getByTestId("route-finish-row");
  await expect(row.getByTestId("route-finish")).toBeDisabled();
  await expect(row).toContainText(why);
  expect(await row.evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0);
  expect(await horizontalOverflow(page)).toEqual([]);

  await page.goto("about:blank");
  await openPhone(page, "dashpay-registering-paused");
  await expect(page.getByTestId("dashpay-card-action")).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("dashpay-card-action")).toBeDisabled();
  await expect(page.getByTestId("dashpay-card-lines")).toContainText(why);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await expect(page.getByTestId("registration-continue")).toBeDisabled();
  await expect(page.getByTestId("registration-keyless")).toHaveText(why);

  await page.goto("about:blank");
  await openPhone(page, "dashpay-registered");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await page.getByTestId("profile-balance-row").tap();
  await expect(page.getByTestId("profile-top-up")).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("profile-top-up")).toBeDisabled();
  await expect(page.getByTestId("profile-withdraw")).toBeDisabled();
  await expect(page.getByTestId("profile-top-up-reason")).toHaveText(why);
});

test("coins in CoinJoin wait for the keys too, and swaps read before are not shown", async ({ page }) => {
  const why = "Add this wallet's keys first.";
  await openPhone(page, "coinjoin-held");
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-coinjoin-free")).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("transfer-coinjoin-free")).toBeDisabled();
  await expect(page.getByTestId("transfer-sheet")).toContainText(why);

  // Mixed coins already chosen as From.
  await page.goto("about:blank");
  await openPhone(page, "coinjoin-move");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-coinjoin-free").tap();
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  await expect(page.getByTestId("transfer-unavailable")).toHaveText(why);

  await page.goto("about:blank");
  await openPhone(page, "funded", "light", "&network=mainnet");
  await seedSwaps(page, ["sell-completed"]);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await expect(page.getByTestId("dex-orders")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.fail("dex_orders", "rpc"));
  await keysGone(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await expect(page.getByTestId("dex-orders-sealed")).toBeVisible({ timeout: 25_000 });
  await expect(page.getByTestId("dex-orders")).toHaveCount(0);
});

test("Repair's rows and the username buttons under Identities wait for the keys too", async ({ page }) => {
  const why = "Add this wallet's keys first.";
  for (const [scenario, step] of [["dashpay-top-up-stuck", "topup/0-1/funding"], ["tools-stuck-funding", ""]] as const) {
    await openPhone(page, scenario);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "repair" }));
    const resolve = step ? page.getByTestId(`repair-resolve-${step}`) : page.locator('[data-testid^="repair-resolve-"]').first();
    await expect(resolve).toBeEnabled();
    await keysGone(page);
    await expect(resolve).toBeDisabled();
    await expect(page.locator("li", { has: resolve })).toContainText(why);
    await page.goto("about:blank");
  }
  await openPhone(page, "dashpay-identities");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("identity-keys").first().tap();
  await expect(page.getByTestId("identity-add-username")).toBeEnabled();
  await keysGone(page);
  await expect(page.getByTestId("identity-add-username")).toBeDisabled();
  await expect(page.getByTestId("identity-transfer-name").first()).toBeDisabled();
  await expect(page.getByTestId("identity-keys-first").last()).toHaveText(why);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("it is offered only where the phone lost a key; with a phrase backed up it says what else helps, and starts nothing", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.getByTestId("lock-forgot")).toBeVisible();
  await expect(entry(page)).toHaveCount(0);
  for (const lost of ["pinInvalidated", "pinDestroyed"]) {
    await page.goto("about:blank");
    await openPhone(page, "funded", "light", "&unlock=pin-nobio");
    await page.evaluate(
      ([key, id]) => {
        const { world: w } = window.__dwFixture!;
        Object.assign(w.phone!, { [key]: true });
        w.phraseBackups = { [id]: "verified" };
      },
      [lost, FIXTURE_WALLET_ID] as const,
    );
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await expect(page.getByTestId("lock-forgot")).toHaveText(/Restore with recovery phrase/);
    await entry(page).tap();
    await expect(sheet(page)).toContainText("The file or keys you added it with bring it back");
    await expect(page.getByTestId("start-over-continue")).toHaveCount(0);
    await page.getByTestId("start-over-close").tap();
    await expect(sheet(page)).toHaveCount(0);
  }
});

test("a phone without a screen lock is told to set one, and a cancelled prompt changes nothing", async ({ page }) => {
  await lockLost(page, "&prompt=cancel");
  await startOver(page);
  await expect(sheet(page)).toContainText("Cancelled. Nothing changed.");
  await expect(page.getByTestId("start-over-pin-keys")).toBeVisible();
  // The length someone chose stays chosen.
  await page.getByText("Use a 4-digit PIN").tap();
  for (let i = 0; i < 2; i++) await enterPin(page, "start-over-pin", "2468");
  await expect(sheet(page)).toContainText("Cancelled. Nothing changed.");
  await expect(page.getByText("Use a 6-digit PIN")).toBeVisible();
  expect(await world<number>(page, "lock.walletsWithSecrets.length")).toBeGreaterThan(0);
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await expect(page.getByTestId("lock-forgot")).toBeVisible();

  await page.evaluate(() => void (window.__dwFixture!.world.phone!.lock = "none"));
  await leaveAndReturn(page);
  await entry(page).tap();
  await expect(page.getByTestId("start-over-lock-first")).toBeVisible();
  await expect(page.getByTestId("start-over-continue")).toBeDisabled();
});

test("an empty wallet app whose key goes again offers only to start over; a forgotten PIN says to install again", async ({ page }) => {
  await lockLost(page);
  await startOver(page);
  await page.getByTestId("start-over-later").tap();
  await fromMore(page, "lock");
  await page.getByTestId("lock-forgot").tap();
  await expect(page.getByTestId("forgot-passphrase")).toContainText("delete the app and its data, install it again");
  await page.getByTestId("forgot-passphrase").getByRole("button", { name: "Close" }).tap();
  await enterPin(page, "lock-pin", NEW);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await page.evaluate(() => {
    window.__dwFixture!.world.phone!.pinInvalidated = true;
    window.__dwFixture!.shellCommand({ kind: "lock" });
  });
  await expect(entry(page)).toHaveText("Start over");
  await expect(page.getByTestId("lock-forgot")).toHaveCount(0);
});

test("every line is readable on a small phone with large text", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await lockLost(page, "&textScale=1.3");
  await expect(entry(page)).toBeInViewport({ ratio: 1 });
  expect((await entry(page).boundingBox())!.height).toBeGreaterThanOrEqual(44);
  await entry(page).tap();
  const next = page.getByTestId("start-over-continue");
  await next.scrollIntoViewIfNeeded();
  await expect(next).toBeInViewport({ ratio: 1 });
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("Android 10 can't ask the phone's lock: the page says how to do it by hand", async ({ page }) => {
  await lockLost(page);
  await page.evaluate(() => void (window.__dwFixture!.world.phone!.osTooOld = true));
  await entry(page).tap();
  await leaveAndReturn(page);
  await expect(sheet(page)).toContainText("delete the app and install it again");
  await expect(sheet(page)).toContainText("Don't delete it unless you can bring back every wallet in it.");
  await expect(page.getByTestId("start-over-continue")).toHaveCount(0);
  await expect(page.getByTestId("start-over-lock-first")).toHaveCount(0);
});

test("a phone whose lock can't be asked for now is never told to delete the app", async ({ page }) => {
  await lockLost(page);
  await page.evaluate(() => void (window.__dwFixture!.world.phone!.noHardware = true));
  await entry(page).tap();
  await leaveAndReturn(page);
  await expect(page.getByTestId("start-over-lock-first")).toHaveText("This phone's lock can't be checked right now. Close this and try again later.");
  await expect(page.getByTestId("start-over-continue")).toBeDisabled();
  await expect(sheet(page)).not.toContainText(/delete the app/i);
  // Nor while the store can't say now whether the key is lost.
  await page.evaluate(() => void Object.assign(window.__dwFixture!.world.phone!, { noHardware: false, pinInvalidated: false }));
  await leaveAndReturn(page);
  await expect(page.getByTestId("start-over-continue")).toBeDisabled();
  await expect(sheet(page)).not.toContainText(/delete the app/i);
});

test("the page stays through an app switch, and a lock at its last step holds Add wallet back", async ({ page }) => {
  await lockLost(page);
  await entry(page).tap();
  await leaveAndReturn(page);
  await expect(page.getByTestId("start-over-facts")).toBeVisible();
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await startOver(page);
  await expect(page.getByTestId("start-over-add")).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.getByTestId("start-over-add")).toBeDisabled();
  await page.getByTestId("start-over-later").tap();
  await enterPin(page, "lock-pin", NEW);
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
});

test("with no wallet left, adding one takes the page's place, and it does not come back", async ({ page }) => {
  await lockLost(page);
  await page.evaluate(() => {
    const { world: w } = window.__dwFixture!;
    w.wallets = [];
    w.lock = { ...w.lock, walletsWithSecrets: [] };
  });
  await startOver(page);
  await expect(page.getByTestId("onboarding")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.world.lock.state)).toBe("unlocked");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await expect(page.getByTestId("onboarding")).toHaveCount(0, { timeout: 20_000 });
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await page.waitForTimeout(1_000);
  await expect(sheet(page)).toHaveCount(0);
});

test("a tablet offers the same under its restore button", async ({ page }) => {
  await page.setViewportSize({ width: 1180, height: 820 });
  await page.goto(fixtureUrl("funded", "light", "&device=android&unlock=pin-nobio"));
  await expect(page.getByTestId("page-home")).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => {
    const { world: w } = window.__dwFixture!;
    w.phone!.pinInvalidated = true;
    w.phraseBackups = Object.fromEntries(w.lock.walletsWithSecrets.map((id) => [id, "pending" as const]));
    window.__dwFixture!.shellCommand({ kind: "lock" });
  });
  await expect(page.getByTestId("lock-forgot")).toBeVisible();
  await startOver(page);
  await page.getByTestId("start-over-later").tap();
  await expect(page.getByTestId("page-home")).toBeVisible();
});
