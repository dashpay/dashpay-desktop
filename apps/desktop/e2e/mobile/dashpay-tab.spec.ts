import { expect, test, type Page } from "./base";
import { authorize, trackPageErrors } from "../helpers";
import { IDENTITY } from "../../src/fixture/dashpay";
import { fromMore, horizontalOverflow, openPhone, settle, tab } from "./phone";

// The DashPay tab on a phone, as a reviewer meets it: a contact's page led by who they are, its
// payments by day with their value, the user's own profile over the contacts, notifications that
// name each person once, a join price that says what it buys, a picture from a link, and the OS
// notification "Let me know when it's done" promises, where the phone has one.

/** Mainnet with a USD price: the screens show fiat. */
const PRICED = "&mainnetLook=1";

const notified = (page: Page) => page.evaluate(() => (window as { __dwNotified?: unknown[] }).__dwNotified);

async function noOverflow(page: Page) {
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
}

async function openContact(page: Page, name: string, scenario = "dashpay-registered", extra = "") {
  await openPhone(page, scenario, "light", extra);
  await tab(page, "contacts");
  await page.getByTestId("contact-row").filter({ hasText: name }).first().tap();
  await expect(page.locator(".pushed-pane")).toBeVisible();
}

/** Through Join's name step (a phone picks where it is paid from) to the cost of `label`, declining
 * an instant name for a contested one. */
async function toFee(page: Page, label: string) {
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill(label);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").tap();
  const decline = page.getByTestId("instant-offer-decline");
  await expect(decline.or(page.getByTestId("registration-cost-details"))).toBeVisible();
  if (await decline.isVisible()) await decline.tap();
  await expect(page.getByTestId("registration-cost-details")).toBeVisible();
}

/** The fee screen's Pay with row, moved from Shielded, which pays by default, to the Dash wallet. */
async function payFromDashWallet(page: Page) {
  const source = page.getByTestId("registration-source");
  await expect(source).toContainText("Shielded");
  await source.tap();
  await page.getByTestId("registration-source-sheet").getByTestId("pay-with-core").tap();
  await expect(source).toContainText("Dash");
}

/** The cost card's Details, open: the parts under its one line. */
async function costDetails(page: Page) {
  await page.getByTestId("registration-cost-details").tap();
  const sheet = page.getByTestId("registration-cost-details-sheet");
  await expect(sheet).toBeVisible();
  return sheet;
}

