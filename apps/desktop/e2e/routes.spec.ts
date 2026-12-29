import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { LinkRoute, Route, ShellCommand } from "../src/api/generated/types";
import { FIXTURE_WALLET_ID, SECOND_WALLET_ID } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { seedExplainerDismissed } from "./coinjoin";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, lateFrames, openProfileFromHeader, selectWallet, THEMES, trackPageErrors, openPaySection } from "./helpers";

// U-01: every route of the shell (DASHPAY §4) renders in light and dark with 0 serious axe
// issues; links, menu commands and the toolbar route as dw-app's shell asks. dw-app's routing of
// the link text itself is tested in Rust (shell/links.rs); here the fixture hands over the routes.

const ROUTES: Route[] = [
  "home",
  "pay",
  "receive",
  "contacts",
  "activity",
  "coinJoin",
  "explore",
  "marketplace",
  "masternodes",
  "notifications",
  "profile",
  "settings",
  "tools",
  "joinDashPay",
];

/** DW_ROUTE_SHOTS=<dir>: each route's screenshot is also written there. */
const SHOTS = process.env.DW_ROUTE_SHOTS;

async function open(page: Page, scenario: string, theme: "light" | "dark" = "light", extra = "") {
  await seedExplainerDismissed(page);
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, extra));
  // A locked window shows the lock screen in place of the shell.
  await page.locator("[data-testid=toolbar], [data-testid=lock-screen]").first().waitFor();
  return errors;
}

const command = (page: Page, c: ShellCommand) => page.evaluate((c) => window.__dwFixture!.shellCommand(c), c);
const deliver = (page: Page, routes: LinkRoute[]) => page.evaluate((r) => window.__dwFixture!.deliverLinks(r), routes);

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const IDENTITY = "8tvHgfq4BLx3bRBcxSs7ZsjaTnAZDSmLhNpAgXyNomeR";

for (const theme of THEMES) {
  for (const route of ROUTES) {
    test(`route ${route} ${theme}: renders, 0 serious axe issues`, async ({ page }, info) => {
      // Masternodes is hidden until Show Masternodes is on: `governance` has it on.
      const errors = await open(page, route === "masternodes" ? "governance" : "dashpay-registered", theme,
        route === "explore" ? "&network=mainnet" : "");
      await command(page, { kind: "navigate", route });
      await expect(page.getByTestId(`page-${route}`)).toBeVisible();
      await fontsReady(page);
      const name = `${theme}-route-${route}.png`;
      await page.screenshot({ path: artifactPath(info, name) });
      if (SHOTS && info.project.name === "chromium") {
        mkdirSync(SHOTS, { recursive: true });
        await page.screenshot({ path: join(SHOTS, name) });
      }
      expect(await page.locator("html").getAttribute("data-theme")).toBe(theme);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
}

test("the sidebar opens the DASHPAY sections in order, then Spend & buy, Settings last", async ({ page }) => {
  await open(page, "dashpay-registered");
  const ids = await page.getByTestId("sidebar").locator("button:not([data-testid=sidebar-toggle])").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));
  expect(ids).toEqual(["sidebar-home", "sidebar-pay", "sidebar-receive", "sidebar-swap", "sidebar-contacts", "sidebar-activity", "sidebar-coinJoin", "sidebar-explore", "sidebar-settings"]);
  for (const id of ids) {
    await page.getByTestId(id!).click();
    await expect(page.getByTestId(id!)).toHaveAttribute("aria-current", "page");
    await expect(page.getByTestId(`page-${id!.slice("sidebar-".length)}`)).toBeVisible();
  }
});

test("a payment link opens Pay ▸ To an address, prefilled", async ({ page }) => {
  await open(page, "funded");
  await deliver(page, [
    {
      kind: "pay",
      uri: { address: ADDRESS, amount: 150_000_000, label: "Coffee", message: "Thanks", memo: null },
      username: "bob",
    },
  ]);
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await expect(page.getByTestId("pay-address")).toBeVisible();
  await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESS);
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^1\.5/);
  await expect(page.getByTestId("pay-label")).toHaveValue("Coffee");
  await expect(page.getByTestId("pay-message")).toHaveValue("Thanks");
  await expect(page.getByTestId("pay-username")).toContainText("@bob");
  // Review waits for the engine's estimate of the prefilled payment.
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  // The page's title takes the focus.
  await expect(page.getByTestId("page-pay").locator("h1")).toBeFocused();
  // The same link again starts a fresh form.
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-label").fill("Edited");
  await deliver(page, [{ kind: "pay", uri: { address: ADDRESS, amount: 150_000_000, label: "Coffee", message: "Thanks", memo: null }, username: "bob" }]);
  await expect(page.getByTestId("pay-label")).toHaveValue("Coffee");
});

