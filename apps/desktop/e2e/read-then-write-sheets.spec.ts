import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { common } from "../src/i18n/catalog/common";
import { armed, authorize, fixtureUrl, pressAsItShows, trackPageErrors } from "./helpers";

// Four sheets that read before they write: while the read runs the sheet closes and Cancel or Back
// works, a read left behind starts nothing, and a read the engine ended without an answer says so in
// one line. Once the grant is asked for, the write holds the sheet open as before.

type Command = Parameters<NonNullable<Window["__dwFixture"]>["hold"]>[0];

/** Holds the next `command`'s answer until `release`. */
const hold = (page: Page, command: Command) =>
  page.evaluate((c) => {
    const w = window as unknown as { __held?: Record<string, () => void> };
    (w.__held ??= {})[c] = window.__dwFixture!.hold(c);
  }, command);
const release = (page: Page, command: Command) => page.evaluate((c) => (window as unknown as { __held: Record<string, () => void> }).__held[c](), command);
const calls = (page: Page) => page.evaluate(() => [...window.__dwFixture!.calls]);
const asked = async (page: Page, command: string) => (await calls(page)).filter((c) => c === command).length;

/** The next `command` ends as the engine ends a read past its bound. */
const timesOut = (page: Page, command: Command) =>
  page.evaluate((command) => {
    const ipc = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    let done = false;
    ipc.invoke = (c, a, o) => {
      if (c !== command || done) return invoke(c, a, o);
      done = true;
      return Promise.reject({ code: "platform.timeout", message: "e2e: no answer within the bound", data: null });
    };
  }, command);

const close = (page: Page, sheet: string) => page.getByTestId(`${sheet}-header`).locator(".sheet-close");

async function openMasternodes(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-masternodes").click();
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  return errors;
}

test.describe("transfer a name", () => {
  async function open(page: Page) {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar-wallet-picker").click();
    await page.getByTestId("toolbar-menu-marketplace").click();
    await page.getByTestId("marketplace-view-all").click();
    await page.getByTestId("marketplace-name-alice-art").click();
    await page.getByTestId("marketplace-transfer").click();
    await page.getByTestId("marketplace-transfer-recipient").fill("@marta");
    return errors;
  }

  test("finding the recipient (read): closable, Cancel works, a left read shows nothing; no answer is one line", async ({ page }) => {
    const errors = await open(page);
    await hold(page, "identity_find");
    await page.getByTestId("marketplace-transfer-next").click();
    await expect(page.getByTestId("marketplace-transfer-next")).toBeDisabled();
    await expect(close(page, "marketplace-transfer-sheet")).toBeEnabled();
    await page.getByRole("button", { name: "Cancel" }).click();
    await expect(page.getByTestId("marketplace-transfer-sheet")).toHaveCount(0);
    await release(page, "identity_find");
    await expect(page.getByTestId("marketplace-transfer-sheet")).toHaveCount(0);
    await page.waitForTimeout(300);
    expect(await asked(page, "marketplace_name_state")).toBe(0);

    await page.getByTestId("marketplace-transfer").click();
    await page.getByTestId("marketplace-transfer-recipient").fill("@marta");
    await timesOut(page, "identity_find");
    await page.getByTestId("marketplace-transfer-next").click();
    await expect(page.getByTestId("marketplace-transfer-not-found")).toHaveText(common.tookTooLong);
    await expect(page.getByTestId("marketplace-transfer-next")).toBeEnabled();
    expect(errors).toEqual([]);
  });

  test("giving it (write): once the grant is asked for, the sheet is held until the transfer ends", async ({ page }) => {
    const errors = await open(page);
    await page.getByTestId("marketplace-transfer-next").click();
    await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.marta);
    await hold(page, "marketplace_transfer");
    await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
    await expect.poll(() => asked(page, "marketplace_transfer")).toBe(1);
    await expect(close(page, "marketplace-transfer-sheet")).toBeDisabled();
    await expect(page.getByRole("button", { name: "Back" })).toBeDisabled();
    await release(page, "marketplace_transfer");
    await expect(page.getByTestId("marketplace-outcome")).toHaveText("alice-art was transferred.");
    expect(errors).toEqual([]);
  });
});

