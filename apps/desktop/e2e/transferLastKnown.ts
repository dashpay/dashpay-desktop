// Transfer over balances that are being read again: it opens on the last figures read on this device, keeps what the user
// chose while a newer one comes, and sends nothing that no longer fits. Run in a window and on both phones.

import { expect, type Page, type PlaywrightTestArgs, type TestType } from "@playwright/test";

import { authorize, openTransfer } from "./helpers";
import { callsOf, hold, release } from "./transfer";

type Open = (page: Page, extra?: string) => Promise<void>;
type Test = TestType<PlaywrightTestArgs, object>;

const from = (page: Page) => page.getByTestId("transfer-from");
const reading = (page: Page) => page.getByTestId("transfer-from-reading");
const amount = (page: Page) => page.getByTestId("transfer-amount");
const go = (page: Page) => page.getByTestId("transfer-continue");
const changed = (page: Page) => page.getByTestId("transfer-changed");

export const UPDATING = "Still updating";
export const UNREAD = "Still loading";
export const FAILED = "Couldn't load. Trying again.";
export const CANCEL_LATE = "Too late to cancel. The transfer is already under way.";
export const CHANGED = "Your balance or the fee changed. Nothing was sent. Check the amount, then continue.";

/** How the fixture books a move to the Dash wallet of one transition. */
const MOVE = "unshield_to_core" as const;

/** Another device's payment, or one received: the Shielded balance is `dash` from now on, and the app hears of it. */
export const shieldedIs = (page: Page, dash: number, tell = true) =>
  page.evaluate(
    ({ credits, tell }) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.balance = credits;
      if (tell) f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    },
    { credits: String(Math.round(dash * 1e11)), tell },
  );

/** Another device paid: the Dash wallet keeps one small coin, or the Platform balance a tenth, from now on. */
export const sourceFalls = (page: Page, core: boolean, tell = true) =>
  page.evaluate(
    ({ core, tell }) => {
      const f = window.__dwFixture!;
      const w = f.world.wallets[0];
      const of = { network: f.world.launch.network.dirName, walletId: w.summary.walletId };
      if (core) w.coins = w.coins.filter((c) => c.assetLockSpendable).slice(0, 1).map((c) => ({ ...c, amount: 5_000_000 }));
      if (core) w.summary.balances = { ...w.summary.balances!, confirmed: 5_000_000, total: 5_000_000 };
      else for (const a of f.world.pending.platform!.addresses) a.credits = String(BigInt(a.credits) / 10n);
      if (!tell) return;
      if (core) f.emit({ kind: "balances", ...of, balances: w.summary.balances });
      else f.emit({ kind: "platform", ...of, change: { domain: "platformAddresses" } } as never);
    },
    { core, tell },
  );

/** The user left the app for a while and is back in it. */
export const wasAway = (page: Page) =>
  page.evaluate(() => {
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" } as never);
    window.__dwFixture!.shellEvent({ kind: "presence", state: "front", awayMs: 90_000 } as never);
  });

const settled = (page: Page) => page.evaluate(() => new Promise((r) => setTimeout(r, 600)));

/** The app started again with the Shielded read out: this device has read the balance before. */
export async function unreadAgain(page: Page, open: Open) {
  await open(page);
  await openTransfer(page, "shieldedToCore");
  await expect(reading(page)).toHaveCount(0);
  const shown = await from(page).innerText();
  await open(page, "&hold=shielded_status");
  return shown;
}

export async function toReview(page: Page, dash: string) {
  await openTransfer(page, "shieldedToCore");
  await amount(page).fill(dash);
  await expect(page.getByTestId("transfer-fee")).toContainText(/^Fee /);
  await go(page).click();
  await expect(page.getByTestId("shielded-go")).toBeEnabled();
}

