import { expect, test, type Page } from "./base";
import { MAIN_PHRASE } from "../../src/fixture/vault";
import { seriousAxeViolations } from "../axe";
import { THEMES, sendFromDash } from "../helpers";
import { fromMore, horizontalOverflow, leaveAndReturn, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as SIX, FIXTURE_SHORT_PIN_DIGITS as FOUR, refusedPin } from "./pin";

// A PIN has six digits (the default) or four, or the wallet takes a passphrase: chosen wherever a
// new PIN is typed (first run, restore, the reset, Security). Every pad that asks for the wallet's
// PIN draws its own number of dots, so its last digit submits. `pinDigits=4`: a four-digit wallet.

const world = <T,>(page: Page, read: string) => page.evaluate(`window.__dwFixture.world.${read}`) as Promise<T>;
const pinOfWallet = async (page: Page) => (await world<string>(page, "passphrase")).split(":").at(-1);
const dots = (page: Page, pad: string) => page.getByTestId(`${pad}-dots`).locator(".pin-dot");
const home = (page: Page) => expect(page.getByTestId("page-home")).toBeVisible({ timeout: 15_000 });

async function lock(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
}

async function toSetPin(page: Page, extra = "") {
  await openPhone(page, "no-wallet", "light", `&phoneLock=passcode${extra}`);
  await page.getByTestId("onboarding-create").tap();
  await page.getByTestId("onboarding-pin-keys").waitFor();
}

async function toNewPin(page: Page, extra = "&unlock=pin-nobio", current: string = SIX) {
  await openPhone(page, "funded", "light", extra);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await settle(page);
  await expect(dots(page, "settings-pin")).toHaveCount(current.length);
  await enterPin(page, "settings-pin", current);
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("New PIN");
}

/** Where the parts named by `ids` are. */
const boxes = (page: Page, ids: string[]) =>
  page.evaluate(
    (all) =>
      all.map((id) => {
        const r = document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
        return [id, Math.round(r.top), Math.round(r.height)];
      }),
    ids,
  );

test("first run: six digits, or four by one link that moves nothing and starts the entry over", async ({ page }) => {
  await toSetPin(page);
  await expect(dots(page, "onboarding-pin")).toHaveCount(6);
  const link = page.getByTestId("onboarding-length");
  await expect(link).toHaveText("Use a 4-digit PIN");
  const parts = ["onboarding-pin-dots", "onboarding-pin-status", "onboarding-pin-keys", "onboarding-length", "onboarding-use-passphrase"];
  const before = await boxes(page, parts);
  await enterPin(page, "onboarding-pin", "987");
  await link.tap();
  await expect(dots(page, "onboarding-pin")).toHaveCount(4);
  await expect(page.getByTestId("onboarding-pin-dots")).toHaveAttribute("data-count", "0");
  await expect(page.getByTestId("onboarding-pin-said")).toHaveText("0 of 4 entered");
  await expect(link).toHaveText("Use a 6-digit PIN");
  expect(await boxes(page, parts)).toEqual(before);
  // Back to six from the confirmation: the first entry again, never a mismatch.
  await enterPin(page, "onboarding-pin", FOUR);
  await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
  await link.tap();
  await expect(page.getByRole("heading", { name: "Set a PIN" })).toBeVisible();
  await expect(dots(page, "onboarding-pin")).toHaveCount(6);
  await expect(page.getByTestId("onboarding-pin-status")).toHaveText("");
  await link.tap();
  await enterPin(page, "onboarding-pin", FOUR);
  await enterPin(page, "onboarding-pin", "4321");
  await expect(page.getByTestId("onboarding-pin-status")).toHaveText("Doesn't match");
  await enterPin(page, "onboarding-pin", FOUR);
  await page.getByTestId("onboarding-backup-later").tap();
  await home(page);
  expect(await pinOfWallet(page)).toBe(FOUR);
  await lock(page);
  await expect(dots(page, "lock-pin")).toHaveCount(4);
  await enterPin(page, "lock-pin", FOUR);
  await home(page);
});

test("restore: a four-digit PIN after the phrase", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&phoneLock=passcode");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await page.getByTestId("onboarding-length").tap();
  await enterPin(page, "onboarding-pin", FOUR);
  await enterPin(page, "onboarding-pin", FOUR);
  await expect.poll(() => world<string>(page, "lock.state")).toBe("unlocked");
  expect(await pinOfWallet(page)).toBe(FOUR);
});

