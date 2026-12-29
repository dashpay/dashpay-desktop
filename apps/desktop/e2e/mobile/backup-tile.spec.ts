import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// A phone's Home while the wallet has a backup to make: a Back up tile takes Send's place in the user's bar
// (the last slot that is not Receive when the bar has no Send), and opens the phrase and its check, or Settings ▸ Backups for a
// wallet whose funds need a backup file. No sentence, no Remind me tomorrow, no Dismiss; Send is in the
// Money button meanwhile. Once the backup is made the tile goes, Send is back in its place, and nothing else
// on Home moves. The editor shows the tile but cannot move or replace it, nor the shortcut under it.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const tile = (page: Page) => page.getByTestId("shortcut-phrase-backup");
const items = (page: Page) => page.locator('[data-testid="shortcut-card"] .shortcut-item');
const ids = (page: Page) => items(page).evaluateAll((els) => els.map((el) => (el as HTMLElement).dataset.testid));

/** Every box on Home that could move; a title only where the same shortcut is shown before and after. */
async function homeBoxes(page: Page) {
  return page.evaluate(() => {
    const out: Record<string, number[]> = {};
    const put = (name: string, el: Element | null) => {
      if (!el) return;
      const r = el.getBoundingClientRect();
      out[name] = [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 2) / 2);
    };
    put("page", document.querySelector(".page-overview"));
    put("hero", document.querySelector('[data-testid="hero"]'));
    put("card", document.querySelector('[data-testid="shortcut-card"]'));
    document.querySelectorAll<HTMLElement>('[data-testid="shortcut-card"] .shortcut-item').forEach((el, i) => {
      put(`slot-${i}`, el);
      put(`slot-${i}-icon`, el.querySelector(".shortcut-icon"));
      put(`title-${el.dataset.testid}`, el.querySelector(".shortcut-title"));
    });
    document.querySelectorAll('[data-testid="home-notices"] > *').forEach((el, i) => put(`notice-${i}`, el));
    document.querySelectorAll(".page-overview .tx-row").forEach((el, i) => i < 6 && put(`row-${i}`, el));
    put("tabs", document.querySelector(".tab-bar"));
    out.scroll = [Math.round(document.scrollingElement?.scrollTop ?? 0)];
    return out;
  });
}

/** Backs up the phrase from the tile: the PIN, the words, the check. */
async function backUp(page: Page) {
  await tile(page).tap();
  await enterPin(page, "recovery-passphrase-pin", PIN);
  const words = await page.getByTestId("recovery-words").locator(".phrase-word").allTextContents();
  await page.getByTestId("recovery-continue").tap();
  for (const slot of await page.getByTestId("verify-slot").all()) {
    const n = Number((await slot.locator(".verify-slot-label").textContent())!.replace(/\D/g, ""));
    await page.getByTestId("verify-chip").filter({ hasText: new RegExp(`^${words[n - 1].trim()}$`) }).first().tap();
  }
  await expect(page.getByTestId("recovery-phrase")).toHaveCount(0);
}

/** Opens the app again with the fixture's world changed by `change` (the wallet, its saved bar). */
async function relaunchWith(page: Page, change: { summary?: Record<string, boolean>; bar?: string[] }) {
  await page.waitForFunction(() => !!window.__dwFixture?.world);
  await page.evaluate((c) => {
    const world = window.__dwFixture!.world;
    const w = world.wallets[0];
    if (c.summary) w.summary = { ...w.summary, ...c.summary };
    if (c.bar) world.settings.ui = { ...world.settings.ui, homeShortcuts: { [w.summary.walletId]: c.bar } };
    (window as unknown as { b?: true }).b = true;
    window.__dwFixture!.relaunch();
  }, change);
  // A wallet with a typed passphrase opens at its lock screen.
  await page.waitForFunction(() => !(window as unknown as { b?: true }).b && !!document.querySelector('[data-testid="hero"], [data-testid="lock-field"]'));
  if (await page.getByTestId("lock-field").count()) {
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-submit").tap();
  }
  await page.waitForFunction(() => !(window as unknown as { b?: true }).b && !!document.querySelector('[data-testid="hero"]'));
}

const FILE_KINDS = { "no phrase": { hasMnemonic: false }, "Dash Core address ranges": { legacyIssued: true }, "raised lookahead": { raisedLookahead: true } } as const;

