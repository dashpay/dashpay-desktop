import { expect, test, type Page } from "@playwright/test";
import { payFrom, payFromDashWallet, setDash, setShielded, setSyncing } from "./dashpay";
import { authorize, fixtureUrl, trackPageErrors } from "./helpers";
import { anotherAfterPaying, askedAgainAtContinue, askedAgainWhenShown, CLOSED, closedAfterAReload, closedOnTheNameStep, closedOutlivesAHangingRead, closedOutlivesTheNameStep, closedOutlivesTheNetwork, closesAfterPaying, closesAtConfirm, closesByItselfAtConfirm, closesIn, closesOnAReviewedName, closesSoon, closesUnderTheWedge, closesWhileOpen, explainedWhileAsking, goneAtConfirm, goneAtThePaymentStep, homeKeepsItsCard, homeSaysWhyAtOnce, INVITED, lateClosedChangesNothing, lateOpenIsAskedAgain, mayBeSentStays, ownVoteIsAnswered, PAID, refusedThenAnother, rereadMovesNothing, stopsBeforePaying, stuckFunding, theSameAnswerDecidesToo, uncheckedOnTheNameStep } from "./voteClosed";

// A username vote takes new contenders only at its start: a name whose vote is closed, or could not be read, is never
// offered nor paid for, whatever pays; and what a registration says when its vote closed on the way.

const go = (page: Page, route: "joinDashPay" | "profile") => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);
const join = async (page: Page, pay: (page: Page) => Promise<void>) => {
  await go(page, "joinDashPay");
  await page.getByTestId("join-create").click();
  await pay(page);
};
const back = async (page: Page, pay: (page: Page) => Promise<void>) => {
  await page.getByTestId("registration-back").click();
  await pay(page);
};
const press = (page: Page) => (testId: string) => page.getByTestId(testId).click();
const pay = (page: Page) => () => authorize(page, page.getByTestId("registration-pay"));

interface Way {
  scenario: string;
  extra?: string;
  /** To the name step. */
  name: (page: Page) => Promise<void>;
  /** From the name step out of it, and back to it. */
  again: (page: Page) => Promise<void>;
  /** What a registration says once its vote closed after the payment; `null`: this way makes no identity. */
  paid: string | null;
}

const WAYS: Record<string, Way> = {
  "from the Dash wallet": { scenario: "dashpay-no-identity", extra: "&network=mainnet", name: (page) => join(page, payFromDashWallet), again: (page) => back(page, payFromDashWallet), paid: PAID },
  "from Shielded": { scenario: "dashpay-no-identity", name: (page) => join(page, (p) => payFrom(p, "shielded")), again: (page) => back(page, (p) => payFrom(p, "shielded")), paid: PAID },
  "from Platform": { scenario: "dashpay-no-identity", name: (page) => join(page, (p) => payFrom(p, "platform")), again: (page) => back(page, (p) => payFrom(p, "platform")), paid: PAID },
  "for another username": {
    scenario: "dashpay-one-username",
    name: async (page) => {
      await go(page, "profile");
      await page.getByTestId("profile-add-username").click();
    },
    again: async (page) => {
      await page.getByTestId("registration-cancel").click();
      await page.getByTestId("profile-add-username").click();
    },
    paid: null,
  },
  "from an invitation": {
    scenario: "invitation-contested",
    name: async (page) => {
      await page.getByTestId("saved-links").getByTestId("saved-link-open").first().click();
      await page.getByTestId("claim-accept").click();
    },
    again: async (page) => {
      await page.getByTestId("registration-cancel").click();
      await page.getByTestId("claim-accept").click();
    },
    paid: INVITED,
  },
};

async function open(page: Page, { scenario, extra, name }: Pick<Way, "scenario" | "extra" | "name">) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
  await page.getByTestId("toolbar").waitFor();
  await name(page);
  await page.getByTestId("registration-name-field").waitFor();
  return errors;
}

