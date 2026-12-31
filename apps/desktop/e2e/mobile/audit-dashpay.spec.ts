import { expect, test, type Locator, type Page } from "./base";
import { armed } from "../helpers";
import { expectReachable, expectTargetsApart, fromMore, openPhone, settle, tab, tapPin } from "./phone";
import { targetMisses, targetSize } from "./sheetGeometry";
import { BELL_ROW, CONTACT_ROW, expectRowsCentred, rowCentres } from "./rowGeometry";
import { expectGroupedRows, groupedRows } from "./listGeometry";

const os = (name: string) => (name === "android-chromium" ? "android" : "ios");

test.describe("DashPay design audit", () => {
  test("C-07 the one picked in Add a contact shows as a sheet whose action is in reach, and closing it keeps the list", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("contacts-add").tap();
    await page.getByTestId("add-contact-search").fill("ma");
    const hits = page.getByTestId("add-contact-hit");
    await hits.first().tap();
    const sheet = page.getByTestId("add-contact-candidate-sheet");
    await expect(sheet.locator(".sheet-title")).toHaveText("Mallory");
    await expectReachable(page, sheet.getByTestId("add-contact-send"));
    await sheet.getByRole("button", { name: "Close" }).tap();
    await expect(sheet).toHaveCount(0);
    await expect(hits).toHaveCount(5);
    await hits.nth(1).tap();
    await expect(sheet.locator(".sheet-title")).toHaveText("Marta");
  });

  test("C-10 the Contacts header's add button sits on the title's centre line and is a finger wide", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await tab(page, "contacts");
    const add = page.getByTestId("contacts-add");
    await expect(add).toHaveAccessibleName("Add contact");
    await expectReachable(page, add);
    const [title, button] = await Promise.all([page.locator(".page-contacts .top-intro-title").boundingBox(), add.boundingBox()]);
    expect(Math.abs(title!.y + title!.height / 2 - (button!.y + button!.height / 2)), "centre lines").toBeLessThanOrEqual(1);
    expect(Math.round(button!.width)).toBe(Math.round(button!.height));
  });

  test("C-13 a contact who can't be paid: the list stays quiet, the page says so in one line over a disabled Pay", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await page.evaluate(() => {
      for (const c of window.__dwFixture!.world.dashpay!.contacts) if (c.summary.username === "dave") c.paymentLock = null;
    });
    await tab(page, "contacts");
    const row = page.getByTestId("contact-row").filter({ hasText: "dave" });
    await expect(row.getByTestId("contact-chip-unavailable")).toBeHidden();
    await row.tap();
    const note = page.getByTestId("contact-pane-note");
    await expect(note).toHaveText("Can't pay @dave right now.");
    const lines = await note.evaluate((el) => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight)));
    expect(lines).toBe(1);
    await expect(page.getByTestId("contact-pay")).toBeDisabled();
  });

  test("C-14 C-16 Join's name step: two titles, and one status line in one place for every answer", async ({ page }, info) => {
    await openPhone(page, "dashpay-no-identity", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    const field = page.getByTestId("registration-name-field");
    await field.waitFor();
    const eyebrow = await page.getByTestId("registration-step").boundingBox();
    expect(eyebrow!.width * eyebrow!.height, "the step's number is not shown").toBeLessThanOrEqual(1);
    const status = async (name: string, text: string) => {
      await field.fill(name);
      const line = page.locator('[data-testid="registration-rules"] li, [data-testid="registration-availability"]').filter({ hasText: text });
      await expect(line).toBeVisible();
      return line.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const dot = getComputedStyle(el, "::before");
        return { top: Math.round(r.top), left: Math.round(r.left), size: getComputedStyle(el).fontSize, dot: dot.width, radius: getComputedStyle(el).borderRadius, fill: getComputedStyle(el).backgroundColor };
      });
    };
    const free = await status("satoshi42", "Username available");
    const taken = await status("bob", "Username taken");
    const invalid = await status("a_", "At least 3 characters");
    for (const other of [taken, invalid]) {
      expect(Math.abs(other.top - free.top), "same line").toBeLessThanOrEqual(1);
      expect(other.left).toBe(free.left);
      expect(other.size).toBe(free.size);
      expect(other.dot).toBe(free.dot);
    }
    for (const look of [free, taken]) expect(look.fill, "no pill").toBe("rgba(0, 0, 0, 0)");
  });

  test("C-15 Join's fee screen: Details and Pay with share one text edge, one chevron edge, one row height and a group's step", async ({ page }, info) => {
    await openPhone(page, "dashpay-no-identity", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await page.getByTestId("registration-name-field").fill("satoshi42");
    await page.getByText("Username available").waitFor();
    await page.getByTestId("registration-next").tap();
    const decline = page.getByTestId("instant-offer-decline");
    await expect(decline.or(page.getByTestId("registration-fee")).first()).toBeVisible();
    if (await decline.isVisible()) await decline.tap();
    await page.getByTestId("registration-source").waitFor();
    await settle(page);
    const row = (testId: string) =>
      page.getByTestId(testId).evaluate((el) => {
        const r = el.getBoundingClientRect();
        const title = (el.querySelector(".ph-item-title, .fold-row-title") ?? el).getBoundingClientRect();
        const chevron = el.querySelector(".ph-item-chevron, svg:last-child")!.getBoundingClientRect();
        const card = el.closest(".registration-offer, .ph-group")!.getBoundingClientRect();
        return { text: Math.round(title.left), chevron: Math.round(chevron.right), height: r.height, cardTop: card.top, cardBottom: card.bottom };
      });
    const details = await row("registration-cost-details");
    const payWith = await row("registration-source");
    expect(payWith.text).toBe(details.text);
    expect(payWith.chevron).toBe(details.chevron);
    for (const r of [details, payWith]) expect(r.height).toBeGreaterThanOrEqual(52);
    expect(Math.round(payWith.cardTop - details.cardBottom), "a group's step").toBe(24);
  });

  test("C-17 a stopped registration says it in two short lines and lets its buttons do the rest", async ({ page }, info) => {
    await openPhone(page, "dashpay-registration-stopped", "light", "", os(info.project.name));
    await tab(page, "contacts");
    const lines = page.getByTestId("registration-lines").locator("p");
    await expect(lines).toHaveText(["The network did not confirm the payment in time.", "Your funds are safe."]);
    await expect(page.getByTestId("registration-repair")).toBeVisible();
  });

  test("C-59 Join's Already have a username, About DashPay and Advanced are rows of one plain group", async ({ page }, info) => {
    await openPhone(page, "dashpay-no-identity", "dark", "", os(info.project.name));
    await tab(page, "contacts");
    const links = page.locator(".page-joinDashPay .join-links");
    await links.scrollIntoViewIfNeeded();
    await settle(page);
    const rows = await groupedRows(links);
    expect(rows.map((r) => r.id)).toEqual(["join-takeover", "join-faq", "join-advanced"]);
    expectGroupedRows(rows);
    const fills = await links.locator(".ph-item").evaluateAll((list) => list.map((e) => getComputedStyle(e).backgroundColor));
    for (const f of fills) expect(f, "no band of its own").toBe("rgba(0, 0, 0, 0)");
    const advanced = page.getByTestId("join-advanced");
    await advanced.evaluate((el) => {
      let e: HTMLElement | null = el.parentElement;
      while (e && !(e.scrollHeight > e.clientHeight + 1 && /(auto|scroll)/.test(getComputedStyle(e).overflowY))) e = e.parentElement;
      const box = e ?? (document.scrollingElement as HTMLElement);
      box.scrollTop = box.scrollHeight;
    });
    await expectReachable(page, advanced);
  });

  for (const size of [
    { name: "SE", w: 375, h: 667, safe: "&safeTop=20", ios: true },
    { name: "390×844", w: 390, h: 844, safe: "&safeTop=47&safeBottom=34", ios: true },
    { name: "360×740", w: 360, h: 740, safe: "&safeTop=24&safeBottom=16", ios: false },
  ])
    test(`D-30 Join's rows, About DashPay and Advanced sit above the pinned actions on first view, ${size.name}`, async ({ page }, info) => {
      test.skip((os(info.project.name) === "ios") !== size.ios, "its own phone");
      await page.setViewportSize({ width: size.w, height: size.h });
      await openPhone(page, "dashpay-no-identity", "light", size.safe, os(info.project.name));
      await tab(page, "contacts");
      await page.getByTestId("join-create").waitFor();
      await settle(page);
      const [advanced, bar] = await Promise.all([page.getByTestId("join-advanced").boundingBox(), page.locator(".join-actions").boundingBox()]);
      expect(advanced!.y + advanced!.height, "Advanced's bottom against the bar's top").toBeLessThanOrEqual(bar!.y);
    });

  test("C-60 an invitation Home's card offers opens no Links you opened sheet over it", async ({ page }, info) => {
    await openPhone(page, "invitation-valid", "light", "", os(info.project.name));
    await expect(page.getByTestId("home-invitation-card")).toBeVisible();
    await page.waitForTimeout(1500);
    await expect(page.getByTestId("saved-links")).toHaveCount(0);
  });

  test("C2-03 an invitation offers one full-width Accept with Not now under it, and names the link's username with main's caution that the wallet can't tell who sent it", async ({ page }, info) => {
    await openPhone(page, "invitation-valid", "light", "", os(info.project.name));
    await page.getByTestId("home-invitation-card").locator("button, a").first().tap();
    const claim = page.getByTestId("claim");
    const accept = claim.getByTestId("claim-accept");
    await accept.waitFor();
    await settle(page);
    await expect(claim.getByTestId("claim-dismiss")).toHaveCount(0);
    await expect(claim.getByTestId("claim-inviter-primary")).toHaveText("@bob");
    await expect(claim.getByTestId("claim-inviter-check")).toBeVisible();
    await expect(claim.getByTestId("claim-inviter-check")).toHaveText("@bob is a DashPay username. Only accept links from people you know.");
    await expect(claim.getByTestId("claim-lines")).toBeHidden();
    await expectReachable(page, accept);
    const [a, n, bar] = await Promise.all([accept.boundingBox(), claim.getByTestId("claim-notNow").boundingBox(), claim.locator(".registration-actions").boundingBox()]);
    expect(Math.abs(a!.width - (bar!.width - 32)), "Accept spans the bar").toBeLessThanOrEqual(1);
    expect(n!.y, "Not now under Accept").toBeGreaterThanOrEqual(a!.y + a!.height);
    // Each label on one line.
    for (const b of [accept, claim.getByTestId("claim-notNow")])
      expect(
        await b.evaluate((e) => {
          const r = document.createRange();
          r.selectNodeContents(e);
          return new Set([...r.getClientRects()].filter((x) => x.width > 0).map((x) => Math.round(x.top))).size;
        }),
      ).toBe(1);
  });

  for (const scale of ["1", "1.3"])
    test(`C2-09 a key's Details: no two copy buttons' presses meet (text ${scale})`, async ({ page }, info) => {
      await openPhone(page, "dashpay-connected-apps", "light", `&textScale=${scale}`, os(info.project.name));
      await page.evaluate(() => {
        for (const app of window.__dwFixture!.world.connectedApps ?? [])
          for (const key of app.keys)
            if (key.scope.kind === "group") key.scope = { kind: "group", group: { ...key.scope.group, documentTypes: [{ contract: key.scope.group.contracts[1], documentType: "like" }], tokens: [{ contract: key.scope.group.contracts[0], position: 0 }] } };
      });
      await fromMore(page, "settings-advanced");
      const details = page.getByTestId("connected-apps-card").getByTestId("connected-app-key-details");
      for (let i = 0; i < (await details.count()); i++) {
        await details.nth(i).tap();
        const sheet = page.getByTestId("connected-app-key-details-sheet");
        await sheet.waitFor();
        await settle(page);
        await expectTargetsApart(sheet);
        await sheet.locator(".sheet-close").tap();
        await expect(sheet).toHaveCount(0);
      }
    });

  test("C2-09 a key's Details: each of its alike copy buttons is described by the id it copies, and a type's or token's by its name too", async ({ page }, info) => {
    await openPhone(page, "dashpay-connected-apps", "light", "", os(info.project.name));
    await page.evaluate(() => {
      for (const app of window.__dwFixture!.world.connectedApps ?? [])
        for (const key of app.keys)
          if (key.scope.kind === "group") key.scope = { kind: "group", group: { ...key.scope.group, documentTypes: [{ contract: key.scope.group.contracts[1], documentType: "like" }], tokens: [{ contract: key.scope.group.contracts[0], position: 0 }] } };
    });
    await fromMore(page, "settings-advanced");
    await page.getByTestId("connected-apps-card").getByTestId("connected-app-key-details").first().tap();
    const sheet = page.getByTestId("connected-app-key-details-sheet");
    await expect(sheet.getByTestId("connect-group-tokens")).toContainText("Position 0");
    const rows = await sheet.locator(".connect-group-id").evaluateAll((list) =>
      list.map((dd) => {
        const button = dd.querySelector(".copy-button")!;
        const described = (button.getAttribute("aria-describedby") ?? "").split(" ").filter(Boolean);
        return {
          id: dd.querySelector<HTMLElement>(".address-line")!.title,
          name: dd.querySelector(".connect-group-name")?.textContent ?? null,
          description: described.map((id) => document.getElementById(id)?.textContent ?? "").join(" "),
        };
      }),
    );
    expect(rows).toHaveLength(6);
    for (const r of rows) expect(r.description).toBe(r.name === null ? r.id : `${r.name} ${r.id}`);
    expect(new Set(rows.map((r) => r.description)).size).toBe(rows.length);
    await expect(sheet.getByTestId("connect-group-documentTypes").getByRole("button")).toHaveAccessibleDescription(`like ${rows.find((r) => r.name === "like")!.id}`);
  });

  test("C2-09 Connected apps: every id is one line, the ids of a key sit behind its Details, and no row says None", async ({ page }, info) => {
    await openPhone(page, "dashpay-connected-apps", "light", "", os(info.project.name));
    await fromMore(page, "settings-advanced");
    const card = page.getByTestId("connected-apps-card");
    await card.waitFor();
    const oneLine = (scope: Locator) =>
      scope.locator(".address-line").evaluateAll((list) =>
        list.map((e) => {
          // Text lines: rect tops more than half a line apart.
          const r = document.createRange();
          r.selectNodeContents(e);
          const half = parseFloat(getComputedStyle(e).lineHeight) / 2 || 8;
          const tops = [...r.getClientRects()].filter((x) => x.width > 0).map((x) => x.top).sort((a, b) => a - b);
          return tops.filter((t, i) => i === 0 || t - tops[i - 1] > half).length;
        }),
      );
    await expect(card.getByTestId("connect-group")).toHaveCount(0);
    await expect(card).not.toContainText("None");
    const ids = await oneLine(card);
    expect(ids.length, "the app ids").toBeGreaterThan(0);
    for (const n of ids) expect(n).toBe(1);
    await card.getByTestId("connected-app-key-details").first().tap();
    const sheet = page.getByTestId("connected-app-key-details-sheet");
    await expect(sheet.getByTestId("connect-group-owner")).toBeVisible();
    for (const n of await oneLine(sheet)) expect(n).toBe(1);
    await expect(sheet.locator(".copy-value-line")).toHaveCount(4);
  });

  test("C2-09 every id of a group key, its document types' and tokens' contracts too, can be copied whole: on the approve sheet and in Connected apps' Details", async ({ page }, info) => {
    test.setTimeout(60_000);
    await page.addInitScript(() => {
      const copies: string[] = [];
      (window as unknown as { __copies: string[] }).__copies = copies;
      Object.defineProperty(navigator, "clipboard", { value: { readText: async () => copies.at(-1) ?? "", writeText: async (text: string) => void copies.push(text) }, configurable: true });
    });
    const copiesWhole = async (scope: Locator) => {
      const values = scope.locator(".connect-group .copy-value");
      const n = await values.count();
      for (let i = 0; i < n; i++) {
        const value = values.nth(i);
        const whole = ((await value.locator(".address-line, .mono").first().textContent()) ?? "").trim();
        // Each id has its own copy button; its click is what a tap fires (no scroll or settle per id, so the
        // copied toast never holds the next one up).
        const copy = value.locator(".copy-button");
        await expect(copy).toBeAttached();
        await copy.dispatchEvent("click");
        await expect.poll(() => page.evaluate(() => (window as unknown as { __copies: string[] }).__copies.at(-1))).toBe(whole);
        expect(whole, "an id, not a cut").not.toContain("…");
        expect(whole.length).toBeGreaterThan(20);
      }
      return n;
    };
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await page.evaluate((r) => window.__dwFixture!.deliverLinks([r]), { kind: "appConnect", linkId: "a99c000000000000000000000000000f", returnsTo: "yappr.example" } as const);
    const sheet = page.getByTestId("connect-sheet");
    await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
    await settle(page);
    await expect(sheet.getByTestId("connect-group-documentTypes")).toContainText("like");
    await expect(sheet.getByTestId("connect-group-tokens")).toContainText("Position 0");
    // Owner, admin, two contracts, a document type's and a token's contract.
    expect(await copiesWhole(sheet)).toBe(6);

    await openPhone(page, "dashpay-connected-apps", "light", "", os(info.project.name));
    await page.evaluate(() => {
      for (const app of window.__dwFixture!.world.connectedApps ?? [])
        for (const key of app.keys)
          if (key.scope.kind === "group") key.scope = { kind: "group", group: { ...key.scope.group, documentTypes: [{ contract: key.scope.group.contracts[1], documentType: "like" }], tokens: [{ contract: key.scope.group.contracts[0], position: 0 }] } };
    });
    await fromMore(page, "settings-advanced");
    await page.getByTestId("connected-apps-card").getByTestId("connected-app-key-details").first().tap();
    const details = page.getByTestId("connected-app-key-details-sheet");
    await expect(details.getByTestId("connect-group-tokens")).toContainText("Position 0");
    await settle(page);
    expect(await copiesWhole(details)).toBe(6);
  });

  test("C2-11 a contact's page has no frame round its header: no ring, no shadow, no fill", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
    const header = page.locator("section.contact-detail");
    await header.waitFor();
    expect(await header.evaluate((e) => ({ shadow: getComputedStyle(e).boxShadow, fill: getComputedStyle(e).backgroundColor }))).toEqual({ shadow: "none", fill: "rgba(0, 0, 0, 0)" });
  });

  test("C2-29 a refresh over the contacts list moves nothing: the groups stay where they were, the status is for assistive tech", async ({ page }, info) => {
    const firstTitle = async (scenario: string) => {
      await openPhone(page, scenario, "light", "", os(info.project.name));
      await tab(page, "contacts");
      const title = page.locator(".contacts-group-title").first();
      await title.waitFor();
      await settle(page);
      return (await title.boundingBox())!.y;
    };
    const still = await firstTitle("dashpay-registered");
    const refreshing = await firstTitle("dashpay-contacts-refreshing");
    await expect(page.getByTestId("contacts-updating-line")).toHaveText("Updating contacts…");
    await expect(page.getByTestId("contacts-updating-line")).toHaveAttribute("role", "status");
    expect(Math.abs(refreshing - still)).toBeLessThanOrEqual(0.5);
  });

  test("C2-31 B2-32 Top up: Other is a priced option's height, its label centred; its amount on the shared amount row; the review says no empty sentence and never starts a line with ·", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    await page.getByTestId("profile-top-up").tap();
    await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "amount");
    await settle(page);
    const option = async (id: string) =>
      page.getByTestId(id).evaluate((el) => {
        const r = el.getBoundingClientRect();
        const label = el.querySelector(".topup-choice-amount")!.getBoundingClientRect();
        return { height: r.height, above: label.top - r.top, below: r.bottom - label.bottom };
      });
    const preset = await option("topup-preset-5000000");
    const other = await option("topup-other");
    expect(Math.abs(other.height - preset.height), "Other is a priced option's height").toBeLessThanOrEqual(0.5);
    expect(Math.abs(other.above - other.below), "its label centred").toBeLessThanOrEqual(1);

    await page.getByTestId("topup-other").tap();
    const field = page.getByTestId("topup-other-field");
    await expect(field).toBeFocused();
    await expect(page.locator('[data-testid="topup-sheet"] .ph-amount-row').getByTestId("topup-other-field")).toHaveCount(1);
    if (info.project.name !== "iphone-chromium") await expect(field).toHaveAttribute("inputmode", "none");
    await field.fill("0.5");
    await expect(page.getByTestId("topup-next")).toBeEnabled();
    await expect(page.getByTestId("topup-other-buys")).toHaveText(/^≈ .+ contact requests · .+ profile updates$/);
    await expectReachable(page, page.getByTestId("topup-next"));

    await page.getByTestId("topup-next").tap();
    const adds = page.getByTestId("topup-adds");
    await adds.waitFor();
    await settle(page);
    await expect(page.getByTestId("topup-body")).not.toContainText("taken from your balance");
    // Which balance pays is the review's first row instead.
    await expect(page.getByTestId("topup-from")).toHaveText("FromDash");
    const lines = await adds.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      const lh = parseFloat(getComputedStyle(el).lineHeight);
      const tops: number[] = [];
      for (const r of range.getClientRects()) if (r.width > 0 && !tops.some((t) => Math.abs(t - r.top) < lh / 2)) tops.push(r.top);
      tops.sort((a, b) => a - b);
      // The first character of every line after the first.
      const starts: string[] = [];
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode())
        for (let i = 0; i < n.textContent!.length; i++) {
          if (n.textContent![i] === " ") continue;
          const one = document.createRange();
          one.setStart(n, i);
          one.setEnd(n, i + 1);
          const top = one.getBoundingClientRect().top;
          const line = tops.findIndex((t) => Math.abs(t - top) < lh / 2);
          if (line > 0 && starts.length < line) starts.push(n.textContent![i]);
        }
      return { count: tops.length, starts };
    });
    expect(lines.count, "two lines at most").toBeLessThanOrEqual(2);
    expect(lines.starts.filter((c) => c === "·"), "no line starts with a separator").toEqual([]);
  });

  test("C-64 while the username is created a phone that cannot notify shows no button that only leaves", async ({ page }, info) => {
    await openPhone(page, "dashpay-registering", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "progress");
    await expect(page.getByTestId("registration-screen").locator(".registration-actions button")).toHaveCount(0);
    await expect(page.getByTestId("registration-screen").locator(".registration-actions")).toBeHidden();
  });

  test("C-19 My profile with low credits: the balance shows whole on one line, its note under the list, the rows on the shared spec", async ({ page }, info) => {
    await openPhone(page, "dashpay-low-credits", "light", "", os(info.project.name));
    await fromMore(page, "profile");
    const rows = page.getByTestId("profile-rows");
    await rows.scrollIntoViewIfNeeded();
    await settle(page);
    const value = page.getByTestId("profile-balance-row").locator(".ph-item-value");
    const fit = await value.evaluate((el) => ({ cut: el.scrollWidth > el.clientWidth + 1, lines: Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight)) }));
    expect(fit).toEqual({ cut: false, lines: 1 });
    await expect(page.getByTestId("profile-balance-row").locator(".ph-item-note")).toHaveCount(0);
    await expect(page.getByTestId("profile-balance-note")).toBeVisible();
    expectGroupedRows(await groupedRows(rows));
  });

  for (const scale of ["1", "1.3"])
    test(`My profile's balance row keeps a large figure whole and its chevron inside the row (text ${scale})`, async ({ page }, info) => {
      await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`, os(info.project.name));
      // 12,345.6789 tDASH of credits (1,000 credits a duff).
      await page.evaluate(() => {
        for (const i of window.__dwFixture!.world.dashpay!.identities) i.balance = "1234567890000000";
      });
      await fromMore(page, "profile");
      const row = page.getByTestId("profile-balance-row");
      await row.scrollIntoViewIfNeeded();
      await settle(page);
      const m = await row.evaluate((el) => {
        const box = (e: Element | null) => e!.getBoundingClientRect();
        const r = box(el);
        const v = el.querySelector(".ph-item-value")!;
        const figure = v.querySelector("bdi")!;
        // The figure: its first text up to the space before the unit, as one range.
        const text = figure.textContent ?? "";
        const range = document.createRange();
        range.setStart(figure.firstChild!, 0);
        range.setEnd(figure.firstChild!, text.lastIndexOf(" "));
        const lines = new Set([...range.getClientRects()].map((x) => Math.round(x.top))).size;
        return { row: { left: r.left, right: r.right }, value: { left: box(v).left, right: box(v).right }, chevron: { left: box(el.querySelector(".ph-item-chevron")).left, right: box(el.querySelector(".ph-item-chevron")).right }, text, lines, cut: v.scrollWidth > v.clientWidth + 1 };
      });
      expect(m.text).toMatch(/^12\D?345\.\d+ tDASH$/);
      expect(m.lines, "the figure on one line").toBe(1);
      expect(m.cut, "nothing of the value cut").toBe(false);
      expect(m.chevron.right, "the chevron inside the row").toBeLessThanOrEqual(m.row.right + 0.5);
      expect(m.value.right, "the value before the chevron").toBeLessThanOrEqual(m.chevron.left + 0.5);
    });

  test("Notifications' event rows are drawn as on main: one line at the callout size, the New row tinted", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    // The bell is Home's.
    await page.getByTestId("compact-bell").tap();
    await page.locator(".page-notifications .bell-row.is-new").first().waitFor();
    await settle(page);
    const rows = await page.locator(".page-notifications .bell-row:not(.has-actions)").evaluateAll((list) =>
      list.map((row) => {
        const title = row.querySelector(".bell-row-title")!;
        const s = getComputedStyle(title);
        return { text: title.textContent, size: s.fontSize, lines: Math.round(title.getBoundingClientRect().height / parseFloat(s.lineHeight)), fill: getComputedStyle(row).backgroundColor, isNew: row.classList.contains("is-new") };
      }),
    );
    const callout = await page.evaluate(() => {
      const probe = document.createElement("span");
      probe.style.fontSize = "var(--dw-type-callout-size)";
      document.body.append(probe);
      const size = getComputedStyle(probe).fontSize;
      probe.remove();
      return size;
    });
    const one = rows.find((r) => r.text?.includes("sent you a payment"))!;
    expect(one.size).toBe(callout);
    // One line on a 390 pt phone, as on main (a 360 one wraps it on main too).
    if (page.viewportSize()!.width >= 390) expect(one.lines, one.text ?? "").toBe(1);
    const fresh = rows.find((r) => r.isNew)!;
    const seen = rows.find((r) => !r.isNew)!;
    expect(fresh.fill, "the New row's tint").not.toBe(seen.fill);
  });

  test("C-55 a contact request's page offers two answers, Accept and Ignore, side by side and equal", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("contacts-group-requests").getByTestId("contact-row").filter({ hasText: "heidi" }).tap();
    const buttons = page.getByTestId("contact-pane-actions").locator("button");
    await expect(buttons).toHaveCount(2);
    const boxes = await buttons.evaluateAll((list) => list.map((b) => ({ id: b.dataset.testid, top: Math.round(b.getBoundingClientRect().top), width: Math.round(b.getBoundingClientRect().width) })));
    expect(boxes.map((b) => b.id)).toEqual(["contact-accept", "contact-ignore"]);
    expect(boxes[0].top).toBe(boxes[1].top);
    expect(Math.abs(boxes[0].width - boxes[1].width)).toBeLessThanOrEqual(1);
    // Set as every 50 pt button is (Withdraw's, Join's): the large button's type.
    const large = await page.evaluate(() => {
      const b = document.createElement("button");
      b.className = "dash-button dash-button-large";
      document.body.append(b);
      const s = getComputedStyle(b);
      const type = `${s.fontSize}/${s.fontWeight}`;
      b.remove();
      return type;
    });
    for (const b of await buttons.all()) expect(await b.evaluate((el) => `${getComputedStyle(el).fontSize}/${getComputedStyle(el).fontWeight}`)).toBe(large);
  });

  test("C-56 a contact's page names them in the top bar once their name has scrolled under it", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
    const heading = page.locator("#contact-detail-name");
    await heading.waitFor();
    const title = page.getByTestId("compact-title");
    await expect(title).toHaveText("");
    const scroll = (by: number) =>
      heading.evaluate((el, by) => {
        let e: HTMLElement | null = el.parentElement;
        while (e && !(e.scrollHeight > e.clientHeight + 1 && /(auto|scroll)/.test(getComputedStyle(e).overflowY))) e = e.parentElement;
        (e ?? (document.scrollingElement as HTMLElement)).scrollTop += by;
      }, by);
    await scroll(400);
    await expect(title).toHaveText("Bob Builder");
    await scroll(-400);
    await expect(title).toHaveText("");
  });

  test("C-20 My profile's Edit is the top bar's trailing action, as iOS puts it", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await fromMore(page, "profile");
    const edit = page.getByTestId("compact-topbar").getByTestId("profile-edit");
    await expect(edit).toHaveText("Edit");
    await expect(edit).toHaveAccessibleName("Edit profile");
    await expectReachable(page, edit);
    await expect(page.getByTestId("profile-header").locator(".my-code-edit")).toHaveCount(0);
    await edit.tap();
    await expect(page.getByTestId("edit-profile-sheet")).toBeVisible();
  });

  test("C-22 Change picture lists its sources as the Settings sheets' action rows", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await fromMore(page, "profile");
    await page.getByTestId("profile-edit").tap();
    await page.getByTestId("edit-profile-change").tap();
    const sheet = page.getByTestId("edit-profile-change-sheet");
    await expect(sheet).toBeVisible();
    await settle(page);
    expectGroupedRows(await groupedRows(sheet));
    const colours = await sheet.locator(".ph-item:not(.is-destructive) .ph-item-title").evaluateAll((list) => list.map((e) => getComputedStyle(e).color));
    const primary = await page.evaluate(() => {
      const p = document.createElement("span");
      p.style.color = "var(--dw-role-text-primary)";
      document.body.append(p);
      const c = getComputedStyle(p).color;
      p.remove();
      return c;
    });
    expect(colours.length).toBeGreaterThan(0);
    for (const c of colours) expect(c, "primary text, not a link").toBe(primary);
  });

  test("C-21 Edit profile: one full-width Save, the sheet's × instead of Cancel", async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await fromMore(page, "profile");
    await page.getByTestId("profile-edit").tap();
    const footer = await page.getByTestId("edit-profile-sheet").locator(".sheet-actions").last().evaluate((bar) => {
      const r = bar.getBoundingClientRect();
      return [...bar.querySelectorAll<HTMLElement>(".dash-button")].filter((b) => b.getClientRects().length > 0).map((b) => {
        const x = b.getBoundingClientRect();
        return { id: b.dataset.testid, width: Math.round(x.width), barWidth: Math.round(r.width), height: Math.round(x.height) };
      });
    });
    expect(footer.map((b) => b.id)).toEqual(["edit-profile-save"]);
    expect(footer[0].width).toBe(footer[0].barWidth);
    expect(footer[0].height).toBeGreaterThanOrEqual(50);
    await page.locator('[data-testid="edit-profile-sheet"] .sheet-close').tap();
    await expect(page.getByTestId("edit-profile-sheet")).toHaveCount(0);
  });

  for (const scale of ["1", "1.3"])
    test(`C-11 C-57 D-37 D-38 Contacts and the bell share one grid, titles above their cards, rows centred (text ${scale})`, async ({ page }, info) => {
      await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`, os(info.project.name));
      await page.evaluate(() => {
        for (const c of window.__dwFixture!.world.dashpay!.contacts) if (c.summary.username === "grace") c.summary.displayName = "Maximiliana Wolfeschlegel-Steinhausen";
      });
      await tab(page, "contacts");
      await page.getByTestId("contact-row").first().waitFor();
      await settle(page);
      const contacts = await grid(page, ".contacts-list .tx-group-rows > li");
      expectRowsCentred(await rowCentres(page.locator(".contacts-list"), ".tx-group-rows > li", CONTACT_ROW));
      await titlesAbove(page);
      await tab(page, "home");
      await page.getByTestId("compact-bell").tap();
      await page.locator(".page-notifications .bell-row").first().waitFor();
      await settle(page);
      const bell = await grid(page, ".page-notifications .notifications .bell-row.has-actions");
      expectRowsCentred(await rowCentres(page.getByTestId("notifications").last(), ".bell-row", BELL_ROW));
      await titlesAbove(page);
      expect(bell[0], "a request reads the same in both inboxes").toEqual(contacts[0]);
      expect(bell[1], "a long name too").toEqual(contacts[1]);
      for (const r of [...contacts, ...bell]) {
        expect(r.avatar, "avatar at the card's inset").toBe(32);
        expect(r.text, "text after the avatar").toBe(88);
        expect(r.lines, "a name takes two lines at most").toBeLessThanOrEqual(2);
        if (r.rule !== null) expect(r.rule, "hairline from the text").toBe(88);
      }
    });
});

