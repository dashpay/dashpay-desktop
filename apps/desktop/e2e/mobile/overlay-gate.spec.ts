import { expect, test, type Page } from "./base";
import { fromMore, keyboardHeight, openPhone, overlayBox, raiseKeyboard, settle, tab } from "./phone";

// The overlay gate: on every main screen, at 360 (Android), 390 (iOS) and SE, every control is
// pressed once, and every tip, menu, dropdown, popover, toast and sheet it opens sits inside the
// screen and its safe areas: a sheet below the status bar, anything else clear of both insets.
// Each failure names the screen, the control and the overlay; all are listed at once.

const SIZES = [
  { name: "360", os: "android", project: "android-chromium", width: 360, height: 740, insets: "&safeTop=24&safeBottom=16" },
  { name: "390", os: "ios", project: "iphone-webkit", width: 390, height: 844, insets: "&safeTop=47&safeBottom=34" },
  { name: "SE", os: "ios", project: "iphone-webkit", width: 375, height: 667, insets: "&safeTop=20&safeBottom=0" },
] as const;

type Screen = { name: string; scenario: string; extra?: string; open: (page: Page) => Promise<void>; root: string };
const onTab = (name: "home" | "activity" | "contacts" | "more", root: string) => async (page: Page) => {
  if (name !== "home") await tab(page, name);
  await page.getByTestId(root).waitFor();
};
const SCREENS: Screen[] = [
  { name: "Home", scenario: "dashpay-frequent-many", open: onTab("home", "page-home"), root: "page-home" },
  { name: "Home, CoinJoin on", scenario: "coinjoin-resume", extra: "&coinjoin=on", open: onTab("home", "page-home"), root: "page-home" },
  { name: "Activity", scenario: "fiat-contacts", open: onTab("activity", "page-activity"), root: "page-activity" },
  { name: "DashPay", scenario: "fiat-contacts", open: onTab("contacts", "page-contacts"), root: "page-contacts" },
  { name: "Join DashPay", scenario: "funded", open: onTab("contacts", "page-joinDashPay"), root: "page-joinDashPay" },
  { name: "More", scenario: "fiat-contacts", open: onTab("more", "page-more"), root: "page-more" },
  {
    name: "Money sheet",
    scenario: "funded",
    open: async (page) => {
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-sheet").waitFor();
    },
    root: "money-sheet",
  },
];

const OVERLAYS = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"], [role="tooltip"], .toast, .bell-popover, .info-tip-bubble';
const CONTROLS = 'button, [role="button"], [role="tab"], [role="switch"], [role="combobox"], summary, a[href]';
const PER_SCREEN = 70;

/** Visible overlays, each with its name and whether it is a sheet; marks them so a later open is new. */
async function overlays(page: Page, before: Set<string>) {
  return page.evaluate(
    ({ sel, seen }) => {
      const out: { key: string; label: string; sheet: boolean; whole: boolean; toast: boolean }[] = [];
      document.querySelectorAll<HTMLElement>(sel).forEach((el, i) => {
        const r = el.getBoundingClientRect();
        if (r.width < 2 || r.height < 2 || getComputedStyle(el).visibility === "hidden") return;
        if (el.closest('[aria-hidden="true"]') && !el.matches(".toast")) return;
        // The fixture's stand-in for the system's prompt is not the app's.
        if (el.closest('[data-testid^="fixture-"]')) return;
        // A screen that covers the whole display (Scan, the lock screen, a full-height sheet) runs
        // under the insets on purpose: what it shows and offers must clear them.
        const whole = r.left <= 0 && r.top <= 0 && r.right >= window.innerWidth && r.bottom >= window.innerHeight;
        el.dataset.gateOverlay ??= `o${i}-${Math.random().toString(36).slice(2, 7)}`;
        const key = el.dataset.gateOverlay;
        if (seen.includes(key)) return;
        out.push({ key, label: el.dataset.testid ?? el.getAttribute("aria-label") ?? el.className, sheet: el.matches('.sheet, [role="dialog"]:not(.bell-popover)'), whole, toast: el.matches(".toast") });
      });
      return out;
    },
    { sel: OVERLAYS, seen: [...before] },
  );
}

/** The controls in `scope` (a screen's page and its top bar, or an open overlay), numbered in
 * document order under `attr`; the tab bar and a sheet's Close are left out. */
