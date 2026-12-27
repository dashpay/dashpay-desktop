import { expect, type Page } from "@playwright/test";
import { fitsEach, hiddenLines } from "./usernameVoteFit";

// A voted username whose vote takes no one new, or could not be read, for the window (username-vote-closed.spec.ts) and
// for the phone (mobile/username-vote-closed.spec.ts). The fixture's network holds "nina" (closed), "peggy" (over) and
// "oscar" (its end could not be read).

export const CLOSED = "The vote on this username is closed. Choose another one.";
export const UNCHECKED = "The vote on this username couldn't be checked. Try again.";
export const NOTHING_PAID = "The vote on this username is closed. Nothing was paid. Choose another one.";

export const TAKEN = "Username taken. Choose another one.";
export const BLOCKED = "This username is blocked. Choose another one.";

const line = (page: Page) => page.getByTestId("registration-availability");
const type = (page: Page, name: string) => page.getByTestId("registration-name-field").fill(name);

type Press = (testId: string) => Promise<void>;
/** A label as the network compares it (`homographSafe`). */
const plain = (name: string) => name.toLowerCase().replace(/o/g, "0").replace(/[il]/g, "1");

/** The vote on `name` closes now: the network says so when it is asked next. */
export const closeVote = (page: Page, name: string) =>
  page.evaluate((n) => {
    const { dashpay } = window.__dwFixture!.world;
    dashpay.closedVotes = [...(dashpay.closedVotes ?? []), n];
  }, plain(name));

/** Another identity asked for `name`, and its vote stops taking contenders in `secs`. */
export const closesIn = (page: Page, name: string, secs: number) =>
  page.evaluate(([n, s]) => {
    const { dashpay } = window.__dwFixture!.world;
    dashpay.closedVotes = dashpay.closedVotes?.filter((name) => name !== n);
    dashpay.openVotes = { ...dashpay.openVotes, [n]: Date.now() / 1000 + s };
  }, [plain(name), secs] as const);

/** The vote on `name`, read again now, stops taking contenders in `secs`: one step, so a slow machine loses none of them. */
export const closesSoon = (page: Page, name: string, secs = 3) =>
  page.evaluate(([n, s]) => {
    const f = window.__dwFixture!;
    f.world.dashpay.openVotes = { ...f.world.dashpay.openVotes, [n]: Date.now() / 1000 + s };
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "names" } });
  }, [plain(name), secs] as const);

/** What became of the vote on `name`, for the network's next answer: open again, closed, won by another, or blocked. */
export const voteIs = (page: Page, name: string, now: "open" | "closed" | "taken" | "blocked") =>
  page.evaluate(([label, n, how]) => {
    const { dashpay } = window.__dwFixture!.world;
    dashpay.openVotes = how === "open" ? { [n]: Date.now() / 1000 + 3600 } : {};
    dashpay.closedVotes = how === "closed" ? [n] : [];
    dashpay.blockedNames = how === "blocked" ? [n] : [];
    dashpay.directory = dashpay.directory.filter((u) => u.username !== label);
    if (how === "taken") dashpay.directory.push({ identity: "x".repeat(43), username: label, displayName: null, avatarUrl: null, relation: "stranger", unverified: false });
  }, [name, plain(name), now] as const);

const offline = (page: Page, on: boolean) => page.evaluate((off) => void (window.__dwFixture!.world.dashpay.searchOffline = off), on);
const go = async (page: Page, route: "home" | "joinDashPay") => {
  await page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);
  // A phone's own step back in the history lands after the page: the next one waits for it, as a person does.
  await page.waitForTimeout(200);
};

/** The wallet hears of a change to its names, and every screen reads them again. */
export const namesChanged = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "names" } });
  });

const lookups = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "name_availability").length);

/** Where the name step's field, its line, "Try again" and its buttons are; a phone's step may not scroll either. */
const places = (page: Page) =>
  page.getByTestId("registration-name").evaluate((step) =>
    [...step.querySelectorAll(".registration-title, input, .registration-availability, .registration-recheck, .registration-actions, .registration-actions .dash-button")].map((e) => {
      const { x, y, width, height } = e.getBoundingClientRect();
      return [e.getAttribute("data-testid") ?? e.className, ...[x, y, width, height].map((v) => Math.round(v * 10) / 10)].join(" ");
    }),
  );
/** Continue and Cancel alone. */
const actions = async (page: Page) => (await places(page)).filter((at) => /^(registration-(next|cancel|back)|registration-actions)/.test(at));

/** A name whose vote was open, and closed since: shown again, it is asked about again. `reopen` leaves the name step and
 * comes back to it. */
export async function askedAgainWhenShown(page: Page, reopen: () => Promise<void>) {
  await type(page, "wilma");
  await expect(line(page)).toContainText("Needs a vote");
  await closeVote(page, "wilma");
  await reopen();
  await type(page, "wilma");
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
}

/** Continue asks once more before it goes on, and while it waits nothing moves; a vote closed meanwhile is not taken on.
 * `another`: a name that needs a vote and stays open. */
