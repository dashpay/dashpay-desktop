import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FROM_SHIELDED } from "./earlierStates";
import { authorize, fixtureUrl } from "./helpers";
import { dashWalletHolds, made, pick } from "./sendFunds";

// A payment from the Shielded balance that may still go through is warned of before a new one to the same person,
// whichever balance pays that one, and whatever can be read of Shielded then (EarlierPayment.tsx).

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const PAID = ["contact_pay", "platform_send", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const review = (page: Page) => page.getByTestId("pay-continue");
const reviews = (page: Page) => review(page).and(page.locator(":enabled")).click();
const warning = (page: Page) => page.getByTestId("earlier-warning-text");

type Who = keyof typeof IDENTITY | "nobody" | { dash: string };

/** Open payments of 0.50 tDASH from the Shielded balance, to each of these; `quiet`: the page hears nothing of them. */
async function sent(page: Page, all: Who[], quiet = false) {
  await page.evaluate(
    ({ all, identities, quiet }) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      const rows = all.map((who, i) => ({
        id: `${i + 1}`.repeat(64).slice(0, 64), kind: typeof who === "string" ? "sent" as const : "withdrawal" as const, direction: "out" as const, credits: "50000000000", feeCredits: "20000000",
        counterparty: typeof who === "string" ? null : who.dash, memo: null, blockHeight: null, status: "pending" as const, createdAt: 1,
        ...(typeof who === "string" && who !== "nobody" && { contact: { identity: identities[who], username: who, displayName: null, avatarUrl: null } }),
      }));
      s.activity = [...rows, ...s.activity];
      s.unresolved = rows.map((r) => ({ activityId: r.id, transition: r.id, attempts: 1 }));
      if (!quiet) f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    },
    { all, identities: IDENTITY as Record<string, string>, quiet },
  );
}

async function open(page: Page, extra = "") {
  await page.goto(fixtureUrl("dashpay-registered", "light", extra));
  await page.getByTestId("shortcut-send").waitFor();
  await dashWalletHolds(page, 500_000_000);
}

const byUsername = (page: Page) => page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);

const confirms = async (page: Page) => {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
};

const STATES = {
  "is read": async () => {},
  "takes long": async (page: Page) => void (await page.evaluate(() => void window.__dwFixture!.hold("shielded_status", undefined, true))),
  "fails": async (page: Page) => page.evaluate(() => window.__dwFixture!.fail("shielded_status", "feature")),
};

for (const [state, sets] of Object.entries(STATES))
  for (const first of ["the balance", "the username"] as const)
    test(`from the Dash wallet to a username, ${first} chosen first, while the Shielded status ${state}`, async ({ page }) => {
      await open(page);
      await sets(page);
      await sent(page, ["mallory"], state !== "is read");
      await page.getByTestId("shortcut-send").click();
      if (first === "the balance") await pick(page, "core");
      await byUsername(page);
      await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
      if (first === "the username") await pick(page, "core");
      await page.getByTestId("pay-amount").fill("0.01");
      await reviews(page);
      await expect(warning(page)).toHaveText(FROM_SHIELDED.named);
      await page.getByTestId("earlier-back").click();
      expect(await made(page, PAID)).toEqual([]);
      await reviews(page);
      await page.getByTestId("earlier-go").click();
      await expect(warning(page)).toHaveCount(0);
      expect(await made(page, PAID)).toEqual([]);
    });

test("Send anyway goes on past those that were listed, and past no other", async ({ page }) => {
  await open(page);
  await sent(page, ["mallory"]);
  await page.getByTestId("shortcut-send").click();
  await byUsername(page);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await page.getByTestId("earlier-go").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  // Another one, which the page doesn't know of yet.
  await sent(page, ["mallory", "mallory"], true);
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toHaveCount(0);
  expect(await made(page, PAID)).toEqual([]);
});

for (const [name, who] of [["to somebody else", "bob"], ["that settled", null]] as const)
  test(`nothing is asked for a payment ${name}`, async ({ page }) => {
    await open(page);
    await sent(page, who ? [who] : ["mallory"]);
    if (!who)
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        f.world.pending.shielded!.unresolved = [];
        f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
      });
    await page.getByTestId("shortcut-send").click();
    await byUsername(page);
    await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
    await pick(page, "core");
    await page.getByTestId("pay-amount").fill("0.01");
    await reviews(page);
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expect(warning(page)).toHaveCount(0);
    await confirms(page);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, PAID)).toHaveLength(1);
  });

