import { test } from "@playwright/test";
import { BACK, expectPickStays, MOMENTS, SOURCES } from "./pickInstant";
import { openPending } from "./sendAnyPlace";

// A balance picked by hand stays picked, also in the very instant the form chooses one by itself (#3244).
for (const moment of MOMENTS)
  for (const source of SOURCES)
    test(`a balance picked as ${moment.name} stays picked: ${source}`, async ({ page }) => {
      test.slow();
      await expectPickStays(page, moment, source, (state) => openPending(page, state, "", undefined, undefined, {}, false));
    });

for (const moment of BACK)
  test(`Any balance picked again as ${moment.name} stays picked`, async ({ page }) => {
    test.slow();
    await expectPickStays(page, moment, "auto", (state) => openPending(page, state, "", undefined, undefined, {}, false));
  });
