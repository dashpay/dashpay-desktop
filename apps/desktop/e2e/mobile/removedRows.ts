import { expect, type Locator, type Page } from "./base";
import type { Theme } from "../helpers";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { CLUB } from "../../src/fixture/masternodes";
import { TOKEN } from "../../src/fixture/tokens";
import { fromMore, openPhone, settle, tab } from "./phone";

// The phone's lists a row the user removes collapses out of (components/leavingRows.tsx): how to reach each,
// which element leaves, and how the user removes it. Shared by motion-rows.spec.ts and its artifacts.

/** The tab's page-change mark gone: what closes while it is set goes at once (one motion a navigation). */
export const navDone = (page: Page) => expect(page.locator("html")).not.toHaveAttribute("data-nav");

export interface Surface {
  name: string;
  open: (page: Page, extra?: string, theme?: Theme) => Promise<void>;
  /** The element that leaves. */
  row: (page: Page) => Locator;
  remove: (page: Page) => Promise<void>;
}

/** What stands under `row`: its next sibling, or its list's, the nearest one there is. */
export async function belowOf(page: Page, row: Locator): Promise<Locator> {
  await page.evaluate(() => document.querySelectorAll("[data-probe-below]").forEach((e) => e.removeAttribute("data-probe-below")));
  await row.evaluate((el) => {
    let at: Element | null = el;
    while (at && !at.nextElementSibling) at = at.parentElement;
    at?.nextElementSibling?.setAttribute("data-probe-below", "");
  });
  return page.locator("[data-probe-below]");
}

export const SURFACES: Surface[] = [
  {
    name: "Contacts, an ignored request",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "dashpay-registered", theme, extra);
      await tab(page, "contacts");
      await page.getByTestId("contacts-group-requests").waitFor();
      await navDone(page);
      await settle(page);
    },
    row: (page) => page.getByTestId("contacts-group-requests").locator("li").first(),
    remove: (page) => page.getByTestId("contacts-group-requests").locator("li").first().getByTestId("contact-row-ignore").tap(),
  },
  {
    name: "Notifications, an ignored request",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "dashpay-registered", theme, extra);
      await page.getByTestId("compact-bell").tap();
      await page.getByTestId("notifications-requests").waitFor();
      await navDone(page);
      await settle(page);
    },
    row: (page) => page.getByTestId("notifications-requests").locator("li").first(),
    remove: (page) => page.getByTestId("notifications-requests").locator("li").first().getByTestId("bell-ignore").tap(),
  },
  {
    name: "Saved links, a removed link",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "saved-links", theme, extra);
      await page.getByTestId("saved-links-list").waitFor();
      await settle(page);
    },
    row: (page) => page.getByTestId("saved-links-list").locator("li").first(),
    remove: (page) => page.getByTestId("saved-links-list").locator("li").first().getByTestId("saved-link-remove").tap(),
  },
  {
    name: "Address book, a deleted entry",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "funded", theme, extra);
      await fromMore(page, "tools-addressBook");
      await page.getByTestId("address-book-table").waitFor();
      await navDone(page);
      await settle(page);
    },
    row: (page) => page.getByTestId("address-book-table").locator("li").first(),
    remove: async (page) => {
      await page.getByTestId("address-book-table").locator("li").first().locator(".data-list-main").tap();
      const detail = page.getByTestId("address-book-table-detail");
      await detail.waitFor();
      await detail.locator('[data-testid^="address-book-delete-"]').tap();
    },
  },
  {
    name: "Tokens, a removed token",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "dashpay-tokens-unreadable", theme, extra);
      await fromMore(page, "profile");
      await page.getByTestId("profile-tokens-row").tap();
      await page.getByTestId("profile-tokens-row-sheet").getByTestId("tokens-list").waitFor();
      await settle(page);
    },
    // A token the user added (only those can be removed).
    row: (page) => page.locator(`[data-testid=tokens-row][data-token="${TOKEN.gone}"]`).locator(".."),
    remove: async (page) => {
      await page.locator(`[data-testid=tokens-row][data-token="${TOKEN.gone}"]`).tap();
      await page.getByTestId("token-remove").tap();
    },
  },
  {
    name: "My masternodes, an untracked masternode",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "mn-list", theme, extra);
      await fromMore(page, "masternodes");
      await page.getByTestId(`mn-row-${CLUB}`).waitFor();
      await navDone(page);
      await settle(page);
    },
    // Its group's only one: the group, its title too, collapses.
    row: (page) => page.getByTestId("mn-group-tracked"),
    remove: async (page) => {
      await page.getByTestId(`mn-row-${CLUB}`).tap();
      await page.getByTestId("mn-more").tap();
      await page.getByTestId("mn-more-untrack").tap();
      await page.getByTestId("mn-untrack-submit").tap();
    },
  },
  {
    name: "A masternode's added keys, a removed key",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "mn-list", theme, extra);
      await fromMore(page, "masternodes");
      await page.getByTestId(`mn-row-${CLUB}`).tap();
      await page.getByTestId("mn-keys-added").waitFor();
      await settle(page);
    },
    // Its only key: the block, its title too, collapses.
    row: (page) => page.getByTestId("mn-keys-added"),
    remove: async (page) => {
      await page.getByTestId("mn-key-remove-owner").tap();
      await page.getByTestId("mn-remove-key-confirm").tap();
    },
  },
  {
    name: "In progress, a discarded operation",
    open: async (page, extra = "", theme = "light") => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await openPhone(page, "mn-ops", theme, `&network=testnet${extra}`);
      await fromMore(page, "masternodes");
      await page.getByTestId("mn-group-in-progress").waitFor();
      await navDone(page);
      await settle(page);
    },
    row: (page) => page.getByTestId("mn-group-in-progress").locator("li.mg-op").first(),
    remove: async (page) => {
      const id = (await page.getByTestId("mn-group-in-progress").locator("li.mg-op").first().getAttribute("data-testid"))!.replace("mn-op-", "");
      await page.getByTestId(`mn-op-more-${id}`).tap();
      await page.getByTestId(`mn-op-more-${id}-discard`).tap();
      await page.getByTestId("mn-op-discard-confirm").tap();
    },
  },
];

