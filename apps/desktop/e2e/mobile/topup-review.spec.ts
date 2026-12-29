import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { amountRowBoxes, expectAmountInTrack, expectAmountWhole, expectSameParts, partBoxes } from "./moneyGeometry";
import { expectOneReviewLayout } from "./reviewGeometry";

// Top-up's review on a phone under the one review layout (B-27): its card's rows read label at the start and
// value at the end of one line, and its Total is marked only when it is what the authorisation binds (from
// Dash: the grant's maxDuffs; from Shielded: its maxCredits, rounded up). From Platform the grant covers all
// the fee's address keeps, so the Total is an estimate, unmarked. A Cancel that only closes is the header's ×
// (B-91); Back goes a step back and stays.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

const RESIZE_LOOP = /ResizeObserver loop/;
let resizeLoops: string[] = [];

test.beforeEach(async ({ page }) => {
  resizeLoops = [];
  const seen = (where: string, text: string) => {
    if (RESIZE_LOOP.test(text)) resizeLoops.push(`${where}: ${text}`);
  };
  page.on("console", (m) => seen("console", m.text()));
  page.on("pageerror", (e) => seen("pageerror", e.message));
  await page.exposeFunction("__dwResizeLoop", (text: string) => seen("window error", text));
  await page.addInitScript(() =>
    window.addEventListener("error", (e) => void (window as unknown as { __dwResizeLoop: (t: string) => void }).__dwResizeLoop(String(e.message))),
  );
});

test.afterEach(() => {
  expect(resizeLoops, "no ResizeObserver loop error from the console, a page error or window \"error\"").toEqual([]);
});

async function openTopUp(page: Page) {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-top-up").tap();
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "amount");
}

/** Every new grant's cap since `from`, in duffs: a credits cap rounded up. */
const capsSince = (page: Page, from: number) =>
  page.evaluate((n) => {
    const moving = window.__dwFixture!.world.grants.slice(n).map((g) => g.grant.purpose as { kind: string; maxDuffs?: number; maxCredits?: string }).filter((p) => ["spend", "payment", "platformOp", "shieldPayment"].includes(p.kind));
    return moving.map((p) => (p.maxDuffs ?? 0) + Math.ceil(Number(p.maxCredits ?? "0") / 1000));
  }, from);

const shownDuffs = (text: string) => Math.round(Number(text.replace(/[^\d.]/g, "")) * 1e8);

test("the amount step's Cancel is its ×", async ({ page }) => {
  await openTopUp(page);
  await expect(page.getByTestId("topup-cancel")).toBeHidden();
  await expect(page.getByTestId("topup-sheet").locator(".sheet-close")).toBeVisible();
});

const SOURCE_NAME = { core: "Dash", shielded: "Shielded", platform: "Platform" } as const;
for (const source of ["core", "shielded", "platform"] as const)
  test(`from ${SOURCE_NAME[source]}: one review layout, the marked Total the grant's cap, Back kept`, async ({ page }) => {
    await openTopUp(page);
    if (source !== "core") await page.getByTestId(`topup-source-${source}`).tap();
    await page.getByTestId("topup-next").tap();
    await expect(page.getByTestId("topup-pay")).toBeEnabled();
    await settle(page);
    await expect(page.getByTestId("topup-back")).toBeVisible();
    await expectOneReviewLayout(page.getByTestId("topup-body"));
    // Amount and fee add up to the Total as shown, to the duff.
    // From Dash the first row names the balance that pays; the figures follow.
    if (source === "core") await expect(page.getByTestId("topup-from")).toHaveText("FromDash");
    const rows = (await page.getByTestId("topup-quote").locator('.detail-row:not([data-testid="topup-from"]) .detail-value').allTextContents()).map(shownDuffs);
    expect(rows).toHaveLength(3);
    expect(rows[0] + rows[1], "amount + fee = Total").toBe(rows[2]);
    const figure = shownDuffs((await page.getByTestId("topup-body").locator(".review-summary-total .detail-value").textContent()) ?? "");
    const before = await page.evaluate(() => window.__dwFixture!.world.grants.length);
    await page.getByTestId("topup-pay").tap();
    await expect.poll(async () => (await capsSince(page, before)).length).toBeGreaterThan(0);
    expect(figure, "the Total is the cap the grant binds").toBe((await capsSince(page, before))[0]);
  });

