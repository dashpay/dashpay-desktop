import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, makeWalletWatchOnly } from "./helpers";
import { dashWalletHolds, made } from "./sendFunds";
import { CONTACT, enterHeld, openPending, PENDING, prepared, rowsSeen, shielded, USERNAME, watchRows } from "./sendAnyPlace";
import { PAYEE } from "./wallet";

// While Shielded is still being prepared, "Any balance" can't be picked yet, but has its place under From: as it comes,
// no balance moves away under a click.
const from = (page: Page) => page.getByTestId("pay-from");
const any = (page: Page) => page.getByTestId("pay-from-auto");
/** The form has Shielded's answer: its own row has a figure. */
const read = (page: Page) => expect(page.getByTestId("pay-from-shielded")).toContainText(/\d tDASH/);

for (const state of PENDING)
  for (const source of ["core", "platform"] as const)
    test(`a click on a balance counts though the username is found between its press and its release: Shielded ${state}, ${source}`, async ({ page }) => {
      await openPending(page, state);
      const find = await enterHeld(page);
      const row = page.getByTestId(`pay-from-${source}`);
      const box = (await row.boundingBox())!;
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await page.mouse.down();
      await find();
      await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
      await page.waitForTimeout(300);
      await page.mouse.up();
      await expect(from(page)).toHaveAttribute("data-source", source);
      expect((await row.boundingBox())!.y).toBe(box.y);
    });

for (const state of PENDING)
  for (const holds of [true, false])
    for (const to of [USERNAME, PAYEE])
      test(`the balances keep their place until Shielded is ready: it ${state}, then ${holds ? "holds Dash" : "is empty"}, to ${to === PAYEE ? "an address" : "a username"}`, async ({ page }) => {
        await openPending(page, state);
        await watchRows(page);
        await page.getByTestId("pay-address").fill(to);
        if (to === USERNAME) await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
        await page.waitForTimeout(500);
        await prepared(page, state, holds);
        await read(page);
        if (holds) await expect(from(page)).toHaveAttribute("data-source", "auto");
        else await expect(any(page).getByRole("radio")).toBeDisabled();
        await expect(any(page)).not.toContainText("Syncing…");
        await page.waitForTimeout(500);
        expect(await rowsSeen(page)).toHaveLength(1);
      });

for (const read of ["fails", "is closed"] as const)
  test(`the balances keep their place as the username is found where Shielded's read ${read}`, async ({ page }) => {
    await openPending(page, "isn't bound yet", "&fail=shielded_status:feature", undefined, undefined, read === "is closed" ? { closed: "failed" } : {});
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Your Shielded balance couldn't be checked.");
    await watchRows(page);
    await page.getByTestId("pay-address").fill(USERNAME);
    await expect(page.getByTestId("shielded-missing")).toBeVisible();
    await page.waitForTimeout(500);
    expect(await rowsSeen(page)).toHaveLength(1);
  });

test("the balances keep their place as Shielded empties while the form is open", async ({ page }) => {
  await openPending(page, "isn't bound yet");
  await prepared(page, "isn't bound yet");
  await expect(from(page)).toHaveAttribute("data-source", "auto");
  await watchRows(page);
  await prepared(page, "isn't bound yet", false);
  await expect(from(page)).toHaveAttribute("data-source", "core");
  await page.waitForTimeout(500);
  expect(await rowsSeen(page)).toHaveLength(1);
});

test("Any balance is picked, and the form says that it waits for the wallet's own scan", async ({ page }) => {
  await openPending(page, "waits for the wallet's own scan");
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.0125");
  await expect(page.getByTestId("pay-footer")).toContainText("Your Shielded balance is still syncing.");
  await expect(any(page).getByRole("radio")).toBeChecked();
  await expect(any(page)).not.toContainText("Syncing…");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await prepared(page, "waits for the wallet's own scan");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await expect(any(page).getByRole("radio")).toBeChecked();
});

for (const state of PENDING.filter((state) => state !== "waits for the wallet's own scan"))
  test(`Any balance says that it waits, and can't be picked before: Shielded ${state}`, async ({ page }) => {
    await openPending(page, state);
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await expect(any(page)).toContainText("Syncing…");
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await any(page).click({ force: true });
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await prepared(page, state);
    await expect(any(page).getByRole("radio")).toBeChecked();
    await expect(any(page)).not.toContainText("Syncing…");
  });

