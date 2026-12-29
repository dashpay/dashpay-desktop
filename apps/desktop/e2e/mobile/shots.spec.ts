import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "./base";
import { THEMES, type Theme } from "../helpers";
import { openPhone, settle } from "./phone";
import { SHOTS } from "./shotStates";

// The phone layout's core screens, light and dark, written as PNGs for review beside the official
// wallets: DW_MOBILE_SHOTS=<dir> writes <dir>/<theme>/NN-name.png (scripts/mobile-shots.sh). Without
// it the spec only walks the screens. One project takes the shots: the others run the walk.

const OUT = process.env.DW_MOBILE_SHOTS;
for (const theme of THEMES as Theme[]) {
  test.describe(theme, () => {
    for (const shot of SHOTS) {
      test(shot.name, async ({ page }, info) => {
        await openPhone(page, shot.scenario ?? "funded", theme);
        await shot.go(page);
        await settle(page);
        if (OUT && info.project.name === (process.env.DW_SHOT_PROJECT ?? "iphone-webkit")) {
          const dir = join(OUT, theme);
          mkdirSync(dir, { recursive: true });
          await page.screenshot({ path: join(dir, `${shot.name}.png`) });
        }
      });
    }
  });
}