test("dashpay and dashwallet links open their routes; refused ones say why", async ({ page }) => {
  await open(page, "dashpay-registered");
  await deliver(page, [{ kind: "addContact", identity: IDENTITY, username: "bob" }]);
  // Add Contact verifies the link (DP2-08 D13): no one on the fixture's network holds this id.
  await expect(page.getByTestId("add-contact-username")).toHaveText("@bob");
  await expect(page.getByTestId("add-contact-link-error")).toHaveText("This link couldn't be verified on the Dash network.");

  await deliver(page, [{ kind: "scanQr" }]);
  await expect(page.getByTestId("pay-address")).toBeVisible();
  await expect(page.getByTestId("pay-address")).toHaveValue("");

  await deliver(page, [{ kind: "invitation", linkId: "" }]);
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  // DP5-03 C3: this wallet has an identity already.
  await expect(page.getByTestId("claim")).toHaveAttribute("data-state", "hasIdentity");

  await deliver(page, [{ kind: "rejected", reason: { kind: "payment", reason: { kind: "invalidAddress", problem: { kind: "invalidBase58Prefix" } } } }]);
  await expect(page.getByText("not valid on this network")).toBeVisible();
  await deliver(page, [{ kind: "unsupported", what: "addressRequest" }]);
  await expect(page.getByText("does not hand addresses to other apps")).toBeVisible();
});

test("several links route in order; the last one shows", async ({ page }) => {
  await open(page, "funded");
  await deliver(page, [{ kind: "scanQr" }, { kind: "invitation", linkId: "" }]);
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.world.links.length)).toBe(0);
});

test("overlapping link drains apply in drain order; the later link shows", async ({ page }) => {
  await open(page, "funded");
  // The start-up take is done, so the hold catches link A's drain.
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("take_links"))).toBe(true);
  // Link A is drained first and its reply held; link B arrives meanwhile.
  await page.evaluate(() => {
    (window as unknown as { release: () => void }).release = window.__dwFixture!.hold("take_links");
  });
  await deliver(page, [{ kind: "pay", uri: { address: ADDRESS, amount: null, label: null, message: null, memo: null }, username: null }]);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.links.length)).toBe(0);
  await deliver(page, [{ kind: "invitation", linkId: "" }]);
  // Give a concurrent drain the time to take B and apply it before A's reply.
  await page.waitForTimeout(250);
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { release: () => void }).release());
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  // B stays: A's late batch did not land on top of it.
  await page.waitForTimeout(250);
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.world.links.length)).toBe(0);
});

test("a link that arrives while locked shows its page after unlocking", async ({ page }) => {
  await open(page, "locked");
  await deliver(page, [{ kind: "pay", uri: { address: ADDRESS, amount: null, label: null, message: null, memo: null }, username: null }]);
  await page.getByTestId("lock-field").fill("demo");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESS);
});

test("File ▸ Open URI routes a typed link, and says why it cannot", async ({ page }) => {
  await open(page, "funded");
  await command(page, { kind: "openUri" });
  const input = page.getByTestId("open-uri-input");
  await expect(input).toBeFocused();
  await input.fill(`dash://${ADDRESS}`);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("open-uri-problem")).toContainText("dash://");
  await input.fill(`pay:${ADDRESS}?amount=0.25&label=Rent`);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("open-uri")).toHaveCount(0);
  await expect(page.getByTestId("pay-label")).toHaveValue("Rent");
});

