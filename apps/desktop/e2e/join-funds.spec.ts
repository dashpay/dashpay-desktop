import { expect, test, type Page } from "@playwright/test";
import { LANGUAGES } from "../src/i18n";
import { seriousAxeViolations } from "./axe";
import { andRead, IDENTITY_ONLY_CREDITS, mixedJoin, mixedWait, lockFinishesAndIsFound, passFailed, payFrom, recordFirstButton, setDash, setPlatform, setShielded, setSyncing, shieldAsksForFinish, shieldedPassEnds, shieldedStatusRead, shieldForUsername, stepPlaces, WAITING_SAYS, WAITING_SHIELDED, whileQuotesAreRead } from "./dashpay";
import { armed, fixtureUrl, fontsReady, trackPageErrors } from "./helpers";
import { overflow } from "./pseudo";

// Joining DashPay without the Dash for it: the Join page says what to add and leads to Receive, no
// step suggests funds the wallet lacks, and Dash that arrives turns the page into the usual one.

const NO_SHIELDED = { balance: "0", notes: undefined };

async function open(page: Page, scenario: string, extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light", extra));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
  await fontsReady(page);
  return errors;
}

const shortfall = (page: Page) => page.getByTestId("join-shortfall");
const create = (page: Page) => page.getByTestId("join-create");
const receive = (page: Page) => page.getByTestId("join-receive");

/** Where the page's controls are. */
const places = (page: Page) =>
  page.evaluate(() =>
    [".join-intro", ".join-actions > :first-child", '[data-testid="join-invitation"]', '[data-testid="join-faq"]', '[data-testid="join-readiness"]'].map((s) => {
      const r = document.querySelector(s)!.getBoundingClientRect();
      return [s, r.x, r.y, r.width, r.height];
    }),
  );

test("with no Dash the page says what to add, and its button opens Receive", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await expect(shortfall(page)).toHaveText("Add about 0.031 tDASH to create a username.");
  await expect(create(page)).toHaveCount(0);
  await expect(page.getByTestId("join-shielded-readiness")).toHaveCount(0);
  await expect(page.getByTestId("join-invitation")).toBeEnabled();
  await page.getByTestId("join-advanced").click();
  await expect(page.getByTestId("join-identity-only")).toBeDisabled();
  expect(await seriousAxeViolations(page)).toEqual([]);
  await expect(receive(page)).toHaveText("Receive Dash");
  await receive(page).click();
  await expect(page.getByTestId("page-receive")).toBeVisible();
  expect(errors).toEqual([]);
});

test("with some Dash it says how much more", async ({ page }) => {
  await open(page, "empty-activity");
  await setDash(page, 1_500_000);
  await expect(shortfall(page)).toHaveText("Add about 0.016 tDASH more to create a username.");
  await expect(receive(page)).toBeVisible();
});

test("Dash that arrives turns the page into the usual one, and nothing moves", async ({ page }) => {
  await open(page, "empty-activity");
  await expect(shortfall(page)).toBeVisible();
  const before = await places(page);
  await receive(page).focus();
  await setDash(page, 3_100_000, "confirming");
  await expect(shortfall(page)).toHaveText("Your Dash is arriving. You can create a username once it confirms.");
  // Nothing to add any more: Create username waits, keeps the focus, and takes no press.
  await expect(receive(page)).toHaveCount(0);
  await expect(create(page)).toBeDisabled();
  await expect(create(page)).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("registration-pay-with")).toHaveCount(0);
  expect(await places(page)).toEqual(before);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await setDash(page, 3_100_000);
  await expect(create(page)).toBeEnabled();
  await expect(create(page)).toBeFocused();
  await expect(shortfall(page)).toHaveCount(0);
  await expect(page.getByText("Your Dash is arriving.")).toBeHidden();
  expect(await places(page)).toEqual(before);
  await create(page).click();
  // What the page asked for pays the next step's price, or shields the tip's amount.
  await expect(page.getByTestId("privacy-tip")).toContainText("0.03 tDASH");
  await expect(page.getByTestId("registration-source-total")).toHaveText("0.0300226 tDASH");
});

