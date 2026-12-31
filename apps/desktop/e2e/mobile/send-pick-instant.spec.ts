import { test } from "./base";
import { expectPickStays, MOMENTS, SOURCES } from "../pickInstant";
import { openPending } from "../sendAnyPlace";
import { openPhone, settle } from "./phone";

// The same on a phone (e2e/send-pick-instant.spec.ts), one moment of each kind. One phone is enough: only the sheet's look differs between them.
const PHONE = ["a username is found while Shielded is bound", "Shielded gets ready for an address", "Shielded turns out empty with"];
test.beforeEach(({ browserName: _ }, info) => test.skip(info.project.name !== "iphone-webkit"));
for (const moment of MOMENTS.filter((m) => PHONE.some((name) => m.name.startsWith(name))))
  for (const source of SOURCES)
    test(`a balance picked as ${moment.name} stays picked: ${source}`, async ({ page }) => {
      test.slow();
      await expectPickStays(page, moment, source, (state) => openPending(page, state, "", async () => {
        await page.getByTestId("tab-money").tap();
        await page.getByTestId("money-send").tap();
      }, async (options) => openPhone(page, "dashpay-registered", "light", options, "ios"), {}, false), async () => {
        await page.getByTestId("pay-from-fold").tap();
        await settle(page);
      });
    });
