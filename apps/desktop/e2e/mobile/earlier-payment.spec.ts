import { expect, test, type Page } from "./base";
import { seedEarlier, sendAgain, type EarlierWorld } from "../earlierPayment";
import { openPhone, settle } from "./phone";
import { authorize } from "../helpers";

// On a phone, Send to someone whose earlier payment from the Dash wallet has no result: the question, its answers and the
// warning are whole and in reach at a large text size, and nothing is sent by them.

const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_send" || c === "shield_payment" || c === "resume_shield"));

async function opened(page: Page, world: EarlierWorld, narrow = false): Promise<string> {
  if (narrow) await page.setViewportSize({ width: 360, height: 640 });
  await openPhone(page, "dashpay-registered", "light", narrow ? "&textScale=1.3" : "");
  return seedEarlier(page, world);
}

/** Each is drawn whole inside the screen, tall enough to press, and none lies over another. */
async function inReach(page: Page, ids: readonly string[]) {
  const boxes = [];
  for (const id of ids) {
    const el = page.getByTestId(id);
    await el.scrollIntoViewIfNeeded();
    await expect(el).toBeInViewport({ ratio: 1 });
    boxes.push({ id, ...(await el.boundingBox())! });
  }
  const { width } = page.viewportSize()!;
  for (const b of boxes) expect(b.x >= 0 && b.x + b.width <= width && b.height >= 32, JSON.stringify(b)).toBe(true);
}

/** With the keypad up, the amount being typed is whole between the page's bar and the footer, and the footer above the keypad:
 * by how many pixels each lies over the next. */
async function amountInView(page: Page) {
  await expect
    .poll(() =>
      page.evaluate(() => {
        const box = (id: string) => document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
        const [bar, amount, footer, keypad] = [box("compact-topbar"), document.querySelector(".pay-amount-main")!.getBoundingClientRect(), box("pay-footer"), box("amount-key-1")];
        return [bar.bottom - amount.top, amount.bottom - footer.top, footer.bottom - keypad.top].map((over) => Math.max(0, Math.round(over) - 1));
      }),
    )
    .toEqual([0, 0, 0]);
}

for (const [what, world] of [["a question", { used: true }], ["Finish", {}], ["the sync's wait", { as: "syncing" }], ["a failed look", { as: "unchecked" }]] as const)
  test(`with ${what} in the footer, the amount stays in view over the keypad, 360 wide at text size 1.3`, async ({ page }) => {
    await opened(page, world, true);
    await sendAgain(page, "shielded", null);
    await expect(page.getByTestId("earlier-text")).toBeVisible();
    await settle(page);
    await amountInView(page);
    for (const lang of ["de", "fr", "ru"]) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      await amountInView(page);
    }
  });

for (const narrow of [false, true])
  test(`from Platform, whose footer scrolls with the form, the amount stays where it is as the question comes${narrow ? ", 360 wide at text size 1.3" : ""}`, async ({ page }) => {
    await opened(page, { used: true }, narrow);
    await sendAgain(page, "platform", null);
    await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Platform address");
    await expect(page.getByTestId("earlier-text")).toBeVisible();
    await settle(page);
    await expect(page.getByTestId("pay-amount")).toBeInViewport({ ratio: 0.95 });
    await inReach(page, ["earlier-arrived", "earlier-not-arrived", "pay-continue"]);
    await page.getByTestId("earlier-not-arrived").tap();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

for (const narrow of [false, true])
  test(`a used payment asks before Review, and an answer frees Send${narrow ? ", 360 wide at text size 1.3" : ""}`, async ({ page }) => {
    await opened(page, { used: true }, narrow);
    await sendAgain(page, "shielded", null);
    await expect(page.getByTestId("earlier-text")).toContainText("Did @mallory get your earlier payment of");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await settle(page);
    await inReach(page, ["earlier-arrived", "earlier-not-arrived"]);
    await page.getByTestId("earlier-not-arrived").tap();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await calls(page)).toEqual([]);
  });

test("an arrival is said before the next payment to them, also after Send was closed", async ({ page }) => {
  await opened(page, { used: true, look: "arrived" });
  await sendAgain(page, "shielded", null);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
  await page.getByTestId("earlier-not-arrived").tap();
  await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("pay-address-form")).toHaveCount(0);
  await release.evaluate((go) => go());
  await sendAgain(page, "shielded", null);
  await expect(page.getByTestId("earlier-shown")).toHaveCount(0);
  await page.getByTestId("pay-continue").tap();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-refusal")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
  await page.getByTestId("shielded-review-again").tap();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.untold)).toEqual([]);
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

