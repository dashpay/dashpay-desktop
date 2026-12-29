import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { seedEarlier, sendAgain } from "./earlierPayment";
import { FIRST, openReview, seedFinish, type FinishWorld } from "./finishReview";
import { authorize, fixtureUrl, fontsReady, openTransfer } from "./helpers";

// Finishing a payment whose recipient was paid again since can pay them twice: it is shown first, it always asks for an
// approval, and nothing but the review's own button finishes it.

const resumed = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "resume_shield").length);
const lead = (page: Page) => page.getByTestId("finish-lead");

async function reviewed(page: Page, world: FinishWorld = {}) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, world);
  await fontsReady(page);
  await openReview(page);
}

test("shows both payments with amount and time, and neither Enter, Escape nor Go back finishes it", async ({ page }) => {
  await reviewed(page);
  await expect(page.getByRole("dialog", { name: "Finish this payment?" })).toBeVisible();
  await expect(lead(page)).toHaveText("You paid @mallory again after this payment. If you finish it, they can get both.");
  await expect(page.getByTestId("finish-first")).toHaveText(/^This payment0\.50 tDASH, .+ \d+:\d\d/);
  await expect(page.getByTestId("finish-last")).toHaveText(/^Paid again0\.20 tDASH, .+ \d+:\d\d/);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await expect(page.getByTestId("finish-back")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(lead(page)).toHaveCount(0);
  await openReview(page);
  await page.keyboard.press("Escape");
  await expect(lead(page)).toHaveCount(0);
  expect(await resumed(page)).toBe(0);
  await openReview(page);
  await authorize(page, page.getByTestId("finish-go"));
  await expect.poll(() => resumed(page)).toBe(1);
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

test("asks for an approval also while payments need none", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    const w = window.__dwFixture!.world;
    w.paymentAuth = false;
    w.signingUntil = Date.now() + 5 * 60_000;
  });
  await seedFinish(page);
  await openReview(page);
  await page.getByTestId("finish-go").click();
  await expect(page.locator("input[type=password]")).toBeVisible();
  expect(await resumed(page)).toBe(0);
  await page.locator("input[type=password]").fill("demo");
  await page.keyboard.press("Enter");
  await expect.poll(() => resumed(page)).toBe(1);
});

