import { expect, test, type Page } from "./base";
import { SECOND_PHRASE } from "../../src/fixture/vault";
import { seriousAxeViolations } from "../axe";
import { network, trackPageErrors, sendFromDash } from "../helpers";
import { fromMore, leaveAndReturn, openPhone } from "./phone";
import { enterPin } from "./pin";

// The phone lost the key of the open wallet, and nobody wrote its recovery phrase down (`keyGone=1`,
// docs/design/MOBILE-UNLOCK.md): a new PIN is offered once, while the wallet is still open.

const NEW = "246810";
const sheet = (page: Page) => page.getByTestId("lost-pin");
const world = <T,>(page: Page, read: string) => page.evaluate(`window.__dwFixture.world.${read}`) as Promise<T>;
const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, cmd);

async function setNewPin(page: Page) {
  await enterPin(page, "lost-pin-new", NEW);
  await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
  await enterPin(page, "lost-pin-new", NEW);
}

test.describe.configure({ timeout: 120_000 });

for (const wallet of ["pin-nobio", "device"] as const) {
  test(`a new PIN takes the lost one's place and opens the wallet after a lock (${wallet})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page, "funded", "light", `&unlock=${wallet}&keyGone=1`);
    await expect(sheet(page)).toBeVisible();
    await expect(page.getByTestId("lost-pin-why")).toContainText("write down your recovery phrase");
    await expect(page.getByRole("heading", { name: "New PIN", exact: true })).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
    const prompts = await world<number>(page, "phone.prompts");
    await setNewPin(page);
    await expect(sheet(page)).toHaveCount(0);
    expect(await world<number>(page, "phone.prompts")).toBe(prompts + 1);
    // Nothing more is offered, also back from another app.
    await leaveAndReturn(page);
    await expect(page.getByTestId("compact-topbar")).toBeVisible();
    await expect(sheet(page)).toHaveCount(0);
    await fromMore(page, "lock");
    await page.getByTestId("lock-screen").waitFor();
    await enterPin(page, "lock-pin", NEW);
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("a new PIN that could not be saved says so, sends nobody to a restart, and is set again", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(sheet(page)).toBeVisible();
  const key = page.getByTestId("lost-pin-new").getByRole("button", { name: "5", exact: true });
  // Once the sheet has slid in.
  let before = await key.boundingBox();
  await expect(async () => {
    await expect(key).toBeInViewport({ ratio: 1, timeout: 100 });
    const last = before;
    before = await key.boundingBox();
    expect(before).toEqual(last);
  }).toPass({ intervals: [150] });
  await page.evaluate(() => (window.__dwFixture!.world.phone!.vaultFull = true));
  await setNewPin(page);
  const error = sheet(page).getByRole("alert").filter({ hasText: "wasn't saved" });
  await expect(error).toHaveText("The new PIN wasn't saved. Stay in the app and try again, or write down your recovery phrase before the wallet locks.");
  // Nothing sends the user away: the wallet could lock meanwhile, and nothing would open it.
  await expect(sheet(page)).not.toContainText(/reopen|restart|space|storage/i);
  expect(await seriousAxeViolations(page)).toEqual([]);
  // The pad starts over on the same sheet, with nothing of it off the screen.
  await expect(page.getByRole("heading", { name: "New PIN", exact: true })).toBeVisible();
  await expect(error).toBeInViewport({ ratio: 1 });
  expect(await key.boundingBox()).toEqual(before);
  expect(await world<string>(page, "lock.state")).toBe("unlocked");
  await page.evaluate(() => (window.__dwFixture!.world.phone!.vaultFull = false));
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
});

const phraseSheet = (page: Page) => page.getByTestId("recovery-phrase");

/** From the new-PIN sheet to the phrase, behind the phone's prompt. */
async function showPhrase(page: Page) {
  await page.getByTestId("lost-pin-new-phrase").tap();
  await expect(phraseSheet(page)).toBeVisible();
  // The PIN opens nothing any more: no pad.
  await expect(phraseSheet(page).getByTestId("recovery-passphrase-form")).toHaveCount(0);
  await page.getByTestId("recovery-reveal").tap();
  await expect(page.getByTestId("recovery-words")).toBeVisible();
  return page.getByTestId("recovery-words").locator(".phrase-word").allInnerTexts();
}

/** The check: the words asked, picked from its chips. */
async function answerCheck(page: Page, words: string[]) {
  await page.getByTestId("recovery-continue").tap();
  const labels = await page.locator(".verify-slot-label").allInnerTexts();
  for (const label of labels) {
    const word = words[Number(/\d+/.exec(label)![0]) - 1];
    await page.locator('[data-testid="verify-chip"]:not(:disabled)').filter({ hasText: new RegExp(`^${word}$`) }).first().tap();
  }
}

/** Any of the phrase left in the page: its text, attributes and fields. */
const leftInPage = (page: Page, words: string[]) =>
  page.evaluate((all) => {
    const html = document.documentElement.outerHTML + [...document.querySelectorAll("input,textarea")].map((e) => (e as HTMLInputElement).value).join(" ");
    return html.includes(all.join(" ")) || all.filter((w) => new RegExp(`>${w}<`).test(html)).length > 3;
  }, words);

for (const wallet of ["pin-nobio", "device"] as const) {
  test(`the phrase is written down in the open wallet, and the new PIN stays offered (${wallet})`, async ({ page }) => {
    const logged: string[] = [];
    page.on("console", (m) => logged.push(m.text()));
    await openPhone(page, "funded", "light", `&unlock=${wallet}&keyGone=1`);
    await expect(sheet(page)).toBeVisible();
    const prompts = await world<number>(page, "phone.prompts");
    let words = await showPhrase(page);
    expect(words).toHaveLength(12);
    expect(await world<number>(page, "phone.prompts")).toBe(prompts + 1);
    expect(await seriousAxeViolations(page)).toEqual([]);
    // Closed, it is gone from the page; the next time asks the phone again.
    await phraseSheet(page).getByRole("button", { name: "Close" }).tap();
    await expect(phraseSheet(page)).toHaveCount(0);
    expect(await leftInPage(page, words)).toBe(false);
    await expect(sheet(page)).toBeVisible();
    words = await showPhrase(page);
    expect(await world<number>(page, "phone.prompts")).toBe(prompts + 2);
    // So does going back to it from its check.
    await page.getByTestId("recovery-continue").tap();
    await page.getByTestId("recovery-show-again").tap();
    await expect(page.getByTestId("recovery-reveal")).toBeVisible();
    expect(await leftInPage(page, words)).toBe(false);
    await page.getByTestId("recovery-reveal").tap();
    await expect(page.getByTestId("recovery-words")).toBeVisible();
    expect(await world<number>(page, "phone.prompts")).toBe(prompts + 3);
    // The new PIN's sheet comes back only once it can say what is true now.
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("phrase_backups"));
    await answerCheck(page, words);
    await expect(phraseSheet(page).getByText("Checking…")).toBeVisible();
    await expect(sheet(page)).toHaveCount(0);
    await release.evaluate((r) => r());
    await expect(phraseSheet(page)).toHaveCount(0);
    expect(Object.values(await world<Record<string, string>>(page, "phraseBackups"))).toEqual(["verified"]);
    // The new PIN is still offered, and the phrase, backed up, no more.
    await expect(sheet(page)).toBeVisible();
    await expect(page.getByTestId("lost-pin-why")).toHaveText("Without one, this phone can't open the wallet again after it locks.");
    await expect(page.getByTestId("lost-pin-new-phrase")).toHaveCount(0);
    expect(await leftInPage(page, words)).toBe(false);
    expect(logged.filter((line) => line.includes(words.slice(0, 3).join(" ")))).toEqual([]);
    expect(await calls(page, "authorize")).toBe(0);
    await setNewPin(page);
    await expect(sheet(page)).toHaveCount(0);
  });
}

test("no word shows, and nothing is asked, until the screen is kept out of captures", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(sheet(page)).toBeVisible();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shell_sync"));
  await page.getByTestId("lost-pin-new-phrase").tap();
  await expect(page.getByTestId("protection-pending")).toBeVisible();
  await expect(page.getByTestId("recovery-reveal")).toHaveCount(0);
  await release.evaluate((r) => r());
  await page.getByTestId("recovery-reveal").tap();
  await expect(page.getByTestId("recovery-words")).toBeVisible();
  expect(await calls(page, "reveal_lost_phrase")).toBe(1);
});

test("the phone's prompt cancelled shows no phrase, and it can be asked again", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1&prompt=cancel");
  await page.getByTestId("lost-pin-new-phrase").tap();
  await page.getByTestId("recovery-reveal").tap();
  await expect(page.getByTestId("recovery-error")).toHaveText("Cancelled. Nothing changed.");
  await expect(page.getByTestId("recovery-words")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.setPromptAnswers(["ok"]));
  await page.getByTestId("recovery-reveal").tap();
  await expect(page.getByTestId("recovery-words")).toBeVisible();
});

test("after a new PIN that could not be saved the phrase is in the same sheet, and counts though that is not saved either", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(sheet(page)).toBeVisible();
  await page.evaluate(() => Object.assign(window.__dwFixture!.world.phone!, { vaultFull: true, recordFull: true }));
  await setNewPin(page);
  await expect(sheet(page).getByRole("alert").filter({ hasText: "wasn't saved" })).toBeVisible();
  const words = await showPhrase(page);
  await answerCheck(page, words);
  await expect(page.getByTestId("recovery-unsaved")).toHaveText(
    "Your recovery phrase counts as backed up, but that couldn't be saved. You may be asked to back it up again later.",
  );
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(await leftInPage(page, words)).toBe(false);
  await page.getByTestId("recovery-done").tap();
  await expect(phraseSheet(page)).toHaveCount(0);
  await expect(sheet(page)).toBeVisible();
  await expect(sheet(page).getByRole("alert").filter({ hasText: "wasn't saved" })).toHaveText(
    "The new PIN wasn't saved. Stay in the app and try again. Once the wallet locks, it won't open without one.",
  );
  await page.evaluate(() => (window.__dwFixture!.world.phone!.vaultFull = false));
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
});

test("while the new PIN is being set the sheet says so, and nothing in it moves", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1&prompt=hold");
  await expect(sheet(page)).toBeVisible();
  const key = page.getByTestId("lost-pin-new").getByRole("button", { name: "5", exact: true });
  await expect(async () => {
    const at = await key.boundingBox();
    await page.waitForTimeout(150);
    expect(await key.boundingBox()).toEqual(at);
  }).toPass();
  const before = await key.boundingBox();
  await setNewPin(page);
  await expect(page.getByTestId("lost-pin-why")).toHaveText("Setting the new PIN. This can take a few minutes on a poor connection.");
  expect(await key.boundingBox()).toEqual(before);
  await page.evaluate(() => window.__dwFixture!.answerPrompt("cancel"));
  await expect(page.getByTestId("lost-pin-why")).toContainText("write down your recovery phrase");
  expect(await key.boundingBox()).toEqual(before);
});

test("with no network the written-down phrase and the new PIN are still said at once", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(sheet(page)).toBeVisible();
  await network(page, false);
  await answerCheck(page, await showPhrase(page));
  await expect(sheet(page)).toBeVisible();
  await expect(page.getByTestId("lost-pin-why")).toHaveText("Without one, this phone can't open the wallet again after it locks.");
  await expect(page.getByTestId("lost-pin-new-phrase")).toHaveCount(0);
  // And the new PIN, once set, is no longer due.
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-change-pin")).toHaveText("Change PIN");
});

test("over a payment the phrase opens in the new PIN's place, and leads back to it and to the payment", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-pin-new-pin").tap();
  await expect(sheet(page)).toBeVisible();
  await answerCheck(page, await showPhrase(page));
  await expect(phraseSheet(page)).toHaveCount(0);
  await expect(sheet(page)).toBeVisible();
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-confirm-total")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-pin-keys")).toBeVisible();
});

test("Security shows an unwritten phrase the same way, and a wallet whose PIN works still asks for it", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-backup-phrase").tap();
  await page.getByTestId("recovery-reveal").tap();
  await expect(page.getByTestId("recovery-words")).toBeVisible();
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-security-recovery-phrase").tap();
  await expect(phraseSheet(page).getByTestId("recovery-passphrase-form")).toBeVisible();
  await expect(page.getByTestId("recovery-reveal")).toHaveCount(0);
});

test("it is offered once; closed, it does not come back by itself, and Security opens it again", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(sheet(page)).toBeVisible();
  await sheet(page).getByRole("button", { name: "Close" }).tap();
  await expect(sheet(page)).toHaveCount(0);
  await leaveAndReturn(page);
  await fromMore(page, "settings-security");
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("settings-change-pin")).toHaveText("Set a new PIN");
  await page.getByTestId("settings-change-pin").tap();
  await expect(sheet(page)).toBeVisible();
  expect(await calls(page, "replace_lost_pin")).toBe(0);
});

test("the phone's prompt cancelled sets nothing and says so, and the next try is typed from the start", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1&prompt=cancel");
  await setNewPin(page);
  await expect(page.getByTestId("lost-pin-new-status")).toHaveText("Cancelled. Nothing changed.");
  await expect(page.getByRole("heading", { name: "New PIN", exact: true })).toBeVisible();
  expect(await world<boolean>(page, "phone.pinInvalidated")).toBe(true);
  await page.evaluate(() => window.__dwFixture!.setPromptAnswers(["ok"]));
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
  expect(await world<boolean>(page, "phone.pinInvalidated")).toBe(false);
});

test("a key lost while the wallet is open is noticed on the return to the app, with no prompt", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  const prompts = await world<number>(page, "phone.prompts");
  await page.evaluate(() => {
    const world = window.__dwFixture!.world;
    world.phraseBackups = Object.fromEntries(world.lock.walletsWithSecrets.map((id) => [id, "pending" as const]));
    world.phone!.pinInvalidated = true;
  });
  await expect(sheet(page)).toHaveCount(0);
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
  await expect(sheet(page)).toBeVisible();
  expect(await world<number>(page, "phone.prompts")).toBe(prompts);
});

test("a wallet without a recovery phrase is told to keep its file or keys, and is offered no phrase", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const wallet = world.wallets[0];
    wallet.summary = { ...wallet.summary, hasMnemonic: false };
    world.phraseBackups = { [wallet.summary.walletId]: "pending" };
    world.phone!.pinInvalidated = true;
    emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: wallet.summary.walletId, loaded: true });
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
  });
  await expect(page.getByTestId("lost-pin-why")).toHaveText("This wallet won't open again without one. Keep the file or keys you added it with.");
  await expect(sheet(page)).not.toContainText("recovery phrase");
  await expect(page.getByTestId("lost-pin-new-phrase")).toHaveCount(0);
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
});

test("the phrase of a wallet that is not the one shown carries that wallet's name", async ({ page }) => {
  await openPhone(page, "two-wallets", "light", "&unlock=pin-nobio");
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const wallet = world.wallets[0];
    wallet.summary = { ...wallet.summary, hasMnemonic: false };
    world.phraseBackups = Object.fromEntries(world.lock.walletsWithSecrets.map((id) => [id, "pending" as const]));
    world.phone!.pinInvalidated = true;
    emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: wallet.summary.walletId, loaded: true });
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
  });
  const other = await page.evaluate(() => window.__dwFixture!.world.wallets[1].summary.customName ?? window.__dwFixture!.world.wallets[1].summary.name);
  // What is said is of the wallet shown; the phrase is the other one's, and says so.
  await expect(page.getByTestId("lost-pin-why")).toHaveText("This wallet won't open again without one. Keep the file or keys you added it with.");
  const show = page.getByTestId("lost-pin-new-phrase");
  await expect(show).toHaveText(`Show recovery phrase ${other}`);
  // Its name takes no height: the link is as tall as one without it.
  expect(Math.round((await show.boundingBox())!.height)).toBe(44);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await show.tap();
  await expect(page.getByTestId("recovery-of").first()).toHaveText(other);
  await page.getByTestId("recovery-reveal").tap();
  await expect(page.getByTestId("recovery-words")).toBeVisible();
  await expect(page.getByTestId("recovery-of")).toHaveText(other);
  const words = await page.getByTestId("recovery-words").locator(".phrase-word").allInnerTexts();
  expect(words.join(" ")).toBe(SECOND_PHRASE);
  await answerCheck(page, words);
  // Written down, nothing of it is offered any more; the wallet shown keeps its own sentence.
  await expect(sheet(page)).toBeVisible();
  await expect(show).toHaveCount(0);
  await expect(page.getByTestId("lost-pin-why")).toHaveText("This wallet won't open again without one. Keep the file or keys you added it with.");
});

test("a wallet its phrase brings back only in part keeps its file or keys too, before and after the phrase", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const wallet = world.wallets[0];
    wallet.summary = { ...wallet.summary, legacyIssued: true };
    world.phraseBackups = { [wallet.summary.walletId]: "pending" };
    world.phone!.pinInvalidated = true;
    world.phone!.vaultFull = true;
    emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: wallet.summary.walletId, loaded: true });
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
  });
  const why = page.getByTestId("lost-pin-why");
  const keep = "Keep the file or keys you added this wallet with, too.";
  await expect(why).toHaveText(`This wallet won't open again without one, so set it now and write down your recovery phrase. ${keep}`);
  await setNewPin(page);
  await expect(why).toHaveText(`The new PIN wasn't saved. Stay in the app and try again, or write down your recovery phrase before the wallet locks. ${keep}`);
  await answerCheck(page, await showPhrase(page));
  await expect(sheet(page)).toBeVisible();
  await expect(why).toHaveText(`The new PIN wasn't saved. Stay in the app and try again. Once the wallet locks, it won't open without one. ${keep}`);
});