test("the reset with the recovery phrase: a four-digit PIN for a six-digit wallet", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await lock(page);
  await expect(dots(page, "lock-pin")).toHaveCount(6);
  await page.getByTestId("lock-forgot").tap();
  await page.locator('[data-testid="forgot-wallet"], [data-testid="forgot-accept"], [data-testid="forgot-phrase-input"]').first().waitFor();
  if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().tap();
  if (await page.getByTestId("forgot-accept").count()) await page.getByTestId("forgot-accept").tap();
  await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
  await page.getByTestId("forgot-continue").tap();
  await page.getByTestId("forgot-pin-length").tap();
  await expect(dots(page, "forgot-pin")).toHaveCount(4);
  await enterPin(page, "forgot-pin", FOUR);
  await enterPin(page, "forgot-pin", FOUR);
  await page.getByTestId("forgot-close").tap();
  await lock(page);
  await expect(dots(page, "lock-pin")).toHaveCount(4);
  await enterPin(page, "lock-pin", FOUR);
  await home(page);
});

for (const theme of THEMES)
  for (const [digits, pin, wrong] of [[6, SIX, "000000"], [4, FOUR, "0000"]] as const)
    test(`lock screen, ${digits} digits, ${theme}: a dot a digit, the last one submits, a wrong PIN says so`, async ({ page }) => {
      await openPhone(page, "funded", theme, `&unlock=pin-nobio&pinDigits=${digits}`);
      await lock(page);
      await expect(dots(page, "lock-pin")).toHaveCount(digits);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await refusedPin(page, "lock-pin", wrong);
      await expect(page.getByTestId("lock-error")).toHaveText("Wrong PIN");
      await enterPin(page, "lock-pin", pin.slice(0, -1));
      expect(await world<string>(page, "lock.state")).toBe("locked");
      await enterPin(page, "lock-pin", pin.slice(-1));
      await home(page);
    });

test("a four-digit wallet's wrong PINs wait as a six-digit one's do", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pinDigits=4&pinFailed=2");
  await lock(page);
  await enterPin(page, "lock-pin", "0000");
  await expect(page.getByTestId("lock-error")).toContainText("Try again in");
  await expect(page.getByTestId("lock-pin-key-1")).toBeDisabled();
});

test("a length the phone could not read at first: the pad has its four dots once it can", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pinDigits=4");
  await page.evaluate(() => Object.assign(window.__dwFixture!.world.phone!, { pinLengthUnread: 6 }));
  await lock(page);
  await expect(dots(page, "lock-pin")).toHaveCount(4, { timeout: 10_000 });
  await enterPin(page, "lock-pin", FOUR);
  await home(page);
});

test("a length the phone could not read once, after many reads that said it: the pad has its four dots again", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pinDigits=4");
  await lock(page);
  await expect(dots(page, "lock-pin")).toHaveCount(4);
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "device_unlock_status").length);
  /** Back in the app: the status is read again. */
  const readAgain = async () => {
    const before = await reads();
    await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
    await expect.poll(reads).toBeGreaterThan(before);
  };
  for (let i = 0; i < 25; i++) await readAgain();
  await page.evaluate(() => {
    const w = window as unknown as { __dots: number[] };
    w.__dots = [];
    const read = () => {
      const n = document.querySelectorAll('[data-testid="lock-pin-dots"] .pin-dot').length;
      if (n && w.__dots.at(-1) !== n) w.__dots.push(n);
    };
    new MutationObserver(read).observe(document.body, { childList: true, subtree: true });
    window.__dwFixture!.world.phone!.pinLengthUnread = 1;
  });
  await readAgain();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __dots: number[] }).__dots)).toEqual([6, 4]);
  await enterPin(page, "lock-pin", FOUR);
  await home(page);
});

