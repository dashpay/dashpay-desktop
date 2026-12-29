import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { EXTERNAL_SIGNATURE, HOME, OP_PREPARED } from "../../src/fixture/masternodes";
import { fromMore, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";
import { expectOnePad, expectSummaryFits } from "./geometry";
import { boxOf, expectTappable, expectWhole } from "./reach";
import { capOf, grantAsks, lineDuffs, recordGrants } from "./grant-line";

// Audit C-01: a PIN-only sheet (a vote, a masternode operation) asks its choice first; its primary
// opens the PIN step, whose pad takes the sheet's place, whole on screen and under nothing, on the
// three phone sizes at both text scales. The last digit sends; Back drops what was typed.

const SIZES = [
  { name: "iPhone 390×844", project: "iphone-webkit", viewport: { width: 390, height: 844 }, safe: "&safeTop=47&safeBottom=34" },
  { name: "iPhone SE 375×667", project: "iphone-webkit", viewport: { width: 375, height: 667 }, safe: "&safeTop=20&safeBottom=0" },
  { name: "Android 360×740", project: "android-chromium", viewport: { width: 360, height: 740 }, safe: "&safeTop=24&safeBottom=16" },
  { name: "Android 360×640", project: "android-chromium", viewport: { width: 360, height: 640 }, safe: "&safeTop=24&safeBottom=16" },
];
const SCALES = [1, 1.3];

async function voteSheet(page: Page, extra: string) {
  await openPhone(page, "governance", "light", `&unlock=pin-nobio${extra}`);
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("proposal-row-dash-incubator-nov").tap();
  await page.getByTestId("proposal-vote").tap();
  await page.getByTestId("vote-sheet").waitFor();
}

async function createReview(page: Page, extra = "") {
  await openPhone(page, "governance", "light", `&unlock=pin-nobio${extra}`);
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("governance-create").tap();
  await page.getByTestId("create-name").fill("desktop-translations");
  await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
  await page.getByTestId("create-continue").tap();
  await page.getByTestId("create-amount").fill("10");
  await page.getByTestId("create-continue").tap();
  await expect(page.getByTestId("create-review-total")).toBeVisible();
}

async function registerReview(page: Page, extra = "", scenario = "reg") {
  await openPhone(page, scenario, "light", `&unlock=pin-nobio${extra}`);
  await fromMore(page, "masternodes");
  await page.getByTestId("mn-set-up").tap();
  await page.getByTestId("reg-step-type").waitFor();
  await page.getByTestId("reg-continue").tap();
  await page.getByTestId("reg-step-collateral").waitFor();
  await page.getByTestId("reg-continue").tap();
  await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
  await page.getByTestId("reg-service").fill("1.2.3.20:19999");
  await page.getByTestId("reg-continue").tap();
  await page.getByTestId("reg-owner").waitFor();
  await page.getByTestId("reg-continue").tap();
  await expect(page.getByTestId("reg-review-total")).toBeVisible();
}

async function pinStep(page: Page, pad: string) {
  await page.getByTestId(`${pad}-pin-step`).waitFor();
  await settle(page);
  // The step arms before it takes a key (a double tap on the primary types nothing).
  await expect(page.getByTestId(`${pad}-pin-key-1`)).toBeEnabled();
}

/** What a masternode PIN step says: its head, and its tail whole (a cut one keeps it as its title). */
const stepSays = (page: Page, pad: string) =>
  page.getByTestId(`${pad}-pin-summary`).evaluate((p) => ({ head: p.querySelector(".pin-step-summary-head")?.textContent ?? "", tail: p.querySelector(".middle-cut")?.getAttribute("title") ?? "" }));

/** Enters the PIN and returns the cap, in duffs, of the grant it asked for (`recordGrants` first). */
async function capAsked(page: Page, pad: string) {
  await enterPin(page, `${pad}-pin`, PIN);
  await expect.poll(async () => (await grantAsks(page)).length).toBeGreaterThan(0);
  const [ask] = await grantAsks(page);
  return capOf(ask.args.purpose ?? ask.args.purposes![0]);
}

for (const size of SIZES)
  for (const scale of SCALES)
    test.describe(`${size.name}, text ×${scale}`, () => {
      test.beforeEach(async ({ page }, info) => {
        test.skip(info.project.name !== size.project, `${size.project} only`);
        await page.setViewportSize(size.viewport);
        await page.clock.setFixedTime(FIXTURE_NOW);
      });
      const extra = `${size.safe}${scale === 1 ? "" : `&textScale=${scale}`}`;

      test("a vote: choice first, then the PIN step whole on screen; the last digit votes", async ({ page }) => {
        await voteSheet(page, extra);
        await expect(page.getByTestId("vote-pin-keys")).toHaveCount(0);
        await page.getByTestId("vote-outcome-yes").tap();
        await expectWhole(page.getByTestId("vote-send"));
        await page.getByTestId("vote-send").tap();
        await pinStep(page, "vote");
        // The form and its footer gave way: the pad is the sheet.
        await expect(page.getByTestId("vote-outcome")).toBeHidden();
        await expect(page.getByTestId("vote-send")).toBeHidden();
        await expectTappable(page.getByTestId("vote-pin"));
        await expectTappable(page.getByTestId("vote-pin-back"));
        await expectSummaryFits(page.getByTestId("vote-pin-summary"));
        // At 640 high every sheet's pad on main draws its keys under Android's 48 dp target (pin.css's
        // sheet key height): whole and tappable is what this size asks of the step.
        if (size.viewport.height >= 700) await expectOnePad(page, "vote-pin");
        expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "authorize").length)).toBe(0);
        await enterPin(page, "vote-pin", PIN);
        await expect(page.getByTestId("vote-result-title")).toBeVisible({ timeout: 15_000 });
        expect(await page.evaluate(() => window.__dwFixture!.calls.includes("governance_vote"))).toBe(true);
      });

      test("a username vote's PIN step is whole on screen", async ({ page }) => {
        await openPhone(page, "names-vote-mixed", "light", `&unlock=pin-nobio${extra}`);
        await fromMore(page, "masternodes");
        await page.getByTestId("masternodes-tabs-names").tap();
        await page.getByTestId("name-row-a11ce").tap();
        await page.getByTestId("name-vote").tap();
        await page.getByTestId("name-vote-sheet").waitFor();
        await page.getByTestId("name-choice-abstain").tap();
        await page.getByTestId("name-vote-send").tap();
        await pinStep(page, "name-vote");
        await expectSummaryFits(page.getByTestId("name-vote-pin-summary"));
        await expectTappable(page.getByTestId("name-vote-pin"));
        await expectTappable(page.getByTestId("name-vote-pin-back"));
      });

      test("a masternode's key change: its PIN step is whole on screen", async ({ page }) => {
        await openPhone(page, "mn-list", "light", `&unlock=pin-nobio${extra}`);
        await fromMore(page, "masternodes");
        await page.getByTestId(`mn-row-${HOME}`).tap();
        await page.getByTestId("mn-change-keys").tap();
        await page.getByTestId("mn-change-keys-sheet").waitFor();
        await page.getByTestId("mn-change-operator-keychain").tap();
        await page.getByTestId("mn-change-send").scrollIntoViewIfNeeded();
        await page.getByTestId("mn-change-send").tap();
        await pinStep(page, "mn-change");
        await expectSummaryFits(page.getByTestId("mn-change-pin-summary"));
        await expectTappable(page.getByTestId("mn-change-pin"));
        await expectTappable(page.getByTestId("mn-change-pin-back"));
      });
    });

