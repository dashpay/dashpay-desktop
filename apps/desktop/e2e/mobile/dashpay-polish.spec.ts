import { expect, test, type Page } from "./base";
import { authorize, trackPageErrors } from "../helpers";
import { IDENTITY } from "../../src/fixture/dashpay";
import { deliverConnect, quoted } from "../connect";
import { expectInViewport, fromMore, horizontalOverflow, openPhone, pickDate, settle, tab } from "./phone";

// The DashPay tab says only what a person needs: no IDs or links on the social screens (Details
// keeps them in a sheet), no question of where a username is paid from, no accept box, no lines
// for what runs on its own, and addresses and balances as the rest of the phone shows them.

async function noOverflow(page: Page) {
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
}

async function toFee(page: Page, label: string) {
  await page.getByTestId("registration-name-field").fill(label);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").tap();
  const decline = page.getByTestId("instant-offer-decline");
  await expect(decline.or(page.getByTestId("registration-cost-details"))).toBeVisible();
  if (await decline.isVisible()) await decline.tap();
  await expect(page.getByTestId("registration-cost-details")).toBeVisible();
}

test.describe("joining", () => {
  test("no privacy question: Shielded pays when it can, and Pay with on the fee screen changes it", async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page, "dashpay-no-identity");
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await expect(page.getByTestId("registration-name-field")).toBeVisible();
    await expect(page.getByText("Make your username private")).toHaveCount(0);
    await toFee(page, "satoshi42");
    const source = page.getByTestId("registration-source");
    await expect(source).toContainText("Shielded");
    await expect(page.getByTestId("registration-accept")).toHaveCount(0);
    await source.tap();
    const sheet = page.getByTestId("registration-source-sheet");
    await expect(sheet).toBeVisible();
    // Balances read as Home's, the exact amount is the fee screen's.
    for (const balance of await sheet.locator(".pay-with-balance").allTextContents()) expect(balance).not.toMatch(/\.\d{5,}/);
    await sheet.getByTestId("pay-with-core").tap();
    await expect(sheet).toHaveCount(0);
    await expect(source).toContainText("Dash");
    await expect(page.getByTestId("registration-offer")).toBeVisible();
    await expect(page.getByTestId("registration-pay")).toBeEnabled();
    await noOverflow(page);
    expect(errors).toEqual([]);
  });

  test("the name step's Cancel leaves the wizard instead of showing the step it skipped", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity");
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await expect(page.getByTestId("registration-name-field")).toBeVisible();
    await expect(page.getByTestId("registration-back")).toHaveCount(0);
    await page.getByTestId("registration-cancel").tap();
    await expect(page.getByTestId("join-create")).toBeVisible();
    await expect(page.getByTestId("registration-pay-with")).toHaveCount(0);
  });

  test("on Mainnet the Pay with row offers Shielded and the Dash wallet", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity-mainnet");
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await toFee(page, "satoshi42");
    const source = page.getByTestId("registration-source");
    await expect(source).toContainText("Shielded");
    await source.tap();
    const sheet = page.getByTestId("registration-source-sheet");
    await expect(sheet.getByTestId("pay-with-platform")).toHaveCount(0);
    await sheet.getByTestId("pay-with-core").tap();
    await expect(source).toContainText("Dash");
  });

  test("the progress screen says it with its stepper; the welcome's one way on is its primary", async ({ page }) => {
    await openPhone(page, "dashpay-no-identity", "dark");
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await toFee(page, "satoshi42");
    await authorize(page, page.getByTestId("registration-pay"));
    const screen = page.getByTestId("registration-screen");
    await expect(page.getByTestId("registration-stepper")).toBeVisible();
    await expect(screen).not.toContainText("Waiting for the network to confirm the payment.");
    await expect(screen).not.toContainText("You can leave this screen.");
    await page.evaluate(() => {
      const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
      while (window.__dwFixture!.advanceRegistration(d));
    });
    await expect(screen).toHaveAttribute("data-kind", "done");
    await expect(page.getByTestId("registration-wallet")).toHaveClass(/dash-button-filledBlue/);
  });
});