test("from Platform: the Total is the grant's cap, up to", async ({ page }) => {
  await openTopUp(page);
  await page.getByTestId("topup-source-platform").tap();
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
  await settle(page);
  await expect(page.getByTestId("topup-body").locator(".review-summary-total .detail-label")).toHaveText("Total, up to");
  await expect(page.getByTestId("topup-quote")).toContainText("Platform fee, up to");
});

// B-14 on Top-up's amount step: choosing a preset moves none of the step's parts (±0.5 px), and the custom amount is
// a step of its own whose keypad is docked from its first frame. The presets never move: after a visit to Other the
// step is its first frame exactly, on the screen and in its scroll. On the Other step the sheet stands on the keypad
// with Continue above it, and nothing moves on the first key, on a refused amount or on one that buys something.
const PRESET_PARTS = {
  sheet: '[data-testid="topup-sheet"]',
  source: '[data-testid="topup-pay-with"]',
  first: '[data-testid="topup-preset-5000000"]',
  other: '[data-testid="topup-other"]',
  problem: '[data-testid="topup-amount-problem"]',
  next: '[data-testid="topup-next"]',
};
const OTHER_PARTS = {
  sheet: '[data-testid="topup-sheet"]',
  row: '[data-testid="topup-other-step"] .ph-amount-row',
  problem: '[data-testid="topup-amount-problem"]',
  next: '[data-testid="topup-next"]',
  back: '[data-testid="topup-other-back"]',
};
const scrolled = (page: Page) => page.locator('[data-testid="topup-sheet"] .sheet-body').evaluate((el) => el.scrollTop);

for (const scale of ["1", "1.3"]) {
  test(`the presets stand still, and are their first frame again after a visit to Other (text size ${scale})`, async ({ page }) => {
    await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`, os(test.info().project.name));
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    await page.getByTestId("profile-top-up").tap();
    await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "amount");
    await settle(page);
    const first = { parts: await partBoxes(page.locator("body"), PRESET_PARTS), scroll: await scrolled(page) };
    await page.getByTestId("topup-preset-10000000").tap();
    await settle(page);
    expectSameParts(first.parts, await partBoxes(page.locator("body"), PRESET_PARTS));
    await page.getByTestId("topup-preset-5000000").tap();
    await page.getByTestId("topup-other").tap();
    await page.getByTestId("topup-other-step").waitFor();
    await page.getByTestId("topup-other-field").fill("0.5");
    await expect(page.getByTestId("topup-next")).toBeEnabled();
    await page.getByTestId("topup-other-back").tap();
    await expect(page.getByTestId("topup-other-step")).toHaveCount(0);
    await settle(page);
    expectSameParts(first.parts, await partBoxes(page.locator("body"), PRESET_PARTS));
    expect(await scrolled(page), "the presets' scroll").toBe(first.scroll);
    await expect(page.getByTestId("topup-preset-5000000").locator("input")).toBeChecked();
  });

  test(`the Other step stands on its keypad from its first frame and moves nothing while typing (text size ${scale})`, async ({ page }) => {
    await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`, os(test.info().project.name));
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    await page.getByTestId("profile-top-up").tap();
    await page.getByTestId("topup-other").tap();
    await page.getByTestId("topup-other-step").waitFor();
    await expect(page.locator(".amount-keypad")).toBeVisible();
    await settle(page);
    const keypad = (await page.locator(".amount-keypad").boundingBox())!;
    const sheet = (await page.getByTestId("topup-sheet").boundingBox())!;
    expect(Math.abs(sheet.y + sheet.height - keypad.y), "the sheet's foot on the keypad").toBeLessThanOrEqual(1);
    const next = (await page.getByTestId("topup-next").boundingBox())!;
    expect(next.y + next.height, "Continue above the keypad").toBeLessThanOrEqual(keypad.y + 0.5);
    const empty = await partBoxes(page.locator("body"), OTHER_PARTS);
    for (const [typed, wait] of [
      ["5", () => expect(page.getByTestId("topup-next")).toBeEnabled()],
      ["0.001", () => expect(page.getByTestId("topup-amount-problem")).toContainText("The smallest top-up")],
      ["0.5", () => expect(page.getByTestId("topup-other-buys")).toContainText("contact requests")],
    ] as const) {
      await page.getByTestId("topup-other-field").fill(typed);
      await wait();
      await settle(page);
      expectSameParts(empty, await partBoxes(page.locator("body"), OTHER_PARTS));
    }
  });
}

/** The review's Amount, fee and Total, as shown. */
const reviewFigures = (page: Page) => page.getByTestId("topup-quote").locator('.detail-row:not([data-testid="topup-from"]) .detail-value').allTextContents();