for (const to of [USERNAME, PAYEE])
  test(`with Shielded empty after all, Any balance is off and says why, and the Dash wallet pays: ${to === PAYEE ? "an address" : "a username"}`, async ({ page }) => {
    await openPending(page, "isn't bound yet");
    await page.getByTestId("pay-address").fill(to);
    if (to === USERNAME) await expect(from(page)).toHaveAttribute("data-source", "auto");
    await prepared(page, "isn't bound yet", false);
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Your Shielded balance is empty.");
    await page.getByTestId("pay-amount").fill("0.0125");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, ["draft_broadcast", "shield_payment", "shielded_send", "unshield_to_core"])).toEqual(["draft_broadcast"]);
  });

test("opened with Shielded read and empty, Send lists no Any balance", async ({ page }) => {
  await openPending(page, "isn't bound yet");
  await prepared(page, "isn't bound yet", false);
  await expect(any(page).getByRole("radio")).toBeDisabled();
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-core")).toBeVisible();
  await expect(any(page)).toHaveCount(0);
});

test("with all of Shielded held by an earlier payment, Any balance says so, not that it is empty", async ({ page }) => {
  await openPending(page, "isn't bound yet");
  await prepared(page, "isn't bound yet", false, { held: [{ activityId: "h", transition: "1".repeat(64), credits: "30000000000" }], heldCredits: "30000000000" });
  await expect(any(page).getByRole("radio")).toHaveAccessibleDescription(/^Part of your Shielded balance is held by an earlier payment/);
});

// Off, the row says why, and "Syncing…" only while something is still to come.
const LATE = "&hold=shielded_status";
for (const [name, says, why] of [
  ["is off in this build", { spendsAvailable: false }, "Shielded is not available."],
  ["isn't on this network", { active: false }, "Shielded is not available."],
  ["is empty", { balance: "0" }, "Your Shielded balance is empty."],
] as const)
  for (const late of [false, true])
    test(`Any balance that can never be picked ${late ? "says why once that is known" : "isn't listed"}: Shielded ${name}`, async ({ page }) => {
      await page.goto(fixtureUrl("dashpay-registered", "light", late ? LATE : ""));
      await page.getByTestId("shortcut-send").waitFor();
      await shielded(page, says);
      await page.getByTestId("shortcut-send").click();
      await page.getByTestId("pay-address").fill(PAYEE);
      await expect(from(page)).toHaveAttribute("data-source", "core", { timeout: 10_000 });
      if (!late) return expect(any(page)).toHaveCount(0);
      await expect(any(page)).toContainText("Syncing…");
      await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
      await expect(any(page)).not.toContainText("Syncing…");
      await expect(any(page).getByRole("radio")).toBeDisabled();
      await expect(any(page).getByRole("radio")).toHaveAccessibleDescription(why);
    });

test("a watch-only wallet lists no Any balance, also while Shielded has no answer", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", LATE));
  await page.getByTestId("shortcut-send").waitFor();
  await makeWalletWatchOnly(page);
  await page.getByTestId("shortcut-send").click();
  await expect(page.getByTestId("pay-from-core")).toBeVisible();
  await page.waitForTimeout(500);
  await expect(any(page)).toHaveCount(0);
});

for (const [name, extra, says] of [["never answers", LATE, "Syncing…"], ["fails", "&fail=shielded_status:feature", null]] as const)
  for (const to of [PAYEE, CONTACT])
    test(`where Shielded's first read ${name}, the Dash wallet pays ${to === PAYEE ? "an address" : "a contact"} all the same, and nothing waits for Any balance`, async ({ page }) => {
      await page.goto(fixtureUrl("dashpay-registered", "light", extra));
      await page.getByTestId("shortcut-send").waitFor();
      await page.getByTestId("shortcut-send").click();
      await page.getByTestId("pay-address").fill(to);
      await page.getByTestId("pay-amount").fill("0.0125");
      await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 10_000 });
      await expect(from(page)).toHaveAttribute("data-source", "core");
      await expect(any(page).getByRole("radio")).toBeDisabled();
      if (says) await expect(any(page)).toContainText(says);
      else await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Your Shielded balance couldn't be checked.");
      await page.getByTestId("pay-continue").click();
      await expect(page.getByTestId("pay-confirm")).toBeVisible();
    });

test("after a Shielded pass that failed, Any balance doesn't say that it syncs", async ({ page }) => {
  await openPending(page, "waits for its first scan", "", undefined, undefined, { lastPassFailed: true });
  await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Your Shielded balance couldn't be checked.");
  await expect(any(page)).not.toContainText("Syncing…");
});

