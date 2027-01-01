import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { EARLIER as X, seedEarlier, sendAgain as fill, type EarlierWorld } from "./earlierPayment";
import { ARM_MS } from "../src/components/arm";
import { authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, openPaySection, type Theme } from "./helpers";

// An earlier payment from the Dash wallet to the same person, with no result: what Send asks, what an answer frees, and
// that nothing is sent by it.

/** The wallet with that payment, to mallory's Shielded address; the address. */
async function opened(page: Page, theme: Theme, world: EarlierWorld = {}): Promise<string> {
  await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("toolbar").waitFor();
  const address = await seedEarlier(page, world);
  await fontsReady(page);
  return address;
}

const review = { shielded: "shielded-go", core: "pay-route-go" } as const;
const refusal = { shielded: "shielded-refusal", core: "pay-route-refused" } as const;
const reviewAgain = { shielded: "shielded-review-again", core: "pay-route-review-again" } as const;
const call = { shielded: "shielded_send", core: "shield_payment" } as const;
const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls);
const text = (page: Page) => page.getByTestId("earlier-text");
/** The payments that arrived and that the user is still to be told of. */
const untold = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.untold ?? []);

/** The second open payment is of another amount, so its question can be told from the first one's. */
const otherAmount = (page: Page) =>
  page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.map((p, i) => (i === 1 ? { ...p, duffs: 20_010_000 } : p));
  });
/** What the user said of each open payment, in their order. */
const answers = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.map((p) => p.said?.arrived));

/** Holds two things back until each is let go: what the page's reads say (`reads`), and the moment after which a new
 * question's buttons take a press (`arm`). */
const holdTimers = async (page: Page) => {
  const go = await page.evaluateHandle((armMs) => {
    const real = window.setTimeout;
    const held: Record<"reads" | "arm", (() => void)[] | null> = { reads: [], arm: [] };
    window.setTimeout = ((run: (...rest: unknown[]) => void, ms?: number, ...rest: unknown[]) => {
      const waits = held[ms === armMs ? "arm" : "reads"];
      return waits && (!ms || ms === armMs) ? waits.push(() => run(...rest)) : real(run, ms, ...rest);
    }) as typeof window.setTimeout;
    return (what: "reads" | "arm") => {
      const runs = held[what] ?? [];
      held[what] = null;
      for (const run of runs) run();
    };
  }, ARM_MS);
  return (what: "reads" | "arm") => go.evaluate((go, what) => go(what), what);
};
/** Presses that button of the question on screen as soon as it is on again after an answer. */
const pressesAgain = (page: Page, id: string) =>
  page.evaluate((id) => {
    const button = document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!;
    let off = false;
    new MutationObserver(() => {
      if (button.isConnected && !button.disabled && off) button.click();
      off = button.disabled;
    }).observe(button, { attributes: true, attributeFilter: ["disabled"] });
  }, id);
/** How often an answer reached the engine. */
const answered = async (page: Page) => (await calls(page)).filter((c) => c === "answer_earlier_payment").length;
/** The middle of a button, where a press lands also once another one took its place. */
const middle = async (page: Page, id: string) => {
  const box = (await page.getByTestId(id).boundingBox())!;
  return [box.x + box.width / 2, box.y + box.height / 2] as const;
};

/** What the page is told of its window: shown, or hidden behind others. */
const visible = (page: Page, shown: boolean) =>
  page.evaluate((state) => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => state });
    document.dispatchEvent(new Event("visibilitychange"));
  }, shown ? "visible" : "hidden");
async function unlocked(page: Page) {
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-submit").click();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
}

