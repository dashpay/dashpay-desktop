import { expect, test, type Page, type TestInfo } from "./base";
import { MAIN_PHRASE, PREFIX_END_PHRASE } from "../../src/fixture/vault";
import { box, expectOnePad, expectSameCentre, expectStacked, expectTarget, firstLine } from "./geometry";
import { fromMore, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";
import { sendFromDash } from "../helpers";

// The design audit's first-run and PIN entries (A-39…A-46, A-60…A-64, A-71), each held to the
// audit's own measurement: one pad everywhere a PIN is typed, centred groups, reserved lines.

const osOf = (info: TestInfo) => (info.project.name === "android-chromium" ? "android" : "ios");
const SE = { width: 375, height: 667 };

async function setPin(page: Page, info: TestInfo, extra = "") {
  await openPhone(page, "no-wallet", "light", extra, osOf(info));
  await page.getByTestId("onboarding-create").tap();
  await page.getByTestId("onboarding-pin-keys").waitFor();
  await settle(page);
}

async function lockPad(page: Page, info: TestInfo, extra = "") {
  await openPhone(page, "funded", "light", `&prompt=cancel${extra}`, osOf(info));
  await fromMore(page, "lock");
  await expect(page.getByTestId("lock-screen")).toHaveAttribute("data-unlock", "pin");
  await page.getByTestId("fixture-system-prompt").waitFor({ state: "detached" }).catch(() => undefined);
  await settle(page);
}

async function toPhraseStep(page: Page, info: TestInfo) {
  await setPin(page, info);
  await enterPin(page, "onboarding-pin", PIN);
  await enterPin(page, "onboarding-pin", PIN);
  const yes = page.getByTestId("onboarding-biometric-yes");
  await yes.or(page.getByTestId("onboarding-backup-now")).first().waitFor();
}

/** A colour a token resolves to, as the browser writes it. */
const tokenColour = (page: Page, token: string) =>
  page.evaluate((t) => {
    const probe = document.createElement("span");
    probe.style.color = `var(${t})`;
    document.body.append(probe);
    const c = getComputedStyle(probe).color;
    probe.remove();
    return c;
  }, token);

test.describe("A-42: one PIN pad wherever a PIN is typed", () => {
  test("Set PIN, the lock screen, Change PIN and the payment review draw the same keys", async ({ page }, info) => {
    await setPin(page, info);
    const onboarding = await expectOnePad(page, "onboarding-pin");

    await lockPad(page, info);
    const lock = await expectOnePad(page, "lock-pin");
    // Both full screens: one key size, one grid.
    expect(Math.abs(lock.size - onboarding.size), `key ${lock.size} vs ${onboarding.size}`).toBeLessThanOrEqual(0.5);
    expect(Math.abs(lock.down - onboarding.down)).toBeLessThanOrEqual(0.5);

    await openPhone(page, "funded", "light", "", osOf(info));
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-change-pin").tap();
    await page.getByTestId("settings-pin-keys").waitFor();
    await settle(page);
    const sheet = await expectOnePad(page, "settings-pin");
    // A sheet's pad is no taller than the flat pad it replaced: four min(52px, 5.8svh) rows, 4 px apart.
    const vh = page.viewportSize()!.height;
    expect(sheet.bottom - sheet.top).toBeLessThanOrEqual(4 * Math.min(52, 0.058 * vh) + 12 + 0.5);
  });

  test("on an SE a sheet's pad is no taller than the flat keys it replaced", async ({ page }, info) => {
    test.skip(osOf(info) !== "ios", "an iPhone's size");
    await page.setViewportSize(SE);
    await openPhone(page, "funded", "light", "", osOf(info));
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-change-pin").tap();
    await page.getByTestId("settings-pin-keys").waitFor();
    await settle(page);
    const sheet = await expectOnePad(page, "settings-pin");
    expect(sheet.bottom - sheet.top).toBeLessThanOrEqual(4 * Math.min(52, 0.058 * SE.height) + 12 + 0.5);
  });

  for (const size of [{ width: 390, height: 844 }, { width: 375, height: 667 }, { width: 360, height: 740 }, { width: 360, height: 640 }])
    test(`a sheet's digits are the keypad's size, never scaled to the key, at ${size.width} × ${size.height}`, async ({ page }, info) => {
      await page.setViewportSize(size);
      await openPhone(page, "funded", "light", "", osOf(info));
      const want = await page.evaluate(() => {
        const p = document.createElement("span");
        p.style.fontSize = "var(--keypad-key-size)";
        document.body.append(p);
        const v = parseFloat(getComputedStyle(p).fontSize);
        p.remove();
        return v;
      });
      await fromMore(page, "settings-security");
      await page.getByTestId("settings-change-pin").tap();
      await page.getByTestId("settings-pin-keys").waitFor();
      const got = await page.getByTestId("settings-pin-key-5").evaluate((k) => parseFloat(getComputedStyle(k).fontSize));
      expect(got, `digit ${got} px, keypad ${want} px`).toBe(want);
      expect(got).toBeGreaterThanOrEqual(22);
    });

  for (const size of [{ width: 390, height: 844 }, { width: 360, height: 740 }])
    test(`a full-screen pad keeps its 16 px row gap on a tall phone, ${size.width} × ${size.height}`, async ({ page }, info) => {
      await page.setViewportSize(size);
      await setPin(page, info);
      expect(Math.abs((await expectOnePad(page, "onboarding-pin")).down - 16)).toBeLessThanOrEqual(0.5);
      await lockPad(page, info);
      expect(Math.abs((await expectOnePad(page, "lock-pin")).down - 16)).toBeLessThanOrEqual(0.5);
    });

  test("the payment review's pad is the same pad", async ({ page }, info) => {
    await openPhone(page, "fiat", "light", "&unlock=pin-nobio", osOf(info));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.25");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    await page.getByTestId("pay-confirm-pin-keys").waitFor();
    await settle(page);
    await expectOnePad(page, "pay-confirm-pin");
  });

  test("right to left, 0 and Delete keep their places on every pad", async ({ page }, info) => {
    await setPin(page, info, "&lang=ar");
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
    await expectOnePad(page, "onboarding-pin");
    await lockPad(page, info, "&lang=ar");
    await expectOnePad(page, "lock-pin");
  });
});

test.describe("A-60, A-41, A-64: Set PIN", () => {
  test("the title, dots and line are centred above the keys, and a mismatch is said as the lock says a wrong PIN", async ({ page }, info) => {
    await setPin(page, info);
    const head = await box(page.locator(".pin-step-head"));
    const title = await box(page.locator(".pin-step-head .onboarding-title"));
    const empty = await box(page.getByTestId("onboarding-pin-status"));
    const keys = await box(page.getByTestId("onboarding-pin-keys"));
    // A-60: the group in the middle of the space above the keys (was 170 pt of void under it).
    expect(Math.abs(title.y - head.y - (head.bottom - empty.bottom)), `above ${title.y - head.y}, below ${head.bottom - empty.bottom}`).toBeLessThanOrEqual(1);
    expect(keys.y).toBeGreaterThanOrEqual(head.bottom - 0.5);

    await enterPin(page, "onboarding-pin", PIN);
    await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
    await enterPin(page, "onboarding-pin", "654321");
    const status = page.getByTestId("onboarding-pin-status");
    await expect(status).toHaveText("Doesn't match");
    // A-41: the problem colour and weight, in the line kept for it: nothing moves.
    await expect(status).toHaveCSS("color", await tokenColour(page, "--dw-role-danger"));
    await expect(status).toHaveCSS("font-weight", "600");
    const said = await box(status);
    expect(Math.abs(said.y - empty.y) + Math.abs(said.h - empty.h)).toBeLessThanOrEqual(0.5);
    expect(Math.abs((await box(page.getByTestId("onboarding-pin-keys"))).y - keys.y)).toBeLessThanOrEqual(0.5);
    await expect(page.getByTestId("onboarding-pin-dots")).toHaveAttribute("data-count", "0");
  });

  test("A-64: the passphrase is one quiet link, a full target, straight to its step", async ({ page }, info) => {
    await setPin(page, info);
    const link = page.getByTestId("onboarding-use-passphrase");
    await expect(link).toHaveText("Use a passphrase");
    await expectTarget(link, osOf(info), "Use a passphrase");
    await link.tap();
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
  });

  test("at text size 1.3 on an SE nothing overlaps and the pad is on screen", async ({ page }, info) => {
    await page.setViewportSize(SE);
    await setPin(page, info, "&textScale=1.3");
    const parts: [string, import("./geometry").Box][] = [
      ["header", await box(page.locator(".onboarding-header"))],
      ["title", await box(page.locator(".pin-step-head .onboarding-title"))],
      ["dots", await box(page.getByTestId("onboarding-pin-dots"))],
      ["status", await box(page.getByTestId("onboarding-pin-status"))],
      ["keys", await box(page.getByTestId("onboarding-pin-keys"))],
      ["link", await box(page.getByTestId("onboarding-use-passphrase"))],
    ];
    expectStacked(parts);
    expect(parts.at(-1)![1].bottom).toBeLessThanOrEqual(SE.height);
  });
});

test.describe("A-39, A-40: the offers after the PIN", () => {
  test("Use Face ID? and Back up your wallet: one emblem size and colour, one Not now", async ({ page }, info) => {
    await toPhraseStep(page, info);
    const glyph = async () =>
      page.locator(".onboarding-protect-art > svg").evaluate((g) => {
        const s = getComputedStyle(g);
        return { w: s.width, h: s.height, colour: s.stroke === "none" ? s.color : s.stroke };
      });
    const yes = page.getByTestId("onboarding-biometric-yes");
    let offer: Awaited<ReturnType<typeof glyph>> | null = null;
    let no: { bg: string; fg: string; h: number; text: string } | null = null;
    const look = (id: string) =>
      page.getByTestId(id).evaluate((b) => ({ bg: getComputedStyle(b).backgroundColor, fg: getComputedStyle(b).color, h: b.getBoundingClientRect().height, text: b.textContent ?? "" }));
    if (await yes.isVisible()) {
      offer = await glyph();
      no = await look("onboarding-biometric-no");
      await page.getByTestId("onboarding-biometric-no").tap();
    }
    await page.getByTestId("onboarding-backup-now").waitFor();
    await settle(page);
    const backup = await glyph();
    expect(backup.w).toBe("48px");
    expect(backup.h).toBe("48px");
    expect(backup.colour).toBe(await tokenColour(page, "--dw-role-accent"));
    const later = await look("onboarding-backup-later");
    expect(later.text).toBe("Not now");
    if (offer && no) {
      expect(offer).toEqual(backup);
      expect(later).toEqual(no);
    }
  });
});

test.describe("A-43, A-62: the phrase and its check", () => {
  test("the phrase step's lines are short, and Verify's wrong-word line is centred under the centred step", async ({ page }, info) => {
    await toPhraseStep(page, info);
    const yes = page.getByTestId("onboarding-biometric-yes");
    if (await yes.isVisible()) await yes.tap();
    await page.getByTestId("onboarding-backup-now").tap();
    await page.getByTestId("onboarding-showPhrase").waitFor();
    await expect(page.locator(".onboarding-text").first()).toHaveText("Write these words down, in order, and keep them safe. Anyone with them can take your Dash.");
    await expect(page.locator(".check-row").filter({ has: page.getByTestId("onboarding-written-down") })).toHaveText("I've saved my phrase somewhere safe");
    await page.getByTestId("onboarding-written-down").check();
    await page.getByTestId("onboarding-phrase-continue").tap();
    await page.getByTestId("onboarding-verifyPhrase").waitFor();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Verify your phrase");
    const mistake = page.getByTestId("verify-mistake");
    const chips = page.getByTestId("verify-chip");
    for (let i = (await chips.count()) - 1; i >= 0 && !((await mistake.textContent()) ?? "").trim(); i--) await chips.nth(i).tap();
    await expect(mistake).toHaveText("Wrong word. Try again.");
    const title = await box(page.getByRole("heading", { level: 1 }));
    expectSameCentre(await firstLine(mistake), title, "x", "the wrong-word line under the title");
  });
});

test.describe("A-44, A-45, A-46, A-63: restore", () => {
  async function restore(page: Page, info: TestInfo) {
    await openPhone(page, "no-wallet", "light", "", osOf(info));
    await page.getByTestId("onboarding-restore").tap();
    await page.getByTestId("restore-input").waitFor();
  }

  test("the suggestions run to the screen's edge and rest at the gutter", async ({ page }, info) => {
    await restore(page, info);
    await page.getByTestId("restore-input").fill("address army metal bo");
    const strip = await box(page.locator(".phrase-suggestions"));
    const field = await box(page.getByTestId("restore-input"));
    expect(Math.abs(strip.x)).toBeLessThanOrEqual(0.5);
    expect(Math.abs(strip.right - page.viewportSize()!.width)).toBeLessThanOrEqual(0.5);
    expect(Math.abs((await box(page.getByTestId("restore-suggestion").first())).x - field.x)).toBeLessThanOrEqual(0.5);
  });

  for (const [size, scale] of [[{ width: 360, height: 640 }, "1"], [{ width: 360, height: 640 }, "1.3"], [null, "1"]] as const)
    test(`A2-08, A06: the wallet's age and Advanced options sit right under the field, on screen at rest, with no hint line${size ? ` at 360 × 640, text ${scale}` : ""}`, async ({ page }, info) => {
      if (size) await page.setViewportSize(size);
      await openPhone(page, "no-wallet", "light", `&textScale=${scale}`, osOf(info));
      await page.getByTestId("onboarding-restore").tap();
      await page.getByTestId("restore-input").waitFor();
      await settle(page);
      await expect(page.getByTestId("restore-bip39-hint")).toHaveCount(0);
      await expect(page.getByText(/extra recovery word, enter it/)).toHaveCount(0);
      const link = page.getByTestId("restore-advanced");
      // Closed, the options name the extra recovery word they hold: a wallet made with one needs it.
      await expect(link).toHaveText("Advanced options: extra recovery word");
      await expect(link).toBeInViewport({ ratio: 1 });
      // No hole: the field, its verdict line (kept), when the wallet was first used, then Advanced options.
      const age = await box(page.locator(".first-used"));
      const gap = age.y - (await box(page.getByTestId("restore-input"))).bottom;
      expect(gap, `field to question ${gap}`).toBeLessThanOrEqual(56);
      expect((await box(link)).y - age.bottom).toBeLessThanOrEqual(56);
      // Rest, typing (the chips float over the link) and filled: nothing below moves.
      const at = async () => [await box(link), await box(page.getByTestId("restore-finish"))];
      const before = await at();
      await page.getByTestId("restore-input").fill("address army metal bo");
      await expect(page.getByTestId("restore-suggestion").first()).toBeVisible();
      expect(await at()).toEqual(before);
      await page.getByTestId("restore-input").fill(MAIN_PHRASE);
      await expect(page.getByTestId("restore-finish")).toBeEnabled();
      expect(await at()).toEqual(before);
    });

  test("a phrase Continue can take always shows Advanced options, one tap from the field", async ({ page }, info) => {
    await restore(page, info);
    const input = page.getByTestId("restore-input");
    // A valid phrase whose last word starts other words ("act"), the field then left (the keyboard put away).
    await input.fill(PREFIX_END_PHRASE);
    await input.blur();
    await expect(page.getByTestId("restore-finish")).toBeEnabled();
    await expect(page.getByTestId("restore-suggestion")).toHaveCount(0);
    for (const id of ["restore-advanced"]) {
      const part = page.getByTestId(id);
      await expect(part).toBeVisible();
      await expect(part).toBeInViewport({ ratio: 1 });
      const b = await box(part);
      const hit = await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.closest("[data-testid]")?.getAttribute("data-testid"), [b.cx, b.cy]);
      expect(hit, `${id} is what a tap at its centre reaches`).toBe(id);
    }
    await page.getByTestId("restore-advanced").tap();
    await expect(page.getByTestId("restore-bip39")).toBeVisible();
  });

  test("a last word no word starts with is marked and named at once, in the line kept for it", async ({ page }, info) => {
    await restore(page, info);
    const input = page.getByTestId("restore-input");
    await input.fill("address army metal bo");
    await expect(page.getByTestId("restore-marks")).toHaveCount(0);
    await expect(page.getByTestId("restore-problem")).toHaveCount(0);
    const before = await box(input);
    await input.fill("address army metal boil club conduct ill trash thing dynamic trumpet zzzz");
    await expect(page.getByTestId("restore-problem")).toHaveText("“zzzz” isn't in the word list.");
    await expect(page.getByTestId("restore-marks").locator("mark")).toHaveText("zzzz");
    await expect(page.getByTestId("restore-finish")).toBeDisabled();
    const after = await box(input);
    expect(Math.abs(after.y - before.y) + Math.abs(after.h - before.h)).toBeLessThanOrEqual(0.5);
  });

  test("Advanced options is a full target, and its radios sit on their first line", async ({ page }, info) => {
    await restore(page, info);
    const link = page.getByTestId("restore-advanced");
    await expectTarget(link, osOf(info), "Advanced options");
    await link.tap();
    await page.getByTestId("restore-advanced-sheet").waitFor();
    await settle(page);
    await expect(page.locator(".check-row").filter({ has: page.getByTestId("restore-core-compat") })).toHaveText("Dash Core phrase");
    for (const id of ["restore-scan-genesis", "restore-scan-height"]) {
      const row = page.locator(".check-row").filter({ has: page.getByTestId(id) });
      expectSameCentre(await box(page.getByTestId(id)), await firstLine(row), "y", `${id} on its first line`);
    }
    for (const [id, label] of [["restore-scan-genesis", "From the beginning"], ["restore-scan-height", "From a block height"]])
      await expect(page.locator(".check-row").filter({ has: page.getByTestId(id) })).toHaveText(label);
    // The beginning (the default) needs no line: no help paragraph on a phone.
    await expect(page.getByTestId("restore-scan-genesis")).toBeChecked();
    await expect(page.getByTestId("restore-scan-start")).toHaveCount(0);
    await expect(page.getByTestId("restore-first-block-slow")).toHaveCount(0);
    // The legend on the labels' edge.
    const legend = await firstLine(page.locator(".scan-start-title"));
    const label = await firstLine(page.locator(".check-row").filter({ has: page.getByTestId("restore-core-compat") }));
    expect(Math.abs(legend.x - label.x), `legend ${legend.x}, label ${label.x}`).toBeLessThanOrEqual(1);
    // A block height not yet given: the line says where the scan starts.
    await page.getByTestId("restore-scan-height").check();
    await expect(page.getByTestId("restore-scan-start")).toHaveText("The scan starts at the first block.");
  });
});

