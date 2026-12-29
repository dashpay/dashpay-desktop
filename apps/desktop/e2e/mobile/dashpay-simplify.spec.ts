import { expect, test, type Page } from "./base";
import { deliverConnect } from "../connect";
import { IDENTITY } from "../../src/fixture/dashpay";
import { fromMore, openPhone, settle, tab } from "./phone";

// The DashPay tab on a phone keeps one way to each place: no profile card and no bell over the
// contacts (the avatar and More's card open My Profile; the tab's badge and Contact requests say
// what the bell would). A contact's page has one button, Pay; Send tip is in its top bar's ⋯, and
// its payments' filter is an icon by the heading, which names what is shown while it is on.
// My Profile leaves connecting an app to Settings ▸ Advanced ▸ Connected apps.

const LANGS = ["en", "es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"] as const;
const MORE_ACTIONS: Record<(typeof LANGS)[number], string> = {
  en: "More actions", es: "Más acciones", "pt-BR": "Mais ações", de: "Weitere Aktionen", fr: "Plus d’actions", it: "Altre azioni",
  pl: "Więcej działań", uk: "Інші дії", ru: "Другие действия", tr: "Diğer işlemler", "zh-Hans": "更多操作", ja: "その他の操作", ko: "추가 작업", ar: "إجراءات أخرى",
};
/** A DPNS label's longest: 63 characters, hyphens allowed. */
const LONG = "a-very-long-dashpay-username-that-runs-to-sixty-three-chars-xyz";

async function openContact(page: Page, name: string, scenario = "dashpay-registered", extra = "") {
  await openPhone(page, scenario, "light", extra);
  await tab(page, "contacts");
  await page.getByTestId("contact-row").filter({ hasText: name }).first().tap();
  await expect(page.locator(".pushed-pane")).toBeVisible();
  await settle(page);
}

test("the DashPay tab: the avatar, the title and +, then search; no profile card and no bell", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await expect(page.getByTestId("compact-bell")).toBeVisible();
  await tab(page, "contacts");
  await page.getByTestId("contacts-groups").waitFor();
  await expect(page.getByTestId("compact-bell")).toHaveCount(0);
  await expect(page.getByTestId("contacts-own-profile")).toHaveCount(0);
  await expect(page.getByTestId("contacts-me")).toHaveCount(0);
  await expect(page.getByTestId("contacts-add")).toBeVisible();
  await page.getByTestId("compact-profile").tap();
  await expect(page.getByTestId("page-profile")).toBeVisible();
});

test("two wallets: the bar shows the wallet switcher, and My Profile is still one tap from More's card", async ({ page }) => {
  await openPhone(page, "dashpay-two-wallets");
  await tab(page, "contacts");
  await page.getByTestId("contacts-groups").waitFor();
  await expect(page.getByTestId("compact-profile")).toHaveCount(0);
  await expect(page.getByTestId("contacts-own-profile")).toHaveCount(0);
  await expect(page.getByTestId("contacts-me")).toHaveCount(0);
  await tab(page, "more");
  await page.getByTestId("more-profile").tap();
  await expect(page.getByTestId("page-profile")).toBeVisible();
});

test("a waiting contact request is still announced without the bell: the tab's badge and Contact requests (N)", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await expect(page.getByTestId("tab-contacts-badge")).toHaveText("2");
  await tab(page, "contacts");
  await expect(page.getByTestId("compact-bell")).toHaveCount(0);
  await expect(page.getByTestId("contacts-group-requests")).toContainText("Contact requests (2)");
  await expect(page.getByTestId("contacts-group-requests").getByTestId("contact-row")).toHaveCount(2);
});

test("the tab's top stays put while the contacts and their requests arrive late", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&hold=dashpay_contacts");
  await tab(page, "contacts");
  await page.getByTestId("contacts-add").waitFor();
  await settle(page);
  await page.evaluate(() => {
    const w = window as unknown as { __top: string[]; __topRun: boolean };
    w.__top = [];
    w.__topRun = true;
    const ids = ["contacts-add", "contacts-search", "contacts-sort"];
    const sample = () => {
      const title = document.querySelector('[data-testid="page-contacts"] h1');
      const boxes = [title, ...ids.map((id) => document.querySelector(`[data-testid="${id}"]`))].map((e) => {
        const r = e?.getBoundingClientRect();
        return r ? `${Math.round(r.left)},${Math.round(r.top)},${Math.round(r.width)},${Math.round(r.height)}` : "none";
      });
      w.__top.push(boxes.join("|"));
      if (w.__topRun) requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  });
  // Held, the list has not come: the top is drawn alone, sampled for a few frames.
  await expect(page.getByTestId("contacts-group-requests")).toHaveCount(0);
  await page.waitForFunction(() => (window as unknown as { __top: string[] }).__top.length >= 3);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_contacts"));
  await expect(page.getByTestId("contacts-group-requests")).toBeVisible();
  await settle(page);
  const after = await page.evaluate(() => (window as unknown as { __top: string[] }).__top.length);
  await page.waitForFunction((n) => (window as unknown as { __top: string[] }).__top.length >= n + 3, after);
  const frames = await page.evaluate(() => {
    const w = window as unknown as { __top: string[]; __topRun: boolean };
    w.__topRun = false;
    return w.__top;
  });
  expect(frames.length).toBeGreaterThan(2);
  expect(frames[0]).not.toContain("none");
  expect([...new Set(frames)]).toEqual([frames[0]]);
});

