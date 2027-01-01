import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { EARLIER } from "./earlierPayment";
import { authorize, createUnsignedFromDetails, fixtureUrl, openPaySection } from "./helpers";
import { dashWalletHolds, landed, made, pick, REACHED } from "./sendFunds";

// An earlier payment from the Dash wallet to someone's Shielded address, and a new one to the same person, whichever
// balance pays it and at whichever of their addresses (EarlierPayment.tsx): mallory by username, and bob, a contact.

const PAID = ["contact_pay", "platform_send", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const review = (page: Page) => page.getByTestId("pay-continue");
const reviews = (page: Page) => review(page).and(page.locator(":enabled")).click();
const question = (page: Page) => page.getByTestId("earlier-text");

type Who = "mallory" | "bob";
type Earlier = { used?: boolean; as?: "warn" | "unchecked"; more?: number; arrived?: boolean; /** The form hears of it. */ news?: boolean };

/** That payment to `who`, known by who they are: they receive at another Shielded address now. */
async function paidBefore(page: Page, who: Who, { used = false, as, more = 0, arrived = false, news = true }: Earlier) {
  await page.evaluate(
    ({ identity, who, first, used, as, more, arrived, news }) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      const one = (txid: string) => ({ txid, duffs: 50_010_000, proved: true, consumptionUnknown: true, ...(used && { used }), recipient: "tdash1z" + "r".repeat(76), recipientUser: { identity, username: who, displayName: null, avatarUrl: null } });
      const all = [one(first), ...Array.from({ length: more }, (_, i) => one(`${i}`.repeat(64)))];
      if (arrived) s.untold = all;
      else s.pendingShields = all;
      if (as) s.earlier = Object.fromEntries(all.map((p) => [p.txid, as]));
      if (news) f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    },
    { identity: IDENTITY[who], who, first: EARLIER, used, as, more, arrived, news },
  );
}

async function open(page: Page, duffs = 500_000_000) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, duffs);
}

type Balance = "core" | "shielded" | "platform";
type Way = { name: string; who: Who; says: string; fill(page: Page): Promise<void>; go(page: Page): Promise<void>; refused: string; again: string; /** What shows that it was paid. */ paid: string };

const byUsername = (balance: Balance) => async (page: Page) => {
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await pick(page, balance);
  await page.getByTestId("pay-amount").fill("0.01");
};
const toBob = (balance: Balance) => async (page: Page) => {
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
  await expect(page.getByTestId("pay-contact-form")).toBeVisible();
  await pick(page, balance);
  await page.getByTestId("pay-amount").fill("0.01");
};
const confirms = async (page: Page) => {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
};

const WAYS: Way[] = [
  { name: "a username from the Dash wallet", who: "mallory", says: "@mallory", fill: byUsername("core"), go: confirms, refused: "pay-result-text", again: "pay-result-review", paid: "pay-result-sent" },
  { name: "a username from Platform", who: "mallory", says: "@mallory", fill: byUsername("platform"), go: (page) => authorize(page, page.getByTestId("platform-send-go")), refused: "platform-send-refusal", again: "platform-send-review-again", paid: "platform-send-outcome-title" },
  { name: "a contact from the Dash wallet", who: "bob", says: "Bob", fill: toBob("core"), go: confirms, refused: "pay-result-text", again: "pay-result-review", paid: "pay-result-sent" },
  { name: "a contact from Shielded", who: "bob", says: "Bob", fill: toBob("shielded"), go: (page) => authorize(page, page.getByTestId("pay-balance-go")), refused: "pay-balance-refusal", again: "pay-balance-review-again", paid: "pay-balance-outcome-title" },
];

/** How many payments the Shielded and the Platform balance recorded: a refused one is in neither. */
const recorded = (page: Page) => page.evaluate(() => {
  const { platform, shielded } = window.__dwFixture!.world.pending;
  return (platform?.activity.length ?? 0) + shielded!.activity.length;
});

/** What the engine was told of whom the last payment is to. */
const told = (page: Page) => page.evaluate(() => {
  const drafts = Object.values(window.__dwFixture!.world.send.drafts);
  return drafts.map((d) => ({ payee: d.payee?.identity ?? null, accepted: d.acceptEarlier ?? [] })).at(-1) ?? null;
});