test("menu commands: navigate, tools tabs, discreet, about, lock; the menus mirror the state", async ({ page }) => {
  await open(page, "funded");
  await command(page, { kind: "tools", tab: "console" });
  await expect(page.getByTestId("tools-tabs-console")).toHaveAttribute("aria-selected", "true");
  // The command focuses the page's title (D19).
  await expect(page.getByTestId("page-tools").locator("h1")).toBeFocused();
  // Arrow keys, Home and End move between tabs.
  await page.getByTestId("tools-tabs-console").focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByTestId("tools-tabs-peers")).toBeFocused();
  await expect(page.getByTestId("tools-peers")).toBeVisible();
  await page.keyboard.press("End");
  await expect(page.getByTestId("tools-tabs-coinSelection")).toBeFocused();
  await page.keyboard.press("Home");
  await expect(page.getByTestId("tools-tabs-information")).toHaveAttribute("aria-selected", "true");

  await command(page, { kind: "toggleDiscreet" });
  await expect(page.getByTestId("toolbar-discreet")).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.shellSync)).toEqual({ discreet: true, canLock: true, secretShown: false });

  await command(page, { kind: "about" });
  await expect(page.getByTestId("about-version")).toHaveText("0.1.0-dev.57.g1a2b3c4");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("about")).toHaveCount(0);

  await command(page, { kind: "lock" });
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.shellSync?.canLock)).toBe(false);

  // A dialog asked for while locked is dropped, not shown after unlocking.
  await command(page, { kind: "openUri" });
  await page.getByTestId("lock-field").fill("demo");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("open-uri")).toHaveCount(0);
});

test("a route command closes an open dialog and focuses its page", async ({ page }) => {
  await open(page, "funded");
  await command(page, { kind: "openUri" });
  await expect(page.getByTestId("open-uri-input")).toBeFocused();
  await command(page, { kind: "navigate", route: "activity" });
  await expect(page.getByTestId("open-uri")).toHaveCount(0);
  await expect(page.getByTestId("page-activity").locator("h1")).toBeFocused();
  await command(page, { kind: "about" });
  await expect(page.getByTestId("about")).toBeVisible();
  await command(page, { kind: "tools", tab: "peers" });
  await expect(page.getByTestId("about")).toHaveCount(0);
  await expect(page.getByTestId("page-tools").locator("h1")).toBeFocused();
});

test("a route command focuses its page even when the closing dialog gives focus back to its opener (BL-165)", async ({ page }) => {
  await open(page, "funded");
  await page.getByTestId("sidebar-receive").focus();
  await command(page, { kind: "about" });
  await expect(page.getByTestId("about")).toBeVisible();
  await command(page, { kind: "navigate", route: "activity" });
  await expect(page.getByTestId("about")).toHaveCount(0);
  await expect(page.getByTestId("page-activity").locator("h1")).toBeFocused();
});

test("a key pressed before a page's late landing frame keeps the focus it moved (BL-165)", async ({ page }) => {
  const frames = await lateFrames(page, 1500);
  await open(page, "funded");
  await frames.late(true);
  // No key: the late frame still lands focus on the page's title.
  await command(page, { kind: "navigate", route: "activity" });
  await frames.settled();
  await expect(page.getByTestId("page-activity").locator("h1")).toBeFocused();
  // A key before the frame: the focus it moved stays. The command and the count of late frames
  // run so far are read together, and the count must not move until Tab's focus is read: else
  // the page's frame came before Tab and the test proves nothing.
  await frames.late(true);
  const ran = await page.evaluate(async (c) => {
    window.__dwFixture!.shellEvent({ kind: "command", command: c });
    return (window as unknown as { __lateRan: number }).__lateRan;
  }, { kind: "navigate", route: "receive" } as ShellCommand);
  await page.keyboard.press("Tab");
  // The control Tab focused, held by reference: the check after the frames is for that very node.
  const moved = await page.evaluateHandle(() => document.activeElement);
  expect(await page.evaluate(() => (window as unknown as { __lateRan: number }).__lateRan)).toBe(ran);
  expect(await moved.evaluate((el) => el === document.body)).toBe(false);
  await frames.settled();
  await expect(page.getByTestId("page-receive").locator("h1")).not.toBeFocused();
  expect(await moved.evaluate((el) => el !== null && el === document.activeElement)).toBe(true);
});