test("a contact's page: Pay is its one button, and Send tip is in the top bar's ⋯", async ({ page }) => {
  await openContact(page, "Bob Builder");
  const actions = page.getByTestId("contact-pane-actions");
  await expect(actions.getByRole("button")).toHaveCount(1);
  await expect(actions.getByTestId("contact-pay")).toBeVisible();
  await expect(page.getByTestId("send-tip")).toHaveCount(0);
  const more = page.getByTestId("contact-more");
  await expect(more).toHaveAccessibleName("More actions");
  const box = (await more.boundingBox())!;
  expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
  await more.tap();
  // Send tip opens Send to their username: no sheet of addresses to choose from.
  await page.getByTestId("contact-more-tip").tap();
  await expect(page.getByTestId("pay-recipient-note")).toContainText("@bob receives this");
  await expect(page.getByTestId("pay-payee")).toContainText("bob");
  await expect(page.getByTestId("tip-sheet")).toHaveCount(0);
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("contact-pane-actions")).toBeVisible();
  // Back on the list, the ⋯ goes with the page.
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("contacts-groups")).toBeVisible();
  await expect(page.getByTestId("contact-more")).toHaveCount(0);
});

// A tapped notification opens another contact while Bob's ⋯ menu is open: the menu goes with Bob, and
// Carol's page starts with nothing open.
test("a notification opening another contact closes the ⋯'s menu for the one before", async ({ page }) => {
  await openContact(page, "Bob Builder");
  await page.getByTestId("contact-more").tap();
  await expect(page.getByTestId("contact-more-tip")).toBeVisible();
  const sends = () => page.evaluate(() => Object.keys(window.__dwFixture!.world.send.sent).length + Object.keys(window.__dwFixture!.world.send.prepared).length);
  const before = await sends();
  await page.evaluate((carol) => {
    const f = window.__dwFixture!;
    f.shellEvent({ kind: "open", target: { kind: "contact", walletId: f.world.wallets[0].summary.walletId, contact: carol } });
  }, IDENTITY.carol);
  await expect(page.locator("#contact-detail-name")).toHaveText("Carol");
  await settle(page);
  await expect(page.locator(".contact-more .dropdown-menu")).toHaveCount(0);
  expect(await sends(), "nothing prepared or sent").toBe(before);
  const more = page.getByTestId("contact-more");
  await expect(more).toHaveAttribute("aria-expanded", "false");
  await more.tap();
  await page.getByTestId("contact-more-tip").tap();
  await expect(page.getByTestId("pay-payee")).toContainText("carol");
});

test("a contact request's page has no ⋯: Send tip is for contacts", async ({ page }) => {
  await openContact(page, "heidi");
  await expect(page.getByTestId("contact-accept")).toBeVisible();
  await expect(page.getByTestId("contact-more")).toHaveCount(0);
});

// Every language at the smallest phone and the largest text, with a 63-character name: the ⋯ keeps
// its name and its 44 pt, on screen, and the bar keeps one line once the name has moved into it.
for (const lang of LANGS)
  test(`${lang}: the ⋯ is named, 44 pt and on screen beside a 63-character name, 360×640 at text ×1.3`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "dashpay-registered", "light", `&lang=${lang}&textScale=1.3`);
    await page.evaluate((name) => {
      const bob = window.__dwFixture!.world.dashpay!.contacts.find((c) => c.summary.username === "bob")!;
      bob.summary.username = name;
      bob.summary.displayName = null;
    }, LONG);
    await tab(page, "contacts");
    await page.getByTestId("contact-row").filter({ hasText: LONG }).first().tap();
    await expect(page.locator(".pushed-pane")).toBeVisible();
    await settle(page);
    const bar = page.getByTestId("compact-topbar");
    const barHeight = (await bar.boundingBox())!.height;
    // Scrolled down, the bar names the contact.
    await page.getByTestId("contact-activity").evaluate((el) => {
      for (let p = el.parentElement; p; p = p.parentElement) if (p.scrollHeight > p.clientHeight + 4 && getComputedStyle(p).overflowY !== "visible") p.scrollTop = p.scrollHeight;
    });
    await expect(page.getByTestId("compact-title")).toContainText(LONG.slice(0, 8));
    await settle(page);
    const more = page.getByTestId("contact-more");
    await expect(more).toHaveAccessibleName(MORE_ACTIONS[lang]);
    const box = (await more.boundingBox())!;
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(360);
    expect((await bar.boundingBox())!.height).toBe(barHeight);
    const title = await page.getByTestId("compact-title").evaluate((el) => {
      const style = getComputedStyle(el);
      return { height: el.getBoundingClientRect().height, line: parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.3 };
    });
    expect(title.height).toBeLessThan(title.line * 1.6);
  });

