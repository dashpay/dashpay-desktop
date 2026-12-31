import { expect, type Page } from "@playwright/test";

type Code = "platform.context_unavailable" | "platform.unavailable" | "platform.timeout";

/** What the username search answers: a refusal, or (`null`) the names again. */
export const searchAnswers = (page: Page, code: Code | null) =>
  page.evaluate((code) => window.__dwFixture!.fail("search_users", code && { code, message: code, data: null }), code);

/** How often the network was asked for usernames. */
export const searches = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "search_users").length);

/** The sync doesn't run yet, as in the first seconds after an unlock, so no answer from Platform can be checked; or it runs. */
export const syncRuns = (page: Page, runs: boolean) =>
  page.evaluate((runs) => {
    const f = window.__dwFixture!;
    const w = window as unknown as { __synced?: typeof f.world.sync };
    w.__synced ??= f.world.sync;
    f.world.sync = runs ? w.__synced : { ...w.__synced, running: false, caughtUp: false, activePhase: null, connectedPeers: 0, phases: w.__synced.phases.map((p) => ({ ...p, done: false })) };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, runs);

/** The next search answers only once what this returns is called, with what it would have answered now. */
export async function holdSearch(page: Page): Promise<() => Promise<void>> {
  await page.evaluate(() => void ((window as unknown as { __answer: () => void }).__answer = window.__dwFixture!.hold("search_users")));
  return () => page.evaluate(() => (window as unknown as { __answer: () => void }).__answer());
}

/** Right after a start: a search is refused, as the engine can't check the answer. */
export async function justStarted(page: Page) {
  await syncRuns(page, false);
  await searchAnswers(page, "platform.context_unavailable");
}

/** The sync runs, and the network's answers can be checked. */
export async function appReady(page: Page) {
  await searchAnswers(page, null);
  await syncRuns(page, true);
}

export const WAITS = "Waiting for the Dash network. It tries again on its own.";

/** Where a username search can wait, for the check that every language fits (window and phone). */
export const WAIT_STATES: Record<string, (page: Page) => Promise<void>> = Object.fromEntries((["send", "contacts", "add-contact"] as const).map((place) => [`search-waits-${place}`, async (page) => {
  await justStarted(page);
  await page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), place === "send" ? "pay" as const : "contacts" as const);
  if (place === "add-contact") await page.getByTestId("contacts-add").first().click();
  await (place === "send" ? page.getByTestId("pay-address") : page.locator(place === "contacts" ? '[data-testid="page-contacts"] input' : '[data-testid="add-contact-search"] input').first()).fill("asdfred");
  await expect(page.getByText(WAITS).first()).toBeVisible();
}]));
