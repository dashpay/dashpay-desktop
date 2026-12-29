import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, fontsReady, openTransfer, platformMoveWhy, SHELL_WIDTHS, FUNCTIONAL_THEMES } from "./helpers";

/** The Home pool sections and their rows that only repeated what the sheets say. */
const POOL_CARDS = ["shielded-card", "platform-card", "platform-card-dust", "platform-card-waiting", "platform-card-send-held", "shielded-card-pending", "shielded-card-why"];

for (const theme of FUNCTIONAL_THEMES) {
  test(`the balance card keeps all actions reachable when hiding balances (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-avatars", theme));
    const balance = page.getByTestId("hero-amount");
    const actions = page.getByTestId("shortcut-card");
    await expect(page.getByTestId("home-frequent")).toBeVisible();
    await fontsReady(page);
    for (const size of Object.values(SHELL_WIDTHS)) {
      await page.setViewportSize(size);
      const card = (await page.getByTestId("hero-band").boundingBox())!;
      const controls = (await actions.boundingBox())!;
      const pools = (await page.getByTestId("hero-breakdown").boundingBox())!;
      expect(controls.y).toBeGreaterThan(pools.y + pools.height);
      expect(controls.y + controls.height).toBeLessThanOrEqual(card.y + card.height);
      // The four shortcuts, and the bar's Edit button beside them.
      await expect(actions.locator(".shortcut-item")).toHaveCount(4);
      await expect(actions.getByTestId("shortcut-edit")).toBeVisible();
      await expect(actions).toBeInViewport({ ratio: 1 });
      await balance.click();
      await expect(page.getByTestId("history-hidden")).toBeVisible();
      await expect(page.getByTestId("home-frequent")).toHaveCount(0);
      expect(await actions.boundingBox()).toEqual(controls);
      await balance.click();
      await expect(page.getByTestId("home-frequent")).toBeVisible();
    }
  });

  test(`Home has no pool cards in the normal state (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    for (const id of ["shielded-card", "platform-card", "shielded-card-text", "platform-card-amount", "shielded-card-transfer", "platform-card-transfer"]) await expect(page.getByTestId(id)).toHaveCount(0);
    await page.getByTestId("shortcut-transfer").click();
    await expect(page.getByTestId("transfer-sheet")).toBeVisible();
  });

  test(`Home has no pool card with only Platform dust, and Transfer says why (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("platform-dust-small", theme));
    await expect(page.getByTestId("hero-amount").locator(".amount-number")).toHaveText(/\d/);
    await expect(page.getByTestId("breakdown-platform")).toHaveCount(0);
    for (const id of POOL_CARDS) await expect(page.getByTestId(id)).toHaveCount(0);
    await expect(page.getByTestId("page-home")).not.toContainText("cannot be moved");
    expect(await platformMoveWhy(page)).toBe("0.004005 tDASH on your Platform addresses cannot be moved to your Dash wallet right now.");
  });

  test(`an empty Platform keeps its row while its activity cannot be read (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("platform-empty", theme, "&fail=platform_activity:none"));
    const platform = page.getByTestId("breakdown-platform");
    await expect(platform.locator(".amount-number")).toHaveText("0.00", { timeout: 15_000 });
    await expect(platform.locator(".breakdown-subtitle")).toHaveText("Unverified · cached balance");
  });

  test(`Transfers on their way are pending on their rows, with no card; the sheet's Finish asks (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("paddr-fund-proof-waiting", theme));
    const caption = (pool: string) => page.getByTestId(`breakdown-${pool}`).locator(".breakdown-subtitle");
    await expect(caption("platform")).toHaveText(/pending$/);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.pendingShields = [{ txid: "c0ffee00".repeat(8), duffs: 50_000_000, proved: true, consumptionUnknown: false }];
      f.emit({ kind: "eventsOverflowed" });
    });
    await expect(caption("shielded")).toHaveText(/pending$/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    await expect(page.getByTestId("page-home")).not.toContainText(/unfinished|not applied/i);
    for (const id of POOL_CARDS) await expect(page.getByTestId(id)).toHaveCount(0);
    // Every payment asks for the passphrase here: the wallet can't finish it alone, the sheet's Finish asks.
    await page.getByTestId("breakdown-shielded").click();
    await authorize(page, page.getByTestId("balance-info-sheet").getByTestId("pending-finish"));
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    await page.getByTestId("shielded-done").click();
    await expect(caption("shielded")).not.toHaveText(/pending/);
    // An add whose lock has no proof yet finishes by itself once it has: no Finish.
    await page.getByTestId("breakdown-platform").click();
    await expect(page.getByTestId("balance-info-sheet").getByTestId("pending-row")).toHaveAttribute("data-state", "pending");
    await expect(page.getByTestId("balance-info-sheet").getByTestId("pending-finish")).toHaveCount(0);
  });

  for (const pool of ["shielded", "platform"] as const) {
    test(`Home retains an unseen ${pool} result and Show (${theme})`, async ({ page }) => {
      const command = pool === "shielded" ? "shield_from_core" : "platform_fund";
      const prefix = pool === "shielded" ? "shielded" : "platform-fund";
      await page.goto(fixtureUrl("funded", theme, `&hold=${command}`));
      await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
      await openTransfer(page, pool === "shielded" ? "coreToShielded" : "coreToPlatform");
      await page.getByTestId("transfer-amount").fill("0.001");
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId(`${prefix}-go`));
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
      await page.evaluate((command) => window.__dwFixture!.release(command as "shield_from_core" | "platform_fund"), command);
      await expect(page.getByTestId("transfer-attention").getByTestId(`${prefix}-unseen`)).toBeVisible();
      for (const id of POOL_CARDS) await expect(page.getByTestId(id)).toHaveCount(0);
      await page.getByTestId(`${prefix}-unseen-action`).click();
      await expect(page.getByTestId(`${prefix}-outcome-title`)).toHaveText(pool === "shielded" ? /^Shielded$/ : /^Topped Up$/);
    });
  }
}

test("An open Shielded passphrase prompt survives a pending amount appearing and going", async ({ page }) => {
  await page.goto(fixtureUrl("funded", FUNCTIONAL_THEMES[0]));
  await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
  const caption = page.getByTestId("breakdown-shielded").locator(".breakdown-subtitle");
  await expect(caption).not.toHaveText(/pending/);
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-amount").fill("0.001");
  await page.getByTestId("transfer-continue").click();
  await page.getByTestId("shielded-go").click();
  const input = page.getByTestId("grant-sheet").locator("input[type=password]");
  await input.fill("de");
  await input.evaluate((el) => el.setAttribute("data-kept", "1"));
  const setShields = (n: number) =>
    page.evaluate((n) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.pendingShields = n ? [{ txid: "c0ffee00".repeat(8), duffs: 50_000_000, proved: false, consumptionUnknown: false }] : [];
      // Not a lost event queue: that closes the wallet until the lock status is read again.
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } });
    }, n);
  await setShields(1);
  await expect(caption).toHaveText(/pending$/);
  await expect(input).toHaveAttribute("data-kept", "1");
  await expect(input).toHaveValue("de");
  await expect(input).toBeFocused();
  await setShields(0);
  await expect(caption).not.toHaveText(/pending/);
  await expect(input).toHaveAttribute("data-kept", "1");
  await expect(input).toHaveValue("de");
  await expect(input).toBeFocused();
  await input.pressSequentially("mo");
  await input.press("Enter");
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`Home asks to join DashPay once, and the hero balance reads like the mobile wallets (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-no-identity", theme));
    const home = page.getByTestId("page-home");
    await expect(page.getByTestId("dashpay-card")).toHaveAttribute("data-state", "join");
    // One button on Home, the card's; the sidebar entry stays as navigation; the toolbar has none.
    await expect(home.getByRole("button", { name: "Join DashPay" })).toHaveCount(1);
    await expect(home.getByText("Join DashPay", { exact: true })).toHaveCount(1);
    await expect(page.getByTestId("toolbar-chip")).toHaveCount(0);
    await expect(page.getByTestId("sidebar-joinDashPay")).toHaveText("Join DashPay");
    await home.getByRole("button", { name: "Join DashPay" }).click();
    await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
    await page.getByTestId("sidebar-home").click();

    // Two decimals from one coin up; the whole amount is a hover away.
    const number = page.getByTestId("hero-amount").locator(".amount-number");
    await expect(number).toHaveText("32.04");
    await expect(number.locator(".amount-minor")).toHaveCount(0);
    await expect(page.getByTestId("hero-amount").locator(".amount")).toHaveAttribute("title", "32.04698287 tDASH");
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleDescription("32.04698287 tDASH. Hide balance");
  });
}

