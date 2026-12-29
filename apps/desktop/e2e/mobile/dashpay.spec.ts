import { expect, test, type Page } from "./base";
import { authorize, trackPageErrors } from "../helpers";
import { IDENTITY } from "../../src/fixture/dashpay";
import { WORK_IDENTITY } from "../../src/fixture/identities";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { expectInViewport, fromMore, horizontalOverflow, openPhone, settle, tab } from "./phone";

// DashPay on a phone: a contact and Add contact as pages of their own over the list, requests
// answered from their row, Join DashPay's pitch, wizard and progress, the identity card and the
// notifications. Every screen fits the phone's width.

async function noOverflow(page: Page) {
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
}

/** The point is inside the viewport, above the tab bar. */
async function inThumbReach(page: Page, testId: string) {
  const box = (await page.getByTestId(testId).boundingBox())!;
  const bar = (await page.getByTestId("tab-bar").boundingBox())!;
  expect(box.y + box.height).toBeLessThanOrEqual(bar.y + 0.5);
  expect(box.height).toBeGreaterThanOrEqual(44);
}

test("a contact opens as a page over the list; back, and the system's back, return to it", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await expect(page.getByTestId("contacts-pane")).toHaveCount(0);
  await noOverflow(page);
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await expect(page.locator(".pushed-pane")).toBeVisible();
  // The page names the person once, in its header; the top bar keeps back and the page's ⋯.
  await expect(page.getByTestId("compact-title")).toHaveText("");
  await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
  await expect(page.getByTestId("contact-pay")).toBeVisible();
  await expect(page.getByTestId("contact-activity-row").first()).toBeVisible();
  await noOverflow(page);
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(".pushed-pane")).toHaveCount(0);
  await expect(page.getByTestId("compact-profile")).toBeVisible();
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await expect(page.locator(".pushed-pane")).toBeVisible();
  await page.goBack();
  await expect(page.locator(".pushed-pane")).toHaveCount(0);
  await expect(page.getByTestId("page-contacts")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Pay on a contact's page opens Send to that contact", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.getByTestId("contact-pay").tap();
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await expect(page.locator(".pushed-pane")).toHaveCount(0);
});

test("Add contact is a page: the search field, then Scan and My QR side by side; back closes it", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.getByTestId("contacts-add").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Add a new contact");
  await expect(page.getByTestId("add-contact-close")).toBeHidden();
  await expect(page.getByTestId("add-contact-tabs")).toHaveCount(0);
  const field = page.getByTestId("add-contact-search").locator("input");
  // Nothing in the page stops typing: no readonly, no inputmode none, nothing swallowing keys.
  await expect(field).not.toHaveAttribute("readonly", /.*/);
  await field.tap();
  await page.keyboard.type("mal");
  await expect(field).toHaveValue("mal");
  const [scan, code] = await Promise.all(["add-contact-camera", "add-contact-my-code"].map((id) => page.getByTestId(id).boundingBox()));
  expect(Math.abs(scan!.y - code!.y)).toBeLessThan(1);
  expect(Math.abs(scan!.width - code!.width)).toBeLessThan(1);
  expect(scan!.height).toBeGreaterThanOrEqual(44);
  await page.getByTestId("add-contact-my-code").tap();
  await expect(page.getByTestId("add-contact-my-code-sheet").getByTestId("add-contact-qr")).toBeVisible();
  await page.getByTestId("add-contact-my-code-sheet").getByRole("button", { name: "Close" }).tap();
  await noOverflow(page);
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("add-contact")).toHaveCount(0);
});