for (const order of ["before Review", "while Review warns"] as const)
  test(`one that opens behind the filled form is warned of too: ${order}`, async ({ page }) => {
    await open(page);
    if (order === "while Review warns") await sent(page, ["mallory"]);
    await page.getByTestId("shortcut-send").click();
    await byUsername(page);
    await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
    await pick(page, "core");
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(review(page)).toBeEnabled();
    if (order === "while Review warns") await reviews(page);
    const looks = () => made(page, ["earlier_payments"]).then((all) => all.length);
    const before = await looks();
    await sent(page, order === "before Review" ? ["mallory"] : ["mallory", "mallory"]);
    // The form heard of it and looks again: Review waits for that look.
    await expect.poll(looks).toBeGreaterThan(before);
    if (order === "before Review") await reviews(page);
    else {
      // What it warned of is no longer all there is: it is shown anew.
      await expect(async () => {
        if (!(await warning(page).count())) await reviews(page);
        await expect(warning(page)).toContainText("Your 2 earlier payments to @mallory", { timeout: 500 });
      }).toPass({ timeout: 10_000 });
      return;
    }
    await expect(warning(page)).toHaveText(FROM_SHIELDED.named);
    await page.waitForTimeout(1_000);
    await expect(warning(page)).toBeVisible();
    expect(await made(page, PAID)).toEqual([]);
  });

test("one that settles while the form is open is asked about no more", async ({ page }) => {
  await open(page);
  await sent(page, ["mallory"]);
  await page.getByTestId("shortcut-send").click();
  await byUsername(page);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(warning(page)).toBeVisible();
  await page.getByTestId("earlier-back").click();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.unresolved = [];
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await expect(async () => {
    await reviews(page);
    await expect(page.getByTestId("pay-confirm")).toBeVisible({ timeout: 1_000 });
  }).toPass({ timeout: 10_000 });
  await expect(warning(page)).toHaveCount(0);
});

for (const [name, who, says] of [
  ["to the same Dash address", { dash: PAYEE }, "Your earlier payment of 0.50 tDASH from your Shielded balance to this address may still go through. If you pay again, the recipient could get both."],
  ["from Shielded to Shielded", "nobody", null],
] as const)
  test(`a payment to a typed Dash address, after one ${name}`, async ({ page }) => {
    await open(page);
    await sent(page, [who]);
    await page.getByTestId("shortcut-send").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await pick(page, "core");
    await page.getByTestId("pay-amount").fill("0.01");
    await reviews(page);
    if (says) {
      await expect(warning(page)).toHaveText(says);
      await page.getByTestId("earlier-go").click();
    }
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await confirms(page);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, PAID)).toHaveLength(1);
  });

test("a contact is warned of the same way", async ({ page }) => {
  await open(page);
  await sent(page, ["bob"]);
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").filter({ hasText: "Bob" }).first().click();
  await expect(page.getByTestId("pay-contact-form")).toBeVisible();
  await pick(page, "core");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(warning(page)).toContainText("Your earlier payment of 0.50 tDASH from your Shielded balance to Bob");
  await page.getByTestId("earlier-go").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await confirms(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(await made(page, PAID)).toHaveLength(1);
});

const alone = (page: Page) => page.evaluate((who) => void Object.assign(window.__dwFixture!.world.dashpay.tips![who]!, { core: null, platform: null }), IDENTITY.mallory);
for (const first of ["the balance", "the username"] as const)
  test(`from the Dash wallet to a username with a Shielded address alone, ${first} chosen first`, async ({ page }) => {
    await open(page);
    await alone(page);
    await sent(page, ["mallory"]);
    await page.getByTestId("shortcut-send").click();
    if (first === "the balance") await pick(page, "core");
    await byUsername(page);
    await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
    if (first === "the username") await pick(page, "core");
    await page.getByTestId("pay-amount").fill("0.01");
    await reviews(page);
    await expect(warning(page)).toHaveText(FROM_SHIELDED.named);
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("earlier-go").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    expect(await made(page, ["shield_payment"])).toHaveLength(1);
  });

test("of a payment whose record was lost, the review of one from the Shielded balance asks, and nothing else before it", async ({ page }) => {
  await open(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.unrecorded = [{ activityId: "9a".repeat(16) + "01".repeat(16), since: 1 }];
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
  await pick(page, "shielded");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("button", { name: "Confirm" })).toBeVisible();
  await expect(warning(page)).toHaveCount(0);
  await dialog.getByRole("button", { name: "Confirm" }).click();
  await expect(dialog.last()).toContainText("A shielded payment from before the restart may still go through");
  expect(await made(page, PAID)).toEqual([]);
  await authorize(page, dialog.last().getByRole("button", { name: "Send anyway" }));
  await expect.poll(() => made(page, ["shielded_send"])).toHaveLength(1);
});

test("a payment from the Shielded balance waits for the earlier one from there, also after Send anyway", async ({ page }) => {
  await open(page);
  await sent(page, ["mallory"]);
  await page.getByTestId("shortcut-send").click();
  await byUsername(page);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await pick(page, "shielded");
  await page.getByTestId("pay-amount").fill("0.01");
  await reviews(page);
  await expect(warning(page)).toHaveText(FROM_SHIELDED.named);
  await page.getByTestId("earlier-go").click();
  await authorize(page, page.getByRole("dialog", { name: "Send from Shielded" }).getByRole("button", { name: "Confirm" }));
  await expect(page.getByText("Wait for it to settle before paying this username again.")).toBeVisible();
  expect((await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity)).filter((a) => a.status === "pending")).toHaveLength(1);
});
