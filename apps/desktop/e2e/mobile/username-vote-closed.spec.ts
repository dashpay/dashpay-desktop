import { setDash, setShielded, setSyncing } from "../dashpay";
import { authorize } from "../helpers";
import { hiddenLines } from "../usernameVoteFit";
import { expectLanguagesFit } from "../languageFit";
import { anotherAfterPaying, askedAgainAtContinue, askedAgainWhenShown, CLOSED, closedAfterAReload, closedOnTheNameStep, closedOutlivesAHangingRead, closedOutlivesTheNameStep, closedOutlivesTheNetwork, closesAfterPaying, closesAtConfirm, closesByItselfAtConfirm, closesIn, closesOnAReviewedName, closesUnderTheWedge, closesWhileOpen, explainedWhileAsking, goneAtConfirm, goneAtThePaymentStep, homeKeepsItsCard, homeSaysWhyAtOnce, INVITED, namesChanged, voteIs, lateClosedChangesNothing, lateOpenIsAskedAgain, mayBeSentStays, ownVoteIsAnswered, PAID, refusedBeforeASource, refusedThenAnother, rereadMovesNothing, stopsBeforePaying, stuckFunding, theSameAnswerDecidesToo, uncheckedOnTheNameStep } from "../voteClosed";
import { expect, test, type Page } from "./base";
import { openPhone, tab } from "./phone";
import { UNNAMED_EXPECTED } from "./unnamed";

// The phone's part of username-vote-closed.spec.ts: every state in every language, and no line about the money under the
// action bar.

const WAYS: Record<string, { scenario: string; paid: string | null; name: (page: Page) => Promise<void>; again: (page: Page) => Promise<void> }> = {
  "of a new identity": {
    scenario: "dashpay-no-identity",
    paid: PAID,
    name: async (page) => {
      await tab(page, "contacts");
      await page.getByTestId("join-create").tap();
    },
    again: async (page) => {
      await page.getByTestId("registration-cancel").tap();
      await page.getByTestId("join-create").tap();
    },
  },
  "from the DashPay balance": {
    scenario: "dashpay-one-username",
    paid: null,
    name: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
      await page.getByTestId("profile-usernames-row").tap();
      await page.getByTestId("profile-usernames-row-sheet").getByTestId("profile-add-username").tap();
    },
    again: async (page) => {
      await page.getByTestId("registration-cancel").tap();
      await WAYS["from the DashPay balance"].name(page);
    },
  },
  "from an invitation": {
    scenario: "invitation-contested",
    paid: INVITED,
    name: async (page) => {
      await page.getByTestId("home-invitation-card").locator("button, a").first().tap();
      await page.getByTestId("claim-accept").tap();
    },
    again: async (page) => {
      await page.getByTestId("registration-cancel").tap();
      await page.getByTestId("claim-accept").tap();
    },
  },
};

const osOf = (project: string) => (project.startsWith("android") ? "android" : "ios");
/** A username paid from the DashPay balance opens its PIN step with no words of its own, as it did before this spec. */
const UNNAMED = { type: UNNAMED_EXPECTED, description: "platformOp@registration-confirm" };
const press = (page: Page) => (testId: string) => page.getByTestId(testId).tap();
const pay = (page: Page) => () => authorize(page, page.getByTestId("registration-pay"));

async function start(page: Page) {
  await page.getByTestId("registration-name-field").fill("wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").tap();
  await page.getByTestId("instant-offer-decline").tap();
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await pay(page)();
  await expect(page.getByTestId("registration-screen")).toBeVisible();
}

