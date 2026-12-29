import { expect, test, type Page } from "./base";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { FIXTURE_PIN } from "../../src/fixture/phone";
import { MAIN_PHRASE } from "../../src/fixture/vault";
import { seriousAxeViolations, settleAnimations } from "../axe";
import { fromMore, horizontalOverflow, openPhone } from "./phone";
import { enterPin } from "./pin";

// A phone that can't keep an app PIN (no secure hardware, as the Android emulator: `pin=noHardware`)
// is never shown the PIN pad: first run goes straight to the passphrase and says why in one line,
// with or without a screen lock. And every PIN step's Advanced does the same thing: a sheet.

const UNSUPPORTED = "This phone can't protect the wallet with its lock. Choose a passphrase.";

for (const lock of ["none", "biometric"] as const)
  test(`no secure hardware, ${lock === "none" ? "no" : "a"} screen lock: first run asks for a passphrase at once, with no PIN pad`, async ({ page }) => {
    await openPhone(page, "no-wallet", "light", `&pin=noHardware&phoneLock=${lock}`);
    await page.getByTestId("onboarding-create").tap();
    await page.getByTestId("onboarding-choosePassphrase").waitFor();
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    await expect(page.getByTestId("onboarding-device-no-lock")).toHaveText(UNSUPPORTED);
    await expect(page.getByTestId("onboarding-pin")).toHaveCount(0);
    await expect(page.getByTestId("onboarding-use-pin")).toHaveCount(0);
    await expect(page.getByTestId("onboarding-device-lock")).toHaveCount(0);
  });

test("no secure hardware: restore asks for a passphrase at once, with no PIN pad", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&pin=noHardware&phoneLock=none");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
  await expect(page.getByTestId("onboarding-device-no-lock")).toHaveText(UNSUPPORTED);
  await expect(page.getByTestId("onboarding-pin")).toHaveCount(0);
  await expect(page.getByTestId("onboarding-device-lock")).toHaveCount(0);
});

test("no secure hardware: the reset with the recovery phrase sets a passphrase, with no PIN pad and no phone lock", async ({ page }) => {
  await resetWithThePhrase(page, "&pin=noHardware");
  await expect(page.getByTestId("forgot-new-new")).toBeVisible();
  await expect(page.getByTestId("forgot-pin-keys")).toHaveCount(0);
  await expect(page.getByTestId("forgot-pin-use-passphrase")).toHaveCount(0);
  await expect(page.getByTestId("forgot-device-lock")).toHaveCount(0);
});

test("no secure hardware: Security offers a passphrase wallet no move to a PIN, and a PIN wallet keeps Change PIN", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase&pin=noHardware");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-change-passphrase")).toBeVisible();
  await expect(page.getByTestId("settings-protection-advanced")).toHaveCount(0);
  await expect(page.getByTestId("settings-use-pin")).toHaveCount(0);

  await openPhone(page, "funded", "light", "&unlock=pin-nobio&pin=noHardware");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-change-pin")).toBeVisible();
});

test("no secure hardware at 360 wide and text at 130%: the step's line and form fit, and nothing moves once it shows", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "no-wallet", "light", "&pin=noHardware&phoneLock=none&textScale=1.3", "android");
  await page.getByTestId("onboarding-create").tap();
  const line = page.getByTestId("onboarding-device-no-lock");
  await line.waitFor();
  const at = async () => [await line.boundingBox(), await page.getByTestId("onboarding-passphrase-new").boundingBox()];
  const first = await at();
  await page.waitForTimeout(1_000);
  expect(await at()).toEqual(first);
  expect(await horizontalOverflow(page)).toEqual([]);
});

/** The step's way to a passphrase is one quiet link, the same each time, straight to the passphrase. */
async function passphraseIsTheLink(page: Page, prefix: "onboarding" | "forgot-pin", newPassphrase: string) {
  const link = page.getByTestId(`${prefix}-use-passphrase`);
  await expect(link).toHaveText("Use a passphrase");
  await expect(page.getByTestId(newPassphrase)).toHaveCount(0);
  await link.tap();
  await expect(page.getByTestId(newPassphrase)).toBeVisible();
}