test.describe("tip addresses", () => {
  async function open(page: Page) {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
    await page.getByTestId("profile-tips").click();
    await expect(page.getByTestId("tip-platform")).toBeVisible();
    return errors;
  }
  const publish = (page: Page) => page.getByTestId("tip-platform").getByRole("button", { name: "Publish" });

  test("the address read (read): closable, a left read asks for no grant; no answer is one line", async ({ page }) => {
    const errors = await open(page);
    await hold(page, "dashpay_preview_tip_address");
    await publish(page).click();
    await expect(close(page, "tip-sheet")).toBeEnabled();
    await close(page, "tip-sheet").click();
    await expect(page.getByTestId("tip-sheet")).toHaveCount(0);
    const before = await asked(page, "grant_request");
    await release(page, "dashpay_preview_tip_address");
    await page.waitForTimeout(300);
    expect(await asked(page, "grant_request")).toBe(before);

    await page.getByTestId("profile-tips").click();
    await timesOut(page, "dashpay_preview_tip_address");
    await publish(page).click();
    await expect(page.getByTestId("tip-sheet").getByRole("alert")).toHaveText(common.tookTooLong);
    await expect(publish(page)).toBeEnabled();
    expect(errors).toEqual([]);
  });

  test("the grant's terms and the publish (write): held as before", async ({ page }) => {
    const errors = await open(page);
    await hold(page, "grant_request");
    await publish(page).click();
    await expect.poll(() => asked(page, "grant_request")).toBe(1);
    await expect(close(page, "tip-sheet")).toBeDisabled();
    await release(page, "grant_request");
    await expect(page.getByTestId("tip-confirm")).toBeVisible();
    await hold(page, "dashpay_update_tip_address");
    await authorize(page, page.getByTestId("tip-confirm"));
    await expect.poll(() => asked(page, "dashpay_update_tip_address")).toBe(1);
    await expect(close(page, "tip-sheet")).toBeDisabled();
    await release(page, "dashpay_update_tip_address");
    await expect(page.getByTestId("tip-platform").getByRole("button", { name: "Remove" })).toBeVisible();
    expect(errors).toEqual([]);
  });
});

test.describe("register a masternode", () => {
  async function toReview(page: Page) {
    const errors = await openMasternodes(page, "reg");
    await page.getByTestId("mn-set-up").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
    await page.getByTestId("reg-service").fill("1.2.3.20:19999");
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-owner")).toBeVisible();
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-review")).toBeVisible();
    await expect(page.getByTestId("reg-register")).toBeEnabled();
    await page.getByTestId("reg-passphrase").fill("demo");
    return errors;
  }

  test("Register's first read of the figures past the bound: one line, and Register reads them again in place", async ({ page }) => {
    const errors = await openMasternodes(page, "reg");
    await page.getByTestId("mn-set-up").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
    await page.getByTestId("reg-service").fill("1.2.3.20:19999");
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-owner")).toBeVisible();
    await timesOut(page, "mn_preview_registration");
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-general")).toHaveText(common.tookTooLong);
    const primary = page.getByTestId("reg-register");
    await expect(primary).toBeEnabled();
    const box = await primary.boundingBox();
    const before = await asked(page, "mn_preview_registration");
    await primary.click();
    await expect(page.getByTestId("reg-review")).toBeVisible();
    await expect(page.getByTestId("reg-general")).not.toHaveText(common.tookTooLong);
    expect(await asked(page, "mn_preview_registration")).toBe(before + 1);
    // The same button in the same slot: the figures arriving move only what is below them.
    const after = await primary.boundingBox();
    expect([after?.x, after?.width]).toEqual([box?.x, box?.width]);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "mn_register")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("Try again's second press, landing as the figures arrive, does not register", async ({ page }) => {
    const errors = await openMasternodes(page, "reg");
    await page.getByTestId("mn-set-up").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-continue").click();
    await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
    await page.getByTestId("reg-service").fill("1.2.3.20:19999");
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-owner")).toBeVisible();
    await timesOut(page, "mn_preview_registration");
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-general")).toHaveText(common.tookTooLong);
    await page.getByTestId("reg-passphrase").fill("demo");
    const primary = page.getByTestId("reg-register");
    await expect(primary).toHaveText("Try again");
    const before = await asked(page, "mn_preview_registration");
    const after = await pressAsItShows(page, "reg-review", () => primary.click(), () => primary.click({ force: true }));
    expect(after).toBeLessThan(600);
    await expect(primary).toHaveText("Register");
    await armed(primary);
    expect(await asked(page, "mn_preview_registration")).toBe(before + 1);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "mn_register")).toBe(0);
    await primary.click();
    await expect.poll(() => asked(page, "mn_register")).toBe(1);
    expect(errors).toEqual([]);
  });

  test("Register's re-read (read): closable, Back works, a left read asks for no grant; no answer is one line", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "mn_preview_registration");
    await page.getByTestId("reg-register").click();
    await expect.poll(() => asked(page, "mn_preview_registration")).toBeGreaterThan(1);
    await expect(close(page, "reg-sheet")).toBeEnabled();
    await expect(page.getByTestId("reg-back")).toBeEnabled();
    await page.getByTestId("reg-back").click();
    await expect(page.getByTestId("reg-owner")).toBeVisible();
    await release(page, "mn_preview_registration");
    await page.waitForTimeout(300);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "mn_register")).toBe(0);

    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-register")).toBeEnabled();
    await page.getByTestId("reg-passphrase").fill("demo");
    await timesOut(page, "mn_preview_registration");
    await page.getByTestId("reg-register").click();
    await expect(page.getByTestId("reg-general")).toHaveText(common.tookTooLong);
    expect(await asked(page, "authorize")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("a late answer to Register's re-read, after Back and a changed draft, asks for nothing and shows the new draft", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "mn_preview_registration");
    await page.getByTestId("reg-register").click();
    await expect.poll(() => asked(page, "mn_preview_registration")).toBeGreaterThan(1);
    await page.getByTestId("reg-back").click();
    await expect(page.getByTestId("reg-owner")).toBeVisible();
    await page.getByTestId("reg-back").click();
    await page.getByTestId("reg-service").fill("1.2.3.21:19999");
    // The re-read of the draft the user left answers now, with its old figures.
    await release(page, "mn_preview_registration");
    await page.waitForTimeout(300);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "mn_register")).toBe(0);
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-owner")).toBeVisible();
    await page.getByTestId("reg-continue").click();
    await expect(page.getByTestId("reg-review")).toContainText("1.2.3.21:19999");
    await expect(page.getByTestId("reg-review")).not.toContainText("1.2.3.20:19999");
    await expect(page.getByTestId("reg-register")).toBeEnabled();
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "mn_register")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("closing during Register's re-read asks to discard; Keep editing finds the press ended", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "mn_preview_registration");
    await page.getByTestId("reg-register").click();
    await expect.poll(() => asked(page, "mn_preview_registration")).toBeGreaterThan(1);
    await close(page, "reg-sheet").click();
    await expect(page.getByTestId("reg-discard")).toBeVisible();
    await page.getByTestId("reg-keep").click();
    await expect(page.getByTestId("reg-review")).toBeVisible();
    await expect(page.getByTestId("reg-register")).toHaveText("Register");
    await expect(page.getByTestId("reg-register")).toBeEnabled();
    await release(page, "mn_preview_registration");
    await page.waitForTimeout(300);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "mn_register")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("the registration (write): once the grant is asked for, the sheet is held until it is sent", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "mn_register");
    await page.getByTestId("reg-register").click();
    await expect.poll(() => asked(page, "mn_register")).toBe(1);
    await expect(close(page, "reg-sheet")).toBeDisabled();
    await expect(page.getByTestId("reg-back")).toBeDisabled();
    await release(page, "mn_register");
    await expect(page.getByTestId("reg-done-body")).toBeVisible();
    expect(errors).toEqual([]);
  });
});

