import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { authorize, fixtureUrl, openPaySection } from "./helpers";
import { PAYEE as SECOND } from "./wallet";
import { dashWalletHolds, landed, made, pick, REACHED } from "./sendFunds";

// A payment the user abandoned can still confirm, and so can one that the network has not answered: a new one to the same
// address or person warns of it, whichever balance pays (EarlierPayment.tsx). One that spends a coin of the abandoned one can't go beside it, and warns of nothing.

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const PAID = ["contact_pay", "platform_send", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const ACCEPTS = "dashpay_accept_request";
const TXID = "ab".repeat(32);
const review = (page: Page) => page.getByTestId("pay-continue");
const reviews = (page: Page) => review(page).and(page.locator(":enabled")).click();
const warning = (page: Page) => page.getByTestId("earlier-warning-text");

type Who = "mallory" | "bob" | "grace";
type Abandoned = { txid?: string; duffs?: number | null; to?: string; who?: Who; arrived?: boolean; coin?: "first"; nobodys?: boolean };

async function abandoned(page: Page, ...all: Abandoned[]) {
  await page.evaluate(
    ({ all, txid, payee, identities }) => {
      const f = window.__dwFixture!;
      const w = f.world.wallets[0];
      const first = w.coins.find((c) => c.spendable)!.outpoint;
      f.world.send.abandoned = all.map((a) => ({ txid: a.txid ?? txid, duffs: a.duffs === undefined ? 50_000_000 : a.duffs, to: a.to ?? payee, ...(a.who && { identity: identities[a.who] }), ...(a.arrived && { arrived: true }), ...(a.nobodys && { nobodys: true }), ...(a.coin && { coin: `${first.txid}:${first.vout}` }) }));
      f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [] });
    },
    { all, txid: TXID, payee: PAYEE, identities: { mallory: IDENTITY.mallory, bob: IDENTITY.bob, grace: IDENTITY.grace } },
  );
}

async function open(page: Page, duffs = 500_000_000) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, duffs);
}

async function toAddress(page: Page, amount: string, source: "auto" | "core" | "shielded" = "core") {
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await pick(page, source);
  await page.getByTestId("pay-amount").fill(amount);
}

const confirms = async (page: Page) => {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
};