/** A registration of "wilma", which the network votes on, started. */
async function start(page: Page) {
  await page.getByTestId("registration-name-field").fill("wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  await page.getByTestId("instant-offer-decline").click();
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await pay(page)();
  await expect(page.getByTestId("registration-screen")).toBeVisible();
}

for (const [who, way] of Object.entries(WAYS)) {
  test(`a closed vote is not offered ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await closedOnTheNameStep(page);
    await uncheckedOnTheNameStep(page, press(page));
    await expect(page.getByTestId("registration-name-field")).toBeFocused();
    expect(errors).toEqual([]);
  });

  test(`a vote that closes at Confirm is refused unpaid ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await closesAtConfirm(page, "wilma", press(page), pay(page));
    expect(errors).toEqual([]);
  });

  test(`a vote that closed since is asked about again, on the name step and at Continue ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await lateOpenIsAskedAgain(page);
    await askedAgainWhenShown(page, () => way.again(page));
    await page.evaluate(() => void (window.__dwFixture!.world.dashpay.closedVotes = []));
    await way.again(page);
    await askedAgainAtContinue(page, press(page));
    expect(errors).toEqual([]);
  });

  test(`a vote that closes with nothing pressed is learnt on each step ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await closesByItselfAtConfirm(page, press(page));
    await page.getByTestId("registration-back").click();
    await expect(page.getByTestId("registration-name-field")).toHaveValue("wilma");
    await expect(page.getByTestId("registration-availability")).toHaveText(CLOSED);
    await expect(page.getByTestId("registration-next")).toBeDisabled();
    await closesWhileOpen(page, press(page));
    expect(errors).toEqual([]);
  });

  test(`a closed vote stays closed while the network is away, and nothing opens over its explanation ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await explainedWhileAsking(page, press(page));
    await page.getByTestId("instant-offer-decline").click();
    await page.getByTestId("registration-back").click();
    await closesByItselfAtConfirm(page, press(page));
    await closedOutlivesTheNetwork(page, press(page));
    expect(errors).toEqual([]);
  });

  test(`a name nobody new gets stays so when Confirm or the name step is left and come back to ${who}`, async ({ page }) => {
    test.slow();
    const errors = await open(page, way);
    await closedOutlivesTheNameStep(page);
    await goneAtConfirm(page, press(page), pay(page));
    expect(errors).toEqual([]);
  });

  test(`the newest answer about a name decides, a refused start among them ${who}`, async ({ page }) => {
    test.slow();
    const errors = await open(page, way);
    await lateClosedChangesNothing(page, press(page));
    await refusedThenAnother(page, press(page), pay(page));
    expect(errors).toEqual([]);
  });

  test(`what may have been sent stays said whatever becomes of the vote ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await mayBeSentStays(page, press(page), pay(page), way.paid === null ? "register_name" : "start_registration");
    expect(errors).toEqual([]);
  });

  test(`after what may have been sent and a reload, a refused start says nothing of money ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await closedAfterAReload(page, press(page), pay(page), way.paid === null ? "register_name" : "start_registration", async () => void (await open(page, way)));
    expect(errors).toEqual([]);
  });

  test(`an answer after a refusal decides even if it is the one from before ${who}`, async ({ page }) => {
    const errors = await open(page, way);
    await theSameAnswerDecidesToo(page, press(page), pay(page));
    expect(errors).toEqual([]);
  });

  if (way.paid !== null) {
    test(`a registration that waited for a closed vote stops unpaid ${who}`, async ({ page }) => {
      const errors = await open(page, way);
      await start(page);
      await stopsBeforePaying(page, press(page));
      expect(errors).toEqual([]);
    });

    for (const pressed of [false, true])
      test(`a vote that closes on Confirm for a paid identity's name says nothing of money, ${pressed ? "a start refused" : "nothing pressed"}, ${who}`, async ({ page }) => {
        const errors = await open(page, way);
        await start(page);
        await closesOnAReviewedName(page, press(page), pay(page), pressed);
        expect(errors).toEqual([]);
      });

    test(`a vote that closed after the payment says where it is, and its identity takes another name ${who}`, async ({ page }) => {
      const errors = await open(page, way);
      await start(page);
      await closesAfterPaying(page, way.paid!);
      await anotherAfterPaying(page, way.paid!, press(page), pay(page));
      expect(errors).toEqual([]);
    });
  }
}

test("the wallet's own open vote has nothing to go on to, and an instant username can be had", async ({ page }) => {
  test.slow();
  const errors = await open(page, WAYS["for another username"]);
  await ownVoteIsAnswered(page, press(page));
  expect(errors).toEqual([]);
});

test("a closed vote comes before a balance that is short, whatever pays", async ({ page }) => {
  test.slow();
  await open(page, WAYS["for another username"]);
  await page.evaluate(() => void (window.__dwFixture!.world.dashpay.identities[0].balance = "4000000"));
  await closesByItselfAtConfirm(page, press(page), { instant: true, then: () => expect(page.getByTestId("registration-top-up")).toBeVisible() });
  // Back leads to the name, never to the instant username beside it, whose Continue would offer the closed name again.
  await page.getByTestId("registration-back").click();
  await expect(page.getByTestId("registration-availability")).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-next")).toBeDisabled();

  await open(page, WAYS["from the Dash wallet"]);
  await closesByItselfAtConfirm(page, press(page), {
    then: async () => {
      await setDash(page, 1_000_000);
      await expect(page.getByTestId("registration-shortfall")).toBeVisible();
    },
  });

  await open(page, WAYS["from Shielded"]);
  await closesByItselfAtConfirm(page, press(page), {
    then: async () => {
      await setShielded(page, { balance: "0", notes: undefined });
      await expect(page.getByTestId("registration-pay")).toBeDisabled();
    },
  });
});

/** The payment step that follows a name typed mid-sync, with `duffs` in the Dash wallet. */
async function toPaymentStep(page: Page, duffs: number) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("empty-activity", "light"));
  await page.getByTestId("toolbar").waitFor();
  await setSyncing(page, true);
  await go(page, "joinDashPay");
  await page.getByTestId("join-create").click();
  await page.getByTestId("registration-sync-wait").waitFor();
  await closesIn(page, "wilma", 3600);
  await page.getByTestId("registration-name-field").fill("wilma");
  await setDash(page, duffs);
  await setSyncing(page, false);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  await expect(page.getByTestId("registration-pay-with")).toBeVisible();
  return errors;
}