test.describe("the PIN step", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
  });

  test("Back returns to the choice and drops what was typed; closing the sheet from the step asks nothing", async ({ page }) => {
    await voteSheet(page, "");
    await page.getByTestId("vote-outcome-no").tap();
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    await enterPin(page, "vote-pin", "123");
    await expect(page.getByTestId("vote-pin-dots")).toHaveAttribute("data-count", "3");
    await page.getByTestId("vote-pin-back").tap();
    await expect(page.getByTestId("vote-pin-step")).toHaveCount(0);
    await expect(page.getByTestId("vote-outcome-no")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("vote-send")).toBeEnabled();
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    await expect(page.getByTestId("vote-pin-dots")).toHaveAttribute("data-count", "0");
    // The sheet's close works from the step: nothing is being checked.
    await page.getByTestId("vote-sheet").locator(".sheet-close").tap();
    await expect(page.getByTestId("vote-sheet")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "authorize" || c === "governance_vote").length)).toBe(0);
  });

  test("the vote cast is the choice the step opened on: No, Back, then Yes votes Yes, once", async ({ page }) => {
    await voteSheet(page, "");
    const before = await page.evaluate(() => JSON.stringify(window.__dwFixture!.world.governance.votes));
    await page.getByTestId("vote-outcome-no").tap();
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    await page.getByTestId("vote-pin-back").tap();
    await page.getByTestId("vote-outcome-yes").tap();
    await expect(page.getByTestId("vote-outcome-yes")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    await enterPin(page, "vote-pin", PIN);
    await expect(page.getByTestId("vote-result-title")).toBeVisible({ timeout: 15_000 });
    // What the fixture recorded: every vote this press cast.
    const cast = await page.evaluate((before) => {
      const was = JSON.parse(before) as Record<string, Record<string, { outcome: string; time: number }>>;
      const now = window.__dwFixture!.world.governance.votes as Record<string, Record<string, { outcome: string; time: number }>>;
      return Object.entries(now).flatMap(([hash, byNode]) => Object.entries(byNode).filter(([mn, v]) => JSON.stringify(was[hash]?.[mn]) !== JSON.stringify(v)).map(([, v]) => v.outcome));
    }, before);
    expect(cast.length).toBeGreaterThan(0);
    expect(cast.every((o) => o === "yes"), `cast ${cast.join(",")}`).toBe(true);
    const counts = await page.evaluate(() => ({ authorize: window.__dwFixture!.calls.filter((c) => c === "authorize").length, vote: window.__dwFixture!.calls.filter((c) => c === "governance_vote").length }));
    expect(counts).toEqual({ authorize: 1, vote: 1 });
  });

  // Create a proposal's "You pay" and Register's "Leaves this wallet" are the previewed debit (MG
  // D29), and their grants add a 10,000-duff margin the engine may spend when it picks the coins
  // again. Their step's line says what the PIN binds, "Total, up to" the grant's cap; the summary
  // names what it approves.
  for (const sheet of ["create", "reg"] as const)
    test(`${sheet === "create" ? "Create a proposal" : "Register"}: its PIN step's line is the grant's cap, and it is named by its title and what it approves`, async ({ page }) => {
      if (sheet === "create") await createReview(page);
      else await registerReview(page);
      await recordGrants(page);
      await page.getByTestId(sheet === "create" ? "create-pay" : "reg-register").tap();
      await pinStep(page, sheet);
      const line = (await page.getByTestId(`${sheet}-pin-line`).innerText()).trim();
      expect(line).toMatch(/^Total, up to \d[\d.,]* tDASH$/);
      const title = (await page.getByTestId(sheet === "create" ? "create-sheet" : "reg-sheet").locator(".sheet-title").textContent())!.trim();
      const said = await stepSays(page, sheet).then((s) => `${s.head} ${s.tail}`.trim());
      expect(said).toBe(sheet === "create" ? "Create this proposal desktop-translations" : "Set up this masternode 1.2.3.20:19999");
      await expect(page.getByTestId(`${sheet}-pin-step`)).toHaveAttribute("aria-label", `${title}, ${said}, ${line}`);
      expect(lineDuffs(line)).toBe(await capAsked(page, sheet));
    });

  test("Register: the sheet does not close while the PIN is checked", async ({ page }) => {
    await registerReview(page);
    await page.getByTestId("reg-register").tap();
    await pinStep(page, "reg");
    // The PIN's answer is held while it is checked: neither the close nor Escape nor Back leaves.
    const sheet = page.getByTestId("reg-sheet");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, "reg-pin", PIN);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "authorize").length)).toBe(1);
    const close = sheet.locator(".sheet-close");
    if (await close.isVisible()) await close.tap({ force: true });
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("reg-pin-back")).toBeDisabled();
    await settle(page);
    await expect(sheet).toBeVisible();
    await expect(page.getByTestId("reg-pin-step")).toBeVisible();
    await release.evaluate((f) => f());
    await expect(page.getByTestId("reg-done-body")).toBeVisible({ timeout: 15_000 });
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "mn_register").length)).toBe(1);
  });

  // Register's steps after its Review: a saved External registration's Prove, and Try again on one
  // handed off without peers. Each names the masternode and the debit its grant caps.
  test("Register ▸ Prove: its PIN step names the masternode and the debit its grant caps", async ({ page }) => {
    await openPhone(page, "reg-prepared", "light", "&unlock=pin-nobio");
    await fromMore(page, "masternodes");
    await page.getByTestId(`mn-op-continue-${OP_PREPARED}`).tap();
    await page.getByTestId("reg-signature").fill(EXTERNAL_SIGNATURE);
    await recordGrants(page);
    await page.getByTestId("reg-submit").tap();
    await pinStep(page, "reg");
    const said = await stepSays(page, "reg");
    expect(said.head).toBe("Set up this masternode");
    expect(said.tail).toMatch(/^\d+\.\d+\.\d+\.\d+:\d+$/);
    expect(lineDuffs(await page.getByTestId("reg-pin-line").innerText())).toBe(await capAsked(page, "reg"));
  });

  test("Register ▸ Not sent ▸ Try again: its PIN step names the masternode and the debit its grant caps", async ({ page }) => {
    await registerReview(page, "", "reg-not-sent");
    await page.getByTestId("reg-register").tap();
    await pinStep(page, "reg");
    await enterPin(page, "reg-pin", PIN);
    await expect(page.getByTestId("reg-not-sent")).toBeVisible({ timeout: 15_000 });
    await recordGrants(page);
    await page.getByTestId("reg-try-again").tap();
    await pinStep(page, "reg");
    const said = await stepSays(page, "reg");
    expect(said).toEqual({ head: "Set up this masternode", tail: "1.2.3.20:19999" });
    expect(lineDuffs(await page.getByTestId("reg-pin-line").innerText())).toBe(await capAsked(page, "reg"));
  });

  test("a shared masternode's Sign: its sheet does not close while the PIN is checked, and the PIN's grant signs", async ({ page }) => {
    await openPhone(page, "sh-participant-combined", "light", "&unlock=pin-nobio");
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-page-more").tap();
    await page.getByTestId("mn-page-more-shared").tap();
    await page.getByTestId("sh-in-progress").getByRole("button").first().tap();
    await expect(page.getByTestId("sh-session")).toBeVisible();
    await page.getByTestId("sh-sign").tap();
    const sheet = page.getByTestId("sh-sign-confirm");
    await expect(sheet).toBeVisible();
    await page.getByTestId("sh-sign-go").tap();
    await pinStep(page, "sh-sign-credential");
    // The PIN's answer is held: it is being checked.
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, "sh-sign-credential-pin", PIN);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "authorize").length)).toBe(1);
    const close = sheet.locator(".sheet-close");
    if (await close.isVisible()) await close.tap({ force: true });
    await page.keyboard.press("Escape");
    await settle(page);
    await expect(sheet).toBeVisible();
    await expect(page.getByTestId("sh-sign-credential-pin-step")).toBeVisible();
    await release.evaluate((f) => f());
    await expect(sheet).toBeHidden({ timeout: 15_000 });
    await expect(page.getByTestId("sh-row-sendSigned")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "mn_shared_sign").length)).toBe(1);
  });

  test("a masternode operation's sheet closes from its PIN step and sends nothing; Back leaves no refusal behind", async ({ page }) => {
    await openPhone(page, "mn-list", "light", "&unlock=pin-nobio");
    await fromMore(page, "masternodes");
    await page.getByTestId(`mn-row-${HOME}`).tap();
    await page.getByTestId("mn-change-keys").tap();
    const sheet = page.getByTestId("mn-change-keys-sheet");
    await sheet.waitFor();
    await page.getByTestId("mn-change-operator-keychain").tap();
    await page.getByTestId("mn-change-send").scrollIntoViewIfNeeded();
    await page.getByTestId("mn-change-send").tap();
    await pinStep(page, "mn-change");
    await enterPin(page, "mn-change-pin", "000000");
    await expect(page.getByTestId("mn-change-pin-status")).toHaveText(/^Wrong PIN/);
    await page.getByTestId("mn-change-pin-back").tap();
    await expect(page.getByTestId("mn-change-pin-step")).toHaveCount(0);
    await expect(page.getByTestId("mn-change-error")).toBeEmpty();
    await page.getByTestId("mn-change-send").tap();
    await pinStep(page, "mn-change");
    await sheet.locator(".sheet-close").tap();
    await expect(sheet).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c.startsWith("mn_update")).length)).toBe(0);
  });

  // Every sheet that opens a PIN step offers its close while the step waits, and holds it while a PIN
  // is checked. A sheet with its own close guard (Create a proposal, Register, a shared masternode's
  // Sign) is each tested; the others close through the sheet's own close, as the vote does.
  const calls = (page: Page, name: (c: string) => boolean) => page.evaluate((src) => window.__dwFixture!.calls.filter(new Function("c", `return (${src})(c)`) as (c: string) => boolean).length, name.toString());

  test("Create a proposal: its close works from the waiting PIN step and pays nothing", async ({ page }) => {
    await createReview(page);
    await page.getByTestId("create-pay").tap();
    await pinStep(page, "create");
    await page.getByTestId("create-sheet").locator(".sheet-close").tap();
    await expect(page.getByTestId("create-sheet")).toHaveCount(0);
    expect(await calls(page, (c) => c === "authorize" || c.startsWith("governance_create") || c.startsWith("governance_submit"))).toBe(0);
  });

  test("Create a proposal: the sheet does not close while the PIN is checked", async ({ page }) => {
    await createReview(page);
    await page.getByTestId("create-pay").tap();
    await pinStep(page, "create");
    const sheet = page.getByTestId("create-sheet");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, "create-pin", PIN);
    await expect.poll(() => calls(page, (c) => c === "authorize")).toBe(1);
    const close = sheet.locator(".sheet-close");
    if (await close.isVisible()) await close.tap({ force: true });
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("create-pin-back")).toBeDisabled();
    await settle(page);
    await expect(sheet).toBeVisible();
    await expect(page.getByTestId("create-pin-step")).toBeVisible();
    await release.evaluate((f) => f());
    await expect(page.getByTestId("create-pin-step")).toHaveCount(0, { timeout: 15_000 });
  });

  test("Register: its close from the waiting PIN step asks to discard, and Discard sends nothing", async ({ page }) => {
    await registerReview(page);
    await page.getByTestId("reg-register").tap();
    await pinStep(page, "reg");
    await page.getByTestId("reg-sheet").locator(".sheet-close").tap();
    await expect(page.getByTestId("reg-discard")).toBeVisible();
    await expect(page.getByTestId("reg-pin-step")).toHaveCount(0);
    await page.getByTestId("reg-discard-confirm").tap();
    await expect(page.getByTestId("reg-sheet")).toHaveCount(0);
    expect(await calls(page, (c) => c === "authorize" || c === "mn_register")).toBe(0);
  });

  test("a shared masternode's Sign: its close works from the waiting PIN step and signs nothing", async ({ page }) => {
    await openPhone(page, "sh-participant-combined", "light", "&unlock=pin-nobio");
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-page-more").tap();
    await page.getByTestId("mn-page-more-shared").tap();
    await page.getByTestId("sh-in-progress").getByRole("button").first().tap();
    await page.getByTestId("sh-sign").tap();
    const sheet = page.getByTestId("sh-sign-confirm");
    await page.getByTestId("sh-sign-go").tap();
    await pinStep(page, "sh-sign-credential");
    await sheet.locator(".sheet-close").tap();
    await expect(sheet).toHaveCount(0);
    expect(await calls(page, (c) => c === "authorize" || c === "mn_shared_sign")).toBe(0);
  });

  test("a vote: the sheet does not close while the PIN is checked", async ({ page }) => {
    await voteSheet(page, "");
    await page.getByTestId("vote-outcome-yes").tap();
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    const sheet = page.getByTestId("vote-sheet");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, "vote-pin", PIN);
    await expect.poll(() => calls(page, (c) => c === "authorize")).toBe(1);
    const close = sheet.locator(".sheet-close");
    if (await close.isVisible()) await close.tap({ force: true });
    await page.keyboard.press("Escape");
    await settle(page);
    await expect(page.getByTestId("vote-pin-step")).toBeVisible();
    await release.evaluate((f) => f());
    await expect(page.getByTestId("vote-result-title")).toBeVisible({ timeout: 15_000 });
  });

  test("a username vote: its close works from the waiting PIN step and votes nothing", async ({ page }) => {
    await openPhone(page, "names-vote-mixed", "light", "&unlock=pin-nobio");
    await fromMore(page, "masternodes");
    await page.getByTestId("masternodes-tabs-names").tap();
    await page.getByTestId("name-row-a11ce").tap();
    await page.getByTestId("name-vote").tap();
    await page.getByTestId("name-choice-abstain").tap();
    await page.getByTestId("name-vote-send").tap();
    await pinStep(page, "name-vote");
    await page.getByTestId("name-vote-sheet").locator(".sheet-close").tap();
    await expect(page.getByTestId("name-vote-sheet")).toHaveCount(0);
    expect(await calls(page, (c) => c === "authorize" || c.includes("vote"))).toBe(0);
  });

  // As a money sheet's: what the step named that changes while its PIN is checked sends nothing,
  // and the review it named comes back.
  test("a vote whose review changes while its PIN is checked votes nothing; the review comes back", async ({ page }) => {
    await voteSheet(page, "");
    await page.getByTestId("vote-outcome-yes").tap();
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, "vote-pin", PIN);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "authorize").length)).toBe(1);
    await page.getByTestId("vote-sheet").evaluate((s) => s.querySelector("[data-step-summary]")!.setAttribute("data-step-summary", "Vote No"));
    await release.evaluate((f) => f());
    await expect(page.getByTestId("vote-pin-step")).toHaveCount(0);
    await expect(page.getByTestId("vote-send")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "governance_vote").length)).toBe(0);
  });

  test("a wrong PIN says so in the step's reserved line; nothing moves", async ({ page }) => {
    await voteSheet(page, "");
    await page.getByTestId("vote-outcome-yes").tap();
    await page.getByTestId("vote-send").tap();
    await pinStep(page, "vote");
    const keys = await boxOf(page.getByTestId("vote-pin-keys"));
    const sheet = await boxOf(page.getByTestId("vote-sheet"));
    await enterPin(page, "vote-pin", "000000");
    await expect(page.getByTestId("vote-pin-status")).toHaveText("Wrong PIN");
    expect(await boxOf(page.getByTestId("vote-pin-keys"))).toEqual(keys);
    expect(await boxOf(page.getByTestId("vote-sheet"))).toEqual(sheet);
    await enterPin(page, "vote-pin", PIN);
    await expect(page.getByTestId("vote-result-title")).toBeVisible({ timeout: 15_000 });
  });
});