test("the payments' filter: an icon by the heading, which names Sent or Received while it is on", async ({ page }) => {
  await openContact(page, "Bob Builder");
  const open = page.getByTestId("contact-activity-filter-open");
  const chosen = page.getByTestId("contact-activity-chosen");
  await expect(open).toHaveAccessibleName("Show payments");
  await expect(chosen).toHaveText("");
  await expect(page.getByTestId("contact-activity-filter")).toHaveCount(0);
  const box = (await open.boundingBox())!;
  expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
  await open.tap();
  await page.getByTestId("contact-activity-filter-sent").tap();
  await expect(page.getByTestId("contact-activity-filter-sheet")).toHaveCount(0);
  await expect(chosen).toHaveText("Sent");
  await expect(open).toHaveAccessibleName("Show payments: Sent");
  await expect(open).toHaveAttribute("data-active", "true");
  // The word is part of the one button, inside its hit area: what looks tappable is.
  const word = (await chosen.boundingBox())!;
  const button = (await open.boundingBox())!;
  expect(word.x).toBeGreaterThanOrEqual(button.x - 0.5);
  expect(word.x + word.width).toBeLessThanOrEqual(button.x + button.width + 0.5);
  expect(button.height).toBeGreaterThanOrEqual(44);
  await chosen.tap();
  await expect(page.getByTestId("contact-activity-filter-sheet")).toBeVisible();
  await page.getByTestId("contact-activity-filter-sent").tap();
  await expect(page.getByTestId("contact-activity-filter-sheet")).toHaveCount(0);
  await expect(page.getByTestId("contact-activity-row").first()).toContainText("Sent");
  await expect(page.getByTestId("contact-activity-row").filter({ hasText: "Received" })).toHaveCount(0);
  await open.tap();
  await page.getByTestId("contact-activity-filter-all").tap();
  await expect(chosen).toHaveText("");
  await expect(open).toHaveAccessibleName("Show payments");
  // The filter lasts the visit, as main's did: the page opened again shows every payment.
  await open.tap();
  await page.getByTestId("contact-activity-filter-received").tap();
  await expect(chosen).toHaveText("Received");
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(".pushed-pane")).toHaveCount(0);
  await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
  await expect(page.getByTestId("contact-activity-chosen")).toHaveText("");
});

// Turning the filter on or off moves nothing: the heading's row keeps its height and place, and the
// name it shows is whole, in every language at the smallest phone and the largest text.
for (const lang of LANGS)
  test(`${lang}: the filter's heading row holds still and says its choice whole, 360×640 at text ×1.3`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openContact(page, "Bob Builder", "dashpay-registered", `&lang=${lang}&textScale=1.3`);
    const head = page.locator(".contact-activity-head");
    const measure = async () => {
      await settle(page);
      const r = (await head.boundingBox())!;
      const whole = await page.getByTestId("contact-activity-chosen").evaluate((el) => el.scrollWidth <= el.clientWidth + 0.5);
      const button = (await page.getByTestId("contact-activity-filter-open").boundingBox())!;
      return { top: Math.round(r.y * 10) / 10, height: Math.round(r.height * 10) / 10, whole, inside: button.x >= 0 && button.x + button.width <= 360 };
    };
    const all = await measure();
    expect(all.inside).toBe(true);
    for (const choice of ["sent", "received", "all"] as const) {
      await page.getByTestId("contact-activity-filter-open").tap();
      await page.getByTestId(`contact-activity-filter-${choice}`).tap();
      await expect(page.getByTestId("contact-activity-filter-sheet")).toHaveCount(0);
      expect(await measure(), choice).toEqual(all);
    }
  });