for (const theme of FUNCTIONAL_THEMES) {
  for (const arrived of [true, false]) {
    test(`a used payment asks above Review, and "${arrived ? "It arrived" : "It didn't arrive"}" frees both balances and sends nothing · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true });
      await fill(page, "shielded", null);
      await expect(text(page)).toHaveText(/^Did @mallory get your earlier payment of 0\.50* tDASH\? The app can't tell, so ask them first\. If they did, paying again pays them twice\.$/);
      await expect(page.getByTestId("pay-continue")).toBeDisabled();
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.getByTestId(arrived ? "earlier-arrived" : "earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
      await expect(page.getByTestId("pay-continue")).toBeFocused();
      const made = await calls(page);
      expect(made.filter((c) => c === "shielded_send" || c === "shield_payment")).toEqual([]);
      // Send kept what was typed.
      await page.getByRole("button", { name: "Clear recipient" }).click();
      // The username last: its sent payment offers a contact request.
      for (const [balance, to] of [["core", address], ["shielded", null]] as const) {
        await page.getByTestId("sidebar-home").click();
        await fill(page, balance, to);
        await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
        await page.getByTestId("pay-continue").click();
        await authorize(page, page.getByTestId(review[balance]));
        await expect.poll(async () => (await calls(page)).includes(call[balance])).toBe(true);
        await page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go").click();
      }
    });
  }

  test(`the address asks the same, in its own words · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme, { used: true });
    await fill(page, "core", address);
    await expect(text(page)).toHaveText(/^Did your earlier payment of 0\.50* tDASH to this address arrive\? The app can't tell, so ask the recipient first\. If it did, paying again pays them twice\.$/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  });

  test(`a look with no answer keeps nothing, and one that finds it arrived needs none · ${theme}`, async ({ page }) => {
    await opened(page, theme, { used: true, look: "unchecked" });
    await fill(page, "shielded", null);
    await page.getByTestId("earlier-not-arrived").click();
    await expect(page.getByTestId("earlier-answer-status")).toHaveText("Couldn't check the earlier payment just now. Try again.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.look = "arrived"; });
    await page.getByTestId("earlier-not-arrived").click();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await expect(page.getByTestId("earlier-shown")).toHaveText(/^Your earlier payment of 0\.50* tDASH arrived\.$/);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields)).toEqual([]);
    // Read here, it is not said once more: going on is enough.
    expect(await untold(page)).toHaveLength(1);
    await page.getByTestId("pay-continue").click();
    await expect.poll(() => untold(page)).toEqual([]);
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-done")).toBeVisible();
  });

  for (const balance of ["shielded", "core"] as const)
    test(`an arrival is said before the next payment to them, also after a lock · ${balance} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, look: "arrived" });
      const to = balance === "core" ? address : null;
      await fill(page, balance, to);
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      await expect(page.getByTestId("lock-screen")).toBeVisible();
      await release.evaluate((go) => go());
      await unlocked(page);
      await page.getByTestId("sidebar-home").click();
      await fill(page, balance, to);
      await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
      await expect(page.getByTestId("earlier-shown")).toHaveCount(0);
      expect(await untold(page)).toHaveLength(1);
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(refusal[balance])).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
      expect(await untold(page)).toHaveLength(1);
      await page.getByTestId(reviewAgain[balance]).click();
      await expect.poll(() => untold(page)).toEqual([]);
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go")).toBeVisible();
      await expect(page.getByTestId(refusal[balance])).toHaveCount(0);
    });

  test(`an arrival after the question is said before the next payment to them · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme, { used: true });
    await fill(page, "core", address);
    await expect(text(page)).toBeVisible();
    await page.getByTestId("sidebar-home").click();
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.look = "meanwhile"; });
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("button", { name: "Clear recipient" }).click();
    await fill(page, "core", address);
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
    await page.getByTestId("pay-route-refused").click();
    await expect.poll(() => untold(page)).toEqual([]);
  });

  test(`an arrival is seen once Send, left meanwhile, shows it · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme, { used: true, look: "arrived" });
    await fill(page, "core", address);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
    await page.getByTestId("earlier-not-arrived").click();
    await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("pay-address-form")).toHaveCount(0);
    await release.evaluate((go) => go());
    await page.waitForTimeout(300);
    expect(await untold(page)).toHaveLength(1);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("earlier-shown").click();
    await expect.poll(() => untold(page)).toEqual([]);
  });

  for (const then of ["a lock", "shown"] as const)
    test(`an arrival drawn in a hidden window is ${then === "a lock" ? "said again after a lock" : "seen once the user goes on with the window shown"} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, look: "arrived" });
      await fill(page, "core", address);
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
      await visible(page, false);
      await release.evaluate((go) => go());
      await expect(page.getByTestId("earlier-shown")).toBeVisible();
      await page.keyboard.press("ArrowDown");
      await page.waitForTimeout(300);
      expect(await untold(page)).toHaveLength(1);
      if (then === "shown") {
        await visible(page, true);
        await page.getByTestId("earlier-shown").click();
        await expect.poll(() => untold(page)).toEqual([]);
        await expect(page.getByTestId("earlier-shown")).toBeVisible();
        return;
      }
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      await expect(page.getByTestId("lock-screen")).toBeVisible();
      await visible(page, true);
      await unlocked(page);
      expect(await untold(page)).toHaveLength(1);
      await page.getByTestId("sidebar-home").click();
      await fill(page, "core", address);
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId("pay-route-go"));
      await expect(page.getByTestId("pay-route-refused")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
      await page.getByTestId("pay-route-refused").click();
      await expect.poll(() => untold(page)).toEqual([]);
    });

  test(`an arrival on screen with nobody there is said again after a lock · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme, { used: true, look: "arrived" });
    await fill(page, "core", address);
    await page.getByTestId("earlier-not-arrived").click();
    await expect(page.getByTestId("earlier-shown")).toBeVisible();
    // A modifier alone is how they leave for another window.
    for (const key of ["Meta", "Alt"]) await page.keyboard.press(key);
    await page.waitForTimeout(300);
    expect(await untold(page)).toHaveLength(1);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await unlocked(page);
    await page.getByTestId("sidebar-home").click();
    await fill(page, "core", address);
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
    // A press by assistive technology is a click alone.
    await page.getByTestId("pay-route-refused").dispatchEvent("click");
    await expect.poll(() => untold(page)).toEqual([]);
  });

  for (const how of ["a mouse", "a key", "assistive technology"] as const)
    test(`an arrival in view is seen as the user goes on with ${how} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, look: "arrived" });
      await fill(page, "core", address);
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-shown")).toBeVisible();
      expect(await untold(page)).toHaveLength(1);
      if (how === "a mouse") await page.getByTestId("pay-amount").click();
      else if (how === "a key") await page.keyboard.press("ArrowDown");
      else await page.getByTestId("pay-continue").dispatchEvent("click");
      await expect.poll(() => untold(page)).toEqual([]);
    });

  test(`an arrival whose "seen" could not be kept is seen with the next press · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme, { used: true, look: "arrived" });
    await fill(page, "core", address);
    await page.getByTestId("earlier-not-arrived").click();
    await expect(page.getByTestId("earlier-shown")).toBeVisible();
    const keeps = (on: boolean) =>
      page.evaluate((on) => {
        const s = window.__dwFixture!.world.pending.shielded!;
        const untold = s.untold;
        Object.defineProperty(s, "untold", on ? { configurable: true, enumerable: true, writable: true, value: untold } : { configurable: true, enumerable: true, get: () => untold, set: () => { throw new Error("not kept"); } });
      }, on);
    await keeps(false);
    await page.keyboard.press("ArrowDown");
    await page.waitForTimeout(200);
    expect(await untold(page)).toHaveLength(1);
    await keeps(true);
    await page.keyboard.press("ArrowDown");
    await expect.poll(() => untold(page)).toEqual([]);
  });

  for (const [layer, style] of [["sheet-leaving", ""], ["toast", "pointer-events:none"]] as const)
    test(`an arrival under a layer that lets presses through is not seen while that is there · ${layer} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, look: "arrived" });
      await fill(page, "core", address);
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-shown")).toBeVisible();
      // As a sheet that closes leaves its copy behind for its way out, or a toast comes up.
      await page.evaluate(([layer, style]) => document.body.append(Object.assign(document.createElement("div"), { className: layer, inert: layer === "sheet-leaving", id: "leaves", style: `position:fixed;inset:0;background:#fff;${style}` })), [layer, style] as const);
      await page.keyboard.press("ArrowDown");
      await page.waitForTimeout(200);
      expect(await untold(page)).toHaveLength(1);
      await page.evaluate(() => document.getElementById("leaves")!.remove());
      await page.keyboard.press("ArrowDown");
      await expect.poll(() => untold(page)).toEqual([]);
    });


  for (const then of ["a lock", "closed"] as const)
    test(`an arrival under a dialog is ${then === "a lock" ? "said again after a lock" : "seen once the user goes on past the dialog"} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, look: "arrived" });
      await fill(page, "core", address);
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
      await page.getByTestId("status-sync").click();
      await page.getByTestId("sync-sheet").waitFor();
      await release.evaluate((go) => go());
      await expect(page.getByTestId("earlier-shown")).toBeAttached();
      await page.keyboard.press("ArrowDown");
      await page.waitForTimeout(300);
      expect(await untold(page)).toHaveLength(1);
      if (then === "closed") {
        await page.keyboard.press("Escape");
        await expect(page.getByTestId("sync-sheet")).toHaveCount(0);
        // The key that closed it was not meant for the text.
        expect(await untold(page)).toHaveLength(1);
        await page.getByTestId("earlier-shown").click();
        await expect.poll(() => untold(page)).toEqual([]);
        return;
      }
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      await expect(page.getByTestId("lock-screen")).toBeVisible();
      await unlocked(page);
      await page.getByTestId("sidebar-home").click();
      await fill(page, "core", address);
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId("pay-route-go"));
      await expect(page.getByTestId("pay-route-refused")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
      await page.getByTestId("pay-route-refused").click();
      await expect.poll(() => untold(page)).toEqual([]);
    });

  for (const balance of ["shielded", "core"] as const)
    test(`a refusal drawn in a hidden window is seen once the user goes on with it shown · ${balance} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, said: { arrived: false, at: 1 }, look: "arrived" });
      await fill(page, balance, address);
      await page.getByTestId("pay-continue").click();
      const release = await page.evaluateHandle((c) => window.__dwFixture!.hold(c), call[balance]);
      await authorize(page, page.getByTestId(review[balance]));
      await expect.poll(async () => (await calls(page)).includes(call[balance])).toBe(true);
      await visible(page, false);
      await release.evaluate((go) => go());
      await expect(page.getByTestId(refusal[balance])).toBeVisible();
      await page.waitForTimeout(300);
      expect(await untold(page)).toHaveLength(1);
      await visible(page, true);
      await page.getByTestId(refusal[balance]).click();
      await expect.poll(() => untold(page)).toEqual([]);
    });

  test(`two used payments are asked about one after the other · ${theme}`, async ({ page }) => {
    await opened(page, theme, { used: true, more: 1 });
    await otherAmount(page);
    await fill(page, "shielded", null);
    await expect(text(page)).toContainText(/earlier payment of 0\.50* tDASH/);
    await page.getByTestId("earlier-arrived").click();
    // Busy until the next question is there.
    await expect(text(page)).toContainText(/earlier payment of 0\.20* tDASH/);
    expect(await answers(page)).toEqual([true, undefined]);
    await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
    await expect(page.getByTestId("earlier-arrived")).toBeFocused();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    expect(await answers(page)).toEqual([true, true]);
    await expect(page.getByTestId("pay-continue")).toBeFocused();
  });

  for (const again of ["earlier-arrived", "earlier-not-arrived"] as const)
    test(`the buttons wait until the next question is there · ${again} · ${theme}`, async ({ page }) => {
      await opened(page, theme, { used: true, more: 1 });
      await otherAmount(page);
      await fill(page, "shielded", null);
      await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
      // The next look starts late, and ends once it is let go.
      const go = await holdTimers(page);
      const look = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments"));
      await pressesAgain(page, again);
      await page.getByTestId("earlier-arrived").click();
      await expect.poll(() => answered(page)).toBe(1);
      await page.waitForTimeout(300);
      await page.keyboard.press("Enter");
      expect(await answered(page)).toBe(1);
      await expect(page.getByTestId("earlier-answer-status")).toHaveText("Checking your earlier payment…");
      await go("reads");
      await page.waitForTimeout(300);
      expect(await answered(page)).toBe(1);
      await look.evaluate((go) => go());
      await expect(text(page)).toContainText(/earlier payment of 0\.20* tDASH/);
      expect(await answers(page)).toEqual([true, undefined]);
    });

  test(`an answer ends the question also where the wallet changed meanwhile · ${theme}`, async ({ page }) => {
    await opened(page, theme, { used: true, look: "arrived" });
    await fill(page, "shielded", null);
    await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
    const looks = async () => (await calls(page)).filter((c) => c === "earlier_payments").length;
    const before = await looks();
    const go = await page.evaluateHandle(() => {
      const f = window.__dwFixture!;
      const held = { answer: f.hold("answer_earlier_payment"), look: f.hold("earlier_payments", undefined, true) };
      return (what: "answer" | "look") => held[what]();
    });
    await page.getByTestId("earlier-arrived").click();
    await expect.poll(() => answered(page)).toBe(1);
    // The payment left the wallet's status, and a look for that began before the answer is back.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await expect.poll(looks).toBe(before + 1);
    await go.evaluate((go) => go("answer"));
    await expect.poll(looks).toBe(before + 2);
    await go.evaluate((go) => go("look"));
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await expect(page.getByTestId("earlier-shown")).toHaveText(/^Your earlier payment of 0\.50* tDASH arrived\.$/);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  for (const by of ["mouse", "key", "assistive technology"] as const)
    test(`a new question has the focus, and takes its answer after a moment · ${by} · ${theme}`, async ({ page }) => {
      await opened(page, theme, { used: true, more: 1 });
      await otherAmount(page);
      await fill(page, "shielded", null);
      await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
      const go = await holdTimers(page);
      await go("reads");
      const at = await middle(page, "earlier-arrived");
      const press = () => (by === "mouse" ? page.mouse.click(...at) : by === "key" ? page.keyboard.press("Enter") : page.getByTestId("earlier-arrived").evaluate((b: HTMLElement) => b.click()));
      await page.getByTestId("earlier-arrived").click();
      await expect(text(page)).toContainText(/earlier payment of 0\.20* tDASH/);
      const button = page.getByTestId("earlier-arrived");
      await expect(button).toBeFocused();
      await press();
      await expect(text(page)).toContainText(/earlier payment of 0\.20* tDASH/);
      await expect(page.getByTestId("earlier-answer-status")).toBeEmpty();
      expect(await answered(page)).toBe(1);
      await go("arm");
      await expect(button).toBeEnabled();
      // The same press counts now, without a new focus.
      await expect(button).toBeFocused();
      await press();
      await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
      expect(await answers(page)).toEqual([true, true]);
      expect(await answered(page)).toBe(2);
    });

  for (const [ending, more] of [["the next question", 1], ["no further question", 0], ["a look that fails", 1]] as const) {
    test(`an answered question takes no second answer while the next one is looked for: ${ending} · ${theme}`, async ({ page }) => {
      await opened(page, theme, { used: true, more });
      await fill(page, "shielded", null);
      await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
      const looks = async () => (await calls(page)).filter((c) => c === "earlier_payments").length;
      const before = await looks();
      await page.evaluate((fails) => {
        (window as unknown as { go: () => void }).go = window.__dwFixture!.hold("earlier_payments", undefined, true);
        if (fails) window.__dwFixture!.fail("earlier_payments", "none");
      }, ending === "a look that fails");
      await page.getByTestId("earlier-not-arrived").click();
      await expect.poll(looks).toBeGreaterThan(before);
      const waits = async () => {
        // The look runs, and nothing else is left to wait for.
        await page.waitForTimeout(500);
        for (const id of ["earlier-arrived", "earlier-not-arrived", "pay-continue"]) await expect(page.getByTestId(id)).toBeDisabled();
        await expect(page.getByTestId("earlier-answer-status")).toHaveText("Checking your earlier payment…");
      };
      await waits();
      await page.evaluate(() => (window as unknown as { go: () => void }).go());
      if (ending === "no further question") {
        await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
        await expect(page.getByTestId("pay-continue")).toBeEnabled();
        await expect(page.getByTestId("pay-continue")).toBeFocused();
      } else {
        if (ending === "a look that fails") {
          await expect(text(page)).toHaveText("Couldn't check the earlier payment just now. Try again.");
          await expect(page.getByTestId("pay-continue")).toBeDisabled();
          await expect(page.getByTestId("earlier-again")).toBeFocused();
          await page.evaluate(() => {
            window.__dwFixture!.fail("earlier_payments", null);
            (window as unknown as { go: () => void }).go = window.__dwFixture!.hold("earlier_payments", undefined, true);
          });
          await page.keyboard.press("Enter");
          await waits();
          await page.evaluate(() => (window as unknown as { go: () => void }).go());
        }
        await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
        await expect(page.getByTestId("earlier-arrived")).toBeFocused();
        await expect(page.getByTestId("pay-continue")).toBeDisabled();
      }
      const said = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.map((p) => p.said?.arrived));
      expect(said).toEqual([false, ...Array(more).fill(undefined)]);
    });
  }

  for (const look of [undefined, "arrived"] as const)
    test(`an answer about a payment the wallet has no record of ends its question${look ? ", as its arrival does" : ""} · ${theme}`, async ({ page }) => {
      await opened(page, theme, { used: true, unlisted: true, look });
      await fill(page, "shielded", null);
      await expect(text(page)).toHaveText("Did @mallory get your earlier payment? The app can't tell, so ask them first. If they did, paying again pays them twice.");
      await expect(page.getByTestId("pay-continue")).toBeDisabled();
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
      if (look) await expect(page.getByTestId("earlier-shown")).toHaveText("Your earlier payment arrived.");
      else await expect(page.getByTestId("earlier-shown")).toHaveCount(0);
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      await expect(page.getByTestId("pay-continue")).toBeFocused();
    });

  test(`a look that fails twice after an answer keeps "Try again" in reach of the keyboard · ${theme}`, async ({ page }) => {
    await opened(page, theme, { used: true, unlisted: true });
    await fill(page, "shielded", null);
    await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
    await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "none"));
    await page.getByTestId("earlier-arrived").click();
    const looks = async () => (await calls(page)).filter((c) => c === "earlier_payments").length;
    for (let i = 0; i < 2; i++) {
      await expect(text(page)).toHaveText("Couldn't check the earlier payment just now. Try again.");
      await expect(page.getByTestId("earlier-again")).toBeFocused();
      const before = await looks();
      if (i === 1) await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", null));
      await page.keyboard.press("Enter");
      await expect.poll(looks).toBeGreaterThan(before);
    }
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeFocused();
  });

  test(`a payment to a username's former address warns, and offers no Finish · ${theme}`, async ({ page }) => {
    await opened(page, theme, { moved: true });
    await fill(page, "shielded", null);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("earlier-warning-text")).toHaveText(/^Your earlier payment of 0\.50* tDASH to @mallory may still go through\. If you pay again, they could get both\.$/);
    await expect(page.getByRole("button", { name: "Finish payment" })).toHaveCount(0);
    expect(await calls(page)).not.toContain("resume_shield");
  });

  test(`what a look said of one payment is never said of another · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme, { used: true, look: "unchecked" });
    await fill(page, "shielded", null);
    await page.getByTestId("earlier-arrived").click();
    await expect(page.getByTestId("earlier-answer-status")).toHaveText("Couldn't check the earlier payment just now. Try again.");
    // The same payment, asked about for its address: a question of its own.
    await page.getByRole("button", { name: "Clear recipient" }).click();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await page.getByRole("combobox", { name: "Send to" }).fill(address);
    await expect(text(page)).toContainText("to this address arrive?");
    await expect(page.getByTestId("earlier-answer-status")).toBeEmpty();
    await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
    // It takes no focus from the field, so nothing typed can answer it.
    await expect(page.getByTestId("earlier-arrived")).not.toBeFocused();
  });

  test(`an unused payment warns after Review and goes on only with Send anyway · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme);
    for (const balance of ["shielded", "core"] as const) {
      await page.getByTestId("sidebar-home").click();
      await fill(page, balance, address);
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      const quoted = (await calls(page)).filter((c) => c === "shielded_send_quote").length;
      await page.getByTestId("pay-continue").click();
      const warning = page.getByTestId("earlier-warning");
      await expect(warning).toContainText("An earlier payment may still go through");
      await expect(page.getByTestId("earlier-warning-text")).toHaveText(/^Your earlier payment of 0\.50* tDASH to this address may still go through\. If you pay again, the recipient could get both\.$/);
      // The way back is what the keyboard is on: neither Enter nor Escape sends.
      for (const key of ["Enter", "Escape"]) {
        await expect(page.getByTestId("earlier-back")).toBeFocused();
        await page.keyboard.press(key);
        await expect(warning).toHaveCount(0);
        expect(await calls(page)).not.toContain(call[balance]);
        await page.getByTestId("pay-continue").click();
      }
      await page.getByTestId("earlier-back").click();
      await expect(warning).toHaveCount(0);
      expect(await calls(page)).not.toContain(call[balance]);
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("earlier-go").click();
      await expect(page.getByTestId(review[balance])).toBeEnabled();
      expect((await calls(page)).filter((c) => c === "shielded_send_quote").length, "the review shows the form's quote").toBe(quoted);
      await authorize(page, page.getByTestId(review[balance]));
      await expect.poll(async () => (await calls(page)).includes(call[balance])).toBe(true);
      await page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go").click();
    }
  });

  for (const then of ["Back", "nothing"] as const)
    test(`an arrival after the warning and ${then === "Back" ? "Back is said" : "one that was never shown stops nothing"} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme);
      await fill(page, "core", address);
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      if (then === "Back") {
        // The first note fails: the warning shows all the same, with no error, and the next one notes it again.
        await page.evaluate(() => Object.defineProperty(window.__dwFixture!.world.pending.shielded!, "warned", { configurable: true, get: () => [], set: () => { throw new Error("not noted"); } }));
        for (let i = 0; i < 2; i++) {
          await page.getByTestId("pay-continue").click();
          await expect(page.getByTestId("earlier-warning-text")).toBeVisible();
          await expect(page.getByRole("alert")).toHaveCount(0);
          await page.getByTestId("earlier-back").click();
          await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
          if (i === 0) await page.evaluate(() => { delete window.__dwFixture!.world.pending.shielded!.warned; });
        }
      }
      expect((await calls(page)).filter((c) => c === "earlier_warned")).toHaveLength(then === "Back" ? 2 : 0);
      await page.getByTestId("sidebar-home").click();
      await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.look = "meanwhile"; });
      await page.getByTestId("sidebar-pay").click();
      await page.getByRole("button", { name: "Clear recipient" }).click();
      await fill(page, "core", address);
      await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId("pay-route-go"));
      if (then === "Back") {
        await expect(page.getByTestId("pay-route-refused")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
        await page.getByTestId("pay-route-review-again").click();
        await expect.poll(() => untold(page)).toEqual([]);
        await authorize(page, page.getByTestId("pay-route-go"));
      }
      await expect(page.getByTestId("pay-route-refused")).toHaveCount(0);
      await expect.poll(async () => (await calls(page)).includes("shield_payment")).toBe(true);
    });

  test(`a username waits for Finish, and Finish frees it · ${theme}`, async ({ page }) => {
    await opened(page, theme);
    await fill(page, "shielded", null);
    await expect(text(page)).toHaveText(/^Your earlier payment of 0\.50* tDASH to @mallory may still go through\. Finish it before you pay them again\.$/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await authorize(page, page.getByTestId("earlier-finish"));
    await page.getByTestId("shielded-done").click();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    expect(await calls(page)).toContain("resume_shield");
  });

  test(`a username paid since is warned of, with no Finish; several are named at once · ${theme}`, async ({ page }) => {
    await opened(page, theme, { as: "warn", more: 2 });
    await fill(page, "shielded", null);
    await expect(page.getByTestId("earlier-finish")).toHaveCount(0);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("earlier-warning-text")).toHaveText("Your 3 earlier payments to @mallory may still go through. If you pay again, they could get all of them.");
  });

  for (const balance of ["core", "shielded"] as const)
    test(`of several it warned of, one that arrived is told before the next payment · ${balance} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { as: "warn", more: 2 });
      const to = balance === "core" ? address : null;
      await fill(page, balance, to);
      await page.getByTestId("pay-continue").click();
      await expect(page.getByTestId("earlier-warning-text")).toContainText("Your 3 earlier payments");
      const open = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.map((p) => p.txid));
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.warned)).toEqual(open);
      await page.getByTestId("earlier-back").click();
      await page.getByTestId("sidebar-home").click();
      // The last of them arrives: the next look takes the first in the list.
      await page.evaluate(() => {
        const s = window.__dwFixture!.world.pending.shielded!;
        s.pendingShields = [...s.pendingShields].reverse();
        s.look = "meanwhile";
      });
      await page.getByTestId("sidebar-pay").click();
      await page.getByRole("button", { name: "Clear recipient" }).click();
      await fill(page, balance, to);
      await page.getByTestId("pay-continue").click();
      await expect(page.getByTestId("earlier-warning-text")).toContainText("Your 2 earlier payments");
      await page.getByTestId("earlier-go").click();
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(refusal[balance])).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
      expect((await untold(page)).map((p) => p.txid)).toEqual([open[2]]);
      await page.getByTestId(reviewAgain[balance]).click();
      await expect.poll(() => untold(page)).toEqual([]);
      await page.getByTestId("earlier-go").click();
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(refusal[balance])).toHaveCount(0);
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.length)).toBe(2);
      await expect.poll(async () => (await calls(page)).filter((c) => c === call[balance]).length).toBe(2);
    });

  test(`a wallet still syncing, and a look with no answer, say what they wait for · ${theme}`, async ({ page }) => {
    await opened(page, theme, { as: "syncing" });
    await fill(page, "shielded", null);
    await expect(text(page)).toHaveText("The wallet is still syncing, so it can't check your earlier payment to @mallory yet. Try again once it has finished.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    // While it looks again it says so, and takes no second press.
    const release = await page.evaluateHandle((x) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.earlier = { [x]: "unchecked" };
      return f.hold("earlier_payments");
    }, X);
    const before = (await calls(page)).filter((c) => c === "earlier_payments").length;
    await page.getByTestId("earlier-again").click();
    await expect(text(page)).toHaveText("Checking your earlier payment…");
    await expect(page.getByTestId("earlier-again")).toBeDisabled();
    await release.evaluate((go) => go());
    await expect(text(page)).toHaveText("Couldn't check the earlier payment just now. Try again.");
    expect((await calls(page)).filter((c) => c === "earlier_payments").length).toBe(before + 1);
    await page.evaluate((x) => { window.__dwFixture!.world.pending.shielded!.earlier = { [x]: "warn" }; }, X);
    await page.getByTestId("earlier-again").click();
    await expect(page.getByTestId("earlier-payment")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  for (const balance of ["shielded", "core"] as const) {
    test(`a payment refused for one more that may go through is reviewed again, with a warning of both · ${balance} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme);
      await fill(page, balance, address);
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("earlier-go").click();
      // Found only by the engine's own look.
      await page.evaluate(() => {
        const s = window.__dwFixture!.world.pending.shielded!;
        s.pendingShields = [...s.pendingShields, { ...s.pendingShields[0], txid: "ab".repeat(32) }];
      });
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(refusal[balance])).toContainText("An earlier payment may still go through. Review this payment again before sending.");
      await page.getByTestId(reviewAgain[balance]).click();
      await expect(page.getByTestId("earlier-warning-text")).toHaveText("Your 2 earlier payments to this address may still go through. If you pay again, the recipient could get all of them.");
      await page.getByTestId("earlier-go").click();
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go")).toBeVisible();
      await expect(page.getByTestId(refusal[balance])).toHaveCount(0);
    });

    test(`a payment refused for one whose Dash was used meanwhile comes back to the question · ${balance} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme);
      await fill(page, balance, address);
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("earlier-go").click();
      await page.evaluate(() => {
        const s = window.__dwFixture!.world.pending.shielded!;
        s.pendingShields = s.pendingShields.map((p) => ({ ...p, used: true }));
      });
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(refusal[balance])).toContainText("The app can't tell if an earlier payment arrived. Review this payment again before sending.");
      await page.getByTestId(reviewAgain[balance]).click();
      await expect(text(page)).toContainText("Did your earlier payment of");
      await expect(page.getByTestId("earlier-arrived")).toBeFocused();
      await expect(page.getByTestId("pay-continue")).toBeDisabled();
      await page.getByTestId("earlier-not-arrived").click();
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go")).toBeVisible();
      await expect(page.getByTestId(refusal[balance])).toHaveCount(0);
    });
  }

  for (const change of ["recipient", "amount", "memo", "page"] as const)
    test(`the way back to a review ends when the ${change} changes meanwhile · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme);
      await fill(page, "shielded", address);
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("earlier-go").click();
      await page.evaluate(() => {
        const s = window.__dwFixture!.world.pending.shielded!;
        s.pendingShields = [...s.pendingShields, { ...s.pendingShields[0], txid: "ab".repeat(32) }];
      });
      await authorize(page, page.getByTestId("shielded-go"));
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
      await page.getByTestId("shielded-review-again").click();
      await expect(page.getByTestId("earlier-payment")).toHaveText("Checking your earlier payment…");
      await expect(page.getByTestId("pay-continue")).toBeDisabled();
      if (change === "recipient") {
        await page.getByRole("button", { name: "Clear recipient" }).click();
        await page.getByRole("combobox", { name: "Send to" }).fill(address);
      } else if (change === "amount") await page.getByTestId("pay-amount").fill("0.015");
      else if (change === "memo") await page.getByTestId("pay-shielded-memo").fill("Lunch");
      else await page.getByTestId("sidebar-home").click();
      await release.evaluate((go) => go());
      if (change === "page") {
        await page.waitForTimeout(300);
        await expect(page.getByRole("dialog")).toHaveCount(0);
        await page.getByTestId("sidebar-pay").click();
      }
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      await page.waitForTimeout(300);
      await expect(page.getByRole("dialog")).toHaveCount(0);
    });

  test(`the way back to a review ends when other coins are chosen meanwhile · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme);
    const coin = (n: number) => page.getByTestId("coin-table").locator("tbody tr").nth(n).locator("input");
    await page.getByTestId("sidebar-pay").click();
    await openPaySection(page, "pay-more-options");
    await page.getByTestId("coin-choice-selected").check();
    await coin(0).check();
    await page.getByTestId("coins-done").click();
    await fill(page, "core", address);
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("earlier-go").click();
    await page.evaluate(() => {
      const s = window.__dwFixture!.world.pending.shielded!;
      s.pendingShields = [...s.pendingShields, { ...s.pendingShields[0], txid: "ab".repeat(32) }];
    });
    await authorize(page, page.getByTestId("pay-route-go"));
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
    await page.getByTestId("pay-route-review-again").click();
    await expect(page.getByTestId("earlier-payment")).toHaveText("Checking your earlier payment…");
    await page.getByTestId("pay-route-coins").getByTestId("coin-choose").click();
    await coin(1).check();
    await page.getByTestId("coins-done").click();
    await release.evaluate((go) => go());
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.waitForTimeout(300);
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });

  test(`one the user was warned of arrived meanwhile: the next payment is refused until that was seen · ${theme}`, async ({ page }) => {
    const address = await opened(page, theme);
    await fill(page, "shielded", address);
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("earlier-go").click();
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.look = "arrived"; });
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-refusal")).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
    expect(await calls(page)).toContain("shielded_send");
    await page.getByTestId("shielded-review-again").click();
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-done")).toBeVisible();
  });

  test(`the next question takes no focus from a field in use · ${theme}`, async ({ page }) => {
    await opened(page, theme, { used: true, more: 1 });
    await page.evaluate(() => {
      const s = window.__dwFixture!.world.pending.shielded!;
      s.pendingShields = s.pendingShields.map((p, i) => (i === 1 ? { ...p, duffs: 20_010_000 } : p));
    });
    await fill(page, "shielded", null);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("answer_earlier_payment"));
    await page.getByTestId("earlier-arrived").click();
    await page.getByTestId("pay-amount").focus();
    await release.evaluate((go) => go());
    await expect(text(page)).toContainText(/earlier payment of 0\.20* tDASH/);
    await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
    await expect(page.getByTestId("pay-amount")).toBeFocused();
  });

  for (const balance of ["shielded", "core"] as const)
    test(`it arrived after all: the next payment is refused until that was seen · ${balance} · ${theme}`, async ({ page }) => {
      const address = await opened(page, theme, { used: true, said: { arrived: false, at: 1 }, look: "arrived" });
      await fill(page, balance, address);
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(refusal[balance])).toHaveText(/Your earlier payment arrived after all, so this one wasn't sent\./);
      // What was typed stays, and the same payment goes now.
      await page.getByTestId(reviewAgain[balance]).click();
      await expect.poll(() => untold(page)).toEqual([]);
      await authorize(page, page.getByTestId(review[balance]));
      await expect(page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go")).toBeVisible();
      await expect(page.getByTestId(refusal[balance])).toHaveCount(0);
    });
}

