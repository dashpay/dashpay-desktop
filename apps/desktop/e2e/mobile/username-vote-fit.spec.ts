import { fontsReady } from "../helpers";
import { LANGS } from "../languageFit";
import { hiddenLines, holdsWhilePriced, walkVote } from "../usernameVoteFit";
import { expect, test, type Page } from "./base";
import { openPhone, tab } from "./phone";

// The vote, its fee and the money at risk fit in every shipped language on a phone, a small one too.

const join = async (page: Page, name: string) => {
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill(name);
};

/** As long as a voted name gets. */
const LONG = "satoshi-nakamoto-xo";

const WAYS: Record<string, { scenario: string; extra?: string; voted: string; name: (page: Page, name: string) => Promise<void> }> = {
  "of a new identity": { scenario: "dashpay-no-identity", extra: "&mainnetLook=1", voted: "satoshi-fan", name: join },
  "from the DashPay balance": {
    scenario: "dashpay-one-username",
    voted: "diana",
    name: async (page, name) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
      await page.getByTestId("profile-usernames-row").tap();
      await page.getByTestId("profile-usernames-row-sheet").getByTestId("profile-add-username").tap();
      await page.getByTestId("registration-name-field").fill(name);
    },
  },
  "from an invitation": {
    scenario: "invitation-contested",
    voted: "diana",
    name: async (page, name) => {
      await page.getByTestId("home-invitation-card").locator("button, a").first().tap();
      await page.getByTestId("claim-accept").tap();
      await page.getByTestId("registration-name-field").fill(name);
    },
  },
  "with no known end": { scenario: "dashpay-no-identity", voted: "carol", name: join },
};
const osOf = (project: string) => (project.startsWith("android") ? "android" : "ios");

for (const [way, { scenario, extra, voted, name }] of Object.entries(WAYS)) {
  for (const width of [390, 320])
    test(`a voted username ${way} fits in every language at ${width}`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width, height: width === 320 ? 640 : 844 });
      await openPhone(page, scenario, "light", extra ?? "", osOf(info.project.name));
      await name(page, voted);
      await walkVote(page, (testId) => page.getByTestId(testId).tap(), width === 390);
    });

  // At 320x568 a few languages' last two lines need scrolling where a cost card holds the warning.
  if (voted !== "carol")
    for (const [width, height, under] of [[375, 667, 0], [360, 640, 0], [320, 568, way === "from an invitation" ? 0 : 2]])
      test(`the warning of a voted username ${way} shows above the actions at ${width}x${height}${under ? " but for two lines at most" : ""}, with an instant username and a long name`, async ({ page }, info) => {
        test.slow();
        await page.setViewportSize({ width, height });
        await openPhone(page, scenario, "light", "", osOf(info.project.name));
        await name(page, LONG);
        await page.getByTestId("registration-next").tap();
        await page.getByTestId("instant-offer-create").tap();
        await page.getByTestId("registration-next").tap();
        const pays = way === "of a new identity" ? ["core", "shielded", "platform"] : [null];
        const hidden: string[] = [];
        for (const source of pays) {
          if (source !== null) {
            await page.getByTestId("registration-source").tap();
            await page.getByTestId("registration-source-sheet").getByTestId(`pay-with-${source}`).tap();
            await expect(page.getByTestId("registration-source-sheet")).toHaveCount(0);
            // The row scrolls into view as it gets the focus back.
            await expect(page.getByTestId("registration-source")).toBeFocused();
            await page.locator("main").evaluate((el) => el.scrollTo(0, 0));
          }
          await expect(page.getByTestId("registration-pay")).toBeEnabled();
          for (const lang of [...LANGS, "en"]) {
            await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
            await expect(page.locator("html")).toHaveAttribute("lang", lang);
            await fontsReady(page);
            expect(await page.locator("main").evaluate((el) => el.scrollTop)).toBe(0);
            const lines = await hiddenLines(page, "registration-confirm-contested");
            if (lines.length > under) hidden.push(`${source ?? ""} ${lang} ${lines.join(", ")}`);
          }
        }
        expect(hidden).toEqual([]);
      });
}

test("a voted username's fee arrives on the name step and nothing moves, in every language", async ({ page }, info) => {
  test.slow();
  await page.setViewportSize({ width: 320, height: 640 });
  await openPhone(page, "dashpay-no-identity", "light", "", osOf(info.project.name));
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await holdsWhilePriced(page, ["alice", "carol"]);
});

for (const way of ["of a new identity", "from the DashPay balance"])
  test(`what pays for a voted username ${way} is whole on Confirm in every language, at a large text size too`, async ({ page }, info) => {
    test.slow();
    const cut: string[] = [];
    await page.setViewportSize({ width: 320, height: 640 });
    await openPhone(page, WAYS[way].scenario, "light", "", osOf(info.project.name));
    await WAYS[way].name(page, WAYS[way].voted);
    await page.getByTestId("registration-next").tap();
    await page.getByTestId("instant-offer-decline").tap();
    const value = page.locator(".registration-pay-with-row .ph-item-value");
    for (const scale of [1, 1.3]) {
      await page.evaluate((s) => document.documentElement.style.setProperty("--compact-text-scale", String(s)), scale);
      for (const lang of [...LANGS, "en"]) {
        await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await fontsReady(page);
        if (!(await value.evaluate((el) => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight + 1))) cut.push(`${lang} ×${scale} ${await value.textContent()}`);
      }
    }
    expect(cut).toEqual([]);
  });

