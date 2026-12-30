import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { MARKER_SCRIPT } from "../e2e-tauri/atspi-marker";
import { seriousAxeViolations } from "./axe";
import { artifactPath, fixtureUrl, openPaySection, sendFromDash } from "./helpers";

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function pay(page: Page) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("sidebar-pay").click();
  return page.getByRole("combobox", { name: "Send to" });
}

test("a pasted payment URI reviews and sends the exact address and amount", async ({ page }) => {
  const field = await pay(page);
  await field.fill(`dash:${ADDRESS}?amount=0.02500001&label=Rent`);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-label")).toHaveValue("Rent");
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.02500001");
  await sendFromDash(page);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.02500001");
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_broadcast"))).toHaveLength(1);
});

test("keyboard suggestions lead to the contact send, with no layout shift", async ({ page }) => {
  const field = await pay(page);
  const amount = page.getByTestId("pay-amount");
  const before = await amount.boundingBox();
  await field.fill("Bob");
  await expect(page.getByRole("option").first()).toContainText("Bob Builder");
  expect(await amount.boundingBox()).toEqual(before);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await field.press("ArrowDown");
  await expect(field).toHaveAttribute("aria-activedescendant", /option/);
  await field.press("Escape");
  await expect(field).toHaveAttribute("aria-expanded", "false");
  await field.press("ArrowDown");
  await field.press("Enter");
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Bob Builder");
  await sendFromDash(page);
  await amount.fill("0.01");
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-note").fill("Lunch");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-contact")).toContainText("Bob Builder");
  await expect(page.getByTestId("pay-confirm")).toContainText("Lunch");
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_broadcast"))).toHaveLength(1);
});

test("Pay loads more username results in place and keeps the form focused", async ({ page }) => {
  const field = await pay(page);
  const amount = page.getByTestId("pay-amount");
  await amount.fill("0.01");
  await field.fill("ma");
  await expect(page.getByTestId("contacts-network-more")).toBeVisible();
  await expect(page.getByTestId("network-row")).toHaveCount(3);
  const searchesBefore = await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "search_users").length);

  const more = page.getByTestId("contacts-network-more");
  expect(await more.evaluate((element) => {
    const event = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    element.dispatchEvent(event);
    return event.defaultPrevented;
  })).toBe(true);
  await more.click();

  await expect(page.getByTestId("network-row")).toHaveCount(5);
  await expect(page.getByTestId("contacts-network-more")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "search_users").length)).toBe(searchesBefore);
  await expect(field).toHaveValue("ma");
  await expect(amount).toHaveValue("0.01");
  await expect(field).toBeFocused();
});

test("Pay ignores the second pointer press when Show more reveals rows", async ({ page }) => {
  await pay(page);
  const field = page.getByRole("combobox", { name: "Send to" });
  await field.fill("ma");
  const more = page.getByTestId("contacts-network-more");
  await expect(more).toBeVisible();
  const box = await more.boundingBox();
  expect(box).not.toBeNull();
  await page.mouse.move(box!.x + box!.width / 2, box!.y + box!.height / 2);
  await page.mouse.down();
  await page.mouse.up();
  await page.mouse.click(box!.x + box!.width / 2, box!.y + box!.height / 2);
  await expect(page.getByTestId("pay-recipient-chip")).toHaveCount(0);
  await expect(page.getByTestId("network-row")).toHaveCount(5);
});

async function addNames(page: Page, prefix: string, count: number, samePerson = false) {
  await page.evaluate(({ prefix, count, samePerson }) => {
    const directory = window.__dwFixture!.world.dashpay.directory;
    for (let i = 0; i < count; i++) {
      const username = prefix + String(i).padStart(2, "0");
      directory.push({
        identity: prefix + String(samePerson ? 0 : i).padStart(40, "0"),
        username, displayName: null, avatarUrl: null, relation: "stranger", unverified: false,
      });
    }
  }, { prefix, count, samePerson });
}

async function usernameSearch(page: Page, count = 30) {
  const field = await pay(page);
  await addNames(page, "zq", count);
  await field.fill("zq");
  const rows = page.getByTestId("network-row");
  await expect(rows).toHaveCount(3);
  return { field, rows, more: page.getByTestId("contacts-network-more") };
}