/** Core's balances, replaced in the world and announced as the engine would. */
const setCore = async (page: Page, over: Record<string, number>) => {
  await page.waitForFunction(() => !!window.__dwFixture);
  await page.evaluate((over) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, ...over } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  }, over);
};

test("the balance explanation stays open on pointer crossing with reduced motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto(fixtureUrl("funded", "light"));
  const core = page.getByTestId("breakdown-core");
  await core.hover();
  const tooltip = core.getByRole("tooltip");
  await expect(tooltip).toBeVisible();
  const total = (await page.getByTestId("hero-amount").boundingBox())!;
  const box = (await tooltip.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(total.x + total.width);
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 30 });
  await expect(tooltip).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(tooltip).toBeHidden();
  await page.mouse.move(0, 0);
  await core.hover();
  await expect(tooltip).toBeVisible();
  await page.mouse.move(0, 0);
  await expect(tooltip).toBeHidden();
  await core.focus();
  await expect(tooltip).toBeVisible();
  expect((await tooltip.boundingBox())!.x).toBeGreaterThanOrEqual(total.x + total.width);
  await page.getByTestId("shortcut-receive").hover();
  await page.keyboard.press("Escape");
  await expect(tooltip).toBeHidden();
});

test("the balance explanation clears a large total and fiat at minimum width", async ({ page }) => {
  await page.setViewportSize(SHELL_WIDTHS.narrow);
  await page.goto(fixtureUrl("fiat", "dark", "&lang=en-XA"));
  const fiat = page.getByTestId("hero-fiat-row");
  await expect(fiat).toBeVisible();
  await setCore(page, { confirmed: 1_234_567_812_345_678, unconfirmed: 20_000_000, withheld: 5_000_000, locked: 25_000_000 });
  const balance = page.getByTestId("hero-amount");
  await expect(balance.locator(".amount-number")).toHaveText(/12\D?345\D?6/);
  await fontsReady(page);
  const core = page.getByTestId("breakdown-core");
  await core.focus();
  const tooltip = core.getByRole("tooltip");
  await expect(tooltip).toBeInViewport({ ratio: 1 });
  const box = (await tooltip.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual((await page.getByTestId("page-home").boundingBox())!.y);
  for (const element of [balance, fiat]) {
    const bounds = (await element.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(bounds.x + bounds.width);
  }
});

test("discreet balance rows are not buttons and cannot open exact balance details", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const core = page.getByTestId("breakdown-core");
  await expect(core).toHaveAttribute("role", "button");
  await core.click();
  await expect(page.getByTestId("balance-info-sheet")).toBeVisible();
  await page.getByTestId("balance-info-sheet").getByRole("button", { name: "Close" }).click();
  await page.getByTestId("toolbar-discreet").click();
  await expect(core).not.toHaveAttribute("role");
  await expect(core).not.toHaveAttribute("tabindex");
  await core.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
  await page.keyboard.press("Space");
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
  await page.getByTestId("toolbar-discreet").click();
});

test("Home keeps Core alone while it has funds pending, masks them in discreet mode, and drops the strip when they clear", async ({ page }) => {
  await page.goto(fixtureUrl("pools-absent", "light"));
  await expect(page.getByTestId("hero-amount")).toContainText("30.39");
  const core = page.getByTestId("breakdown-core");
  const subtitle = core.locator(".breakdown-subtitle");
  await expect(subtitle).toHaveText("0.20 pending");
  await core.focus();
  await expect(core.getByRole("tooltip")).toHaveText("Included in your balance while it confirms");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("breakdown-shielded")).toHaveCount(0);
  await expect(page.getByTestId("breakdown-platform")).toHaveCount(0);
  await page.getByTestId("toolbar-discreet").click();
  await expect(page.getByTestId("hero-amount")).toContainText("#.##");
  await expect(subtitle).toBeEmpty();
  await page.getByTestId("toolbar-discreet").click();
  await expect(subtitle).toHaveText("0.20 pending");
  await setCore(page, { confirmed: 125_000_000, unconfirmed: 0, immature: 0, locked: 0, total: 125_000_000 });
  await expect(page.getByTestId("hero-amount").locator(".amount-number")).toHaveText("1.25");
  await expect(page.getByTestId("hero-amount").locator(".amount-minor")).toHaveCount(0);
  await expect(page.getByTestId("hero-breakdown")).toHaveCount(0);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`pending shows an empty balance type's row on its own, and the row goes when it clears (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await setCore(page, { unconfirmed: 0 });
    const setShielded = async (pending: boolean, balance = "0") => page.evaluate(({ pending, balance }) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      s.balance = balance;
      s.activity = s.activity.map((row, i) => i === 0 ? { ...row, credits: "49609190000", status: pending ? "pending" : "confirmed" } : row);
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    }, { pending, balance });
    const strip = page.getByTestId("hero-breakdown");
    const core = page.getByTestId("breakdown-core");
    const shielded = page.getByTestId("breakdown-shielded");
    const platform = page.getByTestId("breakdown-platform");
    await expect(shielded).toBeVisible();
    await expect(platform.locator(".amount-number")).toHaveText("0.40");
    await setShielded(false);
    await expect(shielded).toHaveCount(0);
    const hero = page.getByTestId("hero-amount");
    await expect(hero).toHaveAccessibleName("30.59 tDASH");
    const initialBox = await strip.boundingBox();
    expect(initialBox).not.toBeNull();

    await setCore(page, { unconfirmed: 20_000_000, withheld: 5_000_000 });
    await setShielded(true);
    await expect(core.locator(".breakdown-subtitle")).toHaveText("0.20 pending · 0.05 held");
    await core.focus();
    await expect(core.getByRole("tooltip")).toHaveText(
      "Included in your balance while it confirms · Not included until it's confirmed",
    );
    await page.keyboard.press("Escape");
    await expect(shielded.locator(".breakdown-subtitle")).toBeEmpty();
    await expect(shielded.locator("[role=tooltip]")).toHaveCount(1);
    await expect(shielded.getByRole("tooltip")).toBeHidden();
    await core.blur();
    await core.hover();
    const explanation = core.getByRole("tooltip");
    const box = (await explanation.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 30 });
    await expect(explanation).toBeVisible();
    await shielded.hover();
    await expect(shielded.getByRole("tooltip")).toBeVisible();
    await page.mouse.move(0, 0);
    await shielded.focus();
    await expect(shielded.getByRole("tooltip")).toHaveText("Pending history (in + out): 0.496 tDASH");
    await page.keyboard.press("Escape");
    await expect(shielded.getByRole("tooltip")).toBeHidden();
    await expect(platform.locator(".breakdown-subtitle")).toBeEmpty();
    await expect(core.locator(".amount-number")).toHaveText("30.39");
    await expect(shielded.locator(".amount-number")).toHaveText("0.00");
    await expect(hero).toHaveAccessibleName("30.79 tDASH");
    expect(await strip.boundingBox()).toEqual(initialBox);

    await setShielded(false);
    await expect(shielded).toHaveCount(0);

    await setCore(page, { unconfirmed: 0, withheld: 0 });
    await setShielded(false, "49609190000");
    await expect(core.locator(".breakdown-subtitle")).toBeEmpty();
    await expect(shielded.locator(".breakdown-subtitle")).toBeEmpty();
    await expect(shielded.locator(".amount-number")).toHaveText("0.496");
    await expect(hero).toHaveAccessibleName("31.09 tDASH");
    expect(await strip.boundingBox()).toEqual(initialBox);
  });

  test(`a failed Platform read keeps its row with "—" and says so (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&fail=platform_addresses:none"));
    const row = page.getByTestId("breakdown-platform");
    await expect(row).toContainText("—");
    await expect(row).toContainText("not available");
    await expect(page.getByTestId("breakdown-platform-fiat")).toHaveCount(0);
    // The hero counts what is known: Core 30.39698287 (confirmed + unconfirmed) + Shielded 1.25, and
    // says it is not final while Platform is not in it.
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleName(/^31\.64 tDASH\s*syncing$/);
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
  });

  test(`a pool never read keeps a placeholder row in a window, which shows at once, with no caption (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&hold=shielded_status"));
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    const row = page.getByTestId("breakdown-shielded");
    await expect(row).toContainText("…");
    await expect(row).toContainText("loading");
    await expect(row.locator(".breakdown-subtitle")).toHaveText("");
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("30.79 tDASH");
    await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
    await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
  });

  test(`discreet mode shows the same rows whatever the pools hold (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    // Empty Shielded and Platform drop their rows, and discreet mode brings them back masked.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.balance = "0";
      f.world.pending.platform!.addresses = [];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
    });
    await expect(page.getByTestId("breakdown-shielded")).toHaveCount(0);
    await expect(page.getByTestId("breakdown-platform")).toHaveCount(0);
    await page.getByTestId("toolbar-discreet").click();
    for (const pool of ["core", "shielded", "platform"]) await expect(page.getByTestId(`breakdown-${pool}`)).toContainText("#.##");
    await expect(page.getByTestId("breakdown-core").locator(".breakdown-subtitle")).toBeEmpty();
    await expect(page.getByTestId("hero-breakdown")).not.toContainText("pending");
  });
}

