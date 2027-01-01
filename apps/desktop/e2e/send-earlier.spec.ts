import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { type EarlierWorld, seedEarlier } from "./earlierPayment";
import { FROM_SHIELDED } from "./earlierStates";
import { authorize, createUnsignedFromDetails, fixtureUrl, openPaySection } from "./helpers";
import { dashWalletHolds, landed, made, pick, REACHED, twoStepTo } from "./sendFunds";

// Send with nothing picked under From, to someone an earlier payment may still reach: whatever the amount, the wallet
// doesn't choose another address or balance of its own accord, so what that payment asks is asked before a new one
// (EarlierPayment.tsx). Shielded holds 1.25 DASH, the Dash wallet 5; mallory publishes a Shielded and a Dash address.

const MALLORY = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const PAID = ["contact_pay", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const review = (page: Page) => page.getByTestId("pay-continue");
const note = (page: Page) => page.getByTestId("pay-recipient-note");
const pays = (page: Page) => page.getByTestId("pay-from-auto-detail");
const amount = (page: Page, dash: string) => page.getByTestId("pay-amount").fill(dash);
const question = (page: Page) => page.getByTestId("earlier-text");
const PRIVATE = "privately in Shielded";
const PUBLIC = "at a public Dash address";

async function open(page: Page, duffs = 500_000_000, extra = "") {
  await page.goto(fixtureUrl("dashpay-registered", "light", extra));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, duffs);
}

const dashAddressOf = (page: Page, identity: string = IDENTITY.mallory) => page.evaluate((id) => window.__dwFixture!.world.dashpay.tips![id].core!, identity);

async function toMallory(page: Page) {
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await expect(note(page)).toBeVisible();
}

for (const [name, world, says] of [
  ["asks whether it arrived", { used: true }, /^Did @mallory get your earlier payment/],
  ["is to be finished first", {}, /Finish it before you pay them again/],
] as [string, EarlierWorld, RegExp][])
  test(`an earlier payment ${name}: it still does for more than Shielded holds`, async ({ page }) => {
    await open(page);
    await seedEarlier(page, world);
    await toMallory(page);
    for (const dash of ["0.5", "1.5", "0.4", "2"]) {
      await amount(page, dash);
      await expect(question(page)).toHaveText(says);
      await page.waitForTimeout(700);
      await expect(question(page)).toHaveText(says);
      await expect(note(page)).toContainText(PRIVATE);
      await expect(review(page)).toBeDisabled();
    }
  });

test("an earlier payment that may still go through: Review warns of it for more than Shielded holds too", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { as: "warn" });
  await toMallory(page);
  for (const dash of ["0.5", "1.5"]) {
    await amount(page, dash);
    await page.waitForTimeout(700);
    await expect(note(page)).toContainText(PRIVATE);
    await review(page).and(page.locator(":enabled")).click();
    await expect(page.getByTestId("earlier-warning-text")).toContainText("may still go through");
    await page.getByTestId("earlier-back").click();
  }
  expect(await made(page, PAID)).toEqual([]);
});

test("an earlier payment that becomes known after the wallet chose their Dash address: the choice ends and it is asked about", async ({ page }) => {
  await open(page);
  await toMallory(page);
  await amount(page, "1.5");
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
  await seedEarlier(page, { used: true });
  await expect(question(page)).toHaveText(/^Did @mallory get your earlier payment/);
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("an earlier payment the wallet's status doesn't list is asked about all the same", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true, unlisted: true });
  await toMallory(page);
  await amount(page, "1.5");
  await expect(question(page)).toHaveText(/^Did @mallory get your earlier payment/);
  await page.waitForTimeout(700);
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("no other address is chosen while the earlier payments are being read, or can't be", async ({ page }) => {
  await open(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await toMallory(page);
  await amount(page, "1.5");
  await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(PRIVATE);
  await release.evaluate((go) => go());
  await expect(note(page)).toContainText(PUBLIC);
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "feature"));
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await amount(page, "1.5");
  await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(PRIVATE);
});

/** From here on: every address the form says the username is paid at, and each look at earlier payments. `every`: a look
 * that can't be read takes up to so long (ms). */