test("A-61: Back sits on the wordmark's centre line, the chip a full step above the step bars", async ({ page }, info) => {
  await setPin(page, info);
  const back = await box(page.getByTestId("onboarding-back"));
  const logo = await box(page.locator(".onboarding-logo"));
  expectSameCentre(back, logo, "y", "Back and the wordmark");
  const chip = await box(page.getByTestId("onboarding-network-capsule"));
  const bars = await box(page.getByTestId("onboarding-progress"));
  expect(bars.y - chip.bottom, `chip to bars ${bars.y - chip.bottom}`).toBeGreaterThanOrEqual(12 - 0.5);
});

test.describe("A-71: the lock screen", () => {
  test("its PIN dots are white as the rest, its keys are not stretched, its digits stay in the key at SE 1.3", async ({ page }, info) => {
    await page.setViewportSize(SE);
    await lockPad(page, info, "&textScale=1.3");
    const ink = await page.getByTestId("lock-screen").locator(".pin-title").evaluate((t) => getComputedStyle(t).color);
    const ring = await page.getByTestId("lock-pin-dots").locator(".pin-dot").first().evaluate((d) => getComputedStyle(d).boxShadow);
    expect(ring.startsWith(ink), `dot ring ${ring}, ink ${ink}`).toBe(true);
    const pad = await expectOnePad(page, "lock-pin");
    // A short phone takes its room from the gaps (10 down), never from the keys.
    expect(pad.across).toBeLessThanOrEqual(24.5);
    expect(pad.down).toBeGreaterThanOrEqual(9.5);
    // The keys' widened targets (half a gap past each key) end above the quick row under the pad.
    const reach = await page.getByTestId("lock-pin-key-0").evaluate((k) => k.getBoundingClientRect().bottom - parseFloat(getComputedStyle(k, "::after").bottom));
    const quick = await box(page.getByTestId("lock-quick"));
    expect(reach, `targets end at ${reach}, the quick row starts at ${quick.y}`).toBeLessThanOrEqual(quick.y);
  });

  test("a device unlock's caption sits a step under its disc", async ({ page }, info) => {
    await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel", osOf(info));
    await fromMore(page, "lock");
    await page.getByTestId("lock-device").waitFor();
    await page.getByTestId("fixture-system-prompt").waitFor({ state: "detached" }).catch(() => undefined);
    await settle(page);
    const face = await box(page.getByTestId("lock-device").locator(".phone-dial-face"));
    const label = await firstLine(page.getByTestId("lock-device").locator(".phone-unlock-label"));
    const gap = label.y - face.bottom;
    expect(gap, `disc to caption ${gap}`).toBeGreaterThanOrEqual(10);
    expect(gap, `disc to caption ${gap}`).toBeLessThanOrEqual(20);
  });
});