for (const kind of ["phrase", "file"] as const)
  test(`the ${kind} Back up tile's title is one line in the tile's box at 360×640 and text ×1.3`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "funded", "light", `${kind === "phrase" ? "&backup=pending" : "&unlock=passphrase"}&textScale=1.3`, os(info.project.name));
    if (kind === "file") await relaunchWith(page, { summary: FILE_KINDS["no phrase"] });
    await page.getByTestId(`shortcut-${kind}-backup`).waitFor();
    await settle(page);
    const m = await page.evaluate((testId) => {
      const all = [...document.querySelectorAll<HTMLElement>('[data-testid="shortcut-card"] .shortcut-item')];
      const item = all.find((el) => el.dataset.testid === testId)!;
      const box = (el: Element) => {
        const r = el.getBoundingClientRect();
        return { width: Math.round(r.width * 2) / 2, height: Math.round(r.height * 2) / 2 };
      };
      const title = item.querySelector<HTMLElement>(".shortcut-title")!;
      const range = document.createRange();
      range.selectNodeContents(title);
      const half = parseFloat(getComputedStyle(title).fontSize) / 2;
      const bottoms = [...range.getClientRects()].filter((r) => r.width > 0).map((r) => r.bottom).sort((a, b) => a - b);
      const text = range.getBoundingClientRect();
      const it = item.getBoundingClientRect();
      return {
        text: title.textContent,
        lines: bottoms.filter((b, i) => i === 0 || b - bottoms[i - 1] > half).length,
        inside: text.left >= it.left - 0.5 && text.right <= it.right + 0.5,
        cut: title.scrollWidth > title.clientWidth + 1,
        tile: box(item),
        others: all.filter((el) => el !== item).map(box),
      };
    }, `shortcut-${kind}-backup`);
    expect(m.text).toBe("Back up");
    expect(m.lines).toBe(1);
    expect(m.inside).toBe(true);
    expect(m.cut).toBe(false);
    for (const other of m.others) expect(m.tile).toEqual(other);
  });

const BARS: { name: string; bar?: string[]; shown: string[]; back: string }[] = [
  { name: "the default bar", shown: ["shortcut-receive", "shortcut-phrase-backup", "shortcut-scan", "shortcut-transfer"], back: "shortcut-send" },
  { name: "a bar with Send first", bar: ["send", "receive", "scan", "transfer"], shown: ["shortcut-phrase-backup", "shortcut-receive", "shortcut-scan", "shortcut-transfer"], back: "shortcut-send" },
  { name: "a bar with Send last", bar: ["receive", "scan", "transfer", "send"], shown: ["shortcut-receive", "shortcut-scan", "shortcut-transfer", "shortcut-phrase-backup"], back: "shortcut-send" },
  { name: "a bar with no Send", bar: ["receive", "scan", "transfer", "activity"], shown: ["shortcut-receive", "shortcut-scan", "shortcut-transfer", "shortcut-phrase-backup"], back: "shortcut-activity" },
  { name: "a bar with no Send and Receive last", bar: ["scan", "transfer", "activity", "receive"], shown: ["shortcut-scan", "shortcut-transfer", "shortcut-phrase-backup", "shortcut-receive"], back: "shortcut-activity" },
  // The user's own Back up shortcut: the tile takes its place, so Home shows one Back up.
  { name: "a bar with the Back up shortcut", bar: ["scan", "backup", "receive", "send"], shown: ["shortcut-scan", "shortcut-phrase-backup", "shortcut-receive", "shortcut-send"], back: "shortcut-backup" },
  // Saved before this change, with Gift cards' old id (now Stores).
  { name: "a bar saved before this change", bar: ["explore", "send", "receive", "scan"], shown: ["shortcut-stores", "shortcut-phrase-backup", "shortcut-receive", "shortcut-scan"], back: "shortcut-send" },
];

for (const b of BARS)
  test(`${b.name}: the tile takes Back up's or Send's place (else the last that is not Receive), and once the phrase is backed up that shortcut is back and nothing else on Home moved`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&backup=pending");
    if (b.bar) await relaunchWith(page, { bar: b.bar });
    await tile(page).waitFor();
    await expect(page.getByTestId("home-backup-reminder")).toHaveCount(0);
    await expect(page.getByTestId("home-phrase-backup")).toHaveCount(0);
    await expect(tile(page)).toHaveText("Back up");
    expect(await ids(page)).toEqual(b.shown);
    await settle(page);
    const before = await homeBoxes(page);
    const at = b.shown.indexOf("shortcut-phrase-backup");
    await backUp(page);
    await expect(tile(page)).toHaveCount(0);
    expect(await ids(page)).toEqual(b.shown.map((id) => (id === "shortcut-phrase-backup" ? b.back : id)));
    // The shortcut that comes back fades in; nothing else on Home animates.
    await expect(items(page).nth(at)).toHaveAttribute("data-returning", "true");
    await settle(page);
    const after = await homeBoxes(page);
    // The tile's title and the returning shortcut's are the one change; every other box is where it was.
    const shared = (boxes: Record<string, number[]>) => Object.fromEntries(Object.entries(boxes).filter(([k]) => k in before && k in after));
    expect(Object.keys(after).length).toBe(Object.keys(before).length);
    expect(shared(after)).toEqual(shared(before));
  });