async function watch(page: Page, { fails = true, every = 0 } = {}) {
  await page.evaluate(({ fails, every }) => {
    const f = window.__dwFixture!;
    f.fail("earlier_payments", fails ? "feature" : null);
    if (every) {
      let release = f.hold("earlier_payments", undefined, true);
      setInterval(() => {
        const last = release;
        release = f.hold("earlier_payments", undefined, true);
        last();
      }, every);
    }
    const shown: string[] = [];
    const looks = () => f.calls.filter((c) => c === "earlier_payments").length;
    const before = looks();
    (window as unknown as Watching).__watched = () => ({ shown, looks: looks() - before });
    const note = () => document.querySelector('[data-testid="pay-recipient-note"]')?.textContent ?? "";
    let last = note();
    new MutationObserver(() => {
      if (note() && note() !== last) shown.push(note());
      last = note();
    }).observe(document.body, { childList: true, subtree: true, characterData: true });
  }, { fails, every });
  return () => page.evaluate(() => (window as unknown as Watching).__watched());
}
type Watching = { __watched: () => { shown: string[]; looks: number } };
/** Send to has the focus once the recipient is gone. */
const clear = async (page: Page) => {
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await expect(page.getByRole("combobox", { name: "Send to" })).toBeFocused();
};
const enter = (page: Page) => page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);

for (const every of [0, 150])
  test(`earlier payments that can't be read keep their Shielded address, ${every ? "however long each look takes" : "with no switch to the public one"}`, async ({ page }) => {
    await open(page);
    await toMallory(page);
    await amount(page, "1.5");
    await expect(note(page)).toContainText(PUBLIC);
    await clear(page);
    const watched = await watch(page, { every });
    await enter(page);
    await amount(page, "1.5");
    await expect(note(page)).toContainText(PRIVATE);
    await page.waitForTimeout(1000);
    // Another amount, and the same person entered again: what was found before doesn't stand for them any more.
    await amount(page, "1.6");
    await page.waitForTimeout(500);
    await clear(page);
    await enter(page);
    await expect(note(page)).toContainText(PRIVATE);
    await page.waitForTimeout(500);
    const { shown, looks } = await watched();
    expect(shown.filter((text) => !text.includes(PRIVATE))).toEqual([]);
    expect(looks).toBeLessThan(8);
    await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
  });

for (const world of [{ used: true }, null] as (EarlierWorld | null)[])
  for (const from of ["the Dash wallet", "mixed coins", "chosen coins"] as const)
    test(`${from} picked before the recipient, ${world ? "with an earlier payment open" : "and earlier payments that can't be read"}: ${from === "the Dash wallet" ? "their Dash" : "their Shielded"} address, with no switch`, async ({ page }) => {
      // The balance says which address; coins alone don't.
      const pays = from === "the Dash wallet" ? PUBLIC : PRIVATE;
      await open(page);
      if (world) await seedEarlier(page, world);
      await page.getByTestId("shortcut-send").click();
      if (from === "the Dash wallet") await pick(page, "core");
      else {
        await openPaySection(page, "pay-more-options");
        await page.getByTestId(from === "mixed coins" ? "coin-choice-mixed" : "coin-choice-selected").check();
      }
      if (from === "chosen coins") {
        if (!(await page.getByTestId("coins-sheet").isVisible())) await page.getByTestId("coin-choose").click();
        await page.getByTestId("coin-table").locator("tbody input:enabled").first().check();
        await page.getByTestId("coins-done").click();
      }
      const watched = await watch(page, { fails: world === null });
      await enter(page);
      await expect(note(page)).toContainText(pays);
      await amount(page, "0.5");
      await page.waitForTimeout(1000);
      const { shown, looks } = await watched();
      expect(shown.filter((text) => !text.includes(pays))).toEqual([]);
      // This wallet holds no mixed coins: there is no Review to hold.
      if (from === "mixed coins") return;
      await expect(question(page)).toBeVisible();
      await expect(review(page)).toBeDisabled();
      expect(looks).toBeLessThan(8);
    });

for (const [world, asks] of [
  [{ unlisted: true, used: true }, /^Did @mallory get your earlier payment/],
  [{ unlisted: true }, /Finish it before you pay them again/],
] as [EarlierWorld, RegExp][])
  test(`an open earlier payment the form couldn't read holds Review, and is then asked about: ${world.used ? "used" : "on its way"}`, async ({ page }) => {
    await open(page);
    await seedEarlier(page, world);
    await page.getByTestId("shortcut-send").click();
    await watch(page);
    await enter(page);
    await amount(page, "1.5");
    await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
    await expect(note(page)).toContainText(PRIVATE);
    await expect(question(page)).toContainText("Couldn't check");
    await expect(review(page)).toBeDisabled();
    await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", null));
    await page.getByTestId("earlier-again").click();
    await expect(question(page)).toHaveText(asks);
    await expect(note(page)).toContainText(PRIVATE);
    await expect(review(page)).toBeDisabled();
  });