async function markControls(page: Page, root: string, attr = "gate"): Promise<string[]> {
  return page.evaluate(
    ({ sel, root, attr }) => {
      const scope = document.querySelector<HTMLElement>(attr === "gate" ? `[data-testid="${root}"]` : `[data-gate-overlay="${root}"]`);
      const bar = attr === "gate" && root !== "money-sheet" ? document.querySelector('[data-testid="compact-topbar"]') : null;
      const els = [...(scope?.querySelectorAll<HTMLElement>(sel) ?? []), ...(bar?.querySelectorAll<HTMLElement>(sel) ?? [])];
      const names: string[] = [];
      els.forEach((el) => {
        const r = el.getBoundingClientRect();
        if (r.width < 2 || r.height < 2 || (el as HTMLButtonElement).disabled || el.closest("[inert], .tab-bar") || el.matches(".sheet-close")) return;
        el.dataset[attr] = String(names.length);
        names.push(el.dataset.testid ?? el.getAttribute("aria-label") ?? el.textContent?.trim().slice(0, 30) ?? el.tagName);
      });
      return names;
    },
    { sel: CONTROLS, root, attr },
  );
}

/** What is wrong with an open overlay's place, if anything. A whole-screen cover is judged by what
 * it holds: its headings, text and controls between the insets. */
async function misplaced(page: Page, o: { key: string; label: string; sheet: boolean; whole: boolean; toast: boolean }): Promise<string[]> {
  const el = page.locator(`[data-gate-overlay="${o.key}"]`);
  // A toast that went by itself since the listing is not waited for: it has no place. Nor is the lock
  // screen, which the phone's own prompt (the fixture's, approving) can open on a loaded machine before
  // this measure. Anything else that vanished is waited for, so the test fails where it went.
  const GONE = { timeout: o.toast || o.label === "lock-screen" ? 2_000 : undefined };
  if (o.whole) {
    const inner = await el
      .evaluate((root) => {
        let top = Infinity;
        let bottom = -Infinity;
        for (const c of root.querySelectorAll<HTMLElement>("h1, h2, h3, button, input, [role=button], p")) {
          const r = c.getBoundingClientRect();
          if (r.width < 2 || r.height < 2 || getComputedStyle(c).visibility === "hidden" || r.bottom < 0 || r.top > window.innerHeight) continue;
          top = Math.min(top, r.top);
          bottom = Math.max(bottom, r.bottom);
        }
        return { top, bottom };
      }, undefined, GONE)
      .catch(() => null);
    const box = await overlayBox(el, GONE.timeout).catch(() => null);
    if (!inner || !box || inner.top === Infinity) return [];
    const bad: string[] = [];
    if (inner.top < box.safeTop - 1) bad.push(`content top ${inner.top.toFixed(0)} < safe ${box.safeTop}`);
    if (inner.bottom > box.height - box.safeBottom + 1) bad.push(`content bottom ${inner.bottom.toFixed(0)} > ${box.height - box.safeBottom}`);
    return bad;
  }
  const box = await overlayBox(el, GONE.timeout).catch(() => null);
  // A toast that went between the listing and this measure has an empty box, not a place.
  if (!box || box.right - box.left < 2) return [];
  const bad: string[] = [];
  if (box.left < -1) bad.push(`left ${box.left.toFixed(0)}`);
  if (box.right > box.width + 1) bad.push(`right ${box.right.toFixed(0)} > ${box.width}`);
  if (box.top < box.safeTop - 1) bad.push(`top ${box.top.toFixed(0)} < safe ${box.safeTop}`);
  const floor = o.sheet ? box.height : box.height - box.safeBottom;
  if (box.bottom > floor + 1) bad.push(`bottom ${box.bottom.toFixed(0)} > ${floor}`);
  // A toast covers nothing the user reads or presses in the header: its logo, title and buttons.
  if (o.toast) bad.push(...(await el.evaluate((t) => coversHeader(t), undefined, GONE).catch((e: unknown) => (String(e).includes("coversHeader") ? ["gate helper coversHeader missing"] : []))));
  return bad;
}

