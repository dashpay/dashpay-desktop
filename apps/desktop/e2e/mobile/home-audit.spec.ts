import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { openActivity, openPhone, openShortcutEditor, settle } from "./phone";
import { expectRowsCentred, rowCentres } from "./rowGeometry";

// Home, the header and History as a designer measures them (each test names the audit entry it
// guards): one History card and one day heading on Home and Activity, one gap from any card to
// History's title, one round button, one icon treatment for the shortcuts, a sync pill that never
// pushes the network capsule aside, a list whose title is its primary line.

async function home(page: Page, scenario: string, extra = "", theme: "light" | "dark" = "light") {
  await openPhone(page, scenario, theme, `&safeTop=47&safeBottom=34${extra}`);
  // Home as a reader sees it: nothing under the band still kept unseen, the total settled, History
  // drawn (its first row, or the state it shows instead) and no DashPay card still being looked up.
  await page.getByTestId("hero-amount").waitFor();
  await expect(page.getByTestId("page-home")).not.toHaveAttribute("data-kept-pending");
  await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling");
  await expect(page.getByTestId("shortcut-card")).toBeVisible();
  await page.locator('.page-overview :is(.tx-row, [data-testid="history-syncing"], [data-testid="history-empty"], [data-testid="overview-group-0"])').first().waitFor();
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await settle(page);
}

/** The first History card's geometry and its day heading's, on the page shown. */
function historyCard(page: Page, root: string) {
  return page.evaluate((root) => {
    const scope = document.querySelector(root)!;
    const card = scope.querySelector(".tx-group-rows")!;
    const box = card.getBoundingClientRect();
    const rows = [...card.querySelectorAll(":scope > li .tx-row")].map((r) => r.getBoundingClientRect());
    const style = getComputedStyle(card);
    return {
      left: box.left,
      day: scope.querySelector(".tx-group-day")!.getBoundingClientRect().left,
      over: rows[0].top - box.top,
      under: box.bottom - rows[rows.length - 1].bottom,
      radius: style.borderRadius,
      shadow: style.boxShadow,
    };
  }, root);
}

test("A-05, A-06, A-33: Home and Activity draw one History card and one day heading", async ({ page }) => {
  await home(page, "funded");
  await page.locator(".page-overview .tx-group-rows").first().waitFor();
  const onHome = await historyCard(page, ".page-overview");
  await openActivity(page);
  await page.locator(".page-activity .tx-group-rows").first().waitFor();
  await settle(page);
  const onActivity = await historyCard(page, ".page-activity");
  for (const c of [onHome, onActivity]) {
    expect(c.day).toBe(c.left);
    expect(Math.abs(c.over - c.under)).toBeLessThanOrEqual(0.5);
    expect(c.radius).toBe("16px");
  }
  expect(onActivity.shadow).toBe(onHome.shadow);
});

for (const [scenario, before] of [
  ["funded", "the DashPay offer"],
  ["dropped-several", "a notice"],
  ["fiat-testnet-dashpay", "the action card"],
] as const)
  test(`A-14: History's title sits 16 under ${before}`, async ({ page }) => {
    await home(page, scenario);
    const gap = await page.evaluate(() => {
      const title = document.querySelector(".page-overview .history-title")!.getBoundingClientRect();
      const above = [...document.querySelectorAll<HTMLElement>(".page-overview :is(.home-notices > *, .page-column > *, [data-testid='shortcut-card'])")]
        .map((e) => e.getBoundingClientRect())
        .filter((r) => r.height > 0 && r.bottom <= title.top)
        .reduce((a, r) => Math.max(a, r.bottom), -Infinity);
      return title.top - above;
    });
    expect(Math.abs(gap - 16)).toBeLessThanOrEqual(0.5);
  });

for (const [what, extra] of [
  ["offline", "&offline=1"],
  ["syncing", ""],
] as const)
  test(`A-11: the ${what} pill takes the capsule's place at the band's centre; the balance does not move`, async ({ page }) => {
    await home(page, what === "syncing" ? "empty-syncing" : "funded", extra);
    const pill = page.getByTestId("hero-sync");
    await expect(pill).toBeVisible();
    const m = await page.evaluate(() => {
      const band = document.querySelector(".hero-band")!.getBoundingClientRect();
      const pill = document.querySelector('[data-testid="hero-sync"]')!.getBoundingClientRect();
      const capsule = document.querySelector(".hero-band .network-capsule")!.getBoundingClientRect();
      return { band: band.left + band.width / 2, pill: pill.left + pill.width / 2, capsule: capsule.width, amount: document.querySelector('[data-testid="hero-amount"]')!.getBoundingClientRect().top };
    });
    expect(Math.abs(m.pill - m.band)).toBeLessThanOrEqual(1);
    expect(m.capsule).toBeLessThanOrEqual(1);
    await home(page, what === "syncing" ? "empty" : "funded");
    const still = await page.getByTestId("hero-amount").evaluate((el) => el.getBoundingClientRect().top);
    expect(Math.abs(still - m.amount)).toBeLessThanOrEqual(0.5);
  });

