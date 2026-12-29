import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "./base";
import { BEFORE, OUT, STATES } from "../pendingShotStates";
import { openPhone, settle } from "./phone";

// Phone shots of a transfer on its way (pendingShotStates.ts): iphone-webkit writes <dir>/{light,dark},
// android-chromium <dir>/360. Runs only with DW_PENDING_SHOTS.

for (const state of STATES) {
  test(`pending shot ${state.name}`, async ({ page }, info) => {
    test.skip(!OUT || info.project.name === "iphone-chromium", "shots only");
    const sets = info.project.name === "iphone-webkit" ? (["light", "dark"] as const) : (["light"] as const);
    for (const theme of sets) {
      if (state.clock) await page.clock.install();
      await openPhone(page, BEFORE ? state.before : state.scenario, theme);
      await page.getByTestId("hero-breakdown").or(page.getByTestId("hero")).first().waitFor();
      await state.act?.(page, BEFORE);
      await settle(page);
      const dir = join(OUT!, info.project.name === "iphone-webkit" ? theme : "360");
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${state.name}.png`) });
    }
  });
}