for (const way of WAYS) {
  test(`${way.name}: an earlier payment that may have arrived is asked about before Review, and the answer frees it`, async ({ page }) => {
    await open(page);
    await paidBefore(page, way.who, { used: true });
    await way.fill(page);
    await expect(question(page)).toContainText(`Did ${way.says}`);
    await expect(question(page)).toContainText("get your earlier payment");
    await expect(review(page)).toBeDisabled();
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("earlier-not-arrived").click();
    await expect(question(page)).toHaveCount(0);
    await expect(review(page)).toBeFocused();
    await reviews(page);
    await way.go(page);
    await expect(page.getByTestId(way.paid)).toBeVisible();
    expect(await made(page, PAID)).toHaveLength(1);
  });

  test(`${way.name}: an earlier payment that may still go through is warned of once, and "Send anyway" pays`, async ({ page }) => {
    await open(page);
    await paidBefore(page, way.who, { as: "warn", more: 1 });
    await way.fill(page);
    await reviews(page);
    await expect(page.getByTestId("earlier-warning-text")).toHaveText(new RegExp(`Your 2 earlier payments to ${way.says}.* may still go through`));
    await page.getByTestId("earlier-back").click();
    expect(await made(page, PAID)).toEqual([]);
    await reviews(page);
    await page.getByTestId("earlier-go").click();
    await way.go(page);
    await expect(page.getByTestId(way.paid)).toBeVisible();
    expect(await made(page, PAID)).toHaveLength(1);
  });

  test(`${way.name}: an earlier payment that turns up behind the review stops it, and is asked about then`, async ({ page }) => {
    await open(page);
    await way.fill(page);
    await reviews(page);
    // No event tells the form.
    await paidBefore(page, way.who, { used: true, news: false });
    const rows = await recorded(page);
    await way.go(page);
    await expect(page.getByTestId(way.refused)).toContainText("The app can't tell if an earlier payment arrived. Review this payment again before sending.");
    expect(await made(page, ["draft_broadcast", "unshield_to_core"])).toEqual([]);
    expect(await recorded(page)).toBe(rows);
    await page.getByTestId(way.again).click();
    await expect(question(page)).toContainText(`Did ${way.says}`);
    await expect(review(page)).toBeDisabled();
  });

  test(`${way.name}: an earlier payment that arrived after all is told, and the next one goes`, async ({ page }) => {
    await open(page);
    await paidBefore(page, way.who, { used: true, arrived: true });
    await way.fill(page);
    await reviews(page);
    const rows = await recorded(page);
    await way.go(page);
    await expect(page.getByTestId(way.refused)).toContainText("Your earlier payment arrived after all, so this one wasn't sent.");
    expect(await made(page, ["draft_broadcast", "unshield_to_core"])).toEqual([]);
    expect(await recorded(page)).toBe(rows);
    await page.getByTestId(way.again).click();
    await expect.poll(() => page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.untold ?? []).length)).toBe(0);
    if (way.refused === "platform-send-refusal") await reviews(page);
    await way.go(page);
    await expect(page.getByTestId(way.paid)).toBeVisible();
    await expect(page.getByTestId(way.refused)).toHaveCount(0);
  });
}

test("with a question open, Create unsigned waits for its answer and says why", async ({ page }) => {
  await open(page);
  await paidBefore(page, "mallory", { used: true });
  await byUsername("core")(page);
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-advanced-psbt").locator("summary").click();
  const create = page.getByTestId("pay-create-psbt");
  await expect(create).toBeDisabled();
  await expect(create).toHaveAttribute("title", /^Did @mallory get your earlier payment/);
  await page.getByTestId("earlier-not-arrived").click();
  await expect(create).toBeEnabled();
});

