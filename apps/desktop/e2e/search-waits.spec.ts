import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, network } from "./helpers";
import { appReady, holdSearch, justStarted, searchAnswers, searches, syncRuns, WAITS } from "./searchWaits";
import { addUsernames } from "./usernames";

// A username searched right after an unlock: the sync doesn't run yet, so the engine can check no answer and refuses the
// search. The app waits and asks again by itself, and doesn't call it failed.

type Place = { name: string; open: (page: Page) => Promise<unknown>; type: (page: Page, text: string) => Promise<unknown>; area: string; hit: string; failed: string; nobody: string };
const contacts = async (page: Page) => {
  await page.getByTestId("sidebar-contacts").click();
  await page.getByTestId("page-contacts").waitFor();
};
const PLACES: Place[] = [
  {
    name: "Send", open: (page) => page.getByTestId("sidebar-pay").click(), type: (page, text) => page.getByTestId("pay-address").fill(text),
    area: "pay-recipient-popover", hit: "network-row", failed: "Could not search", nobody: "No one found",
  },
  {
    name: "Contacts", open: contacts, type: (page, text) => page.getByRole("searchbox", { name: "Search", exact: true }).fill(text),
    area: "page-contacts", hit: "network-row", failed: "Could not search the Dash network.", nobody: "No contacts or others on DashPay match",
  },
  {
    name: "Add contact", open: async (page) => (await contacts(page), page.getByTestId("contacts-add").click()), type: (page, text) => page.getByRole("searchbox", { name: "Search username" }).fill(text),
    area: "add-contact", hit: "add-contact-hit", failed: "Could not search the Dash network.", nobody: "No usernames found",
  },
];

/** Notes in every frame what `area` says. */
const watch = (page: Page, area: string) => page.evaluate((area) => {
  const w = window as unknown as { __said: string[] };
  w.__said = [];
  const look = () => {
    const now = document.querySelector<HTMLElement>(`[data-testid="${area}"]`)?.innerText ?? "";
    if (now !== w.__said.at(-1)) w.__said.push(now);
    requestAnimationFrame(look);
  };
  look();
}, area);
const said = (page: Page) => page.evaluate(() => (window as unknown as { __said: string[] }).__said.join("\n"));

