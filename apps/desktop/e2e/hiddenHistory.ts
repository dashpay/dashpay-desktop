import type { Page } from "@playwright/test";
import { fixtureUrl, fontsReady, trackPageErrors } from "./helpers";

// Home's History while balances are hidden (DP3-07 D8), for a window and a phone.

/** Contacts, labels and usernames; a swap, Shielded and Platform rows; a payment in two steps; mixing. */
export const SCENARIOS = ["dashpay-history-contacts", "funded", "two-step-ready", "home-pending-shield-ask"] as const;

export async function openHome(page: Page, scenario: string, extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light", extra));
  await page.locator(".page-overview button.tx-row").first().waitFor();
  await fontsReady(page);
  return errors;
}

/** Each payment on Home: which it is, and where it stands. */
export const places = (page: Page) =>
  page.locator(".page-overview button.tx-row").evaluateAll((rows) => {
    const top = rows[0]?.getBoundingClientRect().top ?? 0;
    return rows.map((r) => ({ txid: (r as HTMLElement).dataset.txid, top: Math.round(r.getBoundingClientRect().top - top), height: Math.round(r.getBoundingClientRect().height) }));
  });

/** What History's markup holds (its texts and every attribute) of a figure, a name, a label, a memo or an address the
 * wallet knows, whole or cut short, and of a contact's avatar. */
export const giveAways = (page: Page) =>
  page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const secrets = new Set<string>();
    const take = (o: unknown) => {
      if (typeof o !== "object" || o === null) return;
      for (const [key, v] of Object.entries(o)) {
        if (typeof v !== "string") take(v);
        else if (["label", "memo", "displayName", "username"].includes(key) && v.length > 2) secrets.add(v);
        else if (["address", "recipient", "counterparty", "to"].includes(key) && v.length > 20) for (const part of [v.slice(0, 8), v.slice(-6)]) secrets.add(part);
      }
    };
    take(world.wallets[0].rows);
    take(world.sendRoutes ?? {});
    take(world.pending.shielded?.activity ?? []);
    take(world.pending.platform?.activity ?? []);
    const groups = [...document.querySelectorAll('.page-overview [data-testid^="overview-group"]')];
    const said = groups.flatMap((g) =>
      [g, ...g.querySelectorAll("*")].flatMap((el) => [
        ...[...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent ?? ""),
        ...[...el.attributes].filter((a) => !["d", "style", "class"].includes(a.name)).map((a) => a.value),
      ]),
    );
    const found = said.filter((s) => /\d[.,]\d|\d\s?t?DASH/.test(s) || [...secrets].some((x) => s.includes(x)));
    if (groups.some((g) => g.querySelector(".contact-avatar, .identity-chip-avatar"))) found.push("an avatar");
    return [...new Set(found)];
  });

/** Opens every group of mixing rows. */
export async function openGroups(page: Page) {
  for (const group of await page.locator('.page-overview [data-testid^="overview-group"] button[aria-expanded="false"]').all()) await group.click();
}