for (const [width, height] of [[1280, 820], [920, 600]] as const)
  test(`on mainnet, the payment step waits while the wallet syncs, then asks for Dash; nothing moves in any language (${width}x${height})`, async ({ page }) => {
    test.setTimeout(150_000);
    await page.setViewportSize({ width, height });
    const errors = await open(page, "empty-activity", "&network=mainnet");
    await setSyncing(page, true);
    await expect(page.getByTestId("join-waiting")).toBeVisible();
    await page.getByTestId("join-create").click();
    await page.getByTestId("registration-name-field").fill("sunny");
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await setSyncing(page, false);
    await page.getByTestId("registration-next").click();
    const line = page.getByTestId("registration-no-funds");
    const receiveDash = page.getByTestId("registration-receive");
    const next = page.getByTestId("registration-next");
    await expect(receiveDash).toBeEnabled();
    for (const { tag } of LANGUAGES) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), tag);
      await setSyncing(page, true);
      await expect(next).toBeDisabled();
      await expect(receiveDash).toHaveCount(0);
      await fontsReady(page);
      expect(await overflow(page), `${tag} syncing`).toEqual([]);
      const syncing = await stepPlaces(page);
      if (tag === "en") {
        await expect(line).toHaveText("You can create a username once the wallet has synced.");
        await next.focus();
        await page.keyboard.press("Enter");
        await expect(page.getByTestId("page-receive")).toHaveCount(0);
      }
      await setSyncing(page, false);
      await expect(receiveDash).toBeEnabled();
      await fontsReady(page);
      expect(await overflow(page), `${tag} synced`).toEqual([]);
      expect(await stepPlaces(page), tag).toEqual(syncing);
      if (tag === "en") {
        await expect(line).toHaveText("Add about 0.031 DASH to create a username.");
        await expect(receiveDash).toBeFocused();
      }
    }
    await receiveDash.click();
    await expect(page.getByTestId("page-receive")).toBeVisible();
    expect(errors).toEqual([]);
  });

test("a move into Shielded that waits for the user's Finish is said, and its button leads to that Finish", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await expect(shortfall(page)).toBeVisible();
  const before = await places(page);
  await shieldAsksForFinish(page);
  await expect(shortfall(page)).toHaveText("Finish your move to Shielded. You can pay with it a few hours later.");
  expect(await places(page)).toEqual(before);
  for (const id of ["join-create", "join-receive"]) await expect(page.getByTestId(id)).toHaveCount(0);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("join-finish").click();
  await expect(page.getByTestId("balance-info-sheet").getByTestId("pending-finish")).toBeVisible();
  // Closed, it stays closed: also when Home is opened again.
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("sidebar-home").click();
  await expect(page.getByTestId("hero-amount")).toBeVisible();
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the payment step says the same of a move that turns out to wait for Finish", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await setDash(page, 3_100_000);
  await create(page).click();
  await expect(page.getByTestId("privacy-tip")).toBeVisible();
  await setDash(page, 0);
  await shieldAsksForFinish(page);
  await expect(page.getByTestId("privacy-tip")).toContainText("Finish your move to Shielded. You can pay with it a few hours later.");
  for (const id of ["privacy-shield-first", "privacy-without", "registration-next", "registration-receive"]) await expect(page.getByTestId(id)).toHaveCount(0);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("privacy-finish").click();
  await expect(page.getByTestId("balance-info-sheet").getByTestId("pending-finish")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Confirm says to finish the move too, once the Shielded balance that was to pay is gone", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await create(page).click();
  await payFrom(page, "shielded");
  await page.getByTestId("registration-name-field").fill("satoshi42");
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await setShielded(page, NO_SHIELDED);
  const why = page.getByTestId("registration-shielded-block");
  await expect(why).toHaveText("Not enough here. You need at least 0.03 tDASH.");
  await shieldAsksForFinish(page);
  await expect(why).toHaveText("Finish your move to Shielded. You can pay with it a few hours later.");
  await expect(page.getByTestId("registration-pay")).toBeDisabled();
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("the Dash wallet as the only way to pay is selected, and Continue goes on with it", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.settings.ui = { ...f.world.settings.ui, experimentalOverrides: { [f.world.launch.network.dirName]: { shieldedRegistration: false, platformRegistration: false } } };
    f.emit({ kind: "eventsOverflowed" } as never);
  });
  await create(page).click();
  await expect(page.getByTestId("registration-pay-with").getByRole("radio")).toHaveCount(1);
  await expect(page.getByTestId("pay-with-core").getByRole("radio")).toBeChecked();
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
  expect(errors).toEqual([]);
});

