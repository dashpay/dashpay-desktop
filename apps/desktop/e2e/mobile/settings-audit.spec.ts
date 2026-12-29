import { expect, test, type Locator } from "./base";
import { fixtureUrl } from "../helpers";
import { expectGroupedRows, groupedRows } from "./listGeometry";
import { fromMore, horizontalOverflow, openPhone, settle, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";

// The design audit's Settings entries that are behaviour or words, not geometry (geometry:
// grouped-list.spec.ts).

test("C-43: Wipe wallet's Continue is off until the sentence is typed, and a phone names no folder", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  const sheet = page.getByTestId("settings-wipe-sheet");
  const go = page.getByTestId("settings-wipe-continue");
  await expect(go).toBeDisabled();
  await expect(page.getByTestId("settings-wipe-phrase")).toBeVisible();
  // The fixture's backups are from before its PIN.
  await expect(page.getByTestId("settings-wipe-keeps")).toHaveText("The earlier backups in the app stay on this device. They open only with a passphrase the wallet had before, never with the PIN. Those made while it had a PIN can't be opened. Before you give this device away, delete the app: that deletes them too.");
  await expect(page.getByTestId("settings-wipe-keeps-copies")).toHaveCount(0);
  await expect(sheet).not.toContainText("/");
  // The warning still says what goes and that the phrase is the only way back.
  await expect(sheet.locator(".settings-wipe-warning")).toContainText("its recovery phrase");
  await expect(sheet.locator(".settings-wipe-warning")).toContainText("only the recovery phrase brings them back");
  const field = page.getByTestId("settings-wipe-sentence");
  await field.fill("I accept");
  await expect(go).toBeDisabled();
  await field.fill(await page.getByTestId("settings-wipe-phrase").innerText());
  await expect(go).toBeEnabled();
  await go.tap();
  await expect(page.getByTestId("settings-wipe-continue")).toHaveCount(0);
});

test("Wipe wallet names the keys too where a wallet holds some no phrase brings back", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const w = world.wallets[1].summary;
    w.hasMnemonic = false;
    world.settings.backups = [];
    emit({ kind: "walletCreated", network: world.launch.network.dirName, walletId: w.walletId });
  });
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  await expect(page.locator(".settings-wipe-warning")).toContainText("only the recovery phrase, or the file or keys you added a wallet with, brings them back");
  await expect(page.getByTestId("settings-wipe-keeps")).toHaveCount(0);
});

test("Remove and Wipe say that backup files may stay where their list could not be read", async ({ page }) => {
  await openPhone(page, "two-wallets", "light", "&fail=backups:rpc");
  await fromMore(page, "settings-wallets");
  await page.locator(".settings-wallet").first().getByText("Remove wallet").tap();
  await expect(page.getByTestId("settings-remove-keeps")).toHaveText("Backup files may stay behind.");
  await openPhone(page, "two-wallets", "light", "&fail=backups:rpc");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  await expect(page.getByTestId("settings-wipe-keeps")).toHaveText("Backup files may stay behind.");
});

test("an empty list of backups read earlier is no answer once a later read fails", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await page.evaluate(() => void (window.__dwFixture!.world.settings.backups = []));
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  await page.getByTestId("settings-wipe-sentence").waitFor();
  await settle(page);
  await expect(page.getByTestId("settings-wipe-keeps")).toHaveCount(0);
  await page.getByTestId("settings-wipe-sheet").locator(".sheet-close").tap();
  await expect(page.getByTestId("settings-wipe-sheet")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.fail("backups", "rpc"));
  await fromMore(page, "settings-wallets");
  await page.locator(".settings-wallet").first().getByText("Remove wallet").tap();
  await expect(page.getByTestId("settings-remove-keeps")).toHaveText("Backup files may stay behind.");
  await page.getByTestId("settings-remove-sheet").locator(".sheet-close").tap();
  await expect(page.getByTestId("settings-remove-sheet")).toHaveCount(0);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  await expect(page.getByTestId("settings-wipe-keeps")).toHaveText("Backup files may stay behind.");
});

for (const some of [true, false])
  test(`Wipe says that backup files may stay until their list is read, with ${some ? "some" : "none"} in it`, async ({ page }) => {
    await openPhone(page, "two-wallets", "light", "&hold=backups");
    if (!some) await page.evaluate(() => void (window.__dwFixture!.world.settings.backups = []));
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-wipe").tap();
    const keeps = page.getByTestId("settings-wipe-keeps");
    await expect(keeps).toHaveText("Backup files may stay behind.");
    await page.evaluate(() => window.__dwFixture!.release("backups"));
    if (some) await expect(keeps).toHaveText(/^The earlier backups in the app stay on this device\./);
    else {
      await settle(page);
      await expect(keeps).toHaveText("Backup files may stay behind.");
    }
  });