test("Add contact on a phone takes a pasted DashPay code or QR image in its search field; the code never stays in the field", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.getByTestId("contacts-add").tap();
  const field = page.getByTestId("add-contact-search").locator("input");
  const paste = (data: { text: string } | { image: string }) =>
    field.evaluate((el, d) => {
      const dt = new DataTransfer();
      if ("text" in d) dt.setData("text/plain", d.text);
      else dt.items.add(new File([`fixture-qr:\n${d.image}`], "pasted.png", { type: "image/png" }));
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    }, data);
  await paste({ text: `dashpay://user?id=${IDENTITY.mallory}&username=mallory` });
  await expect(page.getByTestId("add-contact-name")).toHaveText("Mallory");
  await expect(page.getByTestId("add-contact-source")).toHaveText("From a link");
  await expect(field).toHaveValue("");
  await paste({ image: `dashpay://user?id=${IDENTITY.marta}&username=marta` });
  await expect(page.getByTestId("add-contact-name")).toHaveText("Marta");
  await expect(page.getByTestId("add-contact-source")).toHaveText("From a QR code");
  // A contact code carries a key: it is verified and never left in the field.
  const now = Math.floor(FIXTURE_NOW.getTime() / 1000);
  await paste({ text: `dash:?du=mallory&dapk=${now + 1800}` });
  await expect(page.getByTestId("add-contact-name")).toHaveText("Mallory");
  await expect(field).toHaveValue("");
  // A link that can't be verified says so where the user looks, with nothing left in the field.
  await paste({ text: `dashpay://user?id=${"1".repeat(44)}&username=nobody` });
  await expect(page.getByTestId("add-contact-scan-error")).toBeVisible();
  await expect(field).toHaveValue("");
  // Typing the word is a search, not a code.
  await field.fill("dashpay");
  await expect(field).toHaveValue("dashpay");
  // A plain name is still a search.
  await field.fill("mal");
  await expect(page.getByTestId("add-contact-hit").first()).toBeVisible();
  await noOverflow(page);
});

test("a request is answered from its row with a tick and a cross that name the person", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  const requests = page.getByTestId("contacts-group-requests");
  const accept = requests.getByRole("button", { name: "Accept Grace Hopper" });
  const ignore = requests.getByRole("button", { name: "Ignore Grace Hopper" });
  for (const b of [accept, ignore]) {
    const box = (await b.boundingBox())!;
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
  }
  // The name keeps its line beside them.
  const name = requests.getByTestId("contact-row").filter({ hasText: "Grace Hopper" }).locator(".contact-row-name");
  expect(await name.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await authorize(page, accept);
  await expect(requests.getByText("Grace Hopper")).toHaveCount(0);
});

test("Join DashPay: three short rows, no fee line or voting, and Create pinned in reach; Shielded funds that are ready need no card", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-no-identity");
  await tab(page, "contacts");
  await expect(page.getByTestId("join-intro")).toBeVisible();
  await expect(page.locator(".join-feature-title")).toHaveText(["Pay by username", "Add friends and family", "Add a photo and name"]);
  await expect(page.getByTestId("join-cost")).toHaveCount(0);
  await expect(page.getByTestId("page-joinDashPay")).not.toContainText(/vot|cost/i);
  await inThumbReach(page, "join-create");
  await expect(page.getByTestId("join-shielded-readiness")).toHaveAttribute("data-ready", "true");
  await expect(page.getByTestId("join-shielded-readiness")).toBeHidden();
  await noOverflow(page);
  expect(errors).toEqual([]);
});

for (const [w, h] of [[390, 844], [360, 780], [375, 667]] as const)
  test(`Join DashPay is composed for the height: the pitch sits between the title and Create with the space shared, no empty band (${w}×${h})`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await openPhone(page, "dashpay-no-identity");
    await tab(page, "contacts");
    await page.getByTestId("join-create").waitFor();
    await settle(page);
    const box = async (sel: string) => (await page.locator(sel).first().boundingBox())!;
    const title = await box('[data-testid="page-header"]');
    const intro = await box('[data-testid="join-intro"]');
    const links = await box(".join-links");
    const actions = await box(".join-actions.action-bar");
    const above = intro.y - (title.y + title.height);
    const below = actions.y - (links.y + links.height);
    // About DashPay and Advanced are above the pinned actions, and the space is shared, not one band under them.
    expect(below).toBeGreaterThanOrEqual(0);
    expect(Math.abs(above - below)).toBeLessThan(48);
    await noOverflow(page);
  });

test("the wizard: the name with its live checks, the cost, then the three steps under way", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity");
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  // No "Make your username private" step: the phone pays from Shielded, which can pay here.
  const field = page.getByTestId("registration-name-field");
  await field.fill("satoshi-fan");
  await inThumbReach(page, "registration-next");
  await expect(page.getByTestId("registration-availability")).toHaveAttribute("data-tone", "vote");
  await expect(page.getByTestId("registration-rules").locator("li")).toHaveCount(0);
  await noOverflow(page);
  await page.getByTestId("registration-next").tap();
  const decline = page.getByTestId("instant-offer-decline");
  await expect(decline.or(page.getByTestId("registration-fee"))).toBeVisible();
  if (await decline.isVisible()) await decline.tap();
  await expect(page.getByTestId("registration-fee")).toBeVisible();
  await expect(page.getByTestId("registration-source")).toContainText("Shielded");
  await noOverflow(page);
  await authorize(page, page.getByTestId("registration-pay"));
  const stepper = page.getByTestId("registration-stepper");
  await expect(stepper).toBeVisible();
  await expect(stepper.locator("li")).toHaveCount(3);
  await expect(stepper.locator('[aria-current="step"]')).toHaveAttribute("data-state", "current");
  await noOverflow(page);
});

