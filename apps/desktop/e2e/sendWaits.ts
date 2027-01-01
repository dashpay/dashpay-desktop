import { expect, type Page, type test as Test } from "@playwright/test";

import { IDENTITY } from "../src/fixture/dashpay";
import { authorize, fixtureUrl, openPaySection, openTransfer } from "./helpers";
import { openPhone } from "./mobile/phone";

const TO = {
  "a Dash address": "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf",
  "a contact": `dashpay://user?id=${IDENTITY.bob}&username=bob`,
  "a username": `dashpay://user?id=${IDENTITY.mallory}&username=mallory`,
  "a Shielded address": "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2",
} as const;
type To = keyof typeof TO;
const PLATFORM = "tdash1k9w4v7d2n8x3c5m0q6z8r2t4y6u8p0s2a4d6f8h0";

const REFRESHES = "Waiting for the Shielded balance to refresh after your last move.";
const STILL = "Your Shielded balance is still updating after your last payment. To pay without it, choose Dash wallet under From.";
const UNREAD = "Your Shielded balance couldn't be checked. To pay without it, choose Dash wallet under From.";
const SYNCS = "Your Shielded balance is still syncing. To pay without it, choose Dash wallet under From.";

const SHORT = "Syncing Shielded…";
/** What a payment that only Shielded can make says then. */
const OWN = "Shielded is still syncing. Try again when it finishes.";
const CHECKS = "Checking the payment…";
const RUNS = "Another Shielded move is running.";
const UNSEEN = "Your last Shielded move has an update. Open it before you send from Shielded again.";

// A move of one transition is an ordinary unshield in the fixture.
const QUOTES = ["send_route_quote", "unshield_quote", "contact_pay_quote", "shielded_send_quote"] as const;

type Shielded = { balance: string; ready: boolean; used?: boolean | null; refreshUntil?: number; unseenCredits?: string; unseenUnread?: boolean; lastPassFailed?: boolean; lookedBefore?: boolean | null };
/** Changes the fixture's Shielded balance and says so, as the engine does. */
const shielded = (page: Page, over: Partial<Record<keyof Shielded, string | number | boolean | null>>) =>
  page.evaluate((over) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded! as unknown as Record<string, unknown>;
    for (const [key, value] of Object.entries(over)) s[key] = value === "gone" ? undefined : value;
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, over);
/** A payment has just left `left` of 1.25 DASH in Shielded; the rest is its change, not found yet. */
const paid = (page: Page, left: number) => shielded(page, { refreshUntil: Date.now() + 3_600_000, unseenCredits: String(BigInt(Math.round((1.25 - left) * 1e8)) * 1000n) });
const found = (page: Page) => shielded(page, { refreshUntil: "gone", lastPassFailed: false });

