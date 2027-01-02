import { test } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { lastKnownTests } from "./transferLastKnown";

lastKnownTests(test, async (page, extra = "") => {
  await page.goto(fixtureUrl("funded", "light", extra));
  await page.getByTestId("hero").waitFor();
});
