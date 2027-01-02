import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { FIXTURE_PIN_DIGITS } from "./pin";

// A keypad comes up from the bottom, and a quick finger is there first: a tap where a key comes to rest gives that key, or
// on a PIN pad, whose dots don't show a wrong digit, nothing. The slides are slowed here, so each tap lands in the middle.

const SLOW = `
  [data-layout="compact"] :is(.amount-keypad, .amount-keypad::before, .amount-key-face, .sheet) {
    animation-duration: 2s !important;
    animation-timing-function: linear !important;
  }`;

/** Send, its recipient given, and the amount pressed; `typed` is in it already. */
async function openKeypad(page: Page, typed = "") {
  await openPhone(page, "funded", "light", "&textScale=1.3", "ios");
  await settle(page);
  await page.getByTestId("tab-money").tap();
  await settle(page);
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  if (typed) await page.getByTestId("pay-amount").fill(typed);
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await page.addStyleTag({ content: SLOW });
  await page.getByTestId("pay-amount").tap();
  await page.getByTestId("amount-keypad").waitFor({ state: "attached" });
}

/** Where `key` of the pad `pad` comes to rest, once the drawing of the key above it passes there (`sliding`), or at rest. */
const placeOf = (page: Page, pad: string, key: string, above: string | null) =>
  page.evaluate(
    async ([pad, key, above]) => {
      const of = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
      const box = () => {
        const host = of(pad!).closest<HTMLElement>(".sheet") ?? of(pad!);
        // Both end at the screen's bottom edge at rest.
        const low = host.getBoundingClientRect().bottom - innerHeight;
        const r = of(key!).getBoundingClientRect();
        return { x: r.x + r.width / 2, y: r.y + r.height / 2 - low };
      };
      for (;;) {
        await new Promise((r) => requestAnimationFrame(r));
        const at = box();
        if (!above) {
          if (document.getAnimations().every((a) => a.effect?.getTiming().iterations === Infinity || a.playState !== "running")) return at;
          continue;
        }
        const drawn = (of(above).querySelector(".amount-key-face") ?? of(above)).getBoundingClientRect();
        if (drawn.top < at.y - 3 && drawn.bottom > at.y + 3) return at;
      }
    },
    [pad, key, above],
  );

const amount = (page: Page) => page.getByTestId("pay-amount");
const count = (page: Page, pad: string) => page.getByTestId(`${pad}-dots`).getAttribute("data-count");

for (const [key, above, typed, gives] of [
  ["0", "8", "", "0"],
  ["8", "5", "", "8"],
  ["point", "7", "1", "1."],
  ["delete", "9", "12", "1"],
] as const)
  test(`a tap where "${key}" comes to rest gives it, while the keypad slides in`, async ({ page }) => {
    await openKeypad(page, typed);
    const at = await placeOf(page, "amount-keypad", `amount-key-${key}`, `amount-key-${above}`);
    await page.touchscreen.tap(at.x, at.y);
    await expect(amount(page)).toHaveValue(gives);
    await settle(page);
    await expect(amount(page)).toHaveValue(gives);
  });

for (const above of ["amount-key-8", null])
  test(`a press that starts outside the keypad types nothing, ${above ? "while it slides in" : "at rest"}`, async ({ page }) => {
    await openKeypad(page);
    const at = await placeOf(page, "amount-keypad", "amount-key-0", above);
    await page.mouse.move(180, 100);
    await page.mouse.down();
    await page.mouse.move(at.x, at.y, { steps: 3 });
    await page.mouse.up();
    await page.waitForTimeout(300);
    await expect(amount(page)).toHaveValue("");
  });

/** Sheets that open with the wallet's PIN prompt in them. */
const PIN_SHEETS: Record<string, { pad: string; to: (page: Page) => Promise<void>; open: string }> = {
  "Change PIN": {
    pad: "settings-pin",
    to: (page) => fromMore(page, "settings-security"),
    open: "settings-change-pin",
  },
  "Recovery phrase": {
    pad: "recovery-passphrase-pin",
    to: (page) => fromMore(page, "settings-security"),
    open: "settings-security-recovery-phrase",
  },
};