test("My Profile has no Connect an app; More's search finds it on Connected apps, whose button opens it", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  await page.getByTestId("profile-rows").waitFor();
  await expect(page.getByTestId("profile-connect-app")).toHaveCount(0);
  await expect(page.getByTestId("profile-tokens-row")).toBeVisible();
  await expect(page.getByTestId("profile-tips")).toBeVisible();
  await tab(page, "more");
  await page.getByTestId("more-search").fill("Connect an app");
  const results = page.getByTestId("more-results");
  await expect(results.getByTestId("more-find-connect-app")).toHaveCount(1);
  await results.getByTestId("more-find-connect-app").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Advanced");
  await expect(page.getByTestId("connected-apps-card")).toBeInViewport();
  await page.getByTestId("connected-apps-connect").tap();
  await expect(page.getByTestId("connect-app-sheet")).toBeVisible();
});

test("a sign-in link still opens its sheet on a phone, with no profile row in the way", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await deliverConnect(page, "ok");
  await expect(page.getByTestId("connect-sheet")).toBeVisible();
});

// A search result for a card a screen down a phone's Advanced (Connected apps, Network) lands with
// the card in view, cold (Settings not yet opened) and on a slow engine, and holds it there while what
// sits above it fills in. Every drawn frame is sampled after the page's own frame work, from the tap
// until a second after the page comes to rest: the card's top, once drawn, is on screen and never moves.
for (const [query, result, card] of [
  ["Connect an app", "more-find-connect-app", "connected-apps-card"],
  ["Network", "more-find-network", "settings-network"],
] as const)
  for (const extra of ["", "&delay=400"])
    test(`${query}'s search result lands on its card and holds it (${extra ? "slow engine" : "cold"})`, async ({ page }) => {
      await openPhone(page, "dashpay-registered", "light", extra);
      await tab(page, "more");
      await page.getByTestId("more-search").fill(query);
      const row = page.getByTestId("more-results").getByTestId(result);
      await row.waitFor();
      await page.evaluate((id) => {
        const w = window as unknown as { __land: (number | null)[]; __landRun: boolean };
        w.__land = [];
        w.__landRun = true;
        const loop = () =>
          requestAnimationFrame(() => {
            const el = document.querySelector(`[data-testid="${id}"]`);
            w.__land.push(el && el.getClientRects().length ? Math.round(el.getBoundingClientRect().top) : null);
            if (w.__landRun) setTimeout(loop, 0);
          });
        loop();
      }, card);
      await row.tap();
      await expect(page.getByTestId(card)).toBeVisible({ timeout: 15_000 });
      await settle(page);
      await page.waitForTimeout(1000);
      const tops = (await page.evaluate(() => {
        const w = window as unknown as { __land: (number | null)[]; __landRun: boolean };
        w.__landRun = false;
        return w.__land;
      })).filter((t): t is number => t !== null);
      const view = page.viewportSize()!.height;
      const bar = (await page.getByTestId("compact-topbar").boundingBox())!;
      expect(tops.length).toBeGreaterThan(10);
      expect(tops.filter((t) => t < bar.y + bar.height - 1 || t > view - 40), `tops ${[...new Set(tops)].join(", ")}`).toEqual([]);
      expect([...new Set(tops)], "the card never moves once drawn").toEqual([tops[0]]);
    });

// The filter's sheet is one language: its title and its choices are English in every locale, as the
// rest of a contact's Activity is (the ⋯'s name is translated).
test("in German the filter's sheet reads in one language: its title and its choices", async ({ page }) => {
  await openContact(page, "Bob Builder", "dashpay-registered", "&lang=de");
  await page.getByTestId("contact-activity-filter-open").tap();
  const sheet = page.getByTestId("contact-activity-filter-sheet");
  await expect(sheet.getByRole("heading")).toHaveText("Zahlungen anzeigen");
  await expect(sheet.getByRole("radio")).toHaveText(["Alle", "Gesendet", "Empfangen"]);
  await expect(page.getByTestId("contact-more")).toHaveAccessibleName("Weitere Aktionen");
});

