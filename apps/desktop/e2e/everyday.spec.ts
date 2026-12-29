import { expect, test, type Page } from "@playwright/test";
import type { World } from "../src/fixture/scenarios";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { showSettingsView } from "./settings";

// Everyday use: private notes and tax categories kept in the wallet, the tax exports, Home's
// editable shortcuts and About's problem report, in the regular (computer) layout.

const world = <T>(page: Page, read: (w: World) => T) => page.evaluate(`(${read.toString()})(window.__dwFixture.world)`) as Promise<T>;

async function open(page: Page, scenario = "funded") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

async function openActivity(page: Page) {
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
}

/** The first history row that is a plain receive, and its txid. */
async function firstReceive(page: Page): Promise<string> {
  return world(page, (w) => w.wallets[0].rows.find((r) => r.txType === "recvWithAddress" && r.status.kind === "confirmed")!.txid);
}

async function openDetail(page: Page, txid: string) {
  await page.locator(`.tx-row[data-txid="${txid}"]`).first().click();
  await page.getByTestId("tx-detail").waitFor();
}

test.describe("private notes", () => {
  test("a note is saved in the wallet, not the web view", async ({ page }) => {
    const errors = await open(page);
    await openActivity(page);
    const txid = await firstReceive(page);
    await openDetail(page, txid);
    await page.getByTestId("tx-note-input").fill("fixture: lunch with the team");
    await page.getByTestId("tx-note-save").click();
    await expect(page.getByTestId("tx-note-saved")).toBeVisible();
    expect(await world(page, (w) => Object.values(w.wallets[0].notes ?? {}).map((n) => [n.txid, n.note]))).toEqual([[txid, "fixture: lunch with the team"]]);
    expect(await page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith("dashpay.tx-note.")))).toEqual([]);
    expect(errors).toEqual([]);
  });

  test("old web-view notes move into the wallet once, and a note the wallet holds wins", async ({ page }) => {
    const errors = await open(page);
    const [first, second] = await world(page, (w) => w.wallets[0].rows.filter((r) => r.status.kind === "confirmed").map((r) => r.txid));
    // Seed the web view's old notes: one for a listed transaction, one the wallet already holds
    // another note for, one for a transaction this wallet does not list, and a corrupted key.
    await page.evaluate(
      ({ wallet, first, second }) => {
        localStorage.setItem(`dashpay.tx-note.${wallet}.${first}`, "fixture: from the web view");
        localStorage.setItem(`dashpay.tx-note.${wallet}.${second}`, "fixture: older copy");
        localStorage.setItem(`dashpay.tx-note.${wallet}.${"e".repeat(64)}`, "fixture: elsewhere");
        localStorage.setItem(`dashpay.tx-note.${wallet}.not-a-txid`, "fixture: corrupted");
        const w = window.__dwFixture!.world.wallets[0];
        w.notes = { [second]: { txid: second, note: "fixture: newer in the wallet", category: null, updatedAt: 0 } };
      },
      { wallet: FIXTURE_WALLET_ID, first, second },
    );
    await openActivity(page);
    await expect.poll(() => world(page, (w) => Object.keys(w.wallets[0].notes ?? {}).length)).toBe(2);
    const notes = await world(page, (w) => Object.fromEntries(Object.values(w.wallets[0].notes ?? {}).map((n) => [n.txid, n.note])));
    expect(notes).toEqual({ [first]: "fixture: from the web view", [second]: "fixture: newer in the wallet" });
    const left = await page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith("dashpay.tx-note.")).sort());
    expect(left).toEqual(
      [`dashpay.tx-note.${FIXTURE_WALLET_ID}.${second}`, `dashpay.tx-note.${FIXTURE_WALLET_ID}.${"e".repeat(64)}`, `dashpay.tx-note.${FIXTURE_WALLET_ID}.not-a-txid`].sort(),
    );
    await openDetail(page, second);
    await expect(page.getByTestId("tx-note-input")).toHaveValue("fixture: newer in the wallet");
    // The web view's note the wallet did not take is shown as it is, and goes only when removed.
    await expect(page.getByTestId("tx-note-earlier")).toContainText("fixture: older copy");
    await page.getByTestId("tx-note-earlier-remove").click();
    await expect(page.getByTestId("tx-note-earlier")).toHaveCount(0);
    expect(await page.evaluate((k) => localStorage.getItem(k), `dashpay.tx-note.${FIXTURE_WALLET_ID}.${second}`)).toBeNull();
    await expect(page.getByTestId("tx-note-input")).toHaveValue("fixture: newer in the wallet");
    expect(errors).toEqual([]);
  });
});