test("a pending incoming Platform transfer leaves the reported balance intact", async ({ page }) => {
  await page.goto(fixtureUrl("paddr-fund-proof-waiting", "light"));
  const platform = page.getByTestId("breakdown-platform");
  await expect(platform.locator(".amount-number")).toHaveText("0.40");
  await expect(platform.locator(".breakdown-subtitle")).toHaveText("0.50 pending");
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
});

test("Shielded pending history and held notes keep their exact amounts through settlement", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-held", "light"));
  const row = page.getByTestId("breakdown-shielded");
  const subtitle = row.locator(".breakdown-subtitle");
  const strip = page.getByTestId("hero-breakdown");
  await expect(subtitle).toBeEmpty();
  await expect(row).toHaveAttribute("tabindex", "0");
  await row.focus();
  const tooltip = row.getByRole("tooltip");
  await expect(tooltip).toHaveText("0.30 tDASH held for a payment");
  const box = await strip.boundingBox();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    s.held![0].credits = s.heldCredits = "30000000999";
    s.activity.unshift({ ...s.activity[0], id: "outgoing-pending", credits: "150", status: "pending" });
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await expect(subtitle).toBeEmpty();
  await expect(tooltip).toHaveText("Pending history (in + out): 0.00 tDASH · 0.30 tDASH held for a payment");
  await expect(row.locator(".amount-number")).toHaveText("1.25");
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
  expect(await strip.boundingBox()).toEqual(box);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    s.activity[0].status = "confirmed";
    s.held = [];
    s.heldCredits = "0";
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await expect(tooltip).toHaveCount(0);
  await expect(subtitle).toBeEmpty();
  await expect(row.locator(".amount-number")).toHaveText("1.25");
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
  expect(await strip.boundingBox()).toEqual(box);
});

