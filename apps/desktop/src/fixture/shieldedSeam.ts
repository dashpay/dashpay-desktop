// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
import type { Ctx } from "./handlers";

/** What fixture/handlers.ts asks of fixture/shielded.ts, which imports it. shielded.ts fills this in
 * as it loads, so handlers.ts never imports shielded.ts and neither depends on which one a spec or
 * the app loads first (issue 2370). */
export const shieldedSeam: { tipAddress: (ctx: Ctx, walletId: string) => string } = {
  tipAddress: () => {
    throw new Error("fixture/shielded.ts is not loaded");
  },
};