test.describe("profiles", () => {
  test("My profile's balance sheet has no hover bubble on a phone", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    const sheet = page.getByTestId("profile-balance-row-sheet");
    await expect(sheet.getByTestId("profile-top-up")).toBeVisible();
    await expect(sheet.locator(".info-tip-bubble")).toBeHidden();
    await expect(sheet.getByTestId("profile-credits-tooltip")).toBeHidden();
  });

  test("My profile: no link under the code and no ID; the balance short; Details opens the ID on one line", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await expect(page.getByTestId("profile-header").getByTestId("add-contact-qr")).toBeVisible();
    await expect(page.getByTestId("page-profile")).not.toContainText("dashpay://");
    await expect(page.getByTestId("page-profile")).not.toContainText("DashPay ID");
    await expect(page.getByTestId("profile-balance-row")).not.toContainText(/\.\d{3,}/);
    await page.getByTestId("profile-details-more").tap();
    const sheet = page.getByTestId("profile-details-more-sheet");
    await expect(sheet.getByTestId("profile-identity").locator(".address-line")).toHaveText(IDENTITY.alice);
    await expect(sheet.getByRole("button", { name: "Copy DashPay ID" })).toBeVisible();
    await noOverflow(page);
  });

  test("Add contact ▸ My QR: the code, with no link under it", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    await page.getByTestId("contacts-add").tap();
    await page.getByTestId("add-contact-my-code").tap();
    const sheet = page.getByTestId("add-contact-my-code-sheet");
    await expect(sheet.getByTestId("profile-name")).toHaveText("Alice Liddell");
    await expect(sheet.getByTestId("add-contact-qr").locator(".qr-mark")).toBeVisible();
    await expect(sheet.getByTestId("add-contact-qr-link")).toHaveCount(0);
    await expect(sheet.getByTestId("my-code-share").or(sheet.getByTestId("my-code-copy"))).toBeVisible();
  });

  test("Edit profile: a field's count shows only near its limit", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await page.getByTestId("profile-edit").tap();
    const count = page.getByTestId("edit-profile-name-count");
    await expect(count).toBeHidden();
    await page.getByTestId("edit-profile-name").fill("A name of twenty-two c");
    await expect(count).toBeVisible();
  });

  test("Edit profile with an upload host: the picture's sheet picks a photo with the OS picker", async ({ page }) => {
    await openPhone(page, "dashpay-avatar-upload");
    await fromMore(page, "profile");
    await page.getByTestId("profile-edit").tap();
    await page.getByTestId("edit-profile-change").tap();
    const pick = page.getByTestId("edit-profile-file");
    await expect(pick).toBeVisible();
    await expect(pick.locator('input[type="file"]')).toHaveAttribute("accept", "image/*");
  });
});

test("Edit profile's zoom is the app's own slider on a phone: no browser range, its track filled to the value", async ({ page }) => {
  await openPhone(page, "dashpay-avatar-upload");
  await fromMore(page, "profile");
  await page.getByTestId("profile-edit").tap();
  await page.getByTestId("edit-profile-change").tap();
  const png = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGP4z8DAwMDAwMAAAAwAAQ5Zq6wAAAAASUVORK5CYII=",
    "base64",
  );
  await page.getByTestId("edit-profile-file").locator('input[type="file"]').setInputFiles({ name: "wide.png", mimeType: "image/png", buffer: png });
  const zoom = page.getByTestId("edit-profile-crop-zoom");
  await expect(zoom).toBeEnabled();
  expect(await zoom.evaluate((el) => getComputedStyle(el).appearance)).toBe("none");
  const fill = () => zoom.evaluate((el) => (el as HTMLElement).style.getPropertyValue("--zoom-fill"));
  expect(await fill()).toBe("0%");
  await zoom.evaluate((el: HTMLInputElement) => {
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    set.call(el, el.max);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await expect.poll(fill).toBe("100%");
  expect((await zoom.boundingBox())!.height).toBeGreaterThanOrEqual(44);
});

test.describe("contacts", () => {
  test("the list says nothing of what finishes on its own or can't be acted on", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    await expect(page.getByTestId("contact-row").first()).toBeVisible();
    await expect(page.getByTestId("contacts-setup-hint")).toHaveCount(0);
    await expect(page.getByTestId("contact-chip-unavailable")).toBeHidden();
  });

  test("a contact's page: no DashPay ID on it; a request's Details row opens the ID and the date", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    await page.getByTestId("contact-row").filter({ hasText: "heidi" }).first().tap();
    await expect(page.getByTestId("contact-detail")).not.toContainText("DashPay ID");
    await page.getByTestId("contact-detail-more").tap();
    const sheet = page.getByTestId("contact-detail-more-sheet");
    await expect(sheet).toContainText("DashPay ID");
    await expect(sheet).toContainText("Request received");
    await noOverflow(page);
  });
});

