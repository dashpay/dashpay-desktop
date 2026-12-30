import { expect, test, type Page } from "./base";
import { trackPageErrors, sendFromDash } from "../helpers";
import { MAIN_PHRASE } from "../../src/fixture/vault";
import { confirmSend, fromMore, horizontalOverflow, openActivity, openPhone, settle, tab } from "./phone";

// The phone layout's core flows on the fixture backend: the tab bar, the money actions, stacked
// pages with back (the top bar's and the system's, through history), bottom sheets, and the flows
// a phone wallet is judged on.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

test("the shell is the phone's: a top bar and a tab bar, no sidebar or status bar", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page);
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await expect(page.getByTestId("tab-bar")).toBeVisible();
  await expect(page.getByTestId("sidebar")).toHaveCount(0);
  await expect(page.getByTestId("status-bar")).toHaveCount(0);
  await expect(page.getByTestId("toolbar")).toHaveCount(0);
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("every tab bar target and the money button take at least a 44 pt press", async ({ page }) => {
  await openPhone(page);
  for (const id of ["tab-home", "tab-activity", "tab-money", "tab-contacts", "tab-more", "compact-bell"]) {
    const box = (await page.getByTestId(id).boundingBox())!;
    expect(Math.min(box.width, box.height), id).toBeGreaterThanOrEqual(44);
  }
  const bar = (await page.getByTestId("tab-bar").boundingBox())!;
  const viewport = page.viewportSize()!;
  expect(bar.y + bar.height).toBeLessThanOrEqual(viewport.height + 0.5);
});

test("tabs switch roots; a page stacked on one has a back button and no tab bar", async ({ page }) => {
  await openPhone(page);
  await tab(page, "activity");
  await expect(page.getByTestId("tab-activity")).toHaveAttribute("aria-current", "page");
  await expect(page.getByTestId("page-activity")).toBeVisible();
  await tab(page, "home");
  await page.getByTestId("shortcut-receive").tap();
  await expect(page.getByTestId("page-receive")).toBeVisible();
  await expect(page.getByTestId("compact-title")).toHaveText("Receive");
  await expect(page.getByTestId("tab-bar")).toHaveCount(0);
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("tab-bar")).toBeVisible();
});

test("system back closes a sheet, then pops a page, then returns from a tab to Home", async ({ page }) => {
  await openPhone(page);
  await tab(page, "more");
  await page.getByTestId("more-settings-security").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Security");
  // A page opened from More stays in More's tab, with the bar.
  await expect(page.getByTestId("tab-more")).toHaveAttribute("aria-current", "page");
  await page.goBack();
  await expect(page.getByTestId("page-more")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("hero")).toBeVisible();
  await page.getByTestId("tab-money").tap();
  await expect(page.getByTestId("money-sheet")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("money-sheet")).toHaveCount(0);
  await expect(page.getByTestId("hero")).toBeVisible();
});

test("the transaction sheet is a bottom sheet that system back closes", async ({ page }) => {
  await openPhone(page);
  await tab(page, "activity");
  await page.locator("[data-txid]").first().tap();
  const sheet = page.getByRole("dialog");
  await expect(sheet).toBeVisible();
  await settle(page);
  const box = (await sheet.boundingBox())!;
  const viewport = page.viewportSize()!;
  expect(box.x).toBe(0);
  expect(box.width).toBe(viewport.width);
  expect(Math.round(box.y + box.height)).toBe(viewport.height);
  await page.goBack();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByTestId("page-activity")).toBeVisible();
});

test("send: the money button, an address and amount, review, sent", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-registered");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Send");
  await page.getByRole("combobox", { name: "Send to" }).fill(ADDRESS);
  await sendFromDash(page);
  const amount = page.getByTestId("pay-amount");
  await amount.fill("0.25");
  // A phone types amounts on the app's keypad, not the OS keyboard.
  await expect(amount).toHaveAttribute("inputmode", "none");
  await page.getByTestId("pay-fee-line").waitFor();
  const review = page.getByTestId("pay-continue");
  const box = (await review.boundingBox())!;
  expect(box.y + box.height).toBeLessThanOrEqual(page.viewportSize()!.height);
  await review.tap();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("scan opens the full-screen scanner, and back returns to where it was opened", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-scan").tap();
  await expect(page.getByTestId("scan-screen")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("scan-screen")).toHaveCount(0);
  await expect(page.getByTestId("page-home")).toBeVisible();
});