test("a wallet with a passphrase still names its backups in Wipe wallet", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  await expect(page.getByTestId("settings-wipe-keeps")).toHaveText("The backups in the app stay on this device. They can restore only the wallets they were made of, each with its last passphrase, or one it had before. One made while the wallet had a PIN may not open. Before you give this device away, delete the app: that deletes them too.");
  await expect(page.locator(".settings-wipe-warning")).toContainText("only the recovery phrase, a backup, or the file or keys you added a wallet with, brings them back");
});

test("the question before fewer backups names no folder on a phone", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-backup-keep").tap();
  await page.getByTestId("settings-backup-keep-1").tap();
  const sheet = page.getByTestId("settings-backup-keep-sheet");
  await expect(sheet).toContainText("each wallet's newest automatic backup on this device");
  await expect(sheet).not.toContainText("/");
});

test("Remove wallet says a passphrase wallet's automatic backups stay", async ({ page }) => {
  await openPhone(page, "two-wallets", "light", "&unlock=passphrase");
  await fromMore(page, "settings-wallets");
  await page.locator(".settings-wallet").first().getByText("Remove wallet").tap();
  await expect(page.getByTestId("settings-remove-keeps")).toHaveText("Its backups stay in the app until you delete the app. They can restore it with the wallet's last passphrase, or one it had before. One made while it had a PIN may not open.");
});

test("Backups shows a PIN wallet its recovery phrase in the place of backup files", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-backups");
  const card = page.getByTestId("settings-phrase-card");
  await expect(card).toContainText("Your recovery phrase is this wallet's backup.");
  for (const id of ["settings-backup", "settings-automatic-backups"]) await expect(page.getByTestId(id)).toHaveCount(0);
  await page.getByTestId("settings-backups-phrase").tap();
  await expect(page.locator('[data-testid^="recovery-"]').first()).toBeVisible();
});

test("Remove wallet offers a phrase never backed up first, where nothing else brings the wallet back", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await page.evaluate(() => {
    const w = window.__dwFixture!.world;
    w.phraseBackups = { ...w.phraseBackups, [w.wallets[0].summary.walletId]: "pending" };
  });
  await fromMore(page, "settings-wallets");
  const remove = (n: number) => page.locator(".settings-wallet").nth(n).getByText("Remove wallet").tap();
  await remove(1);
  await page.getByTestId("settings-remove-sheet").waitFor();
  await expect(page.getByTestId("settings-remove-phrase")).toHaveCount(0);
  await expect(page.getByTestId("settings-remove-keeps")).toHaveCount(0);
  await page.getByTestId("settings-remove-sheet").locator(".sheet-close").tap();
  await remove(0);
  const sheet = page.getByTestId("settings-remove-sheet");
  await expect(sheet).toContainText("You haven't backed up its recovery phrase yet.");
  await expect(sheet).not.toContainText(/or a backup/);
  await expect(page.getByTestId("settings-remove-keeps")).toHaveText("Its earlier backups stay in the app until you delete the app. They open only with a passphrase it had before, never with the PIN. Those made while it had a PIN can't be opened.");
  await page.getByTestId("settings-remove-phrase").tap();
  await expect(sheet).toHaveCount(0);
  await expect(page.locator('[data-testid^="recovery-"]').first()).toBeVisible();
});

test("Wipe wallet says that the kept copies of earlier wallet data go too", async ({ page }) => {
  await openPhone(page, "funded", "light", "&replacedVault=2");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").tap();
  await expect(page.getByTestId("settings-wipe-keeps-copies")).toHaveText(
    "2 earlier copies of your wallet data, kept by a restore or a start over, are deleted too.",
  );
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("C-29, D-05, C-30: at text size 1.3 on an SE, Language never runs into its value, and the value is the option's own words", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 667 });
  await openPhone(page, "fiat", "light", "&textScale=1.3");
  await fromMore(page, "settings-general");
  await settle(page);
  const row = page.getByTestId("settings-language-row");
  // The title's words stay inside its own box: none printed past it.
  expect(await row.locator(".ph-item-title").evaluate((el) => el.scrollWidth <= el.clientWidth + 0.5)).toBe(true);
  const title = (await row.locator(".ph-item-title").boundingBox())!;
  const value = (await row.locator(".ph-item-value").boundingBox())!;
  // Beside the title when both fit; else under it, whole (C2-32).
  if (await row.evaluate((r) => r.hasAttribute("data-value-under"))) expect(value.y, "the value under the title").toBeGreaterThanOrEqual(title.y + title.height - 0.5);
  else expect(title.x + title.width, "the title ends before the value starts").toBeLessThanOrEqual(value.x + 0.5);
  const shown = await row.locator(".ph-item-value").innerText();
  await row.tap();
  await expect(page.getByTestId("settings-language-system")).toHaveText(shown);
});