for (const then of ["a lock", "the return"] as const)
  test(`an arrival under the return's cover is ${then === "a lock" ? "said again after a lock" : "seen once the user goes on without it"}`, async ({ page }) => {
    const presence = (state: "away" | "front") => page.evaluate((s) => window.__dwFixture!.shellEvent({ kind: "presence", state: s }), state);
    const uncovered = () => page.evaluate(() => (window as unknown as { __dwUncovered?: number }).__dwUncovered ?? 0);
    const untold = () => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.untold ?? []);
    await openPhone(page, "dashpay-registered", "light", "&covers=1");
    await presence("front");
    await expect.poll(uncovered).toBe(1);
    await seedEarlier(page, { used: true, look: "arrived" });
    await sendAgain(page, "shielded", null);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
    await page.getByTestId("earlier-not-arrived").tap();
    await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
    await presence("away");
    await release.evaluate((go) => go());
    await expect(page.getByTestId("earlier-shown")).toBeAttached();
    await page.keyboard.press("ArrowDown");
    await page.waitForTimeout(300);
    expect(await untold()).toHaveLength(1);
    if (then === "a lock") {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      await presence("front");
      await expect(page.getByTestId("lock-screen")).toBeVisible();
      await expect(page.getByTestId("earlier-shown")).toHaveCount(0);
      expect(await untold()).toHaveLength(1);
      return;
    }
    await presence("front");
    await expect.poll(uncovered).toBe(2);
    await page.getByTestId("earlier-shown").tap();
    await expect.poll(untold).toEqual([]);
  });

test("an arrival under anything that lies over it is seen only once the user goes on without that", async ({ page }) => {
  const untold = () => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.untold ?? []);
  await opened(page, { used: true, look: "arrived" });
  await sendAgain(page, "shielded", null);
  await page.getByTestId("earlier-not-arrived").tap();
  await expect(page.getByTestId("earlier-shown")).toBeVisible();
  // No part of the app: nothing marks it as a cover.
  const cover = (on: boolean) =>
    page.evaluate((on) => {
      if (!on) return document.getElementById("over")!.remove();
      document.body.append(Object.assign(document.createElement("div"), { id: "over", style: "position:fixed;inset:0;z-index:9999;background:#fff" }));
    }, on);
  await cover(true);
  await page.keyboard.press("ArrowDown");
  await page.touchscreen.tap(100, 100);
  await page.locator("#over").dispatchEvent("click");
  await page.waitForTimeout(300);
  expect(await untold()).toHaveLength(1);
  await cover(false);
  await page.getByTestId("earlier-shown").tap();
  await expect.poll(untold).toEqual([]);
});

test("an unused payment to a username waits for its Finish, whose approval names them", async ({ page }) => {
  await opened(page, {});
  await sendAgain(page, "shielded", null);
  await expect(page.getByTestId("earlier-text")).toContainText("Finish it before you pay them again.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await authorize(page, page.getByTestId("earlier-finish"));
  await expect.poll(() => calls(page)).toEqual(["resume_shield"]);
  await page.getByTestId("shielded-done").tap();
  await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
});

for (const narrow of [false, true])
  test(`an unused payment to an address warns after Review: Go back sends nothing, Send anyway asks for an approval of its own${narrow ? ", 360 wide at text size 1.3" : ""}`, async ({ page }) => {
    const address = await opened(page, {}, narrow);
    await sendAgain(page, "shielded", address);
    await page.getByTestId("pay-continue").tap();
    await expect(page.getByTestId("earlier-warning-text")).toContainText("If you pay again, the recipient could get both.");
    await settle(page);
    await inReach(page, ["earlier-back", "earlier-go"]);
    for (const key of ["Enter", "Escape"]) {
      await expect(page.getByTestId("earlier-back")).toBeFocused();
      await page.keyboard.press(key);
      await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
      expect(await calls(page)).toEqual([]);
      await page.getByTestId("pay-continue").tap();
    }
    await page.getByTestId("earlier-back").tap();
    await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
    expect(await calls(page)).toEqual([]);
    await page.getByTestId("pay-continue").tap();
    await page.getByTestId("earlier-go").tap();
    await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
    expect(await calls(page)).toEqual([]);
    await authorize(page, page.getByTestId("shielded-go"));
    await expect.poll(() => calls(page)).toEqual(["shielded_send"]);
  });