test.describe("a contact's page", () => {
  test("a request: avatar, name and @username once, Accept and Ignore, the request's time once under Details", async ({ page }) => {
    const errors = trackPageErrors(page);
    await openContact(page, "heidi");
    await expect(page.getByTestId("compact-title")).toHaveText("");
    await expect(page.locator("#contact-detail-name")).toHaveText("@heidi");
    await expect(page.getByTestId("contact-detail").locator(".contact-row-username")).toHaveCount(0);
    await expect(page.getByTestId("contact-detail-relation")).toBeHidden();
    await expect(page.getByTestId("contact-detail").getByText("Request received", { exact: true }).filter({ visible: true })).toHaveCount(0);
    await expect(page.getByTestId("contact-accept-pay")).toHaveCount(0);
    const accept = (await page.getByTestId("contact-accept").boundingBox())!;
    const ignore = (await page.getByTestId("contact-ignore").boundingBox())!;
    expect(Math.abs(accept.y - ignore.y)).toBeLessThan(2);
    await noOverflow(page);
    await page.getByTestId("contact-detail-more").tap();
    await expect(page.getByTestId("contact-detail-more-sheet").getByText("Request received", { exact: true }).filter({ visible: true })).toHaveCount(1);
    expect(errors).toEqual([]);
  });

  test("the DashPay ID is not on the page; Details opens it in a sheet, its copy button centred on its line", async ({ page }) => {
    await openContact(page, "Bob Builder");
    await expect(page.getByTestId("contact-detail-identity")).toHaveCount(0);
    await expect(page.getByTestId("contact-detail")).not.toContainText("DashPay ID");
    await page.getByTestId("contact-detail-more").tap();
    const sheet = page.getByTestId("contact-detail-more-sheet");
    await expect(sheet).toBeVisible();
    await settle(page);
    const id = sheet.getByTestId("contact-detail-identity");
    await expect(id.locator(".address-line")).toHaveText(IDENTITY.bob);
    expect(await id.locator(".address-line").evaluate((el) => el.getClientRects().length)).toBe(1);
    // Both in one read: the contact's activity above may still be loading and move the line.
    const [text, button] = await id.evaluate((el) =>
      [el.querySelector(".copy-value > :first-child")!, el.querySelector('button[aria-label="Copy DashPay ID"]')!].map((e) => {
        const r = e.getBoundingClientRect();
        return { y: r.y, height: r.height };
      }),
    );
    expect(Math.abs(text.y + text.height / 2 - (button.y + button.height / 2))).toBeLessThan(3);
  });

  test("a contact: Pay leads, and its payments are grouped by day, each with its time on one line and its value", async ({ page }) => {
    await openContact(page, "Bob Builder", "dashpay-registered", PRICED);
    await expect(page.getByTestId("contact-pay")).toHaveText("Pay");
    await expect(page.getByTestId("contact-detail-channel")).toBeHidden();
    const days = page.locator('[data-testid^="contact-activity-day-"]');
    await expect(days.nth(1)).toBeVisible();
    const row = page.getByTestId("contact-activity-row").first();
    const sub = row.locator(".tx-row-subtitle");
    await expect(sub).toHaveText(/^\d{1,2}:\d\d\s?(AM|PM)$/);
    expect(await sub.evaluate((el) => el.getClientRects().length)).toBe(1);
    await expect(row.getByTestId("contact-activity-fiat")).toHaveText(/^(< )?\$\d/);
    await noOverflow(page);
  });
});

test.describe("Contacts", () => {
  test("a search that finds no one else on DashPay says nothing of it, and × clears the field", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    const field = page.getByTestId("contacts-search").locator("input");
    // "gr" finds Grace among the requests and no one else on the network.
    await field.fill("gr");
    await expect(page.getByTestId("contacts-group-requests")).toBeVisible();
    // The network search runs after a pause; once it is back it shows nothing.
    await page.waitForTimeout(800);
    await expect(page.getByTestId("contacts-network")).toHaveCount(0);
    const clear = page.getByTestId("contacts-search-clear");
    const box = (await clear.boundingBox())!;
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
    await clear.tap();
    await expect(field).toHaveValue("");
    await expect(clear).toHaveCount(0);
  });
});

test("Notifications name a waiting request once, under Contact requests", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await page.getByTestId("compact-bell").tap();
  await expect(page.getByTestId("notifications-requests").getByText("@heidi", { exact: true })).toBeVisible();
  await expect(page.getByTestId("bell-event").filter({ hasText: "@heidi sent you a contact request" })).toHaveCount(0);
  await expect(page.getByTestId("bell-event").filter({ hasText: "Grace Hopper sent you a contact request" })).toHaveCount(0);
  await expect(page.getByTestId("bell-event").filter({ hasText: "Bob Builder sent you a payment" })).toHaveCount(1);
  await noOverflow(page);
});