// The landing ends: once the card rests, the page asks for no more frames (whole-pixel scrolling in
// WebKit at text ×1.3 cannot keep a correction alive), and on a screen too tall for the card to reach
// the top it rests where the page ends instead of pulling against it.
for (const [query, result, card, width, height, scale] of [
  ["Network", "more-find-network", "settings-network", 360, 640, "1.3"],
  ["Connect an app", "more-find-connect-app", "connected-apps-card", 360, 640, "1.3"],
  ["Connect an app", "more-find-connect-app", "connected-apps-card", 360, 1600, "1"],
] as const)
  test(`${query}'s landing ends and its card rests (${width}×${height}, text ×${scale})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`);
    await tab(page, "more");
    await page.getByTestId("more-search").fill(query);
    await page.evaluate(() => {
      const w = window as unknown as { __rafs: number };
      w.__rafs = 0;
      const own = window.requestAnimationFrame.bind(window);
      window.requestAnimationFrame = (cb) => {
        w.__rafs++;
        return own(cb);
      };
    });
    await page.getByTestId("more-results").getByTestId(result).tap();
    await expect(page.getByTestId(card)).toBeVisible();
    await settle(page);
    const rested = await page.getByTestId(card).evaluate((el) => el.getBoundingClientRect().top);
    // A second and a half after rest, then half a second counted.
    await page.waitForTimeout(1500);
    const before = await page.evaluate(() => (window as unknown as { __rafs: number }).__rafs);
    const scrollTops: number[] = [];
    for (let i = 0; i < 10; i++) {
      scrollTops.push(await page.getByTestId(card).evaluate((el) => Math.round(el.getBoundingClientRect().top)));
      await page.waitForTimeout(50);
    }
    const after = await page.evaluate(() => (window as unknown as { __rafs: number }).__rafs);
    expect(after - before, "frames asked for after rest").toBeLessThanOrEqual(2);
    expect([...new Set(scrollTops)]).toEqual([Math.round(rested)]);
    expect(rested).toBeLessThan(height - 40);
  });

