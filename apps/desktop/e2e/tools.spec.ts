import { expect, test, type Page } from "@playwright/test";
import type { CommandName } from "../src/api/generated/commands";
import { seriousAxeViolations } from "./axe";
import { authorize as answerGrant, createUnsignedFromDetails, fixtureUrl, fontsReady, openToolsTab as tools, FUNCTIONAL_THEMES, trackPageErrors, type Theme, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// U-05: Tools ▸ Information, Console, Peers, Repair, Address Book, Sign/Verify, PSBT and Coin
// Selection on the fixture backend (src/fixture/tools.ts), with Pay's Create Unsigned and "Pay
// with these coins". Test names lead with the parity rows they cover.

const TABS = ["information", "console", "peers", "repair", "addressBook", "signVerify", "psbt", "coinSelection"] as const;

/** A binary PSBT the funded wallet signs (src/fixture/tools.ts FIXTURE_PSBT.unsigned). */
const UNSIGNED = Buffer.from("psbt\xffunsigned", "latin1").toString("base64");
const FOREIGN = Buffer.from("psbt\xffforeign", "latin1").toString("base64");
/** A signed PSBT ready to broadcast (FIXTURE_PSBT.complete). */
const COMPLETE = Buffer.from("psbt\xffcomplete", "latin1").toString("base64");

async function open(page: Page, scenario = "funded", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

const world = <T>(page: Page, fn: (w: NonNullable<Window["__dwFixture"]>["world"]) => T) =>
  page.evaluate(`(${fn.toString()})(window.__dwFixture.world)`) as Promise<T>;

/** The clipboard as a variable: headless engines refuse writes. */
async function fakeClipboard(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (t: string) => void ((window as unknown as { __copied: string }).__copied = t) },
    });
  });
}

const copied = (page: Page) => page.evaluate(() => (window as unknown as { __copied?: string }).__copied);

/** Holds the next call of `cmd` until the returned function is called (a late reply). */
async function hold(page: Page, cmd: CommandName) {
  const release = await page.evaluateHandle((c) => window.__dwFixture!.hold(c), cmd);
  return () => release.evaluate((r) => r());
}

/** The passphrase sheet of a pending grant, answered. */
const authorize = (page: Page, passphrase = "demo") => answerGrant(page, "pending", passphrase);

/** Sign's Choose, the book's `label` row chosen, and its address once the field shows it. The choice
 * reaches the field an effect later than the click, so a read right after the click could see the old
 * value: on CI's Chromium it read "" (U-05 D44). */
async function chooseToSign(page: Page, label: string) {
  await page.getByTestId("sign-choose").click();
  const picker = page.getByTestId("address-book-picker");
  const choose = picker.locator("tr", { hasText: label }).getByRole("button", { name: /Choose/ });
  const address = (await choose.getAttribute("data-testid"))!.replace("address-book-choose-", "");
  await choose.click();
  await expect(picker).toHaveCount(0);
  await expect(page.getByTestId("sign-address")).toHaveValue(address);
  return address;
}