for (const [name, { pad, to, open }] of Object.entries(PIN_SHEETS)) {
  const ready = async (page: Page, slow = true) => {
    await openPhone(page, "funded", "light", "&unlock=pin-nobio", "ios");
    await to(page);
    await page.getByTestId(open).waitFor();
    await settle(page);
    if (slow) await page.addStyleTag({ content: SLOW });
    await page.getByTestId(open).tap();
    await page.getByTestId(`${pad}-keys`).waitFor({ state: "attached" });
  };
  const works = async (page: Page) => {
    const digit = FIXTURE_PIN_DIGITS[0];
    await page.getByTestId(`${pad}-key-${digit}`).tap();
    await expect.poll(() => count(page, pad)).toBe("1");
  };

  test(`${name}: no PIN digit is taken while its sheet slides in, and every one once it is there`, async ({ page }) => {
    await ready(page);
    const at = await placeOf(page, `${pad}-keys`, `${pad}-key-0`, `${pad}-key-2`);
    await page.touchscreen.tap(at.x, at.y);
    expect(await count(page, pad)).toBe("0");
    await placeOf(page, `${pad}-keys`, `${pad}-key-0`, null);
    await expect(page.locator(".sheet[data-arriving]")).toHaveCount(0);
    expect(await count(page, pad)).toBe("0");
    await page.touchscreen.tap(at.x, at.y);
    await expect.poll(() => count(page, pad)).toBe("1");
  });

  test(`${name}: its PIN keys work with no slide, and after one that is cut short`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await ready(page, false);
    await works(page);
    await page.emulateMedia({ reducedMotion: null });
    await ready(page);
    await page.getByTestId(`${pad}-keys`).evaluate((keys) => keys.closest(".sheet")!.getAnimations().forEach((a) => a.cancel()));
    await works(page);
  });
}

/** Drags the sheet that holds `key` a little and lets it go: whether `key` takes a tap in each frame on its way back. */
const goesBack = (page: Page, key: string) =>
  page.locator(".sheet", { has: page.locator(key) }).evaluate(async (sheet, key) => {
    const header = sheet.querySelector(".sheet-header")!;
    const top = header.getBoundingClientRect().top + 8;
    const finger = (type: string, clientY: number) => {
      const touch = new Touch({ identifier: 1, target: header, clientX: innerWidth / 2, clientY });
      const touches = type === "touchend" ? [] : [touch];
      header.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches, targetTouches: touches, changedTouches: [touch] }));
    };
    const frame = () => new Promise((r) => requestAnimationFrame(r));
    const live = () => getComputedStyle(sheet.querySelector(key)!).pointerEvents !== "none";
    finger("touchstart", top);
    for (const y of [30, 60, 80]) {
      await frame();
      finger("touchmove", top + y);
    }
    // At rest before it lifts, so that it goes back.
    await new Promise((r) => setTimeout(r, 150));
    finger("touchend", top + 80);
    const taken = [];
    for (;;) {
      const at = new DOMMatrixReadOnly(getComputedStyle(sheet).transform).m42;
      if (at < 0.5) return taken;
      taken.push(live());
      await frame();
    }
  }, key);

test("a dragged sheet takes no PIN digit while it goes back", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openPhone(page, "funded", "light", "&unlock=pin-nobio", "ios");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await page.getByTestId("settings-pin-keys").waitFor();
  await settle(page);
  const taken = await goesBack(page, ".pin-key");
  expect(taken.length).toBeGreaterThan(0);
  expect(taken).not.toContain(true);
  await page.getByTestId(`settings-pin-key-${FIXTURE_PIN_DIGITS[0]}`).tap();
  await expect.poll(() => count(page, "settings-pin")).toBe("1");
});