// Back from a PIN step finds the sheet as it was left: scrolled where it was, every part in its place.
// A small phone at large text, where each of these sheets scrolls.
// (A shared masternode's Sign is short: it does not scroll even on a 320×568 phone at text ×1.3.)
/** `from`: the row the sheet was opened from, which names what it acts on (a key change's masternode). */
/** `debit`: its PIN approves a debit, which its step names by the figure its grant caps. */
const KINDS: { name: string; sheet: string; pad: string; send: string; from?: string; debit?: true; open: (page: Page, extra: string) => Promise<void> }[] = [
  {
    name: "a vote",
    sheet: "vote-sheet",
    pad: "vote",
    send: "vote-send",
    open: async (page, extra) => {
      await voteSheet(page, extra);
      await page.getByTestId("vote-outcome-yes").tap();
    },
  },
  {
    name: "a username vote",
    sheet: "name-vote-sheet",
    pad: "name-vote",
    send: "name-vote-send",
    open: async (page, extra) => {
      await openPhone(page, "names-vote-mixed", "light", `&unlock=pin-nobio${extra}`);
      await fromMore(page, "masternodes");
      await page.getByTestId("masternodes-tabs-names").tap();
      await page.getByTestId("name-row-a11ce").tap();
      await page.getByTestId("name-vote").tap();
      await page.getByTestId("name-choice-abstain").tap();
    },
  },
  {
    name: "a key change",
    sheet: "mn-change-keys-sheet",
    debit: true,
    pad: "mn-change",
    send: "mn-change-send",
    from: `mn-row-${HOME}`,
    open: async (page, extra) => {
      await openPhone(page, "mn-list", "light", `&unlock=pin-nobio${extra}`);
      await fromMore(page, "masternodes");
      await page.getByTestId(`mn-row-${HOME}`).tap();
      await page.getByTestId("mn-change-keys").tap();
      await page.getByTestId("mn-change-operator-keychain").tap();
      await expect(page.getByTestId("mn-change-review-fee")).toBeVisible();
    },
  },
  { name: "Create a proposal", sheet: "create-sheet", pad: "create", send: "create-pay", debit: true, open: (page, extra) => createReview(page, extra) },
  { name: "Register", sheet: "reg-sheet", pad: "reg", send: "reg-register", debit: true, open: (page, extra) => registerReview(page, extra) },

];

