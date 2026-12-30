import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, openPaySection, trackPageErrors } from "./helpers";
import { landed, made, pick, REACHED, sendTo } from "./sendFunds";

// Send, with no balance picked (screens/pay/sendFunds.ts): Shielded pays all of it where it can, else the Dash wallet,
// else both, only what is missing moving from Shielded. A balance the user picks pays alone. The fixture's Shielded
// balance is 1.25 DASH.

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const OTHER = "yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6";
const AUTH = ["authorize", "authorize_set"];
const MOVES = ["unshield_to_core", "send_route_start", "draft_broadcast"];

const review = (page: Page) => page.getByTestId("pay-continue");
const route = (page: Page) => page.getByTestId("pay-route-sheet");
const confirmed = (page: Page) => page.getByTestId("pay-confirm");
const pays = (page: Page) => page.getByTestId("pay-from-auto-detail");

async function lockAndUnlock(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-submit").click();
}

async function pressSend(page: Page) {
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  await expect(page.getByTestId("pay-confirm-send")).toBeVisible();
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

test("Shielded pays all of it where it can, whatever the Dash wallet holds", async ({ page }) => {
  const errors = trackPageErrors(page);
  await sendTo(page, PAYEE, "0.5", 200_000_000);
  await expect(page.getByTestId("pay-from-auto").locator("input")).toBeChecked();
  await expect(pays(page)).toHaveText("Comes from your Shielded balance.");
  await review(page).click();
  await expect(route(page).getByTestId("pay-route-confirm-from")).toHaveText("Shielded balance");
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
  expect(await made(page, MOVES)).toEqual(["send_route_start"]);
  expect(errors).toEqual([]);
});

test("the Dash wallet pays all of it where Shielded can't, and nothing leaves Shielded", async ({ page }) => {
  await sendTo(page, PAYEE, "1.5", 200_000_000);
  await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
  await review(page).click();
  await expect(page.getByTestId("pay-confirm-from-core")).toHaveText("Dash wallet");
  await expect(page.getByTestId("pay-confirm-from-shielded")).toHaveCount(0);
  await pressSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible();
  expect(await made(page, MOVES)).toEqual(["draft_broadcast"]);
});

test("where neither can, both pay: one review names each part, and only what is missing moves", async ({ page }) => {
  await sendTo(page, PAYEE, "2", 100_000_000);
  await expect(pays(page)).toHaveText("Comes from your Shielded balance and Dash wallet.");
  await review(page).click();
  const figure = async (id: string) => Number(((await page.getByTestId(id).textContent()) ?? "").match(/[\d.]+/)![0]);
  const [total, fee, shielded, core] = [await figure("pay-confirm-total"), await figure("pay-confirm-fee"), await figure("pay-confirm-from-shielded"), await figure("pay-confirm-from-core")];
  expect(shielded + core).toBeCloseTo(total, 8);
  expect(total).toBeCloseTo(2 + fee, 8);
  expect(shielded).toBeGreaterThan(1);
  expect(shielded).toBeLessThan(1.01);
  expect(await made(page, [...MOVES, ...AUTH])).toEqual([]);
  await pressSend(page);
  await expect.poll(() => made(page, [...MOVES, ...AUTH])).toEqual(["authorize_set", "unshield_to_core"]);
  await landed(page);
  await expect(page.getByTestId("pay-result")).toBeVisible({ timeout: REACHED });
  expect(await made(page, [...MOVES, ...AUTH])).toEqual(["authorize_set", "unshield_to_core", "draft_broadcast"]);
});

test("where both can't, it says how much can go now and where the rest is", async ({ page }) => {
  await sendTo(page, PAYEE, "9", 100_000_000);
  await expect(page.getByTestId("pay-problem")).toContainText("You can send up to 2.2");
  await expect(page.getByTestId("pay-problem")).toContainText("in Platform balance");
  await expect(review(page)).toBeDisabled();
});

test("a balance picked pays alone, says that it is short, and leads back to any balance", async ({ page }) => {
  await sendTo(page, PAYEE, "2", 100_000_000);
  await pick(page, "core");
  await expect(review(page)).toBeDisabled();
  await expect(page.getByTestId("pay-problem")).toBeVisible();
  await pick(page, "shielded");
  await expect(review(page)).toBeDisabled();
  await expect(page.getByTestId("pay-problem")).toBeVisible();
  await expect(page.getByTestId("pay-from-shielded").locator("input")).toBeChecked();
  await page.getByTestId("pay-from-use-any").click();
  await expect(page.getByTestId("pay-from-auto").locator("input")).toBeChecked();
  await expect(page.getByTestId("pay-from-auto").locator("input")).toBeFocused();
  await expect(review(page)).toBeEnabled();
});

test("the Dash wallet, picked, pays what Shielded could, and stays picked", async ({ page }) => {
  await sendTo(page, PAYEE, "0.5", 200_000_000);
  await pick(page, "core");
  await review(page).click();
  await expect(confirmed(page)).toBeVisible();
  await pressSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible();
  expect(await made(page, MOVES)).toEqual(["draft_broadcast"]);
});

test("Max is the most both can send, and that goes", async ({ page }) => {
  await sendTo(page, PAYEE, "", 100_000_000);
  await expect(page.getByTestId("pay-available")).toContainText("2.24");
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^2\.24/);
  await expect(pays(page)).toHaveText("Comes from your Shielded balance and Dash wallet.");
  await expect(review(page)).toBeEnabled();
});