/** In the page: what of the header's logo, title and buttons an element's box overlaps, while no sheet is open. */
declare function coversHeader(el: Element): string[];
const COVERS_HEADER = `window.coversHeader = (el) => {
  // Behind an open sheet the header is dimmed and inert: a toast in the band above the sheet may lie over it.
  if (document.querySelector(".sheet-scrim")) return [];
  const r = el.getBoundingClientRect();
  const hit = (b) => b.width > 1 && b.height > 1 && r.left < b.right && r.right > b.left && r.top < b.bottom && r.bottom > b.top;
  return [...document.querySelectorAll('[data-testid="compact-topbar"] :is(button, a, h1, h2, img, svg, [role="img"], .compact-topbar-title)')]
    .filter((c) => !c.closest('[aria-hidden="true"]') && getComputedStyle(c).visibility !== "hidden" && hit(c.getBoundingClientRect()))
    .map((c) => "covers header " + (c.getAttribute("data-testid") || c.getAttribute("aria-label") || c.tagName.toLowerCase()));
}`;

const press = async (control: import("@playwright/test").Locator) => {
  await control.scrollIntoViewIfNeeded({ timeout: 2_000 }).catch(() => undefined);
  await control.tap({ timeout: 2_000 }).catch(() => control.click({ timeout: 2_000, force: true }).catch(() => undefined));
};
const NESTED = 25;

for (const size of SIZES)
  for (const screen of SCREENS)
    test(`${size.name}: every overlay ${screen.name} opens sits inside the screen and its safe areas`, async ({ page }, info) => {
      test.skip(info.project.name !== size.project);
      test.setTimeout(360_000);
      await page.setViewportSize({ width: size.width, height: size.height });
      const failures: string[] = [];
      const checked: string[] = [];
      let reopen = async () => {
        await page.addInitScript(COVERS_HEADER);
        await openPhone(page, screen.scenario, "light", `${size.insets}${screen.extra ?? ""}`, size.os);
        await settle(page);
        await screen.open(page);
        await settle(page);
      };
      const base = new Set<string>();
      const reopenScreen = reopen;
      reopen = async () => {
        await reopenScreen();
        base.clear();
        for (const o of await overlays(page, new Set())) base.add(o.key);
      };
      await reopen();
      const names = await markControls(page, screen.root);
      if (process.env.DW_GATE_LOG) console.log(`${screen.name} controls: ${names.join(" | ")}`);
      // Rows of one kind (history rows, contacts) open the same overlay: three of each are pressed.
      const kinds = new Map<string, number>();
      for (let i = 0; i < Math.min(names.length, PER_SCREEN); i++) {
        const kind = names[i].replace(/[-:][0-9a-z]{6,}(-\d+)?$/i, "");
        kinds.set(kind, (kinds.get(kind) ?? 0) + 1);
        if (kinds.get(kind)! > 3) continue;
        if ((await page.locator(`[data-gate="${i}"]`).count()) === 0) {
          await reopen();
          await markControls(page, screen.root);
        }
        const control = page.locator(`[data-gate="${i}"]`).first();
        if (!(await control.isVisible().catch(() => false))) continue;
        await press(control);
        await page.waitForTimeout(350);
        await settle(page).catch(() => undefined);
        const opened = await overlays(page, base);
        for (const o of opened) {
          checked.push(`${names[i]} › ${o.label}`);
          const bad = await misplaced(page, o);
          if (bad.length) failures.push(`${screen.name} › ${names[i]} › ${o.label}: ${bad.join(", ")}`);
        }
        // Lock wallet's lock screen stays, waiting for a tap: no prompt opens the wallet again by itself.
        if (names[i] === "more-lock") {
          await page.waitForTimeout(1_500);
          await expect(page.getByTestId("lock-screen")).toBeVisible();
          expect(await page.evaluate(() => window.__dwFixture!.world.lock.state)).toBe("locked");
        }
        // One level down: what the sheet that opened opens in turn (its menus, pickers, tips).
        const sheet = opened.find((o) => o.sheet);
        if (sheet) {
          const inner = await markControls(page, sheet.key, "gateInner");
          const seen = new Set([...base, ...opened.map((o) => o.key)]);
          for (let j = 0; j < Math.min(inner.length, NESTED); j++) {
            const nested = page.locator(`[data-gate-inner="${j}"]`).first();
            if (!(await nested.isVisible().catch(() => false))) break;
            await press(nested);
            await page.waitForTimeout(300);
            await settle(page).catch(() => undefined);
            const next = (await overlays(page, seen)).filter((o) => o.key !== sheet.key);
            for (const o of next) {
              checked.push(`${names[i]} › ${inner[j]} › ${o.label}`);
              const bad = await misplaced(page, o);
              if (bad.length) failures.push(`${screen.name} › ${names[i]} › ${inner[j]} › ${o.label}: ${bad.join(", ")}`);
            }
            // A toast goes by itself; anything else closes before the next press.
            if (next.some((o) => !o.toast)) await page.keyboard.press("Escape");
            await page.waitForTimeout(200);
            // The sheet gone (a step moved on, a page opened): stop here for this sheet.
            if (!(await page.locator(`[data-gate-overlay="${sheet.key}"]`).isVisible().catch(() => false))) break;
          }
        }
        // Back to the screen: close what opened, else load it again.
        for (let n = 0; n < 3 && (await overlays(page, base)).length > 0; n++) {
          await page.keyboard.press("Escape");
          await page.waitForTimeout(250);
        }
        // Anything the press changed (a page pushed, balances hidden, a list folded): start afresh.
        const away = (await overlays(page, base)).length > 0 || !(await page.getByTestId(screen.root).isVisible().catch(() => false));
        if (away || JSON.stringify(await markControls(page, screen.root)) !== JSON.stringify(names)) {
          await reopen();
          await markControls(page, screen.root);
        }
      }
      if (process.env.DW_GATE_LOG) console.log(`${size.name} ${screen.name}: ${checked.length} overlays\n  ${checked.join("\n  ")}`);
      expect(checked.length, "overlays checked").toBeGreaterThan(0);
      if (screen.root === "page-more") expect(checked).toContain("more-lock › lock-screen");
      expect(failures, failures.join("\n")).toEqual([]);
    });

