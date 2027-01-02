import type { Page } from "@playwright/test";
import { fontsReady } from "./helpers";

/** What Home says is held in the Dash wallet of the `pending-unproven` fixture. */
export const HELD = "0.7499";

/** Sets Main's balance buckets, as the engine's event does. */
export async function setCore(page: Page, over: Record<string, number>) {
  await page.waitForFunction(() => !!window.__dwFixture);
  await page.evaluate((over) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, ...over } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  }, over);
}

/** DW_HELD_SHOTS=<dir>: writes the state there. */
export async function shot(page: Page, name: string) {
  const dir = process.env.DW_HELD_SHOTS;
  if (!dir) return;
  await fontsReady(page);
  await page.screenshot({ path: `${dir}/${name}.png` });
}