test("the Dash wallet picked by hand while earlier payments can't be read pays their Dash address, and stays", async ({ page }) => {
  await open(page);
  await page.getByTestId("shortcut-send").click();
  const watched = await watch(page);
  await enter(page);
  await amount(page, "1.5");
  await expect(note(page)).toContainText(PRIVATE);
  await pick(page, "core");
  await expect(note(page)).toContainText(PUBLIC);
  await page.waitForTimeout(1000);
  await expect(note(page)).toContainText(PUBLIC);
  const { shown, looks } = await watched();
  expect(shown).toHaveLength(2);
  expect(looks).toBeLessThan(8);
});

test("once earlier payments are read again and there is none, the wallet goes on to their Dash address", async ({ page }) => {
  await open(page);
  await page.getByTestId("shortcut-send").click();
  await watch(page);
  await enter(page);
  await amount(page, "1.5");
  await expect(note(page)).toContainText(PRIVATE);
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", null));
  await clear(page);
  await enter(page);
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});

test("with an earlier payment open, an amount no balance pays alone is refused: both don't pay together", async ({ page }) => {
  await open(page, 100_000_000);
  await seedEarlier(page, { as: "warn" });
  await toMallory(page);
  await amount(page, "2");
  await expect(page.getByTestId("pay-problem")).not.toBeEmpty();
  await page.waitForTimeout(700);
  await expect(pays(page)).toHaveCount(0);
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("Max with an earlier payment open keeps their Shielded address and its question", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^4\.9/);
  await page.waitForTimeout(700);
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("once the user said that it didn't arrive, the wallet chooses again", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await amount(page, "1.5");
  await page.getByTestId("earlier-not-arrived").click();
  await expect(question(page)).toHaveCount(0);
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});

test("with nothing in Shielded, the wallet chooses their Dash address again once the user said that it didn't arrive", async ({ page }) => {
  await open(page);
  await poolNews(page, { balance: "0" });
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await amount(page, "0.5");
  await expect(note(page)).toContainText(PRIVATE);
  await page.getByTestId("earlier-not-arrived").click();
  await expect(question(page)).toHaveCount(0);
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});

test("with nothing in Shielded, an earlier payment is asked about too, before it is known and after", async ({ page }) => {
  await open(page);
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.balance = "0"));
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await amount(page, "0.5");
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.pendingShields = [];
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await page.getByTestId("sidebar-home").click();
  await toMallory(page);
  await expect(note(page)).toContainText(PUBLIC);
  await seedEarlier(page, { used: true });
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
});

test("the Dash wallet picked before the recipient pays their Dash address, once an earlier payment is answered for", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true });
  await page.getByTestId("shortcut-send").click();
  await pick(page, "core");
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await amount(page, "0.5");
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PUBLIC);
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await expect(review(page)).toBeDisabled();
  await page.getByTestId("earlier-arrived").click();
  await expect(review(page)).toBeEnabled();
  await expect(note(page)).toContainText(PUBLIC);
});

const MAY_STILL = FROM_SHIELDED.lost;
const warning = (page: Page) => page.getByTestId("earlier-warning-text");
for (const order of ["before", "after"] as const)
  test(`the Dash wallet picked ${order} the username: Review warns of an earlier payment from Shielded`, async ({ page }) => {
    await open(page);
    await poolNews(page, { unresolved: true });
    await page.getByTestId("shortcut-send").click();
    if (order === "before") await pick(page, "core");
    await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
    await expect(note(page)).toBeVisible();
    if (order === "after") await pick(page, "core");
    await amount(page, "0.5");
    await expect(note(page)).toContainText(PUBLIC);
    await review(page).and(page.locator(":enabled")).click();
    await expect(warning(page)).toContainText(MAY_STILL);
    expect(await made(page, PAID)).toEqual([]);
  });

for (const before of [false, true])
  test(`a username with a Dash address alone is paid from the Dash wallet${before ? ", with the Dash wallet picked before them" : ""}`, async ({ page }) => {
    await open(page);
    await page.evaluate((who) => {
      Object.assign(window.__dwFixture!.world.dashpay.tips![who]!, { shielded: null, platform: null });
    }, IDENTITY.mallory);
    await page.evaluate((identity) => {
      const s = window.__dwFixture!.world.pending.shielded!;
      s.activity = [{ id: "a0", kind: "sent", direction: "out", credits: "50000000000", feeCredits: "20000000", counterparty: null, memo: null, blockHeight: null, status: "pending", createdAt: 1, contact: { identity, username: "bob", displayName: null, avatarUrl: null } }, ...s.activity];
    }, IDENTITY.bob);
    await poolNews(page, { unresolved: true });
    await page.getByTestId("shortcut-send").click();
    if (before) await pick(page, "core");
    await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
    await amount(page, before ? "0.5" : "1.5");
    await expect(note(page)).toContainText(PUBLIC);
    await review(page).and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect.poll(() => made(page, ["draft_broadcast"])).toHaveLength(1);
  });