export function lastKnownTests(test: Test, open: Open) {
  test("opens at once on the last balance read here, which the new one replaces in place", async ({ page }) => {
    await unreadAgain(page, open);
    await openTransfer(page, "shieldedToCore");
    await expect(page.getByTestId("transfer-loading")).toHaveCount(0);
    await expect(from(page)).toContainText("1.25");
    await expect(reading(page)).toHaveText(UPDATING);
    await amount(page).fill("0.5");
    await expect(go(page)).toBeEnabled();
    await expect(page.getByTestId("transfer-fee")).toContainText(/^Fee /);
    const boxes = () => Promise.all([from(page), amount(page), go(page)].map((l) => l.boundingBox()));
    const before = await boxes();
    await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
    await expect(reading(page)).toHaveCount(0);
    await expect(from(page)).toContainText("1.25");
    await expect(amount(page)).toHaveValue("0.5");
    expect(await boxes()).toEqual(before);
  });

  test("says that the balance may still change while a sync goes on after it was read, and everything works", async ({ page }) => {
    await open(page);
    await openTransfer(page, "shieldedToCore");
    await expect(reading(page)).toHaveCount(0);
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.scanning = true));
    await shieldedIs(page, 1.25);
    await expect(reading(page)).toHaveText(UPDATING);
    await page.getByTestId("transfer-max").click();
    await expect(amount(page)).not.toHaveValue("");
    await expect(go(page)).toBeEnabled();
    // Offline, the next sync fails: the balance may be old all the same, and nothing is held back.
    await page.evaluate(() => void Object.assign(window.__dwFixture!.world.pending.shielded!, { scanning: false, lastPassFailed: true }));
    await shieldedIs(page, 1.25);
    await settled(page);
    await expect(reading(page)).toHaveText(UPDATING);
    await expect(go(page)).toBeEnabled();
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.lastPassFailed = false));
    await expect(reading(page)).toHaveCount(0, { timeout: 10_000 });
  });

  test("says that a balance never read here is still being read, and the other balances can be used", async ({ page }) => {
    await open(page, "&hold=shielded_status");
    await openTransfer(page, "shieldedToCore");
    await expect(reading(page)).toHaveText(UNREAD);
    await expect(from(page)).not.toContainText("0.00");
    await expect(go(page)).toBeDisabled();
    await amount(page).fill("0.2");
    await expect(amount(page)).toHaveValue("0.2");
    await expect(page.getByTestId("transfer-to")).not.toContainText("+");
    await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).click();
    await openTransfer(page, "platformToCore");
    await expect(go(page)).toBeEnabled();
  });

  test("keeps the route and the amount when the balance falls while it is typed, and says what to change", async ({ page }) => {
    await open(page);
    await openTransfer(page, "shieldedToCore");
    await amount(page).fill("0.9");
    await expect(go(page)).toBeEnabled();
    await shieldedIs(page, 0.4);
    await expect(from(page)).toContainText("0.4");
    await expect(amount(page)).toHaveValue("0.9");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToCore");
    await expect(page.getByTestId("transfer-fee")).toHaveClass(/form-problem/);
    await expect(go(page)).toBeDisabled();
    await shieldedIs(page, 2);
    await expect(amount(page)).toHaveValue("0.9");
    await expect(go(page)).toBeEnabled();
  });

  test("leaves Max's figure as it was when the balance changes, and Max gives the new one", async ({ page }) => {
    await open(page);
    await openTransfer(page, "shieldedToCore");
    await page.getByTestId("transfer-max").click();
    await expect(amount(page)).not.toHaveValue("");
    const filled = await amount(page).inputValue();
    await shieldedIs(page, 2);
    await expect(from(page)).toContainText("2.00");
    await expect(amount(page)).toHaveValue(filled);
    await page.getByTestId("transfer-max").click();
    await expect(amount(page)).not.toHaveValue(filled);
    await expect(amount(page)).toHaveValue(/^1\.9/);
  });

  test("takes the review back to the form once the balance no longer covers it, and leaves it alone while it does", async ({ page }) => {
    await open(page);
    await toReview(page, "0.9");
    await shieldedIs(page, 1.1);
    await settled(page);
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
    await shieldedIs(page, 0.4);
    await expect(changed(page)).toBeVisible();
    await expect(changed(page)).toHaveText(CHANGED);
    await expect(amount(page)).toHaveValue("0.9");
    await expect(from(page)).toContainText("0.4");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToCore");
    await amount(page).fill("0.2");
    await expect(changed(page)).toHaveCount(0);
    await expect(go(page)).toBeEnabled();
    expect(await callsOf(page, MOVE)).toBe(0);
  });

  test("sends nothing when the balance falls between the approval and the signature", async ({ page }) => {
    await open(page);
    await toReview(page, "0.9");
    await hold(page, MOVE, "checkTransfer");
    await authorize(page, page.getByTestId("shielded-go"));
    await expect.poll(() => callsOf(page, MOVE)).toBe(1);
    await shieldedIs(page, 0.4, false);
    await release(page);
    await expect(changed(page)).toBeVisible();
    await expect(changed(page)).toHaveText(CHANGED);
    await expect(amount(page)).toHaveValue("0.9");
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance)).toBe("40000000000");
    // The approval is void: what is sent next is approved again.
    expect(await callsOf(page, "revoke_grant")).toBe(1);
  });

  test("offers Cancel while the check before the signature takes long, and nothing is sent", async ({ page }) => {
    await open(page);
    await toReview(page, "0.9");
    await hold(page, MOVE, "checkTransfer");
    await authorize(page, page.getByTestId("shielded-go"));
    await page.getByTestId("shielded-check-cancel").click();
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
    await expect(page.getByTestId("shielded-check-late")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance)).toBe("125000000000");
  });

  test("says so when Cancel comes too late, and the transfer goes through", async ({ page }) => {
    await open(page);
    await openTransfer(page, "platformToShielded");
    await amount(page).fill("0.3");
    await go(page).click();
    await hold(page, "platform_shield");
    await authorize(page, page.getByTestId("platform-shield-go"));
    await page.getByTestId("platform-shield-check-cancel").click();
    await expect(page.getByTestId("platform-shield-cancel-late")).toHaveText(CANCEL_LATE);
    await expect(page.getByTestId("platform-shield-check-cancel")).toHaveCount(0);
    await release(page);
    await expect(page.getByTestId("platform-shield-outcome-title")).toBeVisible();
    await expect(page.getByTestId("platform-shield-cancel-late")).toHaveCount(0);
  });

  test("says that nothing was sent when that check gets no answer in time", async ({ page }) => {
    await open(page);
    await toReview(page, "0.9");
    await page.evaluate((c) => window.__dwFixture!.fail(c, { code: "platform.cancelled", message: "", data: null } as never), MOVE);
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-check-late")).toHaveText("The last check took too long, so nothing was sent. Try again.");
    await page.evaluate((c) => window.__dwFixture!.fail(c, null), MOVE);
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.balance)).not.toBe("125000000000");
  });

  test("reads the balance again after the user was away: on the form, on the review, and before the signature", async ({ page }) => {
    await open(page);
    await openTransfer(page, "shieldedToCore");
    await amount(page).fill("0.9");
    await shieldedIs(page, 1.2, false);
    await wasAway(page);
    await expect(from(page)).toContainText("1.20");
    await expect(amount(page)).toHaveValue("0.9");
    await go(page).click();
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
    await shieldedIs(page, 0.4, false);
    await wasAway(page);
    await expect(changed(page)).toBeVisible();
    await expect(changed(page)).toHaveText(CHANGED);
    await expect(from(page)).toContainText("0.4");
    expect(await callsOf(page, MOVE)).toBe(0);
  });

  for (const left of ["less", "too little"] as const)
    test(`everything on Platform: with ${left} there after the approval, the form shows what there is now`, async ({ page }) => {
      await open(page);
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-to")).toContainText("0.39");
      await go(page).click();
      await expect(page.getByTestId("platform-move-go")).toBeEnabled();
      await page.evaluate((by) => {
        for (const a of window.__dwFixture!.world.pending.platform!.addresses) a.credits = String(BigInt(a.credits) / BigInt(by));
      }, left === "less" ? 2 : 1_000_000);
      await authorize(page, page.getByTestId("platform-move-go"));
      await expect(changed(page)).toBeVisible();
      await expect(page.getByTestId("transfer-to")).not.toContainText("0.39");
      await expect(amount(page)).not.toHaveValue(/0\.4/);
      if (left === "too little") return expect(go(page)).toBeDisabled();
      await expect(page.getByTestId("transfer-to")).toContainText("+0.19");
      await go(page).click();
      await expect(page.getByTestId("platform-move-go")).toBeEnabled();
      await expect(page.getByTestId("platform-move-quote-duffs")).toContainText("0.19");
    });

  test("says that the Platform balance may still change while reading it again fails, and holds nothing back", async ({ page }) => {
    await open(page);
    await openTransfer(page, "platformToCore");
    await expect(reading(page)).toHaveCount(0);
    const shown = await from(page).innerText();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.fail("platform_addresses", { code: "internal", message: "", data: null } as never);
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
    });
    await expect(reading(page)).toHaveText(UPDATING);
    await expect(go(page)).toBeEnabled();
    await page.evaluate(() => window.__dwFixture!.fail("platform_addresses", null));
    await expect(reading(page)).toHaveCount(0, { timeout: 15_000 });
    expect(await from(page).innerText()).toBe(shown);
  });

  test("a coin list that can't be read is asked for again, and holds nothing back", async ({ page }) => {
    await open(page, "&fail=utxos:none");
    await openTransfer(page, "coreToShielded");
    await expect(reading(page)).toHaveText(FAILED);
    await page.evaluate(() => window.__dwFixture!.fail("utxos", null));
    await expect(reading(page)).toHaveCount(0);
    await amount(page).fill("0.2");
    await expect(go(page)).toBeEnabled();
  });

  // The other routes' reviews: what each takes from falls while it is shown, or between the approval and the signature.
  const ROUTES = [
    { route: "coreToShielded", typed: "20", go: "shielded-go", command: "shield_from_core" },
    { route: "coreToPlatform", typed: "20", go: "platform-fund-go", command: "platform_fund" },
    { route: "platformToShielded", typed: "0.3", go: "platform-shield-go", command: "platform_shield" },
    { route: "platformToCore", typed: null, go: "platform-move-go", command: "platform_move_to_core" },
  ] as const;
  const review = async (page: Page, { route, typed, go: button }: (typeof ROUTES)[number]) => {
    await openTransfer(page, route);
    if (typed) await amount(page).fill(typed);
    await expect(go(page)).toBeEnabled();
    await go(page).click();
    await expect(page.getByTestId(button)).toBeEnabled();
  };
  const back = async (page: Page, { route, typed }: (typeof ROUTES)[number]) => {
    await expect(changed(page)).toBeVisible();
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-view", "form");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", route);
    if (typed) await expect(amount(page)).toHaveValue(typed);
  };
  for (const r of ROUTES) {
    test(`${r.route}: a balance that falls on the review goes back to the form`, async ({ page }) => {
      await open(page);
      await review(page, r);
      await sourceFalls(page, r.route.startsWith("core"));
      await back(page, r);
      expect(await callsOf(page, r.command)).toBe(0);
    });

    test(`${r.route}: one that falls after the approval sends nothing, and Cancel ends the check`, async ({ page }) => {
      await open(page);
      await review(page, r);
      await hold(page, r.command, "checkTransfer");
      await authorize(page, page.getByTestId(r.go));
      await page.getByTestId(`${r.go.replace(/-go$/, "")}-check-cancel`).click();
      await expect(page.getByTestId(r.go)).toBeEnabled();
      await hold(page, r.command, "checkTransfer");
      await authorize(page, page.getByTestId(r.go));
      await expect.poll(() => callsOf(page, r.command)).toBe(2);
      await sourceFalls(page, r.route.startsWith("core"), false);
      await release(page);
      await back(page, r);
      expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter((a) => a.state === "pending").length)).toBe(0);
    });
  }
}
