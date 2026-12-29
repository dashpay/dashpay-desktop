import { expect, test, type Page } from "@playwright/test";
import type { LinkRoute } from "../src/api/generated/types";
import { IDENTITY } from "../src/fixture/dashpay";
import { seriousAxeViolations } from "./axe";
import { artifactPath, authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// DP2-07: the Contacts split view on the fixture backend, whose `dashpay_contacts` sorts and
// filters as the engine does (src/fixture/contacts.test.ts). Tests are named by parity ID:
// IOS-072 (the Contacts tab: groups, search, hidden, the network search, the setup hint) and
// AND-090 (Android's sort orders).

async function openContacts(page: Page, scenario = "dashpay-registered", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  // A menu or link focuses the page's title in the next frame (shellBridge `focusPage`); a test
  // that focuses a row first can lose it to that frame.
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
  return errors;
}

const group = (page: Page, section: string) => page.getByTestId(`contacts-group-${section}`);
const names = (page: Page, section: string) => group(page, section).locator(".contact-row-name");
const row = (page: Page, name: string) => page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });
const search = (page: Page) => page.getByRole("searchbox", { name: "Search", exact: true });
const deliver = (page: Page, routes: LinkRoute[]) => page.evaluate((r) => window.__dwFixture!.deliverLinks(r), routes);

test("#1703: a request row beside the pane keeps the sender's name and username whole", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    const grace = window.__dwFixture!.world.dashpay!.contacts.find((c) => c.summary.displayName === "Grace Hopper")!.summary;
    grace.displayName = "BL-162 2026-11-22T19:15";
    grace.unverified = true;
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  const request = row(page, "BL-162");
  await request.click();
  await expect(page.getByTestId("contact-detail")).toBeVisible();
  await expect(request.locator(".chip")).toHaveCount(0);
  await expect(request.locator(".contact-row-note")).toHaveText("Request received");
  for (const part of [".contact-row-name", ".contact-row-username"]) {
    const cut = await request.locator(part).evaluate((el) => el.scrollWidth > el.clientWidth);
    expect(cut, part).toBe(false);
  }
  expect(errors).toEqual([]);
});

test("the own profile tops the list and opens My profile, where another username is added", async ({ page }) => {
  const errors = await openContacts(page);
  const me = page.getByTestId("contacts-me");
  const main = await page.evaluate(() => {
    const d = window.__dwFixture!.world.dashpay;
    const id = d.identities.find((i) => i.identity === (d.status as { main: string }).main)!;
    return { name: id.profile?.displayName?.trim() || id.mainName!, username: `@${id.mainName}` };
  });
  await expect(page.getByTestId("contacts-list").locator(":scope > *").first()).toHaveAttribute("data-testid", "contacts-me");
  await expect(me.getByRole("heading", { level: 2 })).toHaveText("My profile");
  await expect(page.getByTestId("contacts-me-name")).toHaveText(main.name);
  await expect(page.getByTestId("contacts-me-username")).toHaveText(main.username);
  await expect(page.getByTestId("contacts-me-action")).toHaveText("Manage usernames");
  // A search lists who matches it: the own card leaves while the field holds text.
  await search(page).fill("gr");
  await expect(me).toHaveCount(0);
  await search(page).fill("");
  await expect(me).toBeVisible();
  await page.getByTestId("contacts-me-open").click();
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("profile-add-username")).toBeVisible();
  expect(errors).toEqual([]);
});

test("an identity without a username is pointed to choose one on My profile", async ({ page }) => {
  const errors = await openContacts(page, "dashpay-no-username");
  await expect(page.getByTestId("contacts-me-action")).toHaveText("Choose a username");
  await page.getByTestId("contacts-me-open").click();
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await expect(page.getByTestId("profile-choose-name")).toBeVisible();
  expect(errors).toEqual([]);
});

