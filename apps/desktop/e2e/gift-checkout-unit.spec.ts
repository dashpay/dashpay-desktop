import { test } from "@playwright/test";
import { windowCheckout } from "./giftCheckout";
import { CHECKOUT_KINDS, expectCheckoutUnit, UNIT_NAMES, type Unit } from "./giftCheckoutUnit";

for (const kind of CHECKOUT_KINDS)
  for (const unit of Object.keys(UNIT_NAMES) as Unit[])
    test(`the ${kind} checkout states its Dash in ${unit}: the mark for a whole Dash only, a smaller unit written out`, async ({ page }) => {
      await expectCheckoutUnit(await windowCheckout(page, kind, unit), unit);
    });
