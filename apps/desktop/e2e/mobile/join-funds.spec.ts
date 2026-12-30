import { expect, test, type Page } from "./base";
import { LANGUAGES } from "../../src/i18n";
import { andRead, IDENTITY_ONLY_CREDITS, mixedJoin, mixedWait, lockFinishesAndIsFound, recordFirstButton, setDash, setPlatform, setShielded, setSyncing, shieldAsksForFinish, shieldedPassEnds, shieldedStatusRead, shieldForUsername, stepPlaces, voteLeftOpen, WAITING_SAYS, WAITING_SHIELDED, whileQuotesAreRead } from "../dashpay";
import { fontsReady, trackPageErrors } from "../helpers";
import { horizontalOverflow, openPhone, settle, tab } from "./phone";

// Joining DashPay without the Dash for it, on a phone (e2e/join-funds.spec.ts).

async function open(page: Page, scenario = "empty-activity", extra = "", os: "ios" | "android" = "ios") {
  const errors = trackPageErrors(page);
  await openPhone(page, scenario, "light", extra, os);
  await tab(page, "contacts");
  await page.getByTestId("join-intro").waitFor();
  await settle(page);
  return errors;
}

const places = (page: Page) =>
  page.evaluate(() =>
    [".join-intro", ".join-actions > :first-child", '[data-testid="join-invitation"]', '[data-testid="join-faq"]'].map((s) => {
      const r = document.querySelector(s)!.getBoundingClientRect();
      return [s, r.x, r.y, r.width, r.height];
    }),
  );

test("with no Dash: what to add and Receive Dash; Dash that arrives moves nothing and the username is next", async ({ page }) => {
  const errors = await open(page);
  const line = page.getByTestId("join-shortfall");
  await expect(line).toContainText("to create a username.");
  await expect(line).toContainText("0.031");
  await expect(page.getByTestId("join-create")).toHaveCount(0);
  await expect(page.getByTestId("join-shielded-readiness")).toHaveCount(0);
  const before = await places(page);
  await setDash(page, 1_500_000);
  await expect(line).toContainText("0.016");
  expect(await places(page)).toEqual(before);
  await setDash(page, 3_100_000, "confirming");
  await expect(line).toHaveText("Your Dash is arriving. You can create a username once it confirms.");
  await expect(page.getByTestId("join-receive")).toHaveCount(0);
  await expect(page.getByTestId("join-create")).toBeDisabled();
  expect(await places(page)).toEqual(before);
  await setDash(page, 3_100_000);
  await expect(page.getByTestId("join-create")).toBeEnabled();
  expect(await places(page)).toEqual(before);
  await page.getByTestId("join-create").tap();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a move into Shielded that waits for the user's Finish is said, in the room there was, and its button leads to that Finish", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByTestId("join-shortfall")).toBeVisible();
  const before = await places(page);
  await shieldAsksForFinish(page);
  await expect(page.getByTestId("join-shortfall")).toHaveText("Finish your move to Shielded. You can pay with it a few hours later.");
  expect((await places(page)).slice(0, 3)).toEqual(before.slice(0, 3));
  await expect(page.getByTestId("join-create")).toHaveCount(0);
  await page.getByTestId("join-finish").tap();
  await expect(page.getByTestId("balance-info-sheet").getByTestId("pending-finish")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a vote Platform left open for good has ended, on a phone's Home too", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-contest-pending");
  await voteLeftOpen(page);
  await expect(page.getByText("Voting has ended without a result.", { exact: true }).first()).toBeVisible();
  for (const wrong of ["Invalid Date", "are deciding"]) await expect(page.getByText(wrong)).toHaveCount(0);
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Confirm says to finish the move too, once the Shielded balance that was to pay is gone", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-no-identity");
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("satoshi42");
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await setShielded(page, { balance: "0", notes: undefined });
  await shieldAsksForFinish(page);
  await expect(page.getByTestId("registration-shielded-block")).toHaveText("Finish your move to Shielded. You can pay with it a few hours later.");
  await expect(page.getByTestId("registration-pay")).toBeDisabled();
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("a username nothing in Shielded can pay for shows no total, and why with room round it", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-no-identity");
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("satoshi42");
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-fee")).toBeVisible();
  await setShielded(page, { active: false });
  const why = page.getByTestId("registration-shielded-block");
  await expect(why).toBeVisible();
  await expect(page.getByTestId("registration-cost").getByText(/tDASH/)).toHaveCount(0);
  await expect(page.getByTestId("registration-pay")).toBeDisabled();
  const room = await why.evaluate((el) => {
    const card = el.closest('[data-testid="registration-cost"]')!.getBoundingClientRect();
    const line = el.getBoundingClientRect();
    return [Math.round(line.top - card.top), Math.round(card.bottom - line.bottom)];
  });
  expect(room[1]).toBeGreaterThanOrEqual(12);
  expect(Math.abs(room[0] - room[1])).toBeLessThanOrEqual(8);
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("the DashPay tab tapped before the wallet is known to have no username ends on Join DashPay", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "empty-activity", "light", "&hold=dashpay_status");
  await page.getByTestId("tab-contacts").tap();
  await expect(page.getByTestId("contacts-starting")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("join-intro")).toBeVisible();
  await expect(page.getByTestId("tab-contacts")).toHaveAttribute("aria-current", "page");
  // A tab's own page: no way back to the Contacts it stood in for.
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_contacts").length)).toBe(0);
  await expect(page.getByTestId("page-contacts")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the DashPay tab tapped as early by someone with a username stays on Contacts", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&hold=dashpay_status");
  await page.getByTestId("tab-contacts").tap();
  await expect(page.getByTestId("contacts-starting")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("contact-row").first()).toBeVisible();
});

for (const [what, change, why] of [
  ["not answered for", { quoteFails: true }, "Dash Platform did not answer. Try again."],
  ["closed this session", { closed: "failed" }, "Shielded couldn't open"],
] as const)
  test(`with a Shielded balance ${what}, a phone asks before the Dash wallet pays publicly`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page, "dashpay-no-identity-mainnet");
    await setShielded(page, change);
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await expect(page.getByTestId("pay-with-shielded-reason")).toHaveText(why);
    await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("pay-with-core").tap();
    await page.getByTestId("registration-next").tap();
    await expect(page.getByTestId("registration-name-field")).toBeVisible();
    expect(errors).toEqual([]);
  });