test.describe("Information", () => {
  test("QT143_QT040: node facts, the most severe warning, and what is not built yet", async ({ page }) => {
    const errors = await open(page, "tools-warnings");
    await tools(page, "information");
    await expect(page.getByTestId("information-banner")).toBeVisible();
    await expect(page.getByTestId("tools-information")).toContainText("Requires full-node data source");
    // The DashPay card is DP6-03's (e2e/dashpay-info.spec.ts).
    await expect(page.getByTestId("information-dashpay")).toBeVisible();
    await expect(page.getByTestId("information-traffic-not-yet")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
});

test.describe("Console", () => {
  test("QT145: runs a command, refuses a full-node one, keeps history and clears", async ({ page }) => {
    await open(page);
    await tools(page, "console");
    const line = page.getByTestId("console-line");
    await line.fill("getblockcount");
    await line.press("Enter");
    await expect(line).toHaveValue("");
    await expect(page.getByTestId("console-entry-reply").last()).toHaveText(/^\d+$/);
    await line.fill("getblock 1");
    await line.press("Enter");
    await expect(page.getByTestId("console-entry-error").last()).toContainText("Not available in SPV mode");
    await line.press("ArrowUp");
    await expect(line).toHaveValue("getblock 1");
    await line.press("ArrowUp");
    await expect(line).toHaveValue("getblockcount");
    // Tab completes a command name.
    await line.fill("getnetw");
    await line.press("Tab");
    await expect(line).toHaveValue("getnetworkinfo ");
    // Lines and history outlive a tab change (D1).
    await line.fill("");
    await tools(page, "peers");
    await tools(page, "console");
    await expect(page.getByTestId("console-entry-command")).toHaveCount(2);
    await line.press("ArrowUp");
    await expect(line).toHaveValue("getblock 1");
    await line.press("Control+l");
    await expect(page.getByTestId("console-entry-command")).toHaveCount(0);
  });

  test("QT145_D6: a sensitive line is never echoed or kept with its secret", async ({ page }) => {
    await open(page);
    await tools(page, "console");
    const line = page.getByTestId("console-line");
    await line.fill('walletpassphrase "hunter2" 60');
    await line.press("Enter");
    // The echo is there (redacted) before its absence counts; then history gives back only that.
    await expect(page.getByTestId("console-entry-command").last()).toHaveText(/walletpassphrase\(…\)/);
    await expect(line).toHaveValue("");
    await expect(page.getByTestId("console-log")).not.toContainText("hunter2");
    await line.press("ArrowUp");
    await expect(line).toHaveValue("walletpassphrase(…)");
  });

  test("QT145_D7: signmessage gets a signMessage grant (the unlocked vault asks nothing), then answers", async ({ page }) => {
    await open(page);
    await tools(page, "console");
    const address = await world(page, (w) => w.wallets[0].coins[0].address);
    await page.getByTestId("console-line").fill(`signmessage "${address}" "hello"`);
    await page.getByTestId("console-line").press("Enter");
    await expect(page.getByTestId("console-entry-reply").last()).toHaveText(/^[A-Za-z0-9+/]{86}[A-Za-z0-9+/=]{2}$/);
    expect(await world(page, (w) => w.grants.at(-1)?.grant.purpose.kind)).toBe("signMessage");
  });
});

test.describe("Peers", () => {
  test("QT147_IOS023: the peers, a peer's details, Change peers; no administration", async ({ page }) => {
    await open(page);
    await tools(page, "peers");
    const rows = page.getByTestId("peers-table").locator("tbody tr");
    await expect(rows).toHaveCount(8);
    await rows.first().getByRole("button").click();
    await expect(page.getByTestId("peer-detail")).toContainText("/Dash Core:23.1.2/");
    await page.getByTestId("peers-rotate").click();
    await expect(page.getByTestId("peers-notice")).toBeVisible();
    await expect(page.getByTestId("peers-administration")).toContainText("Use a Dash Core node to disconnect or ban peers");
  });
});

test.describe("Repair", () => {
  test("QT117: rescans with progress until done; a typed height must be a whole number", async ({ page }) => {
    await open(page);
    await tools(page, "repair");
    await page.getByTestId("repair-rescan-height").fill("12.5");
    await page.getByTestId("repair-rescan-from").click();
    await expect(page.getByTestId("repair-outcome")).toBeVisible();
    await expect(page.getByTestId("repair-progress")).toHaveCount(0);
    await page.getByTestId("repair-rescan-genesis").click();
    await expect(page.getByTestId("repair-progress")).toBeVisible();
    await page.getByTestId("repair-cancel-rescan").click();
    await expect(page.getByTestId("repair-progress")).toHaveCount(0);
    await expect.poll(() => world(page, (w) => w.tools.rescan)).toBeNull();
  });

  test("QT148: removing unconfirmed transactions and resetting chain data ask first", async ({ page }) => {
    await open(page);
    await tools(page, "repair");
    await page.getByTestId("repair-reset-chain").click();
    await page.getByTestId("repair-confirm-cancel").click();
    expect(await world(page, (w) => w.tools.resets)).toBe(0);
    await page.getByTestId("repair-reset-chain").click();
    await page.getByTestId("repair-confirm-ok").click();
    await expect(page.getByTestId("repair-outcome")).toBeVisible();
    expect(await world(page, (w) => w.tools.resets)).toBe(1);
    await page.getByTestId("repair-drop-unconfirmed").click();
    await expect(page.getByTestId("repair-confirm")).toBeVisible();
    await page.getByTestId("repair-confirm-ok").click();
    await expect(page.getByTestId("repair-confirm")).toHaveCount(0);
  });

  test("Remove Unconfirmed refused while a saved transaction doesn't read says what to do (#611)", async ({ page }) => {
    await open(page, "abandon-record-unreadable-two-wallets");
    await tools(page, "repair");
    await page.getByTestId("repair-drop-unconfirmed").click();
    await page.getByTestId("repair-confirm-ok").click();
    await expect(page.getByTestId("repair-outcome")).toHaveText(
      "DashPay Desktop can't read one of the transaction records in Main, so Abandon and Remove unconfirmed transactions are unavailable in every wallet until it's fixed. To fix it, you'll remove Main and restore it from its recovery phrase. First make sure you have that phrase and your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Then, in Settings ▸ Wallet, remove Main and restore it with Add wallet and its phrase. Its coins come back once it syncs. Wait until it has finished syncing before you use Abandon or Remove unconfirmed transactions in any wallet.",
    );
  });

  test("Remove Unconfirmed refused while the wallet catches up after a fork says to wait", async ({ page }) => {
    await open(page, "abandon-catching-up");
    await tools(page, "repair");
    await page.getByTestId("repair-drop-unconfirmed").click();
    await page.getByTestId("repair-confirm-ok").click();
    await expect(page.getByTestId("repair-outcome")).toHaveText(
      "The wallet is catching up. Try again once it's done.",
    );
  });

  test("IOS034: the birth height saves and shows", async ({ page }) => {
    await open(page);
    await tools(page, "repair");
    await page.getByTestId("repair-birth-height").fill("1200000");
    await page.getByTestId("repair-birth-save").click();
    await expect(page.getByTestId("repair-birth")).toContainText("now 1200000");
  });

  test("IOS113_C9: stuck username funding resolves under a spend grant; asset locks are not yet", async ({ page }) => {
    await open(page, "tools-stuck-funding");
    await tools(page, "repair");
    const stuck = page.getByTestId("repair-stuck");
    await expect(stuck).toBeVisible();
    await stuck.getByRole("button").first().click();
    // It asks first (D12), then for the passphrase: the payment setting is on.
    await page.getByTestId("repair-confirm-ok").click();
    await authorize(page);
    await expect(page.getByTestId("repair-outcome")).toBeVisible();
    await expect(page.getByTestId("repair-asset-locks-not-yet")).toHaveCount(0);
  });

  test("a move to Platform whose own payment is in no block can be stopped, and nothing is paid", async ({ page }) => {
    await open(page, "coinjoin-move");
    await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.fundUnknown = "recorded"));
    await tools(page, "repair");
    const row = page.getByTestId("repair-stuck-paddr/0/funding");
    await expect(row).toContainText("Its payment isn't confirmed yet and may still go through. If it doesn't, stop it to get the coins back.");
    await row.getByRole("button", { name: "Stop payment…" }).click();
    await expect(page.getByRole("dialog")).toContainText("Nothing is paid now.");
    await page.getByTestId("repair-confirm-ok").click();
    await expect(page.getByText("Enter your passphrase to continue.")).toBeVisible();
    await expect(page.getByText("authorize this payment")).toHaveCount(0);
    await authorize(page);
    await expect(page.getByTestId("repair-outcome")).toContainText("Its coins come back once");
    await expect(row).toContainText("Its payment was stopped, and DashPay Desktop is checking whether its coins can be used again.");
    await expect(row.getByRole("button")).toBeDisabled();
  });

  test("while a stop runs its button is busy where it was, also after the page was left, and its answer is said once", async ({ page }) => {
    await open(page, "coinjoin-move");
    await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.fundUnknown = "recorded"));
    await tools(page, "repair");
    const button = page.getByTestId("repair-resolve-paddr/0/funding");
    const outcome = page.getByTestId("repair-outcome");
    const places = async () => [await button.boundingBox(), await outcome.boundingBox()];
    await button.scrollIntoViewIfNeeded();
    const before = await places();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("resolve_stuck_funding"));
    await button.click();
    await page.getByTestId("repair-confirm-ok").click();
    await authorize(page);
    await expect(outcome).toHaveText("Stopping…");
    await expect(outcome).toHaveAttribute("role", "status");
    await expect(button).toHaveAttribute("aria-busy", "true");
    await expect(button).toHaveAttribute("aria-disabled", "true");
    await expect(button).toBeFocused();
    await expect(page.getByTestId("repair-drop-unconfirmed")).toBeDisabled();
    expect(await places()).toEqual(before);
    for (const key of ["Enter", "Space"]) await button.press(key);
    await expect(page.getByTestId("repair-confirm")).toHaveCount(0);
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
    await expect(page.getByTestId("repair-finish-transfers")).toBeDisabled();

    await tools(page, "peers");
    await tools(page, "repair");
    await expect(outcome).toHaveText("Stopping…");
    await expect(button).toHaveAttribute("aria-busy", "true");

    // Another page keeps this one as it was, scrolled down.
    await button.scrollIntoViewIfNeeded();
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("page-activity").waitFor();
    await release.evaluate((go) => go());
    await expect(page.getByText("Its coins come back once")).toHaveCount(0);
    await tools(page, "repair");
    await expect(outcome).toContainText("Its coins come back once");
    await expect(outcome).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("repair-stuck-paddr/0/funding")).toContainText("Its payment was stopped");
    await expect(button).not.toHaveAttribute("aria-busy", "true");
    await tools(page, "peers");
    await tools(page, "repair");
    await expect(page.getByTestId("repair-stuck-funds")).toBeVisible();
    await expect(outcome).toBeEmpty();
  });

  for (const settled of [false, true]) {
    test(`a lock while Repair runs says nothing over the lock screen; after it the answer is ${settled ? "dropped where the payment has gone on" : "there"}`, async ({ page }) => {
      await open(page, "coinjoin-move");
      await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.fundUnknown = "recorded"));
      await tools(page, "repair");
      const release = await page.evaluateHandle(() => window.__dwFixture!.hold("resolve_stuck_funding"));
      await page.getByTestId("repair-resolve-paddr/0/funding").click();
      await page.getByTestId("repair-confirm-ok").click();
      await authorize(page);
      const outcome = page.getByTestId("repair-outcome");
      await expect(outcome).toHaveText("Stopping…");
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      await expect(page.getByTestId("lock-screen")).toBeVisible();
      await expect(outcome).toHaveCount(0);
      await release.evaluate((go) => go());
      await page.waitForTimeout(500);
      await expect(page.getByText("Its coins come back once")).toHaveCount(0);
      if (settled) await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.fundUnknown = true));
      await page.getByTestId("lock-field").fill("demo");
      await page.getByTestId("lock-field").press("Enter");
      await expect(page.getByTestId("lock-screen")).toHaveCount(0);
      await tools(page, "repair");
      const row = page.getByTestId("repair-stuck-paddr/0/funding");
      await expect(row).toBeVisible();
      if (settled) {
        await expect(row.getByRole("button")).toBeEnabled();
        await expect(outcome).toBeEmpty();
      } else await expect(outcome).toContainText("Its coins come back once");
    });
  }

  test("a stopped move whose coins the wallet doesn't count yet names the restart, not that they are spent", async ({ page }) => {
    await open(page, "coinjoin-move");
    await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.fundUnknown = "uncounted"));
    await tools(page, "repair");
    const row = page.getByTestId("repair-stuck-paddr/0/funding");
    await expect(row).toContainText("Repair can't send these coins back yet: The wallet doesn't count one or more of them yet. Restart DashPay Desktop so that it does. Check again later.");
    await expect(row.getByRole("button")).toBeDisabled();
  });

  test("DP109_D10: Finish transfers resumes stranded asset locks under a platformOp grant and reports them", async ({ page }) => {
    await open(page, "tools-stuck-funding");
    await tools(page, "repair");
    await page.getByTestId("repair-finish-transfers").click();
    await authorize(page);
    await expect(page.getByTestId("repair-outcome")).toHaveText("0 resumed, 0 completed, 0 still pending.");
  });
});

