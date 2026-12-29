import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";
import { checkArea, PSEUDO } from "./pseudo";

// Localization (MP-14): Receive under the two pseudo-locales (./pseudo.ts): Dash, Platform and
// Shielded tabs, request creation with and without an amount, the request sheet (with username and
// with a URI too long for QR), the requests list, the zero-amount error,
// and an incoming payment banner. States are reached as receive.spec.ts and wallet.spec.ts reach them.

const TAB = { dash: "receive-select-dash", platform: "platform-receive-toggle", shielded: "shielded-receive-open" } as const;

async function openReceive(page: Page, theme: Theme, lang: string, scenario = "funded") {
  await page.goto(fixtureUrl(scenario, theme, `&lang=${lang}`));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-receive").click();
  await expect(page.getByTestId("receive-qr")).toBeVisible();
}

async function createRequest(page: Page, fields: { label?: string; amount?: string; message?: string; username?: boolean } = {}) {
  if (fields.label !== undefined) await page.getByTestId("request-label").fill(fields.label);
  if (fields.amount !== undefined) await page.getByTestId("request-amount").fill(fields.amount);
  if (fields.message !== undefined) await page.getByTestId("request-message").fill(fields.message);
  if (fields.username !== undefined) {
    const box = page.getByTestId("request-include-username");
    if ((await box.isChecked()) !== fields.username) await box.click();
  }
  const create = page.getByTestId("request-create");
  await expect(create).toBeEnabled();
  await create.click();
  await expect(page.getByTestId("request-sheet")).toBeVisible();
}

/** Data rendered on Receive: addresses (Core, Platform, Shielded), payment URIs, fiat/unit codes
 * and values, localized request dates, and the fixture label/message strings entered by this spec. */
const DATA = [
  /^[Xy789][1-9A-HJ-NP-Za-km-z]{25,34}$/,
  /^(t?dash1|tevo1|evo1|utest1|u1|z)[a-z0-9]{15,}$/i,
  /^dash:\S+$/,
  /^(USD|EUR|JPY)$/,
  /^[\u200e\u200f]?[\p{Nd}.,\u066b\u066c\s]+(t?DASH|mDASH|μDASH|duffs)$/u,
  /^[\u200e\u200f]?[\p{Nd}.,\u066b\u066c\s]*(US\$|USD|\$)[\u200e\u200f]?$/u,
  /^(?:[A-Z][a-z]{2}\.? \p{Nd}{1,2}, \p{Nd}{4}|\p{Nd}{1,2} [A-Z][a-z]{2}\.? \p{Nd}{4})$/u,
  /^(Invoice 104|Design work|(word ){47}word)$/,
];

/** Still English, from modules outside the receive area:
 * - screens/notifications/Received.tsx (`receivedText`) */
const SHARED = [
  /^Received [\p{Nd}.,\u066b\u066c]+ (t?DASH|mDASH|μDASH|duffs)$/u,
];

const SHEET = '[data-testid="request-sheet"]';