test("IOS-072 groups requests, contacts, pending and a closed Hidden, with the rows' names, chips and notes", async ({ page }) => {
  const errors = await openContacts(page);
  await expect(page.getByTestId("page-contacts").locator("h2.contacts-group-title")).toHaveText([
    "My profile",
    "Contact requests (2)",
    "My contacts",
    "Pending requests",
    "Hidden (2)",
  ]);
  await expect(names(page, "requests")).toHaveText(["@heidi", "Grace Hopper"]);
  await expect(names(page, "contacts")).toHaveText(["Bob Builder", "Carol", "@dave", "Erin"]);
  await expect(names(page, "pending")).toHaveText(["Frank"]);
  await expect(group(page, "requests").locator(".contact-row-note")).toHaveText(["Request received", "Request received"]);
  await expect(group(page, "pending").locator(".contact-row-note")).toHaveText(["Request sent"]);
  // A contact still setting up draws no chip: a payment finishes the setup, nothing to act on.
  await expect(row(page, "Carol").locator(".chip")).toHaveCount(0);
  await expect(row(page, "dave").getByTestId("contact-chip-unavailable")).toHaveText("Payments unavailable");
  await expect(row(page, "Erin").locator(".chip")).toHaveCount(0);
  await expect(row(page, "Bob Builder").locator(".contact-row-username")).toHaveText("@bob");
  await expect(row(page, "Bob Builder").locator(".contact-avatar")).toHaveText("BB");

  // Hidden is a closed disclosure; opening it shows ignored senders as such (D5).
  const hidden = group(page, "hidden").getByRole("button", { name: "Hidden (2)" });
  await expect(hidden).toHaveAttribute("aria-expanded", "false");
  await expect(names(page, "hidden")).toHaveCount(0);
  await hidden.click();
  await expect(hidden).toHaveAttribute("aria-expanded", "true");
  await expect(names(page, "hidden")).toHaveText(["Ivan", "Judy (work)"]);
  await expect(row(page, "Ivan").locator(".contact-row-note")).toHaveText("Ignored");
  expect(errors).toEqual([]);
});

test("AND-090 sorts My contacts and Hidden by the chosen order, for the session; requests stay newest first", async ({ page }) => {
  await openContacts(page);
  const sort = page.getByTestId("contacts-sort");
  const sortBy = async (order: string) => {
    await sort.click();
    await page.getByTestId(`contacts-sort-${order}`).click();
  };
  await expect(sort).toHaveAttribute("data-value", "displayName");
  await sort.click();
  await expect(page.getByTestId("contacts-sort-menu").getByRole("option")).toHaveText(["Name", "Username", "Date added", "Last activity"]);
  await sort.click();
  await sortBy("dateAdded");
  await expect(names(page, "contacts")).toHaveText(["Carol", "Erin", "Bob Builder", "@dave"]);
  // The last payment, else the contact's own time.
  await sortBy("lastActivity");
  await expect(names(page, "contacts")).toHaveText(["Bob Builder", "Carol", "Erin", "@dave"]);
  // Requests stay newest first whatever the sort: Heidi's came after Grace's, the reverse of their
  // name, username and id orders.
  for (const order of ["displayName", "username", "dateAdded", "lastActivity"]) {
    await sortBy(order);
    await expect(names(page, "requests")).toHaveText(["@heidi", "Grace Hopper"]);
  }
  // The choice outlives the page.
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("sidebar-contacts").click();
  await expect(page.getByTestId("contacts-sort")).toHaveAttribute("data-value", "lastActivity");
  await expect(names(page, "contacts")).toHaveText(["Bob Builder", "Carol", "Erin", "@dave"]);
});

test("IOS-072 filters the list as the user types, opens Hidden for matches, says when nothing matches, and Escape clears", async ({ page }) => {
  await openContacts(page);
  await search(page).fill("builder");
  await expect(page.getByTestId("contact-row")).toHaveCount(1);
  await expect(names(page, "contacts")).toHaveText(["Bob Builder"]);

  // An alias match in Hidden shows it, open, with no disclosure to close it meanwhile.
  await search(page).fill("work");
  await expect(names(page, "hidden")).toHaveText(["Judy (work)"]);
  await expect(group(page, "hidden").getByRole("button", { name: /Hidden/ })).toHaveCount(0);

  // The first four characters of an identity id match it.
  await search(page).fill(IDENTITY.dave.slice(0, 4));
  await expect(names(page, "contacts")).toHaveText(["@dave"]);

  // No contact and no one else on DashPay: the one card says so, across the page, with its way out.
  await search(page).fill("zzz");
  const none = page.getByTestId("contacts-no-match");
  await expect(none).toContainText("No contacts or others on DashPay match “zzz”");
  await expect(none).toContainText("Try another name or username.");
  await expect(none.getByRole("button", { name: "Clear search" })).toBeVisible();
  await expect(page.getByTestId("contacts-network")).toHaveCount(0);
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveCount(0);
  await expect(page.getByTestId("contacts-split")).toHaveClass(/is-solo/);
  await expect(page.getByTestId("contacts-pane")).toHaveCount(0);

  await search(page).press("Escape");
  await expect(search(page)).toHaveValue("");
  await expect(page.getByTestId("contact-row")).toHaveCount(7);
  // Hidden is closed again: the search opened it, not the user.
  await expect(group(page, "hidden").getByRole("button", { name: "Hidden (2)" })).toHaveAttribute("aria-expanded", "false");
});

