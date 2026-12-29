import { expect, test, type Page } from "@playwright/test";
import type { Route } from "../src/api/generated/types";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seedExplainerDismissed } from "./coinjoin";
import { fixtureUrl, openPaySection, SHELL_WIDTHS } from "./helpers";
import { PAYEE } from "./wallet";

// The page shell: at a narrow, the default and a wide window, with the sidebar open and collapsed,
// every page's column (its header included) and every sheet are centred in the content pane, the
// window less the sidebar, and never wider than it.

const ROUTES: Route[] = [
  "home",
  "pay",
  "receive",
  "swap",
  "contacts",
  "activity",
  "coinJoin",
  "marketplace",
  "notifications",
  "profile",
  "settings",
  "tools",
  "joinDashPay",
];
/** Form-wide forms and cards inside a column: each centres in the pane too, not only its column. */
const NARROW = ".pay-form, .registration";

/** The content pane's centre and width as `el` sees it: its scroller's client box (no scrollbar
 * gutter), and where the sidebar ends. Also returns `contentWidth` (width minus horizontal padding)
 * so content-box and border-box (`page-fill`) columns compare directly. */
async function placement(page: Page, selector: string) {
  return page.locator(selector).first().evaluate((el) => {
    let scroller: Element | null = el.parentElement;
    while (scroller && !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
    const area = (scroller ?? document.querySelector(".app-pages main")!) as HTMLElement;
    const a = area.getBoundingClientRect();
    const b = el.getBoundingClientRect();
    const s = getComputedStyle(el);
    const contentWidth = b.width - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight);
    return { paneLeft: a.left, paneCentre: a.left + area.clientWidth / 2, paneWidth: area.clientWidth, centre: b.left + b.width / 2, width: b.width, contentWidth, sidebarRight: document.querySelector(".sidebar")!.getBoundingClientRect().right };
  });
}

async function setCollapsed(page: Page, collapsed: boolean) {
  const toggle = page.getByTestId("sidebar-toggle");
  if ((await toggle.getAttribute("aria-expanded")) === String(collapsed)) await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", String(!collapsed));
}

for (const [name, size] of Object.entries(SHELL_WIDTHS)) {
  for (const collapsed of [false, true]) {
    test(`the column and sheets are centred in the content pane at the ${name} width, sidebar ${collapsed ? "collapsed" : "open"}`, async ({ page }) => {
      await page.setViewportSize(size);
      await page.goto(fixtureUrl("dashpay-registered", "light"));
      await page.getByTestId("toolbar").waitFor();
      await setCollapsed(page, collapsed);
      let sharedWidth: number | null = null;
      let sharedCentre: number | null = null;
      for (const route of ROUTES) {
        await page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);
        await page.getByTestId(`page-${route}`).locator(".page-column").first().waitFor();
        const c = await placement(page, `[data-testid="page-${route}"] .page-column`);
        expect(c.sidebarRight, `${route}: the pane starts after the sidebar`).toBeLessThanOrEqual(c.paneLeft + 1);
        expect(Math.abs(c.centre - c.paneCentre), `${route} at ${name}: column centre`).toBeLessThanOrEqual(1);
        expect(c.width, `${route} at ${name}`).toBeLessThanOrEqual(c.paneWidth + 0.5);
        if (sharedWidth === null) {
          sharedWidth = c.contentWidth;
          sharedCentre = c.centre;
        } else {
          expect(Math.abs(c.contentWidth - sharedWidth), `${route} at ${name}: shared column width`).toBeLessThanOrEqual(1);
          expect(Math.abs(c.centre - sharedCentre!), `${route} at ${name}: shared column centre`).toBeLessThanOrEqual(1);
        }
        const narrow = page.locator(`[data-testid="page-${route}"] .page-column`).first().locator(NARROW);
        if (await narrow.count()) {
          const f = await placement(page, `[data-testid="page-${route}"] .page-column :is(${NARROW})`);
          expect(Math.abs(f.centre - f.paneCentre), `${route} at ${name}: form centre`).toBeLessThanOrEqual(1);
        }
      }
      // A sheet centres in the pane too (the scrim still covers the window).
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
      await page.getByTestId("shortcut-transfer").click();
      const sheet = page.getByTestId("transfer-sheet");
      await sheet.waitFor();
      // The scrim spans the window; the pane is the window less the sidebar.
      const box = (await sheet.boundingBox())!;
      const sidebarRight = (await page.getByTestId("sidebar").boundingBox())!;
      const paneCentre = (sidebarRight.x + sidebarRight.width + size.width) / 2;
      expect(Math.abs(box.x + box.width / 2 - paneCentre), `transfer sheet at ${name}`).toBeLessThanOrEqual(1);
    });
  }
}

