import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import type { Route, ToolsTab } from "../src/api/generated/types";
import { EXPLORE_NETWORK, fixtureUrl, fontsReady, openExplore } from "./helpers";

const config = JSON.parse(readFileSync(new URL("../../../rust/crates/dw-app/tauri.conf.json", import.meta.url), "utf8")) as {
  app: { windows: { label: string; minWidth: number; minHeight: number }[] };
};
const mainWindow = config.app.windows.find((window) => window.label === "main");
if (!mainWindow) throw new Error("Missing Tauri main window configuration");
const { minWidth, minHeight } = mainWindow;
const widths = [...new Set([minWidth, 900, 1000, 1100, 1440])];

// The shell's generated route contract includes routes that are not in the sidebar.
const routeSource = readFileSync(new URL("../src/api/generated/types.ts", import.meta.url), "utf8");
const routeUnion = /^export type Route\s*=\s*("[\w-]+"(?:\s*\|\s*"[\w-]+")*)\s*;/m.exec(routeSource)?.[1];
if (!routeUnion) throw new Error("Expected Route to be a union of string literals");
const routes = routeUnion.split("|").map((literal) => JSON.parse(literal) as Route);

async function open(page: Page, route: Route) {
  const scenario = route === "masternodes" ? "governance" : route === "receive" ? "fiat-contacts" : "dashpay-registered";
  const network = route === "explore" || route === "swap" ? EXPLORE_NETWORK : "";
  await page.goto(fixtureUrl(scenario, "light", network));
  await page.getByTestId("sidebar").waitFor();
  if (route === "explore") await openExplore(page);
  else if (route === "walletConnect") {
    await page.getByTestId("sidebar-settings").click();
    await page.getByTestId("settings-walletconnect-toggle").check();
    await page.getByTestId("sidebar-walletConnect").click();
  } else await page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
  await page.getByTestId(`page-${route}`).waitFor();
  const ready: Partial<Record<Route, () => Promise<void>>> = {
    home: () => page.getByTestId("hero").waitFor(),
    pay: () => page.getByTestId("pay-address").waitFor(),
    activity: () => page.locator("[data-txid]").first().waitFor(),
    coinJoin: () => expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", "disabled"),
    contacts: () => page.getByTestId("contact-row").first().waitFor(),
    masternodes: () => page.getByTestId("proposal-list").waitFor(),
    notifications: () => page.getByTestId("notifications-new").getByTestId("bell-event")
      .filter({ hasText: "Bob Builder sent you a payment" }).waitFor(),
    marketplace: () => expect(page.getByTestId("marketplace-name-alice-art")).toContainText("Yours"),
    swap: () => expect(page.getByTestId("dex-start-sell")).toBeEnabled(),
    profile: async () => {
      await expect(page.getByTestId("profile-share")).toBeVisible();
      await expect(page.getByTestId("profile-outcomes")).toBeVisible();
      await expect(page.getByTestId("tokens-empty")).toBeVisible();
    },
    joinDashPay: () => expect(page.getByTestId("join-joined")).toContainText("@alice"),
  };
  await ready[route]?.();
  if (route === "receive") {
    await page.getByTestId("receive-qr").waitFor();
    await page.getByTestId("request-amount-toggle").waitFor();
  }
  if (route === "contacts") await page.getByRole("button", { name: "Accept Grace Hopper" }).waitFor();
  await expect(page.getByTestId(`page-${route}`).locator('.loading-state, [aria-busy="true"]')).toHaveCount(0);
  await fontsReady(page);
}