for (const [way, { scenario, paid, name }] of Object.entries(WAYS))
  for (const [width, height] of [[390, 844], [320, 568]]) {
    test(`a closed vote ${way} is not offered nor paid for, in every language at ${width}x${height}`, async ({ page }, info) => {
      test.slow();
      if (paid === null) info.annotations.push(UNNAMED);
      await page.setViewportSize({ width, height });
      await openPhone(page, scenario, "light", "", osOf(info.project.name));
      await name(page);
      await closedOnTheNameStep(page, true);
      await uncheckedOnTheNameStep(page, press(page), true);
      await closesAtConfirm(page, "wilma", press(page), pay(page), true);
    });

    if (paid === null) continue;
    test(`a registration ${way} that waited for a closed vote stops unpaid, in every language at ${width}x${height}`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width, height });
      await openPhone(page, scenario, "light", "", osOf(info.project.name));
      await name(page);
      await start(page);
      await stopsBeforePaying(page, press(page), true);
    });

    test(`a registration ${way} whose vote closed says what became of the money, in every language at ${width}x${height}`, async ({ page }, info) => {
      test.slow();
      // The next name is paid from the DashPay balance, as above.
      info.annotations.push(UNNAMED);
      await page.setViewportSize({ width, height });
      await openPhone(page, scenario, "light", "", osOf(info.project.name));
      await name(page);
      await start(page);
      await closesAfterPaying(page, paid, true);
      await anotherAfterPaying(page, paid, press(page), pay(page), true);
    });
  }

for (const [way, { scenario, name, again }] of Object.entries(WAYS))
  test(`a vote ${way} that closed since is asked about again, and one that closes is learnt on each step`, async ({ page }, info) => {
    test.slow();
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await lateOpenIsAskedAgain(page);
    await askedAgainWhenShown(page, () => again(page));
    await page.evaluate(() => void (window.__dwFixture!.world.dashpay.closedVotes = []));
    await again(page);
    await askedAgainAtContinue(page, press(page));
    await page.getByTestId("instant-offer-decline").tap();
    await page.getByTestId("registration-back").tap();
    await closesByItselfAtConfirm(page, press(page));
    await page.getByTestId("registration-choose-another").tap();
    await expect(page.getByTestId("registration-availability")).toHaveText(CLOSED);
    await closesWhileOpen(page, press(page));
  });

for (const [way, { scenario, name }] of Object.entries(WAYS))
  test(`a vote ${way} stays closed while the network is away, and nothing opens over its explanation`, async ({ page }, info) => {
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await explainedWhileAsking(page, press(page));
    await page.getByTestId("instant-offer-decline").tap();
    await page.getByTestId("registration-back").tap();
    await closesByItselfAtConfirm(page, press(page));
    await closedOutlivesTheNetwork(page, press(page));
  });

for (const [way, { scenario, name, paid }] of Object.entries(WAYS))
  test(`a name nobody new gets stays so when Confirm or the name step is left and come back to ${way}`, async ({ page }, info) => {
    test.slow();
    if (paid === null) info.annotations.push(UNNAMED);
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await closedOutlivesTheNameStep(page);
    await goneAtConfirm(page, press(page), pay(page));
  });

for (const [way, { scenario, name, paid }] of Object.entries(WAYS))
  test(`the newest answer about a name decides, a refused start among them ${way}`, async ({ page }, info) => {
    test.slow();
    if (paid === null) info.annotations.push(UNNAMED);
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await lateClosedChangesNothing(page, press(page));
    await refusedThenAnother(page, press(page), pay(page));
  });

for (const [way, { scenario, name, paid }] of Object.entries(WAYS)) {
  test(`what may have been sent ${way} stays said whatever becomes of the vote, in every language on the smallest phone`, async ({ page }, info) => {
    test.slow();
    if (paid === null) info.annotations.push(UNNAMED);
    await page.setViewportSize({ width: 320, height: 568 });
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await mayBeSentStays(page, press(page), pay(page), paid === null ? "register_name" : "start_registration", true);
  });

  test(`after what may have been sent ${way} and a reload, a refused start says nothing of money`, async ({ page }, info) => {
    if (paid === null) info.annotations.push(UNNAMED);
    const open = async () => {
      await openPhone(page, scenario, "light", "", osOf(info.project.name));
      await name(page);
    };
    await open();
    await closedAfterAReload(page, press(page), pay(page), paid === null ? "register_name" : "start_registration", open);
  });

  if (paid !== null)
    for (const pressed of [false, true])
      test(`a vote that closes on Confirm for the name of an identity paid ${way} says nothing of money, ${pressed ? "a start refused" : "nothing pressed"}`, async ({ page }, info) => {
        info.annotations.push(UNNAMED);
        await openPhone(page, scenario, "light", "", osOf(info.project.name));
        await name(page);
        await start(page);
        await closesOnAReviewedName(page, press(page), pay(page), pressed);
      });

  test(`an answer after a refusal ${way} decides even if it is the one from before`, async ({ page }, info) => {
    if (paid === null) info.annotations.push(UNNAMED);
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await theSameAnswerDecidesToo(page, press(page), pay(page));
  });
}