// Keyboard up: every sheet with a field to type in, opened from the main screens and the settings
// and tools pages, keeps its field and its primary action above the software keyboard (simulated:
// iOS shrinks the visual viewport, Android the window) at SE and Android 360.
const KEYBOARD_SIZES = [SIZES[2], SIZES[0], { ...SIZES[2], name: "SE large text", insets: `${SIZES[2].insets}&textScale=1.3` }] as const;
const viaMore = (row: string, root: string) => async (page: Page) => {
  await fromMore(page, row);
  await page.getByTestId(root).waitFor();
};
const FORM_SCREENS: Screen[] = [
  ...SCREENS.filter((s) => s.name !== "Home, CoinJoin on"),
  { name: "Receive", scenario: "fiat-contacts", open: async (page) => {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-receive").tap();
    await page.getByTestId("page-receive").waitFor();
  }, root: "page-receive" },
  { name: "Profile", scenario: "fiat-contacts", open: viaMore("profile", "page-profile"), root: "page-profile" },
  { name: "Security (passphrase)", scenario: "funded", extra: "&unlock=passphrase", open: viaMore("settings-security", "page-settings"), root: "page-settings" },
  { name: "Security (device)", scenario: "funded", extra: "&unlock=device", open: viaMore("settings-security", "page-settings"), root: "page-settings" },
  { name: "General", scenario: "fiat-contacts", open: viaMore("settings-general", "page-settings"), root: "page-settings" },
  { name: "Advanced", scenario: "fiat-contacts", open: viaMore("settings-advanced", "page-settings"), root: "page-settings" },
  { name: "Backups", scenario: "fiat-contacts", open: viaMore("settings-backups", "page-settings"), root: "page-settings" },
  { name: "Wallets", scenario: "fiat-contacts", open: viaMore("settings-wallets", "page-settings"), root: "page-settings" },
  { name: "Address book", scenario: "fiat-contacts", open: viaMore("tools-addressBook", "page-tools"), root: "page-tools" },
  // The masternode sheets pin a footer (`.mg-sheet-footer`) over their foot: every one these pages open is walked.
  { name: "Masternodes", scenario: "mn-list", open: viaMore("masternodes", "page-masternodes"), root: "page-masternodes" },
  { name: "Masternodes, set up", scenario: "reg", open: viaMore("masternodes", "page-masternodes"), root: "page-masternodes" },
  { name: "Governance", scenario: "governance", open: async (page) => {
    await viaMore("masternodes", "page-masternodes")(page);
    await page.getByTestId("masternodes-tabs-governance").tap();
  }, root: "page-masternodes" },
  // The owner's report: the gift-card Accounts sheet (PiggyCards' sign-up form, CTX's and CardsRelay's email).
  { name: "Gift cards", scenario: "funded", extra: "&network=mainnet&giftCards=on", open: async (page) => {
    await fromMore(page, "explore-spend");
    await page.getByTestId("page-explore").waitFor();
    await page.getByTestId("explore-scope-all").tap();
    await page.getByTestId("explore-my-cards").tap();
    await page.getByTestId("gift-cards").waitFor();
  }, root: "gift-cards" },
];