test("the engine is told whom a payment is to, and what the user was warned of", async ({ page }) => {
  await open(page);
  await byUsername("core")(page);
  await expect.poll(() => told(page)).toEqual({ payee: IDENTITY.mallory, accepted: [] });
  await paidBefore(page, "mallory", { as: "warn" });
  await reviews(page);
  await page.getByTestId("earlier-go").click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  const prepare = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_prepare"));
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => told(page)).toEqual({ payee: IDENTITY.mallory, accepted: [EARLIER] });
  await prepare.evaluate((go) => go());
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("an unsigned transaction to them is stopped the same way, and an arrival is told once", async ({ page }) => {
  await open(page);
  await byUsername("core")(page);
  await reviews(page);
  await paidBefore(page, "mallory", { used: true, arrived: true, news: false });
  await createUnsignedFromDetails(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText("Your earlier payment arrived after all, so this one wasn't sent.");
  await page.getByTestId("pay-result-review").click();
  await expect.poll(() => page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.untold ?? []).length)).toBe(0);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await paidBefore(page, "mallory", { used: true, news: false });
  await createUnsignedFromDetails(page);
  await expect(page.getByTestId("pay-result-text")).toContainText("The app can't tell if an earlier payment arrived.");
  await page.getByTestId("pay-result-review").click();
  await expect(question(page)).toContainText("Did @mallory");
});

const hold = (page: Page, all = true) => page.evaluateHandle((all) => window.__dwFixture!.hold("earlier_payments", undefined, all), all);
const reads = (page: Page, works: boolean) => page.evaluate((works) => window.__dwFixture!.fail("earlier_payments", works ? null : "feature"), works);
const checking = (page: Page) => expect(page.getByTestId("earlier-payment")).toHaveText("Checking your earlier payment…");

/** Another transfer's news has the earlier payments read again; Review is `pressed` as soon as that began. */
const readAgain = (page: Page, pressed = false) => page.evaluate(async (pressed) => {
  const f = window.__dwFixture!;
  const s = f.world.pending.shielded!;
  const reads = () => f.calls.filter((c) => c === "earlier_payments").length;
  const before = reads();
  s.pendingShields = [...s.pendingShields, { txid: "a1".repeat(32), duffs: 1_000_000, proved: true, consumptionUnknown: true, recipient: "tdash1z" + "q".repeat(76) }];
  f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  while (reads() === before) await new Promise(requestAnimationFrame);
  if (pressed) document.querySelector<HTMLButtonElement>('[data-testid="pay-continue"]')!.click();
}, pressed);

for (const way of WAYS) {
  test(`${way.name}: Review pressed while the earlier payments are read again opens once they are`, async ({ page }) => {
    await open(page);
    await way.fill(page);
    await expect(review(page)).toBeEnabled();
    const again = await hold(page);
    await readAgain(page, true);
    await checking(page);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await again.evaluate((go) => go());
    await way.go(page);
    await expect(page.getByTestId(way.paid)).toBeVisible();
    expect(await made(page, PAID)).toHaveLength(1);
  });

  test(`${way.name}: the warning stays while they are read again, and goes on only after`, async ({ page }) => {
    await open(page);
    await paidBefore(page, way.who, { as: "warn" });
    await way.fill(page);
    await reviews(page);
    const again = await hold(page);
    await readAgain(page);
    await page.getByTestId("earlier-go").click();
    await page.waitForTimeout(700);
    await expect(page.getByTestId("earlier-warning-text")).toBeVisible();
    expect(await made(page, PAID)).toEqual([]);
    await again.evaluate((then) => then());
    await way.go(page);
    await expect(page.getByTestId(way.paid)).toBeVisible();
    expect(await made(page, PAID)).toHaveLength(1);
  });

  test(`${way.name}: Review waits until the earlier payments are read, also when they are read again`, async ({ page }) => {
    await open(page);
    const first = await hold(page);
    await way.fill(page);
    await checking(page);
    await expect(review(page)).toBeDisabled();
    await first.evaluate((go) => go());
    await expect(review(page)).toBeEnabled();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    const again = await hold(page);
    await readAgain(page);
    await checking(page);
    await expect(review(page)).toBeDisabled();
    expect(await made(page, PAID)).toEqual([]);
    await again.evaluate((go) => go());
    await expect(review(page)).toBeEnabled();
  });

  test(`${way.name}: where the earlier payments can't be read, Review waits and the form tries again`, async ({ page }) => {
    await open(page);
    await reads(page, false);
    await way.fill(page);
    await expect(question(page)).toHaveText("Couldn't check the earlier payment just now. Try again.");
    await expect(review(page)).toBeDisabled();
    await reads(page, true);
    const release = await hold(page);
    await page.getByTestId("earlier-again").click();
    await checking(page);
    await expect(review(page)).toBeDisabled();
    await release.evaluate((go) => go());
    await expect(review(page)).toBeEnabled();
    expect(await made(page, PAID)).toEqual([]);
  });

  test(`${way.name}: an answer that comes late takes no newer one's place`, async ({ page }) => {
    await open(page);
    await way.fill(page);
    await expect(review(page)).toBeEnabled();
    const older = await hold(page, false);
    await readAgain(page);
    await checking(page);
    await paidBefore(page, way.who, { used: true });
    await expect(question(page)).toContainText(`Did ${way.says}`);
    await older.evaluate((go) => go());
    await page.waitForTimeout(700);
    await expect(question(page)).toContainText(`Did ${way.says}`);
    await expect(review(page)).toBeDisabled();
  });
}