/** What a screen reader can reach, as `role "name"` lines. Chromium: the browser's own accessibility
 * tree, whose `inert` and `aria-hidden` content is ignored (Playwright's aria snapshot keeps it).
 * WebKit: the same rule read from the page. */
async function reachable(page: Page): Promise<string[]> {
  if (test.info().project.name.includes("chromium")) {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Accessibility.enable");
    const { nodes } = (await cdp.send("Accessibility.getFullAXTree")) as { nodes: { ignored: boolean; role?: { value: string }; name?: { value: string } }[] };
    await cdp.detach();
    return nodes.filter((n) => !n.ignored && n.role && n.name?.value).map((n) => `${n.role!.value} "${n.name!.value}"`);
  }
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>('button, h1, h2, h3, [role="dialog"], [role="group"]')]
      .filter((el) => !el.closest('[inert], [aria-hidden="true"]') && el.getClientRects().length > 0)
      .map((el) => {
        const role = el.getAttribute("role") ?? (el.tagName === "BUTTON" ? "button" : "heading");
        const name = el.getAttribute("aria-label") ?? el.textContent?.trim() ?? "";
        return `${role} "${name}"`;
      }),
  );
}

/** A screen reader reaches the step's pad and its passphrase link together (the link is a button in
 * the step, never a sheet in another tree), and a hardware keyboard's Tab reaches the link. */
async function theLinkIsExposed(page: Page, prefix: "onboarding" | "forgot-pin") {
  await settleAnimations(page);
  const seen = await reachable(page);
  for (const shown of ['group "PIN pad"', 'button "1"', 'button "0"', 'button "Use a 4-digit PIN"', 'button "Use a passphrase"']) expect(seen, shown).toContain(shown);
  expect(await seriousAxeViolations(page)).toEqual([]);
  const link = page.getByTestId(`${prefix}-use-passphrase`);
  await link.focus();
  await expect(link).toBeFocused();
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  let reached = false;
  for (let i = 0; i < 30 && !reached; i++) {
    await page.keyboard.press("Tab");
    reached = await link.evaluate((el) => el === document.activeElement);
  }
  expect(reached, "Tab reaches the link").toBe(true);
}

/** A PIN wallet's lock screen ▸ Forgot PIN ▸ the recovery phrase ▸ Continue. */
async function resetWithThePhrase(page: Page, extra = "") {
  await openPhone(page, "funded", "light", `&prompt=cancel&unlock=pin-nobio${extra}`);
  await fromMore(page, "lock");
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
  await page.getByTestId("lock-forgot").tap();
  await page.getByTestId("forgot-passphrase").waitFor();
  await page.locator('[data-testid="forgot-wallet"], [data-testid="forgot-accept"], [data-testid="forgot-phrase-input"]').first().waitFor();
  if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().tap();
  if (await page.getByTestId("forgot-accept").count()) await page.getByTestId("forgot-accept").tap();
  await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
  await page.getByTestId("forgot-continue").tap();
}

async function toResetNewPin(page: Page) {
  await resetWithThePhrase(page);
  await expect(page.getByTestId("forgot-pin-keys")).toBeVisible();
}

async function toSetPin(page: Page) {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-create").tap();
  await page.getByTestId("onboarding-pin-keys").waitFor();
}

test("Set a PIN's way to a passphrase is one quiet link, straight to the passphrase", async ({ page }) => {
  await toSetPin(page);
  await passphraseIsTheLink(page, "onboarding", "onboarding-passphrase-new");
});

test("the new PIN after a reset with the recovery phrase has the same link", async ({ page }) => {
  await toResetNewPin(page);
  await passphraseIsTheLink(page, "forgot-pin", "forgot-new-new");
});