test("Max of Shielded alone is all it can send", async ({ page }) => {
  await sendTo(page, PAYEE, "", 0);
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^1\.24/);
  await expect(pays(page)).toHaveText("Comes from your Shielded balance.");
  await expect(review(page)).toBeEnabled();
});

test("with the fee taken out of the amount, no more leaves than was typed, whichever pays", async ({ page }) => {
  for (const [typed, total] of [["0.5", 0.5], ["2", 2]] as const) {
    await sendTo(page, PAYEE, typed, 100_000_000);
    await page.getByTestId("pay-subtract-fee").check();
    await review(page).click();
    const of = typed === "0.5" ? "pay-route" : "pay-confirm";
    const figure = async (id: string) => Number(((await page.getByTestId(id).textContent()) ?? "").match(/[\d.]+/)![0]);
    expect(await figure(`${of}-total`)).toBeLessThanOrEqual(total);
    expect(await figure(`${of}-total`)).toBeGreaterThan(total - 0.0001);
  }
});

test("several recipients are paid from Shielded in one payment", async ({ page }) => {
  await sendTo(page, PAYEE, "0.3", 200_000_000);
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(OTHER);
  await page.getByTestId("pay-more-2-amount").fill("0.2");
  await expect(pays(page)).toHaveText("Comes from your Shielded balance.");
  await review(page).click();
  await expect(page.getByTestId("pay-confirm-from-shielded")).toHaveText("Shielded balance");
  await pressSend(page);
  await expect.poll(() => made(page, MOVES)).toEqual(["unshield_to_core"]);
  await landed(page);
  await expect(page.getByTestId("pay-result")).toBeVisible({ timeout: REACHED });
  // The Dash wallet's own coin is still there.
  expect(await page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.some((c) => c.amount === 200_000_000 && c.spendable))).toBe(true);
});

test("while Shielded is unread no other balance is shown as the payer, and nothing can be reviewed", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&hold=shielded_status"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-from-auto").locator("input")).toBeChecked();
  await page.waitForTimeout(800);
  await expect(pays(page)).toHaveCount(0);
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await expect(pays(page)).toHaveText("Comes from your Shielded balance.");
});

test("an amount edited after its quote waits for its own", async ({ page }) => {
  await sendTo(page, PAYEE, "0.5", 200_000_000);
  await expect(review(page)).toBeEnabled();
  await page.evaluate(() => {
    (window as unknown as { letGo: () => void }).letGo = window.__dwFixture!.hold("send_route_quote");
  });
  await page.getByTestId("pay-amount").fill("0.6");
  await page.waitForTimeout(600);
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => (window as unknown as { letGo: () => void }).letGo());
  await review(page).click();
  await expect(page.getByTestId("pay-route-confirm-amount")).toContainText("0.6");
});

test("a lock while the missing part moves: not sent, said after the unlock, and the next one moves nothing again", async ({ page }) => {
  await sendTo(page, PAYEE, "2", 100_000_000);
  await review(page).click();
  await pressSend(page);
  await expect.poll(() => made(page, MOVES)).toEqual(["unshield_to_core"]);
  await lockAndUnlock(page);
  await expect(page.getByTestId("pay-result")).toContainText("What moved from your Shielded balance is in your Dash wallet now, or on its way there.");
  await page.getByTestId("pay-result").getByRole("button").first().click();
  await landed(page);
  await sendTo(page, PAYEE, "2", null);
  await review(page).click();
  await pressSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible({ timeout: REACHED });
  expect(await made(page, MOVES)).toEqual(["unshield_to_core", "draft_broadcast"]);
});