test("a failed Platform refetch after a good read keeps the last balance", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_addresses").length);
  const before = await reads();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.fail("platform_addresses", "none");
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
  });
  await expect.poll(reads).toBeGreaterThan(before);
  await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
  await expect(page.getByTestId("breakdown-platform")).not.toContainText("not available");
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName("32.04 tDASH");
});

// DP1-09 D4 reversed: the voting card's instant username while the own contest is open.
test.describe("the voting card's instant username", () => {
  const card = (page: Page) => page.getByTestId("dashpay-card");
  const action = (page: Page) => page.getByTestId("dashpay-card-action");

  test("no temporary name: the hint, and Create instant username opens the instant form", async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-contest-no-temporary", "light"));
    await expect(card(page)).toHaveAttribute("data-state", "voting");
    await expect(card(page)).toContainText("While “alice” is out for a vote, you can create an instant username to use now.");
    await expect(action(page)).toHaveText("Create instant username");
    await expect(page.getByTestId("dashpay-card-secondary")).toHaveText("What is username voting?");
    await action(page).click();
    await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
    await expect(page.getByTestId("registration-name")).toContainText("Create instant username");
  });

  test("credits short: the short line, and Top up opens the top-up sheet", async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-contest-instant-short", "light"));
    await expect(card(page)).toContainText("Your DashPay balance cannot cover an instant username.");
    await expect(action(page)).toHaveText("Top up");
    await action(page).click();
    await expect(page.getByTestId("page-profile")).toBeVisible();
    await expect(page.getByTestId("topup-body")).toBeVisible();
  });

  test("the registration's temporary name: iOS's success line, or its failure with Try again prefilled", async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-instant-ok", "light"));
    await expect(card(page)).toContainText("Until then, friends can find you as “alice2”.");
    await expect(action(page)).toHaveAttribute("data-kind", "votingInfo");
    await page.goto(fixtureUrl("dashpay-instant-failed", "light"));
    await expect(card(page)).toContainText("“alice2” couldn't be registered, so you have no username to use during the vote.");
    await expect(action(page)).toHaveText("Try again");
    await action(page).click();
    await expect(page.getByTestId("registration-name-field")).toHaveValue("alice2");
  });

  test("a temporary name held: no offer", async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-contest-pending", "light"));
    await expect(card(page)).toContainText("Until then you are @alice007.");
    await expect(action(page)).toHaveAttribute("data-kind", "votingInfo");
    await expect(page.getByTestId("dashpay-card-secondary")).toHaveCount(0);
  });
});