test.describe("a payment that isn't confirmed, in its details and the transfers", () => {
  for (const again of ["earlier-arrived", "earlier-not-arrived"] as const)
    test(`in its details the buttons wait until the answer is there · ${again}`, async ({ page }) => {
      await page.goto(fixtureUrl("shielded-payment-unconfirmed", "light"));
      await page.locator(`[data-txid="${X}"]`).first().click();
      await expect(page.getByTestId("earlier-arrived")).toBeEnabled();
      const go = await holdTimers(page);
      await pressesAgain(page, again);
      await page.getByTestId("earlier-arrived").click();
      await expect.poll(() => answered(page)).toBe(1);
      await page.waitForTimeout(300);
      expect(await answered(page)).toBe(1);
      await go("reads");
      await go("arm");
      await expect(page.getByTestId("tx-detail-said")).toContainText("You said it arrived.");
      await expect(page.getByTestId("earlier-change")).toBeFocused();
    });

  for (const look of [undefined, "arrived"] as const)
    test(`in its details an answer is never asked for again while the Shielded status takes long · ${look ?? "kept"}`, async ({ page }) => {
      await page.goto(fixtureUrl("shielded-payment-unconfirmed", "light"));
      await page.locator(`[data-txid="${X}"]`).first().click();
      await expect(page.getByTestId("earlier-not-arrived")).toBeEnabled();
      await page.evaluate((look) => {
        const f = window.__dwFixture!;
        f.world.pending.shielded!.look = look;
        f.hold("shielded_status", undefined, true);
      }, look);
      await pressesAgain(page, "earlier-not-arrived");
      await page.getByTestId("earlier-not-arrived").click();
      // Longer than an answer waits for the status.
      await page.waitForTimeout(3_500);
      expect(await answered(page)).toBe(1);
      if (look) await expect(page.getByTestId("earlier-answer-status")).toHaveText("Checking your earlier payment…");
      else await expect(page.getByTestId("tx-detail-said")).toContainText("You said it didn't arrive.");
    });

  for (const used of [true, false])
    test(`one whose recipient isn't known asks in its details too, and says only what is proved · ${used ? "used" : "not used"}`, async ({ page }) => {
      await page.goto(fixtureUrl("shielded-payment-unconfirmed", "light"));
      await expect(page.getByTestId("pending-unconfirmed")).toHaveCount(2);
      await page.evaluate(({ x, used }) => {
        const f = window.__dwFixture!;
        const s = f.world.pending.shielded!;
        s.pendingShields = s.pendingShields.filter((p) => p.txid === x).map(({ recipient: _r, recipientUser: _u, paymentPlan: _p, ...p }) => ({ ...p, used, consumptionUnknown: true, recipientUnavailable: true }));
        f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
      }, { x: X, used });
      const advice = page.getByText("The Dash was used");
      await expect(page.getByTestId("pending-unconfirmed")).toHaveCount(used ? 1 : 0);
      await expect(advice).toHaveCount(used ? 1 : 0);
      await page.getByTestId("breakdown-shielded").click();
      // Home says so of one that is still open, the transfers of one whose Dash was used.
      await expect((used ? page.getByTestId("pending-row") : page.getByRole("main")).getByText("This payment is paused until the wallet can verify its recipient.")).toHaveCount(1);
      await expect(page.getByTestId("pending-row").filter({ hasText: "The Dash was used" })).toHaveCount(used ? 1 : 0);
      await page.keyboard.press("Escape");
      await page.locator(`[data-txid="${X}"]`).first().click();
      const details = page.getByTestId("tx-detail-unconfirmed");
      await expect(details).toContainText("Did your earlier payment of");
      await expect(details).toContainText("to this address arrive? The app can't tell, so ask the recipient first. If it did, paying again pays them twice.");
      const status = page.getByTestId("tx-detail-status");
      if (used) await expect(status).toHaveText("Not confirmed");
      else await expect(status).not.toHaveText("Not confirmed");
      await expect(page.getByTestId("earlier-arrived")).toHaveCount(used ? 1 : 0);
      await page.getByTestId("earlier-not-arrived").click();
      await expect(page.getByTestId("tx-detail-said")).toContainText("You said it didn't arrive.");
      await expect(page.getByTestId("earlier-change")).toHaveCount(used ? 1 : 0);
      await expect(page.getByTestId(used ? "earlier-change" : "tx-detail-said")).toBeFocused();
      await expect(page.getByTestId("tx-detail-sheet").or(page.getByRole("dialog")).filter({ hasText: "The Dash was used" })).toHaveCount(0);
    });

  test("asks in its details, keeps the answer there, and lets the user change it", async ({ page }) => {
    await page.goto(fixtureUrl("shielded-payment-unconfirmed", "light"));
    const lines = page.getByTestId("pending-unconfirmed");
    await expect(lines).toHaveCount(2);
    await page.locator(`[data-txid="${X}"]`).first().click();
    await expect(page.getByTestId("tx-detail-status")).toHaveText("Not confirmed");
    await expect(page.getByTestId("tx-detail-unconfirmed")).toContainText("Did @bob get your earlier payment of");
    await page.getByTestId("earlier-not-arrived").click();
    await expect(page.getByTestId("tx-detail-said")).toContainText("You said it didn't arrive.");
    await expect(page.getByTestId("tx-detail-status")).toHaveText("Not confirmed");
    await page.getByTestId("earlier-change").click();
    await expect(page.getByTestId("earlier-arrived")).toBeFocused();
    await page.getByTestId("earlier-arrived").click();
    await expect(page.getByTestId("tx-detail-said")).toContainText("You said it arrived.");
    // The keyboard stays on what took the pressed button's place, so Escape still closes the sheet.
    await expect(page.getByTestId("earlier-change")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(lines).toHaveCount(1);
    await page.getByTestId("breakdown-shielded").click();
    const rows = page.getByTestId("pending-row");
    await expect(rows).toHaveCount(1);
    await expect(rows).toContainText("before asking the recipient if it arrived");
  });
});