test("C-63, C-39, C-38: Settings lists every settings page once (Security is More's own row); Advanced never holds one row; no glyph means two things in one list", async ({ page }) => {
  await openPhone(page);
  await tab(page, "more");
  await expect(page.getByTestId("more-group-everyday").getByTestId("more-settings-security")).toBeVisible();
  await page.getByTestId("more-settings").tap();
  const list = page.getByTestId("more-list-settings");
  await expect(list.getByTestId("more-settings-security")).toHaveCount(0);
  await expect(list.getByTestId("more-settings-currency")).toBeVisible();
  // CoinJoin's row is there only for a wallet that asked for CoinJoin (more-hub.spec.ts).
  await expect(list.getByTestId("more-settings-coinjoin")).toHaveCount(0);
  const glyphs = (root: Locator) => root.locator(".more-row-icon svg").evaluateAll((els) => els.map((e) => e.innerHTML));
  for (const g of [await glyphs(list)]) expect(new Set(g).size, "glyphs in Settings").toBe(g.length);
  await page.getByTestId("compact-back").tap();
  const advanced = page.getByTestId("more-advanced");
  if (await advanced.isVisible()) {
    await advanced.tap();
    expect(await page.getByTestId("more-list-advanced").locator(".more-row").count()).toBeGreaterThan(1);
  } else await expect(page.getByTestId("more-tools")).toBeVisible();
});

test("C-37: the profile is a card of its own; the rows under it are a group of their own", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await tab(page, "more");
  const profile = page.getByTestId("more-group-profile");
  await expect(profile.locator(".more-profile")).toBeVisible();
  await expect(profile.locator(".ph-item")).toHaveCount(0);
  await expect(page.getByTestId("more-group-everyday").getByTestId("more-marketplace")).toBeVisible();
});

test("C-41: CoinJoin's Restore defaults is an action in a group of its own, in the link colour", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-coinjoin");
  const restore = page.getByTestId("settings-coinjoin-restore");
  await expect(page.getByTestId("settings-coinjoin-restore-card").locator(".ph-item")).toHaveCount(1);
  const [title, link] = await restore.evaluate((el) => {
    const probe = document.createElement("span");
    probe.style.color = "var(--dw-role-text-link)";
    document.body.append(probe);
    const want = getComputedStyle(probe).color;
    probe.remove();
    return [getComputedStyle(el.querySelector(".ph-item-title")!).color, want];
  });
  expect(title).toBe(link);
});

test("C-44: what protects the wallet is a line under the group, not a row in it", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device");
  await fromMore(page, "settings-security");
  const state = page.getByTestId("settings-encryption-state");
  await expect(state).toHaveText("Protected by Face ID and your iPhone passcode");
  expect(await state.evaluate((el) => el.closest(".settings-card") === null)).toBe(true);
});

test("C-42: Connected apps' actions are rows of the group", async ({ page }) => {
  await openPhone(page, "dashpay-connected-apps");
  await fromMore(page, "settings-advanced");
  for (const id of ["connected-apps-connect", "connected-apps-refresh"]) await expect(page.getByTestId(id)).toHaveClass(/\bph-item\b/);
});

test("C-23: removing a funded wallet says what it holds once, in one box", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await fromMore(page, "settings-wallets");
  await page.locator(".settings-wallet").first().getByText("Remove wallet").tap();
  const sheet = page.getByTestId("settings-remove-sheet");
  await expect(sheet.getByTestId("settings-remove-funded")).toBeVisible();
  await expect(sheet.locator(".sheet-warning")).toHaveCount(1);
});

test("C-46: adding a wallet goes back from the top bar, with no separate Cancel", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-wallets");
  await page.getByTestId("settings-add-wallet").tap();
  await expect(page.getByTestId("onboarding")).toBeVisible();
  await expect(page.getByTestId("onboarding-cancel")).toHaveCount(0);
  await page.getByTestId("onboarding-back").tap();
  await expect(page.getByTestId("onboarding")).toHaveCount(0);
  await expect(page.getByTestId("page-settings")).toBeVisible();
});