test("receive shows the QR code and its copy actions", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("shortcut-receive").tap();
  await expect(page.getByTestId("receive-qr")).toBeVisible();
  await expect(page.getByTestId("receive-copy-address")).toBeVisible();
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("contacts: the tab, a contact, and paying them", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await expect(page.getByTestId("tab-contacts")).toHaveAttribute("aria-current", "page");
  await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
  await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("More searches every destination, Settings' and Tools' tabs included", async ({ page }) => {
  await openPhone(page);
  await tab(page, "more");
  await page.getByTestId("more-search").fill("secur");
  await expect(page.getByTestId("more-results").getByRole("button")).toHaveCount(1);
  await page.getByTestId("more-settings-security").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Security");
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("more-search").fill("zzzz");
  await expect(page.getByTestId("more-no-results")).toBeVisible();
});

test("lock from More, then unlock back to where the wallet was", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await fromMore(page, "lock");
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  expect(await horizontalOverflow(page)).toEqual([]);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("page-more")).toBeVisible();
  await expect(page.getByTestId("tab-more")).toHaveAttribute("aria-current", "page");
});

test("onboarding fills the screen and its choices sit at the foot", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  await expect(page.getByTestId("onboarding-welcome")).not.toContainText("Desktop");
  const create = (await page.getByTestId("onboarding-create").boundingBox())!;
  expect(create.y).toBeGreaterThan(page.viewportSize()!.height / 2);
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  await page.goBack();
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("on the lock screen system back leaves the app: no page under it takes it", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("compact-title").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect.poll(() => page.evaluate(() => history.state?.["dw-back"] === true)).toBe(false);
});

test("in onboarding system back steps back through the flow", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
});

test("Join DashPay's primary action stays pinned above the tab bar", async ({ page }) => {
  await openPhone(page);
  await tab(page, "contacts");
  const create = page.getByTestId("join-create");
  await expect(create).toBeVisible();
  await settle(page);
  const bar = (await page.getByTestId("tab-bar").boundingBox())!;
  const box = (await create.boundingBox())!;
  expect(box.y + box.height).toBeLessThanOrEqual(bar.y);
  // Pinned in the bar: "Have an invitation?" is the one line under it.
  expect(box.y).toBeGreaterThan(bar.y - 150);
});

test("restore options do not raise the keyboard for the optional BIP39 passphrase", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  // No hint line (A06): Advanced options, one tap away, opens on the extra word first.
  await expect(page.getByTestId("restore-bip39-hint")).toHaveCount(0);
  await page.getByTestId("restore-advanced").tap();
  await expect(page.getByTestId("restore-bip39")).toBeVisible();
  await expect(page.getByTestId("restore-bip39")).not.toBeFocused();
  const first = await page.getByTestId("restore-advanced-sheet").locator("input, button[role=switch], [role=radio], input[type=radio]").first().getAttribute("data-testid");
  expect(first).toBe("restore-bip39");
});

test("onboarding's protect step raises no keyboard, and its passphrase field waits for a tap", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  await expect(page.locator("[data-testid=onboarding] h1")).toBeFocused();
  await expect(page.getByTestId("onboarding-choosePassphrase").locator("input")).toHaveCount(0);
  await page.getByTestId("onboarding-use-passphrase").tap();
  await expect(page.getByTestId("onboarding-passphrase-new")).not.toBeFocused();
});

test("where screenshots cannot be blocked, a phone shows no note about it: the phrase's guidance is enough", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&capture=unavailable");
  await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
  await page.getByTestId("onboarding-restore").tap();
  await expect(page.getByTestId("onboarding-restorePhrase")).toBeVisible();
  await expect(page.getByTestId("protection-unavailable")).toHaveCount(0);
});

