import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { contrast } from "./contrast";
import { armed, authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, moveFromPlatform, openTransfer, platformMoveWhy, selectWallet, THEMES, trackPageErrors, type Theme } from "./helpers";

// The 0.1 release's renderer pieces on the fixture backend: the first-run notice, the network
// choice, Export CSV, Show Masternodes, the Experimental label and Home's three-pool balance.
// The rules are unit-tested (network/choice, format/homeBalance, history/exportCsv); here the
// screens drive them. DW_SHOTS=<dir> also writes a screenshot of each state.

const world = <T,>(page: Page, fn: (w: NonNullable<Window["__dwFixture"]>["world"]) => T) =>
  page.evaluate(`(${fn.toString()})(window.__dwFixture.world)`) as Promise<T>;

async function shot(page: Page, name: string) {
  const dir = process.env.DW_SHOTS;
  if (dir) {
    await fontsReady(page);
    await page.screenshot({ path: `${dir}/${name}.png` });
  }
}

async function open(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  return errors;
}

test.describe("copy feedback", () => {
  const clipboard = (page: Page) =>
    page.addInitScript(() => {
      Object.defineProperty(navigator, "clipboard", { value: { writeText: async (t: string) => void ((window as unknown as { __copied: string }).__copied = t) } });
    });
  for (const theme of THEMES) {
    test(`the button says Copied for a moment, and the toast stays (${theme})`, async ({ page }) => {
      await clipboard(page);
      await open(page, "funded", theme);
      await page.getByTestId("sidebar-receive").click();
      const button = page.getByTestId("receive-copy-address");
      await expect(button).toHaveText("Copy address");
      await button.click();
      await expect(button).toHaveText("✓ Copied");
      await expect(page.locator(".toast")).toHaveText("Copied");
      await shot(page, `${theme}-copy-button-copied`);
      expect(await contrast(button.locator(".copied-label"))).toBeGreaterThanOrEqual(3);
      // About 1.5 s later it is the label again.
      await expect(button).toHaveText("Copy address", { timeout: 8000 });
    });
  }

  test("an icon copy button shows the check mark and toast without moving", async ({ page }) => {
    await clipboard(page);
    await open(page, "funded");
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("shielded-receive-open").click();
    const button = page.getByRole("button", { name: "Copy Shielded address" });
    await expect(button).toBeVisible();
    await fontsReady(page);
    const before = await button.boundingBox();
    await button.click();
    await expect(button.locator(".copy-icon-check")).toHaveText("✓");
    await expect(page.locator(".toast")).toHaveText("Copied");
    expect(await button.boundingBox()).toEqual(before);
    await expect(button.locator(".copy-icon")).toBeVisible({ timeout: 8000 });
  });
});

test.describe("status bar", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`a new block while synced stays Synced, never Syncing 100% (${theme})`, async ({ page }) => {
      await open(page, "funded", theme);
      const bar = page.getByTestId("status-bar");
      await expect(bar).toContainText("Up to date");
      // The engine's reading for a new block: not caught up, every phase one block behind.
      await page.evaluate(`(() => {
        const f = window.__dwFixture;
        const s = f.world.sync;
        const tip = s.tipHeight + 1;
        f.world.sync = { ...s, caughtUp: false, activePhase: "headers", phases: s.phases.map((p) => ({ ...p, targetHeight: tip, done: false })) };
        f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
      })()`);
      await page.waitForTimeout(600);
      await expect(bar).toContainText("Up to date");
      await expect(bar).toContainText("Synced");
      await expect(bar).not.toContainText("Syncing");
      await expect(bar.locator("progress")).toHaveCount(0);
      await shot(page, `${theme}-status-bar-synced-after-block`);
    });
  }
});

test.describe("sidebar", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`Settings is the last item of the sidebar and opens Settings (${theme})`, async ({ page }) => {
      await open(page, "funded", theme);
      const settings = page.getByTestId("sidebar-settings");
      await expect(settings).toHaveText("Settings");
      // Last in the order and below the other items (the collapse toggle under it is no item).
      const last = page.getByTestId("sidebar").locator("button:not([data-testid=sidebar-toggle])").last();
      await expect(last).toHaveAttribute("data-testid", "sidebar-settings");
      const [a, b] = await Promise.all([page.getByTestId("sidebar-activity").boundingBox(), settings.boundingBox()]);
      expect(b!.y).toBeGreaterThan(a!.y);
      await shot(page, `${theme}-sidebar-settings`);
      await settings.click();
      await expect(page.getByTestId("page-settings")).toBeVisible();
      await expect(settings).toHaveAttribute("aria-current", "page");
      await shot(page, `${theme}-sidebar-settings-open`);
    });
  }
});