async function holdSearch(page: Page, fail = false) {
  const release = await page.evaluateHandle((offline) => {
    const fixture = window.__dwFixture!;
    fixture.world.dashpay.searchOffline = offline;
    const resume = fixture.hold("search_users");
    return () => {
      fixture.world.dashpay.searchOffline = false;
      resume();
    };
  }, fail);
  return () => release.evaluate((resume) => resume());
}

test("a tap where Loading was cannot pick a username when the next page arrives", async ({ page }) => {
  const { field, rows, more } = await usernameSearch(page);
  await more.click();
  await expect(rows).toHaveCount(12);
  const release = await holdSearch(page);
  await more.click();
  await expect(more).toHaveText("Loading…");
  const box = await more.boundingBox();
  expect(box).not.toBeNull();
  await page.waitForTimeout(700);
  await release();
  await expect(rows).toHaveCount(24);
  await page.mouse.click(box!.x + box!.width / 2, box!.y + box!.height / 2);
  await expect(page.getByTestId("pay-recipient-chip")).toHaveCount(0);
  await expect(rows).toHaveCount(24);
  for (let i = 0; i < 24; i++) await field.press("ArrowDown");
  await expect(field).toHaveAttribute("aria-activedescendant", /zq23/);
});

test("Enter selects the second username when two names belong to the same person", async ({ page }) => {
  const field = await pay(page);
  await addNames(page, "zq", 2, true);
  await field.fill("zq");
  await expect(page.getByTestId("network-row")).toHaveCount(2);
  await field.press("ArrowDown");
  await field.press("ArrowDown");
  await field.press("Enter");
  await expect(page.getByTestId("pay-found-name")).toHaveText("@zq01");
});

test("after showing 96 usernames a new search still reaches every match", async ({ page }) => {
  const { field, rows, more } = await usernameSearch(page, 96);
  for (let n = 12; n <= 96; n += 12) {
    await more.click();
    await expect(rows).toHaveCount(n);
  }
  await expect(more).toHaveCount(0);
  await addNames(page, "xy", 18);
  await field.fill("xy");
  await expect(rows).toHaveCount(3);
  await more.click();
  await expect(rows).toHaveCount(12);
  await more.click();
  await expect(rows.locator(".contact-row-name")).toHaveText(Array.from({ length: 18 }, (_, i) => "@xy" + String(i).padStart(2, "0")));
  await expect(more).toHaveCount(0);
});

test("usernames stay through one loading message and one error, and Try again adds the next page", async ({ page }) => {
  const { rows, more } = await usernameSearch(page);
  const popup = page.getByTestId("pay-recipient-popover");
  await more.click();
  await expect(rows).toHaveCount(12);
  const firstPage = await rows.allTextContents();
  const release = await holdSearch(page, true);
  await more.click();
  await expect(more).toHaveText("Loading…");
  await expect(popup.getByText(/Loading…|Checking recipient…/)).toHaveCount(1);
  await expect(rows).toHaveText(firstPage);
  await release();
  await expect(popup.getByText("Could not search")).toHaveCount(1);
  await expect(page.getByRole("status").filter({ hasText: "Could not search" })).toHaveCount(1);
  await expect(rows).toHaveText(firstPage);
  await popup.getByRole("button", { name: "Try again" }).click();
  await expect(rows).toHaveCount(24);
  expect((await rows.allTextContents()).slice(0, 12)).toEqual(firstPage);
  await expect(popup.getByText("Could not search")).toHaveCount(0);
});

test("a late second page never replaces the names for a new search", async ({ page }) => {
  const { field, rows, more } = await usernameSearch(page);
  await more.click();
  await expect(rows).toHaveCount(12);
  const release = await holdSearch(page);
  await more.click();
  await expect(more).toHaveText("Loading…");
  await addNames(page, "xy", 18);
  await field.fill("xy");
  await expect(rows).toHaveCount(3);
  await expect(rows.first()).toContainText("@xy00");
  await release();
  await more.click();
  await expect(rows).toHaveCount(12);
  await more.click();
  await expect(rows).toHaveCount(18);
  await expect(rows.filter({ hasText: "@zq" })).toHaveCount(0);
  await expect(field).toHaveValue("xy");
});

