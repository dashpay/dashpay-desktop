import { expect, test, type Locator, type Page } from "@playwright/test";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { fixtureUrl, openToolsTab, trackPageErrors } from "./helpers";

// Always QR, always button (owner 11-28): every place that hands an address, a payment link, a
// DashPay link or an xpub to someone else shows a QR code and a copy button, each one reachable by
// the user, at every window size down to the window's minimum (tauri.conf.json minWidth × minHeight).

const SIZES = [
  { name: "minimum", width: 920, height: 600 },
  { name: "default", width: 1280, height: 820 },
] as const;

/** The user can reach `target`: scrolled to (Playwright's actionability scroll), nothing covers its
 * centre, no box the user cannot scroll was scrolled to show it, and its whole box lies inside the
 * viewport and inside every ancestor that clips it. */
async function reachable(target: Locator) {
  await expect(target).toBeVisible();
  await target.click({ trial: true, timeout: 5_000 });
  const problem = await target.evaluate((el) => {
    const doc = document.scrollingElement;
    if (doc && (doc.scrollTop !== 0 || doc.scrollLeft !== 0)) return "the document was scrolled";
    const r = el.getBoundingClientRect();
    const inside = (b: { top: number; left: number; bottom: number; right: number }) =>
      r.top >= b.top - 1 && r.left >= b.left - 1 && r.bottom <= b.bottom + 1 && r.right <= b.right + 1;
    if (!inside({ top: 0, left: 0, bottom: innerHeight, right: innerWidth })) return `outside the viewport: ${JSON.stringify(r)}`;
    for (let a = el.parentElement; a; a = a.parentElement) {
      const style = getComputedStyle(a);
      const name = a.getAttribute("class") ?? a.tagName;
      const scrollsX = /auto|scroll/.test(style.overflowX);
      const scrollsY = /auto|scroll/.test(style.overflowY);
      if ((!scrollsY && a.scrollTop !== 0) || (!scrollsX && a.scrollLeft !== 0)) return `a box the user cannot scroll (${name}) was scrolled`;
      if (style.overflowX !== "visible" || style.overflowY !== "visible") {
        const b = a.getBoundingClientRect();
        const box = { top: b.top + a.clientTop, left: b.left + a.clientLeft, bottom: b.top + a.clientTop + a.clientHeight, right: b.left + a.clientLeft + a.clientWidth };
        if (!inside(box)) return `clipped by ${name}`;
      }
    }
    return null;
  });
  expect(problem).toBeNull();
}

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

const navigate = (page: Page, route: "profile" | "contacts") => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);

const SURFACES: Record<string, { scenario: string; show: (page: Page) => Promise<[Locator, ...Locator[]]> }> = {
  "Receive, Dash": {
    scenario: "funded",
    show: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      return [page.getByTestId("receive-qr"), page.getByTestId("receive-copy-address"), page.getByTestId("receive-copy-uri")];
    },
  },
  "Receive, Platform": {
    scenario: "funded",
    show: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("platform-receive-toggle").click();
      return [page.getByTestId("platform-receive-qr"), page.getByTestId("platform-receive-copy")];
    },
  },
  "Receive, Shielded": {
    scenario: "funded",
    show: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      return [page.getByTestId("shielded-receive-qr"), page.getByTestId("shielded-receive-copy")];
    },
  },
  "payment request": {
    scenario: "funded",
    show: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("request-label").fill("Rent");
      await page.getByTestId("request-amount").fill("0.25");
      const create = page.getByTestId("request-create");
      await expect(create).toBeEnabled();
      await create.click();
      const sheet = page.getByTestId("request-sheet");
      return [sheet.getByTestId("request-qr"), sheet.getByTestId("request-uri").getByRole("button")];
    },
  },
  "address book entry": {
    scenario: "funded",
    show: async (page) => {
      await openToolsTab(page, "addressBook");
      await page.getByTestId("address-book-receive").click();
      await page.getByTestId("address-book-table").locator("tr", { hasText: "Payroll" }).getByRole("button", { name: /QR code/ }).click();
      const sheet = page.getByTestId("address-book-qr");
      return [sheet.getByTestId("address-book-qr-code"), sheet.getByRole("button", { name: "Copy payment link" })];
    },
  },
  "wallet xpub": {
    scenario: "funded",
    show: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
      await page.getByTestId("settings-tabs-wallets").click();
      await page.getByTestId(`settings-wallet-${FIXTURE_WALLET_ID.slice(0, 8)}-xpub`).click();
      const sheet = page.getByTestId("settings-xpub-sheet");
      return [sheet.getByTestId("settings-xpub-qr"), sheet.getByTestId("settings-xpub-key").getByRole("button")];
    },
  },
  "Share username": {
    scenario: "dashpay-registered",
    show: async (page) => {
      await navigate(page, "profile");
      await page.getByTestId("profile-share").click();
      const sheet = page.getByTestId("profile-share-sheet");
      return [sheet.getByTestId("add-contact-qr"), sheet.getByTestId("add-contact-copy-link")];
    },
  },
  "Add contact, My QR": {
    scenario: "dashpay-registered",
    show: async (page) => {
      await navigate(page, "contacts");
      await page.getByTestId("contacts-add").click();
      await page.getByTestId("add-contact-tabs-myQr").click();
      return [page.getByTestId("add-contact-qr"), page.getByTestId("add-contact-copy-link")];
    },
  },
};

for (const size of SIZES) {
  for (const [name, surface] of Object.entries(SURFACES)) {
    test(`${name} shows its QR code and its copy button at the ${size.name} window size`, async ({ page }) => {
      await page.setViewportSize({ width: size.width, height: size.height });
      const errors = await open(page, surface.scenario);
      const [qr, ...buttons] = await surface.show(page);
      for (const target of [qr, ...buttons]) await reachable(target);
      for (const button of buttons) await expect(button).toBeEnabled();
      expect(errors).toEqual([]);
    });
  }
}