test("while the tile covers Send, Money ▸ Send opens the send form", async ({ page }) => {
  await openPhone(page, "funded", "light", "&backup=pending");
  await tile(page).waitFor();
  await expect(page.getByTestId("shortcut-send")).toHaveCount(0);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await expect(page.getByTestId("pay-address")).toBeVisible();
});

test("the editor shows the tile in Send's slot and changes only the others; Send stays saved under it", async ({ page }) => {
  await openPhone(page, "funded", "light", "&backup=pending");
  await tile(page).waitFor();
  // The bar's Edit button, by keyboard: it opens the editor at the first slot.
  await openEditor(page);
  const held = page.getByTestId("shortcut-slot-1");
  await expect(held).toBeDisabled();
  await expect(held).toContainText("Back up");
  await expect(page.getByTestId("shortcut-slot-0")).toHaveAttribute("aria-checked", "true");
  // Move stops at the tile and says why; at the bar's end it says nothing. Send, under the tile, cannot be taken from it.
  await expect(page.getByTestId("shortcut-move-right")).toBeDisabled();
  await expect(page.getByTestId("shortcut-move-right")).toHaveAccessibleDescription("Back up first");
  await expect(page.getByTestId("shortcut-move-left")).toBeDisabled();
  await expect(page.getByTestId("shortcut-move-left")).toHaveAccessibleDescription("");
  await expect(page.getByTestId("shortcut-choice-send")).toBeDisabled();
  await page.getByTestId("shortcut-choice-activity").tap();
  await expect(page.getByTestId("shortcut-slot-0")).toContainText("Activity");
  await expect(held).toContainText("Back up");
  const saved = () => page.evaluate(() => Object.values(window.__dwFixture!.world.settings.ui.homeShortcuts ?? {})[0]);
  await expect.poll(saved).toEqual(["activity", "send", "scan", "transfer"]);
  await page.getByTestId("shortcut-slot-3").tap();
  await expect(page.getByTestId("shortcut-move-left")).toBeEnabled();
  await page.getByTestId("shortcut-slot-2").tap();
  await expect(page.getByTestId("shortcut-move-left")).toBeDisabled();
  await page.getByTestId("shortcut-editor-done").tap();
  await expect(page.getByTestId("shortcut-editor")).toHaveCount(0);
  await backUp(page);
  await expect(tile(page)).toHaveCount(0);
  expect(await ids(page)).toEqual(["shortcut-activity", "shortcut-send", "shortcut-scan", "shortcut-transfer"]);
});

test("a wallet restored from its phrase has no tile: the user's bar as saved", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("hero").waitFor();
  await settle(page);
  await expect(tile(page)).toHaveCount(0);
  expect(await ids(page)).toEqual(["shortcut-receive", "shortcut-send", "shortcut-scan", "shortcut-transfer"]);
});

test("a wallet with an extra word: the phrase says the word is needed too, and the page never holds the word", async ({ page }) => {
  await openPhone(page, "funded", "light", "&backup=pending");
  await tile(page).waitFor();
  const word = "fixture-extra-word";
  await page.evaluate((w) => {
    const world = window.__dwFixture!.world;
    world.bip39Passphrases = { [world.wallets[0].summary.walletId]: w };
  }, word);
  await tile(page).tap();
  await enterPin(page, "recovery-passphrase-pin", PIN);
  await page.getByTestId("recovery-words").waitFor();
  await expect(page.getByTestId("recovery-bip39")).toHaveText("This wallet also needs your extra word. You need it with your recovery phrase to restore the wallet.");
  expect(await page.evaluate((w) => document.documentElement.outerHTML.includes(w), word)).toBe(false);
});