test.describe("A2-13, A2-16: one lock screen for every kind of wallet", () => {
  async function lockOf(page: Page, info: TestInfo, unlock: string) {
    await openPhone(page, "funded", "light", `&prompt=cancel&unlock=${unlock}`, osOf(info));
    await fromMore(page, "lock");
    await page.getByTestId("lock-quick").waitFor();
    await settle(page);
    const tiles = page.getByTestId("lock-quick").locator(":scope > *");
    return { logo: await box(page.getByTestId("lock-brand").locator(".lock-logo")), tile: await box(tiles.first()), tiles: await tiles.count() };
  }

  test("PIN, phone-lock and passphrase wallets share the wordmark and the quick actions", async ({ page }, info) => {
    const pin = await lockOf(page, info, "pin");
    for (const unlock of ["device", "passphrase"]) {
      const other = await lockOf(page, info, unlock);
      for (const k of ["x", "y", "w", "h"] as const) {
        expect(Math.abs(other.logo[k] - pin.logo[k]), `${unlock} wordmark ${k}`).toBeLessThanOrEqual(0.5);
        expect(Math.abs(other.tile[k] - pin.tile[k]), `${unlock} quick action ${k}`).toBeLessThanOrEqual(0.5);
      }
      expect(other.tiles).toBe(pin.tiles);
    }
    await expect(page.getByTestId("lock-receive")).toHaveText("Quick receive");
  });

  test("a phone-lock wallet's screen has its heading for a screen reader", async ({ page }, info) => {
    await lockOf(page, info, "device");
    await expect(page.getByRole("heading", { level: 1, name: "Welcome back" })).toHaveCount(1);
    await lockOf(page, info, "biometric");
    await expect(page.getByRole("heading", { level: 1, name: "Unlock wallet" })).toHaveCount(1);
  });

  test("a PIN lock whose PIN is gone has its heading for a screen reader", async ({ page }, info) => {
    await openPhone(page, "funded", "light", "&prompt=cancel&pinFailed=10", osOf(info));
    await fromMore(page, "lock");
    await page.getByTestId("lock-forgot").waitFor();
    await expect(page.getByRole("heading", { level: 1, name: "Unlock wallet" })).toHaveCount(1);
  });

  test("Quick receive on a phone closes by its ×, with no second Done", async ({ page }, info) => {
    await lockOf(page, info, "pin");
    await page.getByTestId("lock-receive").tap();
    await page.getByTestId("quick-receive-qr").waitFor();
    await expect(page.getByTestId("quick-receive-done")).toHaveCount(0);
    await page.getByTestId("quick-receive").getByRole("button", { name: "Close" }).tap();
    await expect(page.getByTestId("quick-receive")).toHaveCount(0);
  });
});

test("A2-14: the lock's escape is a full target", async ({ page }, info) => {
  await lockPad(page, info);
  await expectTarget(page.getByTestId("lock-forgot"), osOf(info), "Forgot PIN?");
});

test("A2-15: a wrong PIN says Wrong PIN, with no count while many tries remain", async ({ page }, info) => {
  await lockPad(page, info);
  await enterPin(page, "lock-pin", "000000");
  await expect(page.getByTestId("lock-error")).toHaveText("Wrong PIN");
});