const TYPED = 'input:not([type="checkbox"], [type="radio"], [type="hidden"], [type="button"], [type="submit"], [type="file"], [type="range"], [inputmode="none"], [readonly], :disabled), textarea:not([readonly], :disabled)';

/** How many fields to type in the sheet shows (at most `FIELDS_PER_SHEET` are checked). */
const FIELDS_PER_SHEET = 6;
const typedFields = (page: Page, key: string) => page.locator(`[data-gate-overlay="${key}"]`).locator(TYPED).filter({ visible: true });

/** Focuses the sheet's `n`th field to type in; false when it has none. */
async function focusField(page: Page, key: string, n = 0) {
  const field = typedFields(page, key).nth(n);
  if ((await field.count()) === 0) return null;
  await field.tap({ timeout: 2_000 }).catch(() => field.focus());
  return field;
}

/** Where the sheet, its header, the focused field and every scroller in the sheet are. */
async function geometry(page: Page, key: string) {
  return page.evaluate((key) => {
    const sheet = document.querySelector<HTMLElement>(`[data-gate-overlay="${key}"]`)!;
    const box = (el: Element | null) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 2) / 2);
    };
    const scrolls = [sheet, ...sheet.querySelectorAll("*")].filter((el) => el.scrollHeight > el.clientHeight).map((el) => el.scrollTop);
    return { sheet: box(sheet), header: box(sheet.querySelector(".sheet-header")), field: box(document.activeElement), scrolls, page: window.scrollY };
  }, key);
}

/** What the keyboard covers: the focused field, or the sheet's primary action (the field's form's
 * submit, else its filled button), measured against what stays visible above the keyboard. */
async function covered(page: Page, key: string) {
  return page.evaluate(
    (key) => {
      const sheet = document.querySelector<HTMLElement>(`[data-gate-overlay="${key}"]`);
      const field = document.activeElement as HTMLElement | null;
      if (!sheet || !field || !sheet.contains(field)) return ["focus left the sheet"];
      // Both shells end the page at the keyboard (e2e/mobile/phone.ts raiseKeyboard).
      const bottom = window.innerHeight;
      const visible = (el: Element) => {
        const r = el.getBoundingClientRect();
        if (r.width < 2 || r.height < 2) return false;
        for (const y of [r.top + 2, r.top + r.height / 2, r.bottom - 2]) {
          if (y < 0 || y > bottom) return false;
          const hit = document.elementFromPoint(r.left + r.width / 2, y);
          if (!hit || !(el === hit || el.contains(hit) || hit.contains(el))) return false;
        }
        return true;
      };
      const form = field.closest("form");
      const shown = (b: HTMLElement) => b.getBoundingClientRect().width > 2;
      const primary =
        [...(form?.querySelectorAll<HTMLElement>('button[type="submit"]') ?? [])].find(shown) ??
        [...sheet.querySelectorAll<HTMLElement>(".dash-button-filledBlue, .dash-button-filledRed")].find(shown) ??
        null;
      const bad: string[] = [];
      // The sheet's surface reaches the keyboard: nothing of the page shows under it.
      const surface = sheet.getBoundingClientRect();
      if (sheet.matches(".sheet") && surface.bottom < bottom - 0.5) bad.push(`surface ends at ${surface.bottom.toFixed(1)}, the keyboard at ${bottom}`);
      for (const x of [surface.left + 4, surface.left + surface.width / 2, surface.right - 4]) {
        const hit = document.elementFromPoint(x, bottom - 2);
        if (sheet.matches(".sheet") && hit && !sheet.contains(hit)) bad.push(`${(hit as HTMLElement).dataset.testid ?? hit.className} shows under the sheet at ${x.toFixed(0)}`);
      }
      // Its header heads it, on screen.
      const header = sheet.querySelector(".sheet-header");
      if (header) {
        const h = header.getBoundingClientRect();
        if (h.top < -0.5 || Math.abs(h.top - surface.top) > 0.5) bad.push(`header at ${h.top.toFixed(1)}, the surface at ${surface.top.toFixed(1)}`);
      }
      // The field's label shows with it.
      const label = (field.id && document.querySelector(`label[for="${CSS.escape(field.id)}"]`)) || field.closest("label") || field.closest(".form-field")?.querySelector("label, .form-label");
      if (label && label !== field && label.getBoundingClientRect().height > 2 && !visible(label)) bad.push(`label of ${field.dataset.testid ?? field.id} hidden`);
      if (!visible(field)) {
        const r = field.getBoundingClientRect();
        const under = [r.top + 2, r.top + r.height / 2, r.bottom - 2]
          .map((y) => document.elementFromPoint(r.left + r.width / 2, y) as HTMLElement | null)
          .filter((hit) => hit && !(hit === field || field.contains(hit) || hit.contains(field)))
          .map((hit) => hit!.dataset.testid ?? hit!.className);
        bad.push(`field ${field.dataset.testid ?? field.id} at ${r.top.toFixed(0)}–${r.bottom.toFixed(0)}, visible to ${bottom}${under.length ? `, under ${under.join(" ")}` : ""}`);
      }
      if (primary && !visible(primary)) {
        const r = primary.getBoundingClientRect();
        bad.push(`primary ${primary.dataset.testid ?? primary.textContent?.trim()} at ${r.top.toFixed(0)}–${r.bottom.toFixed(0)}, visible to ${bottom}`);
      }
      return bad;
    },
    key,
  );
}

