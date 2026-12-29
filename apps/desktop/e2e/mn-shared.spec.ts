import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { abandonFee, SH_TEXT } from "../src/fixture/shared";

/** `sh-close-out`'s listed Abandon charge: its one reserved coin spent whole. */
const CHARGE = abandonFee(1);
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";
import { exact } from "../src/format/amount";

// Shared masternodes (MG-10b S5, S5b) on the fixture: Start or join, the coordinator's setup to its
// invitation, the session sheet's stages, a pasted invitation joined, Close offering Discard only
// while the engine reads the session as discardable, and Sign, Send and Send again with their
// confirm, refusal and mainnet states. DW_SHOTS=<dir> also writes each state's PNG.

const SHOTS = process.env.DW_SHOTS;

const open = async (page: Page, scenario: string, theme: Theme, extra = "") => {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-masternodes").click();
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  return errors;
};

const openSession = async (page: Page, scenario: string, theme: Theme, extra = "") => {
  const errors = await open(page, scenario, theme, extra);
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-in-progress").getByRole("button").first().click();
  await expect(page.getByTestId("sh-session")).toBeVisible();
  return errors;
};

/** Fills the passphrase when the confirm asks for one, then confirms. */
const confirmWith = async (page: Page, action: string) => {
  const field = page.getByTestId(`sh-${action}-credential-passphrase`);
  if (await field.isVisible()) await field.fill(FIXTURE_PASSPHRASE);
  await page.getByTestId(`sh-${action}-go`).click();
};