test("a name nobody new gets stays so on the payment step, and the focus goes to its title", async ({ page }, info) => {
  test.slow();
  await openPhone(page, "empty-activity", "light", "", osOf(info.project.name));
  await setSyncing(page, true);
  await WAYS["of a new identity"].name(page);
  await page.getByTestId("registration-sync-wait").waitFor();
  await closesIn(page, "wilma", 3600);
  await page.getByTestId("registration-name-field").fill("wilma");
  await setDash(page, 150_000_000);
  await setSyncing(page, false);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-pay-with")).toBeVisible();
  await goneAtThePaymentStep(page, press(page));
});

test("a vote that closes under the choice of what pays takes it away, and the focus goes to Confirm's title", async ({ page }, info) => {
  await openPhone(page, "dashpay-no-identity", "light", "", osOf(info.project.name));
  await WAYS["of a new identity"].name(page);
  await voteIs(page, "wilma", "open");
  await page.getByTestId("registration-name-field").fill("wilma");
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").tap();
  await page.getByTestId("instant-offer-decline").tap();
  await page.getByTestId("registration-source").tap();
  await expect(page.getByTestId("registration-source-sheet")).toBeVisible();
  await voteIs(page, "wilma", "closed");
  await namesChanged(page);
  await expect(page.getByTestId("registration-source-sheet")).toHaveCount(0);
  await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
  await expect(page.getByTestId("registration-confirm").getByRole("heading", { level: 2 })).toBeFocused();
});

for (const later of [false, true])
  test(`a vote that closes ${later ? "long after" : "while"} the payment step starts to wait for a Shielded balance whose read hangs takes its place`, async ({ page }, info) => {
    await openPhone(page, "dashpay-no-identity", "light", "", osOf(info.project.name));
    await setShielded(page, { quoteHangs: true });
    await setSyncing(page, true);
    await WAYS["of a new identity"].name(page);
    await page.getByTestId("registration-sync-wait").waitFor();
    await closesIn(page, "wilma", 3600);
    await page.getByTestId("registration-name-field").fill("wilma");
    await setSyncing(page, false);
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await page.getByTestId("registration-next").tap();
    await closedOutlivesAHangingRead(page, press(page), later);
  });

for (const [what, quoteFails, shielded] of [
  ["can pay", false, async (page: Page) => expect(page.getByTestId("pay-with-shielded").getByRole("radio")).toBeEnabled()],
  ["can't be read", true, async (page: Page) => expect(page.getByTestId("pay-with-shielded-reason")).toHaveText("Dash Platform did not answer. Try again.")],
] as const)
  test(`a closed vote is refused before anything is picked to pay from, with a Shielded balance that ${what}`, async ({ page }, info) => {
    test.slow();
    await openPhone(page, "dashpay-no-identity", "light", "", osOf(info.project.name));
    await setShielded(page, { quoteFails });
    await setSyncing(page, true);
    await WAYS["of a new identity"].name(page);
    await page.getByTestId("registration-sync-wait").waitFor();
    await setSyncing(page, false);
    await expect(page.getByTestId("registration-sync-wait")).toHaveCount(0);
    await refusedBeforeASource(page, press(page), () => shielded(page));
  });

for (const [what, quoteFails] of [["can pay", false], ["can't be read", true]] as const)
  test(`a phone settles what pays before the name, and a vote that closes takes its place on Confirm, with a Shielded balance that ${what}`, async ({ page }, info) => {
    await openPhone(page, "dashpay-no-identity", "light", "", osOf(info.project.name));
    await setShielded(page, { quoteFails });
    await WAYS["of a new identity"].name(page);
    if (quoteFails) {
      await expect(page.getByTestId("pay-with-shielded-reason")).toBeVisible();
      await expect(page.getByTestId("registration-name-field")).toHaveCount(0);
      await page.getByTestId("pay-with-core").tap();
      await page.getByTestId("registration-next").tap();
    }
    await closesIn(page, "wilma", 3600);
    await page.getByTestId("registration-name-field").fill("wilma");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await page.getByTestId("registration-next").tap();
    await page.getByTestId("instant-offer-decline").tap();
    await expect(page.getByTestId("registration-source")).toContainText(quoteFails ? "Dash" : "Shielded");
    // Its quote fails now as well: the closed vote stands in place of that too.
    await setShielded(page, { quoteFails: true });
    await voteIs(page, "wilma", "closed");
    await namesChanged(page);
    await expect(page.getByTestId("registration-error")).toHaveText(CLOSED);
    for (const id of ["registration-source", "registration-cost", "registration-quote-failed", "registration-pay", "registration-receive"]) await expect(page.getByTestId(id)).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.includes("start_registration"))).toBe(false);
  });