test.describe("the join price from the Dash wallet", () => {
  test("an ordinary name: the total with its value, and under Details its price and the network fee; no vote, no I accept", async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page, "dashpay-no-identity", "light", PRICED);
    await toFee(page, "satoshi42");
    await payFromDashWallet(page);
    await expect(page.getByTestId("registration-confirm")).toContainText("@satoshi42");
    await expect(page.getByTestId("registration-offer")).not.toContainText("Friends find you");
    await expect(page.getByTestId("registration-offer-includes")).toHaveCount(0);
    await expect(page.getByTestId("registration-fee")).toHaveText("0.0300226 DASH");
    await expect(page.getByTestId("registration-fee-fiat")).toHaveText(/^\$\d+\.\d\d$/);
    const details = await costDetails(page);
    await expect(details.getByTestId("registration-name-fee")).toHaveText("0.03 DASH");
    await expect(details.getByTestId("registration-name-fee-fiat")).toHaveText(/^\$\d+\.\d\d$/);
    await expect(details.getByTestId("registration-network-fee")).toContainText("0.0000226 DASH");
    await expect(details).toContainText("A username can't be changed once it's registered.");
    await details.locator(".sheet-close").tap();
    await expect(details).toHaveCount(0);
    await expect(page.getByTestId("registration-confirm-contested")).toHaveCount(0);
    await expect(page.getByTestId("registration-accept")).toHaveCount(0);
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await noOverflow(page);
    expect(errors).toEqual([]);
  });

  test("a contested name: its higher price and the vote in one sentence; Pay is the acceptance", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity", "light", PRICED);
    await toFee(page, "satoshi-fan");
    await payFromDashWallet(page);
    await expect(page.getByTestId("registration-fee")).toHaveText(/^0\.(1|2)\d* DASH$/);
    await expect((await costDetails(page)).getByTestId("registration-name-fee")).toHaveText(/^0\.(1|2)\d* DASH$/);
    await page.getByTestId("registration-cost-details-sheet").locator(".sheet-close").tap();
    await expect(page.getByTestId("registration-confirm-contested")).toHaveText(
      "Goes to a vote for 2 weeks. If someone else gets it or it's blocked, the payment isn't returned.",
    );
    await expect(page.getByTestId("registration-accept")).toHaveCount(0);
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
  });
});

test("a voted name paid from Shielded, the default: its line says the vote and the price, and the fee's arrival moves nothing", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity", "light", PRICED);
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("satoshi-fan");
  await expect(page.getByTestId("registration-availability")).toHaveText("Needs a vote (2 weeks). Fee: about 0.25 DASH.");
  await noOverflow(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("registration_quote"));
  await page.getByTestId("registration-next").tap();
  await page.getByTestId("instant-offer-decline").tap();
  const vote = page.getByTestId("registration-confirm-contested");
  const boxes = () =>
    page.getByTestId("registration-confirm").evaluate((el) =>
      [...el.querySelectorAll(".registration-chosen, .registration-offer, .registration-offer-label, .registration-vote, .fold-row, .registration-actions .dash-button")].map((e) => {
        const r = e.getBoundingClientRect();
        return [e.className, Math.round(r.top), Math.round(r.bottom)].join(" ");
      }),
    );
  await expect(page.getByTestId("registration-offer")).toContainText("Working out the fee…");
  await expect(vote).toBeInViewport({ ratio: 1 });
  await settle(page);
  const waiting = await boxes();
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("registration-fee")).toBeVisible();
  await settle(page);
  expect(await boxes()).toEqual(waiting);
  await expect(vote).toBeInViewport({ ratio: 1 });
});

test.describe("Let me know when it's done", () => {
  async function register(page: Page) {
    await toFee(page, "satoshi42");
    await authorize(page, page.getByTestId("registration-pay"));
    await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "progress");
  }

  test("a phone with no notifications offers no button that only leaves; Home, by its tab, shows the progress", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity");
    await register(page);
    await expect(page.getByTestId("registration-screen").getByRole("button")).toHaveCount(0);
    await tab(page, "home");
    await expect(page.getByTestId("hero")).toBeVisible();
  });

  test("a phone whose notifications are not allowed yet offers nothing and asks nothing", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity", "light", "&notifications=1");
    await register(page);
    await expect(page.getByTestId("registration-screen").getByRole("button")).toHaveCount(0);
    await tab(page, "home");
    await expect(page.getByTestId("hero")).toBeVisible();
    expect(await page.evaluate(() => (window as { __dwNotifyAsked?: number }).__dwNotifyAsked)).toBe(0);
  });

  test("allowed at Receive, the registration then offers to let you know", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity", "light", "&notifications=1");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-receive").tap();
    await page.getByTestId("receive-qr").waitFor();
    await expect.poll(() => page.evaluate(() => (window as { __dwNotifyAsked?: number }).__dwNotifyAsked)).toBe(1);
    await page.getByTestId("compact-back").tap();
    await register(page);
    await expect(page.getByTestId("registration-screen").getByRole("button", { name: "Let me know when it's done" })).toBeVisible();
  });

  test("a phone with notifications allowed posts one when the username is ready", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity", "light", "&notifications=granted");
    await register(page);
    await page.getByTestId("registration-screen").getByRole("button", { name: "Let me know when it's done" }).tap();
    await expect(page.getByTestId("hero")).toBeVisible();
    expect(await notified(page)).toEqual([]);
    await page.evaluate(() => {
      const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
      while (window.__dwFixture!.advanceRegistration(d));
    });
    await expect.poll(() => notified(page)).toEqual([
      { title: "Your username is ready", body: "@satoshi42 is yours. Friends can now find you and pay you by name." },
    ]);
  });
});