test("the payment step never suggests shielding Dash the wallet lacks", async ({ page }) => {
  await open(page, "empty-activity");
  await setDash(page, 3_100_000);
  await create(page).click();
  await expect(page.getByTestId("privacy-shield-first")).toBeEnabled();
  await setDash(page, 0);
  await expect(page.getByTestId("registration-no-funds")).toHaveText("Add about 0.031 tDASH to create a username.");
  await expect(page.getByTestId("registration-pay-with").getByRole("heading")).toHaveText("Pay for your username");
  for (const id of ["privacy-tip", "privacy-shield-first", "privacy-without", "registration-next", "registration-source-cost"]) await expect(page.getByTestId(id)).toHaveCount(0);
  await expect(page.getByTestId("registration-cancel")).toBeVisible();
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("registration-receive").click();
  await expect(page.getByTestId("page-receive")).toBeVisible();
});

test("a Platform balance that covers an identity but not a username still creates the identity", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await page.getByTestId("join-advanced").click();
  const identity = page.getByTestId("join-identity-only");
  await expect(identity).toBeDisabled();
  await setPlatform(page, IDENTITY_ONLY_CREDITS);
  await expect(identity).toBeEnabled();
  await expect(shortfall(page)).toHaveText("Add about 0.031 tDASH to create a username.");
  await expect(receive(page)).toBeVisible();
  await identity.click();
  const step = page.getByTestId("registration-pay-with");
  await expect(step).toContainText("Pay for your identity");
  await expect(page.getByTestId("pay-with-core")).toHaveCount(0);
  await expect(page.getByTestId("registration-source-total")).toHaveText("0.004817 tDASH");
  await pickPlatform(page);
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-confirm")).toContainText("Confirm identity creation");
  await armed(page.getByTestId("registration-pay"));
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("while the prices are read again, the page and the payment step keep what they say, and the focus", async ({ page }) => {
  await open(page, "empty-activity");
  await page.getByTestId("join-advanced").click();
  await expect(page.getByTestId("join-identity-only")).toBeDisabled();
  await receive(page).focus();
  await whileQuotesAreRead(page, async () => {
    await expect(receive(page)).toBeFocused();
    await expect(create(page)).toHaveCount(0);
    await expect(shortfall(page)).toBeVisible();
    await expect(page.getByTestId("join-identity-only")).toBeDisabled();
  });
  await setDash(page, 3_100_000);
  await create(page).click();
  await expect(page.getByTestId("privacy-shield-first")).toBeVisible();
  await setDash(page, 0);
  await page.getByTestId("registration-receive").focus();
  await whileQuotesAreRead(page, () => expect(page.getByTestId("registration-receive")).toBeFocused());
});

for (const why of ["held", "scanning"] as const) {
  test(`A, Shielded funds ${why}: the step says so, with Platform behind Advanced and its payment called public`, async ({ page }) => {
    await open(page, "empty");
    await setShielded(page, WAITING_SHIELDED[why]);
    await expect(page.getByTestId("join-shielded-readiness")).toHaveAttribute("data-ready", "false");
    await create(page).click();
    await expect(page.getByTestId("privacy-tip")).toHaveAttribute("data-kind", "wait");
    await expect(page.getByTestId("privacy-tip")).toContainText(WAITING_SAYS[why]);
    await expect(page.getByTestId("pay-with-platform")).toHaveCount(0);
    await expect(page.getByTestId("privacy-shield-first")).toHaveCount(0);
    await page.getByTestId("privacy-advanced").click();
    await expect(page.getByTestId("pay-with-platform-note")).toHaveText("This payment will be public");
    await expect(page.getByTestId("pay-with-platform").getByRole("radio")).not.toBeChecked();
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test(`B, Shielded funds ${why} and nothing else: no Dash is asked for`, async ({ page }) => {
    await open(page, "empty-activity");
    await setShielded(page, WAITING_SHIELDED[why]);
    await expect(create(page)).toBeEnabled();
    await expect(shortfall(page)).toHaveCount(0);
    await create(page).click();
    await expect(page.getByTestId("privacy-tip")).toContainText(WAITING_SAYS[why]);
    await expect(page.getByTestId("registration-receive")).toHaveCount(0);
  });
}

test("C, Dash locked in the wallet: the page and the step say where it is, not to add more", async ({ page }) => {
  await open(page, "empty-activity");
  await setDash(page, 5_000_000, "locked");
  const says = "Your Dash can’t be used for this yet: 0.05 tDASH locked.";
  await expect(shortfall(page)).toHaveText(says);
  await expect(receive(page)).toHaveCount(0);
  await expect(create(page)).toBeDisabled();
  await setDash(page, 3_100_000);
  await create(page).click();
  await expect(page.getByTestId("privacy-shield-first")).toBeVisible();
  await setDash(page, 5_000_000, "locked");
  await expect(page.getByTestId("registration-no-funds")).toHaveText(says);
  await expect(page.getByTestId("registration-receive")).toHaveCount(0);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
});

test("the payment step while Dash arrives: Continue waits in the place of Receive Dash, with its focus", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await setDash(page, 3_100_000);
  await create(page).click();
  await setDash(page, 0);
  const receiveDash = page.getByTestId("registration-receive");
  await receiveDash.focus();
  const at = await receiveDash.boundingBox();
  await setDash(page, 3_100_000, "confirming");
  await expect(page.getByTestId("registration-no-funds")).toHaveText("Your Dash is arriving. You can create a username once it confirms.");
  const next = page.getByTestId("registration-next");
  await expect(receiveDash).toHaveCount(0);
  await expect(next).toBeDisabled();
  await expect(next).toBeFocused();
  expect(await next.boundingBox()).toEqual(at);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("registration-no-funds")).toBeVisible();
  await setDash(page, 3_100_000);
  await expect(page.getByTestId("privacy-shield-first")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("F, Platform does not answer: no Dash is asked for, and the step says which balance could not be read", async ({ page }) => {
  await page.goto(fixtureUrl("empty-activity", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.platform!.quoteFails = true;
    return window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" });
  });
  await expect(create(page)).toBeEnabled();
  await expect(shortfall(page)).toHaveCount(0);
  await create(page).click();
  await expect(page.getByTestId("pay-with-platform-reason")).toHaveText("Dash Platform did not answer. Try again.");
  await expect(page.getByTestId("pay-with-core-reason")).toBeVisible();
  await expect(page.getByTestId("registration-receive")).toHaveCount(0);
});

test("a Shielded balance that could not be read asks for no Dash, and is read again by itself, to pay with", async ({ page }) => {
  test.slow();
  await page.goto(fixtureUrl("dashpay-no-identity-mainnet", "light"));
  await page.getByTestId("toolbar").waitFor();
  await setDash(page, 0);
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.quoteFails = true;
    return window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" });
  });
  await expect(create(page)).toBeEnabled();
  await expect(shortfall(page)).toHaveCount(0);
  await expect(receive(page)).toHaveCount(0);
  await expect(page.getByTestId("join-shielded-readiness")).toHaveCount(0);
  await create(page).click();
  await expect(page.getByTestId("pay-with-shielded-reason")).toHaveText("Dash Platform did not answer. Try again.");
  await expect(page.getByTestId("pay-with-core-reason")).toBeVisible();
  await expect(page.getByTestId("registration-receive")).toHaveCount(0);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  expect(await seriousAxeViolations(page)).toEqual([]);
  // Nothing tells the page that Platform answers again.
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.quoteFails = false));
  await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked({ timeout: 40_000 });
  await expect(page.getByTestId("pay-with-shielded-balance")).toBeVisible();
  await expect(page.getByTestId("pay-with-shielded-reason")).toHaveCount(0);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
});

