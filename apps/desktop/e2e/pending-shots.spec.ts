import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "@playwright/test";
import { fixtureUrl, fontsReady } from "./helpers";
import { BEFORE, OUT, STATES } from "./pendingShotStates";

// Desktop shots of a transfer on its way (pendingShotStates.ts) at the window's size: chromium writes
// <dir>/desktop-{light,dark}. Runs only with DW_PENDING_SHOTS.

for (const state of STATES) {
  test(`pending shot ${state.name}`, async ({ page }, info) => {
    test.skip(!OUT || info.project.name !== "chromium", "shots only");
    for (const theme of ["light", "dark"] as const) {
      if (state.clock) await page.clock.install();
      await page.goto(fixtureUrl(BEFORE ? state.before : state.scenario, theme));
      await page.getByTestId("hero").waitFor();
      await state.act?.(page, BEFORE);
      await fontsReady(page);
      await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
      const dir = join(OUT!, `desktop-${theme}`);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${state.name}.png`) });
    }
  });
}