test.describe("create a proposal", () => {
  async function toReview(page: Page) {
    const errors = await openMasternodes(page, "governance");
    await page.getByTestId("governance-create").click();
    await page.getByTestId("create-name").fill("desktop-translations");
    await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
    await page.getByTestId("create-continue").click();
    await page.getByTestId("create-amount").fill("10");
    await page.getByTestId("create-continue").click();
    await expect(page.getByTestId("create-review")).toBeVisible();
    await expect(page.getByTestId("create-review-total")).toBeVisible();
    await page.getByTestId("create-passphrase").fill("demo");
    return errors;
  }

  test("Pay's first read of the figures past the bound: one line, and Pay reads them again in place", async ({ page }) => {
    await toReview(page);
    const normal = await page.getByTestId("create-pay").boundingBox();
    const errors = await openMasternodes(page, "governance");
    await page.getByTestId("governance-create").click();
    await page.getByTestId("create-name").fill("desktop-translations");
    await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
    await page.getByTestId("create-continue").click();
    await page.getByTestId("create-amount").fill("10");
    await timesOut(page, "governance_preview_proposal");
    await page.getByTestId("create-continue").click();
    await expect(page.getByTestId("create-sheet").getByText(common.tookTooLong)).toBeVisible();
    const pay = page.getByTestId("create-pay");
    await expect(pay).toBeEnabled();
    const before = await asked(page, "governance_preview_proposal");
    await pay.click();
    await expect(page.getByTestId("create-review-total")).toBeVisible();
    await expect(page.getByTestId("create-sheet").getByText(common.tookTooLong)).toHaveCount(0);
    expect(await asked(page, "governance_preview_proposal")).toBe(before + 1);
    // The same button, where a review whose first read answered has it.
    const after = await pay.boundingBox();
    expect([after?.x, after?.width]).toEqual([normal?.x, normal?.width]);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "governance_create_proposal")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("Try again's second press, landing as the figures arrive, does not pay", async ({ page }) => {
    // The passphrase typed at a first review stays; a changed amount's figures then take too long.
    const errors = await toReview(page);
    await page.getByTestId("create-back").click();
    await page.getByTestId("create-amount").fill("11");
    await timesOut(page, "governance_preview_proposal");
    await page.getByTestId("create-continue").click();
    await expect(page.getByTestId("create-sheet").getByText(common.tookTooLong)).toBeVisible();
    const pay = page.getByTestId("create-pay");
    await expect(pay).toHaveText("Try again");
    const before = await asked(page, "governance_preview_proposal");
    const after = await pressAsItShows(page, "create-review", () => pay.click(), () => pay.click({ force: true }));
    expect(after).toBeLessThan(600);
    await expect(pay).toHaveText(/^Pay /);
    await armed(pay);
    expect(await asked(page, "governance_preview_proposal")).toBe(before + 1);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "governance_create_proposal")).toBe(0);
    await pay.click();
    await expect.poll(() => asked(page, "governance_create_proposal")).toBe(1);
    expect(errors).toEqual([]);
  });

  test("Pay's re-read (read): closable, Back works, a left read asks for no grant; no answer is one line", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "governance_preview_proposal");
    await page.getByTestId("create-pay").click();
    await expect.poll(() => asked(page, "governance_preview_proposal")).toBeGreaterThan(1);
    await expect(close(page, "create-sheet")).toBeEnabled();
    await expect(page.getByTestId("create-back")).toBeEnabled();
    await close(page, "create-sheet").click();
    await expect(page.getByTestId("create-sheet")).toHaveCount(0);
    await release(page, "governance_preview_proposal");
    await page.waitForTimeout(300);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "governance_create_proposal")).toBe(0);

    await toReviewAgain(page);
    await timesOut(page, "governance_preview_proposal");
    await page.getByTestId("create-pay").click();
    await expect(page.getByTestId("create-sheet").getByText(common.tookTooLong)).toBeVisible();
    expect(await asked(page, "authorize")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("a late answer to Pay's re-read, after Back and a changed draft, asks for nothing and shows the new draft", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "governance_preview_proposal");
    await page.getByTestId("create-pay").click();
    await expect.poll(() => asked(page, "governance_preview_proposal")).toBeGreaterThan(1);
    await page.getByTestId("create-back").click();
    await expect(page.getByTestId("create-step-2")).toBeVisible();
    await page.getByTestId("create-amount").fill("25");
    await release(page, "governance_preview_proposal");
    await page.waitForTimeout(300);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "governance_create_proposal")).toBe(0);
    await page.getByTestId("create-continue").click();
    await expect(page.getByTestId("create-review-payments")).toContainText("25");
    await expect(page.getByTestId("create-pay")).toBeEnabled();
    expect(await asked(page, "authorize")).toBe(0);
    expect(errors).toEqual([]);
  });

  test("Back during Pay's re-read goes back and the press asks for nothing", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "governance_preview_proposal");
    await page.getByTestId("create-pay").click();
    await expect.poll(() => asked(page, "governance_preview_proposal")).toBeGreaterThan(1);
    await page.getByTestId("create-back").click();
    await expect(page.getByTestId("create-step-2")).toBeVisible();
    await release(page, "governance_preview_proposal");
    await page.waitForTimeout(300);
    expect(await asked(page, "authorize")).toBe(0);
    expect(await asked(page, "governance_create_proposal")).toBe(0);
    await page.getByTestId("create-continue").click();
    await expect(page.getByTestId("create-pay")).toBeEnabled();
    expect(errors).toEqual([]);
  });

  async function toReviewAgain(page: Page) {
    await page.getByTestId("governance-create").click();
    await page.getByTestId("create-name").fill("desktop-translations");
    await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
    await page.getByTestId("create-continue").click();
    await page.getByTestId("create-amount").fill("10");
    await page.getByTestId("create-continue").click();
    await expect(page.getByTestId("create-review-total")).toBeVisible();
    await page.getByTestId("create-passphrase").fill("demo");
  }

  test("paying the fee (write): once the grant is asked for, the sheet is held until it is paid", async ({ page }) => {
    const errors = await toReview(page);
    await hold(page, "governance_create_proposal");
    await page.getByTestId("create-pay").click();
    await expect.poll(() => asked(page, "governance_create_proposal")).toBe(1);
    await expect(close(page, "create-sheet")).toBeDisabled();
    await expect(page.getByTestId("create-back")).toBeDisabled();
    await release(page, "governance_create_proposal");
    await expect(page.getByTestId("create-sheet")).toBeHidden();
    expect(errors).toEqual([]);
  });
});