async function focusBeforeLanding(page: Page) {
  // Hold the landing until the field is focused. Unlike a timeout, this also works on a busy worker.
  const release = await page.evaluateHandle(() => {
    const raf = window.requestAnimationFrame;
    let resume = () => {};
    const gate = new Promise<void>((resolve) => { resume = resolve; });
    window.requestAnimationFrame = (callback) => raf.call(window, (time) => void gate.then(() => callback(time)));
    const landed = window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" });
    return async () => {
      window.requestAnimationFrame = raf;
      resume();
      await landed;
    };
  });
  try {
    await page.waitForFunction(() => {
      const input = document.querySelector<HTMLInputElement>('[data-testid="pay-address"]:enabled');
      if (!input) return false;
      input.focus();
      return input === document.activeElement;
    }, undefined, { polling: 20 });
  } finally {
    await release.evaluate((land) => land());
    await release.dispose();
  }
}

test("#2359 direct focus before a late landing keeps the recipient ready for dictation", async ({ page }) => {
  await open(page, "funded");
  await focusBeforeLanding(page);
  const address = page.getByTestId("pay-address");
  await expect(address).toBeFocused();
  await page.keyboard.insertText(ADDRESS);
  await expect(address).toHaveValue(ADDRESS);
});

test("#2359 menu navigation still lands on Join and Tools headings", async ({ page }) => {
  await open(page, "dashpay-waiting-for-sync");
  await command(page, { kind: "navigate", route: "joinDashPay" });
  await expect(page.getByTestId("page-joinDashPay").locator("h1")).toBeFocused();
  await page.getByTestId("join-create").click();
  await expect(page.getByTestId("registration-name-field")).toBeFocused();
  await command(page, { kind: "tools", tab: "console" });
  await expect(page.getByTestId("console-line")).toBeVisible();
  await expect(page.getByTestId("page-tools").locator("h1")).toBeFocused();
  await command(page, { kind: "navigate", route: "joinDashPay" });
  await expect(page.getByTestId("page-joinDashPay").locator("h1")).toBeFocused();
});

test("a menu command settles once its page has the focus, so a field filled next keeps the focus and its text (#2340)", async ({ page }) => {
  const frames = await lateFrames(page, 1500);
  await open(page, "funded");
  await frames.late(true);
  await command(page, { kind: "navigate", route: "pay" });
  expect(await page.getByTestId("page-pay").locator("h1").evaluate((h1) => h1 === document.activeElement)).toBe(true);
  const address = page.getByTestId("pay-address");
  await address.fill(ADDRESS);
  await frames.settled();
  await expect(address).toBeFocused();
  await expect(address).toHaveValue(ADDRESS);
});

test("in a browser the menus' shortcuts work from the keyboard", async ({ page }) => {
  await open(page, "funded");
  await page.keyboard.press("Control+5");
  await expect(page.getByTestId("page-activity")).toBeVisible();
  await page.keyboard.press("Control+2");
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await page.keyboard.press("Control+Shift+D");
  await expect(page.getByTestId("toolbar-discreet")).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("Control+Shift+I");
  await expect(page.getByTestId("tools-tabs-information")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Control+O");
  await expect(page.getByTestId("open-uri")).toBeVisible();
});

test("toolbar: single merged header control opens the wallet menu, My profile and bell popover", async ({ page }) => {
  await open(page, "dashpay-registered");
  // Only one control on the left side of the header (the separate identity chip is gone).
  await expect(page.getByTestId("toolbar-chip")).toHaveCount(0);
  const trigger = page.getByTestId("toolbar-wallet-picker");
  await expect(trigger).toBeVisible();
  await expect(trigger).toContainText("Main");
  await expect(trigger).toHaveAttribute("aria-haspopup", "menu");
  await expect(trigger).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByTestId("toolbar-bell-badge")).toBeVisible();
  await expect(page.getByTestId("sidebar-contacts-badge")).toBeVisible();
  await openProfileFromHeader(page);
  await expect(page.getByTestId("page-profile")).toBeVisible();
  // The bell opens its popover (DP2-09 D11), and the popover the page.
  await page.getByTestId("toolbar-bell").click();
  await page.getByTestId("bell-see-all").click();
  await expect(page.getByTestId("page-notifications")).toBeVisible();
});

test("toolbar: without an identity the single wallet control shows the wallet name and the sidebar leads to Join DashPay", async ({ page }) => {
  await open(page, "dashpay-no-identity");
  await expect(page.getByTestId("toolbar-chip")).toHaveCount(0);
  await expect(page.getByTestId("toolbar-wallet-picker")).toContainText("Main");
  await expect(page.getByTestId("sidebar-contacts")).toHaveCount(0);
  await page.getByTestId("sidebar-joinDashPay").click();
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
});

