import type { Page } from "@playwright/test";
import { syncRuns } from "./searchWaits";

// What is asked of Platform in the first seconds after a start, where the engine can check no answer yet and refuses at
// once: whether a contact's username is still theirs, whose code was scanned, and whether a username can be had.

export type Asked = "resolve_user" | "dashpay_verify_scanned" | "name_availability";

/** Right after a start: `asked` is refused. */
export async function notReady(page: Page, asked: Asked) {
  await syncRuns(page, false);
  await refuses(page, asked, "platform.context_unavailable");
}
export const refuses = (page: Page, asked: Asked, code: "platform.context_unavailable" | "platform.unavailable" | null) =>
  page.evaluate(({ asked, code }) => window.__dwFixture!.fail(asked, code && { code, message: code, data: null }), { asked, code });
/** The sync runs, and Platform's answers can be checked. */
export async function ready(page: Page, asked: Asked) {
  await refuses(page, asked, null);
  await syncRuns(page, true);
}
export const times = (page: Page, asked: Asked) => page.evaluate((asked) => window.__dwFixture!.calls.filter((c) => c === asked).length, asked);
/** The sync runs on with so many peers. */
export const peers = (page: Page, connectedPeers: number) =>
  page.evaluate((connectedPeers) => {
    const f = window.__dwFixture!;
    f.world.sync = { ...f.world.sync, connectedPeers };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, connectedPeers);