test("A-66: the sync percentage is whole, and the sync sheet shows the pill's figure", async ({ page }) => {
  await home(page, "empty-syncing");
  const pill = page.getByTestId("hero-sync");
  await expect(pill).toHaveText(/^Syncing \d+%$/);
  const text = (await pill.textContent())!;
  await pill.tap();
  await expect(page.getByTestId("sync-sheet-state")).toHaveText(text);
});

/** Each round button's visible disc: its size and fill. */
function discs(page: Page, selector: string) {
  return page.locator(selector).evaluateAll((els) =>
    els
      .filter((e) => e.getBoundingClientRect().width > 0)
      .map((e) => {
        const before = getComputedStyle(e, "::before");
        const box = e.getBoundingClientRect();
        const inset = parseFloat(before.top) || 0;
        return { id: (e as HTMLElement).dataset.testid ?? e.className, target: box.width, disc: box.width - 2 * inset, fill: before.backgroundColor };
      }),
  );
}

test("A-13: the bar's and the list's round buttons are one size and one fill on a page", async ({ page }) => {
  await home(page, "funded");
  for (const d of await discs(page, ".compact-topbar .compact-icon-button:not(.compact-profile, .compact-back)")) expect(d.disc, `Home ${d.id}`).toBe(36);
  const avatar = await page.evaluate(() => document.querySelector(".compact-profile > .contact-avatar")?.getBoundingClientRect().width ?? 36);
  expect(avatar).toBe(36);
  await openActivity(page);
  await settle(page);
  const list = await discs(page, ".page-activity :is(.overflow-button, .filter-button), .compact-topbar .compact-icon-button:not(.compact-profile, .compact-back)");
  expect(list.length).toBeGreaterThan(1);
  for (const d of list) {
    expect(d.target, d.id).toBeGreaterThanOrEqual(44);
    expect(d.disc, d.id).toBe(36);
    expect(d.fill, d.id).toBe(list[0].fill);
  }
});

test("A-34: the four shortcuts are peers: one disc treatment", async ({ page }) => {
  await home(page, "funded");
  const looks = await page.locator('[data-testid="shortcut-card"] .vbadge').evaluateAll((els) => els.map((e) => (e.classList.contains("is-tint") ? "tint" : "other")));
  expect(looks).toEqual(["tint", "tint", "tint", "tint"]);
});

test("A-32, A-72: a row's title and amount are its primary line, and a dropped row reads quiet in both", async ({ page }) => {
  await home(page, "dropped-several");
  await page.locator(".page-overview .tx-row").first().waitFor();
  const m = await page.evaluate(() => {
    const size = (el: Element | null) => (el ? getComputedStyle(el).fontSize : null);
    const row = document.querySelector(".page-overview .tx-row")!;
    const problem = [...document.querySelectorAll(".page-overview .tx-row")].find((r) => r.querySelector(".tx-row-title.is-problem"));
    return {
      title: size(row.querySelector(".tx-row-title")),
      amount: size(row.querySelector(".tx-row-amount")),
      time: size(row.querySelector(".tx-row-time")),
      problem: problem ? { title: getComputedStyle(problem.querySelector(".tx-row-title")!).color, amount: getComputedStyle(problem.querySelector(".tx-row-amount")!).color } : null,
    };
  });
  expect(m.title).toBe("15px");
  expect(m.amount).toBe("15px");
  expect(m.time).toBe("13px");
  expect(m.problem).not.toBeNull();
  expect(m.problem!.amount).toBe(m.problem!.title);
});