test("toolbar: a registration in progress appears in the wallet menu", async ({ page }) => {
  await open(page, "dashpay-registering");
  await expect(page.getByTestId("toolbar-chip")).toHaveCount(0);
  await page.getByTestId("toolbar-wallet-picker").click();
  await expect(page.getByTestId("toolbar-menu-registering")).toHaveText("@alice · Registering");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("sidebar-contacts")).toHaveCount(0);
  await expect(page.getByTestId("sidebar-joinDashPay")).toBeVisible();
});

test("toolbar: a contested username appears in the wallet menu and keeps Contacts, its bell and badge", async ({ page }) => {
  await open(page, "dashpay-contest-pending");
  await expect(page.getByTestId("toolbar-chip")).toHaveCount(0);
  await page.getByTestId("toolbar-wallet-picker").click();
  await expect(page.getByTestId("toolbar-menu-profile")).toHaveText("@alice · Pending");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("sidebar-joinDashPay")).toHaveCount(0);
  await expect(page.getByTestId("sidebar-contacts-badge")).toBeVisible();
  await expect(page.getByTestId("toolbar-bell-badge")).toBeVisible();
  await page.getByTestId("sidebar-contacts").click();
  await expect(page.getByTestId("contact-row").first()).toBeVisible();
});

test("toolbar: the wallet switcher menu switches the wallet the window shows (mouse and keyboard)", async ({ page }) => {
  await open(page, "two-wallets");
  await page.getByTestId("hero").waitFor();
  const picker = page.getByTestId("toolbar-wallet-picker");
  await expect(picker).toHaveAttribute("data-wallet-id", FIXTURE_WALLET_ID);
  await selectWallet(page, { label: "Savings" });
  await expect(picker).toHaveAttribute("data-wallet-id", SECOND_WALLET_ID);
  await expect(page.getByTestId("history-empty")).toBeVisible();

  // Keyboard switching: ArrowDown opens menu, first item is Main, Enter selects it.
  await picker.focus();
  await page.keyboard.press("ArrowDown");
  const menu = page.getByTestId("toolbar-wallet-menu");
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitemradio").first()).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(menu).toHaveCount(0);
  await expect(picker).toBeFocused();
  await expect(picker).toHaveAttribute("data-wallet-id", FIXTURE_WALLET_ID);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`toolbar: wallet display name priority (user-set > DPNS > Wallet N) and axe clean (${theme})`, async ({ page }) => {
    const errors = await open(page, "dashpay-two-wallets", theme);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const w = f.world;
      const thirdId = "c3".repeat(32);
      w.wallets[0].summary = { ...w.wallets[0].summary, name: "Wallet 1", customName: null };
      w.wallets[1].summary = { ...w.wallets[1].summary, name: "Savings" };
      w.wallets.push({
        ...w.wallets[1],
        summary: { ...w.wallets[1].summary, walletId: thirdId, name: "Wallet 3", customName: null },
      });
      w.dashpayOf = {
        ...(w.dashpayOf ?? {}),
        [thirdId]: { ...w.dashpay, status: { kind: "noIdentity", reason: null }, identities: [], contacts: [], journal: [] },
      };
      f.emit({ kind: "walletCreated", network: "testnet", walletId: thirdId });
    });

    const picker = page.getByTestId("toolbar-wallet-picker");
    await expect(picker).toContainText("alice.dash");
    await expect(picker).toHaveAttribute("aria-label", /Wallet.*alice\.dash/);

    await picker.click();
    const menu = page.getByTestId("toolbar-wallet-menu");
    await expect(menu).toBeVisible();
    const options = menu.getByRole("menuitemradio");
    await expect(options).toHaveCount(3);
    await expect(options.nth(0)).toContainText("alice.dash");
    await expect(options.nth(0)).toHaveAttribute("aria-checked", "true");
    await expect(options.nth(1)).toContainText("Savings");
    await expect(options.nth(2)).toContainText("Wallet 3");

    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await options.nth(2).click();
    await expect(picker).toContainText("Wallet 3");
    expect(errors).toEqual([]);
  });
}