for (const kind of KINDS)
  test(`${kind.name}: Back from its PIN step finds the sheet scrolled where it was, every part in place`, async ({ page }, info) => {
    test.skip(info.project.name !== "android-chromium", "one phone");
    await page.setViewportSize({ width: 360, height: 640 });
    await page.clock.setFixedTime(FIXTURE_NOW);
    await kind.open(page, "&safeTop=24&safeBottom=16&textScale=1.3");
    const sheet = page.getByTestId(kind.sheet);
    await sheet.waitFor();
    await settle(page);
    // Scrolled to its end: the sheet as the press finds it, noted at its click (a tap brings its
    // target into view and focuses it first, which may scroll).
    const look = (s: Element) => {
      const body = s.querySelector<HTMLElement>(":scope > .sheet-body")!;
      const parts = [...body.querySelectorAll<HTMLElement>("[data-testid]")].filter((e) => e.getClientRects().length > 0);
      return {
        scroll: Math.round(body.scrollTop),
        // A sheet never scrolls sideways.
        across: body.scrollWidth - body.clientWidth,
        boxes: Object.fromEntries(parts.map((e) => [e.dataset.testid, ((r) => [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)])(e.getBoundingClientRect())])),
      };
    };
    await sheet.evaluate((s, look) => {
      const body = s.querySelector<HTMLElement>(":scope > .sheet-body")!;
      body.scrollTop = body.scrollHeight;
      const at = new Function(`return (${look})`)() as (s: Element) => unknown;
      document.addEventListener("click", () => void ((window as unknown as { __was: unknown }).__was = at(s)), { capture: true, once: true });
    }, look.toString());
    await page.getByTestId(kind.send).tap();
    const was = (await page.evaluate(() => (window as unknown as { __was: ReturnType<typeof look> }).__was))!;
    expect(was.scroll, "the sheet is scrolled").toBeGreaterThan(0);
    expect(was.across, "nothing wider than the sheet").toBeLessThanOrEqual(0);
    await pinStep(page, kind.pad);
    // Every frame as drawn (read just after it is painted): from the first without the step, the body
    // is where it was, never at its top or part way.
    await sheet.evaluate((s, look) => {
      const at = new Function(`return (${look})`)() as (s: Element) => unknown;
      const w = window as unknown as { __drawn: { step: boolean; look: unknown }[]; __drawing: boolean };
      w.__drawn = [];
      w.__drawing = true;
      const frame = () => {
        if (!w.__drawing) return;
        setTimeout(() => w.__drawn.push({ step: "pinStep" in (s as HTMLElement).dataset, look: at(s) }), 0);
        requestAnimationFrame(frame);
      };
      requestAnimationFrame(frame);
    }, look.toString());
    await page.getByTestId(`${kind.pad}-pin-back`).tap();
    await expect(page.getByTestId(`${kind.pad}-pin-step`)).toHaveCount(0);
    await settle(page);
    const drawn = await page.evaluate(() => {
      const w = window as unknown as { __drawn: { step: boolean; look: ReturnType<typeof look> }[]; __drawing: boolean };
      w.__drawing = false;
      return w.__drawn;
    });
    const after = drawn.filter((d) => !d.step);
    expect(after.length, "frames drawn after the step").toBeGreaterThan(0);
    for (const [i, d] of after.entries()) expect(d.look, `frame ${i + 1} after the step`).toEqual(was);
    expect(await sheet.evaluate(look)).toEqual(was);
  });