for (const theme of FUNCTIONAL_THEMES) {
  test(`Home separates CoinJoin funds and keeps the total (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await expect(page.getByTestId("hero-amount")).toContainText("32.04");
    await expect(page.getByTestId("breakdown-mixed")).toHaveCount(0);
    const total = await page.getByTestId("hero-amount").textContent();
    await page.goto(fixtureUrl("coinjoin-mixing", theme));
    await expect(page.getByTestId("breakdown-core").locator(".breakdown-amount")).toHaveText("0.20 tDASH");
    await expect(page.getByTestId("breakdown-mixed").locator(".breakdown-amount")).toHaveText("0.20 tDASH");
    await expect(page.getByTestId("breakdown-mixing").locator(".breakdown-amount")).toHaveText("29.99 tDASH");
    await expect(page.getByTestId("hero-amount")).toHaveText(total!);
    await page.getByTestId("coinjoin-card-action").click();
    await page.getByTestId("coinjoin-stop-confirm").click();
    await expect(page.getByTestId("breakdown-core").locator(".breakdown-amount")).toHaveText("30.09 tDASH");
    await expect(page.getByTestId("breakdown-mixed").locator(".breakdown-amount")).toHaveText("0.20 tDASH");
    await expect(page.getByTestId("breakdown-mixing").locator(".breakdown-amount")).toHaveText("0.10 tDASH");
  });
}

for (const [pool, scenario, route, go, resume] of [
  ["shielded", "transfer-shield-auto", "coreToShielded", "shielded-go", "resume_shield"],
  ["platform", "transfer-fund-auto", "coreToPlatform", "platform-fund-go", "resume_platform_fund"],
] as const) {
  test(`an add to ${pool} that waits for its proof is pending, then the wallet finishes it by itself`, async ({ page }) => {
    await page.clock.install();
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("hero").waitFor();
    await openTransfer(page, route);
    await page.getByTestId("transfer-amount").fill("0.001");
    await page.getByTestId("transfer-continue").click();
    // Within the signing window the add itself asks for nothing; where it does, the user answers once.
    await authorize(page, page.getByTestId(go));
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    const caption = page.getByTestId(`breakdown-${pool}`).locator(".breakdown-subtitle");
    await expect(caption).toHaveText(/pending$/);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    // The lock's proof lands at 2 s: the wallet finishes it within its next read, with no prompt.
    await page.clock.runFor(20_000);
    await expect(caption).not.toHaveText(/pending/);
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    expect(await page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, resume)).toBe(1);
  });
}

for (const theme of FUNCTIONAL_THEMES)
  test(`a balance whose first read failed leaves the window's total not final, with the treatment a catching-up total has (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&fail=platform_addresses:none"));
    await expect(page.getByTestId("breakdown-platform")).toContainText("—");
    await expect(page.getByTestId("hero-amount")).toHaveAttribute("data-provisional", "true");
    await expect(page.getByTestId("hero-amount")).toContainText("syncing");
    await expect(page.getByText("Not in the total yet")).toHaveCount(0);
  });