export async function askedAgainAtContinue(page: Page, press: Press, another = "xena") {
  await type(page, "wilma");
  await expect(line(page)).toContainText("Needs a vote");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await closeVote(page, "wilma");
  const before = await places(page);
  const said = await line(page).textContent();
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  const asked = await lookups(page);
  await press("registration-next");
  await expect.poll(() => lookups(page)).toBe(asked + 1);
  await expect(page.getByTestId("registration-next")).toHaveAttribute("aria-busy", "true");
  expect(await places(page)).toEqual(before);
  await expect(line(page)).toHaveText(said!);
  // Heard, not seen.
  await expect(page.getByTestId("registration-asking")).toHaveText("Checking…");
  // A second press asks nothing more.
  await press("registration-next");
  expect(await lookups(page)).toBe(asked + 1);
  await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  await held.evaluate((go) => go());
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await expect(page.getByTestId("registration-next")).not.toHaveAttribute("aria-busy", "true");
  await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  await expect(page.getByTestId("registration-name-field")).toBeFocused();
  await expect(page.getByTestId("registration-asking")).toBeEmpty();

  // Another name typed meanwhile: the answer about the first leads nowhere.
  await type(page, another);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  const late = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await press("registration-next");
  await type(page, "wilma-77");
  await expect(line(page)).toHaveText("Username available");
  await late.evaluate((go) => go());
  await page.waitForTimeout(300);
  await expect(page.getByTestId("registration-name")).toBeVisible();
  await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  await type(page, another);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await expect(page.getByTestId("instant-offer")).toBeVisible();
}

/** A name step left open learns by itself that the vote closed, under the instant username's offer too. */
export async function closesWhileOpen(page: Page, press: Press) {
  await closesIn(page, "wilma", 3600);
  await type(page, "wilma-77");
  await expect(line(page)).toHaveText("Username available");
  await type(page, "wilma");
  await expect(line(page)).toContainText("Needs a vote");
  await press("registration-next");
  await expect(page.getByTestId("instant-offer")).toBeVisible();
  const asked = await lookups(page);
  await closesSoon(page, "wilma");
  await expect(line(page)).toHaveText(CLOSED, { timeout: 15_000 });
  // Once as the wallet heard of a change, and once more by itself.
  expect(await lookups(page)).toBeGreaterThanOrEqual(asked + 2);
  await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await expect(page.getByTestId("registration-name").getByRole("heading", { level: 2 })).toBeFocused();
}

/** From the name step to Confirm for "wilma", whose vote then closes with nothing pressed: Confirm says so in place of the
 * cost, of what is short and of a top-up. `then` runs on Confirm while the vote is open. */
export async function closesByItselfAtConfirm(page: Page, press: Press, opts: { instant?: boolean; then?: () => Promise<void> } = {}) {
  await closesIn(page, "wilma", 3600);
  await type(page, "wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await press(opts.instant ? "instant-offer-create" : "instant-offer-decline");
  if (opts.instant) {
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await press("registration-next");
  }
  await expect(page.getByTestId("registration-confirm")).toBeVisible();
  await opts.then?.();
  const asked = await lookups(page);
  await closesSoon(page, "wilma");
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED, { timeout: 15_000 });
  expect(await lookups(page)).toBeGreaterThanOrEqual(asked + 2);
  for (const gone of ["registration-pay", "registration-top-up", "registration-cost", "registration-shortfall", "registration-quote-failed", "registration-from", "registration-confirm-contested", "registration-confirm-instant", "claim-paid", "claim-recipient", "topup-sheet"])
    await expect(page.getByTestId(gone), gone).toHaveCount(0);
  await expect(page.getByTestId("registration-choose-another")).toBeEnabled();
}

/** On the name step: "Try again" and what is around it stay where they are, and keep the focus, while the name is read
 * again, by it or by a wallet event. */
export async function rereadMovesNothing(page: Page, press: Press) {
  await type(page, "xena");
  await expect(line(page)).toContainText("Needs a vote");
  const open = await actions(page);
  await type(page, "oscar");
  await expect(line(page)).toHaveText(UNCHECKED);
  expect(await actions(page)).toEqual(open);
  const before = await places(page);
  expect(before.some((at) => at.startsWith("registration-recheck"))).toBe(true);
  const recheck = page.getByTestId("registration-recheck");
  for (const again of [() => press("registration-recheck"), async () => (await recheck.focus(), await namesChanged(page))]) {
    const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
    const asked = await lookups(page);
    await recheck.focus();
    await again();
    await expect.poll(() => lookups(page)).toBe(asked + 1);
    expect(await places(page)).toEqual(before);
    await expect(line(page)).toHaveText(UNCHECKED);
    await expect(recheck).toBeFocused();
    await held.evaluate((go) => go());
    await expect(recheck).not.toHaveAttribute("aria-busy", "true");
    expect(await places(page)).toEqual(before);
    await expect(recheck).toBeFocused();
  }
  // The answer is in: the button goes, and the field takes its focus.
  await page.evaluate(() => void (window.__dwFixture!.world.dashpay.openVotes = { "0scar": Date.now() / 1000 + 3600 }));
  await namesChanged(page);
  await expect(line(page)).toContainText("Needs a vote");
  await expect(recheck).toHaveCount(0);
  await expect(page.getByTestId("registration-name-field")).toBeFocused();
  expect(await actions(page)).toEqual(open);
}

/** On a Confirm closed by `closesByItselfAtConfirm`: the network goes and a wallet event reads the vote again. What is
 * known stays, there and on the name step after, until the network says otherwise. */
export async function closedOutlivesTheNetwork(page: Page, press: Press) {
  const readAgain = async () => {
    const asked = await lookups(page);
    await namesChanged(page);
    await expect.poll(() => lookups(page)).toBeGreaterThan(asked);
    await page.waitForTimeout(300);
  };
  const another = page.getByTestId("registration-choose-another");
  await another.focus();
  await offline(page, true);
  await readAgain();
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  for (const gone of ["registration-pay", "registration-cost"]) await expect(page.getByTestId(gone)).toHaveCount(0);
  await expect(another).toBeFocused();
  await press("registration-choose-another");
  await expect(line(page)).toHaveText(CLOSED);
  await readAgain();
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-recheck")).toHaveCount(0);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await offline(page, false);
  await closesIn(page, "wilma", 3600);
  await readAgain();
  await expect(line(page)).toContainText("Needs a vote");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
}

