import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "./base";
import { BEFORE, OUT, ROUTE_SHOTS } from "../routeShotStates";
import { openPhone, settle } from "./phone";

// Phone shots (routeShotStates.ts): iphone-webkit writes <dir>/{light,dark,se}, android-chromium <dir>/360.

for (const state of ROUTE_SHOTS) {
  test(`route shot ${state.name}`, async ({ page }, info) => {
    test.skip(!OUT || info.project.name === "iphone-chromium", "shots only");
    const sets = info.project.name === "iphone-webkit" ? (["light", "dark", "se"] as const) : (["360"] as const);
    for (const set of sets) {
      if (set === "se") await page.setViewportSize({ width: 375, height: 667 });
      await openPhone(page, state.scenario, set === "dark" ? "dark" : "light", "", info.project.name === "android-chromium" ? "android" : "ios");
      await page.getByTestId("hero").waitFor();
      await settle(page);
      await state.act?.(page, BEFORE);
      await settle(page);
      const dir = join(OUT!, set);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${state.name}.png`) });
    }
  });
}