/** How the last row of a list goes: it (or its group) collapses like any other row, or, where the list's own
 * empty state takes its place (or its sheet closes), it is swapped in one frame, as before, and nothing moves. */
export type LastRow = Surface & ({ ends: "collapse" } | { ends: "swap"; then: string; inPlace?: boolean; still?: string } | { ends: "closes"; sheet: string });

const ignoreFirst = (list: string, button: string) => (page: Page) => page.getByTestId(list).locator("li").first().getByTestId(button).tap();

/** Each surface's last row, where the fixture reaches it (a masternode's last key is the key case above). */
export const LAST_ROWS: LastRow[] = [
  {
    ...SURFACES[0],
    name: "Contacts, the last request: its group",
    open: async (page, extra, theme) => {
      await SURFACES[0].open(page, extra, theme);
      await ignoreFirst("contacts-group-requests", "contact-row-ignore")(page);
      await expect(page.getByTestId("contacts-group-requests").locator("li")).toHaveCount(1);
      await expect(page.locator("[data-collapsing]")).toHaveCount(0);
      await settle(page);
    },
    row: (page) => page.getByTestId("contacts-group-requests"),
    ends: "collapse",
  },
  {
    ...SURFACES[1],
    name: "Notifications, the last request: its section",
    open: async (page, extra, theme) => {
      await SURFACES[1].open(page, extra, theme);
      await ignoreFirst("notifications-requests", "bell-ignore")(page);
      await expect(page.getByTestId("notifications-requests").locator("li")).toHaveCount(1);
      await expect(page.locator("[data-collapsing]")).toHaveCount(0);
      await settle(page);
    },
    row: (page) => page.getByTestId("notifications-requests"),
    ends: "collapse",
  },
  {
    ...SURFACES[1],
    name: "Notifications, the last request with nothing else: the empty state takes its place",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "dashpay-registered", theme, extra);
      await page.evaluate(() => {
        const dp = window.__dwFixture!.world.dashpay;
        dp.journal = [];
        for (const c of dp.contacts.filter((x) => x.summary.relation === "pendingIncoming").slice(1)) c.summary.relation = "ignored";
      });
      await page.getByTestId("compact-bell").tap();
      await expect(page.getByTestId("notifications-requests").locator("li")).toHaveCount(1);
      await navDone(page);
      await settle(page);
    },
    row: (page) => page.getByTestId("notifications-requests"),
    ends: "swap",
    then: '[data-testid="notifications-empty"]',
  },
  {
    ...SURFACES[2],
    name: "Saved links, the last link: the sheet closes",
    open: async (page, extra, theme) => {
      await SURFACES[2].open(page, extra, theme);
      const list = page.getByTestId("saved-links-list").locator("li");
      for (const left of [2, 1]) {
        await SURFACES[2].remove(page);
        await expect(list).toHaveCount(left);
        await expect(page.locator("[data-collapsing]")).toHaveCount(0);
      }
      await settle(page);
    },
    ends: "closes",
    sheet: '[data-testid="saved-links"]',
  },
  {
    ...SURFACES[3],
    name: "Address book, the last entry: the empty state takes its place",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "funded", theme, extra);
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        const id = f.world.wallets[0].summary.walletId;
        const book = f.world.tools.addressBook[id];
        f.world.tools.addressBook[id] = book.filter((e) => e.purpose !== "send").concat(book.filter((e) => e.purpose === "send").slice(0, 1));
      });
      await fromMore(page, "tools-addressBook");
      await expect(page.getByTestId("address-book-table").locator("li")).toHaveCount(1);
      await navDone(page);
      await settle(page);
    },
    ends: "swap",
    then: '[data-testid="address-book-none"]',
  },
  {
    ...SURFACES[4],
    name: "Tokens, the last token: no tokens takes its place",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "dashpay-tokens-unreadable", theme, extra);
      await page.evaluate((gone) => {
        const f = window.__dwFixture!;
        const w = f.world as unknown as { tokens: { defaults: string[]; added: Record<string, string[]> } };
        w.tokens.defaults = [];
        w.tokens.added[f.world.wallets[0].summary.walletId] = [gone];
      }, TOKEN.gone);
      await fromMore(page, "profile");
      await page.getByTestId("profile-tokens-row").tap();
      await expect(page.getByTestId("profile-tokens-row-sheet").getByTestId("tokens-row")).toHaveCount(1);
      await settle(page);
    },
    ends: "swap",
    then: '[data-testid="tokens-empty"]',
    inPlace: true,
    still: '[data-testid="tokens-add"]',
  },
  {
    ...SURFACES[5],
    name: "My masternodes, the last tracked masternode: the empty page takes its place",
    open: async (page, extra = "", theme = "light") => {
      await openPhone(page, "mn-track-voting", theme, extra);
      await fromMore(page, "masternodes");
      await page.getByTestId(`mn-row-${CLUB}`).waitFor();
      await navDone(page);
      await settle(page);
    },
    ends: "swap",
    then: '[data-testid="mn-empty"]',
  },
  {
    ...SURFACES[7],
    name: "In progress, the last operation: its group",
    open: async (page, extra = "", theme = "light") => {
      await page.clock.setFixedTime(FIXTURE_NOW);
      await openPhone(page, "mn-ops", theme, `&network=testnet${extra}`);
      await page.evaluate(() => {
        const m = window.__dwFixture!.world.masternodes as unknown as { operations: { state: { kind: string } }[] };
        m.operations = [m.operations.find((o) => o.state.kind === "needs_signature") ?? m.operations[0]];
      });
      await fromMore(page, "masternodes");
      // Read again, should the list have been read before the world changed (the More tab's badge reads it).
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        const m = f.world.masternodes as unknown as { operations: { state: { kind: string } }[] };
        m.operations = [m.operations.find((o) => o.state.kind === "needs_signature") ?? m.operations[0]];
        f.emit({ kind: "masternodes", network: f.world.launch.network.dirName });
      });
      await expect(page.getByTestId("mn-group-in-progress").locator("li.mg-op")).toHaveCount(1);
      await navDone(page);
      await settle(page);
    },
    row: (page) => page.getByTestId("mn-group-in-progress"),
    ends: "collapse",
  },
];