/** Each request or contact row's grid: where its avatar, text, hairline and first action start, and its title's type. */
async function grid(page: Page, rows: string) {
  return page.locator(rows).evaluateAll((list) =>
    list
      .filter((li) => li.getBoundingClientRect().height > 0)
      .map((li) => {
        const x = (s: string) => {
          const e = li.querySelector(s);
          return e ? Math.round(e.getBoundingClientRect().left) : null;
        };
        const name = li.querySelector(".contact-row-name, .bell-row-title")!;
        const title = getComputedStyle(name);
        const before = getComputedStyle(li, "::before");
        return {
          avatar: x(".contact-avatar"),
          text: x(".contact-row-name, .bell-row-title"),
          action: x(".contact-row-actions .dash-button"),
          rule: before.content === "none" || before.content === "" ? null : Math.round(li.getBoundingClientRect().left + parseFloat(before.left)),
          type: `${title.fontSize}/${title.fontWeight}/${title.lineHeight}`,
          lines: Math.round(name.getBoundingClientRect().height / parseFloat(title.lineHeight)),
        };
      }),
  );
}

/** Every group's title sits above its card, never inside it. */
async function titlesAbove(page: Page) {
  const pairs = await page.locator(".ph-section").evaluateAll((list) =>
    list
      .filter((s) => s.getBoundingClientRect().height > 0)
      .map((s) => {
        const title = s.querySelector(".ph-group-title")!.getBoundingClientRect();
        const card = s.querySelector(".ph-group");
        return { title: title.bottom, card: card ? card.getBoundingClientRect().top : Infinity, inside: !!card?.contains(s.querySelector(".ph-group-title")) };
      }),
  );
  expect(pairs.length).toBeGreaterThan(0);
  for (const p of pairs) {
    expect(p.inside).toBe(false);
    expect(p.title).toBeLessThanOrEqual(p.card);
  }
}