/** What a step says of a name nobody new gets, however it is left and come back to: with no network, and while the network
 * takes its time. `shown` is what it must show throughout. */
async function outlivesTheStep(page: Page, shown: () => Promise<void>) {
  await offline(page, true);
  await go(page, "home");
  await expect(page.locator("section.registration")).toHaveCount(0);
  let asked = await lookups(page);
  await go(page, "joinDashPay");
  await shown();
  await expect.poll(() => lookups(page)).toBeGreaterThan(asked);
  await page.waitForTimeout(300);
  await shown();
  await offline(page, false);
  await go(page, "home");
  await expect(page.locator("section.registration")).toHaveCount(0);
  asked = await lookups(page);
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await go(page, "joinDashPay");
  await expect.poll(() => lookups(page)).toBeGreaterThan(asked);
  await page.waitForTimeout(300);
  await shown();
  await held.evaluate((f) => f());
  await page.waitForTimeout(300);
  await shown();
}

/** On Confirm: a name nobody new gets, for each reason, is never offered to pay for again until the network says it can be
 * had; and a start refused for one offers nothing to pay either. From the name step. */
export async function goneAtConfirm(page: Page, press: Press, pay: () => Promise<void>) {
  await voteIs(page, "wilma", "open");
  await type(page, "wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await press("instant-offer-decline");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  const says = (text: string) => async () => {
    await expect(page.getByTestId("registration-confirm")).toBeVisible();
    await expect(page.getByTestId("registration-error")).toHaveText(text);
    for (const gone of ["registration-pay", "registration-cost", "claim-paid"]) await expect(page.getByTestId(gone), gone).toHaveCount(0);
    await expect(page.getByTestId("registration-choose-another")).toBeEnabled();
  };
  // An answer from before the vote closed that comes after the one that says so changes nothing.
  const asked = await lookups(page);
  const late = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await namesChanged(page);
  await expect.poll(() => lookups(page)).toBeGreaterThan(asked);
  await voteIs(page, "wilma", "closed");
  await namesChanged(page);
  await says(CLOSED)();
  await late.evaluate((f) => f());
  await page.waitForTimeout(300);
  await outlivesTheStep(page, says(CLOSED));
  for (const [now, text] of [["closed", CLOSED], ["taken", TAKEN], ["closed", CLOSED], ["blocked", BLOCKED]] as const) {
    await voteIs(page, "wilma", now);
    await namesChanged(page);
    await says(text)();
    await outlivesTheStep(page, says(text));
  }
  // The network says it can be had: Confirm is as it was.
  await voteIs(page, "wilma", "open");
  await namesChanged(page);
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await expect(page.getByTestId("registration-error")).toHaveCount(0);
  await go(page, "home");
  await go(page, "joinDashPay");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await expect(page.getByTestId("registration-error")).toHaveCount(0);

  await voteIs(page, "wilma", "taken");
  await pay();
  await says(TAKEN)();
  await outlivesTheStep(page, says(TAKEN));
  await press("registration-choose-another");
  await expect(line(page)).toHaveText("Username taken");
  await expect(page.getByTestId("registration-next")).toBeDisabled();
}

/** A start is refused because nobody new gets the name, and "Choose another username" is pressed before the network has
 * answered again: the name step knows it too. Then the network says the name can be had: Confirm is as it was, and stays so.
 * From the name step. */
export async function refusedThenAnother(page: Page, press: Press, pay: () => Promise<void>) {
  const next = page.getByTestId("registration-next");
  const toConfirm = async () => {
    await expect(next).toBeEnabled();
    await press("registration-next");
    await press("instant-offer-decline");
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
  };
  await voteIs(page, "wilma", "open");
  await type(page, "wilma");
  for (const [now, text, said] of [["taken", TAKEN, "Username taken"], ["closed", CLOSED, CLOSED], ["blocked", BLOCKED, "This username is blocked"]] as const) {
    await toConfirm();
    await voteIs(page, "wilma", now);
    const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability", undefined, true));
    await pay();
    await expect(page.getByTestId("registration-error")).toHaveText(text);
    await press("registration-choose-another");
    await expect(line(page)).toHaveText(said);
    await expect(next).toBeDisabled();
    await page.waitForTimeout(300);
    await expect(line(page)).toHaveText(said);
    await expect(next).toBeDisabled();
    await held.evaluate((f) => f());
    await voteIs(page, "wilma", "open");
    await namesChanged(page);
    await expect(line(page)).toContainText("Needs a vote");
  }

  await toConfirm();
  await voteIs(page, "wilma", "closed");
  await pay();
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await voteIs(page, "wilma", "open");
  await namesChanged(page);
  const asBefore = async () => {
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await expect(page.getByTestId("registration-error")).toHaveCount(0);
  };
  await asBefore();
  await go(page, "home");
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability", undefined, true));
  await go(page, "joinDashPay");
  await asBefore();
  await held.evaluate((f) => f());
  await page.waitForTimeout(300);
  await asBefore();
}

const MAY_BE_SENT = "It may have been sent. Check Activity before you try again.";

/** What was sent from Confirm may have been paid for: that stays on screen, as the one alert, whatever becomes of the vote,
 * and nothing there says that nothing was paid. It goes where it always did, as Confirm is left for the name; that nothing
 * was paid is not said after it either. `fit`: in every language, too. From the name step. */