test.describe("tax categories", () => {
  test("the details show the automatic category, and a choice is kept with the note", async ({ page }) => {
    const errors = await open(page);
    await openActivity(page);
    const txid = await firstReceive(page);
    await openDetail(page, txid);
    const select = page.getByTestId("tx-tax-select");
    await expect(select).toHaveAttribute("data-value", "");
    await expect(select).toHaveText("Automatic (Income)");
    await select.click();
    await page.getByTestId("tx-tax-select-transferIn").click();
    await expect.poll(() => world(page, (w) => Object.values(w.wallets[0].notes ?? {}).map((n) => [n.txid, n.category]))).toEqual([[txid, "transferIn"]]);
    await select.click();
    await page.getByTestId("tx-tax-select-automatic").click();
    await expect.poll(() => world(page, (w) => Object.keys(w.wallets[0].notes ?? {}).length)).toBe(0);
    expect(errors).toEqual([]);
  });

  test("Activity filters by category, and Dash Core's CSV steps aside while it does", async ({ page }) => {
    const errors = await open(page);
    await openActivity(page);
    const all = await page.locator(".tx-row").count();
    await page.getByTestId("tx-tax").click();
    await page.getByTestId("tx-tax-income").click();
    await expect(page.getByTestId("tx-active-tax")).toContainText("Income");
    await expect.poll(() => page.locator(".tx-row").count()).toBeLessThan(all);
    const shown = await page.locator(".tx-row").evaluateAll((els) => els.map((e) => e.getAttribute("data-txid")));
    const incomes = await world(page, (w) => w.wallets[0].rows.filter((r) => ["recvWithAddress", "recvFromOther", "recvWithCoinJoin", "generated", "dustReceive"].includes(r.txType) || (r.txType === "other" && r.amount >= 0)).map((r) => r.txid));
    for (const txid of shown) expect(incomes).toContain(txid);

    await page.getByTestId("tx-export-csv").click();
    await expect(page.getByTestId("tx-export-sheet")).toBeVisible();
    await expect(page.getByTestId("tx-export-core")).toBeDisabled();
    await expect(page.getByTestId("tx-export-taxReport")).toBeChecked();
    await page.getByTestId("tx-export-run").click();
    await expect(page.locator(".toast-host")).toContainText("Exported to ");
    const [file] = await world(page, (w) => w.tools.files.saved);
    expect(file.path).toMatch(/DashPay Desktop tax report \d{4}-\d{2}-\d{2}\.csv$/);
    const csv = await page.evaluate((b64) => new TextDecoder().decode(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))), file.data);
    const lines = csv.split("\r\n").filter(Boolean);
    expect(lines[0]).toBe('"Date (UTC)","Category","Amount (DASH)","Fee (DASH)","Value then","Currency","Price per DASH","Label","Note","Transaction ID"');
    expect(lines.length).toBeGreaterThan(1);
    for (const l of lines.slice(1)) expect(l.split(",")[1]).toBe('"Income"');

    await page.getByTestId("tx-tax").click();

    await page.getByTestId("tx-tax-all").click();
    await expect(page.getByTestId("tx-active-tax")).toHaveCount(0);
    await expect.poll(() => page.locator(".tx-row").count()).toBe(all);
    expect(errors).toEqual([]);
  });

  test("the TaxBit file uses TaxBit's columns", async ({ page }) => {
    await open(page);
    await openActivity(page);
    await page.getByTestId("tx-export-csv").click();
    await page.getByTestId("tx-export-taxBit").check();
    await page.getByTestId("tx-export-run").click();
    await expect(page.locator(".toast-host")).toContainText("Exported to ");
    const [file] = await world(page, (w) => w.tools.files.saved);
    expect(file.path).toMatch(/DashPay Desktop TaxBit \d{4}-\d{2}-\d{2}\.csv$/);
    const head = await page.evaluate((b64) => atob(b64).split("\r\n")[0], file.data);
    expect(head).toBe(
      '"Date and Time","Transaction Type","Sent Quantity","Sent Currency","Sending Source","Received Quantity","Received Currency","Receiving Destination","Fee","Fee Currency","Exchange Transaction ID","Blockchain Transaction Hash"',
    );
  });
});