test.describe("Address Book", () => {
  test("QT095_QT098: New checks the address, refuses duplicates and saves; Edit and Delete", async ({ page }) => {
    await open(page);
    await tools(page, "addressBook");
    await page.getByTestId("address-book-new").click();
    await page.getByTestId("address-book-label").fill("Carol");
    await page.getByTestId("address-book-address").fill("nonsense");
    await page.getByTestId("address-book-save").click();
    await expect(page.getByTestId("address-book-error")).toContainText('"nonsense" is not a valid Dash address');
    const alice = page.getByTestId("address-book-table").locator("tr", { hasText: "Alice" });
    const aliceAddress = (await alice.locator("td.mono").textContent())!;
    await page.getByTestId("address-book-address").fill(aliceAddress);
    await page.getByTestId("address-book-save").click();
    await expect(page.getByTestId("address-book-error")).toContainText('with label "Alice"');
    await page.getByTestId("address-book-address").fill(PAYEE);
    await page.getByTestId("address-book-save").click();
    await expect(page.getByTestId("address-book-editor")).toHaveCount(0);
    await expect(page.getByTestId(`address-book-entry-${PAYEE}`)).toContainText("Carol");

    await page.getByTestId(`address-book-edit-${PAYEE}`).click();
    await expect(page.getByTestId("address-book-address")).toHaveAttribute("readonly");
    await page.getByTestId("address-book-label").fill("Carol B");
    await page.getByTestId("address-book-save").click();
    await expect(page.getByTestId(`address-book-entry-${PAYEE}`)).toContainText("Carol B");
    await page.getByTestId(`address-book-delete-${PAYEE}`).click();
    await expect(page.getByTestId(`address-book-entry-${PAYEE}`)).toHaveCount(0);
  });

  test("a saved edit closes the editor and leaves a reload error on the Address Book tab", async ({ page }) => {
    await open(page);
    await tools(page, "addressBook");
    await page.locator("[data-testid^=address-book-edit-]").first().click();
    await page.getByTestId("address-book-label").fill("Alice B.");
    await page.evaluate(() => window.__dwFixture!.fail("address_book", "none"));
    await page.getByTestId("address-book-save").click();
    await expect(page.getByTestId("address-book-editor")).toHaveCount(0);
    await expect(page.getByTestId("address-book-problem")).toHaveText("Something went wrong (internal).");
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "save_address_book_entry"))).toHaveLength(1);
    await page.evaluate(() => window.__dwFixture!.fail("address_book", null));
    await tools(page, "information");
    await tools(page, "addressBook");
    await expect(page.getByTestId("address-book-table")).toContainText("Alice B.");
  });

  test("QT095_QT096: wildcard search, receiving entries without New or Delete, CSV export, QR", async ({ page }) => {
    await fakeClipboard(page);
    await open(page);
    await tools(page, "addressBook");
    const rows = page.getByTestId("address-book-table").locator("tbody tr");
    await expect(rows).toHaveCount(2);
    await page.getByTestId("address-book-search").fill("b?b*");
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText("Bob's shop");
    await page.getByTestId("address-book-search").fill("");

    await page.getByTestId("address-book-export").click();
    await expect(page.locator(".toast-host")).toContainText("Sending addresses.csv");
    const saved = await world(page, (w) => w.tools.files.saved.at(-1)!);
    expect(saved.purpose).toBe("csv");
    const csv = Buffer.from(saved.data, "base64").toString("utf8");
    expect(csv.split("\n")[0]).toBe('"Label","Address"');
    expect(csv).toContain('"Bob\'s shop",');

    await page.getByTestId("address-book-receive").click();
    await expect(page.getByTestId("address-book-new")).toHaveCount(0);
    await expect(page.locator("[data-testid^=address-book-delete-]")).toHaveCount(0);
    const payroll = page.getByTestId("address-book-table").locator("tr", { hasText: "Payroll" });
    await payroll.locator("summary").click();
    await payroll.getByRole("button", { name: "Copy address" }).click();
    expect(await copied(page)).toBe((await payroll.locator("td.mono").textContent())!);
    await payroll.getByRole("button", { name: /QR code/ }).click();
    await expect(page.getByTestId("address-book-qr-code")).toBeVisible();
    await expect(page.getByTestId("address-book-qr")).toContainText("label=Payroll");
  });

  test("QT097: Pay's address field chooses from the sending book, with its label", async ({ page }) => {
    await open(page);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address-book").click();
    const picker = page.getByTestId("address-book-picker");
    await picker.locator("tr", { hasText: "Bob's shop" }).getByRole("button", { name: /Choose/ }).click();
    await expect(picker).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue(/^y/);
    await expect(page.getByTestId("pay-label")).toHaveValue("Bob's shop");
  });

  test("a failed address book QR keeps its slot and copyable payment link", async ({ page }) => {
    await open(page);
    await tools(page, "addressBook");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("qr_matrix"));
    await page.evaluate(() => window.__dwFixture!.fail("qr_matrix", "none"));
    await page.getByTestId("address-book-receive").click();
    await page.getByTestId("address-book-table").locator("tr", { hasText: "Payroll" }).getByRole("button", { name: /QR code/ }).click();
    const loading = page.getByTestId("address-book-qr-loading");
    const copy = page.getByRole("button", { name: "Copy payment link" });
    await expect(loading).toBeVisible();
    await expect(copy).toBeVisible();
    await fontsReady(page);
    const before = await copy.boundingBox();
    await release.evaluate((resume) => resume());
    await expect(page.getByTestId("address-book-qr-error")).toContainText("Could not draw the QR code");
    expect(await copy.boundingBox()).toEqual(before);
  });
});