test("A-37: a row's note and its time are set apart", async ({ page }) => {
  await home(page, "dashpay-history-contacts");
  await openActivity(page);
  await settle(page);
  const lines = await page.locator(".page-activity .tx-row-subtitle").evaluateAll((els) =>
    els.map((e) => ({ text: !!e.querySelector(".tx-row-party, .tx-row-note"), time: !!e.querySelector(".tx-row-time"), sep: !!e.querySelector(".tx-row-sep") })),
  );
  const both = lines.filter((l) => l.text && l.time);
  expect(both.length).toBeGreaterThan(0);
  for (const l of both) expect(l.sep).toBe(true);
});

test("A-65: a day this year is named without the year", async ({ page }) => {
  await home(page, "funded");
  await openActivity(page);
  await settle(page);
  const days = await page.locator(".page-activity .tx-group-day").allTextContents();
  const year = String(FIXTURE_NOW.getFullYear());
  expect(days.length).toBeGreaterThan(2);
  for (const d of days.filter((d) => !/^(Today|Yesterday)$/.test(d))) expect(d).not.toContain(year);
});

test("A-36: frequent contacts fill their card's width", async ({ page }) => {
  await home(page, "dashpay-frequent-many");
  await page.locator(".page-overview .home-frequent .pay-frequent-chip").first().waitFor();
  const m = await page.evaluate(() => {
    const card = document.querySelector(".page-overview .home-frequent .pay-frequent-chips")!.getBoundingClientRect();
    const chips = [...document.querySelectorAll(".page-overview .home-frequent .pay-frequent-chip")].map((c) => c.getBoundingClientRect()).filter((r) => r.right <= card.right + 1);
    return { left: chips[0].left - card.left, right: card.right - chips[chips.length - 1].right, widths: chips.map((c) => Math.round(c.width)) };
  });
  expect(Math.abs(m.left - m.right)).toBeLessThanOrEqual(1);
  expect(new Set(m.widths).size).toBe(1);
});

for (const theme of ["light", "dark"] as const)
  test(`A-19, A-18: ${theme}: every Home card is drawn one way, and no card has its own border`, async ({ page }) => {
    await home(page, "funded", "", theme);
    const cards = await page.evaluate(() =>
      [...document.querySelectorAll('.page-overview :is([data-testid="shortcut-card"], .home-join-row, .tx-group-rows)')].map((e) => {
        const s = getComputedStyle(e);
        return { border: s.borderTopWidth, shadow: s.boxShadow };
      }),
    );
    expect(cards.length).toBeGreaterThan(2);
    for (const c of cards) expect(c).toEqual({ border: "0px", shadow: cards[0].shadow });
  });

test("A-12, A-52: History's waiting, loading, empty and hidden states are one box: nothing under it moves between them", async ({ page }) => {
  const box = async (scenario: string, extra: string, testId: string, go?: () => Promise<void>) => {
    await openPhone(page, scenario, "light", extra);
    await page.getByTestId("hero-amount").waitFor();
    if (go) await go();
    await page.getByTestId(testId).waitFor();
    await settle(page);
    return page.getByTestId(testId).evaluate((el) => {
      const r = el.getBoundingClientRect();
      const card = getComputedStyle(el);
      return { height: Math.round(r.height), radius: card.borderRadius, background: card.backgroundColor };
    });
  };
  const states = [
    await box("empty-syncing", "", "history-syncing"),
    await box("empty-activity", "", "history-empty"),
    await box("funded", "&hold=history_page", "history-loading"),
    await box("funded", "", "overview-group-0", () => page.getByTestId("compact-discreet").tap()),
  ];
  for (const s of states) expect(s).toEqual(states[0]);
});

test("A-10: the first switch to Activity draws its page in the next frame, not a blank one", async ({ page }) => {
  await home(page, "funded");
  await page.waitForTimeout(1500);
  const drawn = await page.evaluate(
    () =>
      new Promise<{ title: boolean; list: boolean }>((resolve) => {
        (document.querySelector('[data-testid="tab-activity"]') as HTMLElement).click();
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            const shown = (sel: string) => [...document.querySelectorAll<HTMLElement>(sel)].some((e) => e.getBoundingClientRect().height > 0 && getComputedStyle(e).visibility !== "hidden");
            resolve({ title: shown(".page-activity h1, .page-activity .top-intro-title"), list: shown('.page-activity [data-testid="tx-list"], .page-activity .tx-filter-row') });
          }),
        );
      }),
  );
  expect(drawn).toEqual({ title: true, list: true });
});