test.describe("the DashPay balance", () => {
  test("Top up: each source's balance as the phone shows balances", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    await page.getByTestId("profile-top-up").tap();
    const sources = page.getByTestId("topup-pay-with");
    await expect(sources).toBeVisible();
    await expect(sources).not.toContainText(/\d\.\d{5,}/);
  });

  test("Withdraw: the address on one line until edited, and no hint lines", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    await page.getByTestId("profile-withdraw").tap();
    const to = page.getByTestId("withdraw-to");
    await expect(to).not.toHaveValue("");
    const line = page.locator(".withdraw-to-line .address-line");
    await expect(line).toBeVisible();
    await expect(line).toHaveText(await to.inputValue());
    expect(await line.evaluate((el) => el.getClientRects().length)).toBe(1);
    const sheet = page.locator(".sheet").last();
    await expect(sheet).not.toContainText("Your own address.");
    await expect(sheet).not.toContainText("Enter an amount first.");
    await to.tap();
    await expect(line).toBeHidden();
    await to.fill("");
    await expect(page.getByTestId("withdraw-next")).toBeDisabled();
    await noOverflow(page);
  });
});

test("the marketplace says nothing once every name is read", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "marketplace");
  const check = page.getByTestId("marketplace-check");
  await expect(check).toHaveText(/names checked/);
  await expect(check.locator("p")).toHaveAttribute("data-state", "done");
  // Only the screen reader's line is left: nothing else in it has text.
  const seen = await check.locator("p").evaluate((p) => [...p.childNodes].filter((n) => !(n instanceof HTMLElement && n.classList.contains("sr-only"))).map((n) => n.textContent).join(""));
  expect(seen.trim()).toBe("");
});