for (const paged of [false, true]) {
  test(`refreshing ${paged ? "24 usernames" : "the first results"} hides old choices and offers Try again on failure`, async ({ page }) => {
    const { field, rows, more } = await usernameSearch(page);
    if (paged) {
      await more.click();
      await expect(rows).toHaveCount(12);
      await more.click();
      await expect(rows).toHaveCount(24);
    }
    await field.press("ArrowDown");
    const release = await holdSearch(page, true);
    await page.clock.setFixedTime(new Date(Date.now() + 65_000));
    await page.evaluate(() => {
      window.dispatchEvent(new Event("offline"));
      window.dispatchEvent(new Event("online"));
    });
    const popup = page.getByTestId("pay-recipient-popover");
    await expect(rows).toHaveCount(0);
    await expect(popup).toHaveText("Checking recipient…");
    await field.press("Enter");
    await expect(field).toHaveValue("zq");
    await release();
    await expect(popup).toContainText("Could not search");
    await expect(rows).toHaveCount(0);
    await popup.getByRole("button", { name: "Try again" }).click();
    await expect(rows).toHaveCount(paged ? 24 : 3);
  });
}

test("usernames stay while an older copy of the next page is read again, and after that fails", async ({ page }) => {
  const { field, rows, more } = await usernameSearch(page);
  await more.click();
  await expect(rows).toHaveCount(12);
  await more.click();
  await expect(rows).toHaveCount(24);
  await addNames(page, "xy", 2);
  await field.fill("xy");
  await expect(rows).toHaveCount(2);
  await page.clock.setFixedTime(new Date(Date.now() + 65_000));
  await field.fill("zq");
  await expect(rows).toHaveCount(3);
  await more.click();
  await expect(rows).toHaveCount(12);
  const release = await holdSearch(page, true);
  await more.click();
  await expect(more).toHaveText("Loading…");
  await expect(rows).toHaveCount(12);
  await release();
  const popup = page.getByTestId("pay-recipient-popover");
  await expect(popup).toContainText("Could not search");
  await expect(rows).toHaveCount(12);
  await popup.getByRole("button", { name: "Try again" }).click();
  await expect(rows).toHaveCount(24);
});

test("Enter picks no wallet when the highlighted username is being read again", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-two-wallets", "light"));
  await page.getByTestId("sidebar-pay").click();
  await addNames(page, "sa", 3);
  const field = page.getByRole("combobox", { name: "Send to" });
  await field.fill("sa");
  const rows = page.getByTestId("network-row");
  await expect(rows).toHaveCount(3);
  await field.press("ArrowUp");
  await expect(rows.last()).toHaveAttribute("aria-selected", "true");
  const release = await holdSearch(page);
  await page.clock.setFixedTime(new Date(Date.now() + 65_000));
  await page.evaluate(() => {
    window.dispatchEvent(new Event("offline"));
    window.dispatchEvent(new Event("online"));
  });
  await expect(rows).toHaveCount(0);
  await expect(page.getByRole("option")).toHaveCount(1);
  await expect(page.getByTestId("pay-wallet-row")).toContainText("Savings");
  await field.press("Enter");
  await expect(page.getByRole("option")).toHaveCount(1);
  await expect(field).toHaveValue("sa");
  await release();
  await expect(rows).toHaveCount(3);
});

test("a second Enter after the last usernames are shown picks nobody", async ({ page }) => {
  const { field, rows, more } = await usernameSearch(page, 5);
  await field.press("ArrowDown");
  await field.press("Tab");
  await page.keyboard.press("Tab");
  await expect(more).toBeFocused();
  // One Enter as early as a held key can reach the list, and one a person presses.
  await page.evaluate(() => document.addEventListener("focusin", ({ target }) => {
    if (target instanceof HTMLElement && target.role === "listbox") queueMicrotask(() => target.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })));
  }));
  await page.keyboard.press("Enter");
  await expect(rows).toHaveCount(5);
  await expect(more).toHaveCount(0);
  await expect(page.getByRole("listbox")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(rows).toHaveCount(5);
  await expect(field).toHaveValue("zq");
});