for (const [what, change] of [
  ["the amount is edited", (page: Page) => page.getByTestId("pay-amount").fill("0.02")],
  ["the amount is edited and put back", async (page: Page) => (await page.getByTestId("pay-amount").fill("0.02"), await page.getByTestId("pay-amount").fill("0.01"))],
  ["another balance is picked", (page: Page) => pick(page, "shielded")],
  ["the recipient is cleared", (page: Page) => page.getByRole("button", { name: "Clear recipient" }).click()],
  ["Send is left", async (page: Page) => (await page.getByTestId("sidebar-activity").click(), await page.getByTestId("sidebar-pay").click())],
] as const)
  test(`Review pressed while the earlier payments are read opens nothing once ${what}`, async ({ page }) => {
    await open(page);
    await byUsername("core")(page);
    await expect(review(page)).toBeEnabled();
    const again = await hold(page);
    await readAgain(page, true);
    await change(page);
    await again.evaluate((go) => go());
    await page.waitForTimeout(1_000);
    await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  });

test("Review pressed opens also where the payment's fee is read again meanwhile", async ({ page }) => {
  await open(page);
  await byUsername("core")(page);
  await expect(review(page)).toBeEnabled();
  const again = await hold(page);
  const fee = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_estimate", undefined, true));
  await readAgain(page, true);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, txids: [] });
  });
  await again.evaluate((go) => go());
  await page.waitForTimeout(300);
  await fee.evaluate((go) => go());
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
});

test("with a balance the user picked, a status that can't be read has the earlier payments read again", async ({ page }) => {
  await open(page);
  await byUsername("core")(page);
  await expect(review(page)).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", "feature"));
  await paidBefore(page, "mallory", { used: true });
  await expect(question(page)).toContainText("Did @mallory");
  await expect(review(page)).toBeDisabled();
});

for (const from of ["shielded", "core"] as const)
  test(`an earlier payment that may have been to anyone is warned of, and they can be paid (${from})`, async ({ page }) => {
    await open(page);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.pendingShields = [{ txid: "c4".repeat(32), duffs: 50_010_000, proved: true, consumptionUnknown: true, recipientUnavailable: true }];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await byUsername(from)(page);
    await reviews(page);
    await expect(page.getByTestId("earlier-warning-text")).toHaveText("An earlier payment from your Dash wallet may still go through, and the app can't tell who it was to. If it was to @mallory, they could get both.");
    await page.getByTestId("earlier-go").click();
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
    if (from === "core") await confirms(page);
    else await authorize(page, page.getByTestId("shielded-go"));
    await expect.poll(async () => (await made(page, PAID)).length).toBe(1);
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
  });

test("an earlier payment that may have been to anyone is warned of before one to a Shielded address", async ({ page }) => {
  await open(page);
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = [{ txid: "c4".repeat(32), duffs: 50_010_000, proved: true, consumptionUnknown: true, recipientUnavailable: true }];
  });
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill("tdash1z" + "q".repeat(76));
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(page.getByTestId("earlier-warning-text")).toHaveText("An earlier payment from your Dash wallet may still go through, and the app can't tell who it was to. If it was to this address, the recipient could get both.");
});