const shot = async (page: Page, name: string, theme: Theme) => {
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/${name}-${theme}.png` });
};

for (const theme of FUNCTIONAL_THEMES) {
  test(`shared masternode ${theme}: setup to invitation, then the session sheet`, async ({ page }, info) => {
    const errors = await open(page, "sh-capability-active", theme);
    await page.getByTestId("mn-shared").click();
    await expect(page.getByTestId("sh-start")).toBeVisible();
    await expect(page.getByTestId("sh-start-one").getByRole("radio"), "Start one is the first choice").toBeChecked();
    await expect(page.getByTestId("sh-start-continue"), "the capability read has landed").toBeEnabled();
    if (info.project.name === "chromium") await shot(page, "sh-start", theme);
    await page.getByTestId("sh-start-continue").click();
    await expect(page.getByTestId("sh-setup-step-shares")).toBeVisible();
    await page.getByTestId("sh-setup-add").click();
    await page.getByTestId("sh-setup-label-1").fill("Bob");
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-problems")).toContainText("Give every participant a name.");
    await page.getByTestId("sh-setup-label-2").fill("Carol");
    await page.getByTestId("sh-setup-amount-0").fill("400");
    await page.getByTestId("sh-setup-amount-1").fill("300");
    await page.getByTestId("sh-setup-amount-2").fill("300");
    await expect(page.getByTestId("sh-setup-total")).toContainText("3 shares");
    if (info.project.name === "chromium") await shot(page, "sh-setup-shares", theme);
    await page.getByTestId("sh-setup-continue").click();
    await page.getByTestId("sh-setup-service").fill("1.2.3.30:19999");
    await page.getByTestId("sh-setup-operator-self").check();
    await page.getByTestId("sh-setup-operator-share").fill("5");
    if (info.project.name === "chromium") await shot(page, "sh-setup-masternode", theme);
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-step-exit")).toBeVisible();
    await page.getByTestId("sh-setup-penalty").fill("20");
    if (info.project.name === "chromium") await shot(page, "sh-setup-exit", theme);
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-estimate")).toBeVisible();
    await expect(page.getByTestId("sh-reservation-note")).toContainText("Every coin chosen for your share stays reserved");
    if (info.project.name === "chromium") await shot(page, "sh-setup-coins", theme);
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-step-invite")).toBeVisible();
    await expect(page.getByTestId("sh-setup-check-code")).not.toBeEmpty();
    if (info.project.name === "chromium") await shot(page, "sh-setup-invite", theme);
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await expect(page.getByTestId("sh-stages")).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-session-draft", theme);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: the setup's footer stays in view on its longest step (issue 1665)`, async ({ page }) => {
    const errors = await open(page, "sh-capability-active", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-start-continue").click();
    await page.getByTestId("sh-setup-label-1").fill("Bob");
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-step-masternode")).toBeVisible();
    await page.getByTestId("sh-setup-voting-address").check();
    await expect(page.getByTestId("sh-setup-continue")).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("sh-setup-back")).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("sh-setup").locator("fieldset, legend")).toHaveCount(0);
    // Continue with the step's fields empty: its problems show beside the buttons, not under them.
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-problems")).not.toBeEmpty();
    await expect(page.getByTestId("sh-setup-problems")).toBeInViewport({ ratio: 1 });
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: Create invitation without the coins says so with what is available, never the raw code (issue 1663)`, async ({ page }) => {
    const errors = await open(page, "sh-capability-active", theme);
    await page.evaluate(`(() => { window.__dwFixture.world.masternodes.fundingAvailable = 999_999_416; })()`);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-start-continue").click();
    await page.getByTestId("sh-setup-label-1").fill("Bob");
    await page.getByTestId("sh-setup-continue").click();
    await page.getByTestId("sh-setup-service").fill("1.2.3.30:19999");
    await page.getByTestId("sh-setup-operator-self").check();
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-step-exit")).toBeVisible();
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-estimate")).toBeVisible();
    await page.getByTestId("sh-setup-continue").click();
    const problems = page.getByTestId("sh-setup-problems");
    await expect(problems).toContainText("This wallet doesn't have enough coins for this: 9.99999416");
    await expect(problems).not.toContainText("send.");
    await expect(page.getByTestId("sh-setup-step-coins")).toBeVisible();
    expect(errors).toEqual([]);
  });

  for (const [how, delay] of [["click", ""], ["Enter", ""], ["copy, then click", ""], ["copy, then click", "&delay=400"], ["twice", ""], ["twice", "&delay=100"], ["twice", "&delay=400"]] as const) {
    test(`shared masternode ${theme}: Done (${how}${delay ? `, engine ${delay.split("=")[1]} ms` : ""}) after Create invitation opens the session, never Discard`, async ({ page }) => {
      test.setTimeout(60_000);
      const errors = await open(page, "sh-capability-active", theme, delay);
      await page.getByTestId("mn-shared").click();
      await page.getByTestId("sh-start-continue").click();
      await page.getByTestId("sh-setup-label-1").fill("Bob");
      await page.getByTestId("sh-setup-amount-0").fill("600");
      await page.getByTestId("sh-setup-amount-1").fill("400");
      await page.getByTestId("sh-setup-continue").click();
      await page.getByTestId("sh-setup-service").fill("1.2.3.30:19999");
      await page.getByTestId("sh-setup-operator-self").check();
      await page.getByTestId("sh-setup-operator-share").fill("5");
      await page.getByTestId("sh-setup-continue").click();
      await expect(page.getByTestId("sh-setup-step-exit")).toBeVisible();
      await page.getByTestId("sh-setup-continue").click();
      await expect(page.getByTestId("sh-setup-estimate")).toBeVisible();
      await page.getByTestId("sh-setup-continue").click();
      await expect(page.getByTestId("sh-setup-step-invite")).toBeVisible();
      const done = page.getByTestId("sh-setup-continue");
      if (how === "click") await done.click();
      else if (how === "copy, then click") {
        // The regtest rehearsal: Copy invitation, then one mouse click on Done.
        await page.getByTestId("sh-setup-copy").click();
        const box = (await done.boundingBox())!;
        await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
      }
      else if (how === "twice") {
        // A second click where Done was, as a quick double click lands it.
        const box = (await done.boundingBox())!;
        await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
        await page.waitForTimeout(250);
        await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
      }
      else {
        await done.focus();
        await page.keyboard.press(how, { delay: 100 });
      }
      await expect(page.getByTestId("sh-session")).toBeVisible();
      await expect(page.getByTestId("sh-stages")).toBeVisible();
      await page.waitForTimeout(1500);
      await expect(page.getByTestId("sh-close")).toHaveCount(0);
      await expect(page.getByTestId("sh-session")).toBeVisible();
      expect(errors).toEqual([]);
    });
  }

  test(`shared masternode ${theme}: the session states each share to the duff`, async ({ page }) => {
    const errors = await open(page, "sh-capability-active", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-start-continue").click();
    await page.getByTestId("sh-setup-label-1").fill("Bob");
    await page.getByTestId("sh-setup-amount-0").fill("599.999");
    await page.getByTestId("sh-setup-amount-1").fill("400.001");
    await page.getByTestId("sh-setup-continue").click();
    await page.getByTestId("sh-setup-service").fill("1.2.3.30:19999");
    await page.getByTestId("sh-setup-operator-self").check();
    await page.getByTestId("sh-setup-operator-share").fill("5");
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-step-exit")).toBeVisible();
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-estimate")).toBeVisible();
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-step-invite")).toBeVisible();
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await expect(page.getByTestId("sh-row-0")).toContainText("599.999 tDASH");
    await expect(page.getByTestId("sh-row-1")).toContainText("400.001 tDASH");
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a pasted invitation is joined; Close offers Discard`, async ({ page }, info) => {
    const errors = await open(page, "sh-capability-active", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-join").click();
    await page.getByTestId("sh-start-continue").click();
    await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
    await expect(page.getByTestId("sh-facts")).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-start-terms", theme);
    await page.getByTestId("sh-start-continue").click();
    await expect(page.getByTestId("sh-start-step-invitation")).toBeVisible();
    await expect(page.getByTestId("sh-paste")).toBeFocused();
    await expect(page.getByTestId("sh-read"), "nothing pasted yet").toBeDisabled();
    if (info.project.name === "chromium") await shot(page, "sh-start-invitation", theme);
    await page.getByTestId("sh-paste").fill(SH_TEXT.invitation);
    await page.getByTestId("sh-read").click();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await expect(page.getByTestId("sh-join-button")).toBeVisible();
    await expect(page.getByTestId("sh-reservation-note")).toContainText("Every coin chosen for your share stays reserved");
    if (info.project.name === "chromium") await shot(page, "sh-join", theme);
    await page.getByTestId("sh-join-button").click();
    await expect(page.getByTestId("sh-copy")).toBeVisible();
    await expect(page.getByTestId("sh-reservation-note")).toHaveCount(0);
    await page.getByTestId("sh-close-button").click();
    await expect(page.getByTestId("sh-close")).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-close", theme);
    await page.getByTestId("sh-close-discard").click();
    await expect(page.getByTestId("sh-close")).toBeHidden();
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: locked terms to approve, and a signed session that may be out has no Discard`, async ({ page }, info) => {
    await open(page, "sh-participant-approve", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId("sh-approve")).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-approve", theme);
    await page.goto(fixtureUrl("sh-participant-combined", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId("sh-row-signLater").or(page.getByTestId("sh-row-sign"))).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-sign-later", theme);
    await page.goto(fixtureUrl("sh-close-out", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await expect(page.getByTestId("sh-row-sendSigned")).toBeVisible();
    await expect(page.getByTestId("sh-session")).not.toContainText("nothing has left this wallet");
    await page.getByTestId("sh-close-button").click();
    await expect(page.getByTestId("sh-close")).toHaveCount(0);
    await expect(page.getByTestId("sh-session")).toBeHidden();
  });

  test(`shared masternode ${theme}: with two shares open, Join waits until one is picked`, async ({ page }, info) => {
    const errors = await open(page, "sh-participant-invited-two", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId("sh-join-pick")).toBeVisible();
    await expect(page.getByTestId("sh-join-button")).toBeDisabled();
    await page.getByTestId("sh-join-pick-2").click();
    await expect(page.getByTestId("sh-join-button")).toBeEnabled();
    if (info.project.name === "chromium") await shot(page, "sh-join-pick", theme);
    await page.getByTestId("sh-join-button").click();
    await expect(page.getByTestId("sh-copy")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a session that can't be read is listed, with Discard only while nothing may be out`, async ({ page }, info) => {
    const errors = await open(page, "sh-unreadable", theme);
    await page.getByTestId("mn-shared").click();
    const free = page.getByTestId("sh-unreadable-7C7C7C");
    const out = page.getByTestId("sh-unreadable-9E9E9E");
    await expect(free).toContainText("Session 7C7C7C can't be read");
    await expect(free).toContainText("Discard it to release the coins it reserved.");
    await expect(out).toContainText("the others come back about 15 minutes later");
    await expect(page.getByTestId("sh-unreadable-discard-9E9E9E")).toHaveCount(0);
    await expect(page.getByTestId("sh-unreadable-5A5A5A"), "released: nothing left to show").toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-unreadable", theme);
    await page.getByTestId("sh-unreadable-discard-7C7C7C").click();
    await expect(page.getByTestId("sh-unreadable-confirm")).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-unreadable-confirm", theme);
    await page.getByTestId("sh-unreadable-confirm-discard").click();
    await expect(page.getByTestId("sh-unreadable-confirm")).toBeHidden();
    await expect(free).toHaveCount(0);
    await expect(out).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a signed-out session names Abandon, which spends its coins back for exactly the listed charge`, async ({ page }, info) => {
    const errors = await open(page, "sh-close-out", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    // Where sends are on, the signed-out participant's row is the hand-off; Abandon stands beside it.
    await expect(page.getByTestId("sh-row-sendSigned")).toBeVisible();
    await expect(page.getByTestId("sh-abandon-button")).toHaveText("Abandon");
    await page.getByTestId("sh-abandon-button").click();
    await expect(page.getByTestId("sh-abandon")).toBeVisible();
    await expect(page.getByTestId("sh-abandon-text")).toContainText(`for a ${exact(CHARGE, false)} tDASH network fee`);
    await page.getByTestId("sh-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await expect(page.getByTestId("sh-abandon-abandon"), "not until ticked").toBeDisabled();
    await page.getByTestId("sh-abandon-understand").check();
    if (info.project.name === "chromium") await shot(page, "sh-abandon-confirm", theme);
    await page.getByTestId("sh-abandon-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeHidden();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await expect(page.getByTestId("sh-abandon-button")).toHaveCount(0);
    await expect(page.getByTestId("sh-session")).not.toContainText("choose Abandon");
    // The signed contribution can't compete with the cancellation: no Copy or Save of it.
    await expect(page.getByTestId("sh-row-abandoning")).toContainText("Abandoning: waiting for the spend back (a8a8a8a8) to confirm. Your coins are still reserved.");
    await expect(page.getByTestId("sh-copy")).toHaveCount(0);
    await expect(page.getByTestId("sh-save")).toHaveCount(0);
    await expect(page.getByTestId("sh-row-sendSigned")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-signed-out-abandoned", theme);
    // The recorded spend back's own exit is Activity's: the way out opens the spend back there.
    await expect(page.getByTestId("sh-way-out-toggle")).toHaveAttribute("aria-expanded", "false");
    await page.getByTestId("sh-way-out-toggle").click();
    await expect(page.getByTestId("sh-way-out-text")).toContainText("You can abandon this spend back in Activity. Once it's abandoned there, Abandon again here makes a new spend of the same coins.");
    await expect(page.getByTestId("sh-way-out-abandon")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-spend-back-way-out", theme);
    await page.getByTestId("sh-way-out-activity").click();
    await expect(page.getByTestId("sh-session")).toBeHidden();
    await expect(page.getByTestId("tx-route-filter")).toHaveAttribute("data-txids", "a8".repeat(32));
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: an Abandon whose spend back may be out says so, and Send again replays it for exactly its charge`, async ({ page }, info) => {
    const errors = await open(page, "sh-close-out-abandon-uncertain", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await page.getByTestId("sh-abandon-button").click();
    await page.getByTestId("sh-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-abandon-understand").check();
    await page.getByTestId("sh-abandon-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeHidden();
    const row = page.getByTestId("sh-row-abandoning");
    await expect(row).toHaveText("The spend back to this wallet (a8a8a8a8) may already be on the network. The wallet couldn't confirm it went out.");
    await expect(page.getByTestId("sh-session")).not.toContainText("didn't go out");
    await expect(page.getByTestId("sh-copy")).toHaveCount(0);
    await expect(page.getByTestId("sh-abandon-button"), "no new spend while it may be out").toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-spend-back-uncertain", theme);
    await page.getByTestId("sh-spend-back-resend").click();
    await expect(page.getByTestId("sh-resend-abandon-text")).toHaveText(`Send the same spend again. It's the same transaction, so at most ${exact(CHARGE, false)} tDASH leaves, once.`);
    await page.getByTestId("sh-resend-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-resend-abandon-send").click();
    await expect(page.getByTestId("sh-resend-abandon")).toBeHidden();
    await expect(row).toContainText("Abandoning: waiting for the spend back (a8a8a8a8) to confirm.");
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a refused spend back says it didn't go out, and Try again is a new spend of the same coins`, async ({ page }, info) => {
    const errors = await open(page, "sh-close-out-abandon-refused", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await page.getByTestId("sh-abandon-button").click();
    await page.getByTestId("sh-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-abandon-understand").check();
    await page.getByTestId("sh-abandon-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeHidden();
    await expect(page.getByTestId("sh-row-abandoning")).toContainText("The spend back to this wallet didn't go out: ");
    await expect(page.getByTestId("sh-spend-back-resend")).toHaveCount(0);
    await expect(page.getByTestId("sh-copy")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-spend-back-refused", theme);
    await page.getByTestId("sh-spend-back-tryAgain").click();
    await expect(page.getByTestId("sh-abandon-again")).toHaveText(`This is a new spend of the same coins and pays the ${exact(CHARGE, false)} tDASH network fee again.`);
    await page.getByTestId("sh-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-abandon-understand").check();
    await page.getByTestId("sh-abandon-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeHidden();
    await expect(page.getByTestId("sh-row-abandoning")).toContainText("Abandoning: waiting for the spend back");
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: Abandon is offered and runs on mainnet`, async ({ page }, info) => {
    const errors = await open(page, "sh-close-out", theme, "&network=mainnet");
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId("sh-row-signedOut")).toContainText("To cancel it, choose Abandon");
    if (info.project.name === "chromium") await shot(page, "sh-signed-out-abandon", theme);
    await page.getByTestId("sh-abandon-button").click();
    await expect(page.getByTestId("sh-abandon-text")).toContainText(`for a ${exact(CHARGE, false)} DASH network fee`);
    await page.getByTestId("sh-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-abandon-understand").check();
    if (info.project.name === "chromium") await shot(page, "sh-abandon-confirm-mainnet", theme);
    await page.getByTestId("sh-abandon-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeHidden();
    await expect(page.getByTestId("sh-abandon-button")).toHaveCount(0);
    await page.goto(fixtureUrl("sh-unreadable", theme, "&network=mainnet"));
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-unreadable-abandon-9E9E9E").click();
    await page.getByTestId("sh-unreadable-abandon-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-unreadable-abandon-confirm-understand").check();
    await page.getByTestId("sh-unreadable-abandon-confirm-abandon").click();
    await expect(page.getByTestId("sh-unreadable-abandon-9E9E9E")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a signed-out session with no coin left to spend neither offers nor names Abandon`, async ({ page }) => {
    const errors = await open(page, "sh-signed-out-abandoned", theme);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await expect(page.getByTestId("sh-abandon-button")).toHaveCount(0);
    await expect(page.getByTestId("sh-session")).not.toContainText("Abandon");
    await expect(page.getByTestId("sh-close-discard")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: an unreadable session that may be out is abandoned`, async ({ page }, info) => {
    const errors = await open(page, "sh-unreadable", theme);
    await page.getByTestId("mn-shared").click();
    await expect(page.getByTestId("sh-unreadable-abandon-7C7C7C")).toHaveCount(0);
    await expect(page.getByTestId("sh-unreadable-9E9E9E")).toContainText("may already be on the network");
    await page.getByTestId("sh-unreadable-abandon-9E9E9E").scrollIntoViewIfNeeded();
    if (info.project.name === "chromium") await shot(page, "sh-unreadable-abandon", theme);
    await page.getByTestId("sh-unreadable-abandon-9E9E9E").click();
    await expect(page.getByTestId("sh-unreadable-abandon-confirm")).toBeVisible();
    await page.getByTestId("sh-unreadable-abandon-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-unreadable-abandon-confirm-understand").check();
    if (info.project.name === "chromium") await shot(page, "sh-unreadable-abandon-confirm", theme);
    await page.getByTestId("sh-unreadable-abandon-confirm-abandon").click();
    await expect(page.getByTestId("sh-unreadable-abandon-confirm")).toBeHidden();
    await expect(page.getByTestId("sh-unreadable-9E9E9E")).toBeVisible();
    await expect(page.getByTestId("sh-unreadable-abandon-9E9E9E")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a participant signs its coins, and the stage advances`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-participant-combined", theme);
    await expect(page.getByTestId("sh-row-sign")).toContainText("leaves this wallet when Alice sends it");
    await page.getByTestId("sh-sign").click();
    await expect(page.getByTestId("sh-sign-confirm")).toBeVisible();
    await expect(page.getByTestId("sh-sign-text")).toContainText("300");
    if (info.project.name === "chromium") await shot(page, "sh-sign-confirm", theme);
    await confirmWith(page, "sign");
    await expect(page.getByTestId("sh-sign-confirm")).toBeHidden();
    await expect(page.getByTestId("sh-row-sendSigned")).toBeVisible();
    await expect(page.getByTestId("sh-copy")).toBeVisible();
    await expect(page.getByTestId("sh-sign")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-after-sign", theme);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: the coordinator sends the registration, which reads sent`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-coordinator-send", theme);
    await expect(page.getByTestId("sh-row-send")).toContainText("Everyone signed.");
    await page.getByTestId("sh-send").click();
    await expect(page.getByTestId("sh-send-confirm")).toBeVisible();
    await expect(page.getByTestId("sh-send-text")).toContainText("400.001");
    if (info.project.name === "chromium") await shot(page, "sh-send-confirm", theme);
    await confirmWith(page, "send");
    await expect(page.getByTestId("sh-send-confirm")).toBeHidden();
    await expect(page.getByTestId("sh-row-sent")).toContainText("waiting for 1 confirmation");
    await expect(page.getByTestId("sh-resend")).toBeVisible();
    await expect(page.getByTestId("sh-handoff")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-after-send", theme);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: mainnet offers no Sign or Send and says why`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-participant-combined-mainnet", theme);
    await expect(page.getByTestId("sh-mainnet-note")).toBeVisible();
    await expect(page.getByTestId("sh-sign")).toHaveCount(0);
    await expect(page.getByTestId("sh-row-signLater")).toBeVisible();
    if (info.project.name === "chromium") await shot(page, "sh-mainnet-sign", theme);
    await openSession(page, "sh-coordinator-send-mainnet", theme);
    await expect(page.getByTestId("sh-mainnet-note")).toBeVisible();
    await expect(page.getByTestId("sh-send")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-mainnet-send", theme);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: mainnet turns off setting up and joining, and keeps Discard and Abandon`, async ({ page }, info) => {
    // It opens the app eight times: 16 to 31 s in WebKit on a busy machine.
    test.setTimeout(90_000);
    const reason = "This version can set up and join shared masternodes on test networks only.";
    const startOff = "This version can start a shared masternode on test networks only.";
    const joinOff = "On mainnet, this version reads these messages but can't join a shared masternode yet.";
    const mainnet = "&network=mainnet";
    const errors = await open(page, "sh-capability-active", theme, mainnet);
    await page.getByTestId("mn-shared").click();
    await expect(page.getByTestId("sh-start-off")).toHaveText(startOff);
    await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeDisabled();
    await expect(page.getByTestId("sh-start-one").getByRole("radio"), "named by its title alone").toHaveAccessibleName("Start one");
    await expect(page.getByTestId("sh-start-one").getByRole("radio")).toHaveAccessibleDescription(startOff);
    await expect(page.getByTestId("sh-join").getByRole("radio"), "Join stays open where Start is off").toBeChecked();
    await expect(page.getByTestId("sh-join").getByRole("radio")).toBeEnabled();
    await expect(page.getByTestId("sh-join-off")).toHaveText(joinOff);
    await expect(page.getByTestId("sh-join").getByRole("radio")).toHaveAccessibleDescription(new RegExp(`${joinOff}$`));
    expect(await seriousAxeViolations(page)).toEqual([]);
    if (info.project.name === "chromium") await shot(page, "sh-start-mainnet", theme);
    await openSession(page, "sh-participant-invited", theme, mainnet);
    await expect(page.getByTestId("sh-setup-off")).toHaveText(reason);
    await expect(page.getByTestId("sh-join-button")).toBeDisabled();
    await expect(page.getByTestId("sh-join-button")).toHaveAccessibleDescription(reason);
    if (info.project.name === "chromium") await shot(page, "sh-join-mainnet", theme);
    await openSession(page, "sh-coordinator-ready", theme);
    await expect(page.getByTestId("sh-credential-passphrase")).toBeVisible();
    await expect(page.getByTestId("sh-setup-off")).toHaveCount(0);
    await openSession(page, "sh-coordinator-ready", theme, mainnet);
    await expect(page.getByTestId("sh-setup-off")).toHaveText(reason);
    await expect(page.getByTestId("sh-lock")).toBeDisabled();
    await expect(page.getByTestId("sh-credential-passphrase")).toHaveCount(0);
    await openSession(page, "sh-participant-approve", theme, mainnet);
    await expect(page.getByTestId("sh-setup-off")).toHaveText(reason);
    await expect(page.getByTestId("sh-approve")).toBeDisabled();
    await expect(page.getByTestId("sh-credential-passphrase")).toHaveCount(0);
    await openSession(page, "sh-coordinator-signing", theme, mainnet);
    await expect(page.getByTestId("sh-setup-off")).toHaveText(reason);
    await page.getByTestId("sh-more").click();
    await expect(page.getByTestId("sh-more-unlock")).toBeDisabled();
    await openSession(page, "sh-coordinator-draft", theme, mainnet);
    await expect(page.getByTestId("sh-setup-off")).toHaveText(reason);
    await page.getByTestId("sh-more").click();
    await expect(page.getByTestId("sh-more-fee")).toBeDisabled();
    await page.keyboard.press("Escape");
    await page.getByTestId("sh-close-button").click();
    await expect(page.getByTestId("sh-close-discard")).toBeEnabled();
    await openSession(page, "sh-close-out", theme, mainnet);
    await expect(page.getByTestId("sh-abandon-button")).toBeEnabled();
    await expect(page.getByTestId("sh-setup-off")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: Send again on an abandoned registration is refused with its reason`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-coordinator-sent-abandoned", theme);
    await page.getByTestId("sh-resend").click();
    await expect(page.getByTestId("sh-resend-text")).toContainText("Send the same transaction again");
    if (info.project.name === "chromium") await shot(page, "sh-resend-confirm", theme);
    await confirmWith(page, "resend");
    await expect(page.getByTestId("sh-resend-error")).toContainText("abandoned, so it can't be sent again");
    if (info.project.name === "chromium") await shot(page, "sh-refusal", theme);
    await openSession(page, "sh-coordinator-sent-unknown", theme);
    await expect(page.getByTestId("sh-handoff")).toContainText("It may still confirm.");
    if (info.project.name === "chromium") await shot(page, "sh-handoff-unknown", theme);
    await openSession(page, "sh-coordinator-sent-refused", theme);
    await expect(page.getByTestId("sh-row-sent")).toHaveText("The last send didn't reach the network");
    await expect(page.getByTestId("sh-handoff")).toContainText("couldn't hand the registration to the network");
    if (info.project.name === "chromium") await shot(page, "sh-handoff-refused", theme);
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a sent registration's way out opens it in Activity`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-coordinator-sent", theme);
    await expect(page.getByTestId("sh-way-out-text")).toHaveCount(0);
    await page.getByTestId("sh-way-out-toggle").click();
    await expect(page.getByTestId("sh-way-out-text")).toContainText("first abandon the registration transaction in Activity");
    if (info.project.name === "chromium") await shot(page, "sh-way-out", theme);
    await page.getByTestId("sh-way-out-activity").click();
    await expect(page.getByTestId("sh-session")).toBeHidden();
    const chip = page.getByTestId("tx-route-filter");
    await expect(chip).toContainText("Session 3F9A2C");
    await expect(chip).toHaveAttribute("data-txids", "7e".repeat(32));
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: a spend of the coins in a block that isn't final offers no Send again, and a confirming spend back says so`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-coordinator-sent-contested", theme);
    await expect(page.getByTestId("sh-row-contested")).toHaveText("A transaction spending your reserved coins is in a block (2 confirmations). The wallet waits for a ChainLock to make it final.");
    await expect(page.getByTestId("sh-resend")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-coordinator-sent-contested", theme);
    await page.goto("about:blank");
    const spendErrors = await openSession(page, "sh-close-out-abandon-confirming", theme);
    await expect(page.getByTestId("sh-row-abandoning")).toHaveText("Abandoning: the spend back is in a block (1 confirmation). Your coins stay reserved until a ChainLock makes it final.");
    if (info.project.name === "chromium") await shot(page, "sh-close-out-abandon-confirming", theme);
    expect([...errors, ...spendErrors]).toEqual([]);
  });

  test(`shared masternode ${theme}: an overdue registration's way out opens expanded, and still collapses`, async ({ page }) => {
    const errors = await openSession(page, "sh-coordinator-sent-overdue", theme);
    await expect(page.getByTestId("sh-way-out-toggle")).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByTestId("sh-way-out-text")).toContainText("first abandon the registration transaction in Activity");
    await page.getByTestId("sh-way-out-toggle").click();
    await expect(page.getByTestId("sh-way-out-text")).toHaveCount(0);
    await expect(page.getByTestId("sh-way-out-toggle")).toHaveAttribute("aria-expanded", "false");
    expect(errors).toEqual([]);
  });

  test(`shared masternode ${theme}: after Send, the way out abandons the registration in Activity, then Abandon here spends the coins back`, async ({ page }, info) => {
    const errors = await openSession(page, "sh-coordinator-send", theme);
    await page.getByTestId("sh-send").click();
    await confirmWith(page, "send");
    await expect(page.getByTestId("sh-row-sent")).toBeVisible();
    await expect(page.getByTestId("sh-way-out-text")).toHaveCount(0);
    await page.getByTestId("sh-way-out-toggle").click();
    await expect(page.getByTestId("sh-way-out-text")).toContainText("first abandon the registration transaction in Activity");
    await expect(page.getByTestId("sh-abandon-button"), "the registration still spends the coins").toHaveCount(0);
    await expect(page.getByTestId("sh-way-out-abandon")).toHaveCount(0);
    if (info.project.name === "chromium") await shot(page, "sh-after-send-way-out", theme);
    await page.getByTestId("sh-way-out-activity").click();
    await expect(page.getByTestId("tx-route-filter")).toHaveAttribute("data-txids", "7e".repeat(32));
    await page.locator(`.tx-row[data-txid="${"7e".repeat(32)}"]`).first().click();
    await page.getByTestId("tx-abandon").click();
    await page.getByTestId("tx-abandon-confirm").click();
    await expect(page.getByTestId("tx-action-note")).toHaveText("The transaction was abandoned.");
    await page.getByTestId("tx-detail").locator(".sheet-close").click();
    await expect(page.getByTestId("tx-detail")).toBeHidden();
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await page.getByTestId("sh-way-out-toggle").click();
    await expect(page.getByTestId("sh-way-out-abandon")).toBeVisible();
    await expect(page.getByTestId("sh-abandon-button")).toBeVisible();
    await page.getByTestId("sh-way-out-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeVisible();
    await page.getByTestId("sh-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("sh-abandon-understand").check();
    await page.getByTestId("sh-abandon-abandon").click();
    await expect(page.getByTestId("sh-abandon")).toBeHidden();
    await expect(page.getByTestId("sh-abandon-button")).toHaveCount(0);
    // Once this wallet signed the spend back, the registration isn't offered again (D50).
    await expect(page.getByTestId("sh-row-abandoning")).toContainText("Abandoning: waiting for the spend back");
    await expect(page.getByTestId("sh-resend")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

const toMasternodeStep = async (page: Page) => {
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-start-continue").click();
  await page.getByTestId("sh-setup-label-1").fill("Bob");
  await page.getByTestId("sh-setup-continue").click();
  await expect(page.getByTestId("sh-setup-step-masternode")).toBeVisible();
  await page.getByTestId("sh-setup-operator-self").check();
};

test("the shared setup refuses a private server address, says why, and shows the address's form (issue 1813)", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light");
  await toMasternodeStep(page);
  await expect(page.getByTestId("sh-setup-service")).toHaveAttribute("placeholder", "IP address:19999");
  for (const [service, text] of [
    ["192.168.1.10:19999", "Use your server's public IPv4 address. 192.168.1.10 is a private address the network can't reach."],
    ["203.0.113.7:19999", "Use your server's public IPv4 address. 203.0.113.7 is a documentation example."],
    ["127.0.0.1:19999", "Use your server's public IPv4 address. 127.0.0.1 is a local address the network can't reach."],
    ["1.2.3.30:9999", "9999 is the Mainnet port. This wallet is on Testnet, where masternodes use 19999."],
    ["1.2.3.30", "Use an IPv4 address and port, as address:port."],
  ]) {
    await page.getByTestId("sh-setup-service").fill(service);
    await page.getByTestId("sh-setup-continue").click();
    await expect(page.getByTestId("sh-setup-problems")).toHaveText(text);
    await expect(page.getByTestId("sh-setup-step-masternode")).toBeVisible();
  }
  await page.getByTestId("sh-setup-service").fill("1.2.3.30:19999");
  await page.getByTestId("sh-setup-continue").click();
  await expect(page.getByTestId("sh-setup-step-exit")).toBeVisible();
  expect(errors).toEqual([]);
});

test("regtest: the shared setup takes a local server address, as Core's regtest does", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light", "&network=regtest");
  await toMasternodeStep(page);
  await expect(page.getByTestId("sh-setup-service")).toHaveAttribute("placeholder", "IP address:19899");
  await page.getByTestId("sh-setup-service").fill("127.0.0.1:19899");
  await page.getByTestId("sh-setup-continue").click();
  await expect(page.getByTestId("sh-setup-step-exit")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Start one: the setup's Cancel returns to Start or join, its × closes the whole flow (issue 1667)", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light");
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start").locator(".mg-steps li")).toHaveText(["Start or join"]);
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-setup-step-shares")).toBeVisible();
  await page.getByTestId("sh-setup-cancel").click();
  await expect(page.getByTestId("sh-start-step-choose")).toBeVisible();
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-setup-step-shares")).toBeVisible();
  await page.getByTestId("sh-setup").getByRole("button", { name: "Close" }).click();
  await expect(page.getByTestId("sh-setup")).toHaveCount(0);
  await expect(page.getByTestId("sh-start")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("Start or join: one step at a time, Back returns, sessions in progress on the first step, no serious axe violations", async ({ page }) => {
  const errors = await open(page, "sh-participant-approve", "light");
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-step-choose")).toBeVisible();
  await expect(page.getByTestId("sh-in-progress").getByRole("button")).not.toHaveCount(0);
  await expect(page.getByTestId("sh-paste")).toHaveCount(0);
  await expect(page.getByTestId("sh-facts")).toHaveCount(0);
  await expect(page.getByTestId("sh-start")).not.toContainText("Step 1 of 3");
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("sh-join").click();
  await expect(page.getByTestId("sh-start")).toContainText("Step 1 of 3");
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
  await expect(page.getByTestId("sh-start")).toContainText("Step 2 of 3");
  await expect(page.getByTestId("sh-in-progress")).toHaveCount(0);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-start-step-invitation")).toBeVisible();
  await expect(page.getByTestId("sh-start")).toContainText("Step 3 of 3");
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("sh-start-back").click();
  await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
  await page.getByTestId("sh-start-back").click();
  await expect(page.getByTestId("sh-join").getByRole("radio"), "the choice survives Back, and has focus").toBeFocused();
  await expect(page.getByTestId("sh-join").getByRole("radio")).toBeChecked();
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-start-step-invitation")).toBeVisible();
  await page.getByTestId("sh-paste").fill(SH_TEXT.invitation);
  await page.getByTestId("sh-read").click();
  await expect(page.getByTestId("sh-session")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Start or join: a double click on Continue moves one step, so Terms still shows", async ({ page }) => {
  const errors = await open(page, "sh-participant-approve", "light");
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-join").click();
  await page.getByTestId("sh-start-continue").dblclick();
  await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
  await expect(page.getByTestId("sh-start")).toContainText("Step 2 of 3");
  await page.getByTestId("sh-start-continue").dblclick();
  await expect(page.getByTestId("sh-start-step-invitation")).toBeVisible();
  await expect(page.getByTestId("sh-paste")).toHaveValue("");
  expect(errors).toEqual([]);
});

test("Start one: a double click on Continue opens the setup on its first step", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light");
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-continue")).toBeEnabled();
  await page.getByTestId("sh-start-continue").dblclick();
  await expect(page.getByTestId("sh-setup")).toContainText("Step 1 of 5");
  await expect(page.getByTestId("sh-setup-rows")).toBeVisible();
  // The second click didn't submit step 1: its unnamed second share would show a problem (issue 1592).
  await expect(page.getByTestId("sh-setup-problems")).toBeEmpty();
  expect(errors).toEqual([]);
});

test("an invitation's Join waits for v24 and says why (issue 1592)", async ({ page }) => {
  const errors = await open(page, "sh-participant-invited", "light");
  await page.evaluate(`(() => { window.__dwFixture.world.shared.capability.v24 = "unknown"; })()`);
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-in-progress").getByRole("button").first().click();
  await expect(page.getByTestId("sh-session")).toBeVisible();
  await expect(page.getByTestId("sh-join-button")).toBeDisabled();
  await expect(page.getByTestId("sh-join-button")).toHaveAccessibleDescription("Joining waits until this wallet has seen evidence that v24 is active on Testnet.");
  expect(errors).toEqual([]);
});

test("a double click on Back moves one step back and never closes the sheet (issue 1592)", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light");
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-join").click();
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
  await page.getByTestId("sh-start-back").dblclick();
  await expect(page.getByTestId("sh-start-step-choose")).toBeVisible();
  await expect(page.getByTestId("sh-start")).toBeVisible();
  // The setup: Back from step 2 keeps step 1's names.
  await page.getByTestId("sh-start-one").click();
  await page.getByTestId("sh-start-continue").click();
  await page.getByTestId("sh-setup-label-1").fill("Bob");
  await page.getByTestId("sh-setup-continue").click();
  await expect(page.getByTestId("sh-setup-step-masternode")).toBeVisible();
  await page.getByTestId("sh-setup-back").dblclick();
  await expect(page.getByTestId("sh-setup-step-shares")).toBeVisible();
  await expect(page.getByTestId("sh-setup-label-1")).toHaveValue("Bob");
  expect(errors).toEqual([]);
});

test("Start or join: a message that can't be read shows its error on the last step and keeps the pasted text", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light");
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-join").click();
  await page.getByTestId("sh-start-continue").click();
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-message-text")).toContainText("dissolve-together or key-change message");
  await page.getByTestId("sh-paste").fill(SH_TEXT.damaged);
  await page.getByTestId("sh-read").click();
  await expect(page.getByTestId("sh-import-error")).not.toBeEmpty();
  await expect(page.getByTestId("sh-start-step-invitation")).toBeVisible();
  await expect(page.getByTestId("sh-paste")).toHaveValue(SH_TEXT.damaged);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Start or join: until v24 is seen, Start says it waits, and Join still reads a message and says joining waits too", async ({ page }) => {
  const errors = await open(page, "sh-capability-unknown", "light");
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeDisabled();
  await expect(page.getByTestId("sh-start-off")).toHaveText(/^Starting one waits until this wallet has seen evidence that v24 is active on /);
  await expect(page.getByTestId("sh-join").getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("sh-join").getByRole("radio"), "focus stays on the checked choice").toBeFocused();
  await expect(page.getByTestId("sh-join-off")).toHaveText(/^Joining waits until this wallet has seen evidence that v24 is active on /);
  await page.getByTestId("sh-start-continue").click();
  await expect(page.getByTestId("sh-start-step-terms")).toBeVisible();
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Start or join: Continue waits for the capability read, and focus moves to Join when it says v24 isn't seen", async ({ page }) => {
  const errors = await open(page, "sh-capability-unknown", "light", "&hold=mn_shared_capability");
  await page.getByTestId("mn-shared").click();
  await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeFocused();
  await expect(page.getByTestId("sh-start-continue"), "Start waits for the read").toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.release("mn_shared_capability"));
  await expect(page.getByTestId("sh-start-one").getByRole("radio")).toBeDisabled();
  await expect(page.getByTestId("sh-join").getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("sh-join").getByRole("radio"), "focus isn't dropped to the page").toBeFocused();
  await expect(page.getByTestId("sh-start-continue")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("a scrim press soon after a sheet opens keeps it; one later than 600 ms closes it", async ({ page }) => {
  const errors = await open(page, "sh-capability-active", "light");
  await page.getByTestId("mn-shared").click();
  const sheet = page.getByTestId("sh-start");
  // At once, on the scrim's top-left corner, outside the sheet: taken as the opening click's tail.
  await page.mouse.click(5, 5);
  await expect(sheet).toBeVisible();
  await page.waitForTimeout(800);
  await page.mouse.click(5, 5);
  await expect(sheet).toBeHidden();
  expect(errors).toEqual([]);
});

test("SendConfirmSheet blocks same-frame double clicks and revokes the grant when send fails", async ({ page }) => {
  const errors = await openSession(page, "sh-coordinator-send", "light", "&hold=authorize");
  await page.getByTestId("sh-send").click();
  await expect(page.getByTestId("sh-send-confirm")).toBeVisible();
  const field = page.getByTestId("sh-send-credential-passphrase");
  if (await field.isVisible()) await field.fill(FIXTURE_PASSPHRASE);
  await expect(page.getByTestId("sh-send-go")).toBeEnabled();

  // Fire two synchronous clicks before React can render busy and disable the button.
  await page.evaluate(() => {
    window.__dwFixture!.fail("mn_shared_send", "rpc");
    const btn = document.querySelector<HTMLButtonElement>('[data-testid="sh-send-go"]');
    btn?.click();
    btn?.click();
  });
  await page.evaluate(() => window.__dwFixture!.release("authorize"));
  await expect(page.getByTestId("sh-send-error")).not.toBeEmpty();

  const counts = await page.evaluate(() => ({
    authorize: window.__dwFixture!.calls.filter((c) => c === "authorize").length,
    send: window.__dwFixture!.calls.filter((c) => c === "mn_shared_send").length,
    revoke: window.__dwFixture!.calls.filter((c) => c === "revoke_grant").length,
  }));
  expect(counts).toEqual({ authorize: 1, send: 1, revoke: 1 });
  expect(errors).toEqual([]);
});