test("Home keeps why there is no username while a failed read is tried again", async ({ page }, info) => {
  await openPhone(page, "dashpay-no-username", "light", "&fail=registrations:none", osOf(info.project.name));
  await homeKeepsItsCard(page);
});

test("a vote that closes under the question about a stuck payment takes it away, but not from a start under way", async ({ page }, info) => {
  test.slow();
  await openPhone(page, "tools-stuck-funding", "light", "", osOf(info.project.name));
  await stuckFunding(page);
  await WAYS["of a new identity"].name(page);
  // The test data starts past a stuck payment only from the Dash wallet.
  const fromDash = async () => {
    const source = page.getByTestId("registration-source");
    if ((await source.textContent())!.includes("Shielded")) {
      await source.tap();
      await page.getByTestId("registration-source-sheet").getByTestId("pay-with-core").tap();
      await expect(page.getByTestId("registration-source-sheet")).toHaveCount(0);
    }
    await expect(source).toContainText("Dash");
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await pay(page)();
  };
  await closesUnderTheWedge(page, press(page), fromDash, () => authorize(page, page.getByTestId("registration-wedge-ok")));
});

for (const [width, height] of [[390, 844], [320, 568]])
  test(`a name read again moves nothing at ${width}x${height}`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    const { scenario, name } = WAYS["from the DashPay balance"];
    await openPhone(page, scenario, "light", "", osOf(info.project.name));
    await name(page);
    await rereadMovesNothing(page, press(page));
  });

for (const way of ["of a new identity", "from an invitation"])
  test(`a closed Confirm ${way} is whole at text size 1.3 on the smallest phone, in every language`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 320, height: 568 });
    const { scenario, name } = WAYS[way];
    await openPhone(page, scenario, "light", "&textScale=1.3", osOf(info.project.name));
    await name(page);
    await closesByItselfAtConfirm(page, press(page));
    await expectLanguagesFit(page, async (lang) => {
      // The page scrolls far enough to show it whole.
      await page.getByTestId("registration-error").evaluate((el) => el.scrollIntoView({ block: "center" }));
      await expect.poll(() => hiddenLines(page, "registration-error"), { message: lang }).toEqual([]);
      // Each word of the button stays on its pill, whose ends are round.
      const spills = await page.getByTestId("registration-choose-another").evaluate((el) => {
        const pill = el.getBoundingClientRect();
        const round = Math.min(parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0, pill.height / 2);
        const range = document.createRange();
        range.selectNodeContents(el);
        return [...range.getClientRects()].filter((r) => r.width > 1).flatMap((r) => {
          const off = Math.max(pill.top + round - (r.top + 3), r.bottom - 3 - (pill.bottom - round), 0);
          const inset = round - Math.sqrt(Math.max(round * round - off * off, 0));
          return r.left < pill.left + inset + 2 || r.right > pill.right - inset - 2 ? [`${Math.round(r.left)}–${Math.round(r.right)} in ${Math.round(pill.left + inset)}–${Math.round(pill.right - inset)}`] : [];
        });
      });
      expect(spills, lang).toEqual([]);
    });
  });

test("Home says at once why there is no username", async ({ page }, info) => {
  await page.setViewportSize({ width: 320, height: 568 });
  await homeSaysWhyAtOnce(page, () => openPhone(page, "dashpay-no-username", "light", "&hold=registrations", osOf(info.project.name)), PAID);
});

test("the wallet's own open vote has nothing to go on to, and an instant username can be had", async ({ page }, info) => {
  test.slow();
  const { scenario, name } = WAYS["from the DashPay balance"];
  await openPhone(page, scenario, "light", "", osOf(info.project.name));
  await name(page);
  await ownVoteIsAnswered(page, press(page));
});
