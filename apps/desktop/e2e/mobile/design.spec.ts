import { expect, test, type Page } from "./base";
import { fixtureUrl } from "../helpers";
import { openShortcutEditor, settle, tab } from "./phone";

// The phone shell's design rules: the bottom inset each OS gets, the one vector icon set, Home's
// one sync line, the wallet sheet, hidden amounts and focus rings on touch.

async function open(page: Page, scenario: string, extra: string) {
  await page.goto(fixtureUrl(scenario, "light", extra));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.getByTestId("compact-topbar").waitFor();
}

const box = async (page: Page, testId: string) => (await page.getByTestId(testId).boundingBox())!;

test("an iPhone's tab bar floats as a capsule over the home indicator; Android's bar keeps its whole inset", async ({ page }) => {
  await open(page, "fiat", "&device=ios&safeTop=62&safeBottom=34");
  const vh = page.viewportSize()!.height;
  let bar = await box(page, "tab-bar");
  // 62 pt tall, 22 pt above the screen's foot (34 pt less 12), inset from both sides.
  expect(Math.round(vh - (bar.y + bar.height))).toBe(22);
  expect(Math.round(bar.height)).toBe(62);
  expect(bar.x).toBeGreaterThanOrEqual(16);
  await open(page, "fiat", "&device=android&safeBottom=48");
  bar = await box(page, "tab-bar");
  // Material's 64 dp bar over the whole 48 dp of three-button navigation.
  expect(Math.round(bar.height)).toBeGreaterThanOrEqual(112);
  expect(Math.round(bar.height)).toBeLessThanOrEqual(113);
});

test("an iPhone's pages end clear of the floating bar, and pinned bars reach the screen's foot", async ({ page }) => {
  await open(page, "fiat", "&device=ios&safeTop=62&safeBottom=34");
  const bar = await box(page, "tab-bar");
  // Home has settled once History's rows are drawn (its loading card gives way to them). Later parts
  // may still arrive, so each look scrolls to the end again and measures the last block in the same
  // step it finds it.
  await page.locator(".page-overview .tx-row").first().waitFor();
  await expect
    .poll(() =>
      page.getByTestId("page-home").evaluate((el) => {
        el.scrollTo(0, el.scrollHeight);
        const blocks = [...el.querySelectorAll(".page-column > *")].map((e) => e.getBoundingClientRect()).filter((r) => r.width > 0 && r.height > 0);
        return blocks.at(-1)!.bottom;
      }),
    )
    .toBeLessThanOrEqual(bar.y);
  await page.getByTestId("tab-contacts").tap();
  const action = page.locator(".action-bar").first();
  if (await action.count()) {
    const r = (await action.boundingBox())!;
    expect(Math.round(r.y + r.height)).toBe(page.viewportSize()!.height);
  }
});

test("the shortcut editor reorders by dragging a slot", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  await openShortcutEditor(page);
  const slots = page.getByTestId("shortcut-slots");
  await slots.waitFor();
  const from = await box(page, "shortcut-slot-0");
  const to = await box(page, "shortcut-slot-2");
  await page.getByTestId("shortcut-slot-0").evaluate(async (el, p) => {
    const at = (x: number) => ({ bubbles: true, cancelable: true, pointerType: "touch", isPrimary: true, pointerId: 9, clientX: x, clientY: p.y });
    el.dispatchEvent(new PointerEvent("pointerdown", at(p.x0)));
    for (const x of [p.x0 + 12, (p.x0 + p.x1) / 2, p.x1]) {
      el.dispatchEvent(new PointerEvent("pointermove", at(x)));
      await new Promise((r) => setTimeout(r, 30));
    }
    el.dispatchEvent(new PointerEvent("pointerup", at(p.x1)));
    el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, clientX: p.x1, clientY: p.y }));
  }, { x0: from.x + from.width / 2, x1: to.x + to.width / 2, y: from.y + from.height / 2 });
  await expect(page.getByTestId("shortcut-slot-2")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("shortcut-editor-done").tap();
  const ids = page.getByTestId("shortcut-card").locator(".shortcut-item");
  await expect(ids.nth(2)).toHaveAttribute("data-testid", "shortcut-receive");
  await expect(ids.nth(0)).toHaveAttribute("data-testid", "shortcut-send");
});

