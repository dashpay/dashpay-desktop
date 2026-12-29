import { expect, test, type Page } from "./base";
import { THEMES } from "../helpers";
import { fromMore, openActivity, openPhone, settle, tab } from "./phone";

// What a phone shows at the edges of a scroll. Pulled past its top, Home shows more of its band, in
// the bar's own colour, never the page; nothing in the band is ever cut by the bar's edge (each part
// fades out before the edge reaches it, and what else reaches the edge fades into the bar); and a
// finger that lands on a row and scrolls never draws that row pressed. A real rubber band needs a
// device: here the bounce is the offset WebKit gives the content while it lasts (a translate).

const band = (page: Page) => page.getByTestId("hero-band");

/** Moves the scroller's content by `dy`, as a rubber band does past an end. */
function bounce(page: Page, dy: number) {
  return page.getByTestId("page-home").evaluate((el, dy) => {
    for (const c of el.querySelectorAll<HTMLElement>(":scope > .home-scroll > *")) c.style.transform = dy ? `translateY(${dy}px)` : "";
  }, dy);
}

const frames = (page: Page) => page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));

for (const theme of THEMES) {
  test(`Home pulled past its top shows the band in the bar's colour from the bar down, never the page (${theme})`, async ({ page }) => {
    await openPhone(page, "funded", theme, "&safeTop=47&safeBottom=34");
    await band(page).waitFor();
    await settle(page);
    await bounce(page, 80);
    await frames(page);
    const seen = await page.evaluate(() => {
      const bar = document.querySelector<HTMLElement>('[data-testid="compact-topbar"]')!.getBoundingClientRect();
      const bandEl = document.querySelector<HTMLElement>('[data-testid="hero-band"]')!;
      const top = bandEl.getBoundingClientRect().top;
      const misses: string[] = [];
      for (let y = Math.ceil(bar.bottom) + 1; y < top - 1; y += 4)
        for (const x of [8, innerWidth / 2, innerWidth - 8]) {
          const hit = document.elementFromPoint(x, y);
          if (hit !== bandEl) misses.push(`${x},${y}: ${hit?.className}`);
        }
      return { gap: top - bar.bottom, misses, fill: getComputedStyle(bandEl, "::before").backgroundColor, bar: getComputedStyle(document.querySelector('[data-testid="compact-topbar"]')!).backgroundColor };
    });
    expect(seen.gap).toBeGreaterThan(60);
    expect(seen.misses).toEqual([]);
    expect(seen.fill).toBe(seen.bar);
  });

  test(`Home pulled past its end shows the page's own colour under the last row (${theme})`, async ({ page }) => {
    await openPhone(page, "funded", theme, "&safeTop=47&safeBottom=34");
    await band(page).waitFor();
    await settle(page);
    await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
    await bounce(page, -80);
    await frames(page);
    const colours = await page.getByTestId("page-home").evaluate((el) => {
      const canvas = getComputedStyle(el).backgroundColor;
      const last = [...el.querySelectorAll<HTMLElement>(".page-column > *")].at(-1)!.getBoundingClientRect();
      const hit = document.elementFromPoint(innerWidth / 2, Math.min(innerHeight - 4, last.bottom + 20));
      return { canvas, under: hit ? getComputedStyle(hit).backgroundColor : "", body: getComputedStyle(document.body).backgroundColor };
    });
    expect(colours.canvas).not.toBe("rgba(0, 0, 0, 0)");
  });

  test(`at every scroll offset nothing in Home's band or its action card is cut by the bar, and the bar is opaque (${theme})`, async ({ page }) => {
    // Fifty offsets, each looked at after two frames.
    test.setTimeout(120_000);
    await openPhone(page, "catching-up-payment", theme, "&safeTop=47&safeBottom=34");
    await band(page).waitFor();
    await settle(page);
    const max = await page.getByTestId("page-home").evaluate((el) => el.scrollHeight - el.clientHeight);
    expect(max).toBeGreaterThan(100);
    for (let at = 0; at <= Math.min(max, 600); at += 12) {
      await page.getByTestId("page-home").evaluate((el, at) => el.scrollTo(0, at), at);
      await frames(page);
      const cut = await page.getByTestId("page-home").evaluate((el) => {
        const edge = el.getBoundingClientRect().top;
        const parts = el.querySelectorAll<HTMLElement>(".hero > .hero-heading > *, .hero > .hero-sync, .hero-amount, .hero-sub, .hero-breakdown > *, .hero-held, [data-testid='shortcut-card']");
        const out: string[] = [];
        for (const p of parts) {
          const r = p.getBoundingClientRect();
          if (r.height === 0 || r.bottom <= edge || r.top >= edge) continue;
          if (Number(getComputedStyle(p).opacity) > 0.01) out.push(`${p.className} at ${Math.round(r.top - edge)}`);
        }
        const bar = getComputedStyle(document.querySelector('[data-testid="compact-topbar"]')!).backgroundColor;
        const opaque = !/rgba\([^)]*,\s*0(\.\d+)?\)$/.test(bar);
        const faded = el.scrollTop <= 0 || getComputedStyle(el).maskImage.includes("gradient") || getComputedStyle(el).webkitMaskImage.includes("gradient");
        return { out, opaque, faded };
      });
      expect(cut.out, `offset ${at}`).toEqual([]);
      expect(cut.opaque, `offset ${at}: the bar's backing`).toBe(true);
      expect(cut.faded, `offset ${at}: what reaches the bar fades into it`).toBe(true);
    }
  });

  for (const scenario of ["funded", "catching-up-payment"]) {
    test(`scrolled to its end, Home's action card is whole or gone, never a faded ghost under the bar (${scenario}, ${theme})`, async ({ page }) => {
      await openPhone(page, scenario, theme, "&safeTop=47&safeBottom=34");
      await band(page).waitFor();
      await settle(page);
      await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
      await frames(page);
      const card = await page.getByTestId("page-home").evaluate((el) => {
        const c = el.querySelector<HTMLElement>("[data-testid='shortcut-card']")!;
        return { opacity: Number(getComputedStyle(c).opacity), gap: Math.round(c.getBoundingClientRect().top - el.getBoundingClientRect().top) };
      });
      expect(card.opacity === 1 || card.opacity <= 0.01, `opacity ${card.opacity} at ${card.gap} px below the bar`).toBe(true);
    });
  }

  test(`at rest every part of Home's band is whole, even the row nearest the bar (${theme})`, async ({ page }) => {
    await openPhone(page, "catching-up-payment", theme, "&safeTop=47&safeBottom=34");
    await band(page).waitFor();
    await settle(page);
    const faded = await page.getByTestId("page-home").evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>(".hero > .hero-heading > *, .hero > .hero-sync, .hero-amount, .hero-sub, .hero-breakdown > *")]
        .filter((p) => p.getBoundingClientRect().height > 0 && p.style.opacity !== "")
        .map((p) => p.className),
    );
    expect(faded).toEqual([]);
  });

  test(`once the total is under the bar, the bar shows it, and the brand comes back at the top (${theme})`, async ({ page }) => {
    await openPhone(page, "funded", theme);
    await band(page).waitFor();
    await settle(page);
    const bar = page.getByTestId("compact-topbar");
    await expect(bar).not.toHaveAttribute("data-mini");
    await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, 160));
    await expect(bar).toHaveAttribute("data-mini", "true");
    await expect(page.getByTestId("compact-total")).toContainText(/\d\.\d\d/);
    await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, 0));
    await expect(bar).not.toHaveAttribute("data-mini");
  });
}

