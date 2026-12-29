import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { shortId } from "../src/contacts/model";

// Who Review says a payment to a contact pays, as Platform answers for their username (DP3-06 D26):
// what the window's and the phone's specs share.

export const BOB = shortId(IDENTITY.bob);
export const HEIDI = shortId(IDENTITY.heidi);
/** A username as long as one can be. */
export const LONG = Array.from({ length: 63 }, (_, i) => "abcdefghjkmnpqrstuvwxyz"[i % 23]).join("");

export const lookups = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "resolve_user").length);

/** `username` is another identity's from now on; nobody has been told. */
export const moveName = (page: Page, username: string) =>
  page.evaluate(([username, identity]) => {
    const dp = window.__dwFixture!.world.dashpay!;
    dp.directory = [...dp.directory.filter((u) => u.username !== username), { identity, username, displayName: null, avatarUrl: null, relation: "stranger", unverified: false }];
  }, [username, IDENTITY.mallory]);

/** Bob's `username` is another's now, and another screen's lookup has found that out. */
export async function loseBob(page: Page, username = "bob") {
  await moveName(page, username);
  await page.evaluate((bob) => {
    const f = window.__dwFixture!;
    const c = f.world.dashpay!.contacts.find((x) => x.summary.contact === bob)!;
    c.summary = { ...c.summary, username: null };
    c.usernames = [];
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay!.identities[0].identity } });
  }, IDENTITY.bob);
}

/** Bob has no display name, so his username of 63 characters heads him. */
export const bareBob = (page: Page) =>
  page.evaluate((username) => {
    const f = window.__dwFixture!;
    const dp = f.world.dashpay!;
    const c = dp.contacts.find((x) => x.summary.username === "bob")!;
    dp.directory = dp.directory.map((u) => (u.username === "bob" ? { ...u, username, displayName: null } : u));
    c.summary = { ...c.summary, username, displayName: null };
    c.usernames = [username];
    c.profile = null;
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: dp.identities[0].identity } });
  }, LONG);

/** The next lookup of a username does not answer until the returned function is called. */
export async function holdLookup(page: Page) {
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("resolve_user"));
  return () => release.evaluate((r) => r());
}

/** Where everything in `sheet` is, once it has come to rest, in every frame from now on: `places()`
 * is each different picture of it, one while nothing moves. A control under a step counts too. */
export async function watchPlaces(page: Page, sheet: string) {
  await page.evaluate(async (sheet) => {
    await Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined)));
    const seen: string[] = [];
    (window as unknown as { __places: string[] }).__places = seen;
    const tick = () => {
      const el = document.querySelector<HTMLElement>(`[data-testid="${sheet}"]`);
      if (!el) return;
      const at = [el, ...el.querySelectorAll<HTMLElement>("p, button, .detail-row, .pay-payee, [data-testid]")].map((e) => {
        const r = e.getBoundingClientRect();
        return `${e.dataset.testid ?? e.className} ${[r.x, r.y, r.width, r.height].map((n) => Math.round(n * 2) / 2).join(",")}`;
      });
      const body = el.querySelector<HTMLElement>(".sheet-body");
      const now = [...at, `sideways ${body ? body.scrollWidth - body.clientWidth : 0}`].join("\n");
      if (seen.at(-1) !== now) seen.push(now);
      requestAnimationFrame(tick);
    };
    tick();
  }, sheet);
  return async () => {
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    return page.evaluate(() => (window as unknown as { __places: string[] }).__places);
  };
}

/** One picture of the sheet, and nothing past its side. */
export async function expectStill(places: () => Promise<string[]>) {
  const seen = await places();
  const first = seen[0].split("\n");
  expect(seen.slice(1).flatMap((s) => s.split("\n").filter((l, i) => l !== first[i])), "what moved").toEqual([]);
  expect(first.at(-1)).toBe("sideways 0");
}

/** The identity the newest payment to a contact went to, by where it was paid from. */
export const paid = (page: Page, from: "core" | "platform" | "shielded") =>
  page.evaluate((from) => {
    const w = window.__dwFixture!.world;
    return from === "core"
      ? w.wallets[0].rows[0].counterparty?.identity
      : from === "platform" ? w.pending.platform!.activity[0].contact?.identity : w.pending.shielded!.activity[0].contact?.identity;
  }, from);