/** Platform's own event: what was read before is kept while it is read again, unlike `setShielded`'s. */
const readAgain = (page: Page, quoteFails: boolean) =>
  page.evaluate(async (fails) => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.quoteFails = fails;
    const asked = () => f.calls.filter((c) => c === "registration_quote").length;
    const before = asked();
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
    while (asked() === before) await new Promise(requestAnimationFrame);
    await new Promise((done) => setTimeout(done, 300));
  }, quoteFails);

test("a phone that asked keeps asking once Shielded is read again, and after an earlier answer that it could not pay", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity-mainnet");
  await setShielded(page, { balance: "0", notes: ["0"] });
  await tab(page, "contacts");
  await expect(page.getByTestId("join-create")).toBeEnabled();
  await settle(page);
  await readAgain(page, true);
  await page.getByTestId("join-create").tap();
  const without = page.getByTestId("privacy-without");
  await expect(without).toBeEnabled();
  await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
  await readAgain(page, false);
  await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
  expect(await horizontalOverflow(page)).toEqual([]);
  await without.tap();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

test("a new read of Shielded that hangs keeps a phone waiting for seconds alone, and then it asks", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity");
  await setShielded(page, { balance: "0", notes: ["0"] });
  await tab(page, "contacts");
  await expect(page.getByTestId("join-create")).toBeEnabled();
  await settle(page);
  await whileQuotesAreRead(page, async () => {
    await page.getByTestId("join-create").tap();
    await expect(page.getByTestId("registration-pay-with")).toHaveAttribute("data-kind", "auto");
    await expect(page.getByTestId("privacy-without")).toBeEnabled({ timeout: 15_000 });
    await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
  });
  await page.getByTestId("privacy-without").tap();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

test("a first read of Shielded that hangs keeps a phone waiting for seconds alone, and then it asks", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity-mainnet");
  await setShielded(page, { quoteHangs: true });
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await expect(page.getByTestId("registration-pay-with")).toHaveAttribute("data-kind", "auto");
  await expect(page.getByTestId("pay-with-shielded-reason")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.getByTestId("pay-with-core").tap();
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

test("with the name typed while the wallet synced, a read of Shielded that hangs is waited for for seconds alone too", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity-mainnet");
  await setShielded(page, { quoteHangs: true });
  await setSyncing(page, true);
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("alice-77");
  await setSyncing(page, false);
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-pay-with")).toHaveAttribute("data-kind", "loading");
  await expect(page.getByTestId("pay-with-shielded-reason")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.getByTestId("pay-with-core").tap();
  await expect(page.getByTestId("registration-next")).toBeEnabled();
});

test("an earlier answer that Shielded can pay never turns into a public payment, nor any payment while its quote fails", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity-mainnet");
  await tab(page, "contacts");
  await expect(page.getByTestId("join-shielded-readiness")).toHaveAttribute("data-ready", "true");
  await readAgain(page, true);
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("alice-77");
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-source")).toContainText("Shielded");
  await expect(page.getByTestId("registration-quote-failed")).toBeVisible();
  await expect(page.getByTestId("registration-pay")).toBeDisabled();
  await readAgain(page, false);
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await expect(page.getByTestId("registration-source")).toContainText("Shielded");
});

test("with Shielded spends turned off, a phone goes on with the Dash wallet: there is nothing to choose", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity-mainnet");
  await setShielded(page, { spendsAvailable: false });
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

for (const [width, height] of [[390, 844], [320, 568]] as const)
  test(`on mainnet, the payment step waits while the wallet syncs, then asks for Dash; nothing moves in any language (${width}x${height})`, async ({ page }) => {
    test.setTimeout(150_000);
    await page.setViewportSize({ width, height });
    const errors = await open(page, "empty-activity", "&network=mainnet");
    await setSyncing(page, true);
    await expect(page.getByTestId("join-waiting")).toBeVisible();
    await page.getByTestId("join-create").tap();
    await page.getByTestId("registration-name-field").fill("sunny");
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await setSyncing(page, false);
    await page.getByTestId("registration-next").tap();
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
      expect(await horizontalOverflow(page), `${tag} syncing`).toEqual([]);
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
      expect(await horizontalOverflow(page), `${tag} synced`).toEqual([]);
      expect(await stepPlaces(page), tag).toEqual(syncing);
      if (tag === "en") {
        await expect(line).toHaveText("Add about 0.031 DASH to create a username.");
        await expect(receiveDash).toBeFocused();
      }
    }
    await receiveDash.tap();
    await expect(page.getByTestId("page-receive")).toBeVisible();
    expect(errors).toEqual([]);
  });

test("Receive Dash opens Receive", async ({ page }) => {
  await open(page);
  await page.getByTestId("join-receive").tap();
  await expect(page.getByTestId("page-receive")).toBeVisible();
});

/** Platform, the only way to pay, is the user's pick; the pick moves nothing. */
async function pickPlatform(page: Page) {
  const row = page.getByTestId("pay-with-platform");
  const next = page.getByTestId("registration-next");
  await expect(row.getByRole("radio")).not.toBeChecked();
  await expect(next).toBeDisabled();
  const at = await next.boundingBox();
  await row.tap();
  await expect(row.getByRole("radio")).toBeChecked();
  await expect(next).toBeEnabled();
  expect(await next.boundingBox()).toEqual(at);
}

test("a Platform balance that alone can pay is offered with its note, never chosen by itself", async ({ page }) => {
  await open(page, "empty");
  await setShielded(page, { balance: "0", notes: undefined });
  await page.getByTestId("join-create").tap();
  await expect(page.getByTestId("pay-with-platform-note")).toHaveText("This payment will be public");
  await expect(page.getByTestId("pay-with-platform-note")).toBeInViewport({ ratio: 1 });
  await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
  await pickPlatform(page);
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

for (const why of ["held", "scanning"] as const) {
  test(`A, Shielded funds ${why}: the phone waits and says so, with Platform behind Advanced`, async ({ page }) => {
    await open(page, "empty");
    await setShielded(page, WAITING_SHIELDED[why]);
    await expect(page.getByTestId("join-shielded-readiness")).toBeVisible();
    await page.getByTestId("join-create").tap();
    await expect(page.getByTestId("privacy-tip")).toContainText(WAITING_SAYS[why]);
    await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
    await expect(page.getByTestId("pay-with-platform")).toHaveCount(0);
    await page.getByTestId("privacy-advanced").tap();
    await expect(page.getByTestId("pay-with-platform-note")).toBeInViewport({ ratio: 1 });
    expect(await horizontalOverflow(page)).toEqual([]);
  });

  test(`B, Shielded funds ${why} and nothing else: no Dash is asked for`, async ({ page }) => {
    await open(page);
    await setShielded(page, WAITING_SHIELDED[why]);
    await expect(page.getByTestId("join-create")).toBeEnabled();
    await expect(page.getByTestId("join-shortfall")).toHaveCount(0);
    await page.getByTestId("join-create").tap();
    await expect(page.getByTestId("privacy-tip")).toContainText(WAITING_SAYS[why]);
  });
}

const joinTab = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));

test("Dash moving into Shielded is waited for until it is found there, and then pays", async ({ page }) => {
  await openPhone(page, "empty-activity");
  const move = await shieldForUsername(page, "applied", (id) => page.getByTestId(id).tap());
  await joinTab(page);
  await expect(page.getByTestId("join-create")).toBeEnabled();
  await expect(page.getByTestId("join-shortfall")).toHaveCount(0);
  await andRead(page, ["shielded_status"], move.finish);
  await page.getByTestId("join-create").tap();
  await expect(page.getByTestId("privacy-tip")).toContainText("Your Dash is on its way to Shielded.");
  await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
  expect(await horizontalOverflow(page)).toEqual([]);
  await shieldedPassEnds(page);
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
});

test("a move into Shielded that Platform refuses is not waited for", async ({ page }) => {
  await openPhone(page, "empty-activity");
  const move = await shieldForUsername(page, "notApplied", (id) => page.getByTestId(id).tap());
  await joinTab(page);
  await expect(page.getByTestId("join-create")).toBeEnabled();
  await move.finish();
  await expect(page.getByTestId("join-receive")).toBeVisible();
});

test("a move into Shielded that falls short: Receive Dash stays while it runs, lands and is found", async ({ page }) => {
  await openPhone(page, "empty-activity");
  const move = await shieldForUsername(page, "applied", (id) => page.getByTestId(id).tap(), "0.02");
  await joinTab(page);
  await expect(page.getByTestId("join-receive")).toBeEnabled();
  const seen = await recordFirstButton(page);
  await andRead(page, ["shielded_status"], move.finish);
  await shieldedPassEnds(page);
  await shieldedStatusRead(page);
  await expect(page.getByTestId("join-receive")).toBeEnabled();
  const buttons = await seen();
  expect(buttons).toHaveLength(1);
  expect(buttons[0]).toContain("Receive Dash");
});

test("a lock the wallet finishes by itself falls short: Receive Dash stays though its pass runs on after it is found", async ({ page }) => {
  await open(page);
  await expect(page.getByTestId("join-receive")).toBeEnabled();
  const seen = await recordFirstButton(page);
  await lockFinishesAndIsFound(page, 2_000_000);
  await shieldedStatusRead(page);
  await expect(page.getByTestId("join-receive")).toBeEnabled();
  expect(await seen()).toEqual([expect.stringContaining("Receive Dash")]);
});

test("while the prices are read again, Receive Dash and the focus stay", async ({ page }) => {
  await open(page);
  await page.getByTestId("join-receive").focus();
  await whileQuotesAreRead(page, async () => {
    await expect(page.getByTestId("join-receive")).toBeFocused();
    await expect(page.getByTestId("join-shortfall")).toBeVisible();
  });
});

test("a Platform balance that covers an identity but not a username pays for the identity; with nothing the button is off", async ({ page }) => {
  await open(page);
  await page.getByTestId("join-advanced").tap();
  const identity = page.getByTestId("join-identity-only");
  await expect(identity).toBeDisabled();
  await setPlatform(page, IDENTITY_ONLY_CREDITS);
  await expect(identity).toBeEnabled();
  await expect(page.getByTestId("join-receive")).toBeVisible();
  await identity.tap();
  await expect(page.getByTestId("pay-with-platform-note")).toHaveText("This payment will be public");
  await pickPlatform(page);
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-confirm")).toContainText("Confirm identity creation");
  await expect(page.getByTestId("registration-fee")).toContainText("0.0048");
});

for (const [width, height] of [[390, 844], [320, 568]] as const)
  test(`the lines and the button fit in every language (${width}x${height})`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width, height });
    await open(page);
    for (const { tag } of LANGUAGES) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), tag);
      const at: Record<string, unknown> = {};
      for (const [duffs, how] of [[0, "spendable"], [1_500_000, "spendable"], [3_100_000, "confirming"]] as const) {
        await setDash(page, duffs, how);
        await expect(page.getByTestId(how === "confirming" ? "join-create" : "join-receive")).toBeVisible();
        await fontsReady(page);
        expect(await horizontalOverflow(page), `${tag} ${duffs}`).toEqual([]);
        at[how + duffs] = await places(page);
      }
      await setDash(page, 5_000_000, "locked");
      await expect(page.getByTestId("join-create")).toBeDisabled();
      await expect(page.getByTestId("join-shortfall")).toContainText(/0[.,٫]05 tDASH/);
      await fontsReady(page);
      expect(await horizontalOverflow(page), `${tag} locked`).toEqual([]);
      at.locked = await places(page);
      for (const [state, where] of Object.entries(at)) expect(where, `${tag} ${state}`).toEqual(at.spendable0);
    }
  });