/** Opens the balance row's Withdraw or Top up sheet on My profile. */
async function balanceSheet(page: Page, row: "profile-top-up" | "profile-withdraw") {
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId(row).tap();
}

async function confirm(target: Locator) {
  await expect(target).toBeVisible({ timeout: 20_000 });
  await armed(target);
  await expect(target).toBeEnabled({ timeout: 20_000 });
  await target.tap();
}

test.describe("DashPay sheets after the shared sheet rules", () => {
  test("B-91 Withdraw: the form and a refusal close by the × alone; Back stays where it does something else", async ({ page }, info) => {
    await openPhone(page, "dashpay-withdraw-lost", "light", "&unlock=pin-nobio", os(info.project.name));
    await balanceSheet(page, "profile-withdraw");
    const sheet = page.getByTestId("withdraw-sheet");
    await expect(page.getByTestId("withdraw-next")).toBeVisible();
    await settle(page);
    await expect(page.getByTestId("withdraw-cancel")).toBeHidden();
    await expect(sheet.getByRole("button", { name: "Cancel", exact: true })).toHaveCount(0);
    expect(await targetMisses(sheet.locator(".sheet-close"), targetSize(info))).toEqual([]);
    await sheet.locator(".sheet-close").tap();
    await expect(sheet).toHaveCount(0);
    await page.getByTestId("profile-withdraw").tap();
    await page.getByTestId("withdraw-next").tap();
    await expect(page.getByTestId("withdraw-back")).toBeVisible();
    await confirm(page.getByTestId("withdraw-go"));
    await tapPin(page, "grant-sheet-pin");
    await expect(page.getByTestId("withdraw-refusal")).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId("withdraw-close")).toBeHidden();
    await expect(sheet.locator(".sheet-actions")).toBeHidden();
    await sheet.locator(".sheet-close").tap();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByTestId("profile-withdraw-unconfirmed")).toBeVisible();
  });
});

