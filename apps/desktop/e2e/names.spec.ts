import { expect, test, type Page } from "@playwright/test";
import { ID_1, LONG_CONTEST_LABEL } from "../src/fixture/names";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";

// MG-11: Masternodes ▸ Username voting on the fixture (MG-07's contests and voters): the list with
// search, the pane's tally and voters, the vote sheet and its result with an unconfirmed vote that
// Check again finds, and the states (empty, browsing only, watch-only, unavailable, ending, ended,
// partial), with 0 serious axe issues. The clock is pinned to FIXTURE_NOW.

async function open(page: Page, scenario: string, theme: "light" | "dark" = "light", clock: "fixed" | "installed" = "fixed") {
  const errors = trackPageErrors(page);
  if (clock === "fixed") await page.clock.setFixedTime(FIXTURE_NOW);
  else await page.clock.install({ time: FIXTURE_NOW });
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-masternodes").click();
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  await page.getByTestId("masternodes-tabs-names").click();
  return errors;
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`username voting ${theme}: own active contests come first and have a marker`, async ({ page }) => {
    const errors = await open(page, "names-owned", theme);
    const titles = page.getByTestId("names-list").locator(".mg-row-title");
    const labels = ["mara", "dash-pay", "c0ra", "a11ce"];
    await expect(titles).toHaveText(labels);
    await expect(page.getByTestId("name-row-mara")).toHaveAttribute("aria-current", "true");
    for (const label of ["mara", "dash-pay"]) {
      await expect(page.getByTestId(`name-row-${label}`).getByText("Your username", { exact: true })).toBeVisible();
    }
    await expect(page.getByTestId("names-list").getByText("Your username", { exact: true })).toHaveCount(2);
    await expect(page.getByTestId("name-row-c0ra")).toContainText("Voting ended");
    await page.getByTestId("names-sort").click();
    await page.getByTestId("names-sort-name").click();
    await expect(titles).toHaveText(["dash-pay", "mara", "a11ce", "c0ra"]);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`username voting ${theme}: rows, tally, voters and search; 0 serious axe issues`, async ({ page }) => {
    const errors = await open(page, "names", theme);
    await expect(page.getByTestId("name-row-a11ce")).toHaveAttribute("aria-current", "true");
    await expect(page.getByTestId("name-row-a11ce")).toContainText("2 contenders");
    await expect(page.getByTestId("name-row-a11ce")).toContainText("You: 2 of 3 voted");
    await expect(page.getByTestId("name-row-a11ce")).toContainText("18 votes");
    await expect(page.getByTestId("names-list").getByText("Your username", { exact: true })).toHaveCount(0);
    await expect(page.getByTestId("name-pane-lead")).toHaveText("Alice (8ZtW…R97P) leads with 9 of 18 votes");
    await expect(page.getByTestId("name-tally").locator("li")).toHaveCount(4);
    await expect(page.getByTestId("name-pane-masternodes")).toContainText("Votes Lock · No votes left");
    await expect(page.getByTestId("name-pane-masternodes")).toContainText("No vote yet · 5 votes left");
    await expect(page.getByTestId("name-vote")).toBeEnabled();
    // The header's Governance actions belong to the Governance tab.
    await expect(page.getByTestId("governance-create")).toHaveCount(0);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    // DPNS's comparison: "Alice" finds a11ce.
    await page.getByTestId("names-search").locator("input").fill("Alice");
    await expect(page.getByTestId("names-list").locator("li")).toHaveCount(1);
    await page.getByTestId("names-search").locator("input").fill("bob");
    await expect(page.getByTestId("names-no-match")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`username vote sheet ${theme}: voters at their limit off, an unconfirmed vote checked again`, async ({ page }) => {
    const errors = await open(page, "names-vote-mixed", theme);
    await page.getByTestId("name-vote").click();
    const sheet = page.getByTestId("name-vote-sheet");
    await expect(sheet).toBeVisible();
    // No choice is preset; the evonode used its 5 votes on a11ce, the two others start checked.
    await expect(page.getByTestId("name-vote-send")).toBeDisabled();
    await expect(sheet.getByTestId("name-vote-node-b2b2b2b2").locator("input")).toBeDisabled();
    await expect(sheet.getByTestId("name-vote-node-b2b2b2b2")).toContainText("No votes left");
    await expect(sheet.getByTestId("name-vote-node-c3c3c3c3")).toContainText("PoSe banned, still votes on names");
    await expect(page.getByTestId("name-vote-privacy")).toBeVisible();
    await expect(page.getByTestId("name-vote-selection")).toHaveText("2 masternodes · weight 2 · no fee");
    // The present choice is off for the voter already on it.
    await sheet.getByTestId("name-choice-id:8ZtWrmgDwJHJnwyoNNsCs5CbE5LedD8eKzmTzpRzR97P").click();
    await expect(sheet.getByTestId("name-vote-node-a1a1a1a1")).toContainText("Votes Alice (8ZtW…R97P) already");
    await expect(page.getByTestId("name-vote-selection")).toHaveText("1 masternode · weight 1 · no fee");
    await sheet.getByTestId("name-choice-abstain").click();
    await expect(page.getByTestId("name-vote-send")).toHaveText("Vote Abstain");
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("name-vote-passphrase").fill("demo");
    await page.getByTestId("name-vote-send").click();
    await expect(page.getByTestId("name-vote-result-title")).toHaveText("0 of 2 votes counted · 1 not confirmed yet");
    await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toContainText("Unconfirmed");
    await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toContainText("check again in a minute");
    await expect(page.getByTestId("name-vote-result-c3c3c3c3")).toContainText("Platform's masternode list doesn't have it yet.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    // The vote did land: the re-read shows the choice, so it counts.
    await page.getByTestId("name-vote-check").click();
    await expect(page.getByTestId("name-vote-result-title")).toHaveText("1 of 2 votes counted");
    await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toContainText("Platform now shows this choice");
    await expect(page.getByTestId("name-vote-check")).toHaveCount(0);
    await expect(page.getByTestId("name-vote-done")).toBeFocused();
    await page.getByTestId("name-vote-done").click();
    await expect(sheet).toBeHidden();
    expect(errors).toEqual([]);
  });
}

test("a counted vote moves the tally and the row's You:", async ({ page }) => {
  await open(page, "names");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-id:4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("2 of 2 votes counted");
  await expect(page.getByTestId("name-vote-check")).toHaveCount(0);
  await page.getByTestId("name-vote-done").click();
  await expect(page.getByTestId("name-pane-lead")).toHaveText("Alice (8ZtW…R97P) leads with 8 of 19 votes");
  await expect(page.getByTestId("name-tally-id:4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF")).toContainText("6");
  await expect(page.getByTestId("name-row-a11ce")).toContainText("You: 3 of 3 voted");
});

test("a Check again that can't read says so and counts nothing; the tab says its votes may be out of date", async ({ page }) => {
  const errors = await open(page, "names-check-fails");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-abstain").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("1 of 2 votes counted · 1 not confirmed yet");
  await page.getByTestId("name-vote-check").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("name-vote-check-error")).toHaveText("Couldn't check again. Couldn't reach Dash Platform. Try again in a moment.");
  await expect(page.getByRole("status").filter({ hasText: "Couldn't check again." })).toHaveCount(1);
  // The keyboard user is still on Check again.
  await expect(page.getByTestId("name-vote-check")).toBeFocused();
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("1 of 2 votes counted · 1 not confirmed yet");
  await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toContainText("Unconfirmed");
  await page.getByTestId("name-vote-done").click();
  await expect(page.getByTestId("names-stale")).toContainText("These votes may be out of date.");
  await expect(page.getByTestId("name-pane")).toBeVisible();
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  expect(errors).toEqual([]);
});

const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, cmd);
const ID_2 = "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF";

test("an unchecked masternode is not sent (review m1)", async ({ page }) => {
  const errors = await open(page, "names");
  await page.getByTestId("name-vote").click();
  const sheet = page.getByTestId("name-vote-sheet");
  await sheet.getByTestId(`name-choice-id:${ID_2}`).click();
  await expect(page.getByTestId("name-vote-selection")).toHaveText("2 masternodes · weight 2 · no fee");
  await sheet.getByTestId("name-vote-node-c3c3c3c3").locator("input").uncheck();
  await expect(page.getByTestId("name-vote-selection")).toHaveText("1 masternode · weight 1 · no fee");
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("1 of 1 vote counted");
  await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toBeVisible();
  await expect(page.getByTestId("name-vote-result-c3c3c3c3")).toHaveCount(0);
  await page.getByTestId("name-vote-done").click();
  // Only a1 moved from 8ZtW…R97P (9 → 8) to 4EfA…iSeF (4 → 5); c3 still has no vote.
  await expect(page.getByTestId(`name-tally-id:${ID_2}`).locator(".mg-tally-votes")).toHaveText("5");
  await expect(page.getByTestId("name-pane-masternodes")).toContainText("No vote yet · 5 votes left");
  expect(errors).toEqual([]);
});

test("Lock on dash-pay moves the evonode's weight from Abstain (review m2)", async ({ page }) => {
  const errors = await open(page, "names");
  await page.getByTestId("name-row-dash-pay").click();
  await expect(page.getByTestId("name-pane-lead")).toHaveText("No contender has a vote yet");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-lock").click();
  await expect(page.getByTestId("name-vote-selection")).toHaveText("3 masternodes · weight 6 · no fee");
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("3 of 3 votes counted");
  await page.getByTestId("name-vote-done").click();
  await expect(page.getByTestId("name-tally-lock").locator(".mg-tally-votes")).toHaveText("6");
  await expect(page.getByTestId("name-tally-abstain").locator(".mg-tally-votes")).toHaveText("0");
  await expect(page.getByTestId("name-pane-lead")).toHaveText("Lock leads with 6 of 6 votes: if voting ended now, nobody would get the name");
  expect(errors).toEqual([]);
});

test("two clicks on Vote in one task send one batch, and the result stays (review m3)", async ({ page }) => {
  const errors = await open(page, "names");
  await page.getByTestId("name-vote").click();
  await page.getByTestId(`name-choice-id:${ID_2}`).click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  // Both clicks run before React renders, so `busy` can't stop the second.
  await page.getByTestId("name-vote-send").evaluate((b: HTMLButtonElement) => {
    b.click();
    b.click();
  });
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("2 of 2 votes counted");
  expect(await calls(page, "governance_vote_name")).toBe(1);
  await expect(page.getByTestId("name-vote-result")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a Check again that reads the vote still missing says when it checked (review n2)", async ({ page }) => {
  const errors = await open(page, "names-still-unconfirmed");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-abstain").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-result-title")).toHaveText("1 of 2 votes counted · 1 not confirmed yet");
  await expect(page.getByTestId("name-vote-check-note")).toHaveCount(0);
  await page.getByTestId("name-vote-check").click();
  const still = /^Checked at \d{1,2}:\d{2}\s[AP]M · still not confirmed\.$/;
  await expect(page.getByTestId("name-vote-check-note")).toHaveText(still);
  await expect(page.getByRole("status").filter({ hasText: "still not confirmed" })).toHaveText(still);
  await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toContainText("Unconfirmed");
  await expect(page.getByTestId("name-vote-check")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Vote sends nothing once the end time passed, without waiting for the clock's tick (review n1)", async ({ page }) => {
  await open(page, "names-ending", "light", "installed");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-lock").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await expect(page.getByTestId("name-vote-send")).toBeEnabled();
  // The clock passes the end; no timer has run, so the sheet has not re-rendered.
  await page.clock.setSystemTime(FIXTURE_NOW.getTime() + (3 * 3600 + 1) * 1000);
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-closed")).toHaveText("Voting on this name has ended.");
  await expect(page.getByTestId("name-vote-send")).toBeDisabled();
  expect(await calls(page, "governance_vote_name")).toBe(0);
});

test("Vote goes off at the end time itself, not at the clock's next 30 s tick (review n1)", async ({ page }) => {
  await open(page, "names-ending-odd", "light", "installed");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-lock").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await expect(page.getByTestId("name-vote-send")).toBeEnabled();
  // The sheet's 30 s tick runs on whole half-minutes from its mount and the end is 15 s off them, so
  // from the end to half a second after it only the timer to the end can close the sheet.
  const end = FIXTURE_NOW.getTime() + (3 * 3600 + 15) * 1000;
  await page.clock.runFor(end + 500 - (await page.evaluate(() => Date.now())));
  await expect(page.getByTestId("name-vote-closed")).toHaveText("Voting on this name has ended.");
  await expect(page.getByTestId("name-vote-send")).toBeDisabled();
});

test("Vote goes off when the contest ends under the open sheet", async ({ page }) => {
  await open(page, "names-ending", "light", "installed");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-lock").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await expect(page.getByTestId("name-vote-send")).toBeEnabled();
  await page.clock.setSystemTime(FIXTURE_NOW.getTime() + (3 * 3600 + 1) * 1000);
  await page.clock.runFor(31_000);
  await expect(page.getByTestId("name-vote-closed")).toHaveText("Voting on this name has ended.");
  await expect(page.getByRole("status").filter({ hasText: "Voting on this name has ended." })).toHaveCount(1);
  await expect(page.getByTestId("name-vote-send")).toBeDisabled();
});

test("a wrong passphrase keeps the username vote sheet open and says so", async ({ page }) => {
  await open(page, "names");
  await page.getByTestId("name-vote").click();
  await page.getByTestId("name-choice-lock").click();
  await page.getByTestId("name-vote-passphrase").fill("wrong");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-error")).toHaveText("The passphrase you entered was incorrect.");
  await expect(page.getByTestId("name-vote-result")).toHaveCount(0);
});

test("the tabs are a tablist: the arrow keys move between them", async ({ page }) => {
  await open(page, "names");
  await expect(page.getByTestId("masternodes-tabs-names")).toHaveAttribute("aria-selected", "true");
  await page.getByTestId("masternodes-tabs-names").press("ArrowLeft");
  await expect(page.getByTestId("masternodes-tabs-governance")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("masternodes-tabs-governance")).toBeFocused();
  await expect(page.getByTestId("governance-create")).toBeVisible();
});

/** Each state's scenario and what it shows. */
const STATES: { scenario: string; check: (page: Page) => Promise<void> }[] = [
  {
    scenario: "names-empty",
    check: async (page) => {
      await expect(page.getByTestId("names-empty")).toContainText("No usernames are being voted on");
    },
  },
  {
    scenario: "names-no-voters",
    check: async (page) => {
      await expect(page.getByTestId("names-browsing-only")).toBeVisible();
      await expect(page.getByTestId("name-vote")).toBeDisabled();
      await expect(page.getByTestId("name-vote-blocked")).toHaveText("No masternode in this wallet can vote on usernames");
    },
  },
  {
    scenario: "names-watch-only",
    check: async (page) => {
      await expect(page.getByTestId("names-notice-watch-only")).toBeVisible();
      await expect(page.getByTestId("name-vote")).toBeDisabled();
    },
  },
  {
    scenario: "names-list-unavailable",
    check: async (page) => {
      await expect(page.getByTestId("names-error")).toContainText("Couldn't read the votes on usernames");
      await expect(page.getByTestId("names-error")).toContainText("The masternode list hasn't loaded yet.");
      await expect(page.getByTestId("names-retry")).toBeEnabled();
    },
  },
  {
    scenario: "names-platform-unavailable",
    check: async (page) => {
      await expect(page.getByTestId("names-error")).toContainText("Couldn't reach Dash Platform. Try again in a moment.");
      await expect(page.getByTestId("names-retry")).toBeEnabled();
    },
  },
  {
    scenario: "names-ending",
    check: async (page) => {
      await expect(page.getByTestId("name-pane-chip")).toHaveText("Ends in 3 hours");
      await expect(page.getByTestId("name-vote")).toBeEnabled();
    },
  },
  {
    scenario: "names-ended",
    check: async (page) => {
      await expect(page.getByTestId("name-pane-chip")).toHaveText("Voting ended");
      await expect(page.getByTestId("name-closed")).toBeVisible();
      await expect(page.getByTestId("name-vote")).toBeDisabled();
      await expect(page.getByTestId("name-vote-blocked")).toHaveText("Voting on this name has ended");
    },
  },
  {
    scenario: "names-partial",
    check: async (page) => {
      await expect(page.getByTestId("name-partial")).toContainText("first 100 contenders");
      await expect(page.getByTestId("name-row-a11ce")).toContainText("2+ contenders");
    },
  },
];

for (const theme of FUNCTIONAL_THEMES) {
  for (const { scenario, check } of STATES) {
    test(`${scenario} ${theme}: 0 serious axe issues`, async ({ page }) => {
      const errors = await open(page, scenario, theme);
      await check(page);
      await fontsReady(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
}

test("voters the wallet has a label for are named by it in the pane, the sheet and the result (MG-09 F3)", async ({ page }) => {
  const errors = await open(page, "names-labelled");
  const pane = page.getByTestId("name-pane-masternodes");
  await expect(pane).toContainText("Home node · 203.0.113.7:19999");
  await expect(pane).toContainText("Evonode b2b2b2b2 · 198.51.100.21:19999");
  await expect(pane).toContainText("Masternode c3c3c3c3");
  await page.getByTestId("name-vote").click();
  const sheet = page.getByTestId("name-vote-sheet");
  await expect(sheet.getByTestId("name-vote-node-a1a1a1a1")).toContainText("Home node · 203.0.113.7:19999");
  await expect(sheet.getByTestId("name-vote-node-c3c3c3c3")).toContainText("Masternode c3c3c3c3");
  await sheet.getByTestId("name-choice-abstain").click();
  await page.getByTestId("name-vote-passphrase").fill("demo");
  await page.getByTestId("name-vote-send").click();
  await expect(page.getByTestId("name-vote-result-a1a1a1a1")).toContainText("Home node · 203.0.113.7:19999");
  expect(errors).toEqual([]);
});

test("contenders read by their own spelling of the name with the id, and by the id alone without one (F1)", async ({ page }) => {
  const errors = await open(page, "names");
  const ID_1 = "8ZtWrmgDwJHJnwyoNNsCs5CbE5LedD8eKzmTzpRzR97P";
  await expect(page.getByTestId(`name-tally-id:${ID_1}`)).toContainText("Alice (8ZtW…R97P)");
  await expect(page.getByTestId(`name-tally-id:${ID_2}`)).toContainText("4EfA…iSeF");
  await expect(page.getByTestId(`name-tally-id:${ID_2}`)).not.toContainText("(");
  await expect(page.getByTestId("name-pane-masternodes")).toContainText("Votes Alice (8ZtW…R97P)");
  await page.getByTestId("name-vote").click();
  const choice = page.getByTestId(`name-choice-id:${ID_1}`);
  await expect(choice).toContainText("Alice (8ZtW…R97P)");
  await choice.click();
  await expect(page.getByTestId("name-vote-send")).toHaveText("Vote for Alice (8ZtW…R97P)");
  await page.getByTestId("name-vote-cancel").click();
  await page.getByTestId("name-row-dash-pay").click();
  await expect(page.getByTestId(`name-tally-id:${ID_2}`)).toContainText("Dash-Pay (4EfA…iSeF)");
  expect(errors).toEqual([]);
});

test("a 63-character unhyphenated contender keeps its identity visible and stays inside its rows on desktop (issue 597)", async ({ page }) => {
  const errors = await open(page, "names-long-contender", "light");
  await fontsReady(page);

  const row = page.getByTestId(`name-row-${LONG_CONTEST_LABEL}`);
  await expect(row).toBeVisible();
  await expect(row.locator(".mg-row-sub")).toContainText("(8ZtW…R97P)");

  // Check list row, detail pane lead, tally rows, and masternode rows for overflow or overlap.
  const paneIssues = await page.evaluate((label) => {
    const issues: string[] = [];
    const overlap = (a: DOMRect, b: DOMRect) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
    const within = (child: DOMRect, parent: DOMRect, name: string) => {
      if (child.left < parent.left - 1 || child.right > parent.right + 1) {
        issues.push(`${name} [${child.left.toFixed(1)}, ${child.right.toFixed(1)}] outside [${parent.left.toFixed(1)}, ${parent.right.toFixed(1)}]`);
      }
    };

    const rowEl = document.querySelector<HTMLElement>(`[data-testid="name-row-${label}"]`)!;
    const rowRect = rowEl.getBoundingClientRect();
    const rowSub = rowEl.querySelector<HTMLElement>(".mg-row-sub")!;
    within(rowSub.getBoundingClientRect(), rowRect, "list row sub");
    if (rowSub.scrollWidth > rowSub.clientWidth + 1) issues.push(`list row sub clips: ${rowSub.scrollWidth} > ${rowSub.clientWidth}`);

    const pane = document.querySelector<HTMLElement>('[data-testid="name-pane"] .mg-pane')!;
    const paneRect = pane.getBoundingClientRect();

    const lead = pane.querySelector<HTMLElement>('[data-testid="name-pane-lead"]')!;
    const leadRow = lead.parentElement!;
    const leadStrong = leadRow.querySelector<HTMLElement>("strong")!;
    within(lead.getBoundingClientRect(), paneRect, "pane lead");
    if (lead.scrollWidth > lead.clientWidth + 1) issues.push(`pane lead overflows: ${lead.scrollWidth} > ${lead.clientWidth}`);
    if (overlap(leadStrong.getBoundingClientRect(), lead.getBoundingClientRect())) issues.push("pane lead overlaps Votes label");

    for (const tallyRow of pane.querySelectorAll<HTMLElement>(".mg-tally-row")) {
      const tr = tallyRow.getBoundingClientRect();
      within(tr, paneRect, "tally row");
      const title = tallyRow.querySelector<HTMLElement>(".mg-tally-title")!;
      const votes = tallyRow.querySelector<HTMLElement>(".mg-tally-votes")!;
      within(title.getBoundingClientRect(), tr, "tally title");
      within(votes.getBoundingClientRect(), tr, "tally votes");
      if (overlap(title.getBoundingClientRect(), votes.getBoundingClientRect())) issues.push("tally title overlaps vote count");
      for (const part of title.querySelectorAll<HTMLElement>(".copy-value, .copy-button, .chip")) {
        within(part.getBoundingClientRect(), tr, `tally part ${part.className}`);
        if (overlap(part.getBoundingClientRect(), votes.getBoundingClientRect())) issues.push(`tally ${part.className} overlaps vote count`);
      }
    }

    for (const mnRow of pane.querySelectorAll<HTMLElement>('[data-testid="name-pane-masternodes"] > li')) {
      const mr = mnRow.getBoundingClientRect();
      within(mr, paneRect, "pane masternode row");
      const [first, second] = [...mnRow.children] as HTMLElement[];
      within(first.getBoundingClientRect(), mr, "pane masternode name");
      within(second.getBoundingClientRect(), mr, "pane masternode line");
      if (second.scrollWidth > second.clientWidth + 1) issues.push(`pane masternode line overflows: ${second.scrollWidth} > ${second.clientWidth}`);
      if (overlap(first.getBoundingClientRect(), second.getBoundingClientRect())) issues.push("pane masternode name overlaps vote line");
    }

    return issues;
  }, LONG_CONTEST_LABEL);
  expect(paneIssues).toEqual([]);

  // Open the vote sheet and select the 63-character contender.
  await page.getByTestId("name-vote").click();
  const sheet = page.getByTestId("name-vote-sheet");
  await expect(sheet).toBeVisible();
  await sheet.getByTestId(`name-choice-id:${ID_1}`).click();
  await expect(page.getByTestId("name-vote-send")).toContainText("(8ZtW…R97P)");

  const sheetIssues = await page.evaluate(() => {
    const issues: string[] = [];
    const overlap = (a: DOMRect, b: DOMRect) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
    const within = (child: DOMRect, parent: DOMRect, name: string) => {
      if (child.left < parent.left - 1 || child.right > parent.right + 1) {
        issues.push(`${name} [${child.left.toFixed(1)}, ${child.right.toFixed(1)}] outside [${parent.left.toFixed(1)}, ${parent.right.toFixed(1)}]`);
      }
    };

    const sheetEl = document.querySelector<HTMLElement>('[data-testid="name-vote-sheet"]')!;
    const sheetRect = sheetEl.getBoundingClientRect();
    const title = sheetEl.querySelector<HTMLElement>(".sheet-title")!;
    const close = sheetEl.querySelector<HTMLElement>(".sheet-close")!;
    within(title.getBoundingClientRect(), sheetRect, "sheet title");
    if (overlap(title.getBoundingClientRect(), close.getBoundingClientRect())) issues.push("sheet title overlaps close button");

    for (const node of sheetEl.querySelectorAll<HTMLElement>('[data-testid^="name-vote-node-"]')) {
      const nr = node.getBoundingClientRect();
      const label = node.querySelector<HTMLElement>("label")!;
      const weight = node.querySelector<HTMLElement>(".mg-node-weight")!;
      const result = node.querySelector<HTMLElement>(".mg-node-result")!;
      const sub = node.querySelector<HTMLElement>(".mg-node-sub")!;
      for (const [el, name] of [[label, "label"], [weight, "weight"], [result, "result"], [sub, "sub"]] as const) {
        within(el.getBoundingClientRect(), nr, `voter ${name}`);
        if (el.scrollWidth > el.clientWidth + 1) issues.push(`voter ${name} overflows: ${el.scrollWidth} > ${el.clientWidth}`);
      }
      if (overlap(label.getBoundingClientRect(), weight.getBoundingClientRect())) issues.push("voter label overlaps weight");
      if (overlap(weight.getBoundingClientRect(), result.getBoundingClientRect())) issues.push("voter weight overlaps result");
    }

    const cancel = sheetEl.querySelector<HTMLElement>('[data-testid="name-vote-cancel"]')!;
    const send = sheetEl.querySelector<HTMLElement>('[data-testid="name-vote-send"]')!;
    within(cancel.getBoundingClientRect(), sheetRect, "Cancel button");
    within(send.getBoundingClientRect(), sheetRect, "Vote button");
    if (send.scrollWidth > send.clientWidth + 1) issues.push(`Vote button clips: ${send.scrollWidth} > ${send.clientWidth}`);
    if (overlap(cancel.getBoundingClientRect(), send.getBoundingClientRect())) issues.push("Vote button overlaps Cancel");

    return issues;
  });
  expect(sheetIssues).toEqual([]);
  expect(errors).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`username voting ${theme}: auto-loads pages as you scroll and finds contests across pages when searching`, async ({ page }) => {
    const errors = await open(page, "names-paginated", theme);
    const items = page.getByTestId("names-list").locator("li");
    await expect(items).toHaveCount(16);
    await expect(page.getByTestId("name-row-a11ce")).toBeVisible();
    await expect(page.getByTestId("name-row-br1an")).toHaveCount(0);

    // Scrolling the sentinel into view auto-loads page 2, then page 3.
    await page.getByTestId("names-sentinel").scrollIntoViewIfNeeded();
    await expect(items).toHaveCount(32);
    await page.getByTestId("names-sentinel").scrollIntoViewIfNeeded();
    await expect(items).toHaveCount(36);
    await expect(page.getByTestId("names-sentinel")).toHaveCount(0);

    // Voter state from page 3 merges cleanly into the selected detail pane.
    await page.getByTestId("name-row-br1an").click();
    await expect(page.getByTestId("name-row-br1an")).toContainText("You: 1 of 3 voted");
    await expect(page.getByTestId("name-pane-masternodes")).toContainText("Votes Brian (8ZtW…R97P)");
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("username voting search auto-loads remaining pages so matches beyond page 1 appear", async ({ page }) => {
  const errors = await open(page, "names-paginated");
  await expect(page.getByTestId("names-list").locator("li")).toHaveCount(16);
  // Searching "br" shrinks page 1 to 3 rows, pulling the sentinel into view and loading pages 2 & 3.
  await page.getByTestId("names-search").locator("input").fill("br");
  await expect(page.getByTestId("names-list").locator("li")).toHaveCount(10);
  for (const label of ["abraham", "br0wn", "br0", "br0ker", "brad", "bryan", "bruce", "brand0n", "br1an", "br1anfreeman"]) {
    await expect(page.getByTestId(`name-row-${label}`)).toBeVisible();
  }
  expect(errors).toEqual([]);
});

test("username voting search with zero page-1 matches auto-loads instead of flashing no-match", async ({ page }) => {
  const errors = await open(page, "names-paginated");
  await expect(page.getByTestId("names-list").locator("li")).toHaveCount(16);
  // "Brian" only exists on page 3 (br1an, br1anfreeman).
  await page.getByTestId("names-search").locator("input").fill("Brian");
  await expect(page.getByTestId("names-list").locator("li")).toHaveCount(2);
  await expect(page.getByTestId("name-row-br1an")).toBeVisible();
  await expect(page.getByTestId("name-row-br1anfreeman")).toBeVisible();
  // A truly absent query shows no-match only once all pages are exhausted.
  await page.getByTestId("names-search").locator("input").fill("zzzzz");
  await expect(page.getByTestId("names-no-match")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a failed next page shows inline retry without hiding loaded rows and recovers on Try again", async ({ page }) => {
  const errors = await open(page, "names-page-fails");
  const items = page.getByTestId("names-list").locator("li");
  await expect(items).toHaveCount(16);
  await page.getByTestId("names-sentinel").scrollIntoViewIfNeeded();
  await expect(page.getByTestId("names-more-error")).toBeVisible();
  await expect(page.getByTestId("names-stale")).toHaveCount(0);
  await expect(items).toHaveCount(16);
  await page.getByTestId("names-more-retry").click();
  await expect(page.getByTestId("names-more-error")).toHaveCount(0);
  await expect(items).toHaveCount(32);
  expect(errors).toEqual([]);
});
