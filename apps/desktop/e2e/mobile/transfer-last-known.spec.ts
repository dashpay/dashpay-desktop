import { lastKnownTests } from "../transferLastKnown";
import { test } from "./base";
import { openPhone } from "./phone";

lastKnownTests(test as never, async (page, extra = "") => {
  await openPhone(page, "funded", "light", extra, test.info().project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("shortcut-transfer").waitFor();
});
