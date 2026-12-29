import { expect, test } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { continueWithoutMixing } from "./dashpay";
import { fixtureUrl, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";

for (const theme of FUNCTIONAL_THEMES) {
  test(`mid-sync pill and status bar open sync progress (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-waiting-for-sync", theme));
    await page.getByTestId("toolbar").waitFor();

    // 1. Home "Get a DashPay username" card pill: button semantics, accessible name, click & keyboard.
    const pill = page.getByTestId("dashpay-card-note");
    await expect(pill).toBeVisible();
    await expect(pill).toHaveText(/^Available after sync finishes · \d+%$/);
    await expect(pill).toHaveRole("button");
    await expect(pill).toHaveAccessibleName(/^Available after sync finishes · \d+% — Show sync progress$/);

    await pill.click();
    const sheet = page.getByTestId("sync-sheet");
    await expect(sheet).toBeVisible();
    await expect(page.getByTestId("sync-sheet-phases")).toBeVisible();
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    // Keyboard activation (Enter and Space) on the Home card pill.
    await pill.focus();
    await expect(pill).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(sheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await pill.focus();
    await page.keyboard.press("Space");
    await expect(sheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    // 2. Bottom status bar "Synchronizing with network… <N>%": button semantics, accessible name, click & keyboard.
    const statusTrigger = page.getByTestId("status-sync-trigger");
    await expect(statusTrigger).toBeVisible();
    await expect(statusTrigger).toHaveRole("button");
    await expect(statusTrigger).toHaveAccessibleName(/^Synchronizing with network… \d+% — Show sync progress$/);
    await expect(page.getByTestId("status-state")).toHaveText("Synchronizing with network…");

    await statusTrigger.click();
    await expect(sheet).toBeVisible();
    await expect(page.getByTestId("sync-sheet-phases")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await statusTrigger.focus();
    await expect(statusTrigger).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(sheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await statusTrigger.focus();
    await page.keyboard.press("Space");
    await expect(sheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`mid-sync username check runs with registration disabled (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-waiting-for-sync", theme));
    await page.getByTestId("toolbar").waitFor();

    // 3. Username flow mid-sync: read-only DPNS check works, registration/payment stays disabled with reason and way back.
    await page.getByTestId("dashpay-card-action").click();
    await expect(page.getByTestId("page-joinDashPay")).toBeVisible();

    const sheet = page.getByTestId("sync-sheet");
    const joinWaiting = page.getByTestId("join-waiting");
    await expect(joinWaiting).toHaveRole("button");
    await joinWaiting.click();
    await expect(sheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);

    await page.getByTestId("join-create").click();
    await expect(page.getByTestId("registration-pay-with")).toHaveCount(0);
    await expect(page.getByTestId("registration-name")).toBeVisible();

    const field = page.getByTestId("registration-name-field");
    const next = page.getByTestId("registration-next");
    const reason = page.getByTestId("registration-sync-wait");

    await field.fill("b0b");
    await expect(page.getByTestId("registration-availability")).toHaveText("Username taken");
    await expect(next).toBeDisabled();

    await field.fill("alice-77");
    await expect(page.getByTestId("registration-availability")).toHaveText("Username available");
    await expect(reason).toBeVisible();
    await expect(reason).toContainText("once the wallet has synced");
    await expect(next).toBeDisabled();

    // Pressing Enter never advances to confirm, instant offer, or signing.
    await field.press("Enter");
    await expect(page.getByTestId("registration-name")).toBeVisible();
    await expect(page.getByTestId("registration-confirm")).toHaveCount(0);
    await expect(page.getByTestId("instant-offer")).toHaveCount(0);
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0);

    const spendCalls = await page.evaluate(() =>
      window.__dwFixture!.calls.filter((c) =>
        ["start_registration", "register_name", "authorize", "shield_from_core", "platform_fund"].includes(c),
      ),
    );
    expect(spendCalls).toEqual([]);
    expect(await seriousAxeViolations(page)).toEqual([]);

    // Way back returns cleanly to Join DashPay.
    await page.getByTestId("registration-cancel").click();
    await expect(page.getByTestId("registration-name")).toHaveCount(0);
    await expect(page.getByTestId("join-create")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`mid-sync registration routes Continue to the source step once sync finishes, keeping the name (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-waiting-for-sync", theme));
    await page.getByTestId("toolbar").waitFor();

    await page.getByTestId("dashpay-card-action").click();
    await page.getByTestId("join-create").click();
    await expect(page.getByTestId("registration-name")).toBeVisible();

    const field = page.getByTestId("registration-name-field");
    const next = page.getByTestId("registration-next");
    const reason = page.getByTestId("registration-sync-wait");

    await field.fill("alice-77");
    await expect(page.getByTestId("registration-availability")).toHaveText("Username available");
    await expect(next).toBeDisabled();

    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const caughtUp = {
        ...f.world.sync,
        caughtUp: true,
        activePhase: null,
        phases: f.world.sync.phases.map((p) => ({ ...p, currentHeight: p.targetHeight, done: true })),
      };
      f.world.sync = caughtUp;
      f.world.dashpay.status = { kind: "noIdentity", reason: null };
      f.emit({ kind: "sync", network: f.world.launch.network.kind, status: caughtUp });
    });

    await expect(reason).toHaveCount(0);
    await expect(next).toBeEnabled();
    await next.click();

    const payWith = page.getByTestId("registration-pay-with");
    await expect(payWith).toBeVisible();
    await expect(payWith).not.toHaveAttribute("data-kind", "loading");
    await expect(page.getByTestId("registration-confirm")).toHaveCount(0);
    await expect(payWith.locator('[data-testid="pay-with-core"] input:checked')).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);

    // Back returns to the name step with the typed name preserved.
    await page.getByTestId("registration-back").click();
    await expect(page.getByTestId("registration-name")).toBeVisible();
    await expect(field).toHaveValue("alice-77");

    // Continue -> source step -> choose a source -> returns to name step with Back enabled and label preserved -> Confirm.
    await next.click();
    await expect(payWith).toBeVisible();
    await expect(payWith).not.toHaveAttribute("data-kind", "loading");
    const kind = await payWith.getAttribute("data-kind");
    if (kind === "tip") {
      await page.getByTestId("privacy-without").click();
    } else {
      await page.getByTestId("pay-with-core").locator('input[type="radio"]').check();
      await page.getByTestId("registration-next").click();
    }
    await continueWithoutMixing(page);
    await expect(page.getByTestId("registration-name")).toBeVisible();
    await expect(field).toHaveValue("alice-77");
    await expect(page.getByTestId("registration-back")).toBeVisible();

    await page.getByTestId("registration-back").click();
    await expect(payWith).toBeVisible();
    await expect(payWith).not.toHaveAttribute("data-kind", "loading");
    if (kind === "tip") {
      await page.getByTestId("privacy-without").click();
    } else {
      await page.getByTestId("registration-next").click();
    }
    await continueWithoutMixing(page);
    await expect(page.getByTestId("registration-name")).toBeVisible();
    await next.click();
    await expect(page.getByTestId("registration-confirm")).toBeVisible();

    const spendCalls = await page.evaluate(() =>
      window.__dwFixture!.calls.filter((c) =>
        ["start_registration", "register_name", "authorize", "shield_from_core", "platform_fund"].includes(c),
      ),
    );
    expect(spendCalls).toEqual([]);
    expect(errors).toEqual([]);
  });
}