test("says how many came after it, and what is not known, by address and by username", async ({ page }) => {
  await reviewed(page, { count: 5 });
  await expect(lead(page)).toHaveText("You paid @mallory 5 more times after this payment. If you finish it, they can get all of them.");
  await expect(page.getByTestId("finish-last")).toHaveText(/^Last payment/);
  await page.keyboard.press("Escape");
  await seedFinish(page, { count: 2, user: false, unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("You paid this address 2 more times after this payment. If you finish it, the recipient can get all of them.");
  await expect(page.getByTestId("finish-unnamed")).toHaveText("The details of another payment are missing. It may have gone to this address too.");
  await page.keyboard.press("Escape");
  // With no other known, nothing says that this address was paid again.
  await seedFinish(page, { count: 0, user: false, unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("The details of another payment are missing. It may have gone to this address too.");
  await expect(page.getByTestId("finish-unnamed")).toHaveCount(0);
  await expect(page.getByTestId("finish-last")).toHaveCount(0);
  await expect(page.getByRole("dialog")).not.toContainText("again");
  await page.keyboard.press("Escape");
  // The same for a username, alone and beside a payment that is known.
  await seedFinish(page, { count: 0, unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("The details of another payment are missing. It may have gone to @mallory too.");
  await expect(page.getByTestId("finish-unnamed")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await seedFinish(page, { unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("You paid @mallory again after this payment. If you finish it, they can get both.");
  await expect(page.getByTestId("finish-unnamed")).toHaveText("The details of another payment are missing. It may have gone to @mallory too.");
});

test("says each amount whole, and only a time where the amount is not known", async ({ page }) => {
  const at = Math.floor(Date.now() / 1000) - 3600;
  await reviewed(page, { duffs: 50_011_234, last: { duffs: 50_004_321, at } });
  await expect(page.getByTestId("finish-first")).toContainText("0.50001234 tDASH");
  await expect(page.getByTestId("finish-last")).toContainText("0.50004321 tDASH");
  await page.keyboard.press("Escape");
  await seedFinish(page, { last: { duffs: null, at } });
  await openReview(page);
  await expect(page.getByTestId("finish-last")).not.toContainText("tDASH");
  await expect(page.getByTestId("finish-last")).toHaveText(/^Paid again.+ \d+:\d\d/);
});

test("another payment after the review is refused, and shown in the review again", async ({ page }) => {
  await reviewed(page);
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.map((p) => ({ ...p, paymentPlan: `${p.paymentPlan}:again`, paidSince: { ...p.paidSince!, count: 2 } }));
  });
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("finish-changed")).toHaveText("You paid them again since you opened this payment. Check it before finishing.");
  await expect(lead(page)).toContainText("2 more times");
  await expect(page.getByTestId("finish-back")).toBeFocused();
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

for (const [finish, says] of [
  ["arrived", /Your earlier payment of 0\.50* tDASH arrived\./],
  ["used", /Can't confirm @mallory got your 0\.50* tDASH\. The Dash was used, so don't pay again before asking @mallory if it arrived\./],
] as const)
  test(`its Dash ${finish === "arrived" ? "arrived" : "was used"} meanwhile: it says so and sends nothing`, async ({ page }) => {
    await reviewed(page);
    await page.evaluate((f) => { window.__dwFixture!.world.pending.shielded!.finish = f; }, finish);
    await authorize(page, page.getByTestId("finish-go"));
    await expect(page.getByTestId("transfer-sheet")).toContainText(says);
    expect(await page.evaluate(() => window.__dwFixture!.calls.includes("answer_earlier_payment"))).toBe(false);
    await page.getByTestId("transfer-sheet").getByText(says).last().click();
    // An arrival read here is not said once more.
    const seen = () => page.evaluate(() => window.__dwFixture!.calls.includes("answer_earlier_payment"));
    if (finish === "arrived") await expect.poll(seen).toBe(true);
    else expect(await seen()).toBe(false);
  });

test("a payment that listed nothing paid since is refused with the review it needs", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { alone: true });
  await expect(page.getByTestId("pending-checking-action").first()).toBeVisible();
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    const since = { madeAt: 1, count: 1, last: null, unnamed: false };
    s.pendingShields = s.pendingShields.map((p) => ({ ...p, paidSince: since, paymentPlan: `${p.paymentPlan}:since` }));
  });
  await authorize(page, page.getByTestId("pending-checking-action").first());
  await expect(lead(page)).toHaveText("You paid @mallory again after this payment. If you finish it, they can get both.");
  await expect(page.getByTestId("finish-changed")).toHaveCount(0);
  expect(await resumed(page)).toBe(1);
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

test("one to an address shows it whole, above what was paid to it since", async ({ page }) => {
  await reviewed(page, { user: false });
  const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields[0].recipient!);
  const shown = page.getByTestId("finish-address");
  await expect(shown).toHaveText(address);
  expect(await shown.evaluate((e) => !!(e.compareDocumentPosition(document.querySelector('[data-testid="finish-lead"]')!) & Node.DOCUMENT_POSITION_FOLLOWING))).toBe(true);
  await page.keyboard.press("Escape");
  await seedFinish(page);
  await openReview(page);
  await expect(shown).toHaveCount(0);
});

test("later payments that can't be read refuse it", async ({ page }) => {
  await reviewed(page);
  await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.finish = "unread"; });
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-refusal")).toHaveText("Couldn't check whether you paid them again. Try again.");
});

test("Send's warning offers the Finish of the one payment to a username, behind its review", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page);
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-back")).toBeFocused();
  await expect(page.getByTestId("earlier-warning").getByRole("button")).toHaveText(["", "Go back", "Finish payment", "Send anyway"]);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "resume_shield" || c === "shielded_send"))).toEqual([]);
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("earlier-warning-finish").click();
  await expect(lead(page)).toContainText("You paid @mallory again after this payment.");
  expect(await resumed(page)).toBe(0);
  await authorize(page, page.getByTestId("finish-go"));
  await expect.poll(() => resumed(page)).toBe(1);
});

test("Send's warning offers no Finish of several payments, nor of one to an address", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  const address = await seedEarlier(page, { as: "warn", more: 1 });
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.map((p) => ({ ...p, paidSince: { madeAt: 1, count: 1, last: null, unnamed: false } }));
  });
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-warning-text")).toContainText("Your 2 earlier payments");
  await expect(page.getByTestId("earlier-warning-finish")).toHaveCount(0);
  await page.getByTestId("earlier-back").click();
  await page.evaluate((x) => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.filter((p) => p.txid === x);
  }, FIRST);
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await page.getByTestId("sidebar-home").click();
  await sendAgain(page, "shielded", address);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-warning-text")).toContainText("to this address");
  await expect(page.getByTestId("earlier-warning-finish")).toHaveCount(0);
});

test("Send's warning offers no Finish of a payment to the username's former address", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { moved: true });
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-warning-text")).toContainText("Your earlier payment of 0.50 tDASH to @mallory may still go through.");
  await expect(page.getByTestId("earlier-warning-finish")).toHaveCount(0);
});

const receives = (page: Page) => page.getByTestId("finish-receives");
const FORMER = "tdash1z" + "r".repeat(76);