test("a contact request that arrives is an OS notification naming the person", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&notifications=granted");
  await page.getByTestId("hero").waitFor();
  await page.evaluate(
    ({ ivan, alice }) => {
      const f = window.__dwFixture!;
      const c = f.world.dashpay.contacts.find((x) => x.summary.contact === ivan)!;
      c.summary.relation = "pendingIncoming";
      f.emit({
        kind: "dashPayNews",
        network: f.world.launch.network.dirName,
        walletId: f.world.wallets[0].summary.walletId,
        identity: alice,
        events: [{ id: 9001, kind: "requestReceived", contact: ivan, reference: null, at: 1, readAt: null }],
        more: 0,
      });
    },
    { ivan: IDENTITY.ivan, alice: IDENTITY.alice },
  );
  await expect.poll(() => notified(page)).toEqual([
    { title: "New contact request", body: "Ivan (@ivan) wants to add you as a contact." },
  ]);
});

test.describe("My profile", () => {
  test("Edit profile offers a picture from a link or Gravatar, never a disabled file button or an apology", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await page.getByTestId("profile-edit").tap();
    await expect(page.getByTestId("edit-profile-sheet")).toBeVisible();
    await expect(page.getByTestId("edit-profile-file-hint")).toBeHidden();
    // The picture is the button: its sources open in a sheet.
    await page.getByTestId("edit-profile-change").tap();
    await expect(page.getByTestId("edit-profile-change-sheet")).toBeVisible();
    await expect(page.getByTestId("edit-profile-file")).toHaveCount(0);
    await expect(page.getByTestId("edit-profile-url")).toHaveText("Paste image link");
    await expect(page.getByTestId("edit-profile-gravatar")).toHaveText("Use Gravatar");
    await page.getByTestId("edit-profile-url").tap();
    await expect(page.getByTestId("edit-profile-url-field")).toHaveAttribute("type", "url");
    await expect(page.getByTestId("edit-profile-url-field")).toHaveAttribute("enterkeyhint", "go");
    await noOverflow(page);
  });

  test("Tokens with none listed is one row with Add token, and no paragraph about what Platform cannot list", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await page.getByTestId("profile-tokens-row").tap();
    const tokens = page.getByTestId("profile-tokens-row-sheet").getByTestId("profile-tokens");
    await expect(tokens).toHaveAttribute("data-state", "empty");
    await expect(page.getByTestId("tokens-why")).toHaveCount(0);
    await expect(page.getByTestId("tokens-add")).toBeVisible();
    expect((await tokens.boundingBox())!.height).toBeLessThan(120);
  });
});