for (const [name, size] of Object.entries(SHELL_WIDTHS)) {
  for (const collapsed of [false, true]) {
    test(`Join DashPay's registration card centres at formMaxWidth inside the shared column at the ${name} width, sidebar ${collapsed ? "collapsed" : "open"}`, async ({ page }) => {
      await page.setViewportSize(size);
      await page.goto(fixtureUrl("funded", "light"));
      await page.getByTestId("toolbar").waitFor();
      await setCollapsed(page, collapsed);
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
      await page.getByTestId("join-create").click();
      await page.locator('[data-testid="page-joinDashPay"] .registration').first().waitFor();
      const col = await placement(page, '[data-testid="page-joinDashPay"] .page-column');
      const f = await placement(page, '[data-testid="page-joinDashPay"] .registration');
      expect(Math.abs(col.centre - col.paneCentre), `registration column at ${name}`).toBeLessThanOrEqual(1);
      expect(Math.abs(f.centre - f.paneCentre), `registration card centre at ${name}`).toBeLessThanOrEqual(1);
      expect(f.width, `registration card stays within formMaxWidth at ${name}`).toBeLessThanOrEqual(640 + 1);
      expect(f.width, `registration card stays within its column at ${name}`).toBeLessThanOrEqual(col.contentWidth + 1);
    });
  }
}

for (const [name, size] of Object.entries(SHELL_WIDTHS)) {
  for (const collapsed of [false, true]) {
    test(`Pay shows a full 34-character recipient address without clipping at the ${name} width, sidebar ${collapsed ? "collapsed" : "open"}`, async ({ page }) => {
      expect(PAYEE).toHaveLength(34);
      await page.setViewportSize(size);
      await page.goto(fixtureUrl("funded", "light"));
      await page.getByTestId("toolbar").waitFor();
      await setCollapsed(page, collapsed);
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
      const address = page.getByTestId("pay-address");
      await address.fill(PAYEE);
      await expect(address).toHaveValue(PAYEE);
      await page.getByTestId("pay-recipient-clear").waitFor();
      const form = await placement(page, '[data-testid="page-pay"] .pay-form.pay-panel');
      expect(Math.abs(form.centre - form.paneCentre), `pay form centre at ${name}`).toBeLessThanOrEqual(1);
      expect(form.width, `pay form stays within contentMaxWidth at ${name}`).toBeLessThanOrEqual(760 + 1);
      const fit = await address.evaluate((el: HTMLInputElement) => {
        const s = getComputedStyle(el);
        const contentWidth = el.clientWidth - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight);
        const canvas = document.createElement("canvas").getContext("2d")!;
        canvas.font = `${s.fontWeight} ${s.fontSize} ${s.fontFamily}`;
        const textWidth = canvas.measureText(el.value).width;
        return { scrollWidth: el.scrollWidth, clientWidth: el.clientWidth, contentWidth, textWidth };
      });
      expect(fit.scrollWidth, `pay address does not overflow horizontally at ${name}`).toBeLessThanOrEqual(fit.clientWidth + 1);
      expect(fit.textWidth, `all 34 characters fit inside the pay address input at ${name}`).toBeLessThanOrEqual(fit.contentWidth);
    });
  }
}