test("IOS-072 searches the network from two characters: three new usernames, Show more and a pick open Add contact", async ({ page }) => {
  await openContacts(page);
  await search(page).fill("m");
  await expect(page.getByTestId("contacts-no-match")).toContainText("There are no contacts that match “m”");
  await expect(page.getByTestId("contacts-network")).toHaveCount(0);

  // No contact matches "ma" and DashPay has users who do: they are the result, under a line that
  // says so, and the card that says nothing matches is not shown.
  await search(page).fill("ma");
  const network = page.getByTestId("contacts-network");
  await expect(network.getByRole("heading")).toHaveText("Others on DashPay");
  await expect(network.getByTestId("network-row").locator(".contact-row-name")).toHaveText(["Mallory", "Marta", "@mateo"]);
  await expect(network.getByTestId("network-row").locator(".contact-row-username")).toHaveText(["@mallory", "@marta"]);
  await expect(network.getByTestId("network-row").locator(".chip")).toHaveCount(0);
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveText("None of your contacts match “ma”.");
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  await expect(network.getByRole("button", { name: /^Add contact / })).toHaveText(["Add contact", "Add contact", "Add contact"]);

  // Add Contact (DP2-08) takes the search, or the row's hit.
  await page.getByTestId("contacts-network-more").click();
  await expect(page.getByRole("searchbox", { name: "Search username" })).toHaveValue("ma");

  await network.getByTestId("network-row").filter({ hasText: "Marta" }).click();
  await expect(page.getByTestId("add-contact-name")).toHaveText("Marta");
  await expect(page.getByTestId("add-contact-identity").locator("bdi[title]")).toHaveAttribute("title", IDENTITY.marta);

  // Clearing the field drops the network rows at once.
  await search(page).fill("");
  await expect(network).toHaveCount(0);
});

test("IOS-072 network search shows strangers only: the identity itself and its contacts are listed above", async ({ page }) => {
  await openContacts(page);
  // "bo" finds @bob, who is a contact: the network section has nobody new to show.
  await search(page).fill("bo");
  await expect(names(page, "contacts")).toHaveText(["Bob Builder"]);
  await expect(page.getByTestId("contacts-network")).toHaveCount(0);
  // "al" finds only @alice, the identity itself: no contact and no one else, so the one card says so.
  await search(page).fill("al");
  await expect(page.getByTestId("contacts-no-match")).toContainText("No contacts or others on DashPay match “al”");
  await expect(page.getByTestId("contacts-network")).toHaveCount(0);
});

test("IOS-072 a failed network search says so and offers Try again", async ({ page }) => {
  await openContacts(page, "dashpay-search-offline");
  await search(page).fill("ma");
  const error = page.getByTestId("contacts-network-error");
  await expect(error).toContainText("Could not search the Dash network.");
  await expect(error.getByRole("button", { name: "Try again" })).toBeVisible();
  // The local list still answers, and the screen does not say that no one matches.
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveText("None of your contacts match “ma”.");
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  // DAPI answers again: Try again shows the search running, then the hits.
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.searchOffline = false;
  });
  await error.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByTestId("network-row")).toHaveCount(3);
  await expect(error).toHaveCount(0);
});

/** A user on the network, added to the fixture's directory. */
const addUser = (page: Page, user: { identity: string; username: string; displayName: string | null }) =>
  page.evaluate((u) => {
    window.__dwFixture!.world.dashpay.directory.push({ ...u, avatarUrl: null, relation: "stranger", unverified: false });
  }, user);