test("a payment with a note cut short after its Dash moved: sent again without the note, it takes that Dash and moves none", async ({ page }) => {
  await sendTo(page, PAYEE, "0.5", 0);
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-message").fill("Rent");
  await expect(pays(page)).toHaveText("Comes from your Shielded balance.");
  await review(page).click();
  await pressSend(page);
  await expect.poll(() => made(page, MOVES)).toEqual(["unshield_to_core"]);
  await lockAndUnlock(page);
  await page.getByTestId("pay-result").getByRole("button").first().click();
  await landed(page);
  await sendTo(page, PAYEE, "0.5", null);
  await review(page).click();
  await pressSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible({ timeout: REACHED });
  expect(await made(page, MOVES)).toEqual(["unshield_to_core", "draft_broadcast"]);
});

const steps = (page: Page) => page.getByTestId("pay-sending-steps").getByRole("listitem").evaluateAll((all) => all.map((li) => `${(li as HTMLElement).dataset.step} ${(li as HTMLElement).dataset.state}`));

for (const [who, dash, duffs] of [["Shielded alone", "0.5", 0], ["both balances", "2", 100_000_000]] as const)
  test(`a payment signed here shows its steps while the Dash moves, and ends with them: ${who}`, async ({ page }) => {
    await sendTo(page, PAYEE, dash, duffs);
    if (duffs === 0) {
      await openPaySection(page, "pay-add-note");
      await page.getByTestId("pay-message").fill("Rent");
    }
    await review(page).and(page.locator(":enabled")).click();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("unshield_to_core", "shieldedProof"));
    await pressSend(page);
    await expect.poll(() => steps(page)).toEqual(["check done", "prepare current", "arrive upcoming", "send upcoming"]);
    await release.evaluate((go) => go());
    await expect.poll(() => steps(page)).toEqual(["check done", "prepare done", "arrive current", "send upcoming"]);
    const sent = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
    await landed(page);
    await expect.poll(() => steps(page), { timeout: REACHED }).toEqual(["check done", "prepare done", "arrive done", "send current"]);
    await sent.evaluate((go) => go());
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    await expect(page.getByTestId("pay-sending-steps")).toHaveCount(0);
  });

for (const there of [true, false])
  test(`a payment that takes Dash moved before shows ${there ? "no steps, as that Dash is there" : "only the steps left to it"}`, async ({ page }) => {
    await sendTo(page, PAYEE, "2", 100_000_000);
    await review(page).and(page.locator(":enabled")).click();
    await pressSend(page);
    await expect.poll(() => made(page, MOVES)).toEqual(["unshield_to_core"]);
    await lockAndUnlock(page);
    await page.getByTestId("pay-result").getByRole("button").first().click();
    await expect(page.getByTestId("pay-sending-steps")).toHaveCount(0);
    // The change of that move is back in Shielded.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      Object.assign(s, { balance: "24000000000", refreshUntil: undefined, unseenCredits: undefined });
      s.unresolved = [];
      s.activity[0].status = "confirmed";
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    if (there) await landed(page);
    await sendTo(page, PAYEE, "2", null);
    await review(page).and(page.locator(":enabled")).click();
    const sent = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
    await pressSend(page);
    if (!there) {
      await expect.poll(() => steps(page)).toEqual(["arrive current", "send upcoming"]);
      await landed(page);
    }
    await expect.poll(() => steps(page), { timeout: REACHED }).toEqual(there ? [] : ["arrive done", "send current"]);
    await sent.evaluate((go) => go());
    await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: REACHED });
    expect(await made(page, MOVES)).toEqual(["unshield_to_core", "draft_broadcast"]);
  });

test("a payment from Shielded in one go, or from the Dash wallet, shows no steps of a move", async ({ page }) => {
  await sendTo(page, PAYEE, "0.5", 200_000_000);
  await review(page).click();
  const start = await page.evaluateHandle(() => window.__dwFixture!.hold("send_route_start"));
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => made(page, MOVES)).toEqual(["send_route_start"]);
  await expect(page.getByTestId("pay-sending-steps")).toHaveCount(0);
  await start.evaluate((go) => go());
  await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
  await sendTo(page, OTHER, "1.5", 200_000_000);
  await review(page).click();
  const broadcast = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
  await pressSend(page);
  await expect.poll(async () => (await made(page, MOVES)).slice(-1)).toEqual(["draft_broadcast"]);
  await expect(page.getByTestId("pay-sending-steps")).toHaveCount(0);
  await broadcast.evaluate((go) => go());
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("a balance picked before anyone is entered stays picked for whoever comes", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
  await pick(page, "core");
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await page.getByTestId("pay-amount").fill("0.1");
  await review(page).click();
  await pressSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible();
  expect(await made(page, [...MOVES, "contact_pay"])).toEqual(["draft_broadcast"]);
});