test.describe("Sign/Verify", () => {
  test("Sign Message shows the full address at minimum window width", async ({ page }) => {
    await page.setViewportSize({ width: 920, height: 600 });
    await open(page);
    await tools(page, "signVerify");
    await fontsReady(page);
    const address = page.getByTestId("sign-address");
    await address.fill(PAYEE);
    await address.press("Tab");
    await expect(page.getByTestId("sign-choose")).toBeFocused();
    expect(await address.evaluate((field) => field.scrollWidth <= field.clientWidth)).toBe(true);
  });

  test("QT099_QT100_QT097: sign with a receiving address from the book, then verify", async ({ page }) => {
    await open(page);
    await tools(page, "signVerify");
    await page.getByTestId("sign-address").fill("nonsense");
    await page.getByTestId("sign-sign").click();
    await expect(page.getByTestId("sign-result")).toContainText("The entered address is invalid.");

    const address = await chooseToSign(page, "Payroll");
    await page.getByTestId("sign-message").fill("hello dash");
    await page.getByTestId("sign-sign").click();
    await expect(page.getByTestId("sign-result")).toHaveText("Message signed.");
    const signature = await page.getByTestId("sign-signature").inputValue();

    await page.getByTestId("verify-address").fill(address);
    await page.getByTestId("verify-message").fill("hello dash");
    await page.getByTestId("verify-signature").fill(signature);
    await page.getByTestId("verify-verify").click();
    await expect(page.getByTestId("verify-result")).toHaveText("Message verified.");
    await expect(page.getByTestId("verify-result")).toContainClass("form-ok");
    await expect(page.getByTestId("verify-result")).not.toContainClass("form-problem");
    await page.getByTestId("verify-message").fill("hello dash!");
    await page.getByTestId("verify-verify").click();
    await expect(page.getByTestId("verify-result")).toContainClass("form-problem");
    await expect(page.getByTestId("verify-result")).not.toContainClass("form-ok");

    await page.getByTestId("verify-address").press("Tab");
    const verifyChoose = page.getByTestId("verify-choose");
    await expect(verifyChoose).toBeFocused();
    await verifyChoose.press("Enter");
    const picker = page.getByRole("dialog", { name: "Sending addresses" });
    await expect(picker.getByRole("button", { name: "Choose Alice" })).toBeVisible();
    await expect(picker.getByText("Payroll")).toHaveCount(0);
    await picker.getByTestId("address-book-search").fill("Bob");
    await expect(picker.getByRole("button", { name: "Choose Alice" })).toHaveCount(0);
    const bob = picker.getByRole("button", { name: "Choose Bob's shop" });
    const bobAddress = await world(page, (w) =>
      w.tools.addressBook[w.wallets[0].summary.walletId].find((row) => row.label === "Bob's shop")?.address
    );
    expect(bobAddress).toBeTruthy();
    await bob.click();
    await expect(picker).toHaveCount(0);
    await expect(page.getByTestId("verify-address")).toHaveValue(bobAddress!);
    await expect(page.getByTestId("sign-address")).toHaveValue(address);
    await expect(page.getByTestId("verify-result")).toBeEmpty();
    await page.getByTestId("verify-clear").click();
    await expect(page.getByTestId("verify-result")).toBeEmpty();
  });

  test("D38: an edit clears the signature or outcome it no longer describes", async ({ page }) => {
    await open(page);
    await tools(page, "signVerify");
    const address = await chooseToSign(page, "Payroll");
    await page.getByTestId("sign-message").fill("hello dash");
    await page.getByTestId("sign-sign").click();
    await expect(page.getByTestId("sign-result")).toHaveText("Message signed.");
    const signature = await page.getByTestId("sign-signature").inputValue();
    await page.getByTestId("sign-message").fill("hello dash!");
    await expect(page.getByTestId("sign-result")).toBeEmpty();
    await expect(page.getByTestId("sign-signature")).toHaveCount(0);
    // The address, typed or chosen again, clears it too.
    await page.getByTestId("sign-sign").click();
    await expect(page.getByTestId("sign-result")).toHaveText("Message signed.");
    await page.getByTestId("sign-address").fill(`${address} `);
    await expect(page.getByTestId("sign-result")).toBeEmpty();
    await page.getByTestId("sign-sign").click();
    await expect(page.getByTestId("sign-result")).toHaveText("Message signed.");
    await chooseToSign(page, "Payroll");
    await expect(page.getByTestId("sign-result")).toBeEmpty();

    await page.getByTestId("verify-address").fill(address);
    await page.getByTestId("verify-message").fill("hello dash");
    await page.getByTestId("verify-signature").fill(signature);
    await page.getByTestId("verify-verify").click();
    await expect(page.getByTestId("verify-result")).toHaveText("Message verified.");
    for (const field of ["verify-message", "verify-address", "verify-signature"]) {
      const before = await page.getByTestId(field).inputValue();
      await page.getByTestId(field).fill(`${before} `);
      await expect(page.getByTestId("verify-result")).toBeEmpty();
      await page.getByTestId(field).fill(before);
      await page.getByTestId("verify-verify").click();
      await expect(page.getByTestId("verify-result")).toHaveText("Message verified.");
    }
  });
});