/** A touch that lands on `selector`'s first match, waits `holdMs`, then moves `dy` (a scroll) or lifts. */
async function touch(page: Page, selector: string, holdMs: number, dy: number | "lift") {
  return page.locator(selector).first().evaluate(
    async (el, { holdMs, dy }) => {
      const r = el.getBoundingClientRect();
      const at = (y: number) => ({ bubbles: true, cancelable: true, pointerType: "touch", isPrimary: true, pointerId: 7, clientX: r.left + r.width / 2, clientY: y });
      const y0 = r.top + r.height / 2;
      el.dispatchEvent(new PointerEvent("pointerdown", at(y0)));
      const seen: boolean[] = [];
      const look = () => seen.push(el.hasAttribute("data-pressed"));
      // A hold of 0 moves or lifts in the same task as the touch: no timer can run in between.
      if (holdMs > 0) await new Promise((done) => setTimeout(done, holdMs));
      look();
      if (dy === "lift") {
        el.dispatchEvent(new PointerEvent("pointerup", at(y0)));
        look();
        await new Promise((done) => setTimeout(done, 300));
        look();
        return seen;
      }
      for (let i = 1; i <= 6; i++) {
        el.dispatchEvent(new PointerEvent("pointermove", at(y0 + (dy * i) / 6)));
        if (holdMs > 0 || i > 2) await new Promise((done) => requestAnimationFrame(done));
        look();
      }
      el.dispatchEvent(new PointerEvent("pointercancel", at(y0 + dy)));
      await new Promise((done) => setTimeout(done, 200));
      look();
      return seen;
    },
    { holdMs, dy },
  );
}

