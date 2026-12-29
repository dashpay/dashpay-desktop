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

/** What History's markup holds (its texts and every attribute) of a figure, or of a name, address or label in the wallet. */
export const giveAways = (page: Page) =>
  page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const names = new Set<string>();
    for (const r of world.wallets[0].rows) {
      const c = r.counterparty as { displayName?: string | null; username?: string | null } | undefined;
      for (const s of [r.address, r.label, c?.displayName, c?.username, r.purpose?.kind === "usernameRegistration" ? r.purpose.username : null]) if (s && s.length > 2) names.add(s);
    }
    for (const route of Object.values(world.sendRoutes ?? {}).flat()) names.add(route.recipient);
    const said = [...document.querySelectorAll('.page-overview [data-testid^="overview-group"]')].flatMap((g) =>
      [g, ...g.querySelectorAll("*")].flatMap((el) => [
        ...[...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent ?? ""),
        ...[...el.attributes].filter((a) => a.name !== "data-txid" && a.name !== "d" && a.name !== "style").map((a) => a.value),
      ]),
    );
    return [...new Set(said.filter((s) => /\d[.,]\d/.test(s) || [...names].some((n) => s.includes(n))))];
  });