for (const digits of [6, 4])
  test(`a ${digits}-digit PIN the phone dropped: the pad takes four digits and says so, and offers a new PIN`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&pinInvalidated=1&pinDigits=${digits}&prompt=cancel`);
    await lock(page);
    await expect(dots(page, "lock-pin")).toHaveCount(4);
    await enterPin(page, "lock-pin", FOUR);
    await expect(page.getByTestId("lock-error")).toHaveText("This phone's security changed, so the PIN no longer opens this wallet.");
    await expect(page.getByTestId("lock-set-new-pin")).toBeVisible();
  });

test("a PIN the phone dropped is set again with four digits; the link reads on the lock screen's blue", async ({ page }) => {
  await openPhone(page, "funded", "light", "&pinInvalidated=1&prompt=cancel");
  await lock(page);
  await enterPin(page, "lock-pin", FOUR);
  await page.getByTestId("lock-set-new-pin").tap();
  const link = page.getByTestId("lock-new-pin-length");
  await expect(link).toBeVisible();
  const colours = await link.evaluate((el) => [getComputedStyle(el).color, getComputedStyle(document.querySelector(".pin-title")!).color]);
  expect(colours[0]).toBe(colours[1]);
  await expect(page.getByTestId("lock-new-pin-use-passphrase")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.setPromptAnswers(["ok"]));
  await link.tap();
  await expect(dots(page, "lock-new-pin")).toHaveCount(4);
  await enterPin(page, "lock-new-pin", FOUR);
  await enterPin(page, "lock-new-pin", FOUR);
  await home(page);
  expect(await pinOfWallet(page)).toBe(FOUR);
});

test("a payment's review: a four-digit wallet's fourth digit sends", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pinDigits=4");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
  await expect(dots(page, "pay-confirm-pin")).toHaveCount(4);
  const sent = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_broadcast").length);
  await enterPin(page, "pay-confirm-pin", "123");
  expect(await sent()).toBe(0);
  await enterPin(page, "pay-confirm-pin", "4");
  await expect.poll(sent, { timeout: 20_000 }).toBe(1);
});

test("Change PIN: the new PIN keeps the length unless the link changes it; nothing moves between the steps", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await settle(page);
  const parts = ["settings-pin-dots", "settings-pin-keys", "settings-pin-sheet"];
  const before = await boxes(page, parts);
  // The current PIN's step offers no other way: the links' room is kept, out of reach.
  await expect(page.getByTestId("settings-pin-length")).toBeHidden();
  await enterPin(page, "settings-pin", SIX);
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("New PIN");
  await expect(dots(page, "settings-pin")).toHaveCount(6);
  await settle(page);
  expect(await boxes(page, parts)).toEqual(before);
  await page.getByTestId("settings-pin-length").tap();
  await expect(dots(page, "settings-pin")).toHaveCount(4);
  await enterPin(page, "settings-pin", FOUR);
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("Confirm PIN");
  expect(await boxes(page, parts)).toEqual(before);
  await enterPin(page, "settings-pin", FOUR);
  await expect(page.getByTestId("settings-pin-sheet")).toHaveCount(0);
  await expect(page.getByText("PIN changed")).toBeVisible();
  // The next one asks for four and offers four; six is a tap away.
  await page.getByTestId("settings-change-pin").tap();
  await expect(dots(page, "settings-pin")).toHaveCount(4);
  await enterPin(page, "settings-pin", FOUR);
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("New PIN");
  await expect(dots(page, "settings-pin")).toHaveCount(4);
  await page.getByTestId("settings-pin-length").tap();
  await enterPin(page, "settings-pin", SIX);
  await enterPin(page, "settings-pin", SIX);
  await expect(page.getByTestId("settings-pin-sheet")).toHaveCount(0);
  expect(await pinOfWallet(page)).toBe(SIX);
});

test("after a change of length the lock screen never draws the old PIN's dots", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  // The locked status of the six-digit PIN has been read once.
  await lock(page);
  await enterPin(page, "lock-pin", SIX);
  await home(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await enterPin(page, "settings-pin", SIX);
  await page.getByTestId("settings-pin-length").tap();
  await enterPin(page, "settings-pin", FOUR);
  await enterPin(page, "settings-pin", FOUR);
  await expect(page.getByTestId("settings-pin-sheet")).toHaveCount(0);
  await page.evaluate(() => {
    const seen = ((window as unknown as { __dots: number[] }).__dots = [] as number[]);
    new MutationObserver(() => {
      const n = document.querySelectorAll('[data-testid="lock-pin-dots"] .pin-dot').length;
      if (n && seen.at(-1) !== n) seen.push(n);
    }).observe(document.body, { childList: true, subtree: true });
  });
  await lock(page);
  await leaveAndReturn(page);
  await expect(dots(page, "lock-pin")).toHaveCount(4);
  expect(await page.evaluate(() => (window as unknown as { __dots: number[] }).__dots)).toEqual([4]);
});

test("Change PIN: a passphrase instead, from the same step", async ({ page }) => {
  await toNewPin(page);
  // After a confirmation that did not match: the form starts clean.
  await enterPin(page, "settings-pin", "246810");
  await enterPin(page, "settings-pin", "246811");
  await expect(page.getByTestId("settings-pin-status")).toHaveText("Doesn't match");
  await page.getByTestId("settings-pin-use-passphrase").tap();
  await expect(page.getByTestId("settings-pin-passphrase-new")).toBeVisible();
  await expect(page.getByTestId("settings-pin-passphrase-error")).toHaveCount(0);
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("Use a passphrase instead");
  await page.getByTestId("settings-pin-passphrase-new").fill("Fixture pass 42!");
  await page.getByTestId("settings-pin-passphrase-repeat").fill("Fixture pass 42!");
  await page.getByTestId("settings-pin-passphrase-submit").tap();
  await expect.poll(() => world<boolean>(page, "phone.pin")).toBe(false);
  await expect(page.getByText("Passphrase set")).toBeVisible();
});

for (const unlock of ["device", "passphrase"] as const)
  test(`a wallet opened by ${unlock === "device" ? "the phone's lock" : "a passphrase"} can set a four-digit PIN`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&unlock=${unlock}`);
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-protection-advanced").tap();
    await page.getByTestId(unlock === "device" ? "settings-set-pin" : "settings-use-pin").tap();
    if (unlock === "passphrase") {
      await page.getByTestId("settings-pin-current-field").fill("demo");
      await page.getByTestId("settings-pin-current-submit").tap();
    }
    await page.getByTestId("settings-pin-length").tap();
    await enterPin(page, "settings-pin", FOUR);
    await enterPin(page, "settings-pin", FOUR);
    await expect.poll(() => world<boolean>(page, "phone.pin")).toBe(true);
    expect(await pinOfWallet(page)).toBe(FOUR);
  });