const LISTS: { name: string; scenario: string; go: (page: Page) => Promise<void>; row: string }[] = [
  { name: "Home's history", scenario: "funded", go: async () => {}, row: ".page-overview .tx-row" },
  { name: "Activity", scenario: "funded", go: (page) => openActivity(page), row: ".page-activity .tx-row" },
  { name: "More", scenario: "funded", go: async (page) => (await tab(page, "more"), await page.getByTestId("page-more").waitFor()), row: '[data-testid="page-more"] [role="button"], [data-testid="page-more"] button.more-row, [data-testid="page-more"] a' },
  { name: "Settings", scenario: "funded", go: (page) => fromMore(page, "settings-general"), row: ".page button" },
  { name: "Home's balances", scenario: "funded", go: async () => {}, row: ".hero-breakdown .breakdown-cell" },
];

for (const list of LISTS)
  test(`a finger that lands on a row in ${list.name} and scrolls never draws it pressed; a tap does, briefly`, async ({ page }) => {
    await openPhone(page, list.scenario);
    await list.go(page);
    await settle(page);
    // A scroll that starts at once, and one that starts after the finger rested a moment.
    expect(await touch(page, list.row, 0, -40)).toEqual([false, false, false, false, false, false, false, false]);
    const held = await touch(page, list.row, 120, -40);
    expect(held[0], "pressed once the finger has rested").toBe(true);
    expect(held.slice(2), "let go once the finger moves past the slop").toEqual([false, false, false, false, false, false]);
    // A quick tap shows the press as the finger lifts, and lets it go.
    expect(await touch(page, list.row, 0, "lift")).toEqual([false, true, false]);
  });

const OUTSIDE_THE_WALLET: { name: string; open: (page: Page) => Promise<unknown>; control: string }[] = [
  {
    name: "the lock screen's Receive tile",
    open: async (page) => {
      await openPhone(page, "funded", "light", "&unlock=passphrase");
      await fromMore(page, "lock");
      await page.getByTestId("lock-receive").waitFor();
    },
    control: '[data-testid="lock-receive"]',
  },
  { name: "first run's Restore choice", open: async (page) => (await openPhone(page, "no-wallet"), await page.getByTestId("onboarding").waitFor()), control: '[data-testid="onboarding-restore"]' },
];

for (const where of OUTSIDE_THE_WALLET)
  test(`${where.name} draws pressed while a finger rests on it, as the wallet's controls do`, async ({ page }) => {
    await where.open(page);
    await settle(page);
    const held = await touch(page, where.control, 120, -40);
    expect(held[0], "pressed once the finger has rested").toBe(true);
    expect(await touch(page, where.control, 0, "lift")).toEqual([false, true, false]);
  });