// A masternode step open while the window changes size reports no error (a ResizeObserver loop).
for (const kind of KINDS)
  test(`${kind.name}: a window resized with its PIN step open reports no error`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.addInitScript(() => {
      const w = window as unknown as { __errors: string[] };
      w.__errors = [];
      addEventListener("error", (e) => w.__errors.push(e.message));
    });
    const size = page.viewportSize()!;
    const errors = async (phase: string) => {
      await page.waitForTimeout(400);
      await settle(page);
      expect(await page.evaluate(() => (window as unknown as { __errors: string[] }).__errors), phase).toEqual([]);
    };
    await kind.open(page, "");
    await errors("the review");
    await page.getByTestId(kind.send).tap();
    await pinStep(page, kind.pad);
    await errors("the step open");
    await page.setViewportSize({ width: size.width, height: size.height - 60 });
    await errors("the window shorter");
    await page.setViewportSize(size);
    await errors("back to its height");
    await page.setViewportSize({ width: size.width + 30, height: size.height });
    await errors("wider");
  });

// Every masternode PIN step keeps what its press named: a click elsewhere in its sheet (its title)
// while the step shows, and its PIN's check held meanwhile, leave its summary as it was.
for (const kind of KINDS)
  test(`${kind.name}: a click elsewhere while its PIN step shows and its check is held leaves the step's summary`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "one phone");
    await page.clock.setFixedTime(FIXTURE_NOW);
    await kind.open(page, "");
    await page.getByTestId(kind.send).tap();
    await pinStep(page, kind.pad);
    const said = await stepSays(page, kind.pad);
    expect(said.head).not.toBe("");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, `${kind.pad}-pin`, PIN);
    await page.getByTestId(kind.sheet).locator(".sheet-title").click();
    expect(await stepSays(page, kind.pad)).toEqual(said);
    await release.evaluate((f) => f());
    await expect(page.getByTestId(`${kind.pad}-pin-step`)).toHaveCount(0, { timeout: 15_000 });
  });

