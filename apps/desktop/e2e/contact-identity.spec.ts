import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, trackPageErrors, sendFromDash } from "./helpers";

// Who a person is, beside the name they chose: `@username`, or the short identity id while they have
// none or it is not known yet, on every surface that names someone. The fixture's `dashpay-same-names`:
// a request from another "bob", a contact who is another "Bob Builder" (neither has a username) and a
// contact named in Hebrew.

const GRACE = "GrAC3e…9ZsZ";
const ERIN = "EZB2GD…nDPZ";

async function open(page: Page) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-same-names", "light"));
  await page.getByTestId("hero").waitFor();
  return errors;
}

const go = (page: Page, route: "contacts" | "pay") => page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
/** The rows of `testId`, each as its name and what is under it. */
const people = (page: Page, testId: string) =>
  page.getByTestId(testId).evaluateAll((rows) => rows.map((r) => [r.querySelector(".contact-row-name")?.textContent, r.querySelector(".contact-row-username")?.textContent?.trim() ?? null]));

test("contacts and requests with one name are told apart", async ({ page }) => {
  const errors = await open(page);
  await go(page, "contacts");
  await page.getByTestId("contact-row").first().waitFor();
  expect(await people(page, "contact-row")).toEqual(
    expect.arrayContaining([
      ["@heidi", null],
      ["bob", GRACE],
      ["Bob Builder", "@bob"],
      ["Bob Builder", ERIN],
      ["כרמל לוי", "@carol"],
      ["@dave", null],
    ]),
  );
  await page.getByTestId("contact-row").filter({ hasText: ERIN }).click();
  await expect(page.getByTestId("contact-detail").locator(".contact-detail-names")).toHaveText(`Bob Builder${ERIN}`);
  expect(errors).toEqual([]);
});

for (const lang of ["en", "ar"])
  test(`a name in another direction keeps its place beside the avatar (${lang})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-same-names", "light", `&lang=${lang}`));
    await page.getByTestId("hero").waitFor();
    await go(page, "contacts");
    await page.getByTestId("contact-row").first().waitFor();
    // Each name's text starts where the line under it does.
    const gaps = await page.getByTestId("contact-row").evaluateAll((rows) =>
      rows.flatMap((r) => {
        const [name, sub] = [".contact-row-name bdi", ".contact-row-username bdi"].map((s) => r.querySelector(s)?.getBoundingClientRect());
        if (!name || !sub) return [];
        return [Math.abs(getComputedStyle(r).direction === "rtl" ? name.right - sub.right : name.left - sub.left)];
      }),
    );
    expect(gaps.length).toBeGreaterThan(3);
    expect(Math.max(...gaps)).toBeLessThanOrEqual(1);
  });

test("the Pay list, the chosen payee and Review say who is paid", async ({ page }) => {
  await open(page);
  await go(page, "pay");
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-picker-row").first().waitFor();
  expect(await people(page, "pay-picker-row")).toEqual(expect.arrayContaining([["bob", GRACE], ["Bob Builder", ERIN]]));
  await page.getByTestId("pay-picker-row").filter({ hasText: ERIN }).click();
  await expect(page.getByTestId("pay-payee")).toContainText(`Bob Builder${ERIN}`);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await expect(page.getByTestId("pay-confirm-contact").locator(".pay-payee-names")).toHaveText(`Bob Builder${ERIN}`);
});

test("a history row and the bell say who beside the name", async ({ page }) => {
  await open(page);
  await page.getByTestId("toolbar-bell").click();
  await expect(page.getByTestId("bell-request").filter({ hasText: GRACE })).toHaveCount(1);
  const event = page.getByTestId("bell-event").filter({ hasText: "bob sent you a contact request" });
  await expect(event.getByTestId("bell-event-who")).toHaveText(GRACE);
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  const rows = page.locator(".tx-row").filter({ has: page.locator(".tx-row-title", { hasText: /^Bob Builder$/ }) });
  await expect(rows.locator(".tx-row-handle")).toContainText(["@bob"]);
  await expect(rows.filter({ hasText: ERIN })).toHaveCount(1);
});

test("nothing moves when a username arrives", async ({ page }) => {
  await open(page);
  await go(page, "contacts");
  const row = page.getByTestId("contact-row").filter({ hasText: ERIN });
  await row.waitFor();
  const boxes = () => page.getByTestId("contact-row").evaluateAll((rows) => rows.map((r) => { const b = r.getBoundingClientRect(); return [b.x, b.y, b.width, b.height]; }));
  const before = await boxes();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const c = f.world.dashpay.contacts.find((x) => x.summary.displayName === "Bob Builder" && !x.summary.username)!;
    c.summary = { ...c.summary, username: "erin" };
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
  });
  await expect(page.getByTestId("contact-row").filter({ hasText: "@erin" })).toHaveCount(1);
  expect(await boxes()).toEqual(before);
});

test("at the smallest window no row's time runs under its amount", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await open(page);
  const gaps = (within: string) =>
    page.locator(`${within} .tx-row`).evaluateAll((rows) =>
      rows.flatMap((r) => {
        const [time, amount] = [".tx-row-time", ".tx-row-amount"].map((s) => r.querySelector(s)?.getBoundingClientRect());
        return time && amount ? [amount.left - time.right] : [];
      }),
    );
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  expect((await gaps('[data-testid="tx-list"]')).filter((g) => g < 0)).toEqual([]);
  await go(page, "contacts");
  await page.getByTestId("contact-row").filter({ hasText: "@bob" }).click();
  await page.getByTestId("contact-detail").locator(".tx-row-time").first().waitFor();
  const pane = await gaps('[data-testid="contact-detail"]');
  expect(pane.length).toBeGreaterThan(1);
  expect(pane.filter((g) => g < 0)).toEqual([]);
});