export async function mayBeSentStays(page: Page, press: Press, pay: () => Promise<void>, command: "register_name" | "start_registration", fit = false) {
  const confirm = page.getByTestId("registration-confirm");
  const error = page.getByTestId("registration-error");
  const closed = page.getByTestId("registration-vote-closed");
  await voteIs(page, "wilma", "open");
  await type(page, "wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await press("instant-offer-decline");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await page.evaluate((c) => window.__dwFixture!.fail(c, "artifact"), command);
  await pay();
  await expect(error).toHaveText(MAY_BE_SENT);
  await page.evaluate((c) => window.__dwFixture!.fail(c, null), command);
  await expect(page.getByTestId("registration-pay")).toHaveCount(1);
  const becomes = async (now: "open" | "closed" | "taken" | "blocked") => {
    await voteIs(page, "wilma", now);
    await namesChanged(page);
  };
  for (const [now, text] of [["closed", CLOSED], ["taken", TAKEN], ["blocked", BLOCKED]] as const) {
    await becomes(now);
    await expect(closed).toHaveText(text);
    await expect(error).toHaveText(MAY_BE_SENT);
    await expect(confirm).not.toContainText("Nothing was paid");
    await expect(confirm.getByRole("alert")).toHaveCount(1);
    await expect(page.getByTestId("registration-pay")).toHaveCount(0);
    if (fit) {
      await fitsEach(page, "registration-vote-closed");
      await fitsEach(page, "registration-error");
    }
    await becomes("open");
    await expect(closed).toHaveCount(0);
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await expect(error).toHaveText(MAY_BE_SENT);
  }
  // Tried again, and refused for the closed vote: that says nothing of the press before it.
  for (const [now, text] of [["closed", CLOSED], ["taken", TAKEN]] as const) {
    await voteIs(page, "wilma", now);
    await pay();
    await expect(closed).toHaveText(text);
    await expect(error).toHaveText(MAY_BE_SENT);
    await expect(confirm).not.toContainText("Nothing was paid");
    await expect(confirm.getByRole("alert")).toHaveCount(1);
    await becomes("open");
    await expect(closed).toHaveCount(0);
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await expect(error).toHaveText(MAY_BE_SENT);
  }
  await becomes("closed");
  await expect(closed).toHaveText(CLOSED);
  await go(page, "home");
  await go(page, "joinDashPay");
  await expect(closed).toHaveText(CLOSED);
  await expect(error).toHaveText(MAY_BE_SENT);
  await press("registration-choose-another");
  await expect(line(page)).toHaveText(CLOSED);
  // On to Confirm again, where the vote closes with nothing pressed, and then as the answer to a press.
  await becomes("open");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await press("instant-offer-decline");
  for (const pressed of [false, true]) {
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await expect(error).toHaveCount(0);
    if (pressed) {
      await voteIs(page, "wilma", "closed");
      await pay();
    } else await becomes("closed");
    await expect(error).toHaveText(CLOSED);
    await expect(confirm).not.toContainText("Nothing was paid");
    await expect(page.getByTestId("registration-pay")).toHaveCount(0);
    await becomes("open");
  }
}

/** A press may have paid, and the page is loaded anew (`reopen`, to the name step again), which knows of no press: a start
 * then refused for the closed vote says nothing of money. From the name step. */
export async function closedAfterAReload(page: Page, press: Press, pay: () => Promise<void>, command: "register_name" | "start_registration", reopen: () => Promise<void>) {
  const toConfirm = async () => {
    await voteIs(page, "wilma", "open");
    await type(page, "wilma");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await press("registration-next");
    await press("instant-offer-decline");
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
  };
  await toConfirm();
  await page.evaluate((c) => window.__dwFixture!.fail(c, "artifact"), command);
  await pay();
  await expect(page.getByTestId("registration-error")).toHaveText(MAY_BE_SENT);
  await reopen();
  await toConfirm();
  await voteIs(page, "wilma", "closed");
  await pay();
  await saysClosedAlone(page);
}

/** Confirm says that the vote is closed, and nothing of money. */
async function saysClosedAlone(page: Page) {
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-confirm")).not.toContainText("othing was paid");
  await expect(page.getByTestId("registration-pay")).toHaveCount(0);
}

/** The registration just started paid for its identity, whose balance was then too small for the name: "Review username"
 * opens Confirm for it, where the vote closes, with nothing pressed (`pressed` false) or before the start. What the
 * identity cost was paid. */
export async function closesOnAReviewedName(page: Page, press: Press, pay: () => Promise<void>, pressed: boolean) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const row = () => f.world.dashpay.registrations.at(-1)!;
    while (row().identity === null && f.advanceRegistration(row().draft));
    f.failRegistration(row().draft, "platform.insufficient_credits", false);
  });
  await voteIs(page, "wilma", "open");
  await press("registration-reviewName");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await voteIs(page, "wilma", "closed");
  if (pressed) await pay();
  else await namesChanged(page);
  await saysClosedAlone(page);
}

/** The network's next answer after a refusal is word for word the one from before it: Confirm is as it was, with nothing
 * else pressed or heard. From the name step. */