test("typing back in Send to after Tab and Enter on Show more keeps every letter", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-two-wallets", "light"));
  await page.getByTestId("sidebar-pay").click();
  await addNames(page, "sa", 18);
  const field = page.getByRole("combobox", { name: "Send to" });
  await field.fill("sa");
  const more = page.getByTestId("contacts-network-more");
  await expect(more).toBeVisible();
  await field.press("Tab");
  await page.keyboard.press("Tab");
  await expect(more).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("network-row")).toHaveCount(12);
  await field.focus();
  await page.keyboard.press("End");
  await page.keyboard.type("vings");
  await expect(field).toHaveValue("savings");
  await expect(field).toBeFocused();
  await expect(page.getByTestId("pay-wallet-row")).toContainText("Savings");
});

test("Contacts opens the list and clearing a picked contact returns to the same field", async ({ page }) => {
  const field = await pay(page);
  await page.getByRole("button", { name: "Contacts", exact: true }).click();
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.getByRole("option", { name: /Carol/ }).click();
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Carol");
  await page.getByTestId("pay-payee-change").click();
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
  await expect(page.getByTestId("pay-address-book")).toBeVisible();
});

test("pasting a QR image resolves in the same field", async ({ page }) => {
  const field = await pay(page);
  await field.evaluate((el, address) => {
    const data = new DataTransfer();
    data.items.add(new File([`fixture-qr:\ndash:${address}?amount=0.25`], "fixture.png", { type: "image/png" }));
    el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, ADDRESS);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(field).toHaveValue(ADDRESS);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
});

test("changing a quoted recipient requires a fresh estimate before review", async ({ page }) => {
  const field = await pay(page);
  const review = page.getByTestId("pay-continue");
  await field.fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.02");
  await expect(review).toBeEnabled();
  await page.evaluate(() => {
    (window as Window & { releaseEstimate?: () => void }).releaseEstimate = window.__dwFixture!.hold("draft_estimate");
  });

  const next = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
  await field.fill(next);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(review).toBeDisabled();
  await expect(page.getByTestId("pay-fee-line")).toHaveCount(0);
  await page.getByTestId("pay-amount").press("Enter");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);

  await page.evaluate(() => (window as Window & { releaseEstimate?: () => void }).releaseEstimate?.());
  await review.click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(next);
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.02");
});

test("a late payment link cannot replace a contact selected while it was resolving", async ({ page }) => {
  const field = await pay(page);
  await page.evaluate(() => {
    (window as Window & { releaseLink?: () => void }).releaseLink = window.__dwFixture!.hold("route_link");
  });
  await field.fill(`dash:${ADDRESS}?amount=0.25&label=Rent`);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("route_link"))).toBe(true);
  await field.fill("Bob");
  await page.getByRole("option", { name: /Bob Builder/ }).click();
  await page.evaluate(() => (window as Window & { releaseLink?: () => void }).releaseLink?.());

  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Bob Builder");
  const amount = page.getByTestId("pay-amount");
  await expect(amount).toHaveValue("");
  await sendFromDash(page);
  await amount.fill("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-contact")).toContainText("Bob Builder");
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.01");
});

for (const scenario of ["dashpay-registered", "funded"]) {
  test(`a name that is a saved address's label is offered with the suggestions, not called invalid (${scenario})`, async ({ page }) => {
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("sidebar-pay").click();
    const field = page.getByRole("combobox", { name: "Send to" });
    const amount = page.getByTestId("pay-amount");
    const before = await amount.boundingBox();
    await field.fill("Bob's shop");
    const saved = page.getByRole("group", { name: "Saved addresses" }).getByRole("option");
    await expect(saved).toHaveCount(1);
    await expect(saved).toContainText("Bob's shop");
    await expect(page.locator(".pay-recipient-feedback .field-error")).toHaveCount(0);
    await expect(page.getByTestId("pay-search-announce")).not.toHaveText("No one found");
    expect(await amount.boundingBox()).toEqual(before);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await saved.click();
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    await expect(page.getByTestId("pay-label")).toHaveValue("Bob's shop");
  });
}