test("a name typed mid-sync whose vote closes on the source step: no Dash is asked for", async ({ page }) => {
  const errors = await toPaymentStep(page, 1_500_000);
  await expect(page.getByTestId("registration-pay-with")).toHaveAttribute("data-kind", "short");
  await expect(page.getByTestId("registration-no-funds")).toContainText("Add");
  await closesSoon(page, "wilma");
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED, { timeout: 15_000 });
  for (const gone of ["registration-no-funds", "registration-receive", "registration-source-cost"]) await expect(page.getByTestId(gone)).toHaveCount(0);
  await page.getByTestId("registration-choose-another").click();
  await expect(page.getByTestId("registration-availability")).toHaveText(CLOSED);
  await page.getByTestId("registration-name-field").fill("wilma-77");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  expect(errors).toEqual([]);
});

for (const later of [false, true])
  test(`a vote that closes ${later ? "long after" : "while"} the payment step starts to wait for a Shielded balance whose read hangs takes its place`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-no-identity", "light"));
    await page.getByTestId("toolbar").waitFor();
    await setShielded(page, { quoteHangs: true });
    await setSyncing(page, true);
    await go(page, "joinDashPay");
    await page.getByTestId("join-create").click();
    await page.getByTestId("registration-sync-wait").waitFor();
    await closesIn(page, "wilma", 3600);
    await page.getByTestId("registration-name-field").fill("wilma");
    await setSyncing(page, false);
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await page.getByTestId("registration-next").click();
    await closedOutlivesAHangingRead(page, press(page), later);
    expect(errors).toEqual([]);
  });

test("a name nobody new gets stays so on the payment step, and the focus goes to its title", async ({ page }) => {
  test.slow();
  const errors = await toPaymentStep(page, 150_000_000);
  await goneAtThePaymentStep(page, press(page));
  expect(errors).toEqual([]);
});

for (const size of [{ width: 1280, height: 820 }, { width: 920, height: 600 }])
  test(`a name read again moves nothing at ${size.width}`, async ({ page }) => {
    await page.setViewportSize(size);
    const errors = await open(page, WAYS["for another username"]);
    await rereadMovesNothing(page, press(page));
    expect(errors).toEqual([]);
  });

test("Home says at once why there is no username", async ({ page }) => {
  await homeSaysWhyAtOnce(page, async () => {
    await page.goto(fixtureUrl("dashpay-no-username", "light", "&hold=registrations"));
    await page.getByTestId("toolbar").waitFor();
  }, PAID);
});

test("Home reads the registrations only for an identity without a username", async ({ page }) => {
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "registrations").length);
  for (const [scenario, wanted] of [["dashpay-one-username", 0], ["dashpay-no-username", 1]] as const) {
    await page.goto(fixtureUrl(scenario, "light"));
    await expect(page.getByTestId("hero-amount")).toBeVisible();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("identities"))).toBe(true);
    await page.waitForTimeout(500);
    expect(await reads(), scenario).toBe(wanted);
  }
});

test("Home keeps why there is no username while a failed read is tried again", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-no-username", "light", "&fail=registrations:none"));
  await page.getByTestId("toolbar").waitFor();
  await homeKeepsItsCard(page);
});

test("a vote that closes under the question about a stuck payment takes it away, but not from a start under way", async ({ page }) => {
  const errors = await open(page, {
    scenario: "tools-stuck-funding",
    name: async (p) => {
      await stuckFunding(p);
      await join(p, payFromDashWallet);
    },
  });
  await closesUnderTheWedge(page, press(page), pay(page), () => authorize(page, page.getByTestId("registration-wedge-ok")));
  expect(errors).toEqual([]);
});

for (const size of [{ width: 1280, height: 820 }, { width: 920, height: 600 }]) {
  test(`a closed vote's texts fit in every language on the name step and Confirm at ${size.width}`, async ({ page }) => {
    test.slow();
    await page.setViewportSize(size);
    await open(page, WAYS["from the Dash wallet"]);
    await closedOnTheNameStep(page, true);
    await uncheckedOnTheNameStep(page, press(page), true);
    await closesAtConfirm(page, "wilma", press(page), pay(page), true);
  });

  for (const who of ["from the Dash wallet", "from an invitation"])
    test(`a closed vote's texts fit in every language once started ${who} at ${size.width}`, async ({ page }) => {
      test.slow();
      await page.setViewportSize(size);
      await open(page, WAYS[who]);
      await start(page);
      await stopsBeforePaying(page, press(page), true);
      await open(page, WAYS[who]);
      await start(page);
      await closesAfterPaying(page, WAYS[who].paid!, true);
      await anotherAfterPaying(page, WAYS[who].paid!, press(page), pay(page), true);
    });
}