test("the words of a wallet they bring back only in part say to keep its file or keys, whichever wallet is shown", async ({ page }) => {
  const keep = "Keep the file or keys you added this wallet with, too.";
  for (const partial of [1, 0]) {
    await openPhone(page, "two-wallets", "light", "&unlock=pin-nobio");
    await expect(page.getByTestId("compact-topbar")).toBeVisible();
    await page.evaluate((n) => {
      const { world, emit } = window.__dwFixture!;
      const [own, other] = world.wallets;
      world.wallets[n].summary = { ...world.wallets[n].summary, legacyIssued: true };
      world.phraseBackups = { [own.summary.walletId]: "verified", [other.summary.walletId]: "pending" };
      world.phone!.pinInvalidated = true;
      emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: own.summary.walletId, loaded: true });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    }, partial);
    // The sheet speaks of the wallet shown, the phrase's view of its own.
    await expect(page.getByTestId("lost-pin-why")).toHaveText(
      partial === 1 ? "This wallet won't open again without one, so set it now and write down your recovery phrase." : "This wallet won't open again without one. Keep the file or keys you added it with.",
    );
    const words = await showPhrase(page);
    await expect(page.getByTestId("recovery-of")).toHaveCount(1);
    if (partial === 1) await expect(page.getByTestId("recovery-keys")).toHaveText(keep);
    else await expect(page.getByTestId("recovery-keys")).toHaveCount(0);
    expect(words.join(" ")).toBe(SECOND_PHRASE);
  }
});