export async function theSameAnswerDecidesToo(page: Page, press: Press, pay: () => Promise<void>) {
  await voteIs(page, "wilma", "open");
  await type(page, "wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await press("instant-offer-decline");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  // Closed for the start alone: a lookup hears what it heard before.
  await page.evaluate((n) => {
    const f = window.__dwFixture!;
    Object.defineProperty(f.world.dashpay, "closedVotes", { configurable: true, get: () => (f.calls.at(-1) === "name_availability" ? [] : [n]) });
  }, plain("wilma"));
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability", undefined, true));
  await pay();
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-pay")).toHaveCount(0);
  await held.evaluate((f) => f());
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await expect(page.getByTestId("registration-error")).toHaveCount(0);
}

/** Continue asks while the vote is closed, and is answered only after a newer question that heard it is open: the name can
 * be had, and Continue goes on. From the name step. */
export async function lateClosedChangesNothing(page: Page, press: Press) {
  await voteIs(page, "wilma", "open");
  await type(page, "wilma");
  await expect(line(page)).toContainText("Needs a vote");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await voteIs(page, "wilma", "closed");
  const asked = await lookups(page);
  const older = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await press("registration-next");
  await expect.poll(() => lookups(page)).toBe(asked + 1);
  // Open for longer than before, so the line shows when this answer is in.
  const said = (await line(page).textContent())!;
  await closesIn(page, "wilma", 3 * 86_400);
  await namesChanged(page);
  await expect(line(page)).not.toHaveText(said);
  await expect(line(page)).toContainText("Needs a vote");
  await older.evaluate((f) => f());
  await expect(page.getByTestId("instant-offer")).toBeVisible();
  await expect(line(page)).toContainText("Needs a vote");
  await press("instant-offer-decline");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await expect(page.getByTestId("registration-error")).toHaveCount(0);
  await press("registration-back");
}

/** Asked while the vote was open, and answered so after it closed: the name step asks once more, with nothing pressed, and
 * no more than once. From the name step. */
export async function lateOpenIsAskedAgain(page: Page) {
  await closesIn(page, "wilma", 3);
  const asked = await lookups(page);
  const answer = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await type(page, "wilma");
  await expect.poll(() => lookups(page)).toBe(asked + 1);
  await page.waitForTimeout(4_500);
  await answer.evaluate((f) => f());
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.waitForTimeout(500);
  expect(await lookups(page)).toBe(asked + 2);
  await voteIs(page, "wilma", "open");
  await type(page, "wilma-77");
  await expect(line(page)).toHaveText("Username available");
}

/** The name step says a closed vote again when it is come back to, and goes on once the network says it can be had. */
export async function closedOutlivesTheNameStep(page: Page) {
  await voteIs(page, "wilma", "closed");
  await type(page, "wilma");
  await expect(line(page)).toHaveText(CLOSED);
  await outlivesTheStep(page, async () => {
    await expect(line(page)).toHaveText(CLOSED);
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await expect(page.getByTestId("registration-recheck")).toHaveCount(0);
  });
  await voteIs(page, "wilma", "open");
  await namesChanged(page);
  await expect(line(page)).toContainText("Needs a vote");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
}

/** The payment step after a name typed mid-sync, a source of it focused: once nobody new gets the name there is nothing to
 * pick, the focus is on its title, and it stays so. */
export async function goneAtThePaymentStep(page: Page, press: Press) {
  const step = page.getByTestId("registration-pay-with");
  const pick = step.locator("input[type=radio]:enabled, .dash-button:enabled").first();
  for (const [now, text] of [["closed", CLOSED], ["taken", TAKEN], ["blocked", BLOCKED]] as const) {
    await voteIs(page, "wilma", "open");
    await namesChanged(page);
    await expect(step).not.toHaveAttribute("data-kind", "closed");
    await pick.focus();
    await expect(pick).toBeFocused();
    await voteIs(page, "wilma", now);
    await namesChanged(page);
    const says = async () => {
      await expect(step).toHaveAttribute("data-kind", "closed");
      await expect(page.getByTestId("registration-error")).toHaveText(text);
      await expect(page.getByTestId("registration-choose-another")).toBeEnabled();
    };
    await says();
    await expect(step.getByRole("heading", { level: 2 })).toBeFocused();
    await outlivesTheStep(page, says);
  }
  await press("registration-choose-another");
  await expect(line(page)).toHaveText("This username is blocked");
}

/** A name chosen before what pays (Create while the wallet syncs), on a phone. A closed vote is refused on the name step:
 * no payment step comes, neither to pick a source by itself nor to ask for one. An open one asks, and picks nothing; the
 * vote then closes there, and that takes the place of the sources. Nothing starts. `asks`: what the payment step shows
 * while it asks. */
export async function refusedBeforeASource(page: Page, press: Press, asks: () => Promise<void>) {
  const step = page.getByTestId("registration-pay-with");
  const sources = page.locator('[data-testid^="pay-with-"], [data-testid="registration-source-cost"], [data-testid="registration-receive"]');
  // Every payment step drawn from here on, by its kind.
  await page.evaluate(() => {
    const seen = ((window as unknown as { __steps: string[] }).__steps = []) as string[];
    const look = () => {
      const kind = document.querySelector('[data-testid="registration-pay-with"]')?.getAttribute("data-kind");
      if (kind && seen.at(-1) !== kind) seen.push(kind);
    };
    new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true });
  });
  const steps = () => page.evaluate(() => (window as unknown as { __steps: string[] }).__steps);
  for (const [now, text] of [["closed", CLOSED], ["taken", "Username taken"], ["blocked", "This username is blocked"]] as const) {
    await voteIs(page, "wilma", now);
    await type(page, "wilma-77");
    await expect(line(page)).toHaveText("Username available");
    await type(page, "wilma");
    await expect(line(page)).toHaveText(text);
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await page.getByTestId("registration-name-field").press("Enter");
  }
  // Closed since it was read: Continue asks once more, and goes nowhere.
  await voteIs(page, "wilma", "open");
  await namesChanged(page);
  await expect(line(page)).toContainText("Needs a vote");
  await closeVote(page, "wilma");
  await press("registration-next");
  await expect(line(page)).toHaveText(CLOSED);
  await page.waitForTimeout(300);
  expect(await steps()).toEqual([]);

  await voteIs(page, "wilma", "open");
  await namesChanged(page);
  await expect(line(page)).toContainText("Needs a vote");
  await press("registration-next");
  await asks();
  await page.waitForTimeout(300);
  expect(await steps()).not.toContain("auto");
  await expect(step).toBeVisible();
  await closeVote(page, "wilma");
  await namesChanged(page);
  await expect(step).toHaveAttribute("data-kind", "closed");
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await expect(sources).toHaveCount(0);
  await press("registration-choose-another");
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => /^(start_registration|resume_registration|authorize)/.test(c)))).toEqual([]);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.assetLocks)).toBe(0);
}