// A large sheet is wider than the pane at a 1024 window: it narrows to the pane and centres in it,
// as the smaller sizes do, rather than starting at the pane's edge.
for (const collapsed of [false, true]) {
  test(`a large sheet centres in the content pane at a 1024 window, sidebar ${collapsed ? "collapsed" : "open"}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.setViewportSize({ width: 1024, height: 700 });
    await page.goto(fixtureUrl("mn-list", "light"));
    await page.getByTestId("toolbar").waitFor();
    await setCollapsed(page, collapsed);
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-facts").waitFor();
    await page.getByTestId("mn-page-more").click();
    await page.getByRole("menuitem", { name: "Masternode keys" }).click();
    await page.getByTestId("mn-keys").waitFor();
    const sheet = page.locator("[role=dialog]");
    await expect(sheet).toHaveClass(/\bsheet-large\b/);
    const box = (await sheet.boundingBox())!;
    const sidebar = (await page.getByTestId("sidebar").boundingBox())!;
    const paneLeft = sidebar.x + sidebar.width;
    const paneCentre = (paneLeft + 1024) / 2;
    expect(Math.abs(box.x + box.width / 2 - paneCentre), "large sheet centre").toBeLessThanOrEqual(1);
    expect(box.x, "the sheet stays in the pane").toBeGreaterThanOrEqual(paneLeft);
    expect(box.x + box.width).toBeLessThanOrEqual(1024);
  });
}

/** Left and right edges of the first match, in px. */
async function edges(page: Page, selector: string) {
  const b = (await page.locator(selector).first().boundingBox())!;
  return { left: Math.round(b.x), right: Math.round(b.x + b.width) };
}

// Pay's folded sections line up with the rows around them: their buttons sit on the rows' edge in
// one row, each section opens under that row at the rows' width, and the row itself never moves.
// CoinJoin's session details line up with their card's rows: hairlines span the card.
test("Pay's Add note and Advanced sit on the rows' edge, and open under their row without moving it", async ({ page }) => {
  await page.setViewportSize(SHELL_WIDTHS.default);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-from-core-balance").waitFor();
  const row = await edges(page, "[data-testid=pay-recipient]");
  const card = await edges(page, "[data-testid=pay-address-form]");
  expect(await edges(page, "[data-testid=pay-footer]"), "the footer's hairline spans the card").toEqual(card);
  const toggles = ["pay-add-note-toggle", "pay-add-recipient", "pay-more-options-toggle"];
  const boxes = () => Promise.all(toggles.map((id) => page.getByTestId(id).boundingBox()));
  const before = await boxes();
  expect(Math.round(before[0]!.x), "the first button on the rows' edge").toBe(row.left);
  expect(new Set(before.map((b) => Math.round(b!.y + b!.height / 2))).size, "the buttons share one row").toBe(1);
  await openPaySection(page, "pay-add-note");
  await openPaySection(page, "pay-more-options");
  expect(await boxes(), "the row stays where it was").toEqual(before);
  for (const id of ["pay-add-note", "pay-more-options"]) {
    expect(await edges(page, `[data-testid=${id}]`), `${id}: as wide as the rows`).toEqual(row);
    expect((await page.getByTestId(id).boundingBox())!.y, `${id}: under its row`).toBeGreaterThan(before[0]!.y + before[0]!.height);
  }
});

test("CoinJoin's session details open in a sheet, their rows and table on one edge", async ({ page }) => {
  await seedExplainerDismissed(page);
  await page.setViewportSize(SHELL_WIDTHS.default);
  await page.goto(fixtureUrl("coinjoin-mixing", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
  const more = await edges(page, "[data-testid=coinjoin-more]");
  await page.getByTestId("coinjoin-details-open").click();
  await page.getByTestId("coinjoin-sessions").waitFor();
  expect(await edges(page, "[data-testid=coinjoin-more]"), "the page doesn't move").toEqual(more);
  const body = await edges(page, "[data-testid=coinjoin-details] .coinjoin-details");
  expect(await edges(page, ".coinjoin-details-list"), "its rows on the sheet's edges").toEqual(body);
  expect(await edges(page, "[data-testid=coinjoin-sessions]"), "its table on the sheet's edges").toEqual(body);
});

test("the sidebar collapses to an icon rail by its button or Ctrl+B, keeps each item's name, and stays so after a restart", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  const toggle = page.getByTestId("sidebar-toggle");
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(toggle).toHaveAccessibleName(/^Collapse sidebar \((Ctrl\+B|⌘B)\)$/);
  const shortcut = (await toggle.getAttribute("aria-label"))!.includes("⌘") ? "Meta+b" : "Control+b";
  const before = (await page.getByTestId("sidebar").boundingBox())!.width;
  // Behind a sheet the shortcut does nothing: the open sheet does not move.
  await page.getByTestId("shortcut-transfer").click();
  await page.getByTestId("transfer-body").waitFor();
  await page.keyboard.press(shortcut);
  await page.waitForTimeout(300);
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);
  await page.keyboard.press(shortcut);
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(toggle).toHaveAccessibleName(/^Expand sidebar/);
  const rail = (await page.getByTestId("sidebar").boundingBox())!.width;
  expect(rail).toBe(64);
  await expect(page.getByTestId("sidebar-pay")).toHaveAccessibleName("Send");
  await page.getByTestId("sidebar-pay").hover();
  await expect(page.getByTestId("sidebar").locator('[role="tooltip"]:visible')).toHaveText("Send");
  await page.reload();
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("sidebar-toggle")).toHaveAttribute("aria-expanded", "false");
  await page.getByTestId("sidebar-toggle").click();
  await expect(page.getByTestId("sidebar-toggle")).toHaveAttribute("aria-expanded", "true");
  expect((await page.getByTestId("sidebar").boundingBox())!.width).toBe(before);
});

test("sidebar redesign puts the panel control in the header and keeps it under the pointer", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const sidebar = page.getByTestId("sidebar");
  const toggle = sidebar.getByTestId("sidebar-toggle");
  await expect(toggle.locator("svg")).toBeVisible();
  const controls = await toggle.getAttribute("aria-controls");
  await expect(sidebar.locator(".sidebar-nav")).toHaveAttribute("id", controls!);
  await page.keyboard.press("Tab");
  await toggle.focus();
  await expect(toggle).toHaveCSS("outline-width", "2px");
  await expect(sidebar.locator('[role="tooltip"]:visible')).toHaveText(/^Collapse sidebar \((Ctrl\+B|⌘B)\)$/);
  const before = (await toggle.boundingBox())!;
  expect(before.y).toBeLessThan((await sidebar.getByTestId("sidebar-home").boundingBox())!.y);
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(await toggle.boundingBox()).toEqual(before);
});

test("the narrow Send hint leaves the balance visible and stays reachable", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("dashpay-avatars", "light"));
  const sidebar = page.getByTestId("sidebar");
  await sidebar.getByTestId("sidebar-toggle").click();
  await sidebar.getByTestId("sidebar-pay").hover();
  const tooltip = sidebar.locator('[role="tooltip"]:visible');
  await expect(tooltip).toHaveText("Send");
  const hint = (await tooltip.boundingBox())!;
  const total = (await page.getByTestId("hero-amount").boundingBox())!;
  expect(hint.x + hint.width <= total.x || hint.y >= total.y + total.height).toBe(true);
  await page.mouse.move(hint.x + hint.width / 2, hint.y + hint.height / 2, { steps: 10 });
  await expect(tooltip).toBeVisible();
});

test("sidebar toggle tooltip stays reachable across the gap in both panel states", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const toggle = page.getByTestId("sidebar-toggle");
  const tooltip = page.getByTestId("sidebar").locator('[role="tooltip"]:visible');
  for (const collapsed of [false, true]) {
    await setCollapsed(page, collapsed);
    await page.mouse.move(0, 0);
    await toggle.hover();
    await expect(tooltip).toHaveText(collapsed ? /^Expand sidebar/ : /^Collapse sidebar/);
    const box = (await tooltip.boundingBox())!;
    await page.mouse.move(box.x + 4, box.y + box.height / 2, { steps: 20 });
    await expect(tooltip).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(tooltip).toHaveCount(0);
  }
});

test("sidebar redesign keeps rail icons aligned, exposes route tooltips and retains badges and selection", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "dark"));
  const sidebar = page.getByTestId("sidebar");
  const tooltip = sidebar.locator('[role="tooltip"]:visible');
  const home = sidebar.getByTestId("sidebar-home");
  const contacts = sidebar.getByTestId("sidebar-contacts");
  const badge = contacts.getByTestId("sidebar-contacts-badge");
  await expect(badge).toHaveText("2");
  await sidebar.getByTestId("sidebar-toggle").click();
  const buttons = sidebar.locator(".sidebar-item");
  const iconCentres = await buttons.locator("svg").evaluateAll((icons) => icons.map((icon) => {
    const { x, width } = icon.getBoundingClientRect();
    return x + width / 2;
  }));
  expect(new Set(iconCentres).size).toBe(1);
  await expect(badge).toBeVisible();
  await expect(home).toHaveAttribute("aria-current", "page");
  for (const button of await buttons.all()) {
    const label = await button.locator(".sidebar-title").textContent();
    await button.hover();
    await expect(tooltip).toHaveText(label!);
    const box = (await tooltip.boundingBox())!;
    const nav = (await sidebar.boundingBox())!;
    const trigger = (await button.boundingBox())!;
    expect(box.x).toBeGreaterThan(nav.x + nav.width);
    expect(Math.abs(box.y + box.height / 2 - (trigger.y + trigger.height / 2))).toBeLessThanOrEqual(1);
  }
  await page.keyboard.press("Escape");
  await expect(tooltip).toHaveCount(0);
  await contacts.click();
  await expect(contacts).toHaveAttribute("aria-current", "page");
});

test("sidebar redesign keeps sync status fully inside the content pane at minimum width", async ({ page }) => {
  await page.setViewportSize(SHELL_WIDTHS.narrow);
  await page.goto(fixtureUrl("funded", "light"));
  const sidebar = page.getByTestId("sidebar");
  const status = page.getByTestId("status-bar");
  const text = status.getByTestId("status-state");
  for (const collapsed of [false, true]) {
    await setCollapsed(page, collapsed);
    await expect(text).toHaveText("Up to date");
    const nav = (await sidebar.boundingBox())!;
    const bar = (await status.boundingBox())!;
    const label = (await text.boundingBox())!;
    expect(bar.x).toBe(nav.x + nav.width);
    expect(nav.y + nav.height).toBe(bar.y + bar.height);
    expect(label.x).toBeGreaterThan(bar.x);
    expect(label.x + label.width).toBeLessThan(bar.x + bar.width);
    expect(await status.evaluate((el) => el.scrollWidth)).toBeLessThanOrEqual(bar.width);
  }
});