for (const state of ["isn't bound yet", null] as const)
  test(`a contact paid with Accept and pay moves no balance either: Shielded ${state ?? "can pay"}`, async ({ page }) => {
    await openPending(page, "isn't bound yet");
    if (!state) {
      await prepared(page, "isn't bound yet");
      await read(page);
    }
    await expect(from(page)).toHaveAttribute("data-source", "auto");
    await watchRows(page);
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-picker-row").filter({ hasText: "Grace Hopper" }).click();
    await expect(page.getByTestId("pay-banner")).toContainText("Accept and pay");
    await expect(any(page).getByRole("radio")).toHaveAccessibleDescription("Accept and pay can only use your Dash wallet balance.");
    await expect(any(page).getByRole("radio")).toBeDisabled();
    await page.waitForTimeout(500);
    expect(new Set((await rowsSeen(page)).map((rows) => rows.replace(/ \d+(?=,|$)/g, "")))).toHaveProperty("size", 1);
  });

// The first look at Shielded takes longer than the three seconds after which the Dash wallet pays an address: while a
// username is looked up, the form ticks no other balance by itself.
const ticked = (page: Page) => page.evaluate(() => {
  const w = window as unknown as { __ticked: string[] };
  w.__ticked = [];
  const look = () => {
    const now = document.querySelector(".pay-from-row input:checked")?.closest(".pay-from-row")?.getAttribute("data-testid") ?? "none";
    if (now !== w.__ticked.at(-1)) w.__ticked.push(now);
    requestAnimationFrame(look);
  };
  look();
});
const tickedSeen = (page: Page) => page.evaluate(() => (window as unknown as { __ticked: string[] }).__ticked);

for (const amount of ["", "0.0125"]) {
  const lookUp = async (page: Page) => {
    await page.goto(fixtureUrl("dashpay-registered", "light", LATE));
    await page.getByTestId("shortcut-send").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await page.getByTestId("shortcut-send").click();
    const find = await enterHeld(page);
    if (amount) await page.getByTestId("pay-amount").fill(amount);
    await expect(from(page)).toHaveAttribute("data-source", "auto", { timeout: 1_000 });
    await watchRows(page);
    await ticked(page);
    return find;
  };
  const suffix = amount ? "with an amount entered" : "with no amount";

  test(`a username looked up for longer than three seconds: the ticked balance doesn't change, ${suffix}`, async ({ page }) => {
    const find = await lookUp(page);
    await page.waitForTimeout(3_600);
    await expect(any(page).getByRole("radio")).toBeChecked();
    await find();
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    await page.waitForTimeout(500);
    await prepared(page, "isn't read yet");
    await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
    if (amount) await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await tickedSeen(page)).toEqual(["pay-from-auto"]);
    expect(await rowsSeen(page)).toHaveLength(1);
  });

  test(`the Dash wallet pressed before the three seconds and released after them stays picked for the username, ${suffix}`, async ({ page }) => {
    const find = await lookUp(page);
    const box = (await page.getByTestId("pay-from-core").boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(3_600);
    expect(await tickedSeen(page)).toEqual(["pay-from-auto"]);
    await page.mouse.up();
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await find();
    await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    await prepared(page, "isn't read yet");
    await page.waitForTimeout(700);
    await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    if (amount) await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await tickedSeen(page)).toEqual(["pay-from-auto", "pay-from-core"]);
    expect(await rowsSeen(page)).toHaveLength(1);
  });
}

test("a name typed letter by letter ticks no other balance either, and an address still goes to the Dash wallet", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", LATE));
  await page.getByTestId("shortcut-send").waitFor();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").pressSequentially("mallor", { delay: 50 });
  await page.waitForTimeout(3_600);
  await expect(from(page)).toHaveAttribute("data-source", "auto");
  await page.getByTestId("pay-address").fill(PAYEE);
  await expect(from(page)).toHaveAttribute("data-source", "core");
});

test("a contact found between the press on a balance and its release, after the three seconds: the click counts", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", LATE));
  await page.getByTestId("shortcut-send").waitFor();
  await page.getByTestId("shortcut-send").click();
  const find = await enterHeld(page, CONTACT);
  await page.waitForTimeout(3_600);
  await expect(from(page)).toHaveAttribute("data-source", "auto");
  const platform = page.getByTestId("pay-from-platform");
  const box = (await platform.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await find();
  await expect(from(page)).toHaveAttribute("data-source", "core");
  await page.mouse.up();
  await expect(from(page)).toHaveAttribute("data-source", "platform");
  expect((await platform.boundingBox())!.y).toBe(box.y);
});

for (const ends of ["fails", "is given up"] as const)
  test(`a lookup that ${ends} after the three seconds leaves the form usable: an address goes to the Dash wallet`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light", `${LATE}${ends === "fails" ? "&fail=dashpay_verify_scanned:feature" : ""}`));
    await page.getByTestId("shortcut-send").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await page.getByTestId("shortcut-send").click();
    if (ends === "fails") await page.getByTestId("pay-address").fill(USERNAME);
    else await enterHeld(page);
    await page.waitForTimeout(3_600);
    await expect(from(page)).toHaveAttribute("data-source", "auto");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.getByTestId("pay-address").fill(PAYEE);
    await page.getByTestId("pay-amount").fill("0.0125");
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
  });