test("of two earlier payments that may have been to anyone, one that comes after the warning is warned of too", async ({ page }) => {
  await open(page);
  const arrives = (n: number) => page.evaluate((n) => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.pendingShields = Array.from({ length: n }, (_, i) => ({ txid: `c${i}`.repeat(32), duffs: 50_010_000, proved: true, consumptionUnknown: true, recipientUnavailable: true }));
  }, n);
  await arrives(1);
  await byUsername("core")(page);
  await reviews(page);
  await page.getByTestId("earlier-go").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  // Nothing tells the form.
  await arrives(2);
  await confirms(page);
  await expect(page.getByTestId("pay-result-text")).toContainText("An earlier payment may still go through.");
  expect(await made(page, PAID)).toEqual([]);
  await page.getByTestId("pay-result-review").click();
  // Neither is said to have been to them.
  await expect(page.getByTestId("earlier-warning-text")).toHaveText([1, 2].map(() => /^An earlier payment from your Dash wallet .* can't tell who it was to\. If it was to @mallory, they could get both\.$/));
  await page.getByTestId("earlier-go").click();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

for (const from of ["core", "auto"] as const)
  test(`while the first Shielded status takes long, a contact who was paid before is asked about all the same (${from})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await paidBefore(page, "bob", { used: true, news: false });
    await page.getByTestId("shortcut-send").click();
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
    await expect(page.getByTestId("pay-contact-form")).toBeVisible();
    if (from === "core") await pick(page, "core");
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(question(page)).toContainText("Did Bob");
    await expect(review(page)).toBeDisabled();
    await page.getByTestId("earlier-not-arrived").click();
    await expect(question(page)).toHaveCount(0);
    if (from === "core") await expect(review(page)).toBeEnabled();
  });

test("an answer is kept at once, and Review waits for what it leaves open, however long the Shielded status takes", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await paidBefore(page, "bob", { used: true, more: 1, news: false });
  await toBob("core")(page);
  await expect(question(page)).toContainText("Did Bob");
  const look = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await page.getByTestId("earlier-not-arrived").click();
  const said = () => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.map((p) => p.said?.arrived));
  await expect.poll(said).toEqual([false, undefined]);
  // Longer than the answer waits for the status.
  await page.waitForTimeout(3_000);
  await expect(page.getByTestId("earlier-not-arrived")).toBeDisabled();
  await expect(page.getByTestId("earlier-answer-status")).toHaveText("Checking your earlier payment…");
  await expect(review(page)).toBeDisabled();
  await look.evaluate((go) => go());
  // The other one is asked about now, and holds Review as the first did.
  await expect(page.getByTestId("earlier-not-arrived")).toBeEnabled();
  await expect(review(page)).toBeDisabled();
  await page.getByTestId("earlier-not-arrived").click();
  await expect(question(page)).toHaveCount(0);
  await expect(review(page)).toBeFocused();
  expect(await said()).toEqual([false, false]);
  // The status comes at last: it asks nothing again.
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await page.waitForTimeout(1_000);
  await expect(question(page)).toHaveCount(0);
  await expect(review(page)).toBeEnabled();
  await expect(review(page)).toBeFocused();
});

test("where the Shielded status can never be read, each try leaves the look at earlier payments alone", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&fail=shielded_status:feature"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await paidBefore(page, "bob", { used: true, news: false });
  const look = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await toBob("core")(page);
  const looks = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "earlier_payments").length);
  await expect.poll(looks).toBe(1);
  const tries = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_status").length);
  const before = await tries();
  for (const n of [1, 2, 3]) {
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await expect.poll(tries).toBeGreaterThanOrEqual(before + n);
    await page.waitForTimeout(300);
  }
  expect(await looks()).toBe(1);
  await look.evaluate((go) => go());
  await expect(question(page)).toContainText("Did Bob");
  await expect(review(page)).toBeDisabled();
});

test("a contact somebody else was paid before asks nothing", async ({ page }) => {
  await open(page);
  await paidBefore(page, "mallory", { used: true });
  await toBob("core")(page);
  await expect(review(page)).toBeEnabled();
  await expect(question(page)).toHaveCount(0);
});

test("an earlier payment to a contact that turns up while the missing part moves stops the payment, and the result says where that Dash is", async ({ page }) => {
  await open(page, 100_000_000);
  await toBob("core")(page);
  await pick(page, "auto");
  await page.getByTestId("pay-amount").fill("2");
  await reviews(page);
  await confirms(page);
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await paidBefore(page, "bob", { used: true, news: false });
  await landed(page);
  const said = page.getByTestId("pay-result-text");
  await expect(said).toContainText("The app can't tell if an earlier payment arrived.", { timeout: REACHED });
  await expect(said).toContainText("What moved from your Shielded balance is in your Dash wallet now");
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});