test("an invalid address reports the existing inline error without moving the form", async ({ page }) => {
  const field = await pay(page);
  const amount = page.getByTestId("pay-amount");
  await expect(amount).toBeVisible();
  const before = await amount.boundingBox();
  await field.fill(ADDRESS.slice(0, -1) + "0");
  await expect(field).toHaveAccessibleDescription("The recipient address is not valid. Please recheck.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  expect(await amount.boundingBox()).toEqual(before);
});

const BOB_LINK = `dashpay://user?id=${IDENTITY.bob}&username=bob`;

test("a wallet without an identity can join DashPay from a username or user link", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-no-identity", "light"));
  await page.getByTestId("sidebar-pay").click();
  const field = page.getByTestId("pay-address");
  const join = page.getByTestId("pay-scan").getByRole("button", { name: "Join DashPay" });
  for (const value of ["mallory", "@mallory", BOB_LINK]) {
    await field.fill(value);
    await expect(field).toHaveAccessibleDescription(/This wallet hasn't joined DashPay\. Join to pay by username\./);
    await expect(join).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  }
  await join.click();
  await expect(page.getByTestId("page-joinDashPay")).toBeVisible();
});

for (const [scenario, message] of [
  ["dashpay-starting", "Your DashPay account isn't available. Try again once DashPay has synced."],
  ["dashpay-waiting-for-sync", "You can join DashPay once the wallet has synced."],
  ["dashpay-watch-only", "A watch-only wallet cannot pay contacts."],
]) {
  test(`a user link gives the reason joining is unavailable (${scenario})`, async ({ page }) => {
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("sidebar-pay").click();
    const field = page.getByTestId("pay-address");
    await field.fill(BOB_LINK);
    await expect(field).toHaveAccessibleDescription(message);
    await expect(page.getByTestId("pay-contact-join")).toHaveCount(0);
  });
}

test("a DashPay user link resolves to the verified contact identity", async ({ page }) => {
  const field = await pay(page);
  const identity = await page.evaluate(() =>
    window.__dwFixture!.world.dashpay.contacts.find((c) => c.summary.username === "bob")!.summary.contact,
  );
  await field.fill(`dashpay://user?id=${identity}&username=bob`);
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Bob Builder");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-contact")).toContainText("@bob");
  const calls = await page.evaluate(() => window.__dwFixture!.calls);
  expect(calls).toContain("dashpay_verify_scanned");
  expect(calls).toContain("draft_set_contact_recipient");
  expect(calls).not.toContain("draft_set_recipients");
});

test("an address resolving preserves the amount typed before or during resolution", async ({ page }) => {
  const field = await pay(page);
  const amount = page.getByTestId("pay-amount");
  const review = page.getByTestId("pay-continue");

  await sendFromDash(page);
  await amount.click();
  await page.keyboard.type("0.03700001");
  await expect(amount).toHaveValue("0.03700001");
  await field.click();
  await page.keyboard.type(ADDRESS);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(amount).toHaveValue("0.03700001");
  await review.click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.03700001");
  await page.getByTestId("pay-confirm-cancel").click();

  const next = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
  const classifications = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "classify_address").length);
  const before = await classifications();
  await page.evaluate(() => {
    (window as Window & { releaseRecipient?: () => void }).releaseRecipient = window.__dwFixture!.hold("classify_address");
  });
  await page.getByTestId("pay-recipient-clear").click();
  await expect(field).toBeFocused();
  await page.keyboard.type(next);
  await expect.poll(classifications).toBeGreaterThan(before);
  await expect(field).toHaveValue(next);
  await expect(review).toBeDisabled();
  await amount.click();
  await amount.selectText();
  await page.keyboard.type("0.04100001");
  await expect(amount).toHaveValue("0.04100001");
  await page.evaluate(() => (window as Window & { releaseRecipient?: () => void }).releaseRecipient?.());
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(amount).toHaveValue("0.04100001");
  await review.click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(next);
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.04100001");
});

test("a payment link with an amount preserves a typed amount, and picking a contact resets a payment-link amount", async ({ page }) => {
  const field = await pay(page);
  const amount = page.getByTestId("pay-amount");
  const review = page.getByTestId("pay-continue");

  // Type an amount first, then paste a payment URI that carries its own amount.
  await amount.fill("0.03700001");
  await field.fill(`dash:${ADDRESS}?amount=0.25&label=Rent`);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-label")).toHaveValue("Rent");
  await expect(amount).toHaveValue("0.03700001");
  await review.click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.03700001");
  await page.getByTestId("pay-confirm-cancel").click();

  // Clear amount and recipient, paste a URI while holding route_link, then type an amount before it resolves.
  const next = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
  await amount.fill("");
  await page.getByTestId("pay-recipient-clear").click();
  const routeCalls = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "route_link").length);
  const beforeRoute = await routeCalls();
  await page.evaluate(() => {
    (window as Window & { releaseLink?: () => void }).releaseLink = window.__dwFixture!.hold("route_link");
  });
  await field.fill(`dash:${next}?amount=0.5`);
  await expect.poll(routeCalls).toBeGreaterThan(beforeRoute);
  await amount.fill("0.04100001");
  await page.evaluate(() => (window as Window & { releaseLink?: () => void }).releaseLink?.());
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(amount).toHaveValue("0.04100001");

  // Clear amount and recipient, let a URI fill the untouched amount, then pick a contact: the link amount resets.
  await amount.fill("");
  await page.getByTestId("pay-recipient-clear").click();
  await field.fill(`dash:${ADDRESS}?amount=0.25&label=Rent`);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(amount).toHaveValue("0.25");
  await page.getByTestId("pay-contacts").click();
  await page.getByRole("option", { name: /Bob Builder/ }).first().click();
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Bob Builder");
  await expect(amount).toHaveValue("");
});