test("a long press on a Dash-only balance shows every decimal", async ({ page }) => {
  await open(page, "fiat-testnet-dash-only", "&device=ios");
  // The press starts once Home has its prices: the amount is not redrawn under the finger.
  await expect(page.getByTestId("hero-fiat-row")).toBeVisible();
  await page.getByTestId("hero-amount").evaluate(async (el) => {
    const init = { bubbles: true, cancelable: true, pointerType: "touch", isPrimary: true, pointerId: 5 };
    el.dispatchEvent(new PointerEvent("pointerdown", init));
    await new Promise((r) => setTimeout(r, 700));
    el.dispatchEvent(new PointerEvent("pointerup", init));
    el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  });
  await expect(page.getByTestId("balance-info-exact")).toBeVisible();
  await expect(page.getByTestId("hero-amount")).not.toContainText("••••");
});

test("the money button sits inside the tab bar, not above it", async ({ page }) => {
  await open(page, "fiat", "&device=ios&safeBottom=34");
  const bar = await box(page, "tab-bar");
  const money = await box(page, "tab-money");
  expect(money.y).toBeGreaterThanOrEqual(bar.y);
});

test("a pinned action runs to the screen's foot and pads by the inset alone", async ({ page }) => {
  await open(page, "fiat", "&device=ios&safeBottom=34");
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-amount").waitFor();
  await settle(page);
  const review = await page.getByRole("button", { name: "Review" }).boundingBox();
  const vh = page.viewportSize()!.height;
  // 34 pt less the 12 pt the home indicator takes: 22 pt under the button.
  expect(Math.round(vh - (review!.y + review!.height))).toBe(22);
});

test("Home's shortcuts, the tab bar and history rows draw vector icons, not PNGs", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  for (const id of ["shortcut-receive", "shortcut-send", "shortcut-scan", "shortcut-transfer", "tab-home", "tab-money"]) {
    await expect(page.getByTestId(id).locator("svg.vicon").first()).toBeVisible();
    await expect(page.getByTestId(id).locator("img")).toHaveCount(0);
  }
  await expect(page.getByTestId("page-home").locator('img[src*=".png"]')).toHaveCount(0);
  await expect(page.locator(".compact-topbar-logo")).toBeVisible();
});

test("a syncing Home says so once, with its progress, and the pill opens the sync sheet", async ({ page }) => {
  await open(page, "empty-syncing", "&device=ios");
  const pill = page.getByTestId("hero-sync");
  await expect(pill).toBeVisible();
  await expect(pill).toHaveText(/Syncing \d+(\.\d)?%/);
  // The caption stays for assistive tech only.
  expect((await box(page, "hero-sync-line")).width).toBeLessThanOrEqual(1);
  await expect(page.locator(".page-overview .history-syncing")).toBeHidden();
  await pill.tap();
  await expect(page.locator(".sheet")).toBeVisible();
});

test("a stopped sync reads short in the pill", async ({ page }) => {
  await open(page, "wallet-behind-stopped", "&device=ios");
  await expect(page.getByTestId("hero-sync")).toHaveText("Sync stopped");
});

test("the wallet switcher opens a sheet titled Wallets, its actions as rows", async ({ page }) => {
  await open(page, "two-wallets", "&device=ios");
  await page.getByTestId("toolbar-wallet-picker").tap();
  const menu = page.getByTestId("toolbar-wallet-menu");
  await expect(menu.locator(".wallet-menu-title")).toHaveText("Wallets");
  await expect(page.getByTestId("toolbar-menu-manage-wallets").locator("svg.vicon")).toHaveCount(2);
});

test("one wallet: Home's bar has the brand in the middle and nothing to switch", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  await expect(page.getByTestId("toolbar-wallet-picker")).toHaveCount(0);
  const bar = await box(page, "compact-topbar");
  const logo = (await page.locator(".compact-topbar-logo").boundingBox())!;
  expect(Math.abs(logo.x + logo.width / 2 - (bar.x + bar.width / 2))).toBeLessThan(2);
});