// Connected apps is the last card on Advanced: on a phone it cannot reach the top and rests where the
// page ends. Its list is read after it is drawn; the answer (no apps, one, five) moves nothing: its
// loading line takes the box of the empty line, and a list grows the card downward from the same top
// (to within a sub-pixel the page's end rounds). Every painted frame is sampled from the tap until a second after the page rests, with the read held
// and answered once the card is drawn.
for (const [width, height, scale, apps] of [
  [360, 640, "1.3", 0],
  [390, 844, "1.3", 0],
  [360, 740, "1", 0],
  [360, 640, "1.3", 1],
  [360, 640, "1.3", 5],
] as const)
  test(`Connect an app lands and stays while its list is read (${width}×${height}, text ×${scale}, ${apps} app${apps === 1 ? "" : "s"})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, apps ? "dashpay-connected-apps" : "dashpay-registered", "light", `&textScale=${scale}&hold=app_connect_list`);
    if (apps)
      await page.evaluate((n) => {
        const w = window.__dwFixture!.world;
        const one = w.connectedApps![0];
        w.connectedApps = Array.from({ length: n }, (_, i) => ({ ...one, request: `${one.request.slice(0, -2)}${String(i).padStart(2, "0")}`, label: `App ${i + 1}` }));
      }, apps);
    await tab(page, "more");
    await page.getByTestId("more-search").fill("Connect an app");
    const row = page.getByTestId("more-results").getByTestId("more-find-connect-app");
    await row.waitFor();
    await page.evaluate(() => {
      const w = window as unknown as { __land: (number | null)[]; __landRun: boolean };
      w.__land = [];
      w.__landRun = true;
      const loop = () =>
        requestAnimationFrame(() => {
          const el = document.querySelector('[data-testid="connected-apps-card"]');
          w.__land.push(el && el.getClientRects().length ? el.getBoundingClientRect().top : null);
          if (w.__landRun) setTimeout(loop, 0);
        });
      loop();
    });
    await row.tap();
    await page.getByTestId("connected-apps-loading").waitFor();
    await settle(page);
    await page.evaluate(() => window.__dwFixture!.release("app_connect_list"));
    await expect(page.getByTestId(apps ? "connected-apps-list" : "connected-apps-empty")).toBeVisible();
    await settle(page);
    await page.waitForTimeout(1000);
    const tops = (await page.evaluate(() => {
      const w = window as unknown as { __land: (number | null)[]; __landRun: boolean };
      w.__landRun = false;
      return w.__land;
    })).filter((t): t is number => t !== null);
    const bar = (await page.getByTestId("compact-topbar").boundingBox())!;
    expect(tops.length).toBeGreaterThan(10);
    expect(tops.filter((t) => t < bar.y + bar.height - 1 || t > height - 40), `tops ${[...new Set(tops)].join(", ")}`).toEqual([]);
    // Less than one CSS pixel from first frame to last: the page's end rounds its scroll (sub-pixel only).
    expect(Math.max(...tops) - Math.min(...tops), `tops ${[...new Set(tops.map((t) => t.toFixed(2)))].join(", ")}`).toBeLessThan(1);
  });

// The ⋯ menu is the shared dropdown, which on a phone reveals its rows from the ⋯ as it opens, closes at once on a
// pick, and fades in place when dismissed, its closing list held (inert) in the bar. Every painted frame is read
// after layout: the list, whether it is closing, its box; the bar's stacking; what a tap would reach at the ⋯'s
// row and at points along the bar beside the list; the tip sheet; the contact shown.
const MORE_LIST = ".contact-more .dropdown-menu";
type MoreFrame = { list: number[] | null; closing: boolean; z: string; row: boolean | null; bar: string[]; sheet: boolean; name: string };

function watchMore(page: Page, frames = 30, events = ["pointerdown", "keydown", "dw-act"]) {
  return page.evaluate(
    ([frames, events]) => {
      const w = window as unknown as { __more: MoreFrame[]; __moreAt: number | null };
      w.__more = [];
      w.__moreAt = null;
      const mark = () => void (w.__moreAt ??= w.__more.length);
      for (const e of events) window.addEventListener(e, mark, { capture: true, once: true });
      const what = (el: Element | null) => (el ? (el.closest("[data-testid]")?.getAttribute("data-testid") ?? el.tagName) : "nothing");
      const snap = (): MoreFrame => {
        const l = document.querySelector(".contact-more .dropdown-menu");
        const cs = l && getComputedStyle(l);
        const r = l?.getBoundingClientRect();
        const shown = !!(l && cs && r && cs.visibility !== "hidden" && Number(cs.opacity) > 0);
        const bar = document.querySelector('[data-testid="compact-topbar"]')!;
        const b = bar.getBoundingClientRect();
        const item = l?.querySelector('[role="menuitem"]');
        let row: boolean | null = null;
        if (item && !l!.hasAttribute("data-closing")) {
          const ib = item.getBoundingClientRect();
          row = item.contains(document.elementFromPoint(ib.left + ib.width / 2, ib.top + ib.height / 2));
        }
        const points = [0.3, 0.4, 0.5].map((f) => what(document.elementFromPoint(b.left + b.width * f, b.top + b.height / 2)));
        return {
          list: shown ? [Math.round(r!.left), Math.round(r!.top), Math.round(r!.width), Math.round(r!.height)] : null,
          closing: !!l?.hasAttribute("data-closing"),
          z: getComputedStyle(bar).zIndex,
          row,
          bar: points,
          sheet: !!document.querySelector('[data-testid="tip-sheet"]'),
          name: document.querySelector("#contact-detail-name")?.textContent ?? "",
        };
      };
      const ro = new ResizeObserver((entries) => {
        for (const e of entries) {
          ro.unobserve(e.target);
          e.target.remove();
        }
        w.__more.push(snap());
      });
      let n = 0;
      const tick = () => {
        const probe = document.createElement("i");
        probe.style.cssText = "position:fixed;width:1px;height:1px;pointer-events:none";
        document.body.append(probe);
        ro.observe(probe);
        if (++n < frames) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    },
    [frames, events] as [number, string[]],
  );
}

async function moreFrames(page: Page, frames = 30) {
  await page.waitForFunction((n) => (window as unknown as { __more: unknown[] }).__more.length >= n, frames, { timeout: 30_000 });
  return page.evaluate(() => {
    const w = window as unknown as { __more: MoreFrame[]; __moreAt: number | null };
    return { before: w.__more.slice(0, w.__moreAt ?? 0), after: w.__more.slice(w.__moreAt ?? 0) };
  });
}

/** Bob's page at rest: the bar's stacking and what its points reach, with no list. */
async function moreAtRest(page: Page) {
  await openContact(page, "Bob Builder");
  await expect(page.locator("html")).not.toHaveAttribute("data-nav");
  await settle(page);
  await watchMore(page, 3);
  const { after } = await moreFrames(page, 3);
  return after.at(-1)!;
}

async function openMore(page: Page) {
  await page.getByTestId("contact-more").tap();
  await page.getByTestId("contact-more-tip").waitFor();
  await settle(page);
}

test("the ⋯ menu takes a tap on Send tip from its first frame, its bar raised over the page while it is drawn", async ({ page }) => {
  const rest = await moreAtRest(page);
  await watchMore(page);
  await page.getByTestId("contact-more").tap();
  const { after } = await moreFrames(page);
  const drawn = after.filter((f) => f.list);
  expect(drawn.length, "frames that drew the menu").toBeGreaterThan(0);
  expect(drawn.map((f) => f.row), "a tap at Send tip reaches it, every frame from the first").toEqual(drawn.map(() => true));
  expect(drawn.filter((f) => f.z === rest.z), "frames the bar was not raised").toEqual([]);
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(MORE_LIST)).toHaveCount(0);
  // Held at its first frame (nothing of its rows yet painted), a tap at Send tip still opens Send to them.
  await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
  await settle(page);
  await page.evaluate(() => {
    new MutationObserver((_, o) => {
      const l = document.querySelector(".contact-more .dropdown-menu");
      if (!l) return;
      for (const a of l.getAnimations({ subtree: true })) {
        a.pause();
        a.currentTime = 0;
      }
      o.disconnect();
    }).observe(document.body, { childList: true, subtree: true });
  });
  await page.getByTestId("contact-more").tap();
  await page.getByTestId("contact-more-tip").tap();
  await expect(page.getByTestId("pay-payee")).toContainText("bob");
});

test("a pick in the ⋯ menu removes it in that frame and opens Send to them", async ({ page }) => {
  const rest = await moreAtRest(page);
  await openMore(page);
  await watchMore(page, 30, ["click"]);
  await page.getByTestId("contact-more-tip").tap();
  const { after } = await moreFrames(page);
  expect(after.filter((f) => f.list), "frames that drew the menu after the pick").toEqual([]);
  expect(after.filter((f) => f.z !== rest.z), "frames the bar stayed raised").toEqual([]);
  await expect(page.getByTestId("pay-payee")).toContainText("bob");
  await expect(page.getByTestId("tip-sheet")).toHaveCount(0);
  await expect(page.locator(MORE_LIST)).toHaveCount(0);
});

type Fade = { ran: string[]; openAfter: number; raisedAfter: number; over: boolean; at(ms: number): { opacity: number; box: number[] }; go(): void };

/** The menu's next fade stops at its first frame, once it runs: WebKit can paint nothing for all of its 150 ms, so what
 * it looks like is read while it is held. The closing's own end timer is never set: the fade itself ends it. Counts,
 * frame by frame from the `dismiss` event on, the frames that still have the menu open, and those that have the bar
 * raised (not at `rest`) once the menu is gone; `over` three frames after that. */
async function holdFade(page: Page, dismiss: string, rest: string) {
  await page.evaluate(
    ([dismiss, rest]) => {
      const list = () => document.querySelector<HTMLElement>(".contact-more .dropdown-menu");
      const fade: Fade = { ran: [], openAfter: 0, raisedAfter: 0, over: false, at: () => ({ opacity: 1, box: [] }), go: () => undefined };
      (window as unknown as { __fade: Fade }).__fade = fade;
      const timeout = window.setTimeout;
      window.setTimeout = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => (ms === 300 ? 0 : timeout(f, ms, ...rest))) as typeof setTimeout;
      let gone = 0;
      const frame = () => {
        const l = list();
        if (l && !l.hasAttribute("data-closing")) fade.openAfter++;
        if (!l) {
          gone++;
          if (getComputedStyle(document.querySelector('[data-testid="compact-topbar"]')!).zIndex !== rest) fade.raisedAfter++;
        }
        if (gone < 3) requestAnimationFrame(frame);
        else fade.over = true;
      };
      window.addEventListener(dismiss, () => requestAnimationFrame(frame), { capture: true, once: true });
      new MutationObserver((_, o) => {
        const l = list();
        if (!l?.hasAttribute("data-closing")) return;
        o.disconnect();
        const all = l.getAnimations({ subtree: true });
        fade.ran = all.map((a) => `${a.playState} ${a.effect!.getComputedTiming().duration} ms`);
        fade.at = (ms) => {
          for (const a of all) a.currentTime = ms;
          const r = l.getBoundingClientRect();
          return { opacity: Number(getComputedStyle(l).opacity), box: [r.left, r.top, r.width, r.height].map(Math.round) };
        };
        fade.go = () => {
          window.setTimeout = timeout;
          for (const a of all) a.play();
        };
        for (const a of all) a.pause();
        fade.at(0);
      }).observe(document.body, { childList: true, subtree: true, attributes: true });
    },
    [dismiss, rest] as const,
  );
}

for (const how of ["Escape", "a tap outside", "back"] as const)
  test(`the ⋯ menu dismissed by ${how} fades where it was, the bar raised only while it is drawn`, async ({ page }) => {
    const rest = await moreAtRest(page);
    await openMore(page);
    const open = await page.locator(MORE_LIST).evaluate((l) => {
      const r = l.getBoundingClientRect();
      return [r.left, r.top, r.width, r.height].map(Math.round);
    });
    await holdFade(page, how === "back" ? "popstate" : how === "Escape" ? "keydown" : "pointerdown", rest.z);
    if (how === "Escape") await page.keyboard.press("Escape");
    else if (how === "a tap outside") {
      const at = (await page.locator("#contact-detail-name").boundingBox())!;
      await page.touchscreen.tap(at.x + 4, at.y + at.height / 2);
    } else await page.goBack();
    await expect(page.locator(`${MORE_LIST}[data-closing]`)).toHaveCount(1);
    // Held: it is drawn closing, in its place, over the raised bar.
    await watchMore(page, 2);
    const { after: held } = await moreFrames(page, 2);
    expect(held.map((f) => f.closing), "closing, every frame").toEqual(held.map(() => true));
    expect(held.map((f) => f.list), "its open box, every frame").toEqual(held.map(() => open));
    expect(held.filter((f) => f.z === rest.z), "frames it was drawn with the bar not raised").toEqual([]);
    expect(held.map((f) => f.bar), "a tap on the bar reaches the bar").toEqual(held.map(() => rest.bar));
    // It was running by itself, and goes from whole to nothing, in place.
    const fade = await page.evaluate(() => {
      const f = (window as unknown as { __fade: Fade }).__fade;
      return { ran: [...new Set(f.ran)], whole: f.at(0), half: f.at(75), gone: f.at(149.9) };
    });
    expect(fade.ran).toEqual(["running 150 ms"]);
    expect(fade.whole).toEqual({ opacity: 1, box: open });
    expect(fade.half.box, "its open box half way").toEqual(open);
    expect(fade.half.opacity).toBeGreaterThan(0.02);
    expect(fade.half.opacity).toBeLessThan(0.98);
    expect(fade.gone.opacity).toBeLessThan(0.02);
    // Let go, its end takes it away, and the bar comes down with it.
    await page.evaluate(() => (window as unknown as { __fade: Fade }).__fade.go());
    await expect(page.locator(MORE_LIST)).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => (window as unknown as { __fade: Fade }).__fade.over)).toBe(true);
    const seen = await page.evaluate(() => { const { openAfter, raisedAfter } = (window as unknown as { __fade: Fade }).__fade; return { openAfter, raisedAfter }; });
    expect(seen, "frames it was open after the dismiss, or the bar raised after it").toEqual({ openAfter: 0, raisedAfter: 0 });
    // Escape and back put the focus back on the ⋯; a tap outside leaves it where the tap went, as the shared
    // dropdown does on main (here the name's heading, which takes focus).
    await expect(how === "a tap outside" ? page.locator("#contact-detail-name") : page.getByTestId("contact-more")).toBeFocused();
    await expect(page.locator("#contact-detail-name")).toHaveText("Bob Builder");
    await expect(page.getByTestId("tip-sheet")).toHaveCount(0);
  });

for (const when of ["open", "fading"] as const)
  test(`a notification opening another contact while the ⋯ menu is ${when} takes the menu away with Bob's page`, async ({ page }) => {
    const rest = await moreAtRest(page);
    await openMore(page);
    if (when === "fading") {
      await page.evaluate(() => {
        // Its exit held mid-fade: its animations paused, and the closing's own end timer never set.
        const timeout = window.setTimeout;
        window.setTimeout = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => (ms === 300 ? 0 : timeout(f, ms, ...rest))) as typeof setTimeout;
        new MutationObserver((_, o) => {
          const l = document.querySelector(".contact-more .dropdown-menu[data-closing]");
          if (!l) return;
          for (const a of l.getAnimations({ subtree: true })) {
            a.pause();
            a.currentTime = 60;
          }
          o.disconnect();
        }).observe(document.body, { childList: true, subtree: true, attributes: true });
      });
      await page.keyboard.press("Escape");
      await expect(page.locator(`${MORE_LIST}[data-closing]`)).toHaveCount(1);
    }
    await watchMore(page);
    await page.evaluate((carol) => {
      const f = window.__dwFixture!;
      document.dispatchEvent(new Event("dw-act"));
      f.shellEvent({ kind: "open", target: { kind: "contact", walletId: f.world.wallets[0].summary.walletId, contact: carol } });
    }, IDENTITY.carol);
    const { after } = await moreFrames(page);
    expect(after.filter((f) => f.name === "Carol" && (f.list || f.closing)), "frames showing Carol with Bob's menu").toEqual([]);
    expect(after.filter((f) => f.sheet), "frames with a tip sheet").toEqual([]);
    await expect(page.locator("#contact-detail-name")).toHaveText("Carol");
    await expect(page.locator(".dropdown-menu")).toHaveCount(0);
    await expect(page.getByTestId("contact-more")).toHaveAttribute("aria-expanded", "false");
    expect(after.at(-1)!.z).toBe(rest.z);
  });

test("Back with the ⋯ menu open closes the page, and the menu goes with it", async ({ page }) => {
  const rest = await moreAtRest(page);
  await openMore(page);
  await watchMore(page, 30, ["click"]);
  await page.getByTestId("compact-back").tap();
  const { after } = await moreFrames(page);
  expect(after.filter((f) => f.list), "frames that drew the menu after Back").toEqual([]);
  await expect(page.getByTestId("contacts-groups")).toBeVisible();
  await expect(page.locator(".dropdown-menu")).toHaveCount(0);
  await expect(page.getByTestId("contact-more")).toHaveCount(0);
  expect(after.at(-1)!.z).toBe(rest.z);
});