for (const [kind, summary] of Object.entries(FILE_KINDS))
  test(`a wallet whose funds a phrase does not restore (${kind}): a Back up tile in Send's place opens Settings ▸ Backups, until a backup file is made`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&unlock=passphrase");
    await relaunchWith(page, { summary });
    const file = page.getByTestId("shortcut-file-backup");
    await expect(file).toHaveText("Back up");
    expect(await ids(page)).toEqual(["shortcut-receive", "shortcut-file-backup", "shortcut-scan", "shortcut-transfer"]);
    await expect(page.getByTestId("home-backup-reminder")).toHaveCount(0);
    await file.tap();
    await expect(page.getByTestId("settings-backup")).toBeVisible();
    // Back from Settings ▸ Backups is Home, the tile still there.
    await page.getByTestId("compact-back").tap();
    await page.getByTestId("hero").waitFor();
    await expect(file).toBeVisible();
    await page.evaluate(() => {
      const id = window.__dwFixture!.world.wallets[0].summary.walletId;
      localStorage.setItem("dashwallet.backup-reminders", JSON.stringify({ [id]: { fundedAt: 1, backedUp: true } }));
    });
    await relaunchWith(page, {});
    await expect(file).toHaveCount(0);
    expect(await ids(page)).toEqual(["shortcut-receive", "shortcut-send", "shortcut-scan", "shortcut-transfer"]);
  });

test("a PIN wallet whose funds a phrase does not restore gets no Back up tile: a file would open on this phone only", async ({ page }) => {
  await openPhone(page, "funded");
  await relaunchWith(page, { summary: FILE_KINDS["no phrase"] });
  await page.getByTestId("shortcut-card").waitFor();
  await expect(page.getByTestId("shortcut-file-backup")).toHaveCount(0);
  await fromMore(page, "settings-backups");
  await expect(page.getByTestId("settings-phrase-card")).toContainText("Its backup is the file or keys you added it with. Keep them.");
  await expect(page.getByTestId("settings-backups-phrase")).toHaveCount(0);
});

/** Opens the editor from the bar's Edit button, by keyboard (it opens at the first slot). */
async function openEditor(page: Page) {
  await page.getByTestId("shortcut-edit").focus();
  await page.keyboard.press("Enter");
  await page.getByTestId("shortcut-editor").waitFor();
}

const savedBar = (page: Page) => page.evaluate(() => Object.values(window.__dwFixture!.world.settings.ui.homeShortcuts ?? {})[0]);

test("the editor cannot move Send from under the tile with the defaults, nor replace it after", async ({ page }) => {
  await openPhone(page, "funded", "light", "&backup=pending");
  await relaunchWith(page, { bar: ["receive", "scan", "transfer", "send"] });
  await tile(page).waitFor();
  await openEditor(page);
  await page.getByTestId("shortcut-slot-1").tap();
  // The defaults would put Send, and the tile, in slot 2. Each control the tile holds back says why.
  await expect(page.getByTestId("shortcut-tile-why")).toHaveText("Back up first");
  await expect(page.getByTestId("shortcut-editor-reset")).toBeDisabled();
  await expect(page.getByTestId("shortcut-editor-reset")).toHaveAccessibleDescription("Back up first");
  await expect(page.getByTestId("shortcut-slot-3")).toBeDisabled();
  await expect(page.getByTestId("shortcut-slot-3")).toHaveAccessibleDescription("Back up first");
  await expect(page.getByTestId("shortcut-choice-send")).toHaveAccessibleDescription("Back up first");
  await page.getByTestId("shortcut-choice-activity").tap();
  await expect.poll(() => savedBar(page)).toEqual(["receive", "activity", "transfer", "send"]);
  await expect(page.getByTestId("shortcut-slot-1")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("shortcut-editor-done").tap();
  expect(await ids(page)).toEqual(["shortcut-receive", "shortcut-activity", "shortcut-transfer", "shortcut-phrase-backup"]);
});

test("on a bar with no Send, the editor cannot place Send or Back up, which would move the tile", async ({ page }) => {
  await openPhone(page, "funded", "light", "&backup=pending");
  await relaunchWith(page, { bar: ["receive", "scan", "transfer", "activity"] });
  await tile(page).waitFor();
  await openEditor(page);
  await page.getByTestId("shortcut-slot-1").tap();
  for (const id of ["send", "backup", "activity"]) {
    await expect(page.getByTestId(`shortcut-choice-${id}`)).toBeDisabled();
    await expect(page.getByTestId(`shortcut-choice-${id}`)).toHaveAccessibleDescription("Back up first");
  }
  await expect(page.getByTestId("shortcut-choice-swap")).toHaveAccessibleDescription("");
  await page.getByTestId("shortcut-choice-swap").tap();
  await expect.poll(() => savedBar(page)).toEqual(["receive", "swap", "transfer", "activity"]);
  await page.getByTestId("shortcut-editor-done").tap();
  expect(await ids(page)).toEqual(["shortcut-receive", "shortcut-swap", "shortcut-transfer", "shortcut-phrase-backup"]);
});