test("C-08, C-61: More's, Contacts' and Add contact's search fields look the same, with one clear mark", async ({ page }) => {
  const os = test.info().project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "dashpay-registered", "light", "", os);
  const look = (field: Locator) => field.evaluate((el) => ({ bg: getComputedStyle(el).backgroundColor, h: Math.round(el.getBoundingClientRect().height) }));
  await tab(page, "more");
  const more = await look(page.getByTestId("more-search"));
  await tab(page, "contacts");
  // The same fill; Contacts' height comes with its own field (the DashPay screens adopt SearchField).
  expect((await look(page.getByTestId("contacts-search"))).bg).toBe(more.bg);
  await page.getByTestId("contacts-search").locator("input").fill("a");
  await expect(page.getByTestId("contacts-search-clear")).toBeVisible();
  await tab(page, "more");
  await page.getByTestId("more-search").fill("a");
  await expect(page.getByTestId("more-search-clear")).toBeVisible();
  // A tap's size: 44 pt on iOS, 48 dp on Android.
  expect(more.h).toBe(os === "android" ? 48 : 44);
});

test("C-58: in dark, the selected segment stands clear of its track", async ({ page }) => {
  await openPhone(page, "governance", "dark");
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  const ratio = await page.getByTestId("governance-filter").evaluate((track) => {
    // rgb(0–255[, a]) or color(srgb 0–1[ / a]), as [r, g, b] 0–255 and alpha.
    const parse = (c: string) => {
      const n = c.match(/[\d.]+/g)!.map(Number);
      const rgb = c.startsWith("color(") ? n.slice(0, 3).map((v) => v * 255) : n.slice(0, 3);
      return { rgb, a: n.length > 3 ? n[3] : 1 };
    };
    const over = (top: string, under: number[]) => {
      const { rgb, a } = parse(top);
      return rgb.map((v, i) => v * a + under[i] * (1 - a));
    };
    const lum = (rgb: number[]) => {
      const [r, g, b] = rgb.map((v) => v / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const page = parse(getComputedStyle(document.body).backgroundColor).rgb;
    const trackFill = over(getComputedStyle(track).backgroundColor, page);
    const on = track.querySelector('.segment[aria-pressed="true"]')!;
    const thumb = over(getComputedStyle(on).backgroundColor, trackFill);
    const [a, b] = [lum(thumb), lum(trackFill)];
    return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
  });
  // Against its own track: 1.87:1 before, 2.75:1 now.
  expect(ratio).toBeGreaterThanOrEqual(2.4);
});

test("C-66: in Arabic the PIN pad still reads 1 2 3 from the left", async ({ page }) => {
  await openPhone(page, "funded", "light", "&lang=ar");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-security-recovery-phrase").tap();
  const keys = page.locator(".pin-keys").first();
  await keys.waitFor();
  // The sheet slides up: both keys read once it has stopped, in the same frame.
  await settle(page);
  const { one, three } = await keys.evaluate((pad) => {
    const x = (re: RegExp) => ({ x: [...pad.querySelectorAll<HTMLElement>("[data-testid]")].find((k) => re.test(k.dataset.testid!))!.getBoundingClientRect().x });
    return { one: x(/pin-key-1$/), three: x(/pin-key-3$/) };
  });
  expect(one.x).toBeLessThan(three.x);
});

test("C-62: the recovery phrase sheet keeps one height from the PIN to Done, and Done follows the words", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-security-recovery-phrase").tap();
  const sheet = page.getByTestId("recovery-phrase");
  await page.getByTestId("recovery-passphrase-pin-keys").waitFor();
  await settle(page);
  const before = (await sheet.boundingBox())!;
  expect(before.height, "not the whole screen").toBeLessThan(page.viewportSize()!.height - 120);
  await enterPin(page, "recovery-passphrase-pin", FIXTURE_PIN_DIGITS);
  await page.getByTestId("recovery-words").waitFor();
  await settle(page);
  expect(await sheet.boundingBox()).toEqual(before);
  const words = (await page.getByTestId("recovery-words").boundingBox())!;
  const done = (await page.getByTestId("recovery-done").boundingBox())!;
  expect(done.y - (words.y + words.height), "no void between the words and Done").toBeLessThanOrEqual(32);
});

test("C-35: Report a problem's kind is a row of a group; its menu still drops over the sheet", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "help-contact");
  const trigger = page.getByTestId("contact-support-kind");
  expect(await trigger.evaluate((el) => getComputedStyle(el).borderTopWidth)).toBe("0px");
  expectGroupedRows(await groupedRows(page.getByTestId("contact-support")));
  await trigger.tap();
  await page.getByTestId("contact-support-kind-menu").waitFor();
  expect(await horizontalOverflow(page), "the open menu stays inside the sheet").toEqual([]);
});