test("a custom amount reviews as the preset of that amount does; Continue waits for its parse", async ({ page }) => {
  await openTopUp(page);
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
  const preset = await reviewFigures(page);
  await page.getByTestId("topup-back").tap();
  await page.getByTestId("topup-other").tap();
  await page.getByTestId("topup-other-step").waitFor();
  await expect(page.getByTestId("topup-next"), "empty").toBeDisabled();
  const field = page.getByTestId("topup-other-field");
  await field.fill("0.5");
  await expect(page.getByTestId("topup-next")).toBeEnabled();
  // A new amount whose parse has not arrived: the last one's parse is stale, so Continue waits at once, and even
  // a forced submit in that moment carries nothing to the review.
  await field.fill("0.05");
  expect(await page.getByTestId("topup-next").isDisabled(), "0.5's parse is stale").toBe(true);
  await page.getByTestId("topup-other-step").evaluate((form: HTMLFormElement) => form.requestSubmit());
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "amount");
  await expect(page.getByTestId("topup-next")).toBeEnabled();
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
  expect(await reviewFigures(page), "the same figures as the 0.05 preset").toEqual(preset);
});

test("Back from Other leaves no typed amount behind: the preset picked, or the one before, is what reviews", async ({ page }) => {
  await openTopUp(page);
  await page.getByTestId("topup-other").tap();
  await page.getByTestId("topup-other-field").fill("0.5");
  await expect(page.getByTestId("topup-next")).toBeEnabled();
  await page.getByTestId("topup-other-back").tap();
  await page.getByTestId("topup-preset-10000000").tap();
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
  expect((await reviewFigures(page))[0]).toBe("0.10 tDASH");
  await page.getByTestId("topup-back").tap();
  await page.getByTestId("topup-other").tap();
  await page.getByTestId("topup-other-field").fill("0.5");
  await expect(page.getByTestId("topup-next")).toBeEnabled();
  await page.getByTestId("topup-other-back").tap();
  await expect(page.getByTestId("topup-preset-10000000").locator("input")).toBeChecked();
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
  expect((await reviewFigures(page))[0]).toBe("0.10 tDASH");
  // Reviewed as a custom amount, then Back to its step and Back again: the preset chosen before is still the one.
  await page.getByTestId("topup-back").tap();
  await page.getByTestId("topup-other").tap();
  await page.getByTestId("topup-other-field").fill("0.5");
  await expect(page.getByTestId("topup-next")).toBeEnabled();
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
  expect((await reviewFigures(page))[0]).toBe("0.50 tDASH");
  await page.getByTestId("topup-back").tap();
  await expect(page.getByTestId("topup-other-field")).toHaveValue("0.5");
  await page.getByTestId("topup-other-back").tap();
  await expect(page.getByTestId("topup-preset-10000000").locator("input")).toBeChecked();
  await expect(page.getByTestId("topup-preset-5000000").locator("input")).not.toBeChecked();
});

// The custom amount is typed in the display unit, so it names that unit: the Dash mark for DASH, the unit written
// out otherwise. Every state of the row (empty, typed, the longest the unit can hold, refused) keeps its box, shows
// every digit and its whole unit inside the track, at no less than 11 px; and what is typed is what the top-up uses.
const UNITS = [
  { unit: "milliDash", name: "mtDASH", typed: "50", longest: "20999999999.99999", refused: "1" },
  { unit: "microDash", name: "μtDASH", typed: "50000", longest: "20999999999999.99", refused: "1" },
  { unit: "duffs", name: "tduffs", typed: "5000000", longest: "2099999999999999", refused: "1" },
] as const;

async function showUnit(page: Page, unit: string) {
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId(`settings-unit-${unit}`).tap();
  await expect(page.getByTestId("settings-unit-row")).toContainText(/m|μ|duffs/);
  await page.locator('[data-testid="compact-topbar"] button').first().tap();
  await page.getByTestId("page-more").waitFor();
}