const shieldedQuoteFails = (page: Page, fails: boolean) => page.evaluate((f) => void (window.__dwFixture!.world.pending.shielded!.quoteFails = f), fails);

/** What a wallet event has the app read again: the Shielded balance's quote among it. */
const balancesChanged = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
  });

/** A voted name typed, the Dash wallet picked for it, as the Shielded balance can't be read. */
async function namedUnread(page: Page) {
  await shieldedQuoteFails(page, true);
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  // The Dash wallet's payment is public: a phone asks before it pays from there instead.
  await expect(page.getByTestId("pay-with-shielded-reason")).toHaveText("Dash Platform did not answer. Try again.");
  await page.getByTestId("pay-with-core").tap();
  await page.getByTestId("registration-next").tap();
  await page.getByTestId("registration-name-field").fill("satoshi-fan");
}

test("a Shielded balance that couldn't be read, then is: nothing moves on the name step", async ({ page }, info) => {
  await openPhone(page, "dashpay-no-identity-mainnet", "light", "", osOf(info.project.name));
  await namedUnread(page);
  await expect(page.getByTestId("registration-availability")).toHaveText("Needs a vote (2 weeks). Fee: about 0.25 DASH.");
  await fontsReady(page);
  // Every place anything on the step takes from here on, and how each quote from the Shielded balance is answered.
  await page.evaluate(() => {
    type Invoke = (cmd: string, args: unknown, options: unknown) => Promise<unknown>;
    const w = window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke }; __places: string[]; __quotes: string[] };
    const step = document.querySelector('[data-testid="registration-name"]')!;
    const note = () => {
      if (!step.isConnected) return;
      const drawn = [...step.querySelectorAll("*")].filter((e) => !e.closest(".sr-only") && !e.parentElement!.closest("button"));
      const places = drawn.map((e) => {
        const r = e.getBoundingClientRect();
        return [e.getAttribute("data-testid") ?? e.tagName, r.left, r.top, r.right, r.bottom].map((v) => (typeof v === "number" ? Math.round(v) : v)).join(" ");
      });
      if (w.__places.at(-1) !== String(places)) w.__places.push(String(places));
    };
    w.__places = [];
    note();
    new MutationObserver(note).observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
    w.__quotes = [];
    const { invoke } = w.__TAURI_INTERNALS__;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args, options) => {
      const ofShielded = cmd === "registration_quote" && (args as { request: { funding: { kind: string } } }).request.funding.kind === "shielded";
      try {
        const answer = await invoke(cmd, args, options);
        if (ofShielded) w.__quotes.push("read");
        return answer;
      } catch (e) {
        if (ofShielded) w.__quotes.push("failed");
        throw e;
      }
    };
  });
  const quotes = () => page.evaluate(() => (window as unknown as { __quotes: string[] }).__quotes);
  const places = () => page.evaluate(() => (window as unknown as { __places: string[] }).__places);
  const before = await places();
  for (const part of ["registration-availability", "registration-voting-info", "registration-next"]) expect(before[0]).toContain(part);
  await shieldedQuoteFails(page, false);
  await balancesChanged(page);
  await expect.poll(quotes).toContain("read");
  await shieldedQuoteFails(page, true);
  await balancesChanged(page);
  await expect.poll(async () => (await quotes()).at(-1)).toBe("failed");
  // Continue asks the network once more, so what came before it is on the step by the time the offer opens over it.
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("instant-offer-decline")).toBeVisible();
  expect(await places()).toEqual(before);
  // Only the answer that came on the name step says Shielded can pay: every later one fails.
  await page.getByTestId("instant-offer-decline").tap();
  await page.getByTestId("registration-source").tap();
  await expect(page.getByTestId("registration-source-sheet").getByTestId("pay-with-shielded").getByRole("radio")).toBeEnabled();
});

test("a Shielded balance that couldn't be read, then is: nothing moves on Confirm, and it can pay", async ({ page }, info) => {
  await openPhone(page, "dashpay-no-identity-mainnet", "light", "", osOf(info.project.name));
  const boxes = () =>
    page.getByTestId("registration-confirm").evaluate((el) =>
      [...el.querySelectorAll(".registration-vote, .registration-offer, .ph-row, .registration-actions .dash-button")].map((e) => {
        const r = e.getBoundingClientRect();
        return [e.className, r.left, r.top, r.right, r.bottom].map((v) => (typeof v === "number" ? Math.round(v) : v)).join(" ");
      }),
    );
  await namedUnread(page);
  await page.getByTestId("registration-next").tap();
  await page.getByTestId("instant-offer-decline").tap();
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await expect(page.getByTestId("registration-source")).toContainText("Dash");
  await fontsReady(page);
  // The open choice says when each answer is in; Confirm stays behind it.
  await page.getByTestId("registration-source").tap();
  const shielded = page.getByTestId("registration-source-sheet").getByTestId("pay-with-shielded");
  await expect(shielded.getByTestId("pay-with-shielded-reason")).toHaveText("Dash Platform did not answer. Try again.");
  await expect(shielded.getByRole("radio")).toBeDisabled();
  const unread = await boxes();
  expect(unread.length).toBeGreaterThan(4);
  await shieldedQuoteFails(page, false);
  await balancesChanged(page);
  await expect(shielded.getByRole("radio")).toBeEnabled();
  expect(await boxes()).toEqual(unread);
  await shielded.tap();
  await expect(page.getByTestId("registration-source")).toContainText("Shielded");
  await expect(page.getByTestId("registration-fee")).toHaveText("0.25 DASH");
});