test("a window narrowed to the phone layout, scrolled until its balance fades, then widened keeps the balance whole and pressable, and narrowed again fades it again", async ({ page }) => {
  const hero = page.getByTestId("hero-amount");
  const faded = () => hero.evaluate((el) => ({ opacity: el.style.opacity, events: el.style.pointerEvents }));
  await page.setViewportSize({ width: 400, height: 820 });
  await page.goto(fixtureUrl("funded", "light"));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await hero.waitFor();
  await page.locator(".page-overview .tx-row").first().waitFor();
  await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
  await expect.poll(async () => Number((await faded()).opacity || 1)).toBeLessThan(1);
  await page.setViewportSize({ width: 1280, height: 820 });
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await expect.poll(faded).toEqual({ opacity: "", events: "" });
  const shown = (await hero.textContent()) ?? "";
  await hero.click();
  await expect(hero).not.toHaveText(shown);
  await hero.click();
  await expect(hero).toHaveText(shown);
  await page.setViewportSize({ width: 400, height: 820 });
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
  await expect.poll(async () => Number((await faded()).opacity || 1)).toBeLessThan(1);
});

test("the toolbar's eye reads the setting when pressed: two presses in one task end shown", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const eye = page.getByTestId("toolbar-discreet");
  await expect(eye).toHaveAttribute("aria-pressed", "false");
  await page.getByTestId("hero-amount").waitFor();
  await page.evaluate(() => {
    const button = document.querySelector<HTMLButtonElement>('[data-testid="toolbar-discreet"]')!;
    button.click();
    button.click();
  });
  await expect(eye).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("hero-amount")).toContainText(/\d/);
  await eye.click();
  await expect(eye).toHaveAttribute("aria-pressed", "true");
});