test("hidden amounts on a phone are dots", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  await page.getByTestId("compact-discreet").tap();
  await expect(page.getByTestId("hero-amount")).toContainText("••••");
});

test("a tap draws no focus ring; the keyboard does", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  await tab(page, "activity");
  await page.getByTestId("tx-list").waitFor();
  const outline = () => page.evaluate(() => getComputedStyle(document.activeElement as Element).outlineStyle);
  await page.getByTestId("tab-home").tap();
  await page.getByTestId("tab-home").focus();
  expect(await outline()).toBe("none");
  await page.keyboard.press("Tab");
  expect(await page.locator("html").getAttribute("data-input")).toBe("keyboard");
  expect(await outline()).not.toBe("none");
});

test("joining DashPay is one row on a phone's Home that can be put away, and stays away", async ({ page }) => {
  await open(page, "funded", "&device=ios");
  const row = page.getByTestId("home-join-row");
  await expect(row).toBeVisible();
  await expect(page.getByTestId("dashpay-card")).toBeHidden();
  await expect(page.getByTestId("home-join-open")).toHaveText("Get a DashPay username");
  await page.getByTestId("home-join-dismiss").tap();
  await expect(row).toHaveCount(0);
  await expect(page.getByTestId("history-see-all")).toBeFocused();
  await page.reload();
  await page.getByTestId("hero").waitFor();
  await expect(row).toHaveCount(0);
});

test("a phone's Home says no more than it must", async ({ page }) => {
  await open(page, "funded", "&device=ios");
  await expect(page.getByTestId("hero-rates-note")).toBeHidden();
  await expect(page.getByTestId("see-all")).toBeHidden();
  await expect(page.locator(".tx-group-weekday").first()).toBeHidden();
  await expect(page.getByTestId("page-home")).not.toContainText("Tap to hide");
});

test("a pushed page's bar is native to each OS: a round back on iOS, Material's arrow and start title on Android", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  await tab(page, "more");
  await page.getByTestId("more-settings").tap();
  const title = page.getByTestId("compact-title");
  await expect(title).toHaveCSS("text-align", "center");
  await open(page, "fiat", "&device=android");
  await tab(page, "more");
  await page.getByTestId("more-settings").tap();
  await expect(title).toHaveCSS("text-align", "start");
  await expect(page.getByTestId("compact-back").locator("path")).toHaveAttribute("d", /h-15/);
});

const ids = (page: Page, list: string) => page.getByTestId(list).locator("button").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));