for (const go of ["Send", "Create unsigned"] as const)
test(`an earlier payment from Shielded that turns up behind the review stops the Dash wallet picked before the username: ${go}`, async ({ page }) => {
  await open(page);
  await page.getByTestId("shortcut-send").click();
  await pick(page, "core");
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await amount(page, "0.5");
  await expect(note(page)).toContainText(PUBLIC);
  await review(page).and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.unresolved = [{ activityId: "a0", transition: "ab".repeat(32), attempts: 1 }];
  });
  if (go === "Send") await page.getByTestId("pay-confirm-send").click();
  else await createUnsignedFromDetails(page);
  await expect(page.getByTestId("pay-result")).toBeVisible();
  await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
  expect(await made(page, PAID)).toEqual([]);
  await page.getByTestId("pay-result").getByRole("button").last().click();
  await expect(warning(page)).toContainText(MAY_STILL);
});

for (const way of ["link", "list"] as const)
  test(`Mixed picked before anybody is entered pays the first contact, and no other: ${way}`, async ({ page }) => {
    await open(page);
    await page.getByTestId("shortcut-send").click();
    await page.getByTestId("pay-from-mixed").locator("input").check();
    const bob = async () => {
      if (way === "link") return page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.bob}&username=bob`);
      await page.getByTestId("pay-contacts").click();
      await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
    };
    await bob();
    await expect(page.getByTestId("pay-contact-form")).toBeVisible();
    await expect(page.getByTestId("pay-from-mixed").locator("input")).toBeChecked();
    await clear(page);
    await bob();
    await expect(page.getByTestId("pay-contact-form")).toBeVisible();
    await expect(page.getByTestId("pay-from-mixed").locator("input")).not.toBeChecked();
  });

for (const [who, dash, duffs] of [["the Dash wallet", "1.5", 500_000_000], ["both balances", "2", 100_000_000]] as const)
  test(`an earlier payment that turns up behind the open review of ${who} stops it before anything moves, and is asked about`, async ({ page }) => {
    await open(page, duffs);
    await toMallory(page);
    await amount(page, dash);
    await expect(note(page)).toContainText(PUBLIC);
    await review(page).and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    // No event tells the form: only what is read as the payment is authorized shows it.
    await page.evaluate((identity) => {
      const f = window.__dwFixture!;
      const recipient = f.world.dashpay.tips![identity].shielded!;
      f.world.pending.shielded!.pendingShields.push({ txid: "c0ffee05".repeat(8), duffs: 50_010_000, proved: true, consumptionUnknown: true, used: true, recipient, recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } });
    }, IDENTITY.mallory);
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result")).toContainText("The payment changed. Review it again.");
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("pay-result").getByRole("button").last().click();
    await expect(question(page)).toBeVisible();
    await expect(review(page)).toBeDisabled();
  });

test("an earlier payment that turns up while the missing part moves stops the payment, and the result says where that Dash is", async ({ page }) => {
  await open(page, 100_000_000);
  await toMallory(page);
  await amount(page, "2");
  await review(page).and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await seedEarlier(page, { used: true });
  await landed(page);
  await expect(page.getByTestId("pay-result")).toContainText("What moved from your Shielded balance is in your Dash wallet now", { timeout: REACHED });
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});

/** They said that it didn't arrive, and it has. */
const CAME: EarlierWorld = { used: true, said: { arrived: false, at: 1 }, look: "arrived" };
const untold = (page: Page) => page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.untold ?? []).length);

for (const [by, slow] of [["mouse", ""], ["keyboard", ""], ["mouse", " of a slow engine"], ["keyboard", " of a slow engine"]] as const)
  test(`an earlier payment that arrived after all is told first, and the next one goes to their Dash address, by ${by}${slow}`, async ({ page }) => {
    if (slow) test.slow();
    await open(page, 500_000_000, slow && "&delay=40");
    await seedEarlier(page, CAME);
    await toMallory(page);
    await amount(page, "1.5");
    await expect(review(page)).toBeEnabled();
    await page.waitForTimeout(700);
    await expect(note(page)).toContainText(PRIVATE);
    await expect(question(page)).toHaveCount(0);
    await review(page).click();
    await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toContainText("arrived");
    expect(await untold(page)).toBe(1);
    if (by === "mouse") await page.getByTestId("pay-route-review-again").click();
    else {
      // A key that approved the payment is not one that reviews it again.
      await page.waitForTimeout(1_000);
      await page.getByTestId("pay-route-review-again").press("Enter");
    }
    await expect.poll(() => untold(page)).toBe(0);
    await expect(note(page)).toContainText(PUBLIC);
    await page.waitForTimeout(500);
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await expect(page.getByTestId("pay-amount")).toHaveValue("1.5");
    await review(page).and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: REACHED });
    expect((await made(page, PAID)).slice(-1)).toEqual(["draft_broadcast"]);
  });

test("while the wallet can't keep that the arrival was read, Review from the refusal goes back to the form, and opens nothing", async ({ page }) => {
  await open(page);
  await seedEarlier(page, CAME);
  await toMallory(page);
  await amount(page, "1.5");
  await review(page).and(page.locator(":enabled")).click();
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-refused")).toContainText("arrived");
  await page.evaluate(() => window.__dwFixture!.fail("answer_earlier_payment", "feature"));
  await page.getByTestId("pay-route-review-again").click();
  await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
  await expect(review(page)).toBeEnabled();
  await page.waitForTimeout(700);
  await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
  await expect(note(page)).toContainText(PRIVATE);
});

test("an answer that finds the payment arrived leaves no button of its question, while the next look runs and after", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true, look: "arrived" });
  await toMallory(page);
  await amount(page, "0.5");
  await expect(page.getByTestId("earlier-not-arrived")).toBeEnabled();
  const look = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await page.getByTestId("earlier-not-arrived").click();
  await expect(page.getByTestId("earlier-answer-status")).toHaveText("Checking your earlier payment…");
  await page.waitForTimeout(300);
  await expect(page.getByTestId("earlier-arrived").and(page.locator(":enabled"))).toHaveCount(0);
  await expect(page.getByTestId("earlier-not-arrived").and(page.locator(":enabled"))).toHaveCount(0);
  await look.evaluate((go) => go());
  await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
  await expect(page.getByTestId("earlier-arrived")).toHaveCount(0);
  await expect(review(page)).toBeEnabled();
});

test("an earlier payment that arrived after all is told on the form where the amount needs both balances, which pay then", async ({ page }) => {
  await open(page, 100_000_000);
  await seedEarlier(page, CAME);
  await toMallory(page);
  await amount(page, "2");
  await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
  // Typing on counts as reading it, and the line stays while the form pays them.
  await page.getByTestId("pay-amount").press("End");
  await page.getByTestId("pay-amount").pressSequentially(".1");
  await expect.poll(() => untold(page)).toBe(0);
  await expect(note(page)).toContainText(PUBLIC);
  await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
  await expect(review(page)).toBeEnabled();
});

for (const why of ["scrolled out of view", "covered", "the page hidden"] as const)
  test(`on the form too, an arrival doesn't count as read unless it was on the screen: ${why}`, async ({ page }) => {
    await open(page, 100_000_000);
    await seedEarlier(page, CAME);
    await toMallory(page);
    // Filled, not typed: no press yet.
    await amount(page, "2");
    const line = page.getByTestId("earlier-shown");
    await expect(line).toContainText("arrived");
    const away = (on: boolean) =>
      page.evaluate(([why, on]) => {
        const el = document.querySelector<HTMLElement>("[data-testid=earlier-shown]")!;
        if (why === "scrolled out of view") el.style.cssText = on ? "position: relative; top: 3000px" : "";
        else if (why === "covered") {
          document.getElementById("cover")?.remove();
          if (!on) return;
          const cover = document.body.appendChild(document.createElement("div"));
          cover.id = "cover";
          cover.style.cssText = "position: fixed; inset: 0; z-index: 99999; background: #000";
        } else Object.defineProperty(document, "visibilityState", { configurable: true, get: () => (on ? "hidden" : "visible") });
      }, [why, on] as const);
    await away(true);
    await page.keyboard.press("End");
    await page.mouse.click(5, 5);
    await page.waitForTimeout(300);
    expect(await untold(page)).toBe(1);
    await expect(note(page)).toContainText(PRIVATE);
    await away(false);
    await page.getByTestId("pay-amount").press("End");
    await expect.poll(() => untold(page)).toBe(0);
    await expect(note(page)).toContainText(PUBLIC);
    await expect(line).toContainText("arrived");
  });