for (const theme of ["light", "dark"] as const)
  test(`a primary that can't be pressed yet is the primary's blue, faded, its label readable (${theme})`, async ({ page }) => {
    await openPhone(page, "funded", theme);
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-wipe").tap();
    const go = page.getByTestId("settings-wipe-continue");
    await expect(go).toBeDisabled();
    const { bg, want, grey, ratio } = await go.evaluate((el) => {
      const probe = (background: string) => {
        const p = document.createElement("span");
        p.style.background = background;
        document.body.append(p);
        const c = getComputedStyle(p).backgroundColor;
        p.remove();
        return c;
      };
      const rgb = (c: string) => {
        const n = c.match(/[\d.]+/g)!.slice(0, 3).map(Number);
        return c.startsWith("color(") ? n.map((v) => v * 255) : n;
      };
      const lum = (c: string) => {
        const [r, g, b] = rgb(c).map((v) => v / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
        return 0.2126 * r + 0.7152 * g + 0.0722 * b;
      };
      const s = getComputedStyle(el);
      const [a, b] = [lum(s.backgroundColor), lum(s.color)];
      return {
        bg: s.backgroundColor,
        want: probe("color-mix(in srgb, var(--dw-role-accent) 70%, var(--dw-role-card))"),
        grey: probe("var(--dw-c-button-tinted-gray-background)"),
        ratio: (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05),
      };
    });
    expect(bg).toBe(want);
    expect(bg).not.toBe(grey);
    expect(ratio).toBeGreaterThanOrEqual(3);
  });

test("a switch row without a glyph (a narrow desktop window's Updates) keeps its switch at the row's end", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  // No ?device=: a computer's window, narrow enough for the compact layout.
  await page.goto(fixtureUrl("funded", "light"));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await fromMore(page, "settings-security");
  await page.getByTestId("page-settings").waitFor();
  await settle(page);
  // The fixture has no glyph-less switch: a copy of one, its glyph taken out, in the same card.
  const [input, title, inputEnd, rowEnd] = await page.locator(".page-settings .settings-card .checkbox-row.ph-item").first().evaluate((row) => {
    const copy = row.cloneNode(true) as HTMLElement;
    copy.querySelector(".more-row-icon")?.remove();
    copy.removeAttribute("data-testid");
    row.parentElement!.append(copy);
    const box = copy.querySelector('input[type="checkbox"]')!.getBoundingClientRect();
    return [box.x, copy.querySelector(".ph-item-title")!.getBoundingClientRect().x, box.right, copy.getBoundingClientRect().right];
  });
  expect(input, "the switch after the name").toBeGreaterThan(title);
  expect(Math.abs(rowEnd - 16 - inputEnd), "the switch ends at the row's inset").toBeLessThanOrEqual(1);
});

for (const [outcome, says] of [
  [false, "wasn't saved outside the app"],
  [null, "Did you save the backup?"],
  [true, "The backup was saved."],
] as const)
  test(`a backup is called saved only where the share sheet says so (${outcome})`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&unlock=passphrase");
    await page.evaluate((o) => void (window.__dwFixture!.world.settings.shareOutcome = o), outcome);
    await fromMore(page, "settings-backups");
    await page.getByTestId("settings-backup").tap();
    await page.getByTestId("settings-backup-write").tap();
    const sheet = page.getByTestId("settings-backup-sheet");
    await expect(sheet).toContainText(says);
    if (outcome !== true) await expect(sheet).not.toContainText("The backup was saved.");
    await expect(page.getByTestId("settings-backup-write")).toHaveCount(outcome === false ? 1 : 0);
    await expect(page.getByTestId("settings-backup-saved-it")).toHaveCount(outcome === null ? 1 : 0);
  });

test("a share sheet that closes unsaved behind the lock is told of after the unlock", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  const release = await page.evaluateHandle(() => {
    window.__dwFixture!.world.settings.shareOutcome = false;
    return window.__dwFixture!.hold("backup_wallet", undefined, true);
  });
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-backup").tap();
  await page.getByTestId("settings-backup-write").tap();
  await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke("lock"));
  await page.getByTestId("lock-field").waitFor();
  await release.evaluate((answer) => answer());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-submit").tap();
  await expect(page.getByTestId("settings-backup-sheet")).toContainText("wasn't saved outside the app");
  await expect(page.getByTestId("settings-backup-write")).toBeEnabled();
});