test.describe("accepting a request", () => {
  /** The row's box, and the Accept control's, in one read. */
  const boxes = (page: Page, name: string) =>
    page.getByTestId("contacts-group-requests").getByTestId("contact-row").filter({ hasText: name }).locator("..").evaluate((li) => {
      const r = (el: Element | null) => {
        const b = el!.getBoundingClientRect();
        return { x: b.x, y: b.y, width: b.width, height: b.height };
      };
      return { row: r(li), accept: r(li.querySelector('[data-testid="contact-row-accept"]')) };
    });

  for (const motion of ["no-preference", "reduce"] as const)
    test(`the control turns into a ring in its own box, closes into a check, then the row moves to My contacts (${motion})`, async ({ page }) => {
      await page.emulateMedia({ reducedMotion: motion });
      await openPhone(page, "dashpay-registered");
      await tab(page, "contacts");
      const requests = page.getByTestId("contacts-group-requests");
      const row = requests.getByTestId("contact-row").filter({ hasText: "Grace Hopper" });
      await expect(row).toBeVisible();
      await settle(page);
      const before = await boxes(page, "Grace Hopper");
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dashpay_accept_request"));
      const accept = row.locator("..").getByTestId("contact-row-accept");
      await authorize(page, accept);
      await expect(accept).toHaveAttribute("data-phase", "accepting");
      await expect(row.locator("..").getByTestId("contact-row-ignore")).toBeDisabled();
      expect(await boxes(page, "Grace Hopper")).toEqual(before);
      // A second tap does nothing: the backend hears one accept.
      await accept.tap({ force: true });
      await release.evaluate((resume) => resume());
      await expect(accept).toHaveAttribute("data-phase", "done");
      expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_accept_request").length)).toBe(1);
      await expect(accept).toHaveAttribute("data-phase", "done");
      await expect(row).toHaveCount(0);
      await expect(page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: "Grace Hopper" })).toBeVisible();
    });

  test("the last request takes its section with it: Contact requests shrinks away, it does not vanish at once", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    const requests = page.getByTestId("contacts-group-requests");
    await requests.getByTestId("contact-row").filter({ hasText: "Grace Hopper" }).locator("..").getByTestId("contact-row-ignore").tap();
    await expect(requests.getByTestId("contact-row")).toHaveCount(1);
    await settle(page);
    // What the moment animates, and to what: recorded as it is asked, whatever the frame rate.
    await page.evaluate(() => {
      const w = window as unknown as { __animated: { testId: string | null; to: string | undefined }[] };
      w.__animated = [];
      const animate = Element.prototype.animate;
      Element.prototype.animate = function (frames, options) {
        const last = Array.isArray(frames) ? (frames.at(-1) as Keyframe | undefined) : undefined;
        w.__animated.push({ testId: this.getAttribute("data-testid"), to: last?.height as string | undefined });
        return animate.call(this, frames, options);
      };
    });
    const before = (await requests.boundingBox())!.height;
    expect(before).toBeGreaterThan(60);
    await authorize(page, requests.getByTestId("contact-row-accept"));
    await expect(requests).toHaveCount(0);
    const animated = await page.evaluate(() => (window as unknown as { __animated: { testId: string | null; to: string | undefined }[] }).__animated);
    expect(animated).toContainEqual({ testId: "contacts-group-requests", to: "0px" });
  });

  test("a refused accept turns back into Accept, and the row stays", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    await page.evaluate(() => window.__dwFixture!.fail("dashpay_accept_request", "feature"));
    const row = page.getByTestId("contacts-group-requests").getByTestId("contact-row").filter({ hasText: "Grace Hopper" });
    const accept = row.locator("..").getByTestId("contact-row-accept");
    await authorize(page, accept);
    await expect(page.getByRole("alert").filter({ hasText: "This isn't available on this network." })).toBeVisible();
    await expect(accept).toHaveAttribute("data-phase", "idle");
    await expect(accept).toBeEnabled();
    await expect(row).toBeVisible();
  });

  test("two accepts in a row both land, and Contact requests leaves once both have", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    const requests = page.getByTestId("contacts-group-requests");
    for (const name of ["Grace Hopper", "heidi"]) {
      const accept = requests.getByTestId("contact-row").filter({ hasText: name }).locator("..").getByTestId("contact-row-accept");
      await expect(accept).toHaveAttribute("data-phase", "idle");
      await authorize(page, accept);
      await expect(accept).toHaveAttribute("data-phase", "done");
    }
    await expect(requests).toHaveCount(0);
    const contacts = page.getByTestId("contacts-group-contacts").getByTestId("contact-row");
    for (const name of ["Grace Hopper", "heidi"]) await expect(contacts.filter({ hasText: name })).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_accept_request").length)).toBe(2);
  });
});