test("an abandoned payment to the same address is warned of, and only Send anyway goes on", async ({ page }) => {
  await open(page);
  await abandoned(page, {});
  await toAddress(page, "0.01");
  await reviews(page);
  await expect(warning(page)).toHaveText(/^Your earlier payment of 0\.50 tDASH to this address may still go through\. If you pay again, the recipient could get both\.$/);
  await page.getByTestId("earlier-back").click();
  expect(await made(page, PAID)).toEqual([]);
  await reviews(page);
  await page.getByTestId("earlier-go").click();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("one that this payment takes the coin of is not warned of", async ({ page }) => {
  await open(page);
  await abandoned(page, { coin: "first" });
  await toAddress(page, "0.01");
  await reviews(page);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(warning(page)).toHaveCount(0);
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

for (const [source, amount] of [["auto", "0.01"], ["shielded", "0.01"], ["auto", "2"]] as const)
  test(`the Shielded balance pays the address too (${source}, ${amount}): its coins are others, so it warns`, async ({ page }) => {
    await open(page, amount === "2" ? 100_000_000 : undefined);
    await abandoned(page, { coin: "first" });
    await toAddress(page, amount, source);
    await reviews(page);
    await expect(warning(page)).toContainText("may still go through");
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("earlier-go").click();
    if (amount === "2") await confirms(page);
    else await authorize(page, page.getByTestId("pay-route-go"));
    await expect.poll(async () => (await made(page, PAID)).length).toBeGreaterThan(0);
  });

test("one that arrives while a payment from Shielded is on its way is said in its sheet once, and Resume pays", async ({ page }) => {
  await open(page);
  await page.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
  await toAddress(page, "0.01", "shielded");
  await reviews(page);
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sending");
  await page.evaluate(({ txid, to }) => {
    const f = window.__dwFixture!;
    f.world.send.abandoned = [{ txid, duffs: 50_000_000, to, arrived: true }];
    f.payRoute(Object.values(f.world.sendRoutes!)[0][0].id);
  }, { txid: TXID, to: PAYEE });
  await expect(page.getByTestId("pay-route-progress-text")).toHaveText("Couldn't send automatically. Your earlier payment arrived after all, so this one wasn't sent.");
  await authorize(page, page.getByTestId("pay-route-resume"));
  await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
});

test("one abandoned behind the review stops a payment both balances make before anything moves", async ({ page }) => {
  await open(page, 100_000_000);
  await toAddress(page, "2", "auto");
  await reviews(page);
  await page.evaluate(({ txid, to }) => void (window.__dwFixture!.world.send.abandoned = [{ txid, duffs: 50_000_000, to }]), { txid: TXID, to: PAYEE });
  await confirms(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText("An earlier payment may still go through. Review this payment again before sending.");
  expect(await made(page, PAID)).toEqual([]);
  await page.getByTestId("pay-result-review").click();
  await expect(warning(page)).toContainText("may still go through");
});

test("one abandoned behind the review of the Dash wallet alone is warned of on the way back", async ({ page }) => {
  await open(page);
  await toAddress(page, "0.01");
  await reviews(page);
  await page.evaluate(({ txid, to }) => void (window.__dwFixture!.world.send.abandoned = [{ txid, duffs: 50_000_000, to }]), { txid: TXID, to: PAYEE });
  await confirms(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText("An earlier payment may still go through. Review this payment again before sending.");
  await page.getByTestId("pay-result-review").click();
  await expect(warning(page)).toContainText("may still go through");
  await page.getByTestId("earlier-go").click();
  await expect(warning(page)).toHaveCount(0);
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("one more abandoned once Send anyway was pressed is warned of too", async ({ page }) => {
  await open(page);
  await abandoned(page, {});
  await toAddress(page, "0.01");
  await reviews(page);
  await expect(warning(page)).toBeVisible();
  const estimate = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_estimate", undefined, true));
  await abandoned(page, {}, { txid: "cd".repeat(32) });
  await page.getByTestId("earlier-go").click();
  await page.waitForTimeout(300);
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await estimate.evaluate((go) => go());
  await reviews(page);
  await expect(warning(page)).toContainText("2 earlier payments");
  expect(await made(page, PAID)).toEqual([]);
});

test("one abandoned while the missing part moves stops the payment, and the result says where that Dash is", async ({ page }) => {
  await open(page, 100_000_000);
  await toAddress(page, "2", "auto");
  await reviews(page);
  await confirms(page);
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await page.evaluate(({ txid, to }) => void (window.__dwFixture!.world.send.abandoned = [{ txid, duffs: 50_000_000, to }]), { txid: TXID, to: PAYEE });
  await landed(page);
  await expect(page.getByTestId("pay-result-text")).toContainText("An earlier payment may still go through.", { timeout: REACHED });
  await expect(page.getByTestId("pay-result-text")).toContainText("What moved from your Shielded balance is in your Dash wallet now");
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});

const hold = (page: Page, all = true) => page.evaluateHandle((all) => window.__dwFixture!.hold("abandoned_payments", undefined, all), all);
const checking = (page: Page) => expect(page.getByTestId("earlier-payment")).toHaveText("Checking your earlier payment…");

test("Review waits until the abandoned payments are read, also when they are read again, and says where they can't be", async ({ page }) => {
  await open(page);
  const first = await hold(page);
  await toAddress(page, "0.01");
  await checking(page);
  await expect(review(page)).toBeDisabled();
  await first.evaluate((go) => go());
  await expect(review(page)).toBeEnabled();
  const again = await hold(page);
  await abandoned(page);
  await checking(page);
  await expect(review(page)).toBeDisabled();
  await again.evaluate((go) => go());
  await expect(review(page)).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.fail("abandoned_payments", "feature"));
  await abandoned(page, {});
  await expect(page.getByTestId("earlier-text")).toHaveText("Couldn't check the earlier payment just now. Try again.");
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.fail("abandoned_payments", null));
  await page.getByTestId("earlier-again").click();
  await reviews(page);
  await expect(warning(page)).toContainText("may still go through");
  expect(await made(page, PAID)).toEqual([]);
});

test("an answer about abandoned payments that comes late takes no newer one's place", async ({ page }) => {
  await open(page);
  await toAddress(page, "0.01");
  await expect(review(page)).toBeEnabled();
  const older = await hold(page, false);
  await abandoned(page);
  await checking(page);
  await abandoned(page, {});
  await reviews(page);
  await expect(warning(page)).toContainText("may still go through");
  await older.evaluate((go) => go());
  await page.waitForTimeout(700);
  await expect(warning(page)).toContainText("may still go through");
  await expect(page.getByTestId("earlier-go")).toBeEnabled();
});

test("one abandoned behind the form is warned of once the coins it could share are read anew", async ({ page }) => {
  await open(page);
  await toAddress(page, "0.01");
  await expect(review(page)).toBeEnabled();
  const estimate = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_estimate", undefined, true));
  await abandoned(page, {});
  await expect(review(page)).toBeDisabled();
  await page.waitForTimeout(700);
  await expect(review(page)).toBeDisabled();
  await estimate.evaluate((go) => go());
  await reviews(page);
  await expect(warning(page)).toContainText("may still go through");
});

test("the warning goes once the network answers, and Review goes on", async ({ page }) => {
  await open(page);
  await abandoned(page, {});
  await toAddress(page, "0.01");
  await reviews(page);
  await expect(warning(page)).toBeVisible();
  await abandoned(page);
  await expect(warning(page)).toHaveCount(0);
  expect(await made(page, PAID)).toEqual([]);
  await reviews(page);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

// Send stays open, and the history changes behind it: a username's earlier payments are not looked at again for that.
for (const [then, reads] of [["can't confirm any more", "answers"], ["arrived", "answers"], ["can't be read", "fails"]] as const)
  test(`an abandoned payment to a username is said as the last read has it: it ${then}`, async ({ page }) => {
    await open(page);
    await abandoned(page, { who: "mallory" });
    await page.getByTestId("shortcut-send").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
    await pick(page, "core");
    await page.getByTestId("pay-amount").fill("0.01");
    await reviews(page);
    await expect(warning(page)).toContainText("may still go through");
    await page.getByTestId("earlier-back").click();
    const looks = (await made(page, ["earlier_payments"])).length;
    if (reads === "fails") await page.evaluate(() => window.__dwFixture!.fail("abandoned_payments", "feature"));
    await abandoned(page, ...(then === "arrived" ? [{ who: "mallory" as const, arrived: true }] : []));
    if (reads === "fails") return expect(page.getByTestId("earlier-text")).toHaveText("Couldn't check the earlier payment just now. Try again.");
    await reviews(page);
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expect(warning(page)).toHaveCount(0);
    expect(await made(page, ["earlier_payments"])).toHaveLength(looks);
    await confirms(page);
    if (then === "arrived") await expect(page.getByTestId("pay-result-text")).toHaveText("Your earlier payment arrived after all, so this one wasn't sent.");
    else await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  });

test("the next recipient is warned of theirs, whatever was read for the one before", async ({ page }) => {
  await open(page);
  await abandoned(page, { who: "bob" });
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await expect(review(page)).toBeEnabled();
  const go = await hold(page);
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await checking(page);
  await expect(review(page)).toBeDisabled();
  await go.evaluate((f) => f());
  await reviews(page);
  await expect(warning(page)).toHaveText(/^Your earlier payment of 0\.50 tDASH to Bob.* may still go through\./);
});

test("one that confirmed after all is told, and the next payment goes", async ({ page }) => {
  await open(page);
  await abandoned(page, { arrived: true });
  await toAddress(page, "0.01");
  await reviews(page);
  await confirms(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText("Your earlier payment arrived after all, so this one wasn't sent.");
  await page.getByTestId("pay-result-review").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.send.abandoned!.length)).toBe(0);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("a username and a contact are warned by name, at whichever address it was paid", async ({ page }) => {
  await open(page);
  await abandoned(page, { who: "mallory", to: SECOND }, { who: "bob", to: SECOND, txid: "cd".repeat(32), duffs: null });
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(warning(page)).toHaveText(/^Your earlier payment of 0\.50 tDASH to @mallory may still go through\./);
  await page.getByTestId("earlier-back").click();
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(warning(page)).toHaveText(/^An earlier payment to Bob.* may still go through\. If you pay again, they could get both\.$/);
});

test("one whose recipient is not known is never said to be to them", async ({ page }) => {
  await open(page);
  await abandoned(page, { to: SECOND, nobodys: true });
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(warning(page)).toHaveText("An earlier payment from your Dash wallet may still go through, and the app can't tell who it was to. If it was to @mallory, they could get both.");
  await page.getByTestId("earlier-go").click();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

const relation = (page: Page, id: string) =>
  page.evaluate((id) => window.__dwFixture!.world.dashpay.contacts.find((c) => c.summary.contact === id)?.summary.relation, id);

/** The review of a payment to them from the wallet's one coin, which `abandoned` spends too. */
async function sharesTheCoin(page: Page, who: Who) {
  await open(page);
  await abandoned(page, { who, to: SECOND, coin: "first" });
  await page.getByTestId("shortcut-send").click();
  if (who === "mallory") {
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  } else {
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-picker-row").filter({ hasText: who === "bob" ? "Bob" : "Grace" }).first().click();
  }
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(warning(page)).toHaveCount(0);
}

for (const [name, who] of [["a username", "mallory"], ["a contact", "bob"], ["who asked to be a contact", "grace"]] as const) {
  test(`${name} is paid again with the coin of an abandoned payment to them, and nothing is asked`, async ({ page }) => {
    await sharesTheCoin(page, who);
    await expect(page.getByTestId("pay-confirm-send")).toHaveText(who === "grace" ? "Accept and pay" : "Send");
    await confirms(page);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, PAID)).toEqual(["draft_broadcast"]);
  });

  test(`${name}: once the payment takes other coins, it asks`, async ({ page }) => {
    await sharesTheCoin(page, who);
    await page.evaluate(() => void delete window.__dwFixture!.world.send.abandoned![0].coin);
    await confirms(page);
    await expect(page.getByTestId("pay-result-text")).toContainText("An earlier payment may still go through. Review this payment again before sending.");
    expect(await made(page, [...PAID, ACCEPTS])).toEqual([]);
    if (who === "grace") expect(await relation(page, IDENTITY.grace)).toBe("pendingIncoming");
    await page.getByTestId("pay-result-review").click();
    await expect(warning(page)).toContainText("may still go through");
    await page.getByTestId("earlier-go").click();
    if (who === "grace") await expect(page.getByTestId("pay-confirm-send")).toHaveText("Accept and pay");
    await confirms(page);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, [...PAID, ACCEPTS])).toEqual(who === "grace" ? [ACCEPTS, "draft_broadcast"] : ["draft_broadcast"]);
  });
}

for (const read of ["check_payee", "draft_estimate"] as const) {
  test(`who asked to be a contact is accepted only once it is known what stands in the way: ${read}`, async ({ page }) => {
    await sharesTheCoin(page, "grace");
    await page.evaluate((read) => window.__dwFixture!.fail(read, "feature"), read);
    await confirms(page);
    await expect(page.getByTestId("pay-result-failed")).toBeVisible();
    expect(await made(page, [...PAID, ACCEPTS])).toEqual([]);
    expect(await relation(page, IDENTITY.grace)).toBe("pendingIncoming");
  });
}

/** The records of the payments from the Shielded balance can't be read from now on; `news`: Send looks again. */
const unread = (page: Page, news: boolean) => page.evaluate((news) => {
  const f = window.__dwFixture!;
  f.world.pending.shielded!.sendsUnread = true;
  if (news) f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, txids: [] });
}, news);
const CANT = "The app can't check right now whether an earlier payment";
const unchecked = (page: Page) => page.getByRole("dialog", { name: "Earlier payments can't be checked" });

test("where the payments from Shielded can't be read, an address is warned of that, and Send anyway sends", async ({ page }) => {
  await open(page);
  await toAddress(page, "0.01");
  await reviews(page);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(warning(page)).toHaveCount(0);
  await page.getByTestId("pay-confirm").getByRole("button", { name: "Cancel" }).click();
  await unread(page, true);
  await reviews(page);
  await expect(unchecked(page)).toBeVisible();
  await expect(warning(page)).toHaveText(`${CANT} from your Shielded balance to this address may still go through. If one does, the recipient could get both.`);
  await page.getByTestId("earlier-back").click();
  expect(await made(page, PAID)).toEqual([]);
  await reviews(page);
  await page.getByTestId("earlier-go").click();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(await made(page, PAID)).toEqual(["draft_broadcast"]);
});

for (const [amount, balances] of [["0.01", "the Dash wallet"], ["2", "both balances"]] as const)
  test(`records that can't be read from Review on refuse the payment once, and never again: ${balances}`, async ({ page }) => {
    await open(page, amount === "2" ? 100_000_000 : undefined);
    await toAddress(page, amount, amount === "2" ? "auto" : "core");
    await reviews(page);
    await unread(page, false);
    await confirms(page);
    await expect(page.getByTestId("pay-result-text")).toHaveText(`${CANT} may still go through, so this one wasn't sent. Review it again before sending.`);
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("pay-result-review").click();
    await expect(unchecked(page)).toBeVisible();
    await page.getByTestId("earlier-go").click();
    await confirms(page);
    if (amount === "2") {
      await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
      await landed(page);
    }
    await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: REACHED });
  });

test("of several recipients, the warning of what can't be checked names none", async ({ page }) => {
  await open(page);
  await unread(page, true);
  await toAddress(page, "0.01");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(SECOND);
  await page.getByTestId("pay-more-2-amount").fill("0.02");
  await reviews(page);
  await expect(warning(page)).toHaveText(`${CANT} from your Shielded balance to one of these addresses may still go through. If one does, that recipient could get both.`);
});

test("of several recipients, each one paid before is named", async ({ page }) => {
  await open(page);
  await abandoned(page, {}, { to: SECOND, txid: "cd".repeat(32), duffs: 10_000_000 }, { to: SECOND, txid: "ef".repeat(32), duffs: 20_000_000 });
  await toAddress(page, "0.01");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(SECOND);
  await page.getByTestId("pay-more-2-amount").fill("0.02");
  await reviews(page);
  await expect(warning(page)).toHaveCount(2);
  await expect(warning(page).nth(0)).toHaveText(/^Your earlier payment of 0\.50 tDASH to yNPbcFfa…\w+ may still go through\./);
  await expect(warning(page).nth(1)).toHaveText(/^Your 2 earlier payments to yXdjeVZq…\w+ may still go through\. If you pay again, they could get all of them\.$/);
  await page.getByTestId("earlier-go").click();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});