test("a search only DashPay answers: rows with avatar, name, username and Add contact, across the page", async ({ page }) => {
  const errors = await openContacts(page, "dashpay-avatars");
  await search(page).fill("234");
  const network = page.getByTestId("contacts-network");
  const rows = network.getByTestId("network-row");
  await expect(rows.locator(".contact-row-name")).toHaveText(["@234", "Priya Nair", "Tom Ruiz"]);
  // A user with no display name shows the username once.
  await expect(rows.nth(0).locator(".contact-row-username")).toHaveCount(0);
  await expect(rows.nth(1).locator(".contact-row-username")).toHaveText("@2345");
  await expect(rows.nth(2).locator(".contact-row-username")).toHaveText("@23456789876543234567");
  // They are no contacts, so initials stand for their pictures; a name with no letter falls back to "?".
  await expect(rows.locator(".contact-avatar")).toHaveText(["?", "PN", "TR"]);
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveText("None of your contacts match “234”.");
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  // Nothing is selected, so the results take the page's width.
  await expect(page.getByTestId("contacts-split")).toHaveClass(/is-solo/);
  const [list, split] = await Promise.all([page.getByTestId("contacts-list").boundingBox(), page.getByTestId("contacts-split").boundingBox()]);
  expect(list!.width).toBe(split!.width);

  // Add contact opens that user's card beside the list, with Send Contact Request.
  await network.getByRole("button", { name: "Add contact Priya Nair" }).click();
  await expect(page.getByTestId("add-contact-name")).toHaveText("Priya Nair");
  await expect(page.getByTestId("add-contact-username")).toHaveText("@2345");
  await expect(page.getByTestId("add-contact-identity").locator("bdi[title]")).toHaveAttribute("title", IDENTITY.two345);
  await expect(page.getByTestId("contacts-split")).not.toHaveClass(/is-solo/);
  await authorize(page, page.getByTestId("add-contact-send"));
  // The request is sent: Priya is a pending request of the list now, and no longer a result.
  await expect(page.getByTestId("add-contact-line")).toBeVisible();
  await search(page).fill("");
  await expect(row(page, "Priya Nair").locator(".contact-row-note")).toHaveText("Request sent");
  await search(page).fill("234");
  await expect(names(page, "pending")).toHaveText(["Priya Nair"]);
  await expect(rows.locator(".contact-row-name")).toHaveText(["@234", "Tom Ruiz"]);
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a search both lists answer: the contacts first, others on DashPay under them, beside the slot", async ({ page }) => {
  const errors = await openContacts(page);
  await addUser(page, { identity: "Er1kaQ7mPq2RsT5uVw8YzA3bC6dE7fG1hJ4kL9nMpQx", username: "erika", displayName: "Erika Mustermann" });
  await search(page).fill("eri");
  await expect(names(page, "contacts")).toHaveText(["Erin"]);
  const network = page.getByTestId("contacts-network");
  await expect(network.getByTestId("network-row").locator(".contact-row-name")).toHaveText(["Erika Mustermann"]);
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveCount(0);
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  // A contact can be chosen, so the slot stays beside the list with its prompt.
  await expect(page.getByTestId("contacts-split")).not.toHaveClass(/is-solo/);
  await expect(page.getByTestId("contact-pane-empty")).toContainText("Choose a contact");
  // The groups come first, in the order they read.
  const [contacts, others] = await Promise.all([group(page, "contacts").boundingBox(), network.boundingBox()]);
  expect(contacts!.y + contacts!.height).toBeLessThanOrEqual(others!.y);
  await row(page, "Erin").click();
  await expect(page.getByTestId("contact-detail").getByRole("heading", { level: 2 })).toHaveText("Erin");
  expect(errors).toEqual([]);
});

test("a network search still out keeps the room its rows take, and says nothing matches only once it knows", async ({ page }) => {
  const errors = await openContacts(page);
  await fontsReady(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("search_users"));
  await search(page).fill("ma");
  const network = page.getByTestId("contacts-network");
  const loading = page.getByTestId("contacts-network-loading");
  await expect(loading.locator("li")).toHaveCount(3);
  await expect(network).toHaveAttribute("aria-busy", "true");
  await expect(network.getByRole("status")).toHaveText("Searching…");
  await expect(page.getByTestId("contacts-no-saved-match")).toHaveText("None of your contacts match “ma”.");
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  const before = await Promise.all([network.boundingBox(), loading.locator("li").first().boundingBox(), loading.locator("li").last().boundingBox(), page.getByTestId("contacts-no-saved-match").boundingBox()]);

  await release.evaluate((resume) => resume());
  const rows = network.getByTestId("network-row");
  await expect(rows).toHaveCount(3);
  await expect(network).toHaveAttribute("aria-busy", "false");
  const item = (i: number) => rows.nth(i).locator("xpath=..");
  const after = await Promise.all([network.boundingBox(), item(0).boundingBox(), item(2).boundingBox(), page.getByTestId("contacts-no-saved-match").boundingBox()]);
  expect(after).toEqual(before);

  // A search no one answers: the card comes once the network has said so, not while it is asked.
  const again = await page.evaluateHandle(() => window.__dwFixture!.hold("search_users"));
  await search(page).fill("zq");
  await expect(loading.locator("li")).toHaveCount(3);
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  await again.evaluate((resume) => resume());
  await expect(page.getByTestId("contacts-no-match")).toContainText("No contacts or others on DashPay match “zq”");
  // A longer text can find no more: the card stays while that search runs.
  const third = await page.evaluateHandle(() => window.__dwFixture!.hold("search_users"));
  await search(page).fill("zqx");
  await expect(page.getByTestId("contacts-no-match")).toContainText("“zqx”");
  await expect(loading).toHaveCount(0);
  await third.evaluate((resume) => resume());
  await expect(page.getByTestId("contacts-no-match")).toContainText("“zqx”");
  expect(errors).toEqual([]);
});

test("an answer of no one stops answering for a longer search once the search itself would ask again", async ({ page }) => {
  await page.clock.install();
  const errors = await openContacts(page);
  const loading = page.getByTestId("contacts-network-loading");
  await search(page).fill("zq");
  await expect(page.getByTestId("contacts-no-match")).toContainText("“zq”");
  await page.clock.runFor(61_000);
  const held = await page.evaluateHandle(() => window.__dwFixture!.hold("search_users"));
  await search(page).fill("zqx");
  await expect(loading.locator("li")).toHaveCount(3);
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
  await held.evaluate((resume) => resume());
  await expect(page.getByTestId("contacts-no-match")).toContainText("“zqx”");
  expect(errors).toEqual([]);
});