test("a wallet whose phrase misses its old addresses is told to keep its file once the phrase is written down", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const wallet = world.wallets[0];
    wallet.summary = { ...wallet.summary, legacyIssued: true };
    emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: wallet.summary.walletId, loaded: true });
  });
  await expect(page.getByTestId("lost-pin-why")).toContainText("write down your recovery phrase");
  await answerCheck(page, await showPhrase(page));
  await expect(page.getByTestId("lost-pin-why")).toHaveText("This wallet won't open again without one. Keep the file or keys you added it with.");
});

test("a link that takes its place only puts it off", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(sheet(page)).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "addContact", identity: "11111111111111111111111111111111", username: "alice" }]));
  await expect(page.getByTestId("page-contacts")).toBeAttached();
  await expect(sheet(page)).toBeVisible();
  await setNewPin(page);
  await expect(sheet(page)).toHaveCount(0);
});

for (const [backedUp, text] of [
  [false, "Set a new PIN in Security first, then add the wallet."],
  [true, "This phone can no longer open your wallet once it locks. Restore it with its recovery phrase first."],
] as const) {
  test(`a wallet is not added while the key is lost, and says what to do first (${backedUp ? "backed up" : "never backed up"})`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&unlock=pin-nobio&${backedUp ? "pinInvalidated" : "keyGone"}=1`);
    if (!backedUp) await sheet(page).getByRole("button", { name: "Close" }).tap();
    await fromMore(page, "settings-wallets");
    await page.getByTestId("settings-add-wallet").tap();
    await page.getByTestId("onboarding-restore").tap();
    await page.getByTestId("restore-input").fill(SECOND_PHRASE);
    await page.getByTestId("restore-finish").tap();
    await expect(page.getByText(text)).toBeVisible();
    expect(await world<number>(page, "lock.walletsWithSecrets.length")).toBe(1);
  });
}

test("a backed-up wallet whose key is lost is offered no new PIN", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pinInvalidated=1");
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await leaveAndReturn(page);
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-change-pin")).toHaveText("Change PIN");
  await expect(sheet(page)).toHaveCount(0);
});