for (const [what, change, why] of [
  ["not answered for", { quoteFails: true }, "Dash Platform did not answer. Try again."],
  ["closed this session", { closed: "failed" }, "Shielded couldn't open"],
] as const)
  test(`a Shielded balance ${what} is named beside a Dash wallet that can pay, and nothing is picked`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-no-identity-mainnet", "light"));
    await page.getByTestId("toolbar").waitFor();
    await setShielded(page, change);
    await joinPage(page);
    await create(page).click();
    await expect(page.getByTestId("pay-with-shielded-reason")).toHaveText(why);
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await page.getByTestId("pay-with-core").getByRole("radio").check();
    await expect(page.getByTestId("registration-next")).toBeEnabled();
  });

test("a Shielded balance whose read hangs is waited for for seconds alone, then named with nothing picked", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-no-identity-mainnet", "light"));
  await page.getByTestId("toolbar").waitFor();
  await setShielded(page, { quoteHangs: true });
  await joinPage(page);
  await create(page).click();
  await expect(page.getByTestId("registration-pay-with")).toHaveAttribute("data-kind", "loading");
  await expect(page.getByTestId("pay-with-shielded-reason")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.getByTestId("pay-with-core").getByRole("radio").check();
  await expect(page.getByTestId("registration-next")).toBeEnabled();
});