test("the network card waits for the list's own answer, so it opens where it stays", async ({ page }) => {
  const errors = await openContacts(page);
  // The whole list has answered first: the hold is for the next read, and that must be the search's.
  await expect(page.getByTestId("contact-row")).toHaveCount(7);
  // The list's answer for "ma" is late; the network was asked meanwhile.
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dashpay_contacts"));
  await search(page).fill("ma");
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("search_users"))).toBe(true);
  expect(await page.getByTestId("contacts-network").count()).toBe(0);
  await expect(page.getByTestId("contact-row")).toHaveCount(7);
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("contacts-no-saved-match")).toBeVisible();
  await expect(page.getByTestId("network-row")).toHaveCount(3);
  expect(errors).toEqual([]);
});

test("clearing the search and typing at once does not bring the cleared search back", async ({ page }) => {
  await openContacts(page);
  await search(page).fill("zzz");
  await expect(page.getByTestId("contacts-no-match")).toBeVisible();
  await search(page).press("Escape");
  await expect(page.getByTestId("contact-row")).toHaveCount(7);
  await search(page).pressSequentially("b");
  // Before the new text is searched for, the list is still the whole list, not the old "zzz".
  expect(await page.getByTestId("contacts-no-match").count()).toBe(0);
  await expect(names(page, "contacts")).toHaveText(["Bob Builder"]);
  await expect(page.getByTestId("contacts-no-match")).toHaveCount(0);
});

test("a request row's Ignore during a search hands focus to the heading, not to a network row", async ({ page }) => {
  await openContacts(page);
  await addUser(page, { identity: "He1drunQ7mPq2RsT5uVw8YzA3bC6dE7fG1hJ4kL9nMp", username: "heidrun", displayName: "Heidrun" });
  await search(page).fill("hei");
  await expect(names(page, "requests")).toHaveText(["@heidi"]);
  await expect(page.getByTestId("network-row").locator(".contact-row-name")).toHaveText(["Heidrun"]);
  await page.getByTestId("contact-row-ignore").focus();
  await page.keyboard.press("Enter");
  await expect(group(page, "requests")).toHaveCount(0);
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
});

test("the keyboard moves between the network rows, and Enter opens the one in focus", async ({ page }) => {
  await openContacts(page);
  await search(page).fill("ma");
  const rows = page.getByTestId("network-row");
  await expect(rows).toHaveCount(3);
  await rows.nth(0).focus();
  await page.keyboard.press("ArrowDown");
  await expect(rows.nth(1)).toBeFocused();
  await page.keyboard.press("End");
  await expect(rows.nth(2)).toBeFocused();
  await page.keyboard.press("Home");
  await expect(rows.nth(0)).toBeFocused();
  // Tab reaches the row's own Add contact.
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Add contact Mallory" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("add-contact-name")).toHaveText("Mallory");
});

test("IOS-072 the setup hint: nothing while the setup finishes on its own, Unlock when unlocked for mixing only", async ({ page }) => {
  await openContacts(page);
  const hint = page.getByTestId("contacts-setup-hint");
  await expect(page.getByTestId("contact-row").first()).toBeVisible();
  await expect(hint).toHaveCount(0);

  await openContacts(page, "dashpay-contacts-mixing-only");
  await expect(hint).toContainText("Unlock to finish setting up 1 contact");
  await page.getByTestId("contacts-setup-unlock").click();
  await expect(page.getByTestId("unlock-sheet").first()).toBeVisible();
});

test("with a list taller than the window, the empty slot's message stays in view as the page scrolls", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  const errors = await openContacts(page);
  const title = page.getByTestId("contact-pane-empty").getByText("Choose a contact");
  await expect(title).toBeInViewport({ ratio: 1 });
  // The list is taller than the window: scroll the page to its end.
  const last = page.locator('[data-testid^="contacts-group-"]').last();
  await last.scrollIntoViewIfNeeded();
  await expect(last).toBeInViewport();
  await expect(title).toBeInViewport({ ratio: 1 });
  expect(errors).toEqual([]);
});