/** Join's fee step: the cost card, its one line, Details, From and Pay, each as a box. */
const COST_PARTS = {
  card: "[data-testid=registration-offer]",
  line: ".registration-offer-line",
  details: "[data-testid=registration-cost-details]",
  from: "[data-testid=registration-source]",
  pay: "[data-testid=registration-pay]",
};
type Box = { top: number; bottom: number; left: number; right: number };

async function costParts(page: Page): Promise<Record<keyof typeof COST_PARTS, Box>> {
  await page.locator(COST_PARTS.card).first().waitFor();
  await settle(page);
  return page.evaluate((parts) => {
    const out: Record<string, Box> = {};
    for (const [name, sel] of Object.entries(parts)) {
      const r = document.querySelector(sel)!.getBoundingClientRect();
      out[name] = { top: r.top, bottom: r.bottom, left: r.left, right: r.right };
    }
    return out as Record<keyof typeof parts, Box>;
  }, COST_PARTS);
}

function expectSameParts(a: Record<string, Box>, b: Record<string, Box>, what: string) {
  for (const name of Object.keys(a))
    for (const edge of ["top", "bottom", "left", "right"] as const) expect(Math.abs(a[name][edge] - b[name][edge]), `${what}: ${name} ${edge}`).toBeLessThanOrEqual(0.5);
}