test("the money sheet moves your Dash first, as Home's shortcuts do, then spends and buys it; titles only", async ({ page }) => {
  await open(page, "funded", "&device=ios&network=mainnet");
  const discs = (root: string) => page.locator(`${root} .vbadge`).evaluateAll((els) => els.slice(0, 4).map((e) => [...e.classList].filter((c) => c.startsWith("is-")).sort().join(" ")));
  await page.locator('[data-testid="shortcut-card"] .vbadge').first().waitFor();
  const shortcuts = await discs('[data-testid="shortcut-card"]');
  await page.getByTestId("tab-money").tap();
  const sheet = page.getByTestId("money-sheet");
  await sheet.waitFor();
  expect(await sheet.locator(".money-actions button").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")))).toEqual(["money-receive", "money-send", "money-scan", "money-transfer"]);
  expect(await discs('[data-testid="money-sheet"] .money-actions')).toEqual(shortcuts);
  expect(await ids(page, "money-products")).toEqual(["money-stores", "money-atms", "money-buy", "money-swap"]);
  await expect(page.getByTestId("money-scan")).toHaveText("Scan");
  await expect(page.getByTestId("money-transfer")).toHaveText("Transfer");
  await expect(sheet).not.toContainText(/Explore|Between your/);
  // Nothing in it arrives late: once the sheet has slid in, the products row stays where it is.
  await page.waitForTimeout(500);
  const before = (await page.getByTestId("money-products").boundingBox())!;
  await page.waitForTimeout(600);
  expect((await page.getByTestId("money-products").boundingBox())!.y).toBe(before.y);
  const vh = page.viewportSize()!.height;
  expect(before.y + before.height).toBeLessThanOrEqual(vh);
});

test("a product in the money sheet opens its own screen, titled by its name, in one tap", async ({ page }) => {
  await open(page, "funded", "&device=ios&network=mainnet&giftCards=on");
  await page.getByTestId("tab-money").tap();
  expect(await ids(page, "money-products")).toEqual(["money-stores", "money-atms", "money-buy", "money-swap"]);
  await page.getByTestId("money-sheet").locator(".sheet-close").tap();
  await expect(page.getByTestId("money-sheet")).toHaveCount(0);
  for (const [id, tab] of [["money-atms", "ATMs"], ["money-buy", "Buy Dash"], ["money-stores", "Stores"]] as const) {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId(id).tap();
    await expect(page.getByTestId("page-explore")).toBeVisible();
    await expect(page.getByTestId("explore-tabs")).toBeHidden();
    await expect(page.getByTestId("compact-title")).toHaveText(tab);
    await page.getByTestId("compact-back").tap();
    await page.getByTestId("hero").waitFor();
  }
});

test("Home's shortcut editor offers the spend and buy products", async ({ page }) => {
  await open(page, "funded", "&device=ios&network=mainnet&giftCards=on");
  await openShortcutEditor(page);
  const editor = page.getByTestId("shortcut-editor");
  for (const name of ["Stores", "ATMs", "Buy Dash"]) await expect(editor.getByText(name, { exact: true })).toHaveCount(1);
  // Gift cards are merchants in Stores: no entry of their own.
  await expect(editor.getByText("Gift cards", { exact: true })).toHaveCount(0);
  await expect(editor).not.toContainText("Explore");
});

test("a Shielded balance still syncing turns a small glyph beside its name, with no caption", async ({ page }) => {
  await open(page, "shielded-scanning", "&device=ios");
  const row = page.getByTestId("breakdown-shielded");
  await expect(row).toHaveAttribute("data-syncing", "true");
  await expect(row.locator(".breakdown-sync")).toBeVisible();
  await expect(row.locator(".breakdown-subtitle")).toBeHidden();
});

test("an iPhone SE's Home shows three history rows: the balances fold into one line", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 667 });
  await open(page, "fiat", "&device=ios&safeTop=20");
  await page.getByTestId("hero").waitFor();
  await settle(page);
  const bar = await box(page, "tab-bar");
  const rows = await page.locator(".page-overview .tx-row").evaluateAll((els) => els.map((e) => e.getBoundingClientRect().bottom));
  expect(rows.filter((b) => b <= bar.y - 16).length).toBeGreaterThanOrEqual(3);
  // Each balance is still there, its glyph and amount, and still opens its sheet.
  const cells = page.getByTestId("hero-breakdown").locator(".breakdown-cell");
  const first = (await cells.first().boundingBox())!;
  expect(Math.round((await cells.nth(1).boundingBox())!.y)).toBe(Math.round(first.y));
  await cells.nth(1).tap();
  await expect(page.getByTestId("balance-info-sheet")).toBeVisible();
});

test("the balance sheet gives the exact amount, with no paragraph and no tooltip over the next row", async ({ page }) => {
  await open(page, "fiat", "&device=ios");
  await page.getByTestId("breakdown-core").tap();
  const sheet = page.getByTestId("balance-info-sheet");
  await expect(sheet.getByTestId("balance-info-exact")).toBeVisible();
  await expect(sheet).not.toContainText("Your everyday Dash");
  await expect(page.locator(".breakdown-tooltip:visible")).toHaveCount(0);
});

test("on iOS the page fades and blurs under and beside the floating capsule, down to the home indicator", async ({ page }) => {
  await open(page, "fiat", "&device=ios&safeTop=62&safeBottom=34");
  const scrim = page.locator(".tab-bar-scrim");
  const vh = page.viewportSize()!.height;
  const s = (await scrim.boundingBox())!;
  const bar = await box(page, "tab-bar");
  expect(s.x).toBe(0);
  expect(Math.round(s.y + s.height)).toBe(vh);
  expect(s.y).toBeLessThan(bar.y);
  await expect(scrim).toHaveCSS("backdrop-filter", /blur/);
  await open(page, "fiat", "&device=android");
  await expect(page.locator(".tab-bar-scrim")).toBeHidden();
});