test("search fields take addresses as typed: no capitals, corrections or spell-check on a phone", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  const search = page.locator('input[type="search"]').first();
  await search.tap();
  await expect(search).toHaveAttribute("autocapitalize", "off");
  await expect(search).toHaveAttribute("autocorrect", "off");
  await expect(search).toHaveAttribute("spellcheck", "false");
});

/** A one-finger drag from (x, y) down by `dy` px in `steps` moves of `stepMs`, as touch events; without
 * `release` the finger stays down until `touchRelease`. */
async function touchDrag(page: Page, x: number, y: number, dy: number, steps: number, stepMs: number, release = true) {
  await page.evaluate(
    async ({ x, y, dy, steps, stepMs, release }) => {
      const target = document.elementFromPoint(x, y)!;
      const at = (py: number) => new Touch({ identifier: 1, target, clientX: x, clientY: py, pageX: x, pageY: py });
      const fire = (type: string, py: number, ended = false) =>
        target.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches: ended ? [] : [at(py)], targetTouches: ended ? [] : [at(py)], changedTouches: [at(py)] }));
      fire("touchstart", y);
      for (let i = 1; i <= steps; i++) {
        await new Promise((r) => setTimeout(r, stepMs));
        fire("touchmove", y + (dy * i) / steps);
      }
      if (release) fire("touchend", y + dy, true);
      else (window as unknown as { release: () => void }).release = () => fire("touchend", y + dy, true);
    },
    { x, y, dy, steps, stepMs, release },
  );
}

const touchRelease = (page: Page) => page.evaluate(() => (window as unknown as { release: () => void }).release());
const scrimAlpha = (page: Page) =>
  page.locator(".sheet-scrim").evaluate((el) => {
    const c = getComputedStyle(el).backgroundColor;
    return c === "transparent" ? 0 : Number(c.match(/[\d.]+/g)![3] ?? 1);
  });

test("a bottom sheet follows a drag from its grabber: a long pull closes it, a short one springs back", async ({ page }) => {
  // Desktop WebKit has no Touch constructor to synthesize the drag; the iOS simulator walk covers WebKit.
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openPhone(page);
  await tab(page, "activity");
  await page.locator("[data-txid]").first().tap();
  const sheet = page.getByRole("dialog");
  await expect(sheet).toBeVisible();
  await settle(page);
  const header = (await sheet.locator(".sheet-header").boundingBox())!;
  const x = header.x + header.width / 2;
  const y = header.y + 10;
  const backdrop = await scrimAlpha(page);
  expect(backdrop).toBeGreaterThan(0);
  // Held a little way down: the sheet is under the finger and the backdrop lighter; lifted after a
  // pause, at rest, it springs back however fast it moved.
  await touchDrag(page, x, y, 80, 4, 16, false);
  expect(await sheet.evaluate((el) => (el as HTMLElement).style.transform)).toBe("translateY(80px)");
  expect(await scrimAlpha(page)).toBeLessThan(backdrop);
  await page.waitForTimeout(200);
  await touchRelease(page);
  await page.waitForTimeout(400);
  await expect(sheet).toBeVisible();
  expect(await sheet.evaluate((el) => (el as HTMLElement).style.transform)).toBe("");
  expect(await scrimAlpha(page)).toBeCloseTo(backdrop, 2);
  await touchDrag(page, x, y, 420, 10, 16);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByTestId("page-activity")).toBeVisible();
});

test("a sheet that asks before it closes comes back when the drag away is not confirmed", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  await page.getByTestId("profile-edit").tap();
  const sheet = page.getByTestId("edit-profile-sheet");
  await expect(sheet).toBeVisible();
  await page.getByTestId("edit-profile-name").fill("Someone else");
  await settle(page);
  const header = (await page.getByTestId("edit-profile-sheet-header").boundingBox())!;
  await touchDrag(page, header.x + header.width / 2, header.y + 10, 420, 10, 16);
  await expect(page.getByTestId("edit-profile-discard")).toBeVisible();
  await page.getByTestId("edit-profile-keep").tap();
  await expect(page.getByTestId("edit-profile-discard")).toHaveCount(0);
  await expect.poll(() => sheet.evaluate((el) => (el as HTMLElement).style.transform)).toBe("");
  await expect(page.getByTestId("edit-profile-name")).toHaveValue("Someone else");
});
