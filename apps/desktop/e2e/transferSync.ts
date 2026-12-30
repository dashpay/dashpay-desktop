import type { Page } from "@playwright/test";

/** The wallet's Core sync falls behind the network, or has caught up again. */
export const coreSyncs = (page: Page, behind: boolean) =>
  page.evaluate((behind) => {
    const f = window.__dwFixture!;
    const w = f.world;
    const kept = window as unknown as { __caughtUp?: typeof w.sync };
    kept.__caughtUp ??= w.sync;
    const up = kept.__caughtUp;
    w.sync = behind ? { ...up, running: true, caughtUp: false, phases: up.phases.map((p) => ({ ...p, targetHeight: (p.targetHeight ?? p.currentHeight ?? 1000) + 500, done: false })) } : up;
    f.emit({ kind: "sync", network: w.launch.network.dirName, status: w.sync });
  }, behind);