// Every masternode PIN step says what it approves: its summary, whose figure and name are the sheet's
// own, as the sheet showed them just before the press that asked (its words, or a field it holds).
for (const kind of KINDS)
  test(`${kind.name}: its PIN step says what it approves, in the sheet's own words and figures`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await kind.open(page, "");
    const sheet = page.getByTestId(kind.sheet);
    // The sheet's words and fields, and the row it was opened from (a key change acts on the masternode
    // that row names).
    const shown = await sheet.evaluate((s, from) => {
      const fields = [...s.querySelectorAll<HTMLInputElement>("input, textarea")].map((f) => f.value);
      const row = from ? (document.querySelector(`[data-testid="${from}"]`)?.textContent ?? "") : "";
      return `${(s as HTMLElement).innerText} ${fields.join(" ")} ${row}`.replace(/\s+/g, " ");
    }, kind.from);
    await recordGrants(page);
    await page.getByTestId(kind.send).tap();
    await pinStep(page, kind.pad);
    await expect(page.getByTestId(`${kind.pad}-pin-summary`)).toBeVisible();
    const said = await stepSays(page, kind.pad);
    expect(said.head).not.toBe("");
    const flat = (x: string) => x.replace(/\s+/g, " ").trim();
    const figure = /\d[\d\s.,]*\s?(?:[mμ]?t?DASH|t?duffs)/u.exec(said.head)?.[0];
    // A debit's step says what its PIN approves on its line: the grant's cap, which may add a margin
    // to what the sheet previews. A figure in the summary is the sheet's own.
    if (figure) expect(shown, `the figure ${figure} as the sheet showed it`).toContain(flat(figure));
    if (kind.debit) expect(lineDuffs(await page.getByTestId(`${kind.pad}-pin-line`).innerText()), "the line is the grant's cap").toBe(await capAsked(page, kind.pad));
    const object = said.tail.replace(/^(to|on) /, "");
    if (object) expect(shown.replace(/\s+/g, ""), `"${object}" as the sheet showed it`).toContain(object.replace(/\s+/g, ""));
    if (kind.name === "a vote") expect(said.head).toBe("Vote Yes");
  });
