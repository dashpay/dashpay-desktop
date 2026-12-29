import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_MERCHANT_TEXT } from "../src/fixture/explore";
import { collapseRepeat } from "../src/format/addressLines";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { EXPLORE_NETWORK, fixtureUrl, openExplore, openTransfer, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";
import { checkArea, PSEUDO } from "./pseudo";

// Localization (MP-14): the copy that lives outside the screen files, under the two pseudo-locales
// (./pseudo.ts): Shielded's syncing text and sync line where Receive, Transfer, Pay from Shielded and
// Home show them, Explore's gift card signup, and the shell's toasts for a lock the engine refused and a
// link that was not opened.

/** Amounts and counts. */
// Amounts, and the Shielded address Receive shows while the first scan runs.
const DATA = [/^\u2066?[+−-]?[\p{Nd}.,٫٬\s<\u2060\u2069]+( (t?DASH|mDASH|μDASH|duffs))?$/u, /^t?dash1[a-z0-9]{15,}$/];

const either = (texts: string[]) => [...new Set(texts)].map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
const PLACE = either(FIXTURE_MERCHANT_TEXT.flatMap((m) => m.places.map(collapseRepeat)));
const monogram = (name: string) => {
  const words = name.replace(/[^\p{L}\p{N} ]/gu, " ").trim().split(/\s+/);
  return (words.length > 1 ? words[0][0] + words[1][0] : words[0].slice(0, 2)).toUpperCase();
};

/** Explore's directory: the fixture's merchant names, their monograms, and their places' streets and
 * cities, alone or joined by a comma. */
const MERCHANTS = [
  new RegExp(`^(?:${either(FIXTURE_MERCHANT_TEXT.map((m) => m.name))})$`),
  new RegExp(`^(?:${either(FIXTURE_MERCHANT_TEXT.map((m) => monogram(m.name)))})$`),
  new RegExp(`^(?:${PLACE})(?:, (?:${PLACE}))*$`),
];

const command = (page: Page, c: object) => page.evaluate((c) => window.__dwFixture!.shellCommand(c as never), c);

const open = async (page: Page, scenario: string, theme: Theme, lang: string, extra = "") => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme, `&lang=${lang}${extra}`));
  await page.getByTestId("toolbar").waitFor();
};

interface State {
  scenario: string;
  /** More of the fixture URL, after the scenario, theme and language. */
  extra?: string;
  roots: string[];
  /** Text in the roots that is data, on top of `DATA`. */
  data?: RegExp[];
  go: (page: Page) => Promise<void>;
}

export const STATES: Record<string, State> = {
  explore: {
    scenario: "funded",
    extra: EXPLORE_NETWORK,
    roots: ["page-explore"],
    data: MERCHANTS,
    go: openExplore,
  },
  "home-syncing": {
    scenario: "shielded-syncing-pending",
    roots: ["balance-info-sheet"],
    go: async (p) => {
      await p.getByTestId("breakdown-shielded").click();
      await expect(p.getByTestId("pending-row")).toHaveAttribute("data-state", "pending");
    },
  },
  "receive-syncing": {
    scenario: "shielded-syncing-pending",
    roots: ["page-receive"],
    go: async (p) => {
      await p.getByTestId("sidebar-receive").click();
      await p.getByTestId("shielded-receive-open").click();
      await expect(p.getByTestId("shielded-receive-progress")).toBeVisible();
      await expect(p.getByTestId("shielded-receive-address")).toBeVisible();
    },
  },
  "transfer-syncing": {
    scenario: "shielded-syncing-pending",
    roots: ["transfer-sheet"],
    go: async (p) => {
      await openTransfer(p, "coreToShielded");
      await expect(p.getByTestId("transfer-continue")).toBeDisabled();
    },
  },
  "pay-syncing": {
    scenario: "shielded-syncing",
    roots: ["pay-address-form"],
    go: async (p) => {
      await p.getByTestId("sidebar-pay").click();
      await p.getByTestId("pay-from-shielded").getByRole("radio").check();
      await expect(p.getByTestId("pay-problem")).toBeVisible();
      await expect(p.getByTestId("pay-continue")).toBeDisabled();
    },
  },
};

for (const theme of FUNCTIONAL_THEMES)
  for (const pseudo of PSEUDO)
    for (const [name, s] of Object.entries(STATES))
      test(`${name} shows only catalog text under ${pseudo[0]}, fits, and passes axe, ${theme}`, async ({ page }, info) => {
        test.setTimeout(120_000);
        const errors = trackPageErrors(page);
        await checkArea(page, info, theme, pseudo, {
          name: `stragglers-${name}`,
          roots: s.roots,
          data: [...DATA, ...(s.data ?? [])],
          open: async (lang) => {
            await open(page, s.scenario, theme, lang, s.extra);
            await s.go(page);
          },
        });
        expect(errors).toEqual([]);
      });

const toast = (page: Page) => page.locator(".toast-host");

/** The toasts: English as before, and a whole catalog message under en-XA. */
const TOASTS: Record<string, { english: RegExp; go: (page: Page) => Promise<void> }> = {
  "a lock the engine refused": {
    english: /^Could not lock the wallet\. Try locking again before continuing\.$/,
    go: async (p) => {
      await p.evaluate(() => window.__dwFixture!.fail("lock", "call"));
      await p.getByTestId("toolbar-lock").click();
    },
  },
  "links that could not be read": {
    english: /^Could not open the link: This isn't available in this version\.$/,
    go: async (p) => {
      await p.evaluate(() => window.__dwFixture!.fail("take_links", "call"));
      await p.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "scanQr" }]));
    },
  },
  "a link while the wipe sheet is open": {
    english: /^The link was not opened: close “Delete all wallet data\?” first$/,
    go: async (p) => {
      await command(p, { kind: "navigate", route: "settings" });
      await p.getByTestId("settings-tabs-security").click();
      await p.getByTestId("settings-wipe").click();
      await expect(p.getByTestId("settings-wipe-sentence")).toBeVisible();
      await p.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "scanQr" }]));
    },
  },
};

for (const [name, { english, go }] of Object.entries(TOASTS)) {
  test(`the toast for ${name} reads as before in English`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await open(page, "funded", "light", "en");
    await go(page);
    await expect(toast(page)).toHaveText(english);
    expect(errors).toEqual([]);
  });

  test(`the toast for ${name} is catalog text under en-XA`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await open(page, "funded", "light", "en-XA");
    await go(page);
    await expect(toast(page)).toHaveText(/^⟦.+⟧$/);
    expect(errors).toEqual([]);
  });
}

test("Shielded's syncing text follows a language change with no reload", async ({ page }) => {
  const errors = trackPageErrors(page);
  await open(page, "shielded-syncing-pending", "light", "en");
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  const why = page.getByTestId("shielded-receive-progress");
  await expect(why).toHaveText("Syncing Shielded…");
  await page.evaluate(() => window.__dwFixture!.setLanguage("en-XA"));
  await expect(why).toHaveText(/^⟦.+⟧$/);
  expect(errors).toEqual([]);
});