test.describe("panel fixes (wave 7)", () => {
  test("Add a contact lists every username the network returns, all on the page, and Show more asks for the next ones", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    const base = IDENTITY.mallory.slice(0, -2);
    const alphabet = "abcdefghijkmnopqrstuvwxyz";
    await page.evaluate(
      ({ base, alphabet }) => {
        for (let i = 0; i < 15; i++)
          window.__dwFixture!.world.dashpay!.directory.push({ identity: `${base}${alphabet[i]}${alphabet[i + 1]}`, username: `zed-${String(i).padStart(2, "0")}`, displayName: null, avatarUrl: null, relation: "stranger", unverified: false });
      },
      { base, alphabet },
    );
    await tab(page, "contacts");
    await page.getByTestId("contacts-add").tap();
    await page.getByTestId("add-contact-search").locator("input").fill("zed");
    const hits = page.getByTestId("add-contact-hit");
    await expect(hits).toHaveCount(12);
    // No box of its own that scrolls inside: the page holds every row.
    const list = page.getByRole("list", { name: "Usernames" });
    const clipped = await list.evaluate((ul) => {
      const boxes: string[] = [];
      for (let e: HTMLElement | null = ul.parentElement; e && !e.matches("main, .pushed-pane"); e = e.parentElement)
        if (e.scrollHeight > e.clientHeight + 1 && getComputedStyle(e).overflowY !== "visible") boxes.push(e.className);
      return boxes;
    });
    expect(clipped).toEqual([]);
    await hits.last().scrollIntoViewIfNeeded();
    await expect(hits.last()).toBeInViewport();
    await expect(hits.first()).toHaveText(/zed-00/);
    await page.getByTestId("add-contact-more").tap();
    await expect(hits).toHaveCount(15);
    await expect(page.getByTestId("add-contact-more")).toHaveCount(0);
    await noOverflow(page);
  });

  for (const scale of ["1", "1.3"])
    test(`a contact payment's direction badge stays on its avatar, clear of the title and the time (text ${scale})`, async ({ page }) => {
      await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`);
      const rows = page.locator(".tx-row:has(.tx-row-direction)");
      await expect(rows.first()).toBeVisible();
      const gaps = await rows.evaluateAll((els) =>
        els.map((row) => {
          const badge = row.querySelector(".tx-row-direction")!.getBoundingClientRect();
          const text = row.querySelector(".tx-row-text")!.getBoundingClientRect();
          const avatar = row.querySelector(".contact-avatar")!.getBoundingClientRect();
          return { clear: text.left - badge.right, onAvatar: badge.left >= avatar.left && badge.right <= avatar.right + 2 && badge.bottom <= avatar.bottom + 2 };
        }),
      );
      expect(gaps.length).toBeGreaterThan(0);
      for (const g of gaps) {
        expect(g.clear).toBeGreaterThanOrEqual(0);
        expect(g.onAvatar).toBe(true);
      }
    });

  test("a contact's page: the event leads and the time is the secondary line, as on Home", async ({ page }) => {
    await openContact(page, "Bob Builder");
    const row = page.getByTestId("contact-activity-row").first();
    const style = (sel: string) => row.locator(sel).evaluate((e) => { const c = getComputedStyle(e); return { size: parseFloat(c.fontSize), weight: Number(c.fontWeight), color: c.color }; });
    const [title, time] = [await style(".tx-row-title"), await style(".tx-row-time")];
    expect(title.size).toBeGreaterThanOrEqual(time.size);
    expect(title.weight).toBeGreaterThan(time.weight);
    expect(time.color).not.toBe(title.color);
  });

  test("a note on a contact payment never takes the contact's place: the contact stays the title, the note sits under it with the time", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    const row = page.locator("button.tx-row:has(.tx-row-direction)").first();
    const title = (await row.locator(".tx-row-title").innerText()).trim();
    const txid = await row.getAttribute("data-txid");
    await row.tap();
    await page.getByTestId("tx-label-input").fill("Lunch test");
    await page.getByTestId("tx-label-input").blur();
    await page.getByTestId("tx-label-input").press("Escape");
    await expect(page.getByTestId("tx-detail")).toHaveCount(0);
    const same = page.locator(`button.tx-row[data-txid="${txid}"]`).first();
    await expect(same.locator(".tx-row-title")).toHaveText(title);
    await expect(same.locator(".tx-row-note")).toHaveText("Lunch test");
    await expect(same.locator(".tx-row-time")).toBeVisible();
  });
});