const SIZES = [
  { width: 375, height: 667 },
  { width: 360, height: 640 },
];
for (const size of SIZES)
  for (const theme of THEMES)
    test(`${size.width} × ${size.height}, text 1.3, ${theme}: the pad, its dots and both links are on screen and apart`, async ({ page }) => {
      await page.setViewportSize(size);
      const onScreen = async (ids: string[]) => {
        await settle(page);
        expect(await horizontalOverflow(page)).toEqual([]);
        let last = 0;
        for (const [id, top, height] of (await boxes(page, ids)) as [string, number, number][]) {
          expect(top, `${id} starts under what is above it`).toBeGreaterThanOrEqual(last - 1);
          last = top + height;
        }
        expect(last).toBeLessThanOrEqual(size.height);
        const links = await page.locator(".pin-step-foot").evaluateAll((all) => all.map((el) => el.getBoundingClientRect()).map((r) => [r.left, r.right, r.height, r.bottom]));
        for (const [left, right, height, bottom] of links) {
          expect(bottom).toBeLessThanOrEqual(size.height);
          expect(left).toBeGreaterThanOrEqual(0);
          expect(right).toBeLessThanOrEqual(size.width);
          expect(height).toBeGreaterThanOrEqual(44);
        }
      };
      await openPhone(page, "no-wallet", theme, "&textScale=1.3&phoneLock=passcode");
      await page.getByTestId("onboarding-create").tap();
      await page.getByTestId("onboarding-pin-keys").waitFor();
      await page.getByTestId("onboarding-length").tap();
      await onScreen(["onboarding-pin-dots", "onboarding-pin-status", "onboarding-pin-keys", "onboarding-length"]);
      await openPhone(page, "funded", theme, "&textScale=1.3&unlock=pin-nobio&pinDigits=4");
      await fromMore(page, "settings-security");
      await page.getByTestId("settings-change-pin").tap();
      await settle(page);
      await enterPin(page, "settings-pin", FOUR);
      await onScreen(["settings-pin-dots", "settings-pin-status", "settings-pin-keys", "settings-pin-length"]);
      await page.getByRole("button", { name: "Close" }).first().tap();
      await lock(page);
      await onScreen(["lock-pin-dots", "lock-pin-keys"]);
    });
