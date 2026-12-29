import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Send opened with its recipient already chosen (a contact's Pay, a frequent contact on Home) is at its amount: the
// field focused and the keypad up, as after picking a contact in the field. Every other way into Send lands where it
// did, with nothing on the form touched. A dash: link's focus is not pinned: it lands on the amount or the heading by
// timing, on main too.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

/** Where focus is, whether the keypad is up, and what the form holds. */
const landed = (page: Page) =>
  page.evaluate(() => {
    const value = (id: string) => (document.querySelector(`[data-testid="${id}"]`) as HTMLInputElement | null)?.value ?? null;
    const at = document.activeElement as HTMLElement | null;
    return {
      focus: at?.getAttribute("data-testid") ?? at?.tagName ?? null,
      keypad: !!document.querySelector('[data-testid="amount-keypad"]'),
      address: value("pay-address"),
      amount: value("pay-amount"),
      chip: document.querySelector('[data-testid="pay-recipient-chip"]')?.textContent ?? null,
    };
  });

const ENTRIES: { name: string; scenario: string; go: (page: Page) => Promise<void>; expect: Partial<Awaited<ReturnType<typeof landed>>> }[] = [
  {
    name: "a contact's Pay",
    scenario: "dashpay-registered",
    go: async (page) => {
      await page.getByTestId("tab-contacts").tap();
      await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
      await page.getByTestId("contact-pay").tap();
    },
    expect: { focus: "pay-amount", keypad: true, amount: "", address: null },
  },
  {
    name: "a frequent contact on Home",
    scenario: "dashpay-frequent-many",
    go: async (page) => {
      await page.locator(".page-overview .home-frequent .pay-frequent-chip").first().tap();
    },
    expect: { focus: "pay-amount", keypad: true, amount: "", address: null },
  },
  {
    name: "Send from Money",
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
    },
    expect: { focus: "BODY", keypad: false, address: "", amount: "", chip: null },
  },
  {
    name: "Send from Home",
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("shortcut-send").tap();
    },
    expect: { focus: "BODY", keypad: false, address: "", amount: "", chip: null },
  },
  {
    name: "a dash: link",
    scenario: "funded",
    go: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
      await page.getByTestId("open-uri-input").fill(`dash:${ADDRESS}`);
      await page.getByTestId("open-uri-open").tap();
    },
    expect: { address: ADDRESS, amount: "" },
  },
  {
    name: "a dash: link with its amount",
    scenario: "funded",
    go: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
      await page.getByTestId("open-uri-input").fill(`dash:${ADDRESS}?amount=0.1`);
      await page.getByTestId("open-uri-open").tap();
    },
    expect: { address: ADDRESS, amount: "0.10" },
  },
];

for (const entry of ENTRIES)
  test(`${entry.name}: Send lands at its amount when its recipient is chosen, as it did otherwise`, async ({ page }, info) => {
    await openPhone(page, entry.scenario, "light", "", os(info.project.name));
    await entry.go(page);
    await page.getByTestId("pay-amount").waitFor();
    // Waits on the state, not a time: a loaded runner can land a link's recipient a few frames later.
    await expect.poll(() => landed(page), { timeout: 15_000 }).toMatchObject(entry.expect);
    await settle(page);
    expect(await landed(page)).toMatchObject(entry.expect);
  });

test("a contact's Pay: the keypad types into the amount at once, and the recipient stays the contact", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
  await page.getByTestId("tab-contacts").tap();
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  const name = (await page.locator(".contact-detail-name, #contact-detail-name").first().innerText()).trim();
  await page.getByTestId("contact-pay").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  for (const k of "0.2") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.2");
  await expect(page.getByTestId("pay-recipient-chip")).toContainText(name);
});
