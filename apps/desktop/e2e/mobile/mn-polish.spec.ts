import { expect, test, type Locator, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { OFFICE, OP_INPUTS_SPENT, OP_NEEDS_SIGNATURE, OP_NOT_SENT } from "../../src/fixture/masternodes";
import { fromMore, openPhone, settle } from "./phone";

// Masternodes and Governance on a phone, as a designer reads them (audit C-27, C-28, C-31, C-32,
// C-33, C-34, C-36): each test is the audit's own measurement.

async function masternodes(page: Page, scenario: string, tab?: string, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", extra);
  await fromMore(page, "masternodes");
  await page.getByTestId("page-masternodes").waitFor();
  if (tab) await page.getByTestId(`masternodes-tabs-${tab}`).tap();
}

const box = async (l: Locator) => (await l.boundingBox())!;

test("every status chip is one spec: a dot, then the label (C-31)", async ({ page }) => {
  for (const [scenario, tab] of [["mn-list", undefined], ["governance", "governance"]] as const) {
    await masternodes(page, scenario, tab);
    await settle(page);
    const chips = await page.locator(".page-masternodes .chip.mg-status").evaluateAll((els) =>
      els.filter((e) => e.getBoundingClientRect().height > 0).map((e) => ({ text: e.textContent, dot: getComputedStyle(e, "::before").width })),
    );
    expect(chips.length).toBeGreaterThan(2);
    for (const c of chips) expect(c.dot, c.text ?? "").toBe("6px");
  }
});

test("a banned masternode's sheet leads with why, offers no dead Vote, and keeps More beside its action (C-32)", async ({ page }) => {
  await masternodes(page, "mn-list");
  await page.getByTestId(`mn-row-${OFFICE}`).tap();
  const sheet = page.getByTestId("mn-detail-sheet");
  await sheet.waitFor();
  await settle(page);
  await expect(sheet.getByTestId("mn-vote")).toHaveCount(0);
  const notice = await box(sheet.getByTestId("mn-banned"));
  const change = await box(sheet.getByTestId("mn-change-keys"));
  const more = await box(sheet.getByTestId("mn-more"));
  expect(notice.y + notice.height).toBeLessThanOrEqual(change.y);
  expect(Math.abs(more.y + more.height / 2 - (change.y + change.height / 2))).toBeLessThanOrEqual(1);
});

test("Track a masternode has one button: Find, then Track (C-33)", async ({ page }) => {
  await masternodes(page, "mn-list");
  await page.getByTestId("mn-page-more").tap();
  await page.getByRole("menuitem", { name: /Track/ }).first().tap();
  const sheet = page.getByTestId("mn-track-sheet");
  await sheet.waitFor();
  await expect(sheet.locator('button[type="submit"]')).toHaveCount(1);
  await expect(sheet.getByTestId("mn-track-find")).toHaveAttribute("type", "submit");
  const field = await box(sheet.getByTestId("mn-track-query"));
  const footer = await box(sheet.locator(".mg-sheet-footer"));
  expect(field.width).toBeGreaterThanOrEqual(footer.width - 2 * 16 - 1);
});

for (const scale of [1, 1.3])
  test(`a proposal row is three lines, nothing wrapping into an orphan, text ×${scale} (C-34)`, async ({ page }) => {
    await masternodes(page, "governance", "governance", scale === 1 ? "" : `&textScale=${scale}`);
    await page.getByTestId("proposal-list").scrollIntoViewIfNeeded();
    await settle(page);
    const rows = await page.locator('[data-testid^="proposal-row-"]').evaluateAll((els) =>
      els.map((e) => {
        const line = (sel: string) => {
          const el = e.querySelector(sel);
          if (!el) return null;
          const r = el.getBoundingClientRect();
          return { h: r.height, lh: parseFloat(getComputedStyle(el).lineHeight) };
        };
        return { id: (e as HTMLElement).dataset.testid, h: e.getBoundingClientRect().height, sub: line(".mg-row-sub"), you: line(".mg-row-you") };
      }),
    );
    expect(rows.length).toBeGreaterThan(3);
    const wide = page.viewportSize()!.width >= 390;
    for (const r of rows) {
      // The audit's target on the iPhone; a narrower phone may move your vote under the ask, whole.
      if (scale === 1 && wide) expect(r.h, r.id).toBeLessThanOrEqual(82);
      expect(r.sub!.h, `${r.id} ask`).toBeLessThanOrEqual(r.sub!.lh + 1);
      if (r.you) expect(r.you.h, `${r.id} you`).toBeLessThanOrEqual(r.you.lh + 1);
    }
  });

test("a contender is shortened in one face, named or not (C-36)", async ({ page }) => {
  await masternodes(page, "names-vote-mixed", "names");
  await page.getByTestId("name-row-a11ce").tap();
  await page.getByTestId("name-vote").tap();
  const sheet = page.getByTestId("name-vote-sheet");
  await sheet.waitFor();
  const faces = await sheet.locator(".mg-identity").evaluateAll((els) => [...new Set(els.map((e) => getComputedStyle(e).fontFamily))]);
  expect(faces).toHaveLength(1);
});

for (const scale of [1, 1.3])
  test(`the vote sheet: its choices read as choices, its header never overlaps, text ×${scale} (C-27, C-28)`, async ({ page }) => {
    await masternodes(page, "governance", "governance", scale === 1 ? "" : `&textScale=${scale}`);
    await page.getByTestId("proposal-row-dash-incubator-nov").tap();
    await page.getByTestId("proposal-vote").tap();
    const sheet = page.getByTestId("vote-sheet");
    await sheet.waitFor();
    await settle(page);
    // Unpicked, each outcome is an outlined card of its own, not a segment of a grey track.
    const looks = await page.getByTestId("vote-outcome").evaluate((group) => ({
      track: getComputedStyle(group).backgroundColor,
      cards: [...group.children].map((c) => ({ ring: getComputedStyle(c).boxShadow, gapAfter: c.nextElementSibling ? c.nextElementSibling.getBoundingClientRect().left - c.getBoundingClientRect().right : null })),
    }));
    expect(looks.track).toBe("rgba(0, 0, 0, 0)");
    for (const c of looks.cards) {
      expect(c.ring).toContain("inset");
      if (c.gapAfter !== null) expect(Math.abs(c.gapAfter)).toBeGreaterThanOrEqual(6);
    }
    const title = await box(sheet.locator(".sheet-title"));
    const summary = await box(sheet.locator(".mg-vote-summary"));
    expect(title.y + title.height).toBeLessThanOrEqual(summary.y);
    // The ask is stated exactly on a line of its own, above the standing, each one line.
    const amount = sheet.locator(".mg-vote-amount");
    await expect(amount).toContainText("1500.00 tDASH × 3 payments");
    for (const line of [amount, sheet.locator(".mg-vote-summary")]) {
      const b = await box(line);
      const lh = await line.evaluate((e) => parseFloat(getComputedStyle(e).lineHeight));
      // One line: a status chip may stand a little taller than the line, a second line would not.
      expect(b.height, "one line").toBeLessThan(lh * 1.5);
    }
    expect((await box(amount)).y + (await box(amount)).height).toBeLessThanOrEqual(summary.y + 0.5);
    // One line: the title's content box, inside the padding iOS gives it within the header.
    const one = await sheet.locator(".sheet-title").evaluate((e) => {
      const s = getComputedStyle(e);
      return { content: e.getBoundingClientRect().height - parseFloat(s.paddingTop) - parseFloat(s.paddingBottom), lh: parseFloat(s.lineHeight) };
    });
    expect(one.content, "the title is one line").toBeLessThanOrEqual(one.lh + 1);
  });

// The tabs come first for a keyboard and a screen reader too, not only on screen: each tab's own
// actions follow the strip in the document (audit C-04).
for (const tab of ["governance", "myMasternodes"] as const)
  test(`the Masternodes tabs precede the ${tab} tab's actions in reading order (C-04)`, async ({ page }) => {
    await masternodes(page, "governance", tab);
    const actions = page.getByTestId(tab === "governance" ? "governance-actions" : "mn-actions");
    await actions.waitFor();
    const after = await page.getByTestId("masternodes-tabs").evaluate((strip, acts) => {
      const focusable = [...acts!.querySelectorAll("button, [href], [tabindex]")];
      return focusable.length > 0 && focusable.every((b) => (strip.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0);
    }, await actions.elementHandle());
    expect(after).toBe(true);
  });

// Two 40-character names that differ only in their last word.
const LONG_NAMES = ["community-wallet-translation-round-alpha", "community-wallet-translation-round-bravo"];
for (const [i, name] of LONG_NAMES.entries())
  test(`the vote sheet reads a proposal's whole name where its title cuts it, 360×740 at text ×1.3 (${name.slice(-5)})`, async ({ page }) => {
    expect(name).toHaveLength(40);
    await page.setViewportSize({ width: 360, height: 740 });
    await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, "governance", "light", "&textScale=1.3&safeTop=24&safeBottom=16", "android");
    await page.evaluate((names) => {
      const open = window.__dwFixture!.world.governance.proposals.filter((p) => p.row.status !== "lapsed");
      open[0].row.name = names[0];
      open[1].row.name = names[1];
    }, LONG_NAMES);
    await fromMore(page, "masternodes");
    await page.getByTestId("masternodes-tabs-governance").tap();
    await page.getByTestId(`proposal-row-${name}`).tap();
    await page.getByTestId("proposal-vote").tap();
    const sheet = page.getByTestId("vote-sheet");
    await sheet.waitFor();
    await settle(page);
    // The title is cut on one line; the whole name is read above the ask, and it is the other's.
    expect(await sheet.locator(".sheet-title").evaluate((e) => e.scrollWidth > e.clientWidth)).toBe(true);
    await expect(page.getByTestId("vote-name")).toBeVisible();
    await expect(page.getByTestId("vote-name")).toHaveText(name);
    await expect(page.getByTestId("vote-name")).not.toHaveText(LONG_NAMES[1 - i]);
  });

test("a name that fits the title is not said again in the vote sheet", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "governance");
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("proposal-row-dash-incubator-nov").tap();
  await page.getByTestId("proposal-vote").tap();
  await page.getByTestId("vote-sheet").waitFor();
  await settle(page);
  await expect(page.getByTestId("vote-name")).toHaveCount(0);
});