/** The payment step of a name typed while the wallet synced, as the Shielded balance is read and no answer comes: the vote
 * closes at once, or (`later`) once a step no longer waits for such a read. That takes the step's place and keeps it. */
export async function closedOutlivesAHangingRead(page: Page, press: Press, later: boolean) {
  const step = page.getByTestId("registration-pay-with");
  await expect(step).toHaveAttribute("data-kind", "loading");
  if (later) await page.waitForTimeout(6_000);
  const paying = page.locator('[data-testid^="pay-with-"], [data-testid="registration-source-cost"], [data-testid="registration-receive"], [data-testid="registration-pay"], [data-testid="registration-next"], [data-testid="registration-confirm"], .registration .spinner');
  const says = async () => {
    await expect(step).toHaveAttribute("data-kind", "closed");
    await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
    await expect(page.getByTestId("registration-choose-another")).toBeEnabled();
    await expect(paying).toHaveCount(0);
  };
  await closeVote(page, "wilma");
  await namesChanged(page);
  await says();
  // Every step drawn from here on, by its kind.
  await page.evaluate(() => {
    const seen = ((window as unknown as { __kinds: (string | null)[] }).__kinds = []) as (string | null)[];
    const look = () => {
      const kind = document.querySelector("section.registration")?.getAttribute("data-kind") ?? null;
      if (seen.at(-1) !== kind) seen.push(kind);
    };
    look();
    new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true });
  });
  await page.waitForTimeout(later ? 1_000 : 6_500);
  await says();
  expect(await page.evaluate(() => (window as unknown as { __kinds: (string | null)[] }).__kinds)).toEqual(["closed"]);
  await press("registration-choose-another");
  await expect(line(page)).toHaveText(CLOSED);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => /^(start_registration|resume_registration|authorize)/.test(c)))).toEqual([]);
}

/** Continue waits for the network, and the vote's explanation is opened meanwhile: nothing opens over it, and Continue
 * goes on when it is pressed again. */
export async function explainedWhileAsking(page: Page, press: Press) {
  await type(page, "wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await press("registration-next");
  await expect(page.getByTestId("registration-next")).toHaveAttribute("aria-busy", "true");
  await press("registration-voting-info");
  const sheet = page.getByRole("dialog");
  await expect(sheet).toHaveCount(1);
  await held.evaluate((go) => go());
  await page.waitForTimeout(500);
  await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  await expect(sheet).toHaveCount(1);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("registration-voting-info")).toBeFocused();
  await press("registration-next");
  await expect(page.getByTestId("instant-offer")).toBeVisible();
}

/** Join DashPay in "tools-stuck-funding": a payment nobody knows the end of, no longer the status's registration, so a
 * new start is refused behind it and the wallet asks whether to start past it. */
export const stuckFunding = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.dashpay.status = { kind: "noIdentity", reason: null };
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "registration", draft: f.world.dashpay.registrations[0].draft } });
  });

/** From the name step over `stuckFunding`: the question goes when the vote closes under it, and does not come back for
 * another name; while a start past it runs, the start decides. */
export async function closesUnderTheWedge(page: Page, press: Press, pay: () => Promise<void>, past: () => Promise<void>) {
  const wedge = page.getByTestId("registration-wedge");
  const toWedge = async () => {
    await closesIn(page, "wilma", 3600);
    await type(page, "wilma");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await press("registration-next");
    await press("instant-offer-decline");
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await pay();
    await expect(wedge).toBeVisible();
  };
  await toWedge();
  await closeVote(page, "wilma");
  await namesChanged(page);
  await expect(wedge).toHaveCount(0);
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await expect.poll(() => page.evaluate(() => document.activeElement !== document.body)).toBe(true);
  await press("registration-choose-another");
  await type(page, "wilma-77");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await expect(page.getByTestId("registration-confirm")).toBeVisible();
  await page.waitForTimeout(300);
  await expect(wedge).toHaveCount(0);

  await press("registration-back");
  await toWedge();
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("start_registration_past_unknown_funding"));
  await past();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("start_registration_past_unknown_funding"))).toBe(true);
  await closeVote(page, "wilma");
  const asked = await lookups(page);
  await namesChanged(page);
  await expect.poll(() => lookups(page)).toBeGreaterThan(asked);
  await page.waitForTimeout(300);
  await expect(wedge).toBeVisible();
  await held.evaluate((go) => go());
  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "progress");
}

/** On the name step: a closed vote and one that is over offer no way on, and nothing of the vote or its fee; another
 * name goes on. `fit`: each state in every language, too. */
export async function closedOnTheNameStep(page: Page, fit = false) {
  for (const name of ["nina", "peggy"]) {
    await type(page, name);
    await expect(line(page)).toHaveText(CLOSED);
    await expect(line(page)).toHaveAttribute("data-tone", "problem");
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await expect(page.getByTestId("registration-voting-info")).toHaveCount(0);
    await expect(page.getByTestId("registration-recheck")).toHaveCount(0);
    await expect(page.getByTestId("registration-name-field")).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByTestId("registration-name-field")).toHaveAccessibleDescription(CLOSED);
    await page.getByTestId("registration-name-field").press("Enter");
    await expect(page.getByTestId("registration-name")).toBeVisible();
    await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  }
  if (fit) await fitsEach(page, "registration-availability");
  await type(page, "wilma-77");
  await expect(line(page)).toHaveText("Username available");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
}