test("Set a PIN: a screen reader and a hardware keyboard reach the pad and the passphrase link", async ({ page }) => {
  await toSetPin(page);
  await theLinkIsExposed(page, "onboarding");
});

test("the reset's new PIN: a screen reader and a hardware keyboard reach the pad and the passphrase link", async ({ page }) => {
  await toResetNewPin(page);
  await theLinkIsExposed(page, "forgot-pin");
});

test("a reset says the old vault stays only when a passphrase opens it: a PIN's went with the reset", async ({ page }) => {
  for (const [unlock, stays] of [["pin-nobio", 0], ["passphrase", 1]] as const) {
    await openPhone(page, "two-wallets", "light", `&prompt=cancel&unlock=${unlock}`);
    await fromMore(page, "lock");
    await page.getByTestId("lock-forgot").tap();
    await page.getByTestId("forgot-wallet").first().tap();
    await expect(page.getByTestId("forgot-consequences")).toBeVisible();
    await expect(page.getByTestId("forgot-keeps-old")).toHaveCount(stays);

    await openPhone(page, "funded", "light", `&prompt=cancel&unlock=${unlock}`);
    await fromMore(page, "lock");
    await page.getByTestId("lock-forgot").tap();
    await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
    await page.getByTestId("forgot-continue").tap();
    for (let entry = 0; entry < 2; entry++) await enterPin(page, "forgot-pin", "246810");
    await expect(page.getByTestId("forgot-done")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("forgot-old-stays")).toHaveCount(stays);
  }
});

/** From now on, records which of `selectors` ever shows, on any change of the page, and whether the
 * reset's sheet title ever names a PIN. */
async function watchFor(page: Page, selectors: string[]) {
  await page.evaluate((sel) => {
    const w = window as unknown as { __seen: string[] };
    w.__seen = [];
    const note = (what: string) => w.__seen.includes(what) || w.__seen.push(what);
    const check = () => {
      for (const s of sel) if (document.querySelector(s)) note(s);
      if (document.getElementById("forgot-passphrase-title")?.textContent?.includes("PIN")) note("title names a PIN");
    };
    check();
    new MutationObserver(check).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
  }, selectors);
}
const seen = (page: Page) => page.evaluate(() => (window as unknown as { __seen: string[] }).__seen);
/** The next PIN probe request answers only at `releaseProbe`. */
const holdProbe = (page: Page) =>
  page.evaluate(() => {
    (window as unknown as { __releaseProbe: () => void }).__releaseProbe = window.__dwFixture!.hold("device_unlock_pin_probe");
  });
const releaseProbe = (page: Page) => page.evaluate(() => (window as unknown as { __releaseProbe: () => void }).__releaseProbe());

const PIN_OFFERS = ['[data-testid="settings-protection-advanced"]', '[data-testid="settings-use-pin"]', '[data-testid="settings-set-pin"]'];

test("no secure hardware, the first probe request held from the start: Security draws no Advanced row on any frame", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase&pin=noHardware&hold=device_unlock_pin_probe");
  await watchFor(page, [...PIN_OFFERS, '[data-testid="settings-change-passphrase"]']);
  await fromMore(page, "settings-security");
  await page.getByTestId("page-settings").waitFor();
  await page.waitForTimeout(800);
  expect(await seen(page), "nothing of the protection card while the phone has not answered").toEqual([]);
  await page.evaluate(() => window.__dwFixture!.release("device_unlock_pin_probe"));
  await expect(page.getByTestId("settings-change-passphrase")).toBeVisible();
  await page.waitForTimeout(800);
  expect((await seen(page)).filter((s) => PIN_OFFERS.includes(s))).toEqual([]);
});