test("Shielded spends turned off read as a balance this build does not offer: the Dash wallet alone", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-no-identity-mainnet", "light"));
  await page.getByTestId("toolbar").waitFor();
  await setShielded(page, { spendsAvailable: false });
  await joinPage(page);
  await create(page).click();
  await expect(page.getByTestId("pay-with-core")).toBeVisible();
  await expect(page.getByTestId("pay-with-shielded")).toHaveCount(0);
});

/** Platform, the only way to pay, is the user's pick; the pick moves nothing. */
async function pickPlatform(page: Page) {
  const radio = page.getByTestId("pay-with-platform").getByRole("radio");
  const next = page.getByTestId("registration-next");
  await expect(radio).toBeVisible();
  await expect(radio).not.toBeChecked();
  await expect(next).toBeDisabled();
  const at = await next.boundingBox();
  await radio.check();
  await expect(next).toBeEnabled();
  expect(await next.boundingBox()).toEqual(at);
}

const MOVING = "Your Dash is on its way to Shielded. You can pay with it a few hours after it arrives.";
const joinPage = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
const home = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));

test("Dash moving into Shielded is waited for until it is found there, and then pays", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await home(page);
  const move = await shieldForUsername(page, "applied", (id) => page.getByTestId(id).click());
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);
  const waits = async () => {
    await expect(create(page)).toBeEnabled();
    await expect(shortfall(page)).toHaveCount(0);
  };
  await joinPage(page);
  await waits();
  await create(page).click();
  await expect(page.getByTestId("privacy-tip")).toHaveText(new RegExp(MOVING));
  for (const id of ["registration-receive", "privacy-shield-first", "privacy-without"]) await expect(page.getByTestId(id)).toHaveCount(0);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("registration-cancel").click();
  await andRead(page, ["shielded_status"], move.finish);
  await waits();
  await create(page).click();
  await expect(page.getByTestId("privacy-tip")).toHaveText(new RegExp(MOVING));
  await shieldedPassEnds(page);
  await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
  expect(errors).toEqual([]);
});