test("selecting a row shows it in the detail slot; a search that filters it out keeps it there", async ({ page }) => {
  await openContacts(page);
  await expect(page.getByTestId("contact-pane-empty")).toContainText("Choose a contact");
  await row(page, "Carol").click();
  await expect(row(page, "Carol")).toHaveAttribute("aria-current", "true");
  const detail = page.getByTestId("contact-detail");
  await expect(detail.getByRole("heading", { level: 2 })).toHaveText("Carol");
  await expect(page.getByTestId("contact-detail-identity").locator("bdi[title]")).toHaveAttribute("title", IDENTITY.carol);
  await expect(page.getByTestId("contact-detail-relation")).toHaveText("Contact");
  await expect(page.getByTestId("contact-detail-channel")).toHaveText("Setting up");
  // DP2-09 fills the rest of the slot: Carol's channel is still being set up and a payment finishes
  // that (DP3-06 D15), so Pay is on with no note.
  await expect(page.getByTestId("contact-pay")).toBeEnabled();
  await expect(page.getByTestId("contact-pane-note")).toHaveCount(0);

  await search(page).fill("grace");
  await expect(names(page, "requests")).toHaveText(["Grace Hopper"]);
  await expect(detail.getByRole("heading", { level: 2 })).toHaveText("Carol");

  // A request row has no channel line.
  await row(page, "Grace Hopper").click();
  await expect(page.getByTestId("contact-detail-relation")).toHaveText("Request received");
  await expect(page.getByTestId("contact-detail-channel")).toHaveCount(0);
});

test("the keyboard moves between rows across groups and Enter selects", async ({ page }) => {
  await openContacts(page);
  await row(page, "heidi").focus();
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "Grace Hopper")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "Bob Builder")).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(row(page, "Grace Hopper")).toBeFocused();
  // Hidden is closed, so End stops at Pending's last row.
  await page.keyboard.press("End");
  await expect(row(page, "Frank")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "Frank")).toBeFocused();
  await page.keyboard.press("Home");
  await expect(row(page, "heidi")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(row(page, "Grace Hopper")).toHaveAttribute("aria-current", "true");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press(" ");
  await expect(row(page, "Bob Builder")).toHaveAttribute("aria-current", "true");
});

test("D11 a selection the search hides leaves the slot when its relation goes", async ({ page }) => {
  const errors = await openContacts(page);
  const detail = page.getByTestId("contact-detail");
  // Carol's relation goes while a search hides her row: the slot empties.
  await row(page, "Carol").click();
  await search(page).fill("grace");
  await expect(names(page, "requests")).toHaveText(["Grace Hopper"]);
  await expect(detail.getByRole("heading", { level: 2 })).toHaveText("Carol");
  await page.evaluate((carol) => {
    const f = window.__dwFixture!;
    f.world.dashpay.contacts = f.world.dashpay.contacts.filter((c) => c.summary.contact !== carol);
    const walletId = f.world.wallets[0].summary.walletId;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
  }, IDENTITY.carol);
  await expect(page.getByTestId("contact-pane-empty")).toBeVisible();
  expect(errors).toEqual([]);
});

test("D11 a selection the search hides leaves the slot when another identity becomes main", async ({ page }) => {
  const errors = await openContacts(page);
  const detail = page.getByTestId("contact-detail");
  // Its contacts are not the old identity's.
  await row(page, "Bob Builder").click();
  await search(page).fill("grace");
  await expect(detail.getByRole("heading", { level: 2 })).toHaveText("Bob Builder");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const d = f.world.dashpay;
    const other = "9qWZ5vJxnxV4gNTjYzLM7rpyV8Ff2T3vV9aH6uDWkQZt";
    d.identities = [...d.identities.map((i) => ({ ...i, isMain: false })), { ...d.identities[0], identity: other, index: 1, isMain: true, names: [], mainName: null }];
    d.status = { kind: "ready", main: other };
    d.contacts = [];
    const walletId = f.world.wallets[0].summary.walletId;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "identities" } });
  });
  // The new identity has no contact named Grace: she is found on DashPay, and the slot is gone.
  await expect(page.getByTestId("contacts-no-saved-match")).toBeVisible();
  await expect(page.getByTestId("network-row").locator(".contact-row-name")).toHaveText(["Grace Hopper"]);
  await expect(page.getByTestId("contact-pane-empty")).toHaveCount(0);
  await expect(detail).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("IOS-072 a network hit that becomes a request leaves Others on DashPay (D21)", async ({ page }) => {
  const errors = await openContacts(page);
  await search(page).fill("ma");
  const mallory = page.locator(`[data-testid="network-row"][data-identity="${IDENTITY.mallory}"]`);
  await expect(mallory).toHaveCount(1);
  // Mallory's request arrives; the cached search answer still calls Mallory a stranger.
  await page.evaluate((id) => {
    const f = window.__dwFixture!;
    const d = f.world.dashpay;
    const request = structuredClone(d.contacts.find((c) => c.summary.relation === "pendingIncoming")!);
    request.summary = { ...request.summary, contact: id, username: "mallory", displayName: "Mallory", alias: null };
    d.contacts = [...d.contacts, request];
    const walletId = f.world.wallets[0].summary.walletId;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId, change: { domain: "contacts", identity: d.identities[0].identity } });
  }, IDENTITY.mallory);
  await expect(names(page, "requests")).toHaveText(["Mallory"]);
  await expect(mallory).toHaveCount(0);
  await expect(page.getByTestId("network-row")).toHaveCount(3);
  expect(errors).toEqual([]);
});