test("an earlier payment found to have arrived as the user said it didn't: that stays on the form, also with Review pressed at once", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true, look: "arrived" });
  await toMallory(page);
  await amount(page, "1.5");
  await page.getByTestId("earlier-not-arrived").click();
  await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
  await expect(note(page)).toContainText(PRIVATE);
  await review(page).and(page.locator(":enabled")).click();
  await expect.poll(() => untold(page)).toBe(0);
  await page.waitForTimeout(700);
  await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
  expect(await made(page, PAID)).toEqual([]);
});

for (const duffs of [0, 500_000_000])
  test(`with nothing in Shielded and ${duffs === 0 ? "nothing" : "enough"} in the Dash wallet, the form tells that an earlier payment arrived`, async ({ page }) => {
    await open(page, duffs);
    await poolNews(page, { balance: "0" });
    await seedEarlier(page, CAME);
    await toMallory(page);
    await expect(note(page)).toContainText(PRIVATE);
    await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
    await page.getByTestId("earlier-shown").click();
    await expect.poll(() => untold(page)).toBe(0);
    await expect(note(page)).toContainText(duffs > 0 ? PUBLIC : "at a public Platform address");
    if (duffs > 0) await expect(page.getByTestId("earlier-shown")).toContainText("arrived");
    await amount(page, "0.5");
    if (duffs > 0) await expect(review(page)).toBeEnabled();
  });