for (const place of PLACES) {
  const area = (page: Page) => page.getByTestId(place.area);
  const start = async (page: Page, before: (page: Page) => Promise<unknown>) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await addUsernames(page, ["asdfred", "asdwilma"]);
    await before(page);
    await place.open(page);
    await watch(page, place.area);
  };

  test(`${place.name}: a search before the app is ready waits, and finds the names by itself`, async ({ page }) => {
    await start(page, justStarted);
    await place.type(page, "asd");
    await expect(area(page)).toContainText(WAITS);
    await expect(area(page).getByRole("button", { name: "Try again" })).toHaveCount(0);
    const before = await searches(page);
    await page.waitForTimeout(1_500);
    expect(await searches(page), "nothing is asked before the app is ready").toBe(before);
    await appReady(page);
    await expect(page.getByTestId(place.hit)).toHaveCount(2);
    await expect(area(page)).not.toContainText(WAITS);
    expect(await searches(page)).toBe(before + 1);
    expect(await said(page)).not.toContain(place.failed);
    expect(await said(page)).not.toContain(place.nobody);
  });

  test(`${place.name}: a search that fails once the app is ready says so, and is not asked again and again`, async ({ page }) => {
    await start(page, justStarted);
    await place.type(page, "asd");
    await expect(area(page)).toContainText(WAITS);
    await syncRuns(page, true);
    await expect(area(page)).toContainText(place.failed);
    await expect(area(page)).not.toContainText(WAITS);
    const asked = await searches(page);
    await page.waitForTimeout(1_500);
    expect(await searches(page)).toBe(asked);
    await searchAnswers(page, null);
    await area(page).getByRole("button", { name: "Try again" }).click();
    await expect(page.getByTestId(place.hit)).toHaveCount(2);
  });

  test(`${place.name}: a search refused as the app gets ready is asked once more`, async ({ page }) => {
    await start(page, justStarted);
    const refuse = await holdSearch(page);
    await place.type(page, "asd");
    await expect.poll(() => searches(page)).toBe(1);
    await appReady(page);
    await refuse();
    await expect(page.getByTestId(place.hit)).toHaveCount(2);
    expect(await searches(page)).toBe(2);
    expect(await said(page)).not.toContain(place.failed);
  });

  for (const back of ["the device is online again", "the sync runs again"] as const)
    test(`${place.name}: a failed search is asked again once ${back}`, async ({ page }) => {
      await start(page, (page) => searchAnswers(page, "platform.unavailable"));
      await place.type(page, "asd");
      await expect(area(page)).toContainText(place.failed);
      const away = (page: Page, gone: boolean) => (back === "the sync runs again" ? syncRuns(page, !gone) : network(page, !gone));
      await away(page, true);
      const asked = await searches(page);
      await away(page, false);
      await expect.poll(() => searches(page)).toBe(asked + 1);
      await expect(area(page)).toContainText(place.failed);
      await page.waitForTimeout(1_000);
      expect(await searches(page), "one change, one search").toBe(asked + 1);
      await away(page, true);
      await searchAnswers(page, null);
      await away(page, false);
      await expect(page.getByTestId(place.hit)).toHaveCount(2);
    });

  test(`${place.name}: a name changed while it waits: a late answer to the first one isn't shown for the second`, async ({ page }) => {
    await start(page, justStarted);
    await addUsernames(page, ["qwefred"]);
    await place.type(page, "asd");
    await expect(area(page)).toContainText(WAITS);
    await searchAnswers(page, null);
    const answer = await holdSearch(page);
    await syncRuns(page, true);
    await expect.poll(() => searches(page)).toBe(2);
    await place.type(page, "qwe");
    await expect.poll(() => searches(page)).toBe(3);
    await answer();
    await expect(page.getByTestId(place.hit)).toHaveCount(1);
    await expect(page.getByTestId(place.hit)).toContainText("qwefred");
    expect(await said(page)).not.toContain("asdwilma");
  });

  test(`${place.name}: typing on while it waits asks only for the last text once the app is ready`, async ({ page }) => {
    await start(page, justStarted);
    await place.type(page, "asd");
    await expect(area(page)).toContainText(WAITS);
    await place.type(page, "asdw");
    await expect.poll(() => searches(page)).toBe(2);
    await expect(area(page)).toContainText(WAITS);
    await appReady(page);
    await expect(page.getByTestId(place.hit)).toHaveCount(1);
    await expect(page.getByTestId(place.hit)).toContainText("asdwilma");
    await page.waitForTimeout(500);
    expect(await searches(page)).toBe(3);
  });
}

const addSearch = (page: Page) => page.getByRole("searchbox", { name: "Search username" });
const openAdd = async (page: Page) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await addUsernames(page, ["asdfred", "asdwilma"]);
  await contacts(page);
};

test("Add contact: a search refused after its tab was left and opened again still goes on", async ({ page }) => {
  await openAdd(page);
  await justStarted(page);
  const refuse = await holdSearch(page);
  await page.getByTestId("contacts-add").click();
  await addSearch(page).fill("asd");
  await expect.poll(() => searches(page)).toBe(1);
  await page.getByTestId("add-contact-tabs-scan").click();
  await expect(addSearch(page)).toHaveCount(0);
  await page.getByTestId("add-contact-tabs-search").click();
  await expect(addSearch(page)).toHaveValue("asd");
  await refuse();
  await expect(page.getByTestId("add-contact")).toContainText(WAITS);
  await appReady(page);
  await expect(page.getByTestId("add-contact-hit")).toHaveCount(2);
});