// The In progress card is a rounded card; a row's More menu opens over the rows under it and past
// the card's edge. On mainnet a row has no primary action, so it is one line tall and its menu holds
// Discard alone: that Discard is still whole and opens its sheet.
for (const [kind, id] of [
  ["needs_signature", OP_NEEDS_SIGNATURE],
  ["inputs_spent", OP_INPUTS_SPENT],
  ["not_sent", OP_NOT_SENT],
] as const)
  test(`the only In progress row on mainnet (${kind}): More ▸ Discard is whole and opens its sheet`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, "mn-ops", "light", "&network=mainnet");
    await page.evaluate((id) => {
      const f = window.__dwFixture!;
      f.world.masternodes!.operations = f.world.masternodes!.operations.filter((o) => o.id === id);
      f.relaunch();
    }, id);
    await page.locator('[data-testid="compact-topbar"]').first().waitFor();
    await fromMore(page, "masternodes");
    await page.getByTestId("page-masternodes").waitFor();
    await expect(page.locator('[data-testid^="mn-op-"][data-state]')).toHaveCount(1);
    await page.getByTestId(`mn-op-more-${id}`).tap();
    const discard = page.getByTestId(`mn-op-more-${id}-discard`);
    await expect(discard).toBeVisible();
    await settle(page);
    // Its top, middle and bottom on its centre line (the menu's rounded corners stay out of it).
    const reached = await discard.evaluate((el) => {
      const r = el.getBoundingClientRect();
      const x = (r.left + r.right) / 2;
      return [r.top + 3, (r.top + r.bottom) / 2, r.bottom - 3].map((y) => {
        const at = document.elementFromPoint(x, y);
        return !!at && el.contains(at);
      });
    });
    expect(reached).toEqual([true, true, true]);
    await discard.tap();
    await expect(page.getByTestId("mn-op-discard-sheet")).toBeVisible();
  });