for (const scale of ["1", "1.3"])
  for (const u of UNITS)
    test(`a custom amount in ${u.name} names its unit, shows every digit and stands still (text size ${scale})`, async ({ page }) => {
      await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`, os(test.info().project.name));
      await showUnit(page, u.unit);
      await fromMore(page, "profile");
      await page.getByTestId("profile-balance-row").tap();
      await page.getByTestId("profile-top-up").tap();
      await page.getByTestId("topup-other").tap();
      const step = page.getByTestId("topup-other-step");
      await step.waitFor();
      await settle(page);
      const field = page.getByTestId("topup-other-field");
      let row: Awaited<ReturnType<typeof amountRowBoxes>> | null = null;
      for (const [typed, wait] of [
        ["", async () => undefined],
        [u.typed, () => expect(page.getByTestId("topup-next")).toBeEnabled()],
        [u.longest, () => expect(page.getByTestId("topup-amount-problem")).not.toBeEmpty()],
        [u.refused, () => expect(page.getByTestId("topup-amount-problem")).toContainText(new RegExp(`^The smallest top-up is .+ ${u.name}\\.$`))],
      ] as const) {
        await field.fill(typed);
        await wait();
        await settle(page);
        await expect(step.locator(".amount-display > .amount-unit")).toHaveText(u.name);
        const unitPx = await step.locator(".amount-display > .amount-unit").evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
        expect(unitPx, `the written unit at "${typed}"`).toBeGreaterThanOrEqual(11);
        const boxes = await amountRowBoxes(step);
        expectAmountInTrack(boxes);
        expectAmountWhole(boxes);
        if (row) expectSameParts({ row: row.row }, { row: boxes.row });
        row ??= boxes;
      }
      // What is typed is what the top-up uses: the same review as the 0.05 preset, in this unit.
      await field.fill(u.typed);
      await expect(page.getByTestId("topup-next")).toBeEnabled();
      await page.getByTestId("topup-next").tap();
      await expect(page.getByTestId("topup-pay")).toBeEnabled();
      const typedReview = await reviewFigures(page);
      await page.getByTestId("topup-back").tap();
      await page.getByTestId("topup-other-back").tap();
      await page.getByTestId("topup-preset-5000000").tap();
      await page.getByTestId("topup-next").tap();
      await expect(page.getByTestId("topup-pay")).toBeEnabled();
      expect(typedReview).toEqual(await reviewFigures(page));
      expect(typedReview[0]).toContain(u.name);
    });

test("more than the source holds is refused in the display unit, with the source's own balance", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await showUnit(page, "milliDash");
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-top-up").tap();
  await page.getByTestId("topup-source-platform").tap();
  const balance = (await page.getByTestId("topup-source-platform").locator(".topup-choice-buys bdi").textContent())!.trim();
  expect(balance).toMatch(/ mtDASH$/);
  await page.getByTestId("topup-other").tap();
  await page.getByTestId("topup-other-field").fill("100000");
  await expect(page.getByTestId("topup-amount-problem")).toHaveText(`Not enough here: ${balance} available.`);
  await expect(page.getByTestId("topup-next")).toBeDisabled();
});

test("in duffs a typed point is no amount", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await showUnit(page, "duffs");
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-top-up").tap();
  await page.getByTestId("topup-other").tap();
  await page.getByTestId("topup-other-field").fill(".");
  await expect(page.getByTestId("topup-amount-problem")).toHaveText("Enter an amount.");
  await expect(page.getByTestId("topup-next")).toBeDisabled();
});

// The inline top-up (a DashPay action short of credits) pays and arms: its Cancel stays beside "Confirm & pay"
// on a phone, in its own slot, as a question sheet keeps Cancel beside a confirm that arms.
test("the inline top-up keeps Cancel beside Confirm & pay", async ({ page }) => {
  await openPhone(page, "dashpay-low-credits", "light", "", os(test.info().project.name));
  await page.getByTestId("tab-contacts").tap();
  await page.getByTestId("contact-row").filter({ hasText: "heidi" }).first().tap();
  await page.getByTestId("contact-accept").tap();
  // Accepting asks for Face ID; short of credits, it opens the inline top-up.
  await page.getByTestId("grant-sheet-biometric").tap();
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "confirm");
  const cancel = page.getByTestId("topup-back");
  await expect(cancel).toBeVisible();
  await expect(cancel).toHaveText("Cancel");
  // The sheet slides up: both read once it has stopped, in the same frame.
  await settle(page);
  const { pay, back } = await page.evaluate(() => {
    const rect = (id: string) => {
      const r = document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width, height: r.height };
    };
    return { pay: rect("topup-pay"), back: rect("topup-back") };
  });
  // Two buttons, neither over the other.
  expect(back.y + back.height <= pay.y + 0.5 || pay.y + pay.height <= back.y + 0.5 || back.x + back.width <= pay.x + 0.5 || pay.x + pay.width <= back.x + 0.5).toBe(true);
});