test("beside an earlier move that will do by itself, the one that waits for Finish holds nothing up", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await home(page);
  const move = await shieldForUsername(page, "applied", (id) => page.getByTestId(id).click());
  await page.keyboard.press("Escape");
  await andRead(page, ["shielded_status"], move.finish);
  await page.getByTestId("shielded-unseen-action").click();
  await page.getByTestId("shielded-done").click();
  await passFailed(page);
  await andRead(page, ["shielded_status"], () => shieldAsksForFinish(page));
  // The second move has shown that it takes the user.
  await page.getByTestId("breakdown-shielded").click();
  await expect(page.getByTestId("pending-finish")).toBeVisible();
  await page.keyboard.press("Escape");
  await joinPage(page);
  await expect(create(page)).toBeEnabled();
  await expect(page.getByTestId("join-finish")).toHaveCount(0);
  await create(page).click();
  await expect(page.getByTestId("privacy-tip")).toHaveText(new RegExp(MOVING));
  await expect(page.getByTestId("privacy-finish")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a move into Shielded that Platform refuses is not waited for", async ({ page }) => {
  await open(page, "empty-activity");
  await home(page);
  const move = await shieldForUsername(page, "notApplied", (id) => page.getByTestId(id).click());
  await page.keyboard.press("Escape");
  await joinPage(page);
  await expect(create(page)).toBeEnabled();
  await move.finish();
  await expect(receive(page)).toBeVisible();
  await expect(shortfall(page)).toHaveText("Add about 0.029 tDASH more to create a username.");
});

for (const amount of ["0.02", "0.03"])
  test(`a move of ${amount} into Shielded falls short: Receive Dash stays while it runs, lands and is found`, async ({ page }) => {
    const errors = await open(page, "empty-activity");
    await home(page);
    const move = await shieldForUsername(page, "applied", (id) => page.getByTestId(id).click(), amount);
    await page.keyboard.press("Escape");
    await joinPage(page);
    await expect(receive(page)).toBeEnabled();
    const seen = await recordFirstButton(page);
    await andRead(page, ["shielded_status"], move.finish);
    await shieldedPassEnds(page);
    await shieldedStatusRead(page);
    await expect(receive(page)).toBeEnabled();
    await expect(shortfall(page)).toHaveText("Add about 0.029 tDASH more to create a username.");
    const buttons = await seen();
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toContain("Receive Dash");
    expect(errors).toEqual([]);
  });

test("a lock the wallet finishes by itself falls short: Receive Dash stays though its pass runs on after it is found", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await expect(receive(page)).toBeEnabled();
  const seen = await recordFirstButton(page);
  await lockFinishesAndIsFound(page, 2_000_000);
  await shieldedStatusRead(page);
  await expect(receive(page)).toBeEnabled();
  expect(await seen()).toEqual([expect.stringContaining("Receive Dash")]);
  expect(errors).toEqual([]);
});

test("while the coins are first read, the button is off and no line says to add Dash", async ({ page }) => {
  const errors = await open(page, "empty-activity", "&hold=utxos");
  const seen = await recordFirstButton(page);
  await andRead(page, ["registration_quote"], () => page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
  }));
  await expect(create(page)).toBeDisabled();
  await expect(shortfall(page)).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.release("utxos"));
  await expect(shortfall(page)).toHaveText("Add about 0.031 tDASH to create a username.");
  expect(await seen()).toEqual([expect.stringContaining("Receive Dash")]);
  expect(errors).toEqual([]);
});