test("their Dash address waits for each new look, and a look that failed takes it back until one says that there is none", async ({ page }) => {
  await open(page);
  await toMallory(page);
  await amount(page, "1.5");
  await expect(note(page)).toContainText(PUBLIC);
  // Another transfer's news has them read again.
  const news = (txid: string) => page.evaluate((txid) => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.pendingShields = [{ txid, duffs: 1_000_000, proved: true, consumptionUnknown: true, recipient: "tdash1z" + "q".repeat(76) }];
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, txid);
  const again = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await news("a1".repeat(32));
  await expect(review(page)).toBeDisabled();
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeDisabled();
  await again.evaluate((go) => go());
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", "feature"));
  await news("c3".repeat(32));
  await expect(note(page)).toContainText(PRIVATE);
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", null));
  await news("d4".repeat(32));
  await expect(note(page)).toContainText(PUBLIC);
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "feature"));
  await news("b2".repeat(32));
  await expect(note(page)).toContainText(PRIVATE);
  await expect(question(page)).toContainText("Couldn't check");
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", null));
  const retry = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await page.getByTestId("earlier-again").click();
  await expect(page.getByTestId("earlier-payment")).toHaveAttribute("data-state", "looking");
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
  await retry.evaluate((go) => go());
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});

test("where the earlier payments can't be read and the amount needs both balances, the form says so and tries again", async ({ page }) => {
  await open(page, 100_000_000);
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "feature"));
  await toMallory(page);
  await amount(page, "2");
  await expect(question(page)).toContainText("Couldn't check");
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", null));
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments"));
  await page.getByTestId("earlier-again").click();
  await expect(page.getByTestId("earlier-payment")).toHaveAttribute("data-state", "looking");
  await expect(review(page)).toBeDisabled();
  await release.evaluate((go) => go());
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});