for (const [says, world, text] of [
  ["another address", { moved: true }, "@mallory receives at another address now. This payment still goes to the earlier one:"],
  ["no Shielded address any more", { now: "nowhere" }, "@mallory no longer receives in Shielded. This payment still goes to the earlier address:"],
  ["an address that can't be read", { now: "unread" }, "Couldn't check whether @mallory still receives at this address."],
] as const)
  test(`${says}: Finish says so with the whole address, and asks for an approval also while payments need none`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => {
      const w = window.__dwFixture!.world;
      w.paymentAuth = false;
      w.signingUntil = Date.now() + 5 * 60_000;
    });
    await seedFinish(page, { ...world, alone: true });
    const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields[0].recipient!);
    await fontsReady(page);
    await openReview(page);
    await expect(receives(page)).toHaveText(text);
    await expect(page.getByTestId("finish-address")).toHaveText(address);
    await expect(page.getByTestId("finish-first")).toHaveText("This payment0.50 tDASH");
    await expect(lead(page)).toHaveCount(0);
    await expect(page.getByTestId("finish-last")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expect(page.getByTestId("finish-back")).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(receives(page)).toHaveCount(0);
    expect(await resumed(page)).toBe(0);
    await openReview(page);
    await page.getByTestId("finish-go").click();
    await expect(page.locator("input[type=password]")).toBeVisible();
    expect(await resumed(page)).toBe(0);
    await page.locator("input[type=password]").fill("demo");
    await page.keyboard.press("Enter");
    await expect.poll(() => resumed(page)).toBe(1);
  });

test("another address and later payments are said in one review", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { count: 5, moved: true });
  await openReview(page);
  await expect(receives(page)).toContainText("another address now");
  await expect(page.getByTestId("finish-address")).toHaveText(FORMER);
  await expect(lead(page)).toContainText("You paid @mallory 5 more times after this payment.");
  await authorize(page, page.getByTestId("finish-go"));
  await expect.poll(() => resumed(page)).toBe(1);
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

test("the address they still receive at asks nothing new", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { alone: true });
  await authorize(page, page.getByTestId("pending-checking-action"));
  await expect.poll(() => resumed(page)).toBe(1);
  await expect(page.getByTestId("finish-back")).toHaveCount(0);
});

test("the button is busy while the address is looked up, and an answer after 5 seconds or once Home is left is dropped", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { alone: true });
  const button = page.getByTestId("pending-checking-action");
  const hold = () => page.evaluate(() => void ((window as unknown as { free: () => void }).free = window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true)));
  const free = () => page.evaluate(() => (window as unknown as { free: () => void }).free());
  await hold();
  await button.click();
  await expect(button).toHaveAttribute("aria-busy", "true");
  await expect(button).toBeDisabled();
  await page.getByTestId("sidebar-activity").click();
  await free();
  await page.getByTestId("sidebar-home").click();
  await expect(button).toBeEnabled();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await hold();
  await button.click();
  await expect(receives(page)).toHaveText("Couldn't check whether @mallory still receives at this address.", { timeout: 8_000 });
  await free();
  await expect(receives(page)).toContainText("Couldn't check");
  expect(await resumed(page)).toBe(0);
});

for (const [gone, moved] of [["for good", true], ["for a moment", true], ["for good", false]] as const)
  test(`the payment goes ${gone} while the address is looked up, which ${moved ? "is another now: this Finish ends, and nothing is sent" : "is the same: this Finish goes on"}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await seedFinish(page, { alone: true, moved });
    /** What the wallet lists: the payment, or none of it. */
    const list = (there: boolean) =>
      page.evaluate((there) => {
        const f = window.__dwFixture!;
        const s = f.world.pending.shielded!;
        const w = window as unknown as { kept: typeof s.pendingShields };
        w.kept ??= s.pendingShields;
        // Another transfer keeps Home's lines there.
        const other = { txid: "7".repeat(64), duffs: 30_000_000, proved: true, consumptionUnknown: true };
        s.pendingShields = there ? w.kept : [other];
        f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
      }, there);
    const button = page.getByTestId("pending-checking-action");
    await page.evaluate(() => void ((window as unknown as { free: () => void }).free = window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true)));
    await button.click();
    await expect(button).toHaveAttribute("aria-busy", "true");
    await list(false);
    await expect(page.getByText(/0\.30* tDASH/).first()).toBeVisible();
    await page.evaluate(() => (window as unknown as { free: () => void }).free());
    if (!moved) {
      await expect(page.locator("input[type=password]")).toBeVisible();
      return;
    }
    await expect(button).toBeEnabled();
    await page.waitForTimeout(300);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    expect(await resumed(page)).toBe(0);
    if (gone === "for good") return;
    await list(true);
    await expect(page.getByText(/0\.50* tDASH/).first()).toBeVisible();
    await button.click();
    await expect(receives(page)).toContainText("another address now");
    expect(await resumed(page)).toBe(0);
  });

test("the keyboard is back on the button after the review of a former address", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { alone: true, moved: true });
  const button = page.getByTestId("pending-checking-action");
  await button.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("finish-back")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(receives(page)).toHaveCount(0);
  await expect(button).toBeFocused();
});

test("a transfer opened while the address is looked up takes its place", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { alone: true, moved: true });
  await page.evaluate(() => void ((window as unknown as { free: () => void }).free = window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true)));
  await page.getByTestId("pending-checking-action").click();
  await expect(page.getByTestId("pending-checking-action")).toHaveAttribute("aria-busy", "true");
  await openTransfer(page, "coreToPlatform");
  await page.evaluate(() => (window as unknown as { free: () => void }).free());
  await expect(page.getByTestId("transfer-amount")).toBeVisible();
  await page.waitForTimeout(300);
  await expect(page.getByTestId("finish-back")).toHaveCount(0);
  expect(await resumed(page)).toBe(0);
});
