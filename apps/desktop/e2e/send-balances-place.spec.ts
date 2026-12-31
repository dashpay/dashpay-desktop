import { expect, test, type Page } from "@playwright/test";
import { made } from "./sendFunds";
import { enterHeld, openPending, PENDING, prepared, rowsSeen, USERNAME, watchRows } from "./sendAnyPlace";
import { PAYEE } from "./wallet";

// While Shielded is still being prepared, "Any balance" can't be picked yet, but has its place under From: as it comes,
// no balance moves away under a click.
const from = (page: Page) => page.getByTestId("pay-from");
const any = (page: Page) => page.getByTestId("pay-from-auto");

for (const state of PENDING)
  for (const source of ["core", "platform"] as const)
    test(`a click on a balance counts though the username is found between its press and its release: Shielded ${state}, ${source}`, async ({ page }) => {
      await openPending(page, state);
      const find = await enterHeld(page);
      const row = page.getByTestId(`pay-from-${source}`);
      const box = (await row.boundingBox())!;
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await page.mouse.down();
      await find();
      await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
      await page.waitForTimeout(300);
      await page.mouse.up();
      await expect(from(page)).toHaveAttribute("data-source", source);
      expect((await row.boundingBox())!.y).toBe(box.y);
    });

for (const state of PENDING)
  for (const holds of [true, false])
    for (const to of [USERNAME, PAYEE])
      test(`the balances keep their place until Shielded is ready: it ${state}, then ${holds ? "holds Dash" : "is empty"}, to ${to === PAYEE ? "an address" : "a username"}`, async ({ page }) => {
        await openPending(page, state);
        await watchRows(page);
        await page.getByTestId("pay-address").fill(to);
        if (to === USERNAME) await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
        await page.waitForTimeout(500);
        await prepared(page, state, holds);
        if (holds) await expect(from(page)).toHaveAttribute("data-source", "auto");
        else await expect(any(page).getByRole("radio")).toBeDisabled();
        await expect(any(page)).not.toContainText("Syncing…");
        await page.waitForTimeout(500);
        expect(await rowsSeen(page)).toHaveLength(1);
      });

for (const read of ["fails", "is closed"] as const)
  test(`the balances keep their place as the username is found where Shielded's read ${read}`, async ({ page }) => {
    await openPending(page, "isn't bound yet", "&fail=shielded_status:feature", undefined, undefined, read === "is closed" ? { closed: "failed" } : {});
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Your Shielded balance couldn't be checked.");
    await watchRows(page);
    await page.getByTestId("pay-address").fill(USERNAME);
    await expect(page.getByTestId("shielded-missing")).toBeVisible();
    await page.waitForTimeout(500);
    expect(await rowsSeen(page)).toHaveLength(1);
  });

test("the balances keep their place as Shielded empties while the form is open", async ({ page }) => {
  await openPending(page, "isn't bound yet");
  await prepared(page, "isn't bound yet");
  await expect(from(page)).toHaveAttribute("data-source", "auto");
  await watchRows(page);
  await prepared(page, "isn't bound yet", false);
  await expect(from(page)).toHaveAttribute("data-source", "core");
  await page.waitForTimeout(500);
  expect(await rowsSeen(page)).toHaveLength(1);
});

for (const state of PENDING)
  test(`Any balance says that it waits, and can't be picked before: Shielded ${state}`, async ({ page }) => {
    await openPending(page, state);
    await expect(any(page)).toContainText("Syncing…");
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await any(page).click({ force: true });
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await prepared(page, state);
    await expect(any(page).getByRole("radio")).toBeChecked();
    await expect(any(page)).not.toContainText("Syncing…");
  });

for (const to of [USERNAME, PAYEE])
  test(`with Shielded empty after all, Any balance is off and says why, and the Dash wallet pays: ${to === PAYEE ? "an address" : "a username"}`, async ({ page }) => {
    await openPending(page, "isn't bound yet");
    await page.getByTestId("pay-address").fill(to);
    if (to === USERNAME) await expect(from(page)).toHaveAttribute("data-source", "auto");
    await prepared(page, "isn't bound yet", false);
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Your Shielded balance is empty.");
    await page.getByTestId("pay-amount").fill("0.0125");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, ["draft_broadcast", "shield_payment", "shielded_send", "unshield_to_core"])).toEqual(["draft_broadcast"]);
  });

test("opened with Shielded read and empty, Send lists no Any balance", async ({ page }) => {
  await openPending(page, "isn't bound yet");
  await prepared(page, "isn't bound yet", false);
  await expect(any(page)).not.toContainText("Syncing…");
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-core")).toBeVisible();
  await expect(any(page)).toHaveCount(0);
});

test("with all of Shielded held by an earlier payment, Any balance doesn't say that it is empty", async ({ page }) => {
  await openPending(page, "isn't bound yet");
  await prepared(page, "isn't bound yet", false, { held: [{ activityId: "h", transition: "1".repeat(64), credits: "30000000000" }], heldCredits: "30000000000" });
  await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Shielded is not available.");
});