test("an earlier payment that arrives behind the review of their Dash address stops it before anything moves", async ({ page }) => {
  await open(page);
  await toMallory(page);
  await amount(page, "1.5");
  await expect(note(page)).toContainText(PUBLIC);
  await review(page).and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.evaluate((identity) => {
    const f = window.__dwFixture!;
    const recipient = f.world.dashpay.tips![identity].shielded!;
    f.world.pending.shielded!.untold = [{ txid: "c0ffee05".repeat(8), duffs: 50_010_000, proved: true, consumptionUnknown: true, used: true, recipient, recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } }];
  }, IDENTITY.mallory);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result")).toContainText("The payment changed. Review it again.");
  expect(await made(page, PAID)).toEqual([]);
  await page.getByTestId("pay-result").getByRole("button").last().click();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(question(page)).toHaveCount(0);
  await expect(review(page)).toBeEnabled();
});

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
test("a two-step payment under way to the same address: no other balance pays it again by itself, with a note neither", async ({ page }) => {
  await page.goto(fixtureUrl("two-step-moving", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  for (const dash of ["0.5", "1.5"]) {
    await amount(page, dash);
    await expect(page.getByTestId("pay-problem")).toHaveText("Another payment is pending. Wait for it to finish or cancel it first.");
    await expect(review(page)).toBeDisabled();
  }
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-message").fill("Rent");
  await page.waitForTimeout(700);
  await expect(review(page)).toBeDisabled();
  // The user's own choice stands.
  await pick(page, "core");
  await expect(review(page)).toBeEnabled();
});

const WAITS = "Another payment is pending. Wait for it to finish or cancel it first.";
const OTHER = "yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6";
const held = async (page: Page) => {
  await expect(page.getByTestId("pay-problem")).toHaveText(WAITS);
  await page.waitForTimeout(700);
  await expect(page.getByTestId("pay-problem")).toHaveText(WAITS);
  await expect(review(page)).toBeDisabled();
};
async function twoStep(page: Page) {
  await page.goto(fixtureUrl("two-step-moving", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
}

for (const balance of ["core", "shielded"] as const)
  test(`a balance picked before the recipient waits for a two-step payment to them too: ${balance}`, async ({ page }) => {
    await twoStep(page);
    await pick(page, balance);
    await page.getByTestId("pay-address").fill(PAYEE);
    await amount(page, "0.5");
    await expect(page.getByTestId(`pay-from-${balance}`).locator("input")).toBeChecked();
    await held(page);
    // Picked for them, it pays them.
    if (balance === "core") await pick(page, "shielded");
    await pick(page, "core");
    await expect(review(page)).toBeEnabled();
  });

test("a balance picked for someone else waits for a two-step payment to the next recipient too", async ({ page }) => {
  await twoStep(page);
  await page.getByTestId("pay-address").fill(OTHER);
  await amount(page, "0.5");
  await expect(review(page)).toBeEnabled();
  await pick(page, "core");
  await expect(review(page)).toBeEnabled();
  await page.getByTestId("pay-address").fill(PAYEE);
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await held(page);
});

test("a balance picked while the recipient is still being read waits for a two-step payment to them too", async ({ page }) => {
  await twoStep(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("classify_address", undefined, true));
  await page.getByTestId("pay-address").fill(PAYEE);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("classify_address"))).toBe(true);
  await pick(page, "core");
  await amount(page, "0.5");
  await release.evaluate((go) => go());
  await held(page);
});

test("the Dash wallet the form took for an unsigned transaction is no pick of the user's", async ({ page }) => {
  await open(page);
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await amount(page, "0.5");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-advanced-psbt").locator("summary").click();
  await page.getByTestId("pay-create-psbt").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await twoStepTo(page, PAYEE, true);
  await held(page);
});

const TO_SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
for (const order of ["before", "after"] as const)
  test(`the Dash wallet picked ${order} a Shielded address: Review warns of an earlier payment from Shielded`, async ({ page }) => {
    await open(page);
    await poolNews(page, { unresolved: true });
    await page.getByTestId("shortcut-send").click();
    if (order === "before") await pick(page, "core");
    await page.getByTestId("pay-address").fill(TO_SHIELDED);
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    if (order === "after") await pick(page, "core");
    await amount(page, "0.5");
    await review(page).and(page.locator(":enabled")).click();
    await expect(warning(page)).toContainText("may still go through");
    expect(await made(page, PAID)).toEqual([]);
  });

test("the Dash wallet picked before the username waits for a two-step payment to their Dash address", async ({ page }) => {
  await open(page);
  await twoStepTo(page, await dashAddressOf(page), true);
  await page.getByTestId("shortcut-send").click();
  await pick(page, "core");
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await expect(note(page)).toContainText(PUBLIC);
  await amount(page, "0.5");
  await held(page);
});

for (const before of [false, true])
  test(`a two-step payment to their Dash address that turns up behind the review stops it before anything moves${before ? ", with the Dash wallet picked before the username" : ""}`, async ({ page }) => {
    await open(page);
    await page.getByTestId("shortcut-send").click();
    if (before) await pick(page, "core");
    await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
    await amount(page, "1.5");
    await expect(note(page)).toContainText(PUBLIC);
    await review(page).and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await twoStepTo(page, await dashAddressOf(page));
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result")).toContainText("The payment changed. Review it again.");
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("pay-result").getByRole("button").last().click();
    await held(page);
  });

test("while the two-step payments can't be read, the Dash wallet doesn't step in for Shielded", async ({ page }) => {
  test.slow();
  await page.goto(fixtureUrl("funded", "light", "&fail=send_routes:feature"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await amount(page, "1.5");
  await expect(page.getByTestId("pay-problem")).toContainText("couldn't check");
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.fail("send_routes", null));
  await expect(review(page)).toBeEnabled({ timeout: 40_000 });
});

/** News of the Shielded pool, once `change` was made to it. */
const poolNews = (page: Page, change: { balance?: string; account?: "binding" | "bound"; ready?: boolean; own?: boolean; unresolved?: boolean }) =>
  page.evaluate(({ balance, account, ready, own, unresolved }) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    if (balance !== undefined) s.balance = balance;
    if (account !== undefined) s.account = account;
    if (ready !== undefined) s.ready = ready;
    if (unresolved) s.unresolved = [{ activityId: "a0", transition: "ab".repeat(32), attempts: 1 }];
    // The wallet's own move into Shielded, to nobody.
    if (own) s.pendingShields.push({ txid: "0a".repeat(32), duffs: 1_000_000, proved: false, consumptionUnknown: true });
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, change);

for (const how of ["Shielded empty", "a fee rate of the user's"] as const)
  test(`a two-step payment under way to the same address holds the Dash wallet too, with ${how}`, async ({ page }) => {
    await page.goto(fixtureUrl("two-step-moving", "light"));
    await page.getByTestId("hero").waitFor();
    if (how === "Shielded empty") await poolNews(page, { balance: "0" });
    await page.getByTestId("shortcut-send").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await openPaySection(page, "pay-more-options");
    if (how !== "Shielded empty") await page.getByTestId("fee-custom").check();
    await amount(page, "0.5");
    await expect(page.getByTestId("pay-problem")).toHaveText("Another payment is pending. Wait for it to finish or cancel it first.");
    await expect(review(page)).toBeDisabled();
    await page.getByTestId("pay-advanced-psbt").locator("summary").click();
    await expect(page.getByTestId("pay-create-psbt")).toBeDisabled();
    await page.getByTestId("pay-address").fill("yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6");
    await expect(page.getByText("Another payment is pending.")).toHaveCount(0);
  });

for (const shielded of ["empty", "funded"] as const)
  test(`another transfer's news moves no address once none is open to them (Shielded ${shielded})`, async ({ page }) => {
    await open(page);
    if (shielded === "empty") await poolNews(page, { balance: "0" });
    await toMallory(page);
    await amount(page, "1.5");
    await expect(note(page)).toContainText(PUBLIC);
    await expect(review(page)).toBeEnabled();
    await note(page).evaluate((el) => {
      const seen = ((window as unknown as { __notes: string[] }).__notes = [] as string[]);
      new MutationObserver(() => seen.push(document.querySelector("[data-testid=pay-recipient-note]")?.textContent ?? "")).observe(el.closest("main")!, { subtree: true, childList: true, characterData: true });
    });
    await poolNews(page, { own: true });
    await page.waitForTimeout(1_500);
    await expect(review(page)).toBeEnabled();
    await expect(note(page)).toContainText(PUBLIC);
    expect((await page.evaluate(() => (window as unknown as { __notes: string[] }).__notes)).filter((n) => n.includes("privately"))).toEqual([]);
  });

test("while the Shielded account's own spends aren't read yet, no address is chosen", async ({ page }) => {
  await open(page);
  await poolNews(page, { account: "binding", ready: false });
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await page.waitForTimeout(1_500);
  await expect(note(page)).toHaveCount(0);
  await poolNews(page, { account: "bound", ready: true });
  await expect(note(page)).toContainText(PRIVATE);
});

test("coins chosen before the recipient pay their Shielded address while an earlier payment is open", async ({ page }) => {
  await open(page);
  await poolNews(page, { balance: "0" });
  await seedEarlier(page, { used: true });
  await page.getByTestId("shortcut-send").click();
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  await expect(page.getByTestId("coins-sheet")).toBeVisible();
  await page.getByTestId("coin-table").locator("tbody input:enabled").first().check();
  await page.getByTestId("coins-done").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await amount(page, "0.5");
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

/** A payment of both balances to them whose own move has no result though its Dash arrives. */
async function moveUnknown(page: Page) {
  await open(page, 100_000_000);
  await toMallory(page);
  await amount(page, "2");
  await expect(note(page)).toContainText(PUBLIC);
  await review(page).and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await landed(page);
  await expect(page.getByTestId("pay-result")).toContainText("What moved from your Shielded balance is in your Dash wallet now, or on its way there.", { timeout: REACHED });
}

test("the payment's own move stays without a result though its Dash arrived: nothing is paid, and the result says where the Dash is", async ({ page }) => {
  await moveUnknown(page);
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});

test("once the payment's own move is settled, Send goes on by itself with the Dash it brought, and moves none again", async ({ page }) => {
  await moveUnknown(page);
  await page.getByTestId("pay-result").getByRole("button").last().click();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("2");
  await page.waitForTimeout(700);
  await expect(review(page)).toBeDisabled();
  await expect(note(page)).toContainText(PRIVATE);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    s.unresolved = [];
    s.activity[0].status = "confirmed";
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await expect(note(page)).toContainText(PUBLIC);
  await review(page).and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: REACHED });
  expect(await made(page, PAID)).toEqual(["unshield_to_core", "draft_broadcast"]);
});

test("a balance the user picked, and its Max, stay as the earlier payment is settled", async ({ page }) => {
  await open(page);
  await poolNews(page, { balance: "0" });
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await expect(question(page)).toBeVisible();
  // Its tile is on already where the wallet chose it.
  await pick(page, "shielded");
  await pick(page, "core");
  await expect(note(page)).toContainText(PUBLIC);
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("5.00");
  const max = await page.getByTestId("pay-amount").inputValue();
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.pendingShields = []));
  await poolNews(page, {});
  await page.waitForTimeout(1_000);
  await expect(page.getByTestId("pay-amount")).toHaveValue(max);
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});