test("an old send finishing after leaving Pay does not clear a contact picked in a new Pay", async ({ page }) => {
  const field = await pay(page);
  await field.fill(ADDRESS);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.02");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);

  const rowsBefore = await page.evaluate(() => window.__dwFixture!.world.wallets[0].rows.length);
  await page.evaluate(() => {
    (window as Window & { releaseBroadcast?: () => void }).releaseBroadcast = window.__dwFixture!.hold("draft_broadcast");
  });
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);

  // Leave Pay, then open a new Pay for a contact and open Review while the first send is still in flight.
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: "Bob Builder" }) }).click();
  await page.getByTestId("contact-pay").click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-contact")).toContainText("Bob Builder");

  // Let the first send finish; the newly picked contact and its confirmation payee must stay.
  await page.evaluate(() => (window as Window & { releaseBroadcast?: () => void }).releaseBroadcast?.());
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.wallets[0].rows.length)).toBeGreaterThan(rowsBefore);
  await expect(page.getByTestId("pay-confirm-contact")).toContainText("Bob Builder");
  await page.getByTestId("pay-confirm-cancel").click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Bob Builder");
});

test("Contacts browse shows updating while contacts sync instead of No contacts yet", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-contacts-updating", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-contacts").click();
  await expect(page.getByTestId("pay-picker-updating")).toHaveText("Your contacts are being updated.");
  await expect(page.getByTestId("pay-picker-empty")).toHaveCount(0);
  await expect(page.getByTestId("pay-recipient-popover")).not.toContainText("No contacts yet");
});

test("a late DashPay user link cannot replace a recipient entered while it was resolving", async ({ page }) => {
  const field = await pay(page);
  const identity = await page.evaluate(() =>
    window.__dwFixture!.world.dashpay.contacts.find((c) => c.summary.username === "bob")!.summary.contact,
  );
  await page.evaluate(() => {
    (window as Window & { releaseScan?: () => void }).releaseScan = window.__dwFixture!.hold("dashpay_verify_scanned");
  });
  await field.fill(`dashpay://user?id=${identity}&username=bob`);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("dashpay_verify_scanned"))).toBe(true);
  await field.fill(ADDRESS);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(field).toHaveValue(ADDRESS);
  await page.evaluate(() => (window as Window & { releaseScan?: () => void }).releaseScan?.());
  await expect(field).toHaveValue(ADDRESS);
  await expect(page.getByTestId("pay-payee-name")).toHaveCount(0);
});

