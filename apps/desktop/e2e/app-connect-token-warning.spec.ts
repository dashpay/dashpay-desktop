import { expect, test } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { openConnect, quoted } from "./connect";
import { fontsReady, trackPageErrors } from "./helpers";

// App Connect document-type token-cost warning states:
// 1. No token costs -> no warning;
// 2. Contract defines a token cost -> warning shows naming the token and max per-action amount;
// 3. Fetch/parse failure -> generic fail-safe warning stays shown.

test("hides the token-cost warning when the contract's document type has no token costs", async ({ page }) => {
  const errors = trackPageErrors(page);
  const sheet = await openConnect(page, "ok");
  await quoted(page);
  const rows = sheet.getByTestId("connect-binding");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0).getByTestId("connect-token-cost")).toHaveCount(0);
  await expect(rows.nth(1).getByTestId("connect-token-cost")).toHaveCount(0);
  await expect(rows.nth(2).getByTestId("connect-token-cost")).toHaveCount(0);
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("shows the token-cost warning naming the token and maximum amount when the contract charges tokens", async ({ page }) => {
  const errors = trackPageErrors(page);
  const sheet = await openConnect(page, "tokenCost");
  await quoted(page);
  const rows = sheet.getByTestId("connect-binding");
  await expect(rows.nth(0).getByTestId("connect-token-cost")).toHaveText(
    "This key can spend tokens. The funding limit doesn't apply to them. At most, per action:50 “Yappr Points”",
  );
  await expect(rows.nth(1).getByTestId("connect-token-cost")).toHaveCount(0);
  await expect(rows.nth(2).getByTestId("connect-token-cost")).toHaveCount(0);
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("keeps the fail-safe token-cost warning when contract token costs could not be fetched or parsed", async ({ page }) => {
  const errors = trackPageErrors(page);
  const sheet = await openConnect(page, "tokenCostUnknown");
  await quoted(page);
  const rows = sheet.getByTestId("connect-binding");
  await expect(rows.nth(0).getByTestId("connect-token-cost")).toHaveText(
    "This key can also spend tokens you hold. The funding limit doesn't apply to tokens.",
  );
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});