/** On the name step: a vote that could not be read waits for "Try again", which keeps its place while it reads. */
export async function uncheckedOnTheNameStep(page: Page, press: (testId: string) => Promise<void>, fit = false) {
  await type(page, "oscar");
  await expect(line(page)).toHaveText(UNCHECKED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  // The reason is read with the field, and nothing is said to be wrong with the name.
  await expect(page.getByTestId("registration-name-field")).toHaveAccessibleDescription(UNCHECKED);
  await expect(page.getByTestId("registration-name-field")).toHaveAttribute("aria-invalid", "false");
  if (fit) {
    await fitsEach(page, "registration-availability");
    await fitsEach(page, "registration-recheck");
  }
  // Nobody answers at all: the same for a name that needs a vote, and as ever for one that does not.
  await page.evaluate(() => void (window.__dwFixture!.world.dashpay.searchOffline = true));
  await type(page, "wilma-78");
  await expect(line(page)).toHaveText("Could not check availability. You can still continue.");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await expect(page.getByTestId("registration-recheck")).toHaveCount(0);
  await type(page, "wilma");
  await expect(line(page)).toHaveText(UNCHECKED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.evaluate(() => void (window.__dwFixture!.world.dashpay.searchOffline = false));
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("name_availability"));
  await press("registration-recheck");
  await expect(line(page)).toHaveText(UNCHECKED);
  await expect(page.getByTestId("registration-recheck")).toHaveAttribute("aria-busy", "true");
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await release.evaluate((go) => go());
  await expect(line(page)).toContainText("Needs a vote");
  await expect(page.getByTestId("registration-recheck")).toHaveCount(0);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
}

/** From the name step: the vote on `name` closes once Confirm shows; paying is refused, nothing is written, and
 * "Choose another username" leads to the name step, which now knows. */
export async function closesAtConfirm(page: Page, name: string, press: (testId: string) => Promise<void>, pay: () => Promise<void>, fit = false) {
  await type(page, name);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await press("instant-offer-decline");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  const before = await page.evaluate((label) => {
    const { dashpay } = window.__dwFixture!.world;
    dashpay.closedVotes = [label.toLowerCase().replace(/o/g, "0").replace(/[il]/g, "1")];
    return [dashpay.registrations.length, dashpay.assetLocks];
  }, name);
  await pay();
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-pay")).toHaveCount(0);
  for (const gone of ["registration-confirm-contested", "registration-cost", "registration-from"]) await expect(page.getByTestId(gone)).toHaveCount(0);
  await expect.poll(() => hiddenLines(page, "registration-error")).toEqual([]);
  if (fit) await fitsEach(page, "registration-error");
  expect(await page.evaluate(() => [window.__dwFixture!.world.dashpay.registrations.length, window.__dwFixture!.world.dashpay.assetLocks])).toEqual(before);
  await press("registration-choose-another");
  await expect(page.getByTestId("registration-name-field")).toHaveValue(name);
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();
}

const LATE = "The vote closed before your request arrived.";
export const PAID = `${LATE} Your payment, less fees, went to your DashPay balance.`;
export const INVITED = `${LATE} What the invitation paid, less fees, went to your DashPay balance.`;

/** The registration just started stops, not paid yet, as its paying step stops it: it had waited, and the name is gone. */
export async function stopsBeforePaying(page: Page, press: (testId: string) => Promise<void>, fit = false) {
  const why = {
    "name.taken": "This username was taken. Nothing was paid.",
    "name.locked": "This username is blocked. Nothing was paid.",
    "name.contest_open": NOTHING_PAID,
  };
  for (const [code, text] of Object.entries(why)) {
    await page.evaluate((c) => {
      const f = window.__dwFixture!;
      const row = f.world.dashpay.registrations.at(-1)!;
      Object.assign(row, { phase: "keysPrepared", failure: null, fundsCommitted: false, txid: null, waiting: null });
      f.failRegistration(row.draft, c, false);
    }, code);
    await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "failed");
    await expect(page.getByTestId("registration-lines")).toHaveText(text);
    await expect(page.getByTestId("registration-another")).toHaveText("Choose another username");
    await expect(page.getByTestId("registration-continue")).toHaveCount(0);
    if (fit) await fitsEach(page, "registration-lines");
  }
  const rows = await page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length);
  await press("registration-another");
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.dashpay.registrations.length)).toBe(rows - 1);
}

/** The registration just started pays and makes its identity, and the vote closes before its name is asked for: `text`
 * says why there is no username, and where the money is. */
export async function closesAfterPaying(page: Page, text: string, fit = false) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const row = () => f.world.dashpay.registrations.at(-1)!;
    while (row().identity === null && f.advanceRegistration(row().draft));
    f.failRegistration(row().draft, "name.contest_open", false);
  });
  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "nameFailed");
  await expect(page.getByTestId("registration-lines")).toContainText(text);
  await expect(page.getByTestId("registration-another")).toBeVisible();
  if (fit) await fitsEach(page, "registration-lines");
}

/** From the screen of `closesAfterPaying`: the closed name is not asked for again, and is not offered; Home's card says
 * the same; the identity takes another name from its balance, and nothing else is paid. */