test("A-14: the action card and the DashPay offer under it are one step apart", async ({ page }) => {
  await home(page, "funded");
  const gap = await page.evaluate(() => document.querySelector('[data-testid="home-join-row"]')!.getBoundingClientRect().top - document.querySelector('[data-testid="shortcut-card"]')!.getBoundingClientRect().bottom);
  expect(Math.abs(gap - 16)).toBeLessThanOrEqual(0.5);
});

for (const [scenario, testId] of [
  ["dropped-several", "dropped-notice"],
  ["history-gap", "history-gap-notice"],
  ["restored-waiting-core", "restored-banner"],
  ["invitation-valid", "home-invitation-card"],
] as const)
  test(`A-16, A-17: ${testId} is one row in the DashPay offer's build, its title short (one line, two on a narrow phone)`, async ({ page }) => {
    await home(page, "funded");
    const offer = await page.getByTestId("home-join-row").evaluate((el) => Math.round(el.getBoundingClientRect().height));
    await home(page, scenario);
    const notice = page.getByTestId(testId);
    await expect(notice).toBeVisible();
    const m = await notice.evaluate((el) => {
      const title = el.querySelector(".home-join-title")!;
      return { height: Math.round(el.getBoundingClientRect().height), title: title.getBoundingClientRect().height, line: parseFloat(getComputedStyle(title).lineHeight), badge: !!el.querySelector(".vbadge") };
    });
    const lines = Math.round(m.title / m.line);
    expect(lines).toBeLessThanOrEqual(2);
    if (lines === 1) expect(m.height).toBe(offer);
    expect(m.badge).toBe(true);
    // Only the title is announced, from a live region outside the row's buttons (a button's contents
    // are presentational), and the button that opens the notice is named by that title.
    expect(await notice.getAttribute("role")).toBeNull();
    const title = ((await notice.locator(".home-join-title").textContent()) ?? "").trim();
    const tree = await notice.ariaSnapshot();
    expect(tree).toContain(`- status: ${title}`);
    expect(tree.match(/- status/g)).toHaveLength(1);
    expect(tree).not.toMatch(/- button[^\n]*\n\s+- status/);
    const open = notice.locator(".home-join-open");
    if ((await open.evaluate((el) => el.tagName)) === "BUTTON") await expect(open).toHaveAccessibleName(title);
    const centres = await rowCentres(page.locator("body"), `[data-testid="${testId}"]`, { lead: ".vbadge", text: ".home-notice-text" });
    expect(centres).toHaveLength(1);
    expectRowsCentred(centres);
  });

test("A-69: Edit shortcuts marks the four on Home with a check, not a repeated label, and its separators start at the text", async ({ page }) => {
  await home(page, "funded");
  await openShortcutEditor(page);
  const list = page.getByTestId("shortcut-choices");
  await list.waitFor();
  const m = await list.evaluate((ul) => {
    const marks = [...ul.querySelectorAll(".shortcut-choice-on")].map((e) => (e.querySelector('[aria-hidden="true"]')?.textContent ?? e.textContent ?? "").trim());
    const second = ul.querySelector(":scope > li + li")!;
    const rule = getComputedStyle(second, "::before");
    const text = second.querySelector(".shortcut-choice-text")!.getBoundingClientRect().left - second.getBoundingClientRect().left;
    return { marks, ruleStart: parseFloat(rule.insetInlineStart || rule.left), text };
  });
  expect(m.marks).toEqual(["✓", "✓", "✓", "✓"]);
  expect(Math.abs(m.ruleStart - m.text)).toBeLessThanOrEqual(1);
});

for (const [size, extra] of [
  [{ width: 360, height: 740 }, ""],
  [{ width: 375, height: 667 }, "&textScale=1.3"],
] as const)
  test(`A-02: at ${size.width} px${extra ? ", text size 1.3" : ""}, Activity's Filters button stays on the search row`, async ({ page }) => {
    await page.setViewportSize(size);
    await openPhone(page, "funded", "light", extra);
    await openActivity(page);
    await settle(page);
    const m = await page.evaluate(() => {
      const row = document.querySelector(".page-activity .tx-filter-row")!;
      const search = row.querySelector(".ph-search, .search-field")!.getBoundingClientRect();
      const filter = row.querySelector(".filter-button")!.getBoundingClientRect();
      return { search: search.top + search.height / 2, filter: filter.top + filter.height / 2, after: filter.left - search.right };
    });
    expect(Math.abs(m.filter - m.search)).toBeLessThanOrEqual(1);
    expect(m.after).toBeGreaterThanOrEqual(0);
  });