// Nobody is entered, so nothing can be paid: the form ticks no other balance by itself, as while a username is looked up.
const openUnread = async (page: Page) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", LATE));
  await page.getByTestId("shortcut-send").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await page.getByTestId("shortcut-send").click();
  await expect(from(page)).toHaveAttribute("data-source", "auto");
  await ticked(page);
  await watchRows(page);
};

test("the form left empty for longer than three seconds: the ticked balance doesn't change, and no row moves", async ({ page }) => {
  await openUnread(page);
  await page.waitForTimeout(3_600);
  await page.getByTestId("pay-address").pressSequentially("mal", { delay: 50 });
  await page.waitForTimeout(500);
  expect(await tickedSeen(page)).toEqual(["pay-from-auto"]);
  expect(await rowsSeen(page)).toHaveLength(1);
});

for (const to of [PAYEE, CONTACT])
  test(`${to === PAYEE ? "an address" : "a contact"} entered after the three seconds brings the Dash wallet at once`, async ({ page }) => {
    await openUnread(page);
    await page.waitForTimeout(3_600);
    await page.getByTestId("pay-address").fill(to);
    await expect(from(page)).toHaveAttribute("data-source", "core", { timeout: 1_500 });
    await page.getByTestId("pay-amount").fill("0.0125");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    expect(await tickedSeen(page)).toEqual(["pay-from-auto", "pay-from-core"]);
    expect(await rowsSeen(page)).toHaveLength(1);
  });

for (const how of ["an amount", "Max"] as const)
  for (const answered of [false, true])
    test(`${how} entered before anybody, then an address${answered ? ", Shielded read in between" : ""}: the figures belong to the balance ticked`, async ({ page }) => {
      await openUnread(page);
      await page.waitForTimeout(3_600);
      const amount = page.getByTestId("pay-amount");
      if (how === "Max") await page.getByTestId("pay-max").click();
      else await amount.fill("0.0125");
      await expect(amount).toHaveValue(how === "Max" ? /^\d/ : "0.0125");
      if (answered) await prepared(page, "isn't read yet");
      await page.getByTestId("pay-address").fill(PAYEE);
      await expect(from(page)).toHaveAttribute("data-source", answered ? "auto" : "core");
      await expect(page.getByTestId("pay-address-form")).toContainText(`Available: ${answered ? "6.24" : "5.00"} tDASH`);
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      // What Max filled in is never changed afterwards; pressed again, it is of the balance ticked now.
      await expect(amount).toHaveValue(how === "Max" ? "5.00" : "0.0125");
      if (how === "Max") {
        await page.getByTestId("pay-max").click();
        await expect(amount).toHaveValue(answered ? /^6\.2/ : "5.00");
        await expect(page.getByTestId("pay-continue")).toBeEnabled();
      }
      await page.getByTestId("pay-continue").click();
      await expect(page.getByRole("dialog")).toContainText(how === "Max" ? (answered ? /6\.2/ : /Total\s*5\.00/) : "0.0125");
    });

for (const text of ["foo:bar", "0".repeat(30)])
  test(`text that nobody can be paid at is as an empty field, and the form still says what is wrong with it: ${text}`, async ({ page }) => {
    await openUnread(page);
    await page.waitForTimeout(3_600);
    await page.getByTestId("pay-address").fill(text);
    await page.getByTestId("pay-amount").fill("0.0125");
    await expect(page.getByTestId("pay-address-form")).toContainText("The recipient address is not valid. Please recheck.");
    await expect(page.getByTestId("pay-incomplete")).toHaveText("Choose a recipient first.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.waitForTimeout(500);
    expect(await tickedSeen(page)).toEqual(["pay-from-auto"]);
    expect(await rowsSeen(page)).toHaveLength(1);
  });

for (const source of ["core", "platform"] as const)
  test(`Max taken before a username, while Shielded is still being bound, was of the Dash wallet alone: it goes as they are found, and stays away as a balance is picked: ${source}`, async ({ page }) => {
    await openPending(page, "isn't bound yet");
    await page.getByTestId("pay-max").click();
    const amount = page.getByTestId("pay-amount");
    await expect(amount).not.toHaveValue("");
    await page.getByTestId("pay-address").fill(USERNAME);
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    await expect(from(page)).toHaveAttribute("data-source", "auto");
    await expect(amount).toHaveValue("");
    await page.getByTestId(`pay-from-${source}`).click();
    await expect(from(page)).toHaveAttribute("data-source", source);
    await page.waitForTimeout(500);
    await expect(amount).toHaveValue("");
  });