test.describe("Home shortcuts", () => {
  test("the bar a wallet starts with is unchanged, and Edit replaces and reorders it per wallet", async ({ page }) => {
    const errors = await open(page);
    const bar = page.getByTestId("shortcut-card");
    const ids = () => bar.locator(".shortcut-item").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));
    // Home draws once its chunk is in (app/lazyScreens.ts).
    await expect.poll(ids).toEqual(["shortcut-receive", "shortcut-send", "shortcut-transfer", "shortcut-backup"]);
    await page.getByTestId("shortcut-edit").click();
    const editor = page.getByTestId("shortcut-editor");
    await expect(editor).toBeVisible();
    await page.getByTestId("shortcut-slot-3").click();
    await page.getByTestId("shortcut-choice-coinJoin").click();
    await expect.poll(ids).toEqual(["shortcut-receive", "shortcut-send", "shortcut-transfer", "shortcut-coinJoin"]);
    await page.getByTestId("shortcut-move-left").click();
    await expect.poll(ids).toEqual(["shortcut-receive", "shortcut-send", "shortcut-coinJoin", "shortcut-transfer"]);
    expect(await world(page, (w) => w.settings.ui.homeShortcuts)).toEqual({ [FIXTURE_WALLET_ID]: ["receive", "send", "coinJoin", "transfer"] });
    await page.getByTestId("shortcut-editor-done").click();
    await expect(editor).toHaveCount(0);

    await page.getByTestId("shortcut-coinJoin").click();
    await expect(page.getByTestId("page-coinJoin")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("a right click opens the editor on that slot, and Reset brings back the defaults", async ({ page }) => {
    await open(page);
    await page.getByTestId("shortcut-send").click({ button: "right" });
    await expect(page.getByTestId("shortcut-slot-1")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("shortcut-choice-activity").click();
    await expect(page.getByTestId("shortcut-activity")).toBeVisible();
    await page.getByTestId("shortcut-editor-reset").click();
    await expect(page.getByTestId("shortcut-send")).toBeVisible();
    expect(await world(page, (w) => w.settings.ui.homeShortcuts)).toEqual({});
    await expect(page.getByTestId("shortcut-editor-reset")).toBeDisabled();
  });
});

test.describe("Report a problem", () => {
  test("the report lists the app's facts and nothing of the wallet", async ({ page, context, browserName }) => {
    // WebKit grants no clipboard permissions, so the clipboard is read back on Chromium only.
    if (browserName === "chromium") await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const errors = trackPageErrors(page);
    await showSettingsView(page, "about", "light");
    await page.getByTestId("settings-contact-support").click();
    const sheet = page.getByTestId("contact-support");
    await expect(sheet).toContainText("Report a problem");
    const report = (await page.getByTestId("contact-support-diagnostics").textContent()) ?? "";
    expect(report).toContain("Network: ");
    expect(report).toContain("Logs: app.log in the logs folder (Settings ▸ About ▸ Open logs folder).");
    const words = await world(page, (w) => [w.wallets[0].summary.name, ...w.wallets[0].rows.flatMap((r) => [r.txid, r.address ?? ""])].filter((s) => s.length >= 4));
    for (const word of words) expect(report).not.toContain(word);
    await page.getByTestId("contact-support-copy").click();
    await expect(page.getByTestId("contact-support-copy").getByTestId("copied")).toBeVisible();
    if (browserName === "chromium") expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(report);
    expect(errors).toEqual([]);
  });
});