test("Add contact opens in the slot, in place of a dashpay: link's card; a row replaces either", async ({ page }) => {
  await openContacts(page);
  await page.getByTestId("contacts-add").click();
  const add = page.getByTestId("add-contact");
  await expect(add.getByRole("heading", { level: 2 })).toHaveText("Add a new contact");
  await add.getByRole("button", { name: "Close" }).click();
  await expect(page.getByTestId("contact-pane-empty")).toBeVisible();

  await deliver(page, [{ kind: "addContact", identity: IDENTITY.bob, username: "bob" }]);
  await expect(page.getByTestId("add-contact-username")).toHaveText("@bob");
  // Add contact starts afresh: the link's candidate goes.
  await page.getByTestId("contacts-add").click();
  await expect(add).toBeVisible();
  await expect(page.getByTestId("add-contact-candidate")).toHaveCount(0);
  await row(page, "Bob Builder").click();
  await expect(page.getByTestId("contact-detail")).toBeVisible();
  await expect(add).toHaveCount(0);
});

test("IOS-072 no contacts: the empty state offers Add contact; a pass before any snapshot says updating", async ({ page }) => {
  await openContacts(page, "dashpay-contacts-empty");
  await expect(page.getByTestId("contacts-empty")).toContainText("No contacts yet");
  await page.getByTestId("contacts-empty-search").click();
  await expect(page.getByTestId("add-contact")).toBeVisible();

  await openContacts(page, "dashpay-contacts-updating");
  await expect(page.getByTestId("contacts-updating")).toHaveText("Updating contacts…");
  await expect(page.getByTestId("contacts-empty")).toHaveCount(0);
  // The header's Add contact stays: the updating line is not the card that replaces it.
  await expect(page.getByTestId("contacts-add")).toBeVisible();
  await page.getByTestId("contacts-add").click();
  await expect(page.getByTestId("add-contact")).toBeVisible();

  // After a snapshot, the rows stay, under the line.
  await openContacts(page, "dashpay-contacts-refreshing");
  await expect(page.getByTestId("contacts-updating-line")).toHaveText("Updating contacts…");
  await expect(page.getByTestId("contact-row")).toHaveCount(7);
});

test("a DashPay state that cannot be read says so and offers Try again", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light", "&fail=dashpay_status:rpc"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  const failed = page.getByTestId("contacts-status-error");
  await expect(failed).toContainText("Could not read DashPay's state");
  await page.evaluate(() => window.__dwFixture!.fail("dashpay_status", null));
  await failed.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByTestId("contact-row")).toHaveCount(7);
  expect(errors).toEqual([]);
});

test("without an identity Contacts offers Join DashPay; while registering it says so", async ({ page }) => {
  await openContacts(page, "dashpay-no-identity");
  await expect(page.getByTestId("contacts-join")).toContainText("Join DashPay");
  await expect(page.getByTestId("contacts-add")).toHaveCount(0);
  await page.getByTestId("contacts-join-button").click();
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();

  await openContacts(page, "dashpay-registering");
  await expect(page.getByTestId("contacts-registering")).toContainText("Your username is being registered");
});

