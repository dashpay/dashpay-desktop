import { expect, test, type Page } from "./base";
import { openActivity, openPhone, settle, tab } from "./phone";
import { ROUTES, type Case } from "./routeCases";

// Every control a screen reader reaches on a phone has the name a sighted user reads: no control
// without a name, and none named by an internal id or a test id (the Android panel's tree showed
// "_r_3_", "tx-filter-min-note"). Read from the browser's accessibility tree (Playwright's ARIA
// snapshot), on every route and the sheets the panel opened. Onboarding is another lane's.

const CONTROLS = new Set(["button", "link", "textbox", "searchbox", "combobox", "checkbox", "switch", "radio", "slider", "spinbutton", "tab", "menuitem", "menuitemradio", "menuitemcheckbox", "option", "listbox", "radiogroup", "tablist"]);

const SHEETS: Case[] = [
  {
    name: "home while its balances are read (room kept for their rows)",
    scenario: "catching-up-nothing-yet",
    extra: "&hold=shielded_status&hold=platform_addresses",
    open: async (p) => {
      await p.getByTestId("hero-amount").waitFor();
    },
  },
  {
    name: "home scrolled, its total in the bar",
    open: async (p) => {
      await p.getByTestId("hero-amount").waitFor();
      // Home's parts may still be arriving: scroll again until the total is under the bar.
      await expect
        .poll(async () => {
          await p.getByTestId("page-home").evaluate((el) => el.scrollTo(0, 200));
          return p.locator('[data-testid="compact-topbar"][data-mini]').count();
        })
        .toBe(1);
    },
  },
  {
    name: "activity filters",
    open: async (p) => {
      await openActivity(p);
      await p.getByTestId("tx-filter-open").tap();
      await p.getByTestId("tx-filter-more").tap();
      await p.getByTestId("tx-filter-min").waitFor();
    },
  },
  {
    name: "transfer",
    open: async (p) => {
      await p.getByTestId("shortcut-transfer").tap();
      await p.getByTestId("transfer-sheet").waitFor();
    },
  },
  {
    name: "scan",
    open: async (p) => {
      await p.getByTestId("shortcut-scan").tap();
      await p.locator('[role="dialog"]').first().waitFor();
    },
  },
  {
    name: "add contact, searching",
    scenario: "dashpay-registered",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-search").locator("input").fill("ma");
      await p.getByTestId("add-contact-hit").first().waitFor();
    },
  },
  {
    name: "explore, choosing a place",
    extra: "&network=mainnet",
    open: async (p) => {
      await p.route(/tile|\.pbf|\.mvt/, (r) => r.fulfill({ status: 204 }));
      await ROUTES.find((r) => r.name === "explore")!.open(p);
      await p.getByTestId("explore-location").tap();
      await p.getByTestId("explore-place-input").fill("New");
      await p.getByTestId("explore-place-results").getByRole("button").first().waitFor();
    },
  },
];

/** Controls in the tree whose name is empty, or is an id or test id from the page. */
async function unnamed(page: Page): Promise<string[]> {
  const ids = await page.evaluate(() => [...document.querySelectorAll<HTMLElement>("[id], [data-testid]")].flatMap((el) => [el.id, el.dataset.testid ?? ""]).filter(Boolean));
  const internal = new Set(ids);
  const tree = await page.locator("body").ariaSnapshot();
  const bad: string[] = [];
  for (const line of tree.split("\n")) {
    const m = /^\s*- ([a-z]+)(?: "((?:[^"\\]|\\.)*)")?/.exec(line);
    if (!m || !CONTROLS.has(m[1])) continue;
    const name = (m[2] ?? "").trim();
    if (m[1] === "radiogroup" || m[1] === "tablist" || m[1] === "listbox") {
      if (name === "" || internal.has(name) || /^_r_/.test(name)) bad.push(line.trim());
      continue;
    }
    if (name === "" || internal.has(name) || /^_r_|^:r[0-9a-z]+:/.test(name)) bad.push(line.trim());
  }
  return bad;
}

for (const c of [...ROUTES, ...SHEETS])
  test(`${c.name}: every control has the name a sighted user reads`, async ({ page }) => {
    await openPhone(page, c.scenario ?? "funded", "light", c.extra ?? "");
    await c.open(page);
    await settle(page);
    expect(await unnamed(page)).toEqual([]);
  });