function horizontalOverflow(page: Page) {
  return page.evaluate(() => {
    const root = document.documentElement;
    const problems: string[] = [];
    const name = (el: Element) => el.getAttribute("data-testid") ?? `${el.localName}.${[...el.classList].join(".")}`;
    const scrolls = (overflowX: string) => overflowX === "auto" || overflowX === "scroll";
    const intentionalScroller = (el: Element) => scrolls(getComputedStyle(el).overflowX) && el.matches([
      ".table-card", // Data tables keep their columns usable by scrolling inside the card.
      ".identity-keys-wrap", // Key tables scroll within their own wrapper.
    ].join(","));

    if (root.scrollWidth > root.clientWidth) {
      problems.push(`document scrolls: ${root.scrollWidth} > ${root.clientWidth}`);
    }

    // Measure HTML and whole SVGs. SVG drawing primitives are clipped by their viewBox.
    for (const el of document.querySelectorAll("body *, body")) {
      if (!(el instanceof HTMLElement || el instanceof SVGSVGElement)) continue;
      if (el.closest(".sr-only") || !el.checkVisibility({ visibilityProperty: true })) continue;
      const box = el.getBoundingClientRect();
      if (!box.width || !box.height) continue;

      const overflowX = getComputedStyle(el).overflowX;
      if (scrolls(overflowX) && !intentionalScroller(el) && el.scrollWidth > el.clientWidth + 1) {
        problems.push(`${name(el)} scrolls: ${el.scrollWidth} > ${el.clientWidth}`);
      }

      for (let container = el.parentElement; container; container = container.parentElement) {
        if (getComputedStyle(container).overflowX === "visible" && container !== root) continue;
        if (intentionalScroller(container)) break;
        const left = container === root ? 0 : container.getBoundingClientRect().left + container.clientLeft;
        const right = left + container.clientWidth;
        if (box.left < left - 1 || box.right > right + 1) {
          problems.push(`${name(el)} [${box.left.toFixed(1)}, ${box.right.toFixed(1)}] exceeds ${name(container)} [${left}, ${right}]`);
          break;
        }
      }
    }
    return problems;
  });
}

for (const width of widths) {
  test.describe(`${width}px`, () => {
    test.use({ viewport: { width, height: minHeight } });

    for (const route of routes) {
      test(`${route} fits horizontally`, async ({ page }) => {
        await open(page, route);
        expect(await horizontalOverflow(page)).toEqual([]);
      });
    }
    // The Tools tabs with wide tables: a table scrolls inside its card, and nothing in it widens the window.
    for (const [tab, ready] of [["coinSelection", "coin-table"], ["peers", "peers-table"], ["addressBook", "address-book-table"]] as [ToolsTab, string][]) {
      test(`Tools ${tab} fits horizontally`, async ({ page }) => {
        await page.goto(fixtureUrl("funded", "light"));
        await page.getByTestId("sidebar").waitFor();
        await page.evaluate((tab) => window.__dwFixture!.shellCommand({ kind: "tools", tab }), tab);
        await page.getByTestId(ready).waitFor();
        await fontsReady(page);
        expect(await horizontalOverflow(page)).toEqual([]);
      });
    }
  });
}

test("Receive's two cards share a row at 1000px and its amount controls fit the request card", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: minHeight });
  await open(page, "receive");
  const address = (await page.getByTestId("receive-card").boundingBox())!;
  const form = (await page.getByTestId("request-form").boundingBox())!;
  expect.soft(form.y).toBeLessThan(address.y + address.height);
  expect.soft(form.x).toBeGreaterThanOrEqual(address.x + address.width - 1);
  for (const id of ["request-amount", "request-amount-toggle"]) {
    const control = page.getByTestId(id);
    await expect(control).toBeVisible();
    const box = (await control.boundingBox())!;
    expect.soft(box.x, id).toBeGreaterThanOrEqual(form.x - 1);
    expect.soft(box.x + box.width, id).toBeLessThanOrEqual(form.x + form.width + 1);
  }
  expect(await horizontalOverflow(page)).toEqual([]);
});

async function openIncomingContact(page: Page) {
  await page.setViewportSize({ width: minWidth, height: minHeight });
  await open(page, "contacts");
  const row = page.getByTestId("contact-row").filter({ has: page.getByText("Grace Hopper", { exact: true }) });
  const username = row.locator(".contact-row-username");
  const usernameText = username.getByText("@grace", { exact: true });
  await expect(usernameText).toBeVisible();
  await usernameText.scrollIntoViewIfNeeded();
  return { row, username, usernameText };
}