test("Contacts and Add contact wait for the same search: with the one that asked closed, the other still finds the names", async ({ page }) => {
  await openAdd(page);
  await justStarted(page);
  await page.getByTestId("contacts-add").click();
  await addSearch(page).fill("asd");
  await expect(page.getByTestId("add-contact")).toContainText(WAITS);
  await page.getByRole("searchbox", { name: "Search", exact: true }).fill("asd");
  await expect(page.getByTestId("contacts-network")).toContainText(WAITS);
  await expect(page.getByTestId("add-contact")).toContainText(WAITS);
  await page.getByTestId("add-contact-close").click();
  await expect(page.getByTestId("add-contact")).toHaveCount(0);
  await expect(page.getByTestId("contacts-network")).toContainText(WAITS);
  await appReady(page);
  await expect(page.getByTestId("network-row")).toHaveCount(2);
});

test("Add contact: an old answer of nobody doesn't stand in for a search that waits", async ({ page }) => {
  await page.clock.install();
  await openAdd(page);
  await page.getByTestId("contacts-add").click();
  await addSearch(page).fill("zzz");
  await expect(page.getByTestId("add-contact-search-none")).toBeVisible();
  await page.getByTestId("add-contact-tabs-scan").click();
  await justStarted(page);
  await page.clock.fastForward(61_000);
  await page.getByTestId("add-contact-tabs-search").click();
  await expect(page.getByTestId("add-contact")).toContainText(WAITS);
  await expect(page.getByTestId("add-contact-search-none")).toHaveCount(0);
  await appReady(page);
  await expect(page.getByTestId("add-contact-search-none")).toBeVisible();
});

test("Send: more names asked for before the app is ready can be tried again, and come by themselves", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("sidebar-pay").click();
  await addUsernames(page, Array.from({ length: 30 }, (_, i) => `asd${String(i).padStart(2, "0")}`));
  await page.getByTestId("pay-address").fill("asd");
  await expect(page.getByTestId("network-row").first()).toBeVisible();
  const rows = () => page.getByTestId("network-row").count();
  while (await searches(page) === 1 && await page.getByTestId("contacts-network-more").isVisible()) {
    const before = await rows();
    await justStarted(page);
    await page.getByTestId("contacts-network-more").click();
    await expect.poll(async () => await rows() > before || await searches(page) > 1).toBe(true);
  }
  await expect(page.getByTestId("contacts-network-more-error")).toBeVisible();
  await expect(page.getByTestId("contacts-network-more-retry")).toBeEnabled();
  const before = await rows();
  await appReady(page);
  await expect.poll(rows).toBeGreaterThan(before);
  await expect(page.getByTestId("contacts-network-more-error")).toHaveCount(0);
});

test("Contacts: the contacts on this device stay listed while the search waits, however long", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await contacts(page);
  await justStarted(page);
  await page.getByRole("searchbox", { name: "Search", exact: true }).fill("bob");
  await expect(page.getByTestId("contacts-network")).toContainText(WAITS);
  await expect(page.getByTestId("contact-row")).toHaveCount(1);
  await page.waitForTimeout(3_000);
  await expect(page.getByTestId("contacts-network")).toContainText(WAITS);
  await expect(page.getByTestId("contact-row")).toHaveCount(1);
});

test("Send: a contact is listed and can be paid while the search waits", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("sidebar-pay").click();
  await justStarted(page);
  await page.getByTestId("pay-address").fill("bob");
  await expect(page.getByTestId("pay-recipient-popover")).toContainText(WAITS);
  await page.getByTestId("pay-picker-row").click();
  await expect(page.getByTestId("pay-payee-name")).toContainText("Bob");
});

test("Send: with the list closed, the line under the field says that it waits", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("sidebar-pay").click();
  await addUsernames(page, ["asdfred", "asdwilma"]);
  await justStarted(page);
  await page.getByTestId("pay-address").fill("asd");
  await expect(page.getByTestId("pay-recipient-popover")).toContainText(WAITS);
  const amount = page.getByTestId("pay-amount");
  const box = await amount.boundingBox();
  await page.getByRole("heading", { name: "Send", exact: true }).click();
  await expect(page.getByTestId("pay-recipient-popover")).toHaveCount(0);
  await expect(page.getByTestId("pay-scan")).toHaveText(WAITS);
  await appReady(page);
  await expect(page.getByTestId("pay-scan")).toHaveText("Choose a recipient from the list.");
  expect(await amount.boundingBox()).toEqual(box);
});