for (const phone of ["noHardware", "capable"] as const)
  test(`Security waits for the probe's answer and only then offers what it can keep (${phone === "noHardware" ? "no secure hardware" : "a phone that can keep a PIN"})`, async ({ page }) => {
    await openPhone(page, "locked", "light", `&unlock=passphrase${phone === "noHardware" ? "&pin=noHardware" : ""}`);
    await page.getByTestId("lock-field").waitFor();
    // The unlocked vault's status is read anew: held, Security has no answer yet.
    await holdProbe(page);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 15_000 });
    await watchFor(page, [...PIN_OFFERS, '[data-testid="settings-change-passphrase"]']);
    await fromMore(page, "settings-security");
    await page.getByTestId("page-settings").waitFor();
    await page.waitForTimeout(800);
    expect(await seen(page), "nothing of the protection card while the phone has not answered").toEqual([]);
    await releaseProbe(page);
    const change = page.getByTestId("settings-change-passphrase");
    await expect(change).toBeVisible();
    const at = await change.boundingBox();
    await page.waitForTimeout(800);
    expect(await change.boundingBox()).toEqual(at);
    if (phone === "noHardware") {
      expect((await seen(page)).filter((s) => PIN_OFFERS.includes(s))).toEqual([]);
    } else {
      await expect(page.getByTestId("settings-protection-advanced")).toBeVisible();
    }
  });

for (const phone of ["noHardware", "capable"] as const)
  test(`a PIN wallet's reset with the probe held as its new step mounts: ${phone === "noHardware" ? "a passphrase, never a PIN on any frame" : "a new PIN, never a passphrase on any frame"}`, async ({ page }) => {
    await openPhone(page, "locked", "light", `&prompt=cancel&unlock=pin-nobio${phone === "noHardware" ? "&pin=noHardware" : ""}`);
    await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
    await page.getByTestId("lock-forgot").tap();
    await page.getByTestId("forgot-passphrase").waitFor();
    await page.locator('[data-testid="forgot-wallet"], [data-testid="forgot-accept"], [data-testid="forgot-phrase-input"]').first().waitFor();
    if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().tap();
    if (await page.getByTestId("forgot-accept").count()) await page.getByTestId("forgot-accept").tap();
    await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
    const wrong = phone === "noHardware" ? ['[data-testid="forgot-pin-keys"]', '[data-testid="forgot-pin-use-passphrase"]'] : ['[data-testid="forgot-new-new"]'];
    await watchFor(page, wrong);
    // Held from the moment the new step would mount, through the reset.
    await holdProbe(page);
    await page.getByTestId("forgot-continue").tap();
    if (phone === "noHardware") {
      await page.getByTestId("forgot-new-new").fill("a new long passphrase");
      await page.getByTestId("forgot-new-repeat").fill("a new long passphrase");
      await page.getByTestId("forgot-new-submit").tap();
    } else {
      await expect(page.getByTestId("forgot-pin-keys")).toBeVisible();
      await enterPin(page, "forgot-pin", "246810");
      await enterPin(page, "forgot-pin", "246810");
    }
    await expect(page.getByTestId("forgot-done")).toBeVisible({ timeout: 15_000 });
    await page.waitForTimeout(800);
    await releaseProbe(page);
    await page.waitForTimeout(500);
    const names = await seen(page);
    if (phone === "noHardware") expect(names).toEqual([]);
    else expect(names.filter((n) => n !== "title names a PIN")).toEqual([]);
  });

/** From now on, notes the page time `selector` first shows: when a screen's wait began. */
const markStart = (page: Page, selector: string) =>
  page.evaluate((sel) => {
    const w = window as unknown as { __t0: number | null };
    w.__t0 = null;
    const check = () => {
      if (w.__t0 === null && document.querySelector(sel)) w.__t0 = Date.now();
    };
    check();
    new MutationObserver(check).observe(document.body, { subtree: true, childList: true });
  }, selector);

/** Stops page time (a second on, so never in its past, however loaded the machine) and says how
 * much of `waitMs` is left since the wait began. */