test.describe("incoming payment", () => {
  const pay = (page: Page, duffs: number) => page.evaluate(`window.__dwFixture.receivePayment(${duffs})`) as Promise<string>;
  for (const theme of THEMES) {
    test(`Receive says Received before the next address; the toast and the bell follow (${theme})`, async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await page.getByTestId("sidebar-receive").click();
      const address = page.getByTestId("receive-address");
      const first = (await address.textContent())!;
      await expect(page.getByTestId("receive-received")).toHaveCount(0);
      expect(await pay(page, 999_819)).toBe(first);
      // The page says what came, on the address that was paid.
      const received = page.getByTestId("receive-received");
      await expect(received).toHaveText("✓ Received 0.0099 tDASH");
      await expect(address).toHaveText(first);
      // App-wide toast, and the bell's badge.
      await expect(page.locator(".toast")).toHaveText("Received 0.0099 tDASH");
      await expect(page.getByTestId("toolbar-bell-badge")).toHaveText("1");
      await shot(page, `${theme}-received-receive-page`);
      expect(await contrast(received)).toBeGreaterThanOrEqual(4.5);
      // Then the next address.
      await expect(address).not.toHaveText(first, { timeout: 8000 });
      await expect(received).toHaveCount(0);
      // The bell lists it (no identity: its page), and opening it clears the badge.
      await page.getByTestId("toolbar-bell").click();
      await expect(page.getByTestId("bell-payment")).toContainText("Received 0.0099 tDASH");
      await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
      await shot(page, `${theme}-received-bell`);
      expect(errors).toEqual([]);
    });
  }

  test("the toast shows on any page, and the bell popover lists the payment", async ({ page }) => {
    await open(page, "dashpay-registered");
    await page.getByTestId("hero").waitFor();
    await pay(page, 150_000_000);
    await expect(page.locator(".toast")).toHaveText("Received 1.50 tDASH");
    // The identity's three unread events and the payment.
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveText("4");
    await page.getByTestId("toolbar-bell").click();
    await expect(page.getByTestId("bell-popover")).toBeVisible();
    await expect(page.getByTestId("bell-payments")).toContainText("Received 1.50 tDASH");
    await expect(page.getByTestId("bell-empty")).toHaveCount(0);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
    // A row opens the payment's detail.
    await page.getByTestId("bell-payment").click();
    await expect(page.getByTestId("tx-detail")).toBeVisible();
  });

  for (const theme of THEMES) {
    test(`no toast over the lock screen; the bell has the payment after unlocking (${theme})`, async ({ page }) => {
      await open(page, "funded", theme);
      await page.getByTestId("hero").waitFor();
      await page.getByTestId("toolbar-lock").click();
      await expect(page.getByTestId("lock-screen")).toBeVisible();
      await pay(page, 150_000_000);
      await expect(page.locator(".toast")).toHaveCount(0);
      await page.getByTestId("lock-field").fill("demo");
      await page.keyboard.press("Enter");
      await page.getByTestId("hero").waitFor();
      await expect(page.getByTestId("toolbar-bell-badge")).toHaveText("1");
      await page.getByTestId("toolbar-bell").click();
      await expect(page.getByTestId("bell-payment")).toContainText("1.50");
      await expect(page.locator(".toast")).toHaveCount(0);
      await shot(page, `${theme}-locked-payment-bell`);
    });
  }

  test("a payment to a New address says so, then moves on to the engine's address", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("sidebar-receive").click();
    const address = page.getByTestId("receive-address");
    const engines = (await address.textContent())!;
    await page.getByTestId("receive-new-address").click();
    await expect(address).not.toHaveText(engines);
    const asked = (await address.textContent())!;
    await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(asked)})`);
    await expect(page.getByTestId("receive-received")).toHaveText("✓ Received 1.50 tDASH");
    await expect(address).toHaveText(asked);
    // It does not stay on the used address: the engine's current one follows.
    await expect(address).toHaveText(engines, { timeout: 8000 });
    await expect(page.getByTestId("receive-received")).toHaveCount(0);
  });

  test("Discreet mode says nothing about the amount", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("toolbar-discreet").click();
    await pay(page, 150_000_000);
    await expect(page.locator(".toast")).toHaveText("Received a payment");
  });
});

test("a release build has no context menu on the page, and keeps a text field's", async ({ page }) => {
  await open(page, "funded");
  await page.getByTestId("hero").waitFor();
  const prevented = (selector: string) =>
    page.evaluate((sel) => {
      const el = document.querySelector(sel)!;
      const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
      el.dispatchEvent(e);
      return e.defaultPrevented;
    }, selector);
  expect(await prevented("[data-testid=hero]")).toBe(true);
  await page.getByTestId("sidebar-pay").click();
  expect(await prevented("[data-testid=pay-address]")).toBe(false);
});

test.describe("balances", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`Home shows each balance short, and the whole total on hover (${theme})`, async ({ page }) => {
      await open(page, "funded", theme);
      await expect(page.getByTestId("hero")).toContainText("32.04");
      await expect(page.getByTestId("hero")).toContainText("30.39");
      await expect(page.getByTestId("hero")).not.toContainText(/\.\d{3}/);
      await expect(page.getByTestId("hero-amount").locator(".amount")).toHaveAttribute("title", "32.04698287 tDASH");
      await shot(page, `${theme}-home-short-balance`);
    });
  }
});

test.describe("first-run notice", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`is shown once, then stays dismissed (${theme})`, async ({ page }) => {
      const errors = await open(page, "pre-release-notice", theme);
      const notice = page.getByTestId("pre-release-notice");
      await expect(notice).toBeVisible();
      await expect(notice).toContainText("DashPay Desktop is an early release");
      await expect(notice).toContainText("No third-party security audit has been done. Use small amounts only.");
      await expect(page.getByTestId("pre-release-dismiss")).toBeFocused();
      expect(await seriousAxeViolations(page)).toEqual([]);
      await shot(page, `${theme}-pre-release-notice`);
      await page.getByTestId("pre-release-dismiss").click();
      await expect(notice).toBeHidden();
      await expect.poll(() => world(page, (w) => w.settings.ui.preReleaseNoticeDismissed)).toBe(true);
      await expect(page.getByTestId("hero")).toBeVisible();
      expect(errors).toEqual([]);
    });
  }

  test("covers the Welcome screen: it keeps focus, and Welcome is inert until dismissed", async ({ page }) => {
    await open(page, "no-wallet-first-run");
    await expect(page.getByTestId("pre-release-notice")).toBeVisible();
    await expect(page.getByTestId("pre-release-dismiss")).toBeFocused();
    await expect(page.getByTestId("onboarding")).toHaveAttribute("inert", "");
    await page.getByTestId("pre-release-dismiss").click();
    await expect(page.getByTestId("onboarding")).not.toHaveAttribute("inert", "");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
  });

  test("focuses the passphrase after the notice is dismissed", async ({ page }) => {
    await open(page, "locked-first-run");
    await expect(page.getByTestId("pre-release-notice")).toBeVisible();
    await expect(page.getByTestId("lock-screen")).toHaveAttribute("inert", "");
    await expect(page.getByTestId("lock-field")).not.toBeFocused();
    await expect(page.getByTestId("pre-release-dismiss")).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("lock-field")).toBeFocused();
    await page.keyboard.type(FIXTURE_PASSPHRASE);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  });

  test("is not shown once it was dismissed", async ({ page }) => {
    await open(page, "funded");
    await expect(page.getByTestId("hero")).toBeVisible();
    await expect(page.getByTestId("pre-release-notice")).toHaveCount(0);
  });
});

test.describe("network choice", () => {
  // Row 74: a choice moves the running window to that network (`switch_network`), then the page
  // boots again on it. A window started with `--network` (or a flag of one network) only saves it.
  // `null` while the page boots again (no IPC yet, or the reload tore the context down).
  const activeNetwork = (page: Page) =>
    page
      .evaluate(async () => {
        const ipc = (window as unknown as { __TAURI_INTERNALS__?: { invoke(c: string, a: unknown): Promise<{ dirName: string } | null> } }).__TAURI_INTERNALS__;
        return ipc ? ((await ipc.invoke("active_network", {}))?.dirName ?? null) : null;
      })
      .catch(() => null);
  const toSettings = async (page: Page) => {
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  };
  type Knobs = NonNullable<NonNullable<Window["__dwFixture"]>["world"]["networkSwitch"]>;
  const setKnobs = (page: Page, knobs: Knobs) => page.evaluate((k) => void (window.__dwFixture!.world.networkSwitch = k), knobs);

  const openAdvanced = async (page: Page) => {
    const details = page.getByTestId("onboarding-advanced");
    if ((await details.getAttribute("open")) === null) await details.locator("summary").click();
  };

  for (const theme of FUNCTIONAL_THEMES) {
    test(`a damaged switch target offers recovery for that network (${theme})`, async ({ page }) => {
      const errors = await open(page, "no-wallet-mainnet", theme);
      await openAdvanced(page);
      await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "true");
      await setKnobs(page, { damaged: "testnet" });
      const testnet = page.getByTestId("onboarding-network-testnet");
      await testnet.click();
      const refusal = page.getByTestId("store-refused");
      await expect(refusal).toContainText("/home/user/.local/share/dashwallet/testnet");
      await expect(page.getByTestId("onboarding-welcome")).toHaveCount(0);
      expect(await activeNetwork(page)).toBe("mainnet");
      await shot(page, `${theme}-damaged-switch`);

      await refusal.getByRole("button", { name: "Back", exact: true }).click();
      // Still a first run: no network is open, Mainnet is the default, actions stay ready.
      await expect(page.getByTestId("onboarding-create")).toBeEnabled();
      expect(await world(page, (w) => w.pending.networkChoice?.saved)).toBe(false);
      await openAdvanced(page);
      await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "true");
      await testnet.click();
      await refusal.getByRole("button", { name: "Set up from recovery phrase" }).click();
      await expect(page.getByTestId("recover-confirm")).toContainText("/home/user/.local/share/dashwallet/testnet");
      await shot(page, `${theme}-damaged-switch-confirm`);
      await page.getByTestId("recover-confirm-confirm").click();
      await expect.poll(() => activeNetwork(page)).toBe("testnet");
      await expect(page.getByTestId("onboarding-restore")).toBeVisible();
      await expect(page.getByTestId("onboarding-create")).toHaveCount(0);
      await shot(page, `${theme}-damaged-switch-recovery`);
      expect(errors).toEqual([]);
    });
  }

  test("Welcome offers the choice under Advanced options, mainnet or testnet", async ({ page }) => {
    await open(page, "no-wallet");
    await expect(page.getByTestId("onboarding-network")).toBeHidden();
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "true");
    await shot(page, "light-onboarding-welcome");
  });

  test("a testnet launch selects the network in use and explains the next start", async ({ page }) => {
    await page.goto(fixtureUrl("no-wallet", "light", "&network=testnet"));
    await page.getByTestId("onboarding-welcome").waitFor();
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "false");
    await expect(page.getByTestId("onboarding-network-pinned")).toHaveText("Testnet is in use now. Mainnet is used from the next start.");

    await page.goto(fixtureUrl("funded", "light", "&network=testnet"));
    await page.getByTestId("hero").waitFor();
    await toSettings(page);
    await expect(page.getByTestId("settings-network-choice-testnet")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("settings-network-choice-mainnet")).toHaveAttribute("aria-checked", "false");
    await expect(page.getByTestId("settings-network-choice-pinned")).toHaveText("Testnet is in use now. Mainnet is used from the next start.");
  });

  test("Welcome on a first run: no network opens before acting; Advanced switches to Testnet and back to Mainnet", async ({ page }, info) => {
    await open(page, "no-wallet-mainnet");
    // #1867: nothing is open until the user acts; Mainnet is the default under closed Advanced
    // options and every action button works at once.
    await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
    await expect(page.getByTestId("onboarding-network-capsule")).toHaveCount(0);
    await expect(page.getByTestId("onboarding-network")).toBeHidden();
    for (const id of ["onboarding-create", "onboarding-restore", "onboarding-restore-file", "onboarding-trezor"]) {
      await expect(page.getByTestId(id)).toBeEnabled();
    }
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "open_network").length)).toBe(0);
    expect(await world(page, (w) => w.pending.networkChoice?.saved)).toBe(false);
    await shot(page, "light-onboarding-first-run");
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "false");
    // Mainnet is already the default: clicking it opens nothing.
    await page.getByTestId("onboarding-network-mainnet").click();
    await expect(page.getByTestId("network-switching")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "open_network").length)).toBe(0);
    // The switch is held: the blocking card is up and no action may go on.
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("switch_network"));
    const started = Date.now();
    await page.getByTestId("onboarding-network-testnet").click();
    // No wallet on this network: no confirmation.
    await expect(page.getByTestId("network-switch-sheet")).toHaveCount(0);
    await expect(page.getByTestId("network-switching")).toContainText("Opening Testnet…");
    await expect(page.getByTestId("onboarding-create")).toBeDisabled();
    await expect(page.getByTestId("onboarding-restore")).toBeDisabled();
    await shot(page, "light-onboarding-network-switching");
    await release.evaluate((r) => (r as () => void)());
    await expect.poll(() => activeNetwork(page)).toBe("testnet");
    await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
    await expect(page.getByTestId("onboarding-network")).toBeHidden();
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    info.annotations.push({ type: "switch-ms (fixture, choice to Create enabled, held reply included)", description: String(Date.now() - started) });
    await expect(page.getByTestId("onboarding-restore")).toBeEnabled();
    await expect(page.getByTestId("network-switching")).toHaveCount(0);
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "true");
    // A user on Testnet can go back to Mainnet before any wallet exists.
    await page.getByTestId("onboarding-network-mainnet").click();
    await expect.poll(() => activeNetwork(page)).toBe("mainnet");
    await expect(page.getByTestId("onboarding-network-capsule")).toHaveCount(0);
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("onboarding-create").click();
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
  });

  for (const [button, step] of [
    ["onboarding-create", "onboarding-choosePassphrase"],
    ["onboarding-restore", "onboarding-restorePhrase"],
    ["onboarding-restore-file", "onboarding-restoreFile"],
    ["onboarding-trezor", "onboarding-hardware"],
  ] as const) {
    test(`first run: ${button} chooses and saves Mainnet then continues to ${step}`, async ({ page }) => {
      const errors = await open(page, "no-wallet-mainnet");
      await expect(page.getByTestId(button)).toBeEnabled();
      expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "open_network").length)).toBe(0);
      expect(await world(page, (w) => w.pending.networkChoice?.saved)).toBe(false);
      await page.getByTestId(button).click();
      await expect(page.getByTestId(step)).toBeVisible();
      if (button === "onboarding-trezor") {
        await page.getByTestId("hardware-advanced").locator("summary").click();
        await expect(page.getByTestId("hardware-account-path")).toHaveText("m/44'/5'/0'");
      }
      expect(await activeNetwork(page)).toBe("mainnet");
      expect(await world(page, (w) => w.pending.networkChoice)).toEqual({ chosen: "mainnet", saved: true });
      expect(errors).toEqual([]);
    });
  }

  test("first run: a fast second click does not start twice", async ({ page }) => {
    const errors = await open(page, "no-wallet-mainnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("switch_network"));
    await page.evaluate(() => {
      (document.querySelector('[data-testid="onboarding-create"]') as HTMLButtonElement).click();
      (document.querySelector('[data-testid="onboarding-restore"]') as HTMLButtonElement).click();
    });
    await expect(page.getByTestId("network-switching")).toContainText("Opening Mainnet…");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "switch_network").length)).toBe(1);
    await release.evaluate((r) => (r as () => void)());
    await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
    await expect(page.getByTestId("onboarding-restorePhrase")).toHaveCount(0);
    expect(await world(page, (w) => w.pending.networkChoice)).toEqual({ chosen: "mainnet", saved: true });
    expect(errors).toEqual([]);
  });

  test("first run: a failed network choice shows the error and lets the user retry or pick Testnet", async ({ page }) => {
    const errors = await open(page, "no-wallet-mainnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await page.evaluate(() => window.__dwFixture!.fail("switch_network", "none"));
    await page.getByTestId("onboarding-create").click();
    await expect(page.getByTestId("onboarding-network-problem")).toBeVisible();
    await expect(page.getByTestId("onboarding-network-problem")).toContainText("could not switch networks");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    expect(await page.evaluate(() => sessionStorage.getItem("dw-onboarding-intent"))).toBeNull();
    // Retrying Create succeeds once the failure clears.
    await page.evaluate(() => window.__dwFixture!.fail("switch_network", null));
    await page.getByTestId("onboarding-create").click();
    await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
    expect(await world(page, (w) => w.pending.networkChoice)).toEqual({ chosen: "mainnet", saved: true });
    expect(errors).toEqual([]);
  });

  test("first run: after a failed action, picking Testnet stays on Welcome", async ({ page }) => {
    const errors = await open(page, "no-wallet-mainnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await page.evaluate(() => window.__dwFixture!.fail("switch_network", "none"));
    await page.getByTestId("onboarding-create").click();
    await expect(page.getByTestId("onboarding-network-problem")).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.fail("switch_network", null));
    await openAdvanced(page);
    await page.getByTestId("onboarding-network-testnet").click();
    await expect.poll(() => activeNetwork(page)).toBe("testnet");
    await expect(page.getByTestId("onboarding-welcome")).toBeVisible();
    await expect(page.getByTestId("onboarding-choosePassphrase")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  for (const [button, step] of [
    ["onboarding-create", "onboarding-choosePassphrase"],
    ["onboarding-restore", "onboarding-restorePhrase"],
    ["onboarding-restore-file", "onboarding-restoreFile"],
    ["onboarding-trezor", "onboarding-hardware"],
  ] as const) {
    test(`first run: Testnet whose choice could not be saved stays Testnet for ${button}`, async ({ page }) => {
      const errors = await open(page, "no-wallet-mainnet");
      await expect(page.getByTestId("onboarding-create")).toBeEnabled();
      await setKnobs(page, { saveFails: true });
      await openAdvanced(page);
      await page.getByTestId("onboarding-network-testnet").click();
      await expect.poll(() => activeNetwork(page)).toBe("testnet");
      await expect(page.locator(".toast")).toContainText("The network choice could not be saved.");
      await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
      await openAdvanced(page);
      await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "true");
      await setKnobs(page, {});
      await page.getByTestId(button).click();
      await expect(page.getByTestId(step)).toBeVisible();
      if (button === "onboarding-trezor") {
        await page.getByTestId("hardware-advanced").locator("summary").click();
        await expect(page.getByTestId("hardware-account-path")).toHaveText("m/44'/1'/0'");
      }
      expect(await activeNetwork(page)).toBe("testnet");
      expect(await world(page, (w) => w.pending.networkChoice)).toEqual({ chosen: "testnet", saved: true });
      expect(errors).toEqual([]);
    });
  }

  test("first run: an action whose Mainnet choice could not be saved says so", async ({ page }) => {
    const errors = await open(page, "no-wallet-mainnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await setKnobs(page, { saveFails: true });
    await page.getByTestId("onboarding-create").click();
    await expect(page.locator(".toast")).toContainText("The network choice could not be saved.");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    expect(await activeNetwork(page)).toBe("mainnet");
    expect(errors).toEqual([]);
  });

  test("a Welcome action left over by a first run is dropped once a wallet shows", async ({ page }) => {
    await open(page, "returning-no-choice-mainnet");
    await expect(page.getByTestId("lock-screen").or(page.getByTestId("hero"))).toBeVisible();
    await page.evaluate(() => sessionStorage.setItem("dw-onboarding-intent", "mainnet:create"));
    await page.reload();
    await expect(page.getByTestId("lock-screen").or(page.getByTestId("hero"))).toBeVisible();
    await expect.poll(() => page.evaluate(() => sessionStorage.getItem("dw-onboarding-intent"))).toBeNull();
  });

  test("a returning user whose build saved no choice opens the network as before (#1867)", async ({ page }) => {
    const errors = await open(page, "returning-no-choice-mainnet");
    await expect(page.getByTestId("lock-screen").or(page.getByTestId("hero"))).toBeVisible();
    await expect(page.getByTestId("onboarding-welcome")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "open_network").length)).toBeGreaterThan(0);
    expect(errors).toEqual([]);
  });

  test("measures a switch from the choice to Create enabled", async ({ page }, info) => {
    await open(page, "no-wallet-mainnet");
    await openAdvanced(page);
    const started = Date.now();
    await page.getByTestId("onboarding-network-testnet").click();
    await expect.poll(() => activeNetwork(page), { intervals: [20] }).toBe("testnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "true");
    const ms = Date.now() - started;
    info.annotations.push({ type: "switch-ms (fixture, choice to Create enabled)", description: String(ms) });
    console.log(`row74 switch-ms ${info.project.name} ${ms}`);
  });

  test("Settings asks first on a network with a wallet, then switches the window, and back", async ({ page }) => {
    const errors = await open(page, "funded");
    await toSettings(page);
    await expect(page.getByTestId("settings-network-choice-testnet")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("settings-network-choice-mainnet").click();
    const sheet = page.getByTestId("network-switch-sheet");
    await expect(sheet).toContainText("Switch to Mainnet?");
    await expect(sheet).toContainText("DashPay Desktop locks this wallet and opens Mainnet. Unsent payments are dropped. Your Testnet wallet stays on this computer.");
    await expect(page.getByTestId("network-switch-pending")).toHaveCount(0);
    await shot(page, "light-settings-network-confirm");
    // Cancel changes nothing.
    await sheet.getByRole("button", { name: "Cancel" }).click();
    await expect(sheet).toHaveCount(0);
    expect(await activeNetwork(page)).toBe("testnet");
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect.poll(() => activeNetwork(page)).toBe("mainnet");
    // This data directory has no mainnet wallet: Welcome, on Mainnet, and Create goes on.
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await openAdvanced(page);
    await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "true");
    expect(await world(page, (w) => w.pending.networkChoice)).toEqual({ chosen: "mainnet", saved: true });
    // Back to Testnet (no wallet here, so no confirmation): its wallet is there, locked.
    await page.getByTestId("onboarding-network-testnet").click();
    await expect.poll(() => activeNetwork(page)).toBe("testnet");
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("the confirmation says unfinished transfers and locks stay on the network", async ({ page }) => {
    await open(page, "recovery-one");
    await toSettings(page);
    await page.getByTestId("settings-network-choice-mainnet").click();
    await expect(page.getByTestId("network-switch-pending")).toHaveText(
      "Pending transfers stay on Testnet and finish after you switch back.",
    );
    await shot(page, "light-settings-network-confirm-pending");
  });

  test("a busy network refuses the switch and says what to wait for, under a picker that stays put", async ({ page }) => {
    await open(page, "funded");
    await toSettings(page);
    const mainnet = page.getByTestId("settings-network-choice-mainnet");
    // Across, where a long refusal used to push it: the card's own width, not the line's.
    const across = async () => {
      const box = await mainnet.boundingBox();
      return box && { x: box.x, width: box.width };
    };
    const before = await across();
    await setKnobs(page, { busy: { flows: ["registration", "topUp"], mixing: true, broadcast: true } });
    await mainnet.click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.getByTestId("settings-network-choice-problem")).toHaveText(
      "Wait for the payment, username registration and identity balance top-up to finish, or stop mixing, before switching networks.",
    );
    expect(await across()).toEqual(before);
    await expect(page.getByTestId("network-switching")).toHaveCount(0);
    await expect(page.getByTestId("settings-network-choice-testnet")).toHaveAttribute("aria-checked", "true");
    expect(await activeNetwork(page)).toBe("testnet");
    await shot(page, "light-settings-network-busy");
    await setKnobs(page, { busy: { flows: [], mixing: true, broadcast: false } });
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.getByTestId("settings-network-choice-problem")).toHaveText("Stop mixing before switching networks.");
  });

  test("close's own refusals have their own words", async ({ page }) => {
    await open(page, "funded");
    await toSettings(page);
    await setKnobs(page, { closeRefused: "wallet" });
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.getByTestId("settings-network-choice-problem")).toHaveText("A wallet is still opening. Switch networks once it is open.");
    await setKnobs(page, { closeRefused: "shielded_spend_unresolved" });
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.getByTestId("settings-network-choice-problem")).toHaveText("A Shielded payment from this wallet hasn't settled yet, so you can't switch networks now. This usually clears once it's confirmed.");
    await setKnobs(page, { closeRefused: "transfer_preparing" });
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.getByTestId("settings-network-choice-problem")).toHaveText("A transfer in one of your wallets is still being prepared. Try again when it's done.");
    expect(await activeNetwork(page)).toBe("testnet");
  });

  test("a switch's card covers the window: menu commands and shortcuts are ignored, and links wait", async ({ page }) => {
    await open(page, "funded");
    await toSettings(page);
    await page.getByTestId("settings-network-choice-mainnet").click();
    await expect(page.getByTestId("network-switch-confirm")).toBeEnabled();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("switch_network"));
    await page.getByTestId("network-switch-confirm").click();
    const card = page.getByTestId("network-switching");
    await expect(card).toContainText("Opening Mainnet…");
    const takes = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "take_links").length);
    const taken = await takes();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.shellCommand({ kind: "navigate", route: "home" });
      f.shellCommand({ kind: "addWallet" });
      f.shellCommand({ kind: "about" });
      f.deliverLinks([{ kind: "rejected", reason: { kind: "notALink" } }]);
    });
    await page.keyboard.press("Control+2");
    await page.waitForTimeout(300);
    await expect(card).toBeVisible();
    await expect(page.getByTestId("settings-network-choice")).toBeVisible();
    await expect(page.getByTestId("page-home")).toHaveCount(0);
    await expect(page.getByTestId("onboarding-create")).toHaveCount(0);
    await expect(page.getByRole("dialog")).toHaveCount(1);
    expect(await takes()).toBe(taken);
    await release.evaluate((r) => r());
    await expect.poll(() => activeNetwork(page)).toBe("mainnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
  });

  // Row 74 r2: a link take asked for just before the switch, its reply arriving while the switch
  // runs. Neither applied under the card nor lost: opened once the switch is refused, and on the
  // network it was taken for only.
  const takeHeldAcrossSwitch = async (page: Page, knobs: Knobs = {}) => {
    await toSettings(page);
    await setKnobs(page, knobs);
    await page.getByTestId("settings-network-choice-mainnet").click();
    await expect(page.getByTestId("network-switch-confirm")).toBeEnabled();
    const takes = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "take_links").length);
    const taken = await takes();
    const releaseTake = await page.evaluateHandle(() => window.__dwFixture!.hold("take_links"));
    await page.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "scanQr" }]));
    await expect.poll(takes).toBe(taken + 1);
    const releaseSwitch = await page.evaluateHandle(() => window.__dwFixture!.hold("switch_network"));
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.getByTestId("network-switching")).toContainText("Opening Mainnet…");
    await releaseTake.evaluate((r) => r());
    await expect.poll(() => page.evaluate(() => sessionStorage.getItem("dw-links-held-by-switch"))).not.toBeNull();
    await expect(page.getByTestId("page-pay")).toHaveCount(0);
    await expect(page.getByTestId("settings-network-choice")).toBeVisible();
    await releaseSwitch.evaluate((r) => r());
  };

  test("a link taken just before a switch that is refused opens once it is", async ({ page }) => {
    await open(page, "funded");
    await takeHeldAcrossSwitch(page, { busy: { flows: [], mixing: true, broadcast: false } });
    await expect(page.getByTestId("network-switching")).toHaveCount(0);
    await expect(page.getByTestId("page-pay")).toBeVisible();
    expect(await activeNetwork(page)).toBe("testnet");
  });

  test("a link taken just before a switch that goes through is not opened on the other network", async ({ page }) => {
    await open(page, "funded");
    await takeHeldAcrossSwitch(page);
    await expect.poll(() => activeNetwork(page)).toBe("mainnet");
    await expect(page.locator(".toast")).toContainText(
      "A link for Testnet arrived during the switch and wasn't opened. Open it again.",
    );
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await expect(page.getByTestId("page-pay")).toHaveCount(0);
  });

  test("a question asked again waits for its own transfer reads, and a read that fails gives the warning", async ({ page }) => {
    trackPageErrors(page);
    await open(page, "funded");
    await toSettings(page);
    const sheet = page.getByTestId("network-switch-sheet");
    const confirm = page.getByTestId("network-switch-confirm");
    const checking = page.getByTestId("network-switch-checking");
    await page.getByTestId("settings-network-choice-mainnet").click();
    await expect(confirm).toBeEnabled();
    await expect(page.getByTestId("network-switch-pending")).toHaveCount(0);
    await sheet.getByRole("button", { name: "Cancel" }).click();
    await expect(sheet).toHaveCount(0);
    // Asked again: one read is held, another fails.
    const releaseRead = await page.evaluateHandle(() => window.__dwFixture!.hold("unfinished_transfers"));
    await page.evaluate(() => window.__dwFixture!.fail("credits_pending_top_ups", "none"));
    await page.getByTestId("settings-network-choice-mainnet").click();
    await expect(checking).toHaveText("Checking for pending transfers…");
    await armed(confirm);
    await expect(confirm).toBeDisabled();
    await releaseRead.evaluate((r) => r());
    await expect(page.getByTestId("network-switch-pending")).toBeVisible();
    await expect(checking).toHaveCount(0);
    await expect(confirm).toBeEnabled();
  });

  test("the question waits for the wallet list and the transfer reads before Switch works", async ({ page }) => {
    trackPageErrors(page);
    await page.goto(fixtureUrl("recovery-one", "light", "&hold=list_wallets"));
    await toSettings(page);
    await page.getByTestId("settings-network-choice-mainnet").click();
    const confirm = page.getByTestId("network-switch-confirm");
    const checking = page.getByTestId("network-switch-checking");
    const switched = () => page.evaluate(() => window.__dwFixture!.calls.includes("switch_network"));
    await expect(checking).toHaveText("Checking for pending transfers…");
    await armed(confirm);
    await expect(confirm).toBeDisabled();
    await confirm.click({ force: true });
    // The list arrives; one transfer read is still out.
    const releaseRead = await page.evaluateHandle(() => window.__dwFixture!.hold("unfinished_transfers"));
    await page.evaluate(() => window.__dwFixture!.release("list_wallets"));
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("unfinished_transfers"))).toBe(true);
    await expect(checking).toBeVisible();
    await armed(confirm);
    await expect(confirm).toBeDisabled();
    await confirm.click({ force: true });
    await page.waitForTimeout(200);
    expect(await switched()).toBe(false);
    await expect(page.getByTestId("network-switch-sheet")).toBeVisible();
    await releaseRead.evaluate((r) => r());
    await expect(page.getByTestId("network-switch-pending")).toBeVisible();
    await expect(checking).toHaveCount(0);
    await expect(confirm).toBeEnabled();
  });

  test("a transfer read that fails gives the warning", async ({ page }) => {
    trackPageErrors(page);
    await page.goto(fixtureUrl("funded", "light", "&fail=credits_pending_top_ups:none"));
    await toSettings(page);
    await page.getByTestId("settings-network-choice-mainnet").click();
    await expect(page.getByTestId("network-switch-pending")).toHaveText(
      "Pending transfers stay on Testnet and finish after you switch back.",
    );
    await expect(page.getByTestId("network-switch-confirm")).toBeEnabled();
  });

  test("a switch that fails and rolls back boots again on the old network, with a note", async ({ page }) => {
    await open(page, "funded");
    await toSettings(page);
    await setKnobs(page, { fail: { rolledBack: true } });
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.locator(".toast")).toContainText("Mainnet did not open. DashPay Desktop is back on Testnet.");
    expect(await activeNetwork(page)).toBe("testnet");
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    expect(await world(page, (w) => w.pending.networkChoice?.chosen)).toBe("testnet");
  });

  test("a switch whose way back fails too leaves StorageInUse's Restart", async ({ page }) => {
    await open(page, "funded");
    await toSettings(page);
    await setKnobs(page, { fail: { rolledBack: false } });
    await page.getByTestId("settings-network-choice-mainnet").click();
    await page.getByTestId("network-switch-confirm").click();
    await expect(page.locator(".toast")).toContainText("Mainnet did not open, and neither did Testnet again.");
    await expect(page.getByTestId("storage-in-use")).toContainText("DashPay Desktop is still closing your wallet data");
    await expect(page.getByTestId("storage-in-use-retry")).toHaveCount(0);
    await shot(page, "light-network-switch-none-open");
    await page.getByTestId("storage-in-use-restart").click();
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    expect(await activeNetwork(page)).toBe("testnet");
  });

  test("a switch whose choice could not be saved says so on the new network", async ({ page }) => {
    await open(page, "no-wallet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    await setKnobs(page, { saveFails: true });
    await openAdvanced(page);
    await page.getByTestId("onboarding-network-mainnet").click();
    await expect.poll(() => activeNetwork(page)).toBe("mainnet");
    await expect(page.locator(".toast")).toContainText("The network choice could not be saved.");
    expect(await world(page, (w) => w.pending.networkChoice?.chosen)).toBe("testnet");
  });

  test("a window started with --network only saves the choice", async ({ page }) => {
    await open(page, "network-pinned");
    await toSettings(page);
    await expect(page.getByTestId("settings-network-choice-pinned")).toContainText("Regtest is in use now. Mainnet is used from the next start.");
    await expect(page.getByTestId("settings-network-choice-mainnet")).toHaveAttribute("aria-checked", "false");
    await expect(page.getByTestId("settings-network-choice-testnet")).toHaveAttribute("aria-checked", "false");
    await page.getByTestId("settings-network-choice-testnet").click();
    // Saved for the next start, no confirmation and no switch.
    await expect(page.getByTestId("settings-network-choice-testnet")).toHaveAttribute("aria-checked", "false");
    await expect(page.getByTestId("network-switch-sheet")).toHaveCount(0);
    expect(await world(page, (w) => w.pending.networkChoice)).toEqual({ chosen: "testnet", saved: true });
    expect(await activeNetwork(page)).toBe("regtest");
    await expect(page.getByTestId("settings-network-name")).toBeVisible();
  });

  test("a late event of the network the window left paints nothing", async ({ page }) => {
    await open(page, "no-wallet");
    await openAdvanced(page);
    await page.getByTestId("onboarding-network-mainnet").click();
    await expect.poll(() => activeNetwork(page)).toBe("mainnet");
    await expect(page.getByTestId("onboarding-create")).toBeEnabled();
    const before = await page.evaluate(() => ({ calls: window.__dwFixture!.calls.length, text: document.body.innerText }));
    // What the testnet session's last command and close would send, arriving after the reboot.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.emit({ kind: "sessionClosed", network: "testnet" });
      f.emit({ kind: "vaultLockState", network: "testnet", state: "locked" });
      f.emit({ kind: "walletCreated", network: "testnet", walletId: "late" });
      f.emit({ kind: "notice", network: "testnet", code: "spvError", detail: "late" });
    });
    await page.waitForTimeout(700);
    const after = await page.evaluate(() => ({ calls: window.__dwFixture!.calls.length, text: document.body.innerText }));
    expect(after).toEqual(before);
  });

  test("Add a wallet does not offer the network choice", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "addWallet" }));
    await expect(page.getByTestId("onboarding-create")).toBeVisible();
    await expect(page.getByTestId("onboarding-network")).toHaveCount(0);
    await expect(page.getByTestId("onboarding-advanced")).toHaveCount(0);
  });
});

test.describe("Export CSV", () => {
  test("saves the history through the file dialog", async ({ page }) => {
    const errors = await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await shot(page, "light-activity-export");
    const filters = page.getByTestId("tx-filter-bar");
    const before = await filters.boundingBox();
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect(page.locator(".toast-host")).toContainText("Exported to ");
    expect(await filters.boundingBox()).toEqual(before);
    const saved = await world(page, (w) => w.tools.files.saved);
    expect(saved).toHaveLength(1);
    expect(saved[0].purpose).toBe("historyCsv");
    expect(saved[0].path).toMatch(/DashPay Desktop history \d{4}-\d{2}-\d{2}\.csv$/);
    const csv = await page.evaluate((b64) => atob(b64), saved[0].data);
    expect(csv.split("\n")[0]).toBe('"Confirmed","Date","Type","Label","Address","Amount (DASH)","ID"');
    expect(csv.split("\n").length).toBeGreaterThan(5);
    expect(errors).toEqual([]);
  });

  test("exports only what the filters select", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect(page.locator(".toast-host")).toContainText("Exported to ");
    await page.getByTestId("tx-category-received").click();
    await expect(page.getByTestId("tx-footer")).toBeVisible();
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect.poll(() => world(page, (w) => w.tools.files.saved.length)).toBe(2);
    const [all, received] = await world(page, (w) => w.tools.files.saved.map((f) => f.data));
    const lines = (b64: string) => page.evaluate((s) => atob(s).split("\n").length, b64);
    expect(await lines(received)).toBeLessThan(await lines(all));
  });

  test("a failed export stays in an alert until the retry; a wallet switch drops it", async ({ page }) => {
    await open(page, "dashpay-two-wallets");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    const alert = page.getByTestId("toast-alert-text");
    const failSave = (on: boolean) => page.evaluate((o) => window.__dwFixture!.fail("save_file_as", o ? "call" : null), on);
    await failSave(true);
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect(alert).toContainText("The history could not be exported.");
    // The retry clears it, and its result is the toast.
    await failSave(false);
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect(page.locator(".toast-host")).toContainText("Exported to ");
    await expect(alert).toHaveCount(0);

    await failSave(true);
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect(alert).toContainText("The history could not be exported.");
    await selectWallet(page, { index: 1 });
    await expect(alert).toHaveCount(0);
  });

  test("an alert never covers a sheet: Confirm's Total, Send and Cancel stay clear at 920×620", async ({ page }) => {
    await page.setViewportSize({ width: 920, height: 620 });
    await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await page.evaluate(() => window.__dwFixture!.fail("save_file_as", "call"));
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    const alert = page.getByTestId("toast-alert");
    await expect(alert).toBeVisible();

    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill("yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd");
    await page.getByTestId("pay-amount").fill("0.5");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expect(alert).toHaveCount(1);
    await expect(alert).toBeHidden();
    // What is on top at the middle of each control is the control itself.
    const onTop = (testId: string) =>
      page.getByTestId(testId).evaluate((el) => {
        el.scrollIntoView({ block: "nearest" });
        const r = el.getBoundingClientRect();
        return el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
      });
    for (const id of ["pay-confirm-total", "pay-confirm-passphrase", "pay-confirm-send", "pay-confirm-cancel"]) expect(await onTop(id), id).toBe(true);
    await page.getByTestId("pay-confirm-cancel").click({ trial: true });
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click({ trial: true });

    // Closing the sheet brings the alert back.
    await page.getByTestId("pay-confirm-cancel").click();
    await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
    await expect(alert).toBeVisible();
  });

  test("an alert raised while a sheet is open shows over it; a sheet opened after it hides it", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("save_file_as"));
    await page.evaluate(() => window.__dwFixture!.fail("save_file_as", "call"));
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "about" }));
    const about = page.getByTestId("about");
    await expect(about).toBeVisible();
    await release.evaluate((resume) => resume());
    const alert = page.getByTestId("toast-alert");
    await expect(alert).toBeVisible();
    await expect(page.getByRole("alert")).toContainText("The history could not be exported.");

    await page.keyboard.press("Escape");
    await expect(about).toHaveCount(0);
    await expect(alert).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "about" }));
    await expect(about).toBeVisible();
    await expect(alert).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(about).toHaveCount(0);
    await expect(alert).toBeVisible();
  });

  test("a cancelled dialog says nothing", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await page.evaluate(() => (window.__dwFixture!.world.tools.files.saveDir = null));
    // Every toast or alert the export shows, however briefly.
    await page.evaluate(() => {
      const said: string[] = [];
      (window as unknown as { __toastsSaid: string[] }).__toastsSaid = said;
      new MutationObserver((records) => {
        for (const r of records) for (const n of r.addedNodes) said.push(n.textContent ?? "");
      }).observe(document.querySelector(".toast-stack")!, { childList: true, subtree: true, characterData: true });
    });
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-run").click();
    await expect(page.getByTestId("tx-export-csv")).toBeEnabled();
    await expect.poll(() => world(page, (w) => w.tools.files.dialogs.length)).toBe(1);
    expect(await page.evaluate(() => (window as unknown as { __toastsSaid: string[] }).__toastsSaid)).toEqual([]);
    await expect(page.locator(".toast-stack")).toHaveText("");
    expect(await world(page, (w) => w.tools.files.dialogs.length)).toBe(1);
    expect(await world(page, (w) => w.tools.files.saved.length)).toBe(0);
  });
});

test.describe("Show Masternodes", () => {
  test("Auto hides Masternodes from a wallet without any, Off sends the route home, On shows it", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("sidebar-masternodes")).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "masternodes" }));
    await expect(page.getByTestId("page-masternodes")).toHaveCount(0);
    await expect(page.getByTestId("page-home")).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await expect(page.getByTestId("settings-show-masternodes-auto")).toHaveAttribute("aria-pressed", "true");
    await page.getByTestId("settings-show-masternodes-on").click();
    await page.getByTestId("settings-governance-turn-on").click();
    await expect(page.getByTestId("sidebar-masternodes")).toBeVisible();
    await page.getByTestId("settings-show-masternodes-off").click();
    await expect(page.getByTestId("sidebar-masternodes")).toHaveCount(0);
    await page.getByTestId("settings-show-masternodes-auto").click();
    await expect(page.getByTestId("sidebar-masternodes")).toHaveCount(0);
    expect(await world(page, (w) => w.settings.ui.masternodesItem)).toBe("auto");
  });

  test("Auto shows it for a wallet with masternodes, and Off hides it", async ({ page }) => {
    await open(page, "mn-list");
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await page.getByTestId("settings-show-masternodes-auto").click();
    await expect(page.getByTestId("sidebar-masternodes")).toBeVisible();
    await page.getByTestId("settings-show-masternodes-off").click();
    await expect(page.getByTestId("sidebar-masternodes")).toHaveCount(0);
    await expect(page.getByTestId("status-governance")).toHaveCount(0);
  });

  test("Auto shows it for a proposal in progress, and Off hides it", async ({ page }) => {
    // `governance-proposal-only`: a confirming proposal is the wallet's only masternode work.
    await open(page, "governance-proposal-only");
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await page.getByTestId("settings-show-masternodes-auto").click();
    await expect(page.getByTestId("sidebar-masternodes")).toBeVisible();
    await page.getByTestId("settings-show-masternodes-off").click();
    await expect(page.getByTestId("sidebar-masternodes")).toHaveCount(0);
    await expect(page.getByTestId("status-governance")).toHaveCount(0);
  });
});

test.describe("CoinJoin carries no Experimental label", () => {
  test("not in the sidebar, on its page, on Home's card or in its settings", async ({ page }) => {
    await open(page, "funded");
    await expect(page.getByTestId("sidebar-coinJoin")).toHaveText("CoinJoin");
    await expect(page.getByTestId("sidebar-coinJoin-experimental")).toHaveCount(0);
    await shot(page, "light-sidebar-coinjoin");
    await expect(page.getByTestId("coinjoin-card-experimental")).toHaveCount(0);
    await page.getByTestId("sidebar-coinJoin").click();
    await expect(page.getByTestId("page-coinJoin").locator("h1")).toHaveText("CoinJoin");
    await expect(page.getByTestId("coinjoin-experimental")).toHaveCount(0);
    await shot(page, "light-coinjoin-page");
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await expect(page.getByTestId("settings-tabs-coinjoin")).toHaveText("CoinJoin");
  });

  for (const theme of FUNCTIONAL_THEMES) {
    test(`the CoinJoin item is as tall as the other sidebar items (${theme})`, async ({ page }) => {
      await open(page, "funded", theme);
      await page.getByTestId("sidebar-coinJoin").click();
      await expect(page.getByTestId("sidebar-coinJoin")).toHaveAttribute("aria-current", "page");
      const height = async (id: string) => (await page.getByTestId(id).boundingBox())!.height;
      expect(await height("sidebar-coinJoin")).toBe(await height("sidebar-home"));
      expect(await height("sidebar-coinJoin")).toBe(await height("sidebar-activity"));
    });
  }
});

/** Transfer to Platform opens with nothing holding it back; then closed. */
async function expectFundOpens(page: Page) {
  await openTransfer(page, "coreToPlatform");
  await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
  await expect(page.getByTestId("transfer-amount")).toBeEnabled();
  await page.getByTestId("transfer-cancel").click();
}

test.describe("Move to Dash wallet", () => {
  test("quotes, asks for approval, moves everything and shows it in Activity", async ({ page }) => {
    const errors = await open(page, "funded");
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    await shot(page, "light-home-platform-card");
    await moveFromPlatform(page);
    await expect(page.getByTestId("platform-move-quote")).toBeVisible();
    await expect(page.getByTestId("platform-move-quote-duffs")).toContainText("0.39998");
    await expect(page.getByTestId("platform-move-quote-to").locator("bdi")).toHaveAttribute("title", /^y/);
    await shot(page, "light-platform-move-quote");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("platform-move-go").click();
    await expect(page.getByTestId("grant-sheet")).toBeVisible();
    await authorize(page, "pending");
    await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
    await shot(page, "light-platform-move-done");
    await page.getByTestId("platform-move-done").click();
    await expect(page.getByTestId("platform-card-amount")).toHaveCount(0);
    // An empty Platform is not offered as Transfer's source.
    expect(await platformMoveWhy(page)).toBeNull();
    await expectFundOpens(page);
    await expect(page.getByTestId("breakdown-platform")).toHaveCount(0);
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.getByText("Withdraw", { exact: true })).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("Move to Dash wallet warns when most of the balance goes to the fee", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await world(page, (w) => { w.pending.platform!.addresses = [{ address: w.pending.platform!.addresses[0].address, credits: "3000000" }]; });
    await moveFromPlatform(page);
    await expect(page.getByTestId("platform-move-fee-warning")).toHaveText("Most of this goes to fees.");
  });

  test("says so when Platform's answer did not settle it", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextMove = "pending"));
    await moveFromPlatform(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.locator(".toast")).toHaveText("Sending…");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await expect(page.getByTestId("platform-card")).toHaveCount(0);
    expect(await platformMoveWhy(page)).toContain("This transfer is already in progress.");
    await shot(page, "light-platform-move-pending-card");
    // After a restart the card follows Activity's record.
    await page.evaluate(() => window.__dwFixture!.relaunch());
    await page.getByTestId("lock-field").fill("demo");
    await page.keyboard.press("Enter");
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("platform-card")).toHaveCount(0);
    expect(await platformMoveWhy(page)).toContain("This transfer is already in progress.");
    await openTransfer(page, "platformToCore");
    await page.getByTestId("platform-move-view").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await page.getByTestId("tx-list").waitFor();
    // The move settles; Home no longer holds anything back.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const p = f.world.pending.platform!;
      p.activity = p.activity.map((a) => (a.kind === "moveToCore" ? { ...a, state: "done" as const, mayLand: false } : a));
      p.addresses = [];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
    });
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("platform-card-amount")).toHaveCount(0);
    // An empty Platform is not offered as Transfer's source.
    expect(await platformMoveWhy(page)).toBeNull();
    await expectFundOpens(page);
  });

  test("a pending move that settles while Home is shown frees the card again", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextMove = "pending"));
    await moveFromPlatform(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.locator(".toast")).toHaveText("Sending…");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    // Activity settles the move after the sheet closes.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const p = f.world.pending.platform!;
      p.activity = p.activity.map((a) => (a.kind === "moveToCore" ? { ...a, state: "done" as const, mayLand: false } : a));
      p.addresses = [];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
    });
    await expect(page.getByTestId("platform-card-amount")).toHaveCount(0);
    // An empty Platform is not offered as Transfer's source.
    expect(await platformMoveWhy(page)).toBeNull();
    await expectFundOpens(page);
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  });

  test("shows a refusal and can be closed", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.nextMove = "refused"));
    await moveFromPlatform(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("platform-move-refusal")).toContainText("Dash Platform did not answer");
    await page.getByTestId("platform-move-close").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await moveFromPlatform(page);
    await expect(page.getByTestId("platform-move-go")).toBeEnabled();
  });

  test("offers nothing without Platform funds, or without the command", async ({ page }) => {
    await open(page, "pools-absent");
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("platform-card")).toHaveCount(0);
  });
});

test.describe("Platform activity in Activity", () => {
  test("mixes Platform rows into the list with a tag, and each opens its details", async ({ page }) => {
    const errors = await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    const rows = page.locator('[data-txid^="platform:"]');
    await expect(rows).toHaveCount(2);
    await expect(rows.first()).toContainText("Received on Platform");
    await expect(rows.first()).toContainText("Platform");
    await expect(page.locator('button[data-txid^="platform:"]')).toHaveCount(2);
    await shot(page, "light-activity-platform");
    expect(await seriousAxeViolations(page)).toEqual([]);
    // Only under "All": a type filter is the Core engine's.
    await page.getByTestId("tx-category-sent").click();
    await expect(page.locator('[data-txid^="platform:"]')).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("leaves them out when the command is absent", async ({ page }) => {
    await open(page, "pools-absent");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.locator('[data-txid^="platform:"]')).toHaveCount(0);
  });
});

const shielded = (page: Page, fn: string) => page.evaluate(`(${fn})(window.__dwFixture.world.pending.shielded)`);

/** A Shielded address of the fixture's network. */
const SHIELDED_TO = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

/** `send` is Pay with Shielded picked in From and `amount` typed; the others Transfer's routes. */
async function amountStep(page: Page, action: "add" | "out" | "send", amount: string) {
  if (action === "send") {
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill(amount);
    return;
  }
  await openTransfer(page, action === "add" ? "coreToShielded" : "shieldedToCore");
  await page.getByTestId("transfer-amount").fill(amount);
}

test.describe("Shielded", () => {
  test("shows Shielded in the header and Transfer in the shortcuts", async ({ page }) => {
    const errors = await open(page, "funded");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    await expect(page.getByTestId("shielded-card")).toHaveCount(0);
    await expect(page.getByTestId("shortcut-transfer")).toBeEnabled();
    await shot(page, "light-home-shielded-card");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test("Receive shows the address, its QR and a copy button", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("shielded-receive-open").click();
    await expect(page.getByTestId("shielded-receive-address")).toContainText("tdash1zq0k8y");
    await expect(page.getByTestId("shielded-receive-qr")).toBeVisible();
    await expect(page.getByRole("button", { name: "Copy Shielded address" })).toBeVisible();
    await shot(page, "light-shielded-receive");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("receive-select-dash").click();
    await expect(page.getByTestId("shielded-receive-qr")).toHaveCount(0);
  });

  test("Add to Shielded quotes the lock, asks for approval and grows the balance", async ({ page }) => {
    await open(page, "funded");
    await amountStep(page, "add", "0.001");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote-total")).toContainText("0.00101");
    await expect(page.getByTestId("shielded-quote-gain")).toContainText("0.0009 ");
    // Every fee the quote reports is shown, and the debit reconciles with the credit.
    await expect(page.getByTestId("shielded-quote-fee")).toContainText("0.00001 ");
    await expect(page.getByTestId("shielded-quote-pool-fee")).toContainText("0.0001 ");
    const amountOf = async (id: string) => Math.round(parseFloat(((await page.getByTestId(id).textContent()) ?? "").replace(/[^0-9.]/g, "")) * 1e8);
    expect(await amountOf("shielded-quote-total")).toBe(
      (await amountOf("shielded-quote-fee")) + (await amountOf("shielded-quote-pool-fee")) + (await amountOf("shielded-quote-gain")),
    );
    await shot(page, "light-shielded-add-quote");
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    await page.getByTestId("shielded-done").click();
    // 1.25 plus the lock less the pool's fee, DASH.
    await expect.poll(() => shielded(page, `(s) => s.balance`)).toBe("125090000000");
  });

  test("a lock that is not applied is finished from the card", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await shielded(page, `(s) => (s.shield = "proofWaiting")`);
    await amountStep(page, "add", "0.001");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.locator(".toast")).toHaveText("Sending…");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    // Pending on Shielded's row, no card; once its proof is in, the sheet's Finish asks (every payment asks here).
    const caption = page.getByTestId("breakdown-shielded").locator(".breakdown-subtitle");
    await expect(caption).toHaveText(/pending$/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    await shielded(page, `(s) => (s.pendingShields = s.pendingShields.map((p) => ({ ...p, proved: true })))`);
    await page.evaluate(() => window.__dwFixture!.emit({ kind: "eventsOverflowed" }));
    await page.getByTestId("breakdown-shielded").click();
    await authorize(page, page.getByTestId("pending-finish"));
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    await page.getByTestId("shielded-done").click();
    await expect(caption).not.toHaveText(/pending/);
  });

  test("Pay from Shielded tells the proof takes a while, refuses a bad address and sends", async ({ page }) => {
    await open(page, "funded");
    await amountStep(page, "send", "0.5");
    // Pay to checks the address before anything is quoted.
    await page.getByTestId("pay-address").fill("yNotAShieldedAddress");
    await expect(page.getByTestId("pay-address")).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_send_quote").length)).toBe(0);
    await page.getByTestId("pay-address").fill(SHIELDED_TO);
    await page.getByTestId("pay-shielded-memo").fill("Lunch");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("shielded-quote-to")).toHaveText(SHIELDED_TO);
    await expect(page.getByTestId("shielded-quote-memo")).toHaveText("Lunch");
    await expect(page.getByTestId("shielded-slow")).toContainText("This takes up to a minute");
    await shot(page, "light-shielded-send-quote");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
    await page.getByTestId("shielded-done").click();
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("breakdown-shielded")).toContainText("0.74");
  });

  test("Pay from Shielded says when it is too much", async ({ page }) => {
    await open(page, "funded");
    await amountStep(page, "send", "5");
    await page.getByTestId("pay-address").fill(SHIELDED_TO);
    await expect(page.getByTestId("pay-problem")).toContainText("Not enough in Shielded");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  });

  test("the confirm sheet names the fixed pool fee and warns when most of the amount goes to fees", async ({ page }) => {
    await open(page, "funded");
    await amountStep(page, "add", "0.0002");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    // The quote's own pool fee, not a constant.
    await expect(page.getByTestId("shielded-quote-pool-fee")).toHaveText("0.0001 tDASH");
    await expect(page.getByTestId("shielded-quote").locator(".review-summary-note")).toHaveCount(0);
    await expect(page.getByTestId("shielded-fee-warning")).toHaveText("Most of this goes to fees.");
    await shot(page, "light-shielded-fee-warning");
    await page.getByTestId("shielded-back").click();
    await page.getByTestId("transfer-amount").fill("0.1");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await expect(page.getByTestId("shielded-fee-warning")).toHaveCount(0);
    // Between a tenth and a half it says how much, not "most".
    await page.getByTestId("shielded-back").click();
    await page.getByTestId("transfer-amount").fill("0.001");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-fee-warning")).toHaveText("Fees are 11% of this amount.");
  });

  test("Move to Dash wallet pays out, and shows in Activity", async ({ page }) => {
    await open(page, "funded");
    await amountStep(page, "out", "0.5");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote-receive")).toContainText("0.5");
    await page.getByTestId("shielded-go").click();
    // What the prompt says for money moving (DEC-1058 #8).
    await expect(page.getByTestId("grant-sheet")).toContainText("Enter your passphrase to authorize this payment.");
    await authorize(page, "pending");
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText("On its way");
    await page.getByTestId("shielded-done").click();
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await expect(page.locator('[data-txid^="shielded:withdrawal:"] .tx-row-title')).toHaveText("Unshield");
    // An own move carries no pool chip: "Unshield" says where the money went.
    await expect(page.locator('[data-txid^="shielded:withdrawal:"] .chip', { hasText: /Shielded|Platform/ })).toHaveCount(0);
  });

  test("Move to Dash wallet says when the pool is too small", async ({ page }) => {
    await open(page, "shielded-pool-small");
    await amountStep(page, "out", "0.5");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-refusal")).toHaveText("Not enough people use Shielded yet for this. Try again later.");
    await shot(page, "light-shielded-pool-small");
  });

  for (const theme of THEMES) {
    test(`while Shielded syncs its actions wait, say why, and stay readable (${theme})`, async ({ page }) => {
      const errors = await open(page, "shielded-syncing", theme);
      // Not ready is not empty: the row waits, and the hero counts no Shielded yet.
      await expect(page.getByTestId("breakdown-shielded")).toContainText("loading");
      await expect(page.getByTestId("shielded-card")).toHaveCount(0);
      const waits = async (ids: string[]) => {
        for (const id of ids) {
          const b = page.getByTestId(id);
          await expect(b).toBeDisabled();
          await expect(b).toHaveAttribute("title", "Shielded is still syncing. Try again when it finishes.");
          // Disabled is dimmed, not hidden: its text still has at least 3:1 against what is behind it.
          expect(await contrast(b)).toBeGreaterThanOrEqual(3);
        }
      };
      // Both of its Transfer routes wait and say why.
      for (const route of ["coreToShielded", "shieldedToCore"] as const) {
        await openTransfer(page, route);
        await expect(page.getByTestId("transfer-unavailable")).toHaveText("Shielded is still syncing. Try again when it finishes.");
        await expect(page.getByTestId("transfer-amount")).toBeDisabled();
        await waits(["transfer-max", "transfer-continue"]);
        if (route === "shieldedToCore") await shot(page, `${theme}-shielded-syncing-disabled`);
        await page.getByTestId("transfer-cancel").click();
      }
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      // Receive does not wait: the address shows with the first scan's progress.
      await expect(page.getByTestId("shielded-receive-progress")).toHaveText("Syncing Shielded… 42.0%");
      await expect(page.getByTestId("shielded-receive-qr")).toBeVisible();
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-from-shielded").getByRole("radio").check();
      await waits(["pay-max", "pay-continue"]);
      expect(errors).toEqual([]);
    });
  }

  test("a spend with no proved answer stays pending and is never offered again", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("hero").waitFor();
    await shielded(page, `(s) => (s.next = "unknown")`);
    await amountStep(page, "out", "0.5");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.locator(".toast")).toHaveText("Sending… Don't send it again: Activity shows it until it's confirmed.");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    // Home has no card for it while the engine lists the spend: Activity shows it pending.
    await expect(page.getByTestId("hero")).toBeVisible();
    await expect(page.getByTestId("shielded-unresolved")).toHaveCount(0);
    await expect(page.getByTestId("shielded-card")).toHaveCount(0);
    await page.getByTestId("sidebar-activity").click();
    const row = page.locator('[data-txid^="shielded:withdrawal:"]').first();
    await expect(row).toContainText("Sending…");
    await expect(row).toContainText("Pending");
    await expect(row).not.toContainText("Not accepted");
    await row.click();
    await expect(page.getByTestId("source-detail-status")).toHaveText("Pending");
    await expect(page.getByTestId("source-detail-pending-note")).toHaveText("Don't send it again: Activity shows it until it's confirmed.");
  });

  test("leaves an unavailable Shielded balance off Home, with no Home card", async ({ page }) => {
    const errors = await open(page, "shielded-inactive");
    await expect(page.getByTestId("breakdown-shielded")).toHaveCount(0);
    await expect(page.getByTestId("shielded-card")).toHaveCount(0);
    await expect(page.getByTestId("shielded-card-transfer")).toHaveCount(0);
    await shot(page, "light-shielded-inactive");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test("is not on Home while the commands are absent", async ({ page }) => {
    await open(page, "pools-absent");
    await page.getByTestId("hero").waitFor();
    await expect(page.getByTestId("shielded-card")).toHaveCount(0);
  });

  test("Activity lists the shielded rows with a Shielded tag, each opening its details", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    const rows = page.locator('[data-txid^="shielded:"]');
    await expect(rows).toHaveCount(3);
    await expect(page.locator('[data-txid^="shielded:received:"]')).toContainText("Received in Shielded");
    await expect(page.locator('[data-txid^="shielded:shieldFromCore:"] .tx-row-title')).toHaveText("Shield");
    await expect(page.locator('button[data-txid^="shielded:"]')).toHaveCount(3);
  });
});

test.describe("Home balance", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`shows Core, Shielded and Platform and a hero that adds them up (${theme})`, async ({ page }) => {
      const errors = await open(page, "funded", theme);
      await expect(page.getByTestId("breakdown-core")).toContainText("Dash");
      await expect(page.getByTestId("breakdown-shielded")).toContainText("Shielded");
      await expect(page.getByTestId("breakdown-platform")).toContainText("Platform");
      // Core 30.39698287 (confirmed + unconfirmed) + Shielded 1.25 + Platform 0.4, the exact sum.
      await expect(page.getByTestId("hero-amount")).toContainText("32.04");
      await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
      await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
      await shot(page, `${theme}-home-pools`);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }

  test("leaves a pool without a command out of the hero and the breakdown", async ({ page }) => {
    await open(page, "pools-absent");
    await expect(page.getByTestId("hero-amount")).toContainText("30.39");
    await expect(page.getByTestId("hero-breakdown").locator(".breakdown-cell")).toHaveCount(1);
    await expect(page.getByTestId("breakdown-core")).toContainText("0.20 pending");
    await shot(page, "light-home-pools-absent");
  });

  test("masks all three in discreet mode", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("toolbar-discreet").click();
    for (const pool of ["core", "shielded", "platform"]) await expect(page.getByTestId(`breakdown-${pool}`)).toContainText("#.##");
  });
});