async function joinFee(page: Page) {
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("satoshi42");
  await page.getByText("Username available").waitFor();
  await page.getByTestId("registration-next").tap();
  const decline = page.getByTestId("instant-offer-decline");
  await expect(decline.or(page.getByTestId("registration-cost-details")).first()).toBeVisible();
  if (await decline.isVisible()) await decline.tap();
  await page.getByTestId("registration-source").waitFor();
}

async function payFrom(page: Page, source: "core" | "platform" | "shielded") {
  await page.getByTestId("registration-source").tap();
  const sheet = page.getByTestId("registration-source-sheet");
  await sheet.getByTestId(`pay-with-${source}`).tap();
  await expect(sheet).toHaveCount(0);
}

test.describe("Join's cost card", () => {
  for (const scale of [1, 1.3])
    test(`one shape for Dash, Platform and Shielded, with or without a value in a currency (text ×${scale})`, async ({ page }, info) => {
      test.setTimeout(90_000);
      let first: Record<string, Box> | null = null;
      for (const scenario of ["dashpay-no-identity", "fiat-testnet-joining"]) {
        await openPhone(page, scenario, "light", scale === 1 ? "" : `&textScale=${scale}`, os(info.project.name));
        await joinFee(page);
        await expect(page.getByTestId("registration-source")).toContainText("From");
        let current = "shielded";
        for (const source of ["shielded", "core", "platform", "shielded"] as const) {
          if (source !== current) await payFrom(page, source);
          current = source;
          const parts = await costParts(page);
          // The amount is one line whatever its length.
          const amount = page.locator(".registration-offer-line > .registration-fee-amount");
          expect(await amount.evaluate((e) => Math.round(e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight)))).toBe(1);
          if (scenario === "fiat-testnet-joining") await expect(page.locator(".registration-offer-fiat-slot .fiat-line")).toBeVisible();
          if (!first) first = parts;
          else expectSameParts(first, parts, `${scenario} ${source}`);
        }
      }
    });

  test("Details opens its parts in a sheet: nothing on the step moves, and Dash's line stays the total", async ({ page }, info) => {
    await openPhone(page, "fiat-testnet-joining", "light", "", os(info.project.name));
    await joinFee(page);
    await payFrom(page, "core");
    const before = await costParts(page);
    const total = page.locator(".registration-offer-line");
    await expect(total).toBeVisible();
    await expect(total.locator(".registration-offer-label")).toHaveText("Total");
    await expect(total.getByTestId("registration-fee")).toBeVisible();
    await page.getByTestId("registration-cost-details").tap();
    const sheet = page.getByTestId("registration-cost-details-sheet");
    await expect(sheet.getByTestId("registration-network-fee")).toBeVisible();
    expectSameParts(before, await costParts(page), "Details open");
    await sheet.locator(".sheet-close").tap();
    await expect(sheet).toHaveCount(0);
    expectSameParts(before, await costParts(page), "Details closed");
  });
});