/** Every overlay a DashPay, Contacts or Profile screen opens, each opened once and held to the screen. */
const OVERLAYS: { name: string; scenario: string; open: (page: Page) => Promise<void>; overlay: string }[] = [
  ...(["usernames", "balance", "tokens"] as const).map((row) => ({
    name: `profile ${row} sheet`,
    scenario: "dashpay-registered",
    open: async (page: Page) => {
      await fromMore(page, "profile");
      await page.getByTestId(`profile-${row}-row`).tap();
    },
    overlay: `profile-${row}-row-sheet`,
  })),
  { name: "profile details sheet", scenario: "dashpay-registered", open: async (p) => void (await fromMore(p, "profile"), await p.getByTestId("profile-details-more").tap()), overlay: "profile-details-more-sheet" },
  { name: "connect an app sheet", scenario: "dashpay-registered", open: async (p) => void (await fromMore(p, "settings-advanced"), await p.getByTestId("connected-apps-connect").tap()), overlay: "connect-app-sheet" },
  { name: "edit profile sheet", scenario: "dashpay-registered", open: async (p) => void (await fromMore(p, "profile"), await p.getByTestId("profile-edit").tap()), overlay: "edit-profile-sheet" },
  {
    name: "change picture sheet",
    scenario: "dashpay-registered",
    open: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-edit").tap();
      await p.getByTestId("edit-profile-change").tap();
    },
    overlay: "edit-profile-change-sheet",
  },
  {
    name: "top up sheet",
    scenario: "dashpay-registered",
    open: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-balance-row").tap();
      await p.getByTestId("profile-top-up").tap();
    },
    overlay: "topup-pay-with",
  },
  {
    name: "contact details sheet",
    scenario: "dashpay-registered",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").filter({ hasText: "heidi" }).first().tap();
      await p.getByTestId("contact-detail-more").tap();
    },
    overlay: "contact-detail-more-sheet",
  },
  {
    name: "my QR sheet",
    scenario: "dashpay-registered",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-my-code").tap();
    },
    overlay: "add-contact-my-code-sheet",
  },
  {
    name: "scanner",
    scenario: "dashpay-registered",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-camera").tap();
    },
    overlay: "add-contact-camera-screen",
  },
  {
    name: "username voting sheet",
    scenario: "dashpay-no-identity",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("join-create").tap();
      await p.getByTestId("registration-name-field").fill("satoshi-fan");
      await p.getByTestId("registration-voting-info").tap();
    },
    overlay: "voting-info",
  },
  {
    name: "pay with sheet",
    scenario: "dashpay-no-identity",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("join-create").tap();
      await toFee(p, "satoshi42");
      await p.getByTestId("registration-source").tap();
    },
    overlay: "registration-source-sheet",
  },
  {
    name: "fee details sheet",
    scenario: "dashpay-no-identity",
    open: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("join-create").tap();
      await toFee(p, "satoshi42");
      await p.getByTestId("registration-cost-details").tap();
    },
    overlay: "registration-cost-details-sheet",
  },
];

test.describe("overlays stay on the screen", () => {
  for (const o of OVERLAYS)
    test(o.name, async ({ page }) => {
      await openPhone(page, o.scenario);
      await o.open(page);
      await expectInViewport(page, page.getByTestId(o.overlay));
    });

  test("the toast after accepting a request", async ({ page }) => {
    await openPhone(page, "dashpay-registered");
    await tab(page, "contacts");
    await authorize(page, page.getByTestId("contacts-group-requests").getByTestId("contact-row-accept").first());
    await expectInViewport(page, page.locator(".toast").first());
  });
});

test("App Connect's custom end date is the app's date picker on a phone, its limits and refusals as in a window", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await deliverConnect(page, "ok");
  await page.getByTestId("connect-sheet").waitFor();
  await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
  await quoted(page);
  await page.getByTestId("connect-expiry-preset-custom").tap();
  const field = page.getByTestId("connect-expiry-date");
  await expect(field).toHaveJSProperty("tagName", "BUTTON");
  await expect(page.locator('input[type="date"]')).toHaveCount(0);
  // No label holds the field: its sheet opens inside it, where a tap would re-activate the field.
  await expect(page.locator("label").filter({ has: field })).toHaveCount(0);
  await pickDate(page, "connect-expiry-date", "2026-11-20");
  await expect(field).toHaveAttribute("data-value", "2026-11-20");
  await expect(page.getByTestId("connect-expiry-problem")).toHaveText("");
  await expect(page.getByTestId("connect-approve")).toBeEnabled();
  // A day past the 1-year maximum can't be picked.
  await field.tap();
  await page.getByTestId("connect-expiry-date-title").tap();
  await expect(page.getByTestId("connect-expiry-date-year-2028")).toHaveCount(0);
});