const STATES: Record<string, { open: (page: Page, theme: Theme, lang: string) => Promise<void>; roots: string[]; panes?: string[]; data?: RegExp[] }> = {
  dash: {
    roots: ["page-receive"],
    open: (page, theme, lang) => openReceive(page, theme, lang),
  },
  platform: {
    roots: ["page-receive"],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      await page.getByTestId(TAB.platform).click();
      await expect(page.getByTestId("platform-receive-qr")).toBeVisible();
    },
  },
  shielded: {
    roots: ["page-receive"],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      await page.getByTestId(TAB.shielded).click();
      await expect(page.getByTestId("shielded-receive-qr")).toBeVisible();
    },
    data: SHARED,
  },
  "request-amount-sheet": {
    roots: ["request-sheet"],
    panes: [SHEET],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang, "dashpay-registered");
      await createRequest(page, { label: "Invoice 104", amount: "1.5", message: "Design work", username: true });
      await expect(page.getByTestId("request-qr")).toBeVisible();
      await expect(page.getByTestId("request-username")).toBeVisible();
    },
  },
  "request-any-sheet": {
    roots: ["request-sheet"],
    panes: [SHEET],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      await createRequest(page);
      await expect(page.getByTestId("request-qr")).toBeVisible();
    },
  },
  "requests-list": {
    roots: ["page-receive"],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      await createRequest(page, { label: "Invoice 104", amount: "1.5", message: "Design work" });
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("request-sheet")).toHaveCount(0);
      await createRequest(page);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("request-sheet")).toHaveCount(0);
      await expect(page.getByTestId("requests-table").locator("tbody tr")).toHaveCount(2);
    },
  },
  "amount-zero": {
    roots: ["page-receive"],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      await page.getByTestId("request-amount").fill("0");
      await expect(page.locator(".field-error")).toBeVisible();
    },
  },
  ...Object.fromEntries(
    (["current_receive_address", "platform_receive_address", "receive_requests"] as const).map((command) => [
      `${command}-failed`,
      {
        roots: ["page-receive"],
        open: async (page: Page, theme: Theme, lang: string) => {
          await page.goto(fixtureUrl("funded", theme, `&fail=${command}:none&lang=${lang}`));
          await page.getByTestId("sidebar-receive").click();
          if (command === "platform_receive_address") await page.getByTestId(TAB.platform).click();
          await expect(page.getByTestId("page-receive").locator(".form-problem, [role=alert]").first()).toBeVisible();
        },
      },
    ]),
  ),
  "gap-limit": {
    roots: ["page-receive"],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      const problem = page.getByTestId("page-receive").getByRole("alert");
      for (let i = 0; i < 25 && !(await problem.isVisible()); i++) await page.getByTestId("receive-new-address").click();
      await expect(problem).toBeVisible();
    },
  },
  "qr-too-long": {
    roots: ["request-sheet"],
    panes: [SHEET],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      await createRequest(page, { message: "word ".repeat(48).trim() });
      await expect(page.locator(".qr-problem")).toBeVisible();
    },
  },
  received: {
    roots: ["page-receive"],
    open: async (page, theme, lang) => {
      await openReceive(page, theme, lang);
      const paidTo = (await page.getByTestId("receive-address").textContent())!;
      await page.evaluate(() => void window.__dwFixture!.hold("current_receive_address"));
      await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(paidTo)})`);
      await expect(page.getByTestId("receive-received")).toBeVisible();
    },
    data: SHARED,
  },
};

for (const theme of FUNCTIONAL_THEMES)
  for (const pseudo of PSEUDO)
    for (const [name, state] of Object.entries(STATES))
      test(`Receive ${name} shows only catalog text under ${pseudo[0]}, fits, and passes axe, ${theme}`, async ({ page }, info) => {
        test.setTimeout(120_000);
        const errors = trackPageErrors(page);
        await checkArea(page, info, theme, pseudo, {
          name: `receive-${name}`,
          roots: state.roots,
          panes: state.panes,
          data: [...DATA, ...(state.data ?? [])],
          open: (lang) => state.open(page, theme, lang),
        });
        expect(errors).toEqual([]);
      });

async function copyLabels(page: Page) {
  const sheet = page.getByTestId("request-sheet");
  return sheet.locator(".copy-button").evaluateAll((els) => els.map((el) => [el.getAttribute("aria-label"), el.getAttribute("title")]));
}

test("the request sheet's copy actions are whole messages", async ({ page }) => {
  await openReceive(page, "light", "en");
  await createRequest(page, { label: "Invoice 104" });
  expect(await copyLabels(page)).toEqual([
    ["Copy payment link", "Copy payment link"],
    ["Copy address", "Copy address"],
  ]);
  await openReceive(page, "light", "en-XA");
  await createRequest(page, { label: "Invoice 104" });
  for (const [label, title] of await copyLabels(page)) {
    expect(label).toMatch(/^\u27e6[^\u27e7]*\u27e7$/);
    expect(title).toBe(label);
  }
});

test("a requested amount keeps its digit groups in order under ar-XB", async ({ page }) => {
  await openReceive(page, "light", "ar-XB");
  await createRequest(page, { amount: "12345" });
  await page.keyboard.press("Escape");
  const cell = page.getByTestId("requests-table").locator("tbody tr td.num").first();
  const groups = await cell.evaluate((td) => {
    const walker = document.createTreeWalker(td, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const text = n.textContent ?? "";
      const runs = [...text.matchAll(/\p{Nd}+/gu)];
      if (runs.length < 2) continue;
      const box = (m: RegExpMatchArray) => {
        const r = document.createRange();
        r.setStart(n!, m.index!);
        r.setEnd(n!, m.index! + m[0].length);
        return r.getBoundingClientRect().left;
      };
      return { text, first: box(runs[0]), second: box(runs[1]) };
    }
    return null;
  });
  expect(groups, "a grouped amount in the list").not.toBeNull();
  expect(groups!.text).toMatch(/^12\D345/u);
  expect(groups!.first, groups!.text).toBeLessThan(groups!.second);
});