test("Shielded falls short while the step is open: no public payment is selected for the user", async ({ page }) => {
  const errors = await open(page, "empty");
  await create(page).click();
  await expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded = { ...f.world.pending.shielded!, balance: "0", notes: undefined };
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  const platform = page.getByTestId("pay-with-platform").getByRole("radio");
  await expect(platform).toBeVisible();
  await expect(platform).not.toBeChecked();
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await platform.check();
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("G, slow first reads: the button takes a press only as what it stays", async ({ page }) => {
  await open(page, "empty-activity", "&hold=registration_quote");
  const seen = await recordFirstButton(page);
  await expect(create(page)).toBeDisabled();
  await page.waitForTimeout(300);
  await page.evaluate(() => window.__dwFixture!.release("registration_quote"));
  await expect(receive(page)).toBeEnabled();
  await page.waitForTimeout(300);
  expect(await seen()).toEqual([expect.stringMatching(/^Receive Dash @/)]);
});

test("Shielded funds that rest are waited for, with no Dash to shield or pay from", async ({ page }) => {
  await open(page, "empty-activity");
  await setShielded(page, { balance: "10000000000", notes: undefined, restingUntil: 1_900_000_000 });
  await expect(page.getByTestId("join-shielded-readiness-summary")).toHaveText("Your Shielded funds need a little longer before they can pay.");
  await create(page).click();
  await expect(page.getByTestId("privacy-tip")).toHaveAttribute("data-kind", "resting");
  await expect(page.getByTestId("privacy-shield-first")).toHaveCount(0);
  await expect(page.getByTestId("privacy-without")).toHaveCount(0);
});

test("a Platform balance that can pay keeps Create username, and is the source offered", async ({ page }) => {
  await open(page, "empty");
  await setShielded(page, NO_SHIELDED);
  await expect(page.getByTestId("join-shielded-readiness")).toHaveCount(0);
  await expect(shortfall(page)).toHaveCount(0);
  await create(page).click();
  await expect(page.getByTestId("pay-with-platform-note")).toHaveText("This payment will be public");
  await expect(page.getByTestId("privacy-shield-first")).toHaveCount(0);
  await expect(page.getByTestId("privacy-advanced")).toHaveCount(0);
  await pickPlatform(page);
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

for (const [width, height] of [[1280, 820], [920, 600]] as const)
  test(`the lines and the button fit in every language (${width}x${height})`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width, height });
    await open(page, "empty-activity");
    for (const { tag } of LANGUAGES) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), tag);
      const at: Record<string, unknown> = {};
      for (const [duffs, how] of [[0, "spendable"], [1_500_000, "spendable"], [3_100_000, "confirming"], [3_100_000, "spendable"]] as const) {
        await setDash(page, duffs, how);
        await expect(duffs === 3_100_000 ? create(page) : receive(page)).toBeVisible();
        await fontsReady(page);
        expect(await overflow(page), `${tag} ${duffs} ${how}`).toEqual([]);
        at[`${duffs} ${how}`] = await places(page);
      }
      await setDash(page, 5_000_000, "locked");
      await expect(create(page)).toBeDisabled();
      await fontsReady(page);
      expect(await overflow(page), `${tag} locked`).toEqual([]);
      at.locked = await places(page);
      for (const [state, where] of Object.entries(at)) expect(where, `${tag} ${state}`).toEqual(at["0 spendable"]);
    }
  });

for (const state of ["mixing", "plan failed", "unconfirmed"] as const)
  test(`Join waits for mixed Dash: ${state}`, async ({ page }) => {
    const errors = await open(page, "empty-activity");
    await mixedWait(page, state);
    expect(errors).toEqual([]);
  });

test("Join explains mixed funds and moves only available coins back for the username", async ({ page }) => {
  const errors = await open(page, "empty-activity");
  await mixedJoin(page, false);
  expect(errors).toEqual([]);
});