test("a dragged sheet takes no digit of its amount while it goes back", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openPhone(page, "funded", "light", "", "ios");
  await settle(page);
  await page.getByTestId("tab-money").tap();
  await settle(page);
  await page.getByTestId("money-transfer").tap();
  await page.getByTestId("transfer-sheet").waitFor();
  await settle(page);
  if ((await page.getByTestId("amount-keypad").count()) === 0) await page.getByTestId("transfer-amount").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  const taken = await goesBack(page, ".amount-key");
  expect(taken.length).toBeGreaterThan(0);
  expect(taken).not.toContain(true);
  await page.getByTestId("amount-key-7").tap();
  await expect(page.getByTestId("transfer-amount")).toHaveValue("7");
});

/** Send to an address, its From sheet about to open. */
async function toFrom(page: Page, project: string) {
  await openPhone(page, "dashpay-registered", "light", "", project.startsWith("android") ? "android" : "ios");
  await settle(page);
  await page.getByTestId("tab-money").tap();
  await settle(page);
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  await settle(page);
}

test("no balance is picked while its sheet slides in, and the one tapped once it is there", async ({ page }, info) => {
  await toFrom(page, info.project.name);
  await page.addStyleTag({ content: SLOW });
  await page.getByTestId("pay-from-fold").tap();
  const row = page.getByTestId("pay-from-core");
  await row.waitFor({ state: "attached" });
  // Where the row is now, on the screen but not at rest.
  const at = await row.evaluate(async (row) => {
    const sheet = row.closest(".sheet")!;
    for (;;) {
      await new Promise((r) => requestAnimationFrame(r));
      const box = row.getBoundingClientRect();
      if (box.bottom < innerHeight) return { x: box.x + box.width / 2, y: box.y + box.height / 2, moving: new DOMMatrixReadOnly(getComputedStyle(sheet).transform).m42 };
    }
  });
  expect(at.moving).toBeGreaterThan(20);
  await page.touchscreen.tap(at.x, at.y);
  await expect(page.locator(".sheet[data-arriving]")).toHaveCount(0);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  await row.tap();
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
});

test("a balance can be picked with no slide, and after one that is cut short", async ({ page }, info) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await toFrom(page, info.project.name);
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
  await page.emulateMedia({ reducedMotion: null });
  await page.addStyleTag({ content: SLOW });
  await page.getByTestId("pay-from-fold").tap();
  const list = page.locator(".sheet .pay-from-list");
  await expect(page.locator(".sheet[data-arriving]")).toHaveCount(1);
  await list.evaluate((list) => list.closest(".sheet")!.getAnimations().forEach((a) => a.cancel()));
  await expect(page.locator(".sheet[data-arriving]")).toHaveCount(0);
  await page.getByTestId("pay-from-platform").tap();
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "platform");
});

// A keyboard, and a screen reader that presses the element itself, aim at no place: nothing passes under them.
for (const by of ["a key", "a press on the element itself"] as const)
  test(`${by} picks a balance while its sheet still slides in`, async ({ page }, info) => {
    await toFrom(page, info.project.name);
    await page.addStyleTag({ content: SLOW });
    await page.getByTestId("pay-from-fold").tap();
    const radio = page.getByTestId("pay-from-core").locator("input");
    await radio.waitFor({ state: "attached" });
    if (by === "a key") {
      await radio.evaluate((radio: HTMLInputElement) => radio.focus());
      await expect(page.locator(".sheet[data-arriving]")).toHaveCount(1);
      await page.keyboard.press("Space");
    } else {
      expect(
        await radio.evaluate((radio: HTMLInputElement) => {
          const sliding = radio.closest(".sheet")!.hasAttribute("data-arriving");
          radio.click();
          return sliding;
        }),
      ).toBe(true);
    }
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
  });

test("a dragged From sheet takes no balance while it goes back", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await toFrom(page, info.project.name);
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").waitFor();
  await settle(page);
  const taken = await goesBack(page, ".pay-from-row");
  expect(taken.length).toBeGreaterThan(0);
  expect(taken).not.toContain(true);
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
});