export function sendWaits(test: typeof Test, phone: boolean) {
  const open = async (page: Page, to: To) => {
    const scenario = to === "a username" ? "dashpay-avatars" : to === "a contact" ? "dashpay-registered" : "funded";
    if (phone) await openPhone(page, scenario, "light", "", "ios");
    else await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("hero-amount").waitFor();
    await shielded(page, { balance: "125000000000" });
  };
  const send = async (page: Page, to: To, amount: string) => {
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill(TO[to]);
    await expect(page.getByTestId("pay-amount")).toBeVisible();
    await page.getByTestId("pay-amount").fill(amount);
  };
  const review = (page: Page) => page.getByTestId("pay-continue");
  const says = (page: Page) => page.getByTestId("pay-footer");
  /** The form says it where a person sees it; a phone keeps the quick check to a screen reader. */
  const tells = async (page: Page, words: string, timeout?: number) => {
    await expect(says(page)).toContainText(words, { timeout });
    if (!phone || words !== CHECKS) await expect(says(page).getByText(words)).toBeInViewport({ ratio: 1 });
  };
  const waits = async (page: Page, words = REFRESHES, timeout?: number) => {
    await tells(page, words, timeout);
    await expect(review(page)).toBeDisabled();
  };
  /** The review names the balance that pays. */
  const reviews = async (page: Page, balance: string) => {
    await expect(review(page)).toBeEnabled();
    await review(page).click();
    await expect(page.locator(".sheet").last()).toContainText(balance);
  };

  /** The open review of a payment from the Dash wallet is authorized, and the payment goes out. */
  const sends = async (page: Page) => {
    // A phone's own prompt answers by itself here.
    if (!phone) await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);
  };

  for (const to of Object.keys(TO) as To[])
    for (const left of [0, 0.25]) {
      test(`a payment to ${to} waits for the change of the last one, ${left} left`, async ({ page }) => {
        await open(page, to);
        await paid(page, left);
        await send(page, to, "0.5");
        await waits(page);
        await found(page);
        await reviews(page, "Shielded");
      });

      test(`an open payment to ${to} waits once another one leaves ${left}`, async ({ page }) => {
        await open(page, to);
        await send(page, to, "0.5");
        await expect(review(page)).toBeEnabled();
        await paid(page, left);
        await waits(page);
        await expect(page.getByTestId("pay-amount")).toHaveValue("0.5");
        await found(page);
        await reviews(page, "Shielded");
      });
    }

  for (const to of Object.keys(TO) as To[]) {
    test(`a payment to ${to} that what is left can pay goes at once`, async ({ page }) => {
      await open(page, to);
      await paid(page, 0.75);
      await send(page, to, "0.5");
      await reviews(page, "Shielded");
    });

    test(`a payment to ${to} waits for the first look at the balance after a start`, async ({ page }) => {
      await open(page, to);
      await shielded(page, { ready: false, used: true });
      await send(page, to, "0.5");
      await waits(page, SYNCS);
      await shielded(page, { lastPassFailed: true });
      await waits(page, SYNCS);
      await shielded(page, { ready: true, lastPassFailed: false });
      await expect(page.getByTestId("pay-amount")).toHaveValue("0.5");
      await reviews(page, "Shielded");
    });
  }

  for (const to of Object.keys(TO) as To[])
    test(`a payment to ${to} right after another waits also while the balance is not read again`, async ({ page }) => {
      await open(page, "a username");
      await send(page, "a Dash address", "0.5");
      await expect(review(page)).toBeEnabled();
      await review(page).click();
      const go = page.getByTestId("pay-route-go").or(page.getByTestId("shielded-go")).or(page.getByTestId("pay-confirm-send"));
      await expect(go).toBeEnabled();
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_status", undefined, true));
      await authorize(page, go);
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0]?.kind)).toBe("withdrawal");
      const done = page.getByTestId("pay-route-done").or(page.getByTestId("shielded-done")).or(page.getByTestId("pay-result-close"));
      await expect(done).toBeVisible();
      await done.click();
      await send(page, to, "0.3");
      await waits(page);
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await release.evaluate((go) => go());
      await expect(review(page)).toBeEnabled({ timeout: 15_000 });
      await reviews(page, "Shielded");
    });

  test("a quote that knows of the last payment before the balance does: the form waits", async ({ page }) => {
    await open(page, "a Shielded address");
    await send(page, "a Shielded address", "0.3");
    await expect(review(page)).toBeEnabled();
    const release = await page.evaluateHandle(() => {
      const f = window.__dwFixture!;
      f.fail("shielded_send_quote", { code: "shielded.insufficient_funds", message: "", data: { kind: "credits", needed: "50000000000", available: "0" } });
      return f.hold("shielded_status");
    });
    await shielded(page, {});
    await page.getByTestId("pay-amount").fill("0.4");
    await waits(page);
    await page.waitForTimeout(500);
    await waits(page);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    await paid(page, 0);
    await release.evaluate((go) => go());
    await waits(page);
  });

  /** Holds the next answer to the form's quote, as the engine gives it now. */
  const holdQuote = (page: Page, refused: boolean) =>
    page.evaluateHandle((refused) => {
      const f = window.__dwFixture!;
      if (refused) f.fail("shielded_send_quote", { code: "shielded.insufficient_funds", message: "", data: { kind: "credits", needed: "50000000000", available: "0" } });
      return f.hold("shielded_send_quote");
    }, refused);
  const asked = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_send_quote").length);

  test("a refusal that comes after the balance has changed is no answer: Shielded is asked again, and pays", async ({ page }) => {
    await open(page, "a Shielded address");
    await paid(page, 0.25);
    const release = await holdQuote(page, true);
    await send(page, "a Shielded address", "0.2");
    await expect.poll(() => asked(page)).toBeGreaterThan(0);
    await page.evaluate(() => window.__dwFixture!.fail("shielded_send_quote", null));
    await found(page);
    await page.waitForTimeout(500);
    await release.evaluate((go) => go());
    await page.waitForTimeout(500);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    await reviews(page, "Shielded");
  });

  test("a yes that comes after the balance fell is no answer either", async ({ page }) => {
    await open(page, "a Shielded address");
    const release = await holdQuote(page, false);
    await send(page, "a Shielded address", "0.5");
    await expect.poll(() => asked(page)).toBeGreaterThan(0);
    await shielded(page, { balance: "50000100000" });
    await page.waitForTimeout(500);
    await release.evaluate((go) => go());
    await reviews(page, "Dash wallet");
  });

  test("an open review asks again once the balance fell, and doesn't send what it can't pay", async ({ page }) => {
    await open(page, "a Shielded address");
    await send(page, "a Shielded address", "0.5");
    await reviews(page, "Shielded");
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
    await shielded(page, { balance: "50000100000" });
    await expect(page.getByTestId("shielded-go")).toBeDisabled();
    await expect(page.getByTestId("shielded-quote-error")).toBeVisible();
  });

  for (const to of ["a Dash address", "a Shielded address"] as const)
    test(`a check of a payment to ${to} that a long refresh holds back says so`, async ({ page }) => {
      await open(page, to);
      const release = await page.evaluateHandle((names) => {
        const f = window.__dwFixture!;
        const held = [...names, "shielded_status" as const].map((name) => f.hold(name, undefined, true));
        return () => held.forEach((go) => go());
      }, QUOTES);
      await shielded(page, {});
      await send(page, to, "0.5");
      await waits(page, CHECKS);
      await waits(page, SYNCS);
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await release.evaluate((go) => go());
      await expect(says(page)).not.toContainText(SYNCS);
      await reviews(page, "Shielded");
    });

  test("a refresh that takes long or fails decides nothing, and says how to pay without it", async ({ page }) => {
    await open(page, "a Dash address");
    await paid(page, 0);
    await send(page, "a Dash address", "0.5");
    await waits(page);
    await waits(page, STILL, 15_000);
    await shielded(page, { lastPassFailed: true });
    await waits(page, STILL, 15_000);
    await found(page);
    await reviews(page, "Shielded");
  });

  test("a change that only the pass of the next minute finds opens Review by itself", async ({ page }) => {
    await page.clock.install();
    await open(page, "a Dash address");
    await paid(page, 0);
    await send(page, "a Dash address", "0.5");
    await waits(page);
    // The looks after 3, 8 and 18 s found nothing new: the engine says nothing, and the form changes nothing.
    for (const seconds of [3, 5, 10, 42]) {
      await page.clock.runFor(seconds * 1_000);
      await expect(review(page)).toBeDisabled();
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    }
    await waits(page, STILL);
    await found(page);
    await page.clock.runFor(1_000);
    await reviews(page, "Shielded");
  });

  test("the Dash wallet picked under From pays at once", async ({ page }) => {
    await open(page, "a Dash address");
    await paid(page, 0);
    await send(page, "a Dash address", "0.5");
    await waits(page);
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-core").click();
    await reviews(page, "Dash wallet");
  });

  for (const to of ["a Dash address", "a Shielded address"] as const)
    for (const left of [0, 0.25]) {
      const picked = async (page: Page, amount: string) => {
        await open(page, to);
        await paid(page, left);
        await send(page, to, amount);
        if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
        await page.getByTestId("pay-from-shielded").click();
        await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "shielded");
      };
      test(`Shielded picked for ${to} with ${left} left waits while its missing change may pay`, async ({ page }) => {
        await picked(page, "0.5");
        await waits(page);
        await expect(page.locator("main")).not.toContainText(/Not enough|exceeds|Nothing in Shielded/);
        await found(page);
        await reviews(page, "Shielded");
      });
      test(`Shielded picked for ${to} with ${left} left waits for nothing where even all of it is too little`, async ({ page }) => {
        await picked(page, "2");
        await expect(says(page)).toContainText(/Not enough|exceeds/);
        await expect(says(page)).not.toContainText(REFRESHES);
        await expect(review(page)).toBeDisabled();
      });
    }

  test("an open review keeps what it says when Shielded is read behind it", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { ready: false, used: false });
    await send(page, "a Dash address", "0.5");
    await expect(review(page)).toBeEnabled();
    await review(page).click();
    await expect(page.getByTestId("pay-confirm-send")).toBeVisible();
    const said = await page.locator(".sheet").last().innerText();
    await shielded(page, { ready: true });
    await page.waitForTimeout(1_000);
    expect(await page.locator(".sheet").last().innerText()).toBe(said);
  });

  test("more than Shielded holds with its change is paid as ever", async ({ page }) => {
    await open(page, "a Dash address");
    await paid(page, 0);
    await send(page, "a Dash address", "2");
    await reviews(page, "Dash wallet");
  });

  test("Max waits for the change, and takes it then", async ({ page }) => {
    await open(page, "a Shielded address");
    await paid(page, 0.25);
    await send(page, "a Shielded address", "0.1");
    await page.getByTestId("pay-max").click();
    await expect(page.locator("main").getByText(REFRESHES).filter({ visible: true }).first()).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
    await found(page);
    await expect(page.locator("main")).not.toContainText(REFRESHES);
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).not.toHaveValue("0.1");
  });

  for (const used of [false, null])
    test(`a start ${used === null ? "that can't say whether Shielded was used waits" : "without a use of Shielded waits for nothing"}`, async ({ page }) => {
      await open(page, "a Dash address");
      await shielded(page, { ready: false, used });
      await send(page, "a Dash address", "0.5");
      if (used === null) await waits(page, SYNCS);
      else await reviews(page, "0.50");
    });

  for (const to of Object.keys(TO) as To[])
    test(`a form to ${to} filled in before Shielded is read goes to the wallet's choice then`, async ({ page }) => {
      await open(page, to);
      await shielded(page, { ready: false, used: false });
      await send(page, to, "0.5");
      await page.waitForTimeout(500);
      const typed = page.getByTestId("pay-address");
      const recipient = async () => ((await typed.isVisible()) ? typed.inputValue() : null);
      const address = await recipient();
      await shielded(page, { ready: true });
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await expect(page.getByTestId("pay-amount")).toHaveValue("0.5");
      expect(await recipient()).toBe(address);
      await reviews(page, "Shielded");
    });

  // A wallet whose first look at Shielded isn't done: nothing was ever found here. As the engine answers then: once, early,
  // with nothing in it, and no more until the look ends.
  const looking = async (page: Page) => {
    await shielded(page, { ready: false, used: false, balance: "0" });
    await page.waitForTimeout(300);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_status", undefined, true));
    return async (over: Parameters<typeof shielded>[1]) => {
      await shielded(page, over);
      await release.evaluate((go) => go());
      await shielded(page, {});
    };
  };
  /** From here on: which balance the form showed once the username was found, or once it was `read` where they are paid, and
   * what it said under it. */
  const record = (page: Page, read = false) =>
    page.evaluate(([words, read]) => {
      const seen = { dash: false, said: false };
      (window as unknown as { __seen: typeof seen }).__seen = seen;
      const by = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
      const look = () => {
        if (by("pay-payee-name") && !(read && by("pay-scan")?.innerText === "Checking recipient…")) seen.dash ||= ["core", "mixed"].includes(by("pay-from")?.dataset.source ?? "") || /public Dash address/.test(by("page-pay")?.innerText ?? "");
        seen.said ||= !!by("pay-footer")?.innerText.includes(words);
      };
      new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    }, [SYNCS, read] as const);
  const seen = (page: Page) => page.evaluate(() => (window as unknown as { __seen: { dash: boolean; said: boolean } }).__seen);

  for (const [ends, over] of [["with Dash", { ready: true, balance: "125000000000" }], ["with nothing", { ready: true }]] as const)
    test(`a username with a Shielded address waits for the first look, which ends ${ends}`, async ({ page }) => {
      await open(page, "a username");
      const look = await looking(page);
      await record(page);
      await send(page, "a username", "0.5");
      await waits(page, SHORT);
      await waits(page, SYNCS);
      await expect(page.getByTestId("pay-scan")).toHaveText(SHORT);
      await page.waitForTimeout(4_000);
      await waits(page, SYNCS);
      expect(await seen(page)).toEqual({ dash: false, said: true });
      await look(over);
      if (ends === "with Dash") {
        await reviews(page, "Shielded");
        expect((await seen(page)).dash).toBe(false);
      } else {
        await expect(page.getByText("receives this at a public Dash address")).toBeVisible();
        await reviews(page, "0.50");
        await expect(page.locator(".sheet").last()).not.toContainText("Shielded");
      }
    });

  test("a first look that failed has found nothing out: a username waits on", async ({ page }) => {
    await open(page, "a username");
    const look = await looking(page);
    await record(page);
    await send(page, "a username", "0.5");
    await waits(page, SYNCS);
    await look({ lastPassFailed: true });
    await page.waitForTimeout(1_000);
    await waits(page, SYNCS);
    expect((await seen(page)).dash).toBe(false);
    await shielded(page, { ready: true, lastPassFailed: false, balance: "125000000000" });
    await reviews(page, "Shielded");
  });

  test("a wallet looked through at an earlier start, with nothing found, pays a username at once, also once it is authorized", async ({ page }) => {
    await open(page, "a username");
    await shielded(page, { lookedBefore: true });
    await looking(page);
    await send(page, "a username", "0.5");
    await expect(page.getByText("receives this at a public Dash address")).toBeVisible();
    await reviews(page, "Dash wallet");
    await sends(page);
  });

  test("where it can't be read whether the wallet was looked through, a username waits", async ({ page }) => {
    await open(page, "a username");
    await shielded(page, { lookedBefore: null });
    await looking(page);
    await record(page);
    await send(page, "a username", "0.5");
    await waits(page, SYNCS);
    expect((await seen(page)).dash).toBe(false);
  });

  test("a first look soon done: the form doesn't say how to pay a username without it", async ({ page }) => {
    await open(page, "a username");
    const look = await looking(page);
    await record(page);
    await send(page, "a username", "0.5");
    await waits(page, SHORT);
    await page.waitForTimeout(1_000);
    await look({ ready: true, balance: "125000000000" });
    await reviews(page, "Shielded");
    expect(await seen(page)).toEqual({ dash: false, said: false });
  });

  test("the Dash wallet picked under From pays a username before the first look, its review names it and stays as the look ends, and it stays picked", async ({ page }) => {
    await open(page, "a username");
    const look = await looking(page);
    await send(page, "a username", "0.5");
    await waits(page, SHORT);
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-core").click();
    await reviews(page, "Dash wallet");
    const sheet = page.locator(".sheet").last();
    const reviewed = await sheet.innerText();
    await look({ ready: true, balance: "125000000000" });
    await page.waitForTimeout(1_000);
    expect(await sheet.innerText()).toBe(reviewed);
    await sheet.locator(".sheet-close").click();
    await expect(page.locator(".sheet")).toHaveCount(0);
    await reviews(page, "Dash wallet");
  });

  /** All of the Dash wallet's Dash is in Mixed (or every `nth` coin of it), and nothing is on Platform. */
  const allMixed = (page: Page, nth = 1) =>
    page.evaluate((nth) => {
      const f = window.__dwFixture!;
      const w = f.world.wallets[0];
      const network = f.world.launch.network.dirName;
      const { walletId } = w.summary;
      w.coins = w.coins.map((c, i) => (i % nth ? c : { ...c, coinjoinDenominated: true, coinjoinRounds: 4, spendable: true, confirmations: 10 }));
      f.world.coinjoin.mixers[walletId] = {
        state: "mixing", stopReason: null, status: { kind: "idle" },
        progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
        sessions: [], queueSize: 0,
      } as never;
      f.emit({ kind: "coinJoin", network, walletId });
      f.emit({ kind: "balances", network, walletId, balances: null });
    }, nth);
  for (const before of [false, true])
    test(`with all Dash in Mixed a username waits for the first look too${before ? ", entered after an address the form pays from Mixed" : ""}`, async ({ page }) => {
      await open(page, "a username");
      await allMixed(page);
      const look = await looking(page);
      await record(page);
      if (before) {
        await send(page, "a Dash address", "0.05");
        // A phone's form doesn't start on Mixed.
        await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", phone ? "core" : "mixed");
        await page.getByTestId("pay-address").fill(TO["a username"]);
      } else await send(page, "a username", "0.05");
      await waits(page, SYNCS);
      expect((await seen(page)).dash).toBe(false);
      await look({ ready: true, balance: "125000000000" });
      if ((await page.getByTestId("pay-amount").inputValue()) === "") await page.getByTestId("pay-amount").fill("0.05");
      await reviews(page, "Shielded");
    });

  test("Max of the Dash wallet, taken before anybody was entered, doesn't carry over to a username that waits", async ({ page }) => {
    await open(page, "a username");
    const look = await looking(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^30/);
    await page.getByTestId("pay-address").fill(TO["a username"]);
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    await page.waitForTimeout(500);
    await expect(page.getByTestId("pay-amount")).not.toHaveValue(/^30/);
    await expect(review(page)).toBeDisabled();
    await expect(says(page)).not.toContainText(/fee|Total/i);
    await look({ ready: true, balance: "125000000000" });
    await page.getByTestId("pay-amount").fill("0.5");
    await reviews(page, "Shielded");
  });

  test("Max of the Dash wallet stays for a username whose addresses are read late and who has no Shielded one", async ({ page }) => {
    await open(page, "a username");
    await looking(page);
    await page.evaluate((id) => {
      const { world } = window.__dwFixture!;
      world.dashpay.tips![id] = { ...world.dashpay.tips![id], shielded: null };
    }, IDENTITY.mallory);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^30/);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true));
    await page.getByTestId("pay-address").fill(TO["a username"]);
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    await page.waitForTimeout(1_000);
    await release.evaluate((go) => go());
    await expect(page.getByTestId("pay-recipient-note")).toContainText("public Dash address");
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^30/);
    await expect(review(page)).toBeEnabled();
  });

  // Advanced is laid out otherwise on a phone; the form behind it is one.
  if (!phone) {
    const fee = async (page: Page) => {
      await openPaySection(page, "pay-more-options");
      await page.getByTestId("fee-custom").check();
      await page.getByTestId("fee-rate").fill("0.0001");
    };
    for (const [what, set] of [
      ["a fee rate", fee],
      ["Mixed, under Advanced", async (page: Page) => {
        await openPaySection(page, "pay-more-options");
        await page.getByTestId("coin-choice-mixed").check();
      }],
    ] as const)
      test(`${what}, chosen for an address, doesn't pay a username entered after it before the first look`, async ({ page }) => {
        await open(page, "a username");
        const look = await looking(page);
        await record(page, true);
        await send(page, "a Dash address", "0.05");
        await expect(review(page)).toBeEnabled();
        await set(page);
        await page.getByTestId("pay-address").fill(TO["a username"]);
        await waits(page, SYNCS);
        expect((await seen(page)).dash).toBe(false);
        await look({ ready: true, balance: "125000000000" });
        await reviews(page, "Shielded");
      });

    const PEOPLE = { Mallory: "mallory", Marta: "marta" } as const;
    type Name = keyof typeof PEOPLE;
    const publishes = (page: Page, name: Name, shielded: boolean) =>
      page.evaluate(([id, shielded]) => {
        window.__dwFixture!.world.dashpay.tips![id] = { revision: "1", core: "y" + "b".repeat(33), platform: null, shielded: shielded ? "tdash1z" + "p".repeat(76) : null };
      }, [IDENTITY[PEOPLE[name]], shielded] as const);
    const enters = async (page: Page, name: Name) => {
      await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY[PEOPLE[name]]}&username=${PEOPLE[name]}`);
      await expect(page.getByTestId("pay-payee-name")).toContainText(PEOPLE[name], { ignoreCase: true });
    };
    const advanced = (page: Page) => openPaySection(page, "pay-more-options");
    const CHOICES = {
      "Mixed alone": {
        pick: async (page: Page) => { await advanced(page); await page.getByTestId("coin-choice-mixed").check(); },
        kept: async (page: Page) => { await expect(page.getByTestId("coin-choice-mixed")).toBeChecked(); await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "mixed"); },
        gone: (page: Page) => expect(page.getByTestId("coin-choice-any")).toBeChecked(),
      },
      "a fee rate": {
        pick: fee,
        kept: async (page: Page) => { await expect(page.getByTestId("fee-custom")).toBeChecked(); await expect(page.getByTestId("fee-rate")).toHaveValue("0.0001"); },
        gone: (page: Page) => expect(page.getByTestId("fee-custom")).not.toBeChecked(),
      },
      Max: {
        pick: async (page: Page) => { await page.getByTestId("pay-max").click(); await expect(page.getByTestId("pay-amount")).toHaveValue(/^\d/); },
        kept: (page: Page) => expect(page.getByTestId("pay-amount")).toHaveValue(/^\d/),
        gone: (page: Page) => expect(page.getByTestId("pay-amount")).toHaveValue(""),
      },
    };
    /** Half of the Dash wallet's Dash is in Mixed, so the form starts on neither by itself; the first look isn't done. */
    const empty = async (page: Page) => {
      await open(page, "a username");
      await allMixed(page, 2);
      const look = await looking(page);
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
      return look;
    };
    for (const [what, { pick, kept, gone }] of Object.entries(CHOICES)) {
      for (const late of [false, true])
        test(`${what}, chosen before anybody is entered, stays for a username without a Shielded address${late ? " whose addresses are read late" : ""}, and for the next one`, async ({ page }) => {
          await empty(page);
          for (const name of ["Mallory", "Marta"] as const) await publishes(page, name, false);
          await pick(page);
          const release = late ? await page.evaluateHandle(() => window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true)) : null;
          await enters(page, "Mallory");
          await page.waitForTimeout(1_000);
          await kept(page);
          await release?.evaluate((go) => go());
          await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory receives this at a public Dash address");
          await page.waitForTimeout(500);
          await kept(page);
          await page.getByRole("button", { name: "Clear recipient" }).click();
          await enters(page, "Marta");
          await expect(page.getByTestId("pay-recipient-note")).toContainText("@marta receives this at a public Dash address");
          await page.waitForTimeout(500);
          await kept(page);
        });

      test(`${what}, chosen before anybody is entered, ${what === "Max" ? "goes for" : "pays"} a username with a Shielded address${what === "Max" ? "" : " before the first look, and goes for the next one"}`, async ({ page }) => {
        const look = await empty(page);
        for (const name of ["Mallory", "Marta"] as const) await publishes(page, name, true);
        await pick(page);
        await enters(page, "Mallory");
        if (what === "Max") await gone(page);
        else {
          await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory receives this at a public Dash address");
          await page.waitForTimeout(500);
          await kept(page);
          await expect(says(page)).not.toContainText("Shielded");
        }
        await page.getByRole("button", { name: "Clear recipient" }).click();
        await enters(page, "Marta");
        await page.getByTestId("pay-amount").fill("0.05");
        await waits(page, SYNCS);
        if (what !== "Max") await gone(page);
        await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
        await look({ ready: true, balance: "125000000000" });
        await reviews(page, "Shielded");
      });
    }

    test("a fee rate chosen for a username pays them from the Dash wallet before the first look, also once it is authorized", async ({ page }) => {
      await open(page, "a username");
      await looking(page);
      await send(page, "a username", "0.05");
      await waits(page, SHORT);
      await fee(page);
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
      await reviews(page, "Dash wallet");
      await sends(page);
    });

    test("a fee rate chosen for a username and given up again counts for nothing: Mixed that the form starts on later gives way to them", async ({ page }) => {
      await open(page, "a username");
      await allMixed(page);
      const look = await looking(page);
      await send(page, "a username", "0.05");
      await waits(page, SHORT);
      await fee(page);
      await expect(page.getByTestId("pay-from")).not.toHaveAttribute("data-source", "auto");
      await page.getByTestId("fee-choice").getByRole("radio").first().check();
      await expect(review(page)).toBeDisabled();
      await page.getByRole("button", { name: "Clear recipient" }).click();
      await page.getByTestId("pay-address").fill(TO["a Dash address"]);
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "mixed");
      await page.getByTestId("pay-address").fill(TO["a username"]);
      await waits(page, SYNCS);
      await look({ ready: true, balance: "125000000000" });
      await reviews(page, "Shielded");
    });

    test("a fee rate typed for a username while another one's is still there is for them", async ({ page }) => {
      await empty(page);
      for (const name of ["Mallory", "Marta"] as const) await publishes(page, name, true);
      await enters(page, "Mallory");
      await page.getByTestId("pay-amount").fill("0.05");
      await fee(page);
      await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory receives this at a public Dash address");
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true));
      await page.getByRole("button", { name: "Clear recipient" }).click();
      await enters(page, "Marta");
      await page.getByTestId("fee-rate").fill("0.0002");
      await page.waitForTimeout(500);
      await release.evaluate((go) => go());
      await expect(page.getByTestId("pay-recipient-note")).toContainText("@marta receives this at a public Dash address");
      await page.waitForTimeout(500);
      await expect(page.getByTestId("fee-rate")).toHaveValue("0.0002");
      await expect(page.getByTestId("fee-custom")).toBeChecked();
    });

    test("coins chosen for a username and given up again leave them to the first look", async ({ page }) => {
      await open(page, "a username");
      const look = await looking(page);
      await send(page, "a username", "0.05");
      await waits(page, SHORT);
      await openPaySection(page, "pay-more-options");
      await page.getByTestId("coin-choice-selected").check();
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
      const coins = page.locator(".sheet");
      if (await coins.count()) await coins.last().locator(".sheet-close").click();
      await page.getByTestId("coin-choice-any").check();
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await waits(page, SYNCS);
      await look({ ready: true, balance: "125000000000" });
      await reviews(page, "Shielded");
    });
  }

  test("Mixed picked under From pays a username before the first look", async ({ page }) => {
    await open(page, "a username");
    await allMixed(page);
    await looking(page);
    await send(page, "a username", "0.05");
    await waits(page, SHORT);
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-mixed").click();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "mixed");
    // What Mixed itself says of that amount: nothing waits for Shielded any more.
    await expect(says(page)).toContainText("Mixed coins are spent whole");
    await expect(says(page)).not.toContainText("Shielded");
  });

  test("a payment to a Shielded address waits for the first look, and isn't told to choose the Dash wallet", async ({ page }) => {
    await open(page, "a Shielded address");
    const look = await looking(page);
    await record(page);
    await send(page, "a Shielded address", "0.5");
    await waits(page, OWN);
    await page.waitForTimeout(4_000);
    await waits(page, OWN);
    expect(await seen(page)).toEqual({ dash: false, said: false });
    await look({ ready: true, balance: "125000000000" });
    await reviews(page, "Shielded");
  });

  for (const to of ["a Dash address", "a contact"] as const)
    test(`a payment to ${to} doesn't wait for the first look, and its review names the Dash wallet`, async ({ page }) => {
      await open(page, to);
      await looking(page);
      await send(page, to, "0.5");
      await reviews(page, "Dash wallet");
    });

  test("the first look done, but its answer not here yet: the form waits for it", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { ready: false, used: true });
    await send(page, "a Dash address", "0.5");
    await waits(page, SYNCS);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_status", undefined, true));
    await shielded(page, { ready: true });
    await page.waitForTimeout(1_000);
    await waits(page, SYNCS);
    await release.evaluate((go) => go());
    await reviews(page, "Shielded");
  });

  // What decides between the balances, each part arriving last, later than a form waits for someone who never used Shielded.
  const parts = { "the balance": "shielded_status", "its sync state": "shielded_sync_info", "what it can pay": "shielded_most", "earlier moves": "purchase_moves", "the mixing state": "coinjoin_status", "open payments": "send_routes" } as const;
  for (const [what, command] of Object.entries(parts))
    test(`a start where ${what} is read last waits for it`, async ({ page }) => {
      await open(page, "a Dash address");
      await shielded(page, { ready: false, used: true });
      const release = await page.evaluateHandle((command) => window.__dwFixture!.hold(command, undefined, true), command);
      await send(page, "a Dash address", "0.5");
      await waits(page, SYNCS);
      await shielded(page, { ready: true });
      const seen = await page.evaluate(async () => {
        const seen = new Set<string>();
        for (const end = performance.now() + 4_500; performance.now() < end; await new Promise(requestAnimationFrame)) {
          const by = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
          if (by("pay-from")?.dataset.source !== "auto") seen.add("another balance");
          if (/Comes from your Dash wallet/.test(by("pay-from")?.innerText ?? "")) seen.add("names another balance");
        }
        return [...seen];
      });
      expect(seen).toEqual([]);
      await release.evaluate((go) => go());
      await reviews(page, "Shielded");
    });

  for (const to of Object.keys(TO) as To[])
    test(`Send opened to ${to} as soon as Home shows the balance kept from before the start waits for it`, async ({ page }) => {
      await open(page, to);
      const home = page.getByTestId("breakdown-shielded");
      await expect(home).toContainText("1.25");
      await page.addInitScript(() => {
        let fixture: typeof window.__dwFixture;
        Object.defineProperty(window, "__dwFixture", {
          configurable: true,
          get: () => fixture,
          set: (made: typeof window.__dwFixture) => {
            fixture = made;
            Object.assign(made!.world.pending.shielded!, { ready: false, used: true, balance: "125000000000" });
            made!.hold("shielded_status", undefined, true);
          },
        });
      });
      await page.reload();
      await expect(home).toContainText("1.25");
      await send(page, to, "0.5");
      await waits(page, SYNCS);
      await page.waitForTimeout(3_500);
      await waits(page, SYNCS);
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    });

  for (const used of [true, false])
    test(`a start where the wallet's own scan of the Dash chain ends last waits for it, ${used ? "a use" : "no use"} of Shielded recorded`, async ({ page }) => {
      await open(page, "a Dash address");
      await shielded(page, { used });
      const behind = (blocks: number) =>
        page.evaluate((blocks) => {
          const { world, emit } = window.__dwFixture!;
          world.wallets[0].scanHeight = world.sync.tipHeight! - blocks;
          emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
        }, blocks);
      await behind(20);
      await send(page, "a Dash address", "0.5");
      await waits(page, SYNCS);
      await page.waitForTimeout(3_500);
      await waits(page, SYNCS);
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await behind(0);
      await reviews(page, "Shielded");
    });

  const quotes = (page: Page, fail: boolean) =>
    page.evaluate(([names, fail]) => names.forEach((name) => window.__dwFixture!.fail(name, fail ? { code: "platform.unavailable", message: "", data: null } : null)), [QUOTES, fail] as const);
  test("during that scan the Dash wallet pays at once what is too much for Shielded, and less waits again", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { used: true, balance: "20000000000" });
    await page.evaluate(() => {
      const { world, emit } = window.__dwFixture!;
      world.wallets[0].scanHeight = world.sync.tipHeight! - 2_000;
      emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
    });
    await send(page, "a Dash address", "0.1");
    await waits(page, SYNCS);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    await expect(review(page)).toBeEnabled();
    await page.getByTestId("pay-amount").fill("0.1");
    await waits(page, SYNCS);
    // Picked, Shielded goes on to its review, which says what it waits for.
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-shielded").click();
    await expect(review(page)).toBeEnabled();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "shielded");
  });

  /** This wallet's scan of the Dash chain is `behind` blocks short of the tip, or done (0). */
  const scan = (page: Page, behind: number) =>
    page.evaluate((behind) => {
      const { world, emit } = window.__dwFixture!;
      world.wallets[0].scanHeight = world.sync.tipHeight! - behind;
      emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
    }, behind);
  for (const to of ["a Shielded address", "a username"] as const)
    test(`during that scan Shielded pays ${to} at once`, async ({ page }) => {
      await open(page, to);
      await shielded(page, { used: true });
      await scan(page, 2_000);
      await send(page, to, "0.5");
      await expect(review(page)).toBeEnabled();
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await reviews(page, "Shielded");
    });

  test("the Dash wallet picked during that scan pays at once, and stays picked as the scan ends", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { used: true });
    await scan(page, 2_000);
    await send(page, "a Dash address", "0.5");
    await waits(page, SYNCS);
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-core").click();
    await expect(review(page)).toBeEnabled();
    await scan(page, 0);
    await page.waitForTimeout(1_000);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    await expect(review(page)).toBeEnabled();
    await reviews(page, "Dash wallet");
  });

  test("a balance emptied before the start is waited for only until it is read", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { ready: false, used: true, balance: "0" });
    await send(page, "a Dash address", "0.5");
    await waits(page, SYNCS);
    await shielded(page, { ready: true });
    await expect(review(page)).toBeEnabled();
    await reviews(page, "0.50");
  });

  for (const to of ["a Dash address", "a username"] as const) {
    test(`a payment to ${to} whose Shielded quote fails says so, asks again by itself, and the Dash wallet picked pays`, async ({ page }) => {
      await open(page, to);
      await shielded(page, { used: true });
      await quotes(page, true);
      await send(page, to, "0.5");
      await expect(review(page)).toBeDisabled();
      await page.waitForTimeout(3_500);
      await expect(review(page)).toBeDisabled();
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      if (to === "a Dash address") await tells(page, UNREAD);
      if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
      await page.getByTestId("pay-from-core").click();
      await expect(review(page)).toBeEnabled();
      if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
      await page.getByTestId("pay-from-auto").click();
      await expect(review(page)).toBeDisabled();
      await quotes(page, false);
      if (to === "a username") await shielded(page, { balance: "124900000000" });
      await expect(review(page)).toBeEnabled({ timeout: 20_000 });
      await reviews(page, "Shielded");
    });
  }

  for (const to of ["a Dash address", "a username", "a Shielded address"] as const)
    test(`a payment to ${to} beside one whose record was lost asks its question, with nothing picked`, async ({ page }) => {
      await open(page, to);
      await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.unrecorded = [{ activityId: "sh-9", since: Math.floor(Date.now() / 1000) - 3_600 }]));
      await shielded(page, { used: true });
      await send(page, to, "0.1");
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
      await expect(review(page)).toBeEnabled();
      await review(page).click();
      const sheet = page.locator(".sheet").last();
      await expect(sheet).toContainText("Shielded");
      await expect(sheet).not.toContainText("Dash wallet");
      // A payment in one step from Shielded asks once more after Send.
      if (to !== "a Dash address") await page.getByTestId("shielded-go").click();
      await expect(page.locator(".sheet, dialog, [role=dialog], [role=alertdialog]").filter({ hasText: "may still go through" }).first()).toBeVisible();
    });

  test("a quote refused for a payment whose record was lost is no answer: it waits", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { used: true });
    await page.evaluate((names) => names.forEach((name) => window.__dwFixture!.fail(name, { code: "shielded.unrecorded_spend", message: "", data: null })), QUOTES);
    await send(page, "a Dash address", "0.5");
    await waits(page, UNREAD);
    await page.waitForTimeout(3_500);
    await waits(page, UNREAD);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  });

  for (const [holds, balance] of [["has Dash", "125000000000"], ["has none", "0"]] as const)
    test(`someone whose Shielded balance ${holds}, with no use of it recorded, ${balance === "0" ? "waits for nothing" : "waits too"} where its quote fails`, async ({ page }) => {
      await open(page, "a Dash address");
      await shielded(page, { used: false, balance });
      await quotes(page, true);
      await send(page, "a Dash address", "0.5");
      if (balance !== "0") await waits(page, UNREAD);
      else await reviews(page, "0.50");
    });

  test("someone whose Shielded balance is used up waits for nothing after a start", async ({ page }) => {
    await open(page, "a Dash address");
    await quotes(page, true);
    await page.evaluate(() => {
      const { world, emit } = window.__dwFixture!;
      world.wallets[0].scanHeight = world.sync.tipHeight! - 20;
      emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
    });
    await shielded(page, { used: true, balance: "90000000" });
    await send(page, "a Dash address", "0.5");
    await expect(says(page)).not.toContainText("Shielded");
    await reviews(page, "0.50");
  });

  const answers = (page: Page, command: "shielded_status" | "shielded_sync_info") => page.evaluate((command) => window.__dwFixture!.fail(command, null), command);
  /** Fails `command` from the app's first read on. */
  const failsFromTheStart = (page: Page, command: "shielded_status" | "shielded_sync_info") =>
    page.addInitScript((command) => {
      let fixture: typeof window.__dwFixture;
      Object.defineProperty(window, "__dwFixture", {
        configurable: true,
        get: () => fixture,
        set: (made: typeof window.__dwFixture) => (fixture = made)!.fail(command, { code: "storage", message: "", data: null }),
      });
    }, command);
  test("a balance that can't be read says so, and goes on by itself once it is", async ({ page }) => {
    await failsFromTheStart(page, "shielded_status");
    await open(page, "a Dash address");
    await shielded(page, { used: true });
    await send(page, "a Dash address", "0.5");
    await waits(page, UNREAD);
    await page.waitForTimeout(3_000);
    await waits(page, UNREAD);
    await answers(page, "shielded_status");
    await expect(review(page)).toBeEnabled({ timeout: 30_000 });
    await reviews(page, "Shielded");
  });

  test("a start whose sync state can't be read waits, and goes on by itself once it is", async ({ page }) => {
    await failsFromTheStart(page, "shielded_sync_info");
    await open(page, "a Dash address");
    await shielded(page, { ready: false, used: true });
    await send(page, "a Dash address", "0.5");
    await waits(page, UNREAD);
    await page.waitForTimeout(3_500);
    await waits(page, UNREAD);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    await answers(page, "shielded_sync_info");
    await shielded(page, { ready: true });
    await expect(review(page)).toBeEnabled({ timeout: 30_000 });
    await reviews(page, "Shielded");
  });

  test("the most Shielded can pay can't be read: its own quote still says that it pays", async ({ page }) => {
    await open(page, "a Dash address");
    await page.evaluate(() => window.__dwFixture!.fail("shielded_most", { code: "platform.unavailable", message: "", data: null }));
    await shielded(page, { used: true, balance: "100000000000" });
    await send(page, "a Dash address", "0.5");
    await reviews(page, "Shielded");
  });

  const away = async (page: Page, meanwhile: () => Promise<unknown> = async () => undefined) => {
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
    await expect(page.getByTestId("hero-amount")).toBeVisible();
    await meanwhile();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.5");
  };

  for (const used of [false, true])
    for (const when of ["while the form is left", "after the form is back"] as const)
      test(`Shielded read ${when} moves it to the wallet's choice, ${used ? "used" : "not used"} before`, async ({ page }) => {
        await open(page, "a Dash address");
        await shielded(page, { ready: false, used });
        await send(page, "a Dash address", "0.5");
        if (used) await waits(page, SYNCS);
        else await expect(review(page)).toBeEnabled();
        const read = () => shielded(page, { ready: true });
        await away(page, when === "while the form is left" ? read : undefined);
        if (when === "after the form is back") await read();
        await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
        await reviews(page, "Shielded");
      });

  test("a balance picked by hand stays when the form is left and opened again", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { ready: false, used: true });
    await send(page, "a Dash address", "0.5");
    await waits(page, SYNCS);
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-core").click();
    await expect(review(page)).toBeEnabled();
    await away(page, () => shielded(page, { ready: true }));
    await reviews(page, "Dash wallet");
  });

  test("a balance picked before Shielded is read stays", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { ready: false, used: true });
    await send(page, "a Dash address", "0.5");
    await waits(page, SYNCS);
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await page.getByTestId("pay-from-core").click();
    await expect(review(page)).toBeEnabled();
    await shielded(page, { ready: true });
    await page.waitForTimeout(500);
    await reviews(page, "Dash wallet");
  });

  // A move from Transfer whose sheet was closed. What is left of 1.25 after it can pay the first amount, and only with
  // its change the second.
  for (const to of Object.keys(TO) as To[])
    for (const amount of ["0.2", "0.6"])
      test(`a payment of ${amount} to ${to} waits for a move that runs, and then for its result to be opened`, async ({ page }) => {
        await open(page, to);
        await shielded(page, { used: true });
        const release = await page.evaluateHandle(() => window.__dwFixture!.hold("unshield_to_platform"));
        await openTransfer(page, "shieldedToPlatform");
        await page.getByTestId("transfer-amount").fill("0.5");
        await page.getByTestId("transfer-continue").click();
        await authorize(page, page.getByTestId("shielded-go"));
        await page.keyboard.press("Escape");
        await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
        await send(page, to, amount);
        await waits(page, RUNS);
        await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
        await release.evaluate((go) => go());
        await waits(page, UNSEEN);
        await paid(page, 0.25);
        await page.waitForTimeout(1_000);
        await waits(page, UNSEEN);
        await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
        await page.getByTestId("pay-show-move").click();
        await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToPlatform");
        await page.getByTestId("shielded-done").click();
        await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
        await expect(page.getByTestId("pay-show-move")).toHaveCount(0);
        await found(page);
        await expect(page.getByTestId("pay-amount")).toHaveValue(amount);
        await reviews(page, "Shielded");
      });

  if (!phone)
    for (const how of ["read for the first time", "can't be read"] as const)
      test(`Any balance has no figure while what Shielded adds ${how === "can't be read" ? how : `is ${how}`}`, async ({ page }) => {
        await open(page, "a Dash address");
        const release = await page.evaluateHandle((fails) => {
          const f = window.__dwFixture!;
          if (!fails) return f.hold("shielded_most", undefined, true);
          f.fail("shielded_most", { code: "platform.unavailable", message: "", data: null });
          return () => f.fail("shielded_most", null);
        }, how === "can't be read");
        await shielded(page, { balance: "100000000000" });
        if (how === "can't be read") await page.waitForTimeout(500);
        await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
        await expect(page.getByTestId("pay-from-auto")).toBeVisible();
        const seen = await page.evaluate(async () => {
          const texts = new Set<string>();
          for (const end = performance.now() + 2_000; performance.now() < end; await new Promise(requestAnimationFrame)) texts.add(document.querySelector<HTMLElement>('[data-testid="pay-from-auto-balance"]')?.innerText ?? "");
          return [...texts];
        });
        expect(seen).toEqual([""]);
        await release.evaluate((go) => go());
        await expect(page.getByTestId("pay-from-auto-balance")).toContainText("DASH", { timeout: 15_000 });
      });

  if (!phone)
    test("Any balance has no figure while what Shielded adds is read", async ({ page }) => {
      await open(page, "a Dash address");
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
      const figure = page.getByTestId("pay-from-auto-balance");
      await expect(figure).toBeVisible();
      const whole = await figure.innerText();
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_most", undefined, true));
      await shielded(page, { balance: "100000000000" });
      const seen = await page.evaluate(async () => {
        const texts = new Set<string>();
        for (const end = performance.now() + 1_500; performance.now() < end; await new Promise(requestAnimationFrame)) texts.add(document.querySelector<HTMLElement>('[data-testid="pay-from-auto-balance"]')?.innerText ?? "");
        return [...texts];
      });
      expect(seen.filter((text) => text !== "" && text !== whole)).toEqual([]);
      await release.evaluate((go) => go());
      await expect(figure).toBeVisible();
      await expect(figure).not.toHaveText(whole);
    });

  // A form that chooses its start and takes it back without end keeps the page busy, though nothing on it changes.
  const status = (page: Page, fail: boolean) => page.evaluate((fail) => window.__dwFixture!.fail("shielded_status", fail ? { code: "platform.unavailable", message: "", data: null } : null), fail);
  const row = (page: Page, id: string) => page.getByTestId(id).click();
  for (const state of ["is syncing", "can't be read"] as const)
    for (const what of ["a Platform address", "a contact to accept", "a custom fee", "chosen coins", "a Dash address"] as const)
      test(`${what} while Shielded ${state}: the form comes to rest${what === "a Dash address" ? "" : ", and keeps its balance after"}`, async ({ page }) => {
        await page.addInitScript(() => {
          const w = window as unknown as { __renders: number };
          w.__renders = 0;
          const { postMessage } = MessagePort.prototype;
          MessagePort.prototype.postMessage = function (this: MessagePort, ...args: [unknown]) {
            w.__renders++;
            postMessage.apply(this, args);
          };
        });
        await open(page, what === "a contact to accept" ? "a contact" : "a Dash address");
        const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_status").length);
        const read = await reads();
        await shielded(page, { used: true, ready: false });
        await expect.poll(reads).toBeGreaterThan(read);
        await page.waitForTimeout(300);
        // It fails after a read that found the balance not ready yet: one that was ready would stand.
        if (state === "can't be read") {
          await status(page, true);
          await shielded(page, {});
        }
        await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
        if (what === "a contact to accept") {
          await row(page, phone ? "pay-address" : "pay-contacts");
          await page.getByTestId("pay-picker-row").filter({ hasText: "Grace Hopper" }).first().click();
        } else await page.getByTestId("pay-address").fill(what === "a Platform address" ? PLATFORM : TO["a Dash address"]);
        await page.getByTestId("pay-amount").fill("0.1");
        if (what === "chosen coins" || what === "a custom fee") {
          if (phone) await row(page, "pay-options-fold");
          await row(page, "pay-more-options-toggle");
          if (what === "a custom fee") {
            if (phone) await row(page, "fee-row");
            await page.getByTestId("fee-custom").check();
            await page.getByTestId("fee-rate").fill("0.0001");
            if (phone) await row(page, "fee-done");
          } else {
            if (phone) await row(page, "coin-choice-row");
            await row(page, "coin-choice-selected");
            await page.getByTestId("coin-table").locator("input[type=checkbox]").first().check();
            await row(page, "coins-done");
          }
        }
        if (what === "a Dash address") await waits(page, state === "is syncing" ? SYNCS : UNREAD);
        await page.waitForTimeout(2_000);
        const renders = () => page.evaluate(() => (window as unknown as { __renders: number }).__renders);
        const before = await renders();
        await page.waitForTimeout(2_000);
        expect((await renders()) - before).toBeLessThan(100);

        const from = page.getByTestId("pay-from");
        const balance = await from.getAttribute("data-source");
        if (what !== "a Dash address") expect(balance).toBe(what === "a Platform address" ? "platform" : "core");
        await status(page, false);
        await shielded(page, { ready: true });
        await page.waitForTimeout(1_500);
        await expect(from).toHaveAttribute("data-source", what === "a Dash address" ? "auto" : balance!);
      });

  test("what is still to come is not known: it waits", async ({ page }) => {
    await open(page, "a Dash address");
    await shielded(page, { balance: "0", unseenUnread: true });
    await send(page, "a Dash address", "0.5");
    // Nobody paid anything here: it names no last payment.
    await waits(page, SYNCS);
  });
}