test.describe("PSBT", () => {
  test("QT078_QT079: paste, sign under a spend grant, broadcast once", async ({ page }) => {
    await open(page);
    await tools(page, "psbt");
    await page.getByTestId("psbt-paste").fill("not base64!");
    await page.getByTestId("psbt-load-text").click();
    await expect(page.getByTestId("psbt-error")).toHaveText("Unable to decode PSBT (invalid base64)");
    await page.getByTestId("psbt-paste").fill(UNSIGNED);
    await page.getByTestId("psbt-load-text").click();
    await expect(page.getByTestId("psbt-lines")).toContainText("(own address)");
    await expect(page.getByTestId("psbt-lines")).toContainText("Transaction has 2 unsigned inputs.");
    await expect(page.getByTestId("psbt-broadcast")).toBeDisabled();
    await page.getByTestId("psbt-sign").click();
    await authorize(page);
    await expect(page.getByTestId("psbt-message")).toHaveText("Signed transaction successfully. Transaction is ready to broadcast.");
    await page.getByTestId("psbt-broadcast").click();
    await expect(page.getByTestId("psbt-message")).toContainText("Transaction broadcast successfully! Transaction ID:");
    await expect(page.getByTestId("psbt-broadcast")).toBeDisabled();
    expect(await world(page, (w) => w.tools.broadcasts.length)).toBe(1);
  });

  test("a PSBT whose coin is not free says why, and can be tried again", async ({ page }) => {
    await open(page);
    await tools(page, "psbt");
    const refuse = (psbt: string, code: string | undefined) =>
      page.evaluate(([p, c]) => { window.__dwFixture!.world.tools.psbts[p!]!.refused = c as never; }, [psbt, code]);
    await page.getByTestId("psbt-paste").fill(UNSIGNED);
    await page.getByTestId("psbt-load-text").click();
    await refuse(UNSIGNED, "psbt.coin_held");
    await page.getByTestId("psbt-sign").click();
    await authorize(page);
    await expect(page.getByTestId("psbt-error")).toHaveText("The wallet is holding one of this payment's coins, so it can't be signed now.");

    await page.getByTestId("psbt-paste").fill(COMPLETE);
    await page.getByTestId("psbt-load-text").click();
    for (const [code, why] of [
      ["psbt.coin_held", "The wallet is holding one of this payment's coins, so it can't be sent now. If this payment is pending in Activity, use Resend there."],
      ["psbt.coin_spent", "Another payment already spent one of this payment's coins, so it can't be sent."],
      ["psbt.coin_in_use", "Another payment that isn't confirmed yet uses one of this payment's coins, so only one of them can go through. To send this one instead, abandon the other one in Activity first."],
      ["psbt.coin_in_use_no_abandon", "Another payment that isn't confirmed yet uses one of this payment's coins, so this one can't be sent now."],
    ] as const) {
      await refuse(COMPLETE, code);
      await page.getByTestId("psbt-broadcast").click();
      await expect(page.getByTestId("psbt-error")).toHaveText(`Transaction broadcast failed: ${why}`);
      await expect(page.getByTestId("psbt-broadcast")).toBeEnabled();
    }
    expect(await world(page, (w) => w.tools.broadcasts.length)).toBe(0);
    await refuse(COMPLETE, undefined);
    await page.getByTestId("psbt-broadcast").click();
    await expect(page.getByTestId("psbt-message")).toContainText("Transaction broadcast successfully!");
  });

  test("D40: a broadcast in flight holds every tab, and the same payment with other PSBT fields is not broadcast again", async ({ page }) => {
    await open(page);
    // The same unsigned transaction and signatures with an extra PSBT field: another base64.
    const annotated = await world(page, (w) => {
      const copy = btoa("psbt\xffcomplete+proprietary");
      w.tools.psbts[copy] = { ...w.tools.psbts[btoa("psbt\xffcomplete")] };
      return copy;
    });
    await tools(page, "psbt");
    await page.getByTestId("psbt-paste").fill(COMPLETE);
    await page.getByTestId("psbt-load-text").click();
    const release = await hold(page, "broadcast_psbt");
    await page.getByTestId("psbt-broadcast").click();
    await expect(page.getByTestId("psbt-broadcast")).toHaveText("Broadcasting…");

    // Away to another tab and back while the network has not answered: a new PSBT tab.
    await tools(page, "signVerify");
    await tools(page, "psbt");
    await page.getByTestId("psbt-paste").fill(annotated);
    await page.getByTestId("psbt-load-text").click();
    await expect(page.getByTestId("psbt-notice")).toHaveText("This transaction is being broadcast already.");
    await expect(page.getByTestId("psbt-broadcast")).toBeDisabled();
    await release();
    await expect(page.getByTestId("psbt-notice")).toContainText("This transaction was broadcast already. Transaction ID:");
    await expect(page.getByTestId("psbt-broadcast")).toBeDisabled();
    await page.getByTestId("psbt-paste").fill(COMPLETE);
    await page.getByTestId("psbt-load-text").click();
    await expect(page.getByTestId("psbt-notice")).toContainText("This transaction was broadcast already.");
    await expect(page.getByTestId("psbt-broadcast")).toBeDisabled();
    expect(await world(page, (w) => w.tools.broadcasts.length)).toBe(1);
  });

  test("QT078_QT077_D2: load from the open dialog, save as a binary .psbt; a cancel does nothing", async ({ page }) => {
    await open(page);
    await tools(page, "psbt");
    await page.getByTestId("psbt-open-file").click();
    await expect(page.getByTestId("psbt-operations")).toHaveCount(0);
    await page.evaluate((data) => (window.__dwFixture!.world.tools.files.open = { name: "foreign.psbt", data }), FOREIGN);
    await page.getByTestId("psbt-open-file").click();
    await expect(page.getByTestId("psbt-status")).toContainText("Transaction still needs signature(s).");
    await expect(page.getByTestId("psbt-sign")).toBeDisabled();
    await page.getByTestId("psbt-save").click();
    await expect(page.getByTestId("psbt-message")).toHaveText("PSBT saved.");
    const saved = await world(page, (w) => w.tools.files.saved.at(-1)!);
    expect(saved).toMatchObject({ purpose: "psbt", data: FOREIGN });
    expect(saved.path).toMatch(/\.psbt$/);
    await expect(page.getByTestId("psbt-external-signer-not-yet")).toHaveCount(0);
  });

  test("QT076_QT077_D18: Pay's Create Unsigned copies the PSBT and opens it here", async ({ page }) => {
    await fakeClipboard(page);
    await open(page);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await createUnsignedFromDetails(page);
    await expect(page.getByTestId("tools-tabs-psbt")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("psbt-message")).toHaveText("The PSBT has been copied to the clipboard. You can also save it.");
    await expect(page.getByTestId("psbt-lines")).toContainText(`Sends 0.50 tDASH to ${PAYEE}`);
    expect(await copied(page)).toMatch(/^[A-Za-z0-9+/]+=*$/);
    // Nothing was signed or sent.
    expect(await world(page, (w) => w.tools.broadcasts.length)).toBe(0);
  });

  test("QT076_D37: Create Unsigned copies nothing when the plan changed after the review", async ({ page }) => {
    await fakeClipboard(page);
    await open(page);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
    // The coin the estimate planned with goes (spent elsewhere): create_unsigned plans with others.
    await world(page, (w) => {
      const coins = w.wallets[0].coins.filter((u) => u.spendable).toSorted((a, b) => b.amount - a.amount);
      coins[0].spendable = false;
    });
    await createUnsignedFromDetails(page);
    await expect(page.getByTestId("pay-result-failed")).toBeVisible();
    await expect(page.getByTestId("pay-result-text")).toHaveText("The payment changed.");
    expect(await copied(page)).toBeUndefined();
    await expect(page.getByTestId("tools-tabs")).toHaveCount(0);
    await page.getByTestId("pay-result-review").click();
    await createUnsignedFromDetails(page);
    await expect(page.getByTestId("tools-tabs")).toBeVisible();
    expect(await copied(page)).toBeDefined();
  });

  test("QT076_D37: Create Unsigned copies nothing when its PSBT cannot be checked", async ({ page }) => {
    await fakeClipboard(page);
    await open(page);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.5");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
    await page.evaluate(() => window.__dwFixture!.fail("analyze_psbt", "call"));
    await createUnsignedFromDetails(page);
    await expect(page.getByTestId("pay-result-failed")).toBeVisible();
    await expect(page.getByTestId("pay-result-text")).toHaveText("The payment changed. Review it again.");
    await expect(page.getByTestId("pay-result-review")).toHaveCount(0);
    expect(await copied(page)).toBeUndefined();
    await expect(page.getByTestId("tools-tabs")).toHaveCount(0);
  });

  test("QT076_D18: a watch-only wallet's confirm sheet offers Create Unsigned instead of Send", async ({ page }) => {
    await open(page, "watch-only");
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm")).toContainText("this creates a PSBT to sign in the wallet that holds the keys.");
    await expect(page.getByTestId("pay-confirm-unsigned")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
  });
});

test.describe("Coin Selection", () => {
  test("QT069_QT071_QT072: Pay's coin table with dash-qt's columns, CoinJoin coins hidden, the summary", async ({ page }) => {
    await open(page, "tools-coinjoin");
    await tools(page, "coinSelection");
    const rows = page.getByTestId("coin-table").locator("tbody tr");
    await expect(rows).toHaveCount(5);
    await page.getByTestId("coins-coinjoin").click();
    await expect(rows).toHaveCount(8);
    await expect(page.getByTestId("coins-coinjoin")).toHaveText("Hide CoinJoin coins");
    await page.getByTestId("coins-coinjoin").click();
    // Sorted by amount, largest first; a header flips it.
    await expect(rows.first()).toContainText("20.00");
    await page.getByTestId("coin-sort-amount").click();
    await expect(rows.first()).toContainText("0.19698287");
    await page.getByTestId("coins-select-all").click();
    await expect(page.getByTestId("coin-summary")).toContainText("Quantity4");
    await expect(page.getByTestId("coins-selection")).toContainText("Can vary +/-");
    await page.getByTestId("coins-mode-tree").click();
    await expect(page.locator("[data-testid^=coin-group-]")).toHaveCount(5);
    // The view and the selection outlive a tab change (D8).
    await tools(page, "psbt");
    await tools(page, "coinSelection");
    await expect(page.getByTestId("coins-mode-tree")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("coin-summary")).toContainText("Quantity4");
  });

  // The summary asks what a payment takes only once there is one: the payment refuses CoinJoin's coins.
  test("a chosen CoinJoin coin stays chosen and counts", async ({ page }) => {
    await open(page, "tools-coinjoin");
    await tools(page, "coinSelection");
    await page.getByTestId("coins-coinjoin").click();
    const mixed = page.getByTestId("coin-table").locator("tbody tr").filter({ hasText: "Mixing rounds" }).first();
    await mixed.locator("input").check();
    await expect(page.getByTestId("coin-summary")).toContainText("Quantity1");
    await expect(mixed.locator("input")).toBeChecked();
    await expect(page.getByTestId("coins-unselected")).toHaveCount(0);
  });

  test("QT070: lock and unlock from a row's menu and with Toggle lock state; copy the outpoint", async ({ page }) => {
    await fakeClipboard(page);
    await open(page);
    await tools(page, "coinSelection");
    const menu = page.locator("summary[data-testid^=coin-menu-]").first();
    const key = (await menu.getAttribute("data-testid"))!.replace("coin-menu-", "");
    // Escape closes the menu and focus goes back to its button.
    await menu.click();
    await page.getByTestId(`coin-menu-${key}-copy-transaction-id-and-output-index`).focus();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId(`coin-menu-${key}-copy-transaction-id-and-output-index`)).toBeHidden();
    await expect(menu).toBeFocused();
    await menu.click();
    await page.getByTestId(`coin-menu-${key}-copy-transaction-id-and-output-index`).click();
    expect(await copied(page)).toBe(key);
    await menu.click();
    await page.getByTestId(`coin-menu-${key}-lock-unspent`).click();
    await expect(page.getByTestId("coins-locked")).toHaveText("(1 locked)");
    await page.getByTestId("coins-toggle-locks").click();
    await expect(page.getByTestId("coins-locked")).not.toHaveText("(1 locked)");
    await page.getByTestId("coins-toggle-locks").click();
    await expect(page.getByTestId("coins-locked")).toHaveText("(1 locked)");
  });

  test("Q92_H1: a coin a restored payment still holds says why, and Select all leaves it out", async ({ page }) => {
    const errors = await open(page, "restore-holds");
    await tools(page, "coinSelection");
    const held = page.getByTestId(`coin-${"4e".repeat(4)}-1`);
    const line = "This coin isn't spendable until the payment that sent it confirms.";
    await expect(held.getByTitle(line, { exact: true })).toHaveText("Pending");
    await expect(held.locator("input[type=checkbox]")).toBeDisabled();
    await expect(held.locator("input[type=checkbox]")).toHaveAccessibleDescription(line);
    await page.getByTestId("coins-select-all").click();
    await expect(page.getByTestId("coin-summary")).toContainText("Quantity3");
    await expect(held.locator("input[type=checkbox]")).not.toBeChecked();
    // Pay's coin control shows it the same way.
    await page.getByTestId("coins-pay").click();
    await expect(page.getByTestId("page-pay")).toBeVisible();
    await page.getByTestId("coin-choose").click();
    const inPay = page.getByTestId(`coin-${"4e".repeat(4)}-1`);
    await expect(inPay.getByTitle(line, { exact: true })).toHaveText("Pending");
    await expect(inPay.locator("input[type=checkbox]")).toBeDisabled();
    await expect(inPay.locator("input[type=checkbox]")).toHaveAccessibleDescription(line);
    expect(errors).toEqual([]);
  });

  test("Q92 money gate: Pay with these coins is paused while the restored wallet data is checked", async ({ page }) => {
    const errors = await open(page, "restore-holds-restored");
    await tools(page, "coinSelection");
    await page.getByTestId("coin-table").locator("tbody input:enabled").first().check();
    await expect(page.getByTestId("coins-pay")).toBeDisabled();
    await expect(page.getByTestId("coins-restored-gate")).toHaveText("Anything that moves your funds is paused until syncing finishes.");
    expect(errors).toEqual([]);
  });

  test("QT068_D19: Pay with these coins opens Pay with Advanced on that selection", async ({ page }) => {
    await open(page);
    await tools(page, "coinSelection");
    const boxes = page.getByTestId("coin-table").locator("tbody input:enabled");
    await boxes.nth(0).check();
    await boxes.nth(1).check();
    await page.getByTestId("coins-pay").click();
    await expect(page.getByTestId("page-pay")).toBeVisible();
    await expect(page.getByTestId("pay-more-options-toggle")).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByTestId("pay-advanced")).toBeVisible();
    await expect(page.getByTestId("coin-choice-selected")).toBeChecked();
    await expect(page.getByTestId("coin-chosen")).toHaveText(/^2 coins · /);
    await page.getByTestId("coin-choose").click();
    await expect(page.getByTestId("coin-table").locator("tbody input:checked")).toHaveCount(2);
  });
});