async function pauseClock(page: Page, waitMs: number): Promise<number> {
  const at = (await page.evaluate(() => Date.now())) + 1_000;
  await page.clock.pauseAt(at);
  const began = await page.evaluate(() => (window as unknown as { __t0: number | null }).__t0);
  expect(began, "the wait began").not.toBeNull();
  const left = waitMs - (at - began!);
  expect(left, "time left to test before the bound").toBeGreaterThan(300);
  return left;
}

for (const held of ["under", "past"] as const)
  test(`no secure hardware, the probe held ${held === "under" ? "just under 5 s" : "past 5 s"} of page time: Security ${held === "under" ? "still waits" : "draws without a PIN offer, usable"}`, async ({ page }) => {
    await page.clock.install();
    await openPhone(page, "funded", "light", "&unlock=passphrase&pin=noHardware&hold=device_unlock_pin_probe");
    await watchFor(page, [...PIN_OFFERS, '[data-testid="settings-change-passphrase"]']);
    await markStart(page, '[data-testid="page-settings"]');
    await fromMore(page, "settings-security");
    await page.getByTestId("page-settings").waitFor();
    const left = await pauseClock(page, 5_000);
    await page.clock.runFor(left - 100);
    expect(await seen(page), "still waiting just before 5 s").toEqual([]);
    if (held === "under") return;
    await page.clock.runFor(200);
    await page.clock.resume();
    const change = page.getByTestId("settings-change-passphrase");
    await expect(change).toBeVisible();
    await expect(page.getByTestId("settings-protection-advanced")).toHaveCount(0);
    await change.tap();
    await expect(page.getByRole("dialog")).toBeVisible();
    expect((await seen(page)).filter((s) => PIN_OFFERS.includes(s))).toEqual([]);
  });

test("a phone that can keep a PIN, its probe released before 5 s: Security draws once, with the offer, never the fallback", async ({ page }) => {
  await page.clock.install();
  await openPhone(page, "funded", "light", "&unlock=passphrase&hold=device_unlock_pin_probe");
  await markStart(page, '[data-testid="page-settings"]');
  await fromMore(page, "settings-security");
  await page.getByTestId("page-settings").waitFor();
  // Record the first frame Security draws: the offer must be in it.
  await page.evaluate(() => {
    const w = window as unknown as { __first: string | null };
    w.__first = null;
    const check = () => {
      if (w.__first !== null || !document.querySelector('[data-testid="settings-change-passphrase"]')) return;
      w.__first = document.querySelector('[data-testid="settings-protection-advanced"]') ? "with the offer" : "without the offer";
    };
    new MutationObserver(check).observe(document.body, { subtree: true, childList: true });
  });
  const left = await pauseClock(page, 5_000);
  await page.clock.runFor(left - 1_000);
  await page.evaluate(() => window.__dwFixture!.release("device_unlock_pin_probe"));
  await page.clock.resume();
  await expect(page.getByTestId("settings-protection-advanced")).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { __first: string | null }).__first)).toBe("with the offer");
});

for (const held of ["under", "past"] as const)
  test(`onboarding, the probe held ${held === "under" ? "just under 15 s" : "past 15 s"} of page time: the protect step ${held === "under" ? "still shows its loading line" : "is the passphrase, and a wallet is made with it"}`, async ({ page }) => {
    await page.clock.install();
    await openPhone(page, "no-wallet", "light", "&hold=device_unlock_pin_probe");
    await markStart(page, '[data-testid="onboarding-protect-waiting"]');
    await page.getByTestId("onboarding-create").tap();
    await expect(page.getByTestId("onboarding-protect-waiting")).toBeVisible();
    await watchFor(page, ['[data-testid="onboarding-pin-keys"]']);
    const left = await pauseClock(page, 15_000);
    await page.clock.runFor(left - 100);
    await expect(page.getByTestId("onboarding-protect-waiting")).toBeVisible();
    await expect(page.getByTestId("onboarding-passphrase-new")).toHaveCount(0);
    if (held === "under") return;
    await page.clock.runFor(200);
    await page.clock.resume();
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    // A late answer changes nothing on the step.
    await page.evaluate(() => window.__dwFixture!.release("device_unlock_pin_probe"));
    await page.waitForTimeout(800);
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    expect(await seen(page)).toEqual([]);
    await page.getByTestId("onboarding-passphrase-new").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-repeat").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-submit").tap();
    // The wallet is made: its backup comes next.
    await expect(page.getByTestId("onboarding-backup-now").or(page.getByTestId("onboarding-showPhrase")).first()).toBeVisible({ timeout: 15_000 });
  });