test("a Core Max result is discarded when the recipient resolves to Platform, and kept when it resolves to Core", async ({ page }) => {
  const PLATFORM = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
  const field = await pay(page);
  const amount = page.getByTestId("pay-amount");
  await sendFromDash(page);

  // Case 1: Core Max in flight while Platform address resolves -> late Core Max is discarded.
  const classifyCalls = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "classify_address").length);
  const maxCalls = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "max_spendable").length);
  const c0 = await classifyCalls();
  const m0 = await maxCalls();
  await page.evaluate(() => {
    const w = window as Window & { releaseClassify?: () => void; releaseMax?: () => void };
    w.releaseClassify = window.__dwFixture!.hold("classify_address");
    w.releaseMax = window.__dwFixture!.hold("max_spendable");
  });
  await field.fill(PLATFORM);
  await expect.poll(classifyCalls).toBeGreaterThan(c0);
  await page.getByTestId("pay-max").click();
  await expect.poll(maxCalls).toBeGreaterThan(m0);
  await page.evaluate(() => (window as Window & { releaseClassify?: () => void }).releaseClassify?.());
  await expect(page.getByTestId("platform-send-intro")).toBeVisible();
  await page.evaluate(() => (window as Window & { releaseMax?: () => void }).releaseMax?.());
  await expect(amount).toHaveValue("");

  // Case 2: Core Max finishes before Platform resolution completes -> Platform resolution clears Core Max.
  const field2 = await pay(page);
  const amount2 = page.getByTestId("pay-amount");
  await sendFromDash(page);
  const c1 = await classifyCalls();
  await page.evaluate(() => {
    (window as Window & { releaseClassify?: () => void }).releaseClassify = window.__dwFixture!.hold("classify_address");
  });
  await field2.fill(PLATFORM);
  await expect.poll(classifyCalls).toBeGreaterThan(c1);
  await page.getByTestId("pay-max").click();
  await expect(amount2).not.toHaveValue("");
  await page.evaluate(() => (window as Window & { releaseClassify?: () => void }).releaseClassify?.());
  await expect(page.getByTestId("platform-send-intro")).toBeVisible();
  await expect(amount2).toHaveValue("");

  // Case 3: Core Max in flight while Core address resolves -> Core Max is accepted.
  await page.getByTestId("pay-recipient-clear").click();
  const c2 = await classifyCalls();
  const m2 = await maxCalls();
  await page.evaluate(() => {
    const w = window as Window & { releaseClassify?: () => void; releaseMax?: () => void };
    w.releaseClassify = window.__dwFixture!.hold("classify_address");
    w.releaseMax = window.__dwFixture!.hold("max_spendable");
  });
  await field2.fill(ADDRESS);
  await expect.poll(classifyCalls).toBeGreaterThan(c2);
  await page.getByTestId("pay-max").click();
  await expect.poll(maxCalls).toBeGreaterThan(m2);
  await page.evaluate(() => (window as Window & { releaseClassify?: () => void }).releaseClassify?.());
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await page.evaluate(() => (window as Window & { releaseMax?: () => void }).releaseMax?.());
  await expect(amount2).not.toHaveValue("");
});

test("link-derived amount, label and message clear when the recipient changes, while typed ones stay", async ({ page }) => {
  const field = await pay(page);
  const next = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
  await field.fill(`dash:${ADDRESS}?amount=0.25&label=Rent&message=June`);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
  await expect(page.getByTestId("pay-label")).toHaveValue("Rent");
  await expect(page.getByTestId("pay-message")).toHaveValue("June");

  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-message").fill("Personal");
  await field.fill(next);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-label")).toHaveValue("");
  await expect(page.getByTestId("pay-message")).toHaveValue("Personal");
});

test("Change on a resolved non-contact user link clears Pay to instead of reopening the card", async ({ page }) => {
  const field = await pay(page);
  const identity = await page.evaluate(() =>
    window.__dwFixture!.world.dashpay.directory.find((u) => u.username === "marta")!.identity,
  );
  await field.fill(`dashpay://user?id=${identity}&username=marta`);
  await expect(page.getByTestId("pay-found-name")).toHaveText("Marta");
  await page.getByTestId("pay-found-back").click();
  await expect(page.getByTestId("pay-found")).toHaveCount(0);
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
});

test("Escape closes an empty Contacts popup even when a contact is already picked", async ({ page }) => {
  await pay(page);
  await page.getByTestId("pay-contacts").click();
  await page.getByRole("option", { name: /Bob Builder/ }).first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");

  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.dashpay.contacts = [];
    f.world.dashpay.contactsUpdating = "noSnapshot";
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
  });
  const contactsButton = page.getByTestId("pay-contacts");
  await contactsButton.click();
  await expect(page.getByTestId("pay-picker-updating")).toBeVisible();
  await expect(page.getByRole("listbox")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("pay-recipient-popover")).toHaveCount(0);
  await expect(contactsButton).toBeFocused();
});