for (const theme of FUNCTIONAL_THEMES) {
  for (const tab of TABS) {
    test(`axe: Tools ▸ ${tab}, ${theme}`, async ({ page }) => {
      await open(page, "tools-stuck-funding", theme);
      await tools(page, tab);
      await page.getByTestId(`tools-${tab}`).waitFor();
      await fontsReady(page);
      expect(await seriousAxeViolations(page), tab).toEqual([]);
    });
  }

  test(`axe: the Tools sheets, ${theme}`, async ({ page }) => {
    // The address book's editor, Repair's question and the grant sheet.
    await open(page, "tools-stuck-funding", theme);
    await fontsReady(page);
    await tools(page, "addressBook");
    await page.getByTestId("address-book-new").click();
    expect(await seriousAxeViolations(page), "address book editor").toEqual([]);
    await page.getByTestId("address-book-cancel").click();
    await tools(page, "repair");
    await page.getByTestId("repair-reset-chain").click();
    expect(await seriousAxeViolations(page), "repair confirm").toEqual([]);
    await page.getByTestId("repair-confirm-cancel").click();
    await page.getByTestId("repair-stuck").getByRole("button").first().click();
    await page.getByTestId("repair-confirm-ok").click();
    await page.getByTestId("grant-sheet").waitFor();
    expect(await seriousAxeViolations(page), "grant sheet").toEqual([]);
  });
}
