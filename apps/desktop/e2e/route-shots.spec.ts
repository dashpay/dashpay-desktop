import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "@playwright/test";
import { fixtureUrl, fontsReady } from "./helpers";
import { BEFORE, OUT, ROUTE_SHOTS } from "./routeShotStates";

// Desktop shots (routeShotStates.ts): chromium writes <dir>/desktop-{light,dark}.

for (const state of ROUTE_SHOTS) {
  test(`route shot ${state.name}`, async ({ page }, info) => {
    test.skip(!OUT || info.project.name !== "chromium", "shots only");
    for (const theme of ["light", "dark"] as const) {
      await page.goto(fixtureUrl(state.scenario, theme));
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