for (const os of ["ios", "android"] as const) {
  test(`a passphrase sheet that opens after a background step waits for a tap on its field (${os})`, async ({ page }) => {
    test.skip(test.info().project.name.startsWith(os === "ios" ? "android" : "iphone"), "one phone per variant");
    await openPhone(page, "dashpay-no-identity", "light", "&unlock=passphrase", os);
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await page.getByTestId("registration-name-field").fill("satoshi-fan");
    await expect(page.getByTestId("registration-availability")).toHaveAttribute("data-tone", "vote");
    await page.getByTestId("registration-next").tap();
    const decline = page.getByTestId("instant-offer-decline");
    await expect(decline.or(page.getByTestId("registration-fee"))).toBeVisible();
    if (await decline.isVisible()) await decline.tap();
    // The grant's sheet opens once the engine answers: here after the tap has been handled.
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("payment_authentication"));
    await page.getByTestId("registration-pay").tap();
    await page.waitForTimeout(300);
    await release.evaluate((resume) => resume());
    const sheet = page.getByTestId("grant-sheet");
    const field = sheet.locator("input[type=password]");
    await expect(field).toBeVisible();
    // No secret field on a phone is focused by script: it looks ready and, on iOS, takes no keys.
    await expect(field).not.toBeFocused();
    await field.tap();
    await expect(field).toBeFocused();
    await authorize(page, "pending");
    await expect(page.getByTestId("registration-stepper")).toBeVisible();
  });
}

test("a registration under way shows its steps again after leaving and coming back", async ({ page }) => {
  await openPhone(page, "dashpay-registering");
  await tab(page, "contacts");
  await expect(page.getByTestId("registration-stepper")).toBeVisible();
  await tab(page, "home");
  await tab(page, "contacts");
  await expect(page.getByTestId("registration-stepper").locator('[aria-current="step"]')).toBeVisible();
});

test("My profile is one identity block (the code, Share, a quiet Edit) and one list of rows", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  await expect(page.getByTestId("profile-header").getByTestId("add-contact-qr")).toBeVisible();
  await expect(page.getByTestId("profile-rows").locator(":scope > .fold-row")).toHaveCount(5);
  for (const id of ["profile-edit", "my-code-copy", "profile-usernames-row", "profile-balance-row", "profile-tips", "profile-tokens-row", "profile-details-more"]) {
    const box = (await page.getByTestId(id).boundingBox())!;
    expect(box.height, id).toBeGreaterThanOrEqual(44);
  }
  await noOverflow(page);
});

test("the Usernames sheet transfers a username in a sheet over it, and the name leaves the list", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-identities");
  await fromMore(page, "profile");
  await page.getByTestId("profile-usernames-row").tap();
  const names = page.getByTestId("profile-usernames-row-sheet").getByTestId("profile-name-row");
  await expect(names).toHaveCount(2);
  await noOverflow(page);
  await names.filter({ hasText: "@aliceatwork" }).getByTestId("profile-transfer-name").tap();
  const sheet = page.getByTestId("marketplace-transfer-sheet");
  await expectInViewport(page, sheet, "sheet");
  await page.getByTestId("marketplace-transfer-recipient").fill("@marta");
  await page.getByTestId("marketplace-transfer-next").tap();
  await expect(sheet).toContainText("Give aliceatwork to @marta?");
  await expectInViewport(page, sheet, "sheet");
  await noOverflow(page);
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(sheet).toHaveCount(0);
  await expect(names).toHaveText([/@alicework/]);
  expect(errors).toEqual([]);
});