const phoneOs = () => test.info().project.name.startsWith("android") ? "android" : "ios";

for (const state of ["mixing", "plan failed", "unconfirmed"] as const)
  test(`Join waits for mixed Dash: ${state}`, async ({ page }) => {
    const errors = await open(page, "empty-activity", "", phoneOs());
    await mixedWait(page, state);
    expect(errors).toEqual([]);
  });

test("Join explains mixed funds and moves only available coins back for the username", async ({ page }) => {
  const errors = await open(page, "empty-activity", "", phoneOs());
  await mixedJoin(page, true);
  expect(errors).toEqual([]);
});

test("the identity-only source sheet describes an identity without a username", async ({ page }) => {
  const errors = await open(page, "dashpay-no-identity", "", phoneOs());
  await setDash(page, 10_000_100, "spendable", "mixed");
  await page.getByTestId("join-advanced").tap();
  await page.getByTestId("join-identity-only").tap();
  await page.getByTestId("registration-source").tap();
  const sheet = page.getByTestId("registration-source-sheet");
  await expect(sheet.getByTestId("pay-with-core-reason")).toHaveText("Only unmixed Dash can pay for an identity.");
  await expect(sheet).not.toContainText("username");
  await expect(sheet.getByTestId("pay-with-platform-note")).toHaveText("This payment will be public");
  expect(errors).toEqual([]);
});

test("Advanced scrolls clear of the two-line Move button at larger text", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await open(page, "empty-activity", "&textScale=1.3", phoneOs());
  await page.evaluate(() => window.__dwFixture!.setLanguage("ru"));
  await expect(page.locator("html")).toHaveAttribute("lang", "ru");
  await setDash(page, 10_000_100, "spendable", "mixed");
  await page.getByTestId("join-move").waitFor();
  await fontsReady(page);
  const advanced = page.getByTestId("join-advanced");
  await advanced.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));
  await settle(page);
  const row = await advanced.boundingBox();
  const bar = await page.locator(".join-actions").boundingBox();
  expect(row!.y + row!.height).toBeLessThanOrEqual(bar!.y);
});