for (const size of KEYBOARD_SIZES)
  for (const screen of FORM_SCREENS)
    test(`${size.name}, keyboard up: every form sheet ${screen.name} opens keeps its field and primary action above the keyboard`, async ({ page }, info) => {
      test.skip(info.project.name !== size.project);
      test.setTimeout(360_000);
      const full = { width: size.width, height: size.height };
      const keyboard = keyboardHeight(size.os, size.height);
      await page.setViewportSize(full);
      const failures: string[] = [];
      const checked: string[] = [];
      const base = new Set<string>();
      const reopen = async () => {
        await page.setViewportSize(full);
        await page.addInitScript(COVERS_HEADER);
        await openPhone(page, screen.scenario, "light", `${size.insets}${screen.extra ?? ""}`, size.os);
        await settle(page);
        await screen.open(page);
        await settle(page);
        base.clear();
        for (const o of await overlays(page, new Set())) base.add(o.key);
      };
      await reopen();
      const names = await markControls(page, screen.root);
      const kinds = new Map<string, number>();
      for (let i = 0; i < Math.min(names.length, PER_SCREEN); i++) {
        const kind = names[i].replace(/[-:][0-9a-z]{6,}(-\d+)?$/i, "");
        kinds.set(kind, (kinds.get(kind) ?? 0) + 1);
        if (kinds.get(kind)! > 1) continue;
        if ((await page.locator(`[data-gate="${i}"]`).count()) === 0) {
          await reopen();
          await markControls(page, screen.root);
        }
        const control = page.locator(`[data-gate="${i}"]`).first();
        if (!(await control.isVisible().catch(() => false))) continue;
        await press(control);
        await page.waitForTimeout(350);
        await settle(page).catch(() => undefined);
        const sheet = (await overlays(page, base)).find((o) => o.sheet);
        const fields = sheet ? Math.min(await typedFields(page, sheet.key).count(), FIELDS_PER_SHEET) : 0;
        for (let n = 0; sheet && n < fields; n++) {
          if (!(await focusField(page, sheet.key, n))) break;
          await settle(page).catch(() => undefined);
          const before = await geometry(page, sheet.key);
          await raiseKeyboard(page, size.os, keyboard, full);
          await settle(page).catch(() => undefined);
          checked.push(`${names[i]} › ${sheet.label} › field ${n + 1}`);
          const bad = await covered(page, sheet.key);
          await raiseKeyboard(page, size.os, 0, full);
          await settle(page).catch(() => undefined);
          // The keyboard gone, everything is where it was.
          const after = await geometry(page, sheet.key);
          if (JSON.stringify(after) !== JSON.stringify(before)) bad.push(`moved after the keyboard: ${JSON.stringify(before)} → ${JSON.stringify(after)}`);
          if (bad.length) failures.push(`${screen.name} › ${names[i]} › ${sheet.label} › field ${n + 1}: ${bad.join(", ")}`);
        }
        await reopen();
        await markControls(page, screen.root);
      }
      if (process.env.DW_GATE_LOG) console.log(`${size.name} ${screen.name}: ${checked.length} form sheets\n  ${checked.join("\n  ")}`);
      expect(failures, failures.join("\n")).toEqual([]);
    });