test("an identity's detail keeps a long username's buttons on the screen", async ({ page }) => {
  const long = "averylongusernamewithoutanyplacetobreakit0123456789abcdefghijkm";
  await openPhone(page, "dashpay-identities", "light", "&textScale=1.3");
  await page.evaluate(([identity, name]) => {
    const f = window.__dwFixture!;
    const work = f.world.dashpay.identities.find((i) => i.identity === identity)!;
    work.names = [work.names[0], name];
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
  }, [WORK_IDENTITY, long]);
  await fromMore(page, "settings-advanced");
  await page.locator(`[data-testid=identity-row][data-identity="${WORK_IDENTITY}"]`).getByTestId("identity-keys").tap();
  const detail = page.getByTestId("identity-detail");
  await expect(detail.getByTestId("identity-name")).toHaveCount(2);
  await expect(detail.getByTestId("identity-name").last()).toContainText(long);
  await settle(page);
  const width = page.viewportSize()!.width;
  for (const button of await detail.getByTestId("identity-name").getByRole("button").all()) {
    const box = (await button.boundingBox())!;
    expect(box.x, await button.textContent() ?? "").toBeGreaterThanOrEqual(0);
    expect(box.x + box.width, await button.textContent() ?? "").toBeLessThanOrEqual(width);
    // Its words on one line: a button squeezed beside the name breaks them letter by letter.
    const lines = await button.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return new Set(Array.from(range.getClientRects(), (rect) => Math.round(rect.top))).size;
    });
    expect(lines, await button.textContent() ?? "").toBe(1);
  }
  // The buttons go under a name they would squeeze into a column of single letters.
  const row = detail.getByTestId("identity-name").last();
  expect((await row.locator("bdi").boundingBox())!.width).toBeGreaterThan((await row.boundingBox())!.width / 2);
  expect((await horizontalOverflow(page)).filter((line) => line.includes("sheet"))).toEqual([]);
});

test("a phone with the OS share sheet: Share is the primary and Copy the small icon beside it, on My profile and My QR", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __shared: unknown[] };
    w.__shared = [];
    navigator.share = async (data) => void w.__shared.push(data);
  });
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  const header = page.getByTestId("profile-header");
  await expect(header.getByTestId("my-code-share")).toHaveText("Share");
  await expect(header.getByTestId("my-code-copy")).toHaveCount(0);
  const share = (await header.getByTestId("my-code-share").boundingBox())!;
  const copy = (await header.getByTestId("my-code-copy-icon").boundingBox())!;
  expect(Math.abs(share.y + share.height / 2 - (copy.y + copy.height / 2))).toBeLessThan(2);
  expect(copy.width).toBeGreaterThanOrEqual(44);
  await header.getByTestId("my-code-share").tap();
  expect(await page.evaluate(() => (window as unknown as { __shared: { text: string }[] }).__shared.map((s) => s.text.startsWith("dashpay:")))).toEqual([true]);
  await page.getByTestId("compact-back").tap();
  await tab(page, "contacts");
  await page.getByTestId("contacts-add").tap();
  await page.getByTestId("add-contact-my-code").tap();
  await expect(page.getByTestId("add-contact-my-code-sheet").getByTestId("my-code-share")).toBeVisible();
  await noOverflow(page);
});

test("Notifications: requests answered in place, an event opens its contact's page", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await page.getByTestId("compact-bell").tap();
  await expect(page.getByTestId("notifications-requests").getByRole("button", { name: "Accept @heidi" })).toBeVisible();
  await expect(page.getByTestId("notifications-new").locator(".bell-row.is-new").first()).toBeVisible();
  await noOverflow(page);
  await page.getByTestId("notifications-earlier").getByTestId("bell-event").filter({ hasText: "Carol" }).first().locator("button").tap();
  await expect(page.getByTestId("page-contacts")).toBeVisible();
  await expect(page.locator("#contact-detail-name")).toHaveText("Carol");
});

test("a contact's page holds the list under it inert, keeps its edits across a rotation, and gives focus back", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  const row = page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first();
  await row.tap();
  await expect(page.getByTestId("contacts-list")).toHaveJSProperty("inert", true);
  const alias = page.getByTestId("contact-alias");
  await alias.fill("Bobby");
  const size = page.viewportSize()!;
  await page.setViewportSize({ width: 1000, height: size.height });
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await expect(alias).toHaveValue("Bobby");
  await expect(page.getByTestId("contacts-list")).toHaveJSProperty("inert", false);
  await page.setViewportSize(size);
  await expect(page.locator(".pushed-pane")).toBeVisible();
  await expect(alias).toHaveValue("Bobby");
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("contacts-list")).toHaveJSProperty("inert", false);
  await expect(row).toBeFocused();
});