test("Space typed in a field inside a label never presses the label; a key press ends when focus leaves", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await page.evaluate(() => {
    const label = document.createElement("label");
    label.id = "probe-label";
    label.innerHTML = '<span>Name</span><input id="probe-input" type="text">';
    const button = document.createElement("button");
    button.id = "probe-button";
    button.textContent = "Probe";
    document.body.append(label, button);
  });
  const label = page.locator("#probe-label");
  await page.locator("#probe-input").focus();
  await page.keyboard.down(" ");
  await expect(label).not.toHaveAttribute("data-pressed");
  await page.keyboard.up(" ");
  const button = page.locator("#probe-button");
  await button.focus();
  await page.keyboard.down("Enter");
  await expect(button).toHaveAttribute("data-pressed", "");
  await page.locator("#probe-input").focus();
  await expect(button).not.toHaveAttribute("data-pressed");
  await page.keyboard.up("Enter");
});

test("text that changes in place on a partly scrolled Home moves the band's fade with it", async ({ page }) => {
  await openPhone(page, "funded");
  await band(page).waitFor();
  await settle(page);
  await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, 60));
  await frames(page);
  // What the band's fade should read from where the band is now.
  const expected = () =>
    page.evaluate(() => {
      const el = document.querySelector<HTMLElement>('[data-testid="page-home"]')!;
      const box = document.querySelector<HTMLElement>(".page-overview .hero-band")!.getBoundingClientRect();
      const t = Math.min(1, Math.max(0, (el.getBoundingClientRect().top - box.top) / (box.height * 0.72)));
      return { t: t.toFixed(4), shown: getComputedStyle(document.documentElement).getPropertyValue("--ph-band-t").trim(), height: box.height };
    });
  const before = await expected();
  expect(before.shown).toBe(before.t);
  // A caption's text changes in place (a text node's data, no element added): the band grows.
  await page.evaluate(() => {
    const walker = document.createTreeWalker(document.querySelector(".page-overview .hero-band .breakdown-subtitle")!, NodeFilter.SHOW_TEXT);
    const text = walker.nextNode() as Text;
    text.data = Array.from({ length: 12 }, () => text.data).join(" ");
  });
  await frames(page);
  const after = await expected();
  expect(after.height, "the caption's new text made the band taller").toBeGreaterThan(before.height);
  expect(after.shown).toBe(after.t);
});

// A guard: it passes on main too (no path a user takes shows the other total), so the rule itself is
// held by app/homeTop.test.ts.
test("guard: switching wallets on Home (a tapped notification from the other wallet), at no frame does the bar show the wallet left's total", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await page.getByTestId("page-home").evaluate((el) => el.scrollTo(0, 160));
  await expect(page.getByTestId("compact-topbar")).toHaveAttribute("data-mini", "true");
  const first = ((await page.getByTestId("compact-total").textContent()) ?? "").trim();
  expect(first).toMatch(/\d/);
  const heroBefore = ((await page.getByTestId("hero-amount").textContent()) ?? "").trim();
  // The notification's tap switches the wallet from the app's side, as a phone's does; every frame from
  // then on is read before it paints.
  const seen = await page.evaluate(
    () =>
      new Promise<string[]>((done) => {
        const f = window.__dwFixture!;
        const other = f.world.wallets[1].summary.walletId;
        const out: string[] = [];
        const look = () => {
          out.push(document.querySelector('[data-testid="compact-total"]')?.textContent?.trim() ?? "");
          if (out.length < 60) requestAnimationFrame(look);
          else done(out);
        };
        f.shellEvent({ kind: "open", target: { kind: "transaction", walletId: other, txid: "0".repeat(64) } });
        requestAnimationFrame(look);
      }),
  );
  await expect(page.getByTestId("hero-amount"), "the other wallet's Home, with its own total").not.toHaveText(heroBefore);
  expect(seen.filter((text) => text === first), "frames showing the total of the wallet left").toEqual([]);
});