test("onboarding, the probe released before 15 s: the PIN step, never the passphrase", async ({ page }) => {
  await page.clock.install();
  await openPhone(page, "no-wallet", "light", "&hold=device_unlock_pin_probe");
  await markStart(page, '[data-testid="onboarding-protect-waiting"]');
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-protect-waiting")).toBeVisible();
  await watchFor(page, ['[data-testid="onboarding-passphrase-new"]']);
  const left = await pauseClock(page, 15_000);
  await page.clock.runFor(left - 1_000);
  await page.evaluate(() => window.__dwFixture!.release("device_unlock_pin_probe"));
  await page.clock.resume();
  await expect(page.getByTestId("onboarding-pin-keys")).toBeVisible();
  await page.clock.runFor(10_000);
  await expect(page.getByTestId("onboarding-pin-keys")).toBeVisible();
  expect(await seen(page)).toEqual([]);
});

test("a probe still out (`pinUnknown`) is read again each second: onboarding waits on its loading line, then offers the PIN, never the passphrase", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&pinUnknown=10");
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-protect-waiting")).toBeVisible();
  await watchFor(page, ['[data-testid="onboarding-passphrase-new"]']);
  await expect(page.getByTestId("onboarding-pin-keys")).toBeVisible({ timeout: 10_000 });
  expect(await seen(page)).toEqual([]);
});

/** PIN probe requests asked so far. */
const probes = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "device_unlock_pin_probe").length);

for (const unlock of ["pin-nobio", "device"] as const)
  test(`a ${unlock === "device" ? "device-lock" : "PIN"} wallet's lock screen with the probe held: it draws at once and asks no probe`, async ({ page }) => {
    await openPhone(page, "locked", "light", `&prompt=cancel&unlock=${unlock}&hold=device_unlock_pin_probe`);
    if (unlock === "device") await expect(page.getByTestId("lock-device")).toBeVisible({ timeout: 3_000 });
    else await expect(page.getByTestId("lock-pin-keys")).toBeVisible({ timeout: 3_000 });
    await page.waitForTimeout(1_500);
    expect(await probes(page)).toBe(0);
  });

test("a PIN wallet's Forgot with its probe held: the pad still opens the wallet, and Forgot falls back to a passphrase after 5 s", async ({ page }) => {
  await openPhone(page, "locked", "light", "&unlock=pin-nobio&hold=device_unlock_pin_probe");
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible({ timeout: 3_000 });
  await page.getByTestId("lock-forgot").tap();
  await expect.poll(() => probes(page)).toBeGreaterThan(0);
  await watchFor(page, ['[data-testid="forgot-pin-keys"]']);
  await page.getByTestId("forgot-passphrase").waitFor({ timeout: 8_000 });
  await page.locator('[data-testid="forgot-wallet"], [data-testid="forgot-accept"], [data-testid="forgot-phrase-input"]').first().waitFor();
  if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().tap();
  if (await page.getByTestId("forgot-accept").count()) await page.getByTestId("forgot-accept").tap();
  await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
  await page.getByTestId("forgot-continue").tap();
  await expect(page.getByTestId("forgot-new-new")).toBeVisible();
  expect(await seen(page)).toEqual([]);
  await page.goBack();
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
  await enterPin(page, "lock-pin", FIXTURE_PIN);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 5_000 });
});