test("a 25+ character contact alias matches local contacts instead of failing as an invalid address", async ({ page }) => {
  const alias = "AlexandertheGreatOfMacedon";
  const field = await pay(page);
  await page.evaluate((nextAlias) => {
    const f = window.__dwFixture!;
    const bob = f.world.dashpay.contacts.find((c) => c.summary.username === "bob")!;
    bob.summary = { ...bob.summary, alias: nextAlias };
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
  }, alias);
  await field.fill(alias);
  await expect(page.getByRole("option").first()).toContainText(alias);
  await page.getByRole("option").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText(alias);
});

test("AT-SPI Pay contacts walk finds a marker while waitingForSync", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-waiting-for-sync", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-contacts").click();
  await expect(page.getByTestId("pay-contact-none")).toBeVisible();
  const marker = await page.evaluate(
    ([script, selector]) => (new Function(script) as (sel: string) => unknown)(selector),
    [MARKER_SCRIPT, '[data-testid="pay-contact-none"]'] as const,
  );
  expect(marker).toEqual(["PARAGRAPH", "You can join DashPay once the wallet has synced."]);
});

for (const theme of ["light", "dark"] as const) {
  test(`a click in the empty Send to field lists contacts and wallets, and a pick collapses to the recipient (${theme})`, async ({ page }, info) => {
    await page.goto(fixtureUrl("dashpay-two-wallets", theme));
    await page.getByTestId("sidebar-pay").click();
    const field = page.getByRole("combobox", { name: "Send to" });
    const list = page.getByTestId("pay-recipient-popover");
    const amount = page.getByTestId("pay-amount");
    const before = await amount.boundingBox();
    await field.focus();
    await expect(list).toHaveCount(0);

    await field.click();
    await expect(list).toBeVisible();
    await expect(field).toBeFocused();
    expect(await amount.boundingBox()).toEqual(before);
    const groups = list.getByRole("group");
    expect(await groups.evaluateAll((els) => els.map((e) => e.getAttribute("aria-label")))).toEqual(["Recent contacts", "My wallets", "My contacts", "Contact requests"]);
    await expect(list).not.toContainText("Address book");
    // A contact is listed once.
    const contacts = await list.locator("[data-contact]").evaluateAll((els) => els.map((e) => e.getAttribute("data-contact")));
    expect(new Set(contacts).size).toBe(contacts.length);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.screenshot({ path: artifactPath(info, `send-to-open-${theme}.png`) });

    await page.keyboard.press("Escape");
    await expect(list).toHaveCount(0);
    await expect(field).toBeFocused();
    await field.press("ArrowDown");
    await expect(list).toBeVisible();
    await field.fill("Bob");
    await expect(list.getByRole("option").first()).toContainText("Bob Builder");
    await field.fill("");
    await field.click();
    await list.getByTestId("pay-wallet-row").first().click();
    await expect(list).toHaveCount(0);
    await expect(page.getByTestId("pay-wallet-payee")).toBeVisible();
    await expect(amount).toBeFocused();
    expect(await amount.boundingBox()).toEqual(before);
    await page.screenshot({ path: artifactPath(info, `send-to-picked-${theme}.png`) });
  });
}

test("a click in Send to opens nothing when there is no one to list", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByRole("combobox", { name: "Send to" }).click();
  await page.waitForTimeout(500);
  await expect(page.getByTestId("pay-recipient-popover")).toHaveCount(0);
});

test("Send to's list opened while DashPay starts keeps to the wallets when the contacts come", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-two-wallets", "light"));
  await page.getByTestId("toolbar").waitFor();
  const setStarting = (on: boolean) => page.evaluate((starting) => {
    const f = window.__dwFixture!;
    const dp = f.world.dashpay as typeof f.world.dashpay & { was?: typeof f.world.dashpay.status };
    dp.was ??= dp.status;
    dp.status = starting ? { kind: "startupIncomplete", startup: "starting" } : dp.was;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
  }, on);
  await setStarting(true);
  await page.getByTestId("sidebar-pay").click();
  await page.getByRole("combobox", { name: "Send to" }).click();
  const list = page.getByTestId("pay-recipient-popover");
  await expect(list.getByRole("group")).toHaveCount(1);
  const row = list.getByTestId("pay-wallet-row");
  const at = await row.boundingBox();
  await setStarting(false);
  await expect(page.getByTestId("sidebar-contacts")).toBeVisible();
  await page.waitForTimeout(500);
  await expect(list.getByRole("group")).toHaveCount(1);
  expect(await row.boundingBox()).toEqual(at);
});