test("contact cards and detail show verified local data: avatars and fall back to initials on absence, decode failure or error", async ({ page }) => {
  const remote: string[] = [];
  page.on("request", (req) => {
    const url = req.url();
    if (/^https?:\/\//i.test(url) && !/^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?\//i.test(url)) remote.push(url);
  });

  const errors = await openContacts(page, "dashpay-avatars", "light");
  const bobRow = row(page, "Bob Builder");
  const bobImg = bobRow.locator(".contact-avatar[data-picture] img.contact-avatar-img");
  await expect(bobImg).toHaveCount(1);
  await expect(bobImg).toHaveAttribute("src", /^data:image\/png;base64,/);
  await expect
    .poll(() => bobImg.evaluate((el: HTMLImageElement) => [el.naturalWidth, el.naturalHeight]))
    .toEqual([256, 256]);
  const rowBox = await bobImg.boundingBox();
  expect(rowBox && rowBox.width <= 30.5 && rowBox.height <= 30.5).toBe(true);

  // Grace's request is not accepted: her initials.
  await expect(row(page, "Grace Hopper").locator(".contact-avatar:not([data-picture])")).toHaveText("GH");

  // Carol has no avatar; Erin's payload is invalid base64 so onError restores initials.
  await expect(row(page, "Carol").locator(".contact-avatar:not([data-picture])")).toHaveText("C");
  await expect(row(page, "Carol").locator("img")).toHaveCount(0);
  await expect(row(page, "Erin").locator(".contact-avatar:not([data-picture])")).toHaveText("E");
  await expect(row(page, "Erin").locator("img")).toHaveCount(0);

  // Contact detail header shows the verified 256 px data: avatar for Bob and initials for Carol.
  await bobRow.click();
  const detail = page.getByTestId("contact-detail");
  const paneImg = detail.locator(".contact-avatar-pane[data-picture] img.contact-avatar-img");
  await expect(paneImg).toHaveCount(1);
  await expect(paneImg).toHaveAttribute("src", /^data:image\/png;base64,/);
  await expect
    .poll(() => paneImg.evaluate((el: HTMLImageElement) => [el.naturalWidth, el.naturalHeight]))
    .toEqual([256, 256]);
  const paneBox = await paneImg.boundingBox();
  expect(paneBox && paneBox.width <= 56.5 && paneBox.height <= 56.5).toBe(true);

  await row(page, "Carol").click();
  await expect(detail.locator(".contact-avatar-pane:not([data-picture])")).toHaveText("C");
  await expect(detail.locator(".contact-avatar-pane img")).toHaveCount(0);

  // When dashpay_avatar fails (e.g. fetch/hash error), cards and detail fall back to initials.
  await page.goto(fixtureUrl("dashpay-avatars", "light", "&fail=dashpay_avatar:none"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await expect(row(page, "Bob Builder").locator(".contact-avatar:not([data-picture])")).toHaveText("BB");
  await row(page, "Bob Builder").click();
  await expect(detail.locator(".contact-avatar-pane:not([data-picture])")).toHaveText("BB");

  expect(remote).toEqual([]);
  expect(errors).toEqual([]);
});

// Every state of the page in the light theme, with 0 serious axe issues.
const STATES: Record<string, { scenario: string; go: (page: Page) => Promise<void> }> = {
  list: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await group(page, "hidden").getByRole("button").click();
      await row(page, "Erin").click();
      await page.getByTestId("contact-detail").waitFor();
    },
  },
  // Each chip tone on a selected row's tint.
  "selected-info": { scenario: "dashpay-registered", go: (page) => row(page, "Carol").click() },
  // DP2-09: a request's pane with its row actions, a contact's details and activity, the banner.
  "pane-request": { scenario: "dashpay-registered", go: (page) => row(page, "heidi").click() },
  "pane-contact": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await row(page, "Bob Builder").click();
      await page.getByTestId("contact-activity-row").first().waitFor();
    },
  },
  "enable-banner": { scenario: "dashpay-no-keys", go: (page) => page.getByTestId("contacts-enable-fee").waitFor() },
  "selected-danger": { scenario: "dashpay-registered", go: (page) => row(page, "dave").click() },
  refreshing: { scenario: "dashpay-contacts-refreshing", go: (page) => page.getByTestId("contacts-updating-line").waitFor() },
  network: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await search(page).fill("ma");
      await page.getByTestId("contacts-network-more").click();
      await page.getByTestId("add-contact-hit").first().waitFor();
    },
  },
  "mixing-only": { scenario: "dashpay-contacts-mixing-only", go: (page) => page.getByTestId("contacts-setup-unlock").waitFor() },
  "network-only": {
    scenario: "dashpay-avatars",
    go: async (page) => {
      await search(page).fill("234");
      await page.getByTestId("network-row").nth(2).waitFor();
    },
  },
  searching: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await page.evaluate(() => void window.__dwFixture!.hold("search_users"));
      await search(page).fill("ma");
      await page.getByTestId("contacts-network-loading").waitFor();
    },
  },
  "no-match": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await search(page).fill("zzz");
      await page.getByTestId("contacts-no-match").waitFor();
    },
  },
  offline: {
    scenario: "dashpay-search-offline",
    go: async (page) => {
      await search(page).fill("ma");
      await page.getByTestId("contacts-network-error").waitFor();
    },
  },
  empty: { scenario: "dashpay-contacts-empty", go: (page) => page.getByTestId("contacts-empty").waitFor() },
  join: { scenario: "dashpay-no-identity", go: (page) => page.getByTestId("contacts-join").waitFor() },
};

for (const theme of FUNCTIONAL_THEMES) {
  for (const [name, { scenario, go }] of Object.entries(STATES)) {
    test(`contacts ${name} ${theme}: 0 serious axe issues`, async ({ page }, info) => {
      const errors = await openContacts(page, scenario, theme);
      await go(page);
      await fontsReady(page);
      await page.screenshot({ path: artifactPath(info, `${theme}-contacts-${name}.png`) });
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
}