function usernameIsVisible(text: Element): boolean {
  const row = text.closest('[data-testid="contact-row"]');
  if (!row || !text.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
  const range = document.createRange();
  range.selectNodeContents(text);
  const bounds = range.getBoundingClientRect();
  const x = bounds.left + bounds.width / 2;
  const y = bounds.top + bounds.height / 2;
  if (!row.contains(document.elementFromPoint(x, y))) return false;

  // WebKit can hit inline text even when its inset clip hides it.
  const pixels = (offset: string, size: number, layoutSize: number) => offset.endsWith("%")
    ? Number.parseFloat(offset) * size / 100
    : Number.parseFloat(offset) * size / layoutSize;
  for (let node: Element | null = text; node && row.contains(node); node = node.parentElement) {
    const inset = /^inset\(([^()]*)\)(?: border-box)?$/.exec(getComputedStyle(node).clipPath)?.[1];
    if (!inset) continue;
    const [top, right = top, bottom = top, left = right] = inset.split(" round ", 1)[0].trim().split(/\s+/);
    const box = node.getBoundingClientRect();
    if (!(node instanceof HTMLElement) || !node.offsetWidth || !node.offsetHeight) return false;
    if (bounds.left < box.left + pixels(left, box.width, node.offsetWidth) - 0.5
      || bounds.right > box.right - pixels(right, box.width, node.offsetWidth) + 0.5
      || bounds.top < box.top + pixels(top, box.height, node.offsetHeight) - 0.5
      || bounds.bottom > box.bottom - pixels(bottom, box.height, node.offsetHeight) + 0.5) return false;
  }
  return true;
}

test("the incoming request's name and username are not collapsed at the minimum width", async ({ page }) => {
  const { row, username, usernameText } = await openIncomingContact(page);
  expect(await usernameText.evaluate(usernameIsVisible), "the entire username text is visible").toBe(true);
  for (const label of [row.locator(".contact-row-name"), username]) {
    await expect(label).toBeVisible();
    const { clientWidth, scrollWidth } = await label.evaluate((el) => ({
      clientWidth: el.clientWidth,
      scrollWidth: el.scrollWidth,
    }));
    expect(clientWidth).toBeGreaterThan(0);
    expect(scrollWidth).toBeLessThanOrEqual(clientWidth + 1);
  }
});

for (const [name, target, property, value, visible] of [
  ["pointer events pass through the text", "text", "pointer-events", "none", true],
  ["an inset extends beyond the text", "text", "clip-path", "inset(-100px)", true],
  ["an inset hides the text", "text", "clip-path", "inset(50%)", false],
  ["an inset hides the wrapper", "wrapper", "clip-path", "inset(50%)", false],
] as const) {
  test(`incoming username visibility when ${name}`, async ({ page }) => {
    const { username, usernameText } = await openIncomingContact(page);
    const element = target === "text" ? usernameText : username;
    await element.evaluate((el, { property, value }) => el.style.setProperty(property, value), { property, value });
    expect(await usernameText.evaluate(usernameIsVisible)).toBe(visible);
  });
}

test("Receive request controls fit onscreen at 900px with the sidebar visible", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: minHeight });
  await open(page, "receive");
  const viewport = (await page.getByTestId("page-receive").boundingBox())!;
  const address = (await page.getByTestId("receive-card").boundingBox())!;
  const form = (await page.getByTestId("request-form").boundingBox())!;
  expect.soft(form.y).toBeGreaterThanOrEqual(address.y + address.height);
  expect.soft(form.x + form.width).toBeLessThanOrEqual(viewport.x + viewport.width);
  for (const id of ["request-label", "request-message", "request-amount-toggle", "request-create"]) {
    const control = page.getByTestId(id);
    await expect(control).toBeVisible();
    const box = (await control.boundingBox())!;
    expect.soft(box.x + box.width, id).toBeLessThanOrEqual(Math.min(form.x + form.width, viewport.x + viewport.width));
  }
});

test("Receive fits a fiat request at 920px", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: minHeight });
  await open(page, "receive");
  await page.getByTestId("request-amount-toggle").click();
  await page.getByTestId("request-amount").fill("25.50");
  await expect(page.getByTestId("request-amount-other")).toContainText("DASH");
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("incoming username fits a scaled inset", async ({ page }) => {
  const { username, usernameText } = await openIncomingContact(page);
  await username.evaluate((el) => {
    el.style.cssText = "width:160px; transform:scale(.75); transform-origin:left center; clip-path:inset(0 110px 0 0)";
  });
  expect(await usernameText.evaluate(usernameIsVisible)).toBe(true);
});

test("incoming username loses its first glyph to a parent inset", async ({ page }) => {
  const { row, usernameText } = await openIncomingContact(page);
  await row.locator(".contact-row-text").evaluate((el) => el.style.clipPath = "inset(0 0 0 12px)");
  expect(await usernameText.evaluate(usernameIsVisible)).toBe(false);
});