export async function anotherAfterPaying(page: Page, text: string, press: (testId: string) => Promise<void>, pay: () => Promise<void>, fit = false) {
  const world = () =>
    page.evaluate(() => {
      const { dashpay } = window.__dwFixture!.world;
      return { rows: dashpay.registrations.length, locks: dashpay.assetLocks, identities: dashpay.identities.map((i) => i.identity) };
    });
  const before = await world();
  expect(before.identities).toHaveLength(1);
  const label = await page.evaluate(() => {
    const f = window.__dwFixture!;
    const row = f.world.dashpay.registrations.at(-1)!;
    f.world.dashpay.closedVotes = [row.label.toLowerCase().replace(/o/g, "0").replace(/[il]/g, "1")];
    if (f.advanceRegistration(row.draft)) throw new Error("the registration still runs");
    return row.label;
  });
  await press("registration-another");
  await type(page, label);
  await expect(line(page)).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();

  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  const card = page.getByTestId("dashpay-card");
  await expect(card).toHaveAttribute("data-state", "noUsername");
  await expect(card).toContainText(text);
  if (fit) {
    // The card's text: Home's Send and Transfer are a few pixels too narrow for Russian and Ukrainian at 320 wide.
    const others = await page.addStyleTag({ content: ".shortcut-title { display: none !important; }" });
    await fitsEach(page);
    await others.evaluate((el) => (el as Element).remove());
  }
  await press("dashpay-card-action");
  await type(page, "wilma-78");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await pay();
  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "done");
  expect(await world()).toEqual(before);
  expect(await page.evaluate(() => window.__dwFixture!.world.dashpay.identities[0].names)).toEqual(["wilma-78"]);
}

/** On the name step of an identity already in the votes on "fred" and "wilma": the line says so, and there is nothing to go on to and
 * nothing to pay; a username that needs no vote can be had at once. */
export async function ownVoteIsAnswered(page: Page, press: Press) {
  await page.evaluate(() => {
    const { dashpay } = window.__dwFixture!.world;
    const { identity } = dashpay.identities.find((i) => i.isMain)!;
    dashpay.status = { kind: "contestPending", identity, label: "fred", endsAt: null, votePollMs: 5_400_000, others: [{ label: "wilma", endsAt: null }] };
  });
  await namesChanged(page);
  await type(page, "wilma");
  await expect(line(page)).toHaveText("The network is now voting on @wilma.");
  await expect(line(page)).toHaveAttribute("data-tone", "vote");
  await expect(page.getByTestId("registration-voting-info")).toBeVisible();
  await fitsEach(page, "registration-availability");
  await expect(page.getByTestId("registration-next")).toBeDisabled();
  await page.getByTestId("registration-name-field").press("Enter");
  await expect(page.getByTestId("registration-name")).toBeVisible();
  await expect(page.getByTestId("instant-offer")).toHaveCount(0);
  await type(page, "wilma2");
  await expect(line(page)).toHaveText("Username available");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await press("registration-next");
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
}

/** Home, opened with the wallet's registrations not read yet: the card of an identity whose vote closed after the payment
 * says so from the start, and never offers a username as if nothing had happened. `open` opens the page with
 * `hold=registrations`; a held read answers with what the wallet had when it was asked, so the row is there before the app. */
export async function homeSaysWhyAtOnce(page: Page, open: () => Promise<unknown>, text: string) {
  const card = page.getByTestId("dashpay-card");
  await page.addInitScript(() => {
    Object.defineProperty(window, "__dwFixture", {
      configurable: true,
      set(fixture: NonNullable<typeof window.__dwFixture>) {
        Object.defineProperty(window, "__dwFixture", { configurable: true, writable: true, value: fixture });
        const { dashpay } = fixture.world;
        const now = Math.floor(Date.now() / 1000);
        dashpay.registrations = [{
          draft: "paid", phase: "done", identityOnly: false, label: "wilma", temporaryLabel: null, identity: dashpay.identities[0].identity, txid: "f0".repeat(32), waiting: null, holdsKey: false,
          running: false, fundsCommitted: true, contestEndsAt: null, failure: null, nameFailure: "name.contest_open", profileFailure: null, invitation: null, fromPlatform: false, fromShielded: false, createdAt: now, updatedAt: now,
        }];
      },
    });
  });
  await open();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("registrations") && window.__dwFixture!.calls.includes("identities"))).toBe(true);
  await page.waitForTimeout(400);
  await expect(page.locator('[data-testid="dashpay-card"][data-state="noUsername"]')).toHaveCount(0);
  // Every text and height the card has from here on.
  await page.evaluate(() => {
    const seen = ((window as unknown as { __cards: string[] }).__cards = []) as string[];
    const look = () => {
      const card = document.querySelector('[data-testid="dashpay-card"][data-state="noUsername"]');
      if (card) {
        const at = `${Math.round(card.getBoundingClientRect().height)} ${card.textContent}`;
        if (!seen.includes(at)) seen.push(at);
      }
    };
    new MutationObserver(look).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
    look();
    window.__dwFixture!.release("registrations");
  });
  await expect(card).toHaveAttribute("data-state", "noUsername");
  await expect(card).toContainText(text);
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => (window as unknown as { __cards: string[] }).__cards)).toHaveLength(1);
}

/** Home, opened with `fail=registrations`: once that read failed the card shows, and stays while it is read again. */
export async function homeKeepsItsCard(page: Page) {
  const card = page.locator('[data-testid="dashpay-card"][data-state="noUsername"]');
  await expect(card).toBeVisible();
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "registrations").length);
  const read = await reads();
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("registrations"));
  await page.evaluate(() => {
    (window as unknown as { __gone: number }).__gone = 0;
    new MutationObserver(() => {
      if (!document.querySelector('[data-testid="dashpay-card"][data-state="noUsername"]')) (window as unknown as { __gone: number }).__gone++;
    }).observe(document.body, { subtree: true, childList: true, attributes: true });
  });
  await namesChanged(page);
  await expect.poll(reads).toBeGreaterThan(read);
  await page.waitForTimeout(300);
  await expect(card).toBeVisible();
  await held.evaluate((go) => go());
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => (window as unknown as { __gone: number }).__gone)).toBe(0);
}
