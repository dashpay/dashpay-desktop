import { expect, test, type Locator, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";

// The shared phone specs on the masternode and Tools screens (audit C-08, C-09, C-11, C-24, C-26,
// C-35): one search field, sentence case, group titles above the card, one footer grammar, one
// radio-card look, one sort button.

const box = async (l: Locator) => (await l.boundingBox())!;

async function masternodes(page: Page, scenario: string, tab?: string, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", extra);
  await fromMore(page, "masternodes");
  await page.getByTestId("page-masternodes").waitFor();
  if (tab) await page.getByTestId(`masternodes-tabs-${tab}`).tap();
  await settle(page);
}

test("My nodes' group titles sit above their cards, as in Settings (C-11)", async ({ page }) => {
  await masternodes(page, "mn-list");
  for (const id of ["attention", "mine", "tracked"]) {
    const group = page.getByTestId(`mn-group-${id}`);
    const title = await box(group.locator(".contacts-group-title"));
    const list = await box(group.locator(".mg-list"));
    expect(title.y + title.height, id).toBeLessThanOrEqual(list.y);
    expect(await group.locator(".contacts-group-title").evaluate((e) => [getComputedStyle(e).fontSize, getComputedStyle(e).fontWeight])).toEqual(["13px", "500"]);
    expect(await group.evaluate((e) => getComputedStyle(e).backgroundColor)).toBe("rgba(0, 0, 0, 0)");
  }
});

test("a one-step sheet leads with its full-width primary at the gutter; a wizard's pair is equal, side by side (C-24)", async ({ page }) => {
  // A passphrase wallet: a PIN wallet's pad keeps Cancel and Vote in one row under it (vote-keys.spec.ts).
  await masternodes(page, "governance", "governance", "&unlock=passphrase");
  await page.getByTestId("proposal-row-dash-incubator-nov").tap();
  await page.getByTestId("proposal-vote").tap();
  await page.getByTestId("vote-sheet").waitFor();
  await page.getByTestId("vote-outcome-yes").tap();
  await settle(page);
  const body = await page.getByTestId("vote-sheet").locator(".sheet-body").evaluate((e) => {
    const r = e.getBoundingClientRect();
    const s = getComputedStyle(e);
    return { left: r.left + parseFloat(s.paddingLeft), right: r.right - parseFloat(s.paddingRight) };
  });
  const vote = await box(page.getByTestId("vote-send"));
  const cancel = await box(page.getByTestId("vote-cancel"));
  expect(Math.abs(vote.x - body.left)).toBeLessThanOrEqual(1);
  expect(Math.abs(vote.x + vote.width - body.right)).toBeLessThanOrEqual(1);
  expect(vote.y).toBeLessThan(cancel.y);
  expect(vote.height).toBeGreaterThanOrEqual(50);

  await masternodes(page, "reg");
  await page.getByTestId("mn-set-up").tap();
  await page.getByTestId("reg-step-type").waitFor();
  await settle(page);
  const a = await box(page.getByTestId("reg-cancel"));
  const b = await box(page.getByTestId("reg-continue"));
  expect(Math.abs(a.width - b.width)).toBeLessThanOrEqual(1);
  expect(Math.abs(a.y - b.y)).toBeLessThanOrEqual(1);
  expect(a.x).toBeLessThanOrEqual(16 + 1);
});

test("every option of the wizard's radio lists is a card; picking one keeps its shape (C-26)", async ({ page }) => {
  await masternodes(page, "reg");
  await page.getByTestId("mn-set-up").tap();
  await page.getByTestId("reg-step-type").waitFor();
  await settle(page);
  const options = page.getByTestId("reg-step-type").locator("label.mg-choice");
  const rings = await options.evaluateAll((els) => els.map((e) => getComputedStyle(e).boxShadow));
  for (const r of rings) expect(r).toContain("inset");
  const second = options.nth(1);
  const before = await box(second);
  await second.tap();
  await settle(page);
  expect(await box(second)).toEqual(before);
});

test("sorting a list is one 44 pt glyph button (C-35)", async ({ page }) => {
  await masternodes(page, "governance", "governance");
  for (const id of ["governance-sort"]) {
    const b = await box(page.getByTestId(id));
    expect([Math.round(b.width), Math.round(b.height)]).toEqual([44, 44]);
  }
  await page.getByTestId("masternodes-tabs-names").tap();
  await settle(page);
  const names = await box(page.getByTestId("names-sort"));
  expect([Math.round(names.width), Math.round(names.height)]).toEqual([44, 44]);
  await fromMore(page, "tools-coinSelection");
  await page.getByTestId("coin-table").waitFor();
  const coins = await box(page.getByTestId("coin-table-sort"));
  expect([Math.round(coins.width), Math.round(coins.height)]).toEqual([44, 44]);
});

test("Address book's search is the phone's one search field; Tools' names are in sentence case (C-08, C-09)", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page);
  await fromMore(page, "tools-addressBook");
  const search = page.getByTestId("address-book-search");
  await search.waitFor();
  await expect(search).toHaveClass(/ph-search-field/);
  expect((await box(search)).height).toBeGreaterThanOrEqual(44);
  await expect(page.getByTestId("compact-title")).toHaveText("Address book");
  await fromMore(page, "tools-signVerify");
  await expect(page.getByTestId("sign-card")).toContainText("Sign message");
  await expect(page.getByTestId("sign-clear")).toHaveText("Clear all");
});
