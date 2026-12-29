import { expect, test, type Page, type TestInfo } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { TOKEN } from "../../src/fixture/tokens";
import { tokens } from "../../src/i18n/catalog/tokens";
import { authorize, trackPageErrors } from "../helpers";
import { fromMore, openPhone } from "./phone";

// Token Send on a phone, one test for each thing that keeps Confirm to what Review showed: the transfer
// Review fixed, the quote taken for it, Confirm's own check, and the Paste button's answers. Each test
// reaches its case by the page's own IPC and clipboard, so it fails when that one protection is gone.

const A = "tdash1" + "q9".repeat(36);
const B = "tdash1" + "x7".repeat(36);
const copy = tokens.detail.sendSheet;

interface Call {
  cmd: string;
  args: unknown;
  answered: boolean;
}
interface Probed {
  __reads: ((text: string) => void)[];
  __calls: Call[];
  __holds: Record<string, number>;
  __releases: (() => void)[];
  __fees: Record<string, string>;
  __TAURI_INTERNALS__: { invoke(cmd: string, args: unknown, opts: unknown): Promise<unknown> };
}

/** The phone app on token fixtures. Each clipboard read waits for `answerRead`; IPC calls are recorded,
 * `hold` holds the next calls of a command until `release`, and a quote for a recipient in `__fees`
 * carries that fee. */
async function start(page: Page, info: TestInfo, { clock = false, extra = "" }: { clock?: boolean; extra?: string } = {}) {
  if (clock) await page.clock.install();
  await page.addInitScript(() => {
    const w = window as unknown as Probed;
    w.__reads = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: () => new Promise<string>((resolve) => w.__reads.push(resolve)), writeText: async () => {} } });
  });
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-tokens", "light", extra, info.project.name.startsWith("android") ? "android" : "ios");
  await page.evaluate(() => {
    const w = window as unknown as Probed;
    w.__calls = [];
    w.__holds = {};
    w.__releases = [];
    w.__fees = {};
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      const call: Call = { cmd, args: JSON.parse(JSON.stringify(args ?? null)), answered: false };
      w.__calls.push(call);
      let out = invoke(cmd, args, opts);
      const fee = cmd === "shielded_token_quote" ? w.__fees[(args as { recipient: string }).recipient] : undefined;
      if (fee) out = out.then((q) => ({ ...(q as object), feeCredits: fee, totalCredits: fee, grant: { maxDuffs: 0, maxCredits: fee } }));
      if ((w.__holds[cmd] ?? 0) > 0) {
        w.__holds[cmd]--;
        out.catch(() => {});
        await new Promise<void>((resolve) => w.__releases.push(resolve));
      }
      try {
        return await out;
      } finally {
        call.answered = true;
      }
    };
  });
  return errors;
}

const hold = (page: Page, cmd: string, n = 1) => page.evaluate(([c, k]) => void ((window as unknown as Probed).__holds[c] = k), [cmd, n] as const);
const release = (page: Page, i: number) => page.evaluate((k) => (window as unknown as Probed).__releases[k](), i);
const fees = (page: Page, map: Record<string, string>) => page.evaluate((m) => void Object.assign((window as unknown as Probed).__fees, m), map);
const answerRead = (page: Page, i: number, text: string) => page.evaluate(([k, t]) => (window as unknown as Probed).__reads[k](t), [i, text] as const);
const reads = (page: Page) => page.evaluate(() => (window as unknown as Probed).__reads.length);
const calls = (page: Page, cmd: string) => page.evaluate((c) => (window as unknown as Probed).__calls.filter((x) => x.cmd === c), cmd);
const recipientOf = (x: Call) => (x.args as { recipient?: string }).recipient;
const grantCaps = (page: Page) =>
  page.evaluate(() => [...new Set((window as unknown as Probed).__calls.map((x) => /"kind":"platformOp"[^}]*"maxCredits":"(\d+)"/.exec(JSON.stringify(x.args))?.[1]).filter((c) => c !== undefined))]);
const grantsAsked = (page: Page) => page.evaluate(() => window.__dwFixture!.grants().asked);

async function openSend(page: Page, source: "shielded" | "identity" = "shielded") {
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.locator(`[data-testid=tokens-row][data-token="${TOKEN.gem}"]`).tap();
  await page.getByTestId("token-send").tap();
  if (source === "identity") {
    await page.getByTestId("token-send-source").tap();
    await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Identity" }).tap();
  }
}

async function typeAmount(page: Page, keys: string[]) {
  await page.getByTestId("token-send-amount").tap();
  for (const key of keys) await page.getByTestId(`amount-key-${key}`).tap();
}

const reviewStep = (page: Page) => page.getByTestId("token-send-review-step");

async function review(page: Page) {
  await page.getByTestId("token-send-review").tap();
  await expect(reviewStep(page)).toBeVisible();
}

const back = (page: Page) => reviewStep(page).getByRole("button", { name: copy.back }).tap();

/** Sets the send form's own recipient state from `from` to `to` while Review is open: the form is not on
 * screen, so no user route reaches it; this stands in for any route that might. */
function setFormRecipient(page: Page, from: string, to: string) {
  return reviewStep(page).evaluate(
    (el, [was, now]) => {
      type Hook = { memoizedState: unknown; queue: { dispatch?: (v: unknown) => void } | null; next: Hook | null };
      type Fiber = { return: Fiber | null; memoizedState: unknown; type: unknown };
      const key = Object.keys(el).find((k) => k.startsWith("__reactFiber$"));
      for (let f = key ? (el as unknown as Record<string, Fiber>)[key] : null; f; f = f.return) {
        if (typeof f.type !== "function") continue;
        for (let h = f.memoizedState as Hook | null; h && typeof h === "object" && "next" in h; h = h.next)
          if (h.memoizedState === was && h.queue?.dispatch) {
            h.queue.dispatch(now);
            return true;
          }
      }
      return false;
    },
    [from, to] as const,
  );
}

/** Waits for a balances read that started after now to answer (the sheet's 20 s refetch, run on the clock). */
async function nextBalancesRead(page: Page) {
  const before = (await calls(page, "token_balances")).length;
  await page.clock.runFor(21_000);
  await expect.poll(async () => (await calls(page, "token_balances")).slice(before).some((x) => x.answered)).toBe(true);
  await page.waitForTimeout(300);
}

test("Confirm sends the transfer Review showed, even when the form's recipient changes behind Review", async ({ page }, info) => {
  const errors = await start(page, info);
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await typeAmount(page, ["1", "0", "0"]);
  await review(page);
  await expect(page.getByTestId("token-send-fee")).not.toContainText(copy.checking);
  expect(await setFormRecipient(page, A, B)).toBe(true);
  await page.waitForTimeout(200);
  await expect(reviewStep(page)).toContainText(A);
  await authorize(page, page.getByTestId("token-send-confirm"));
  await expect(page.getByTestId("token-send-success")).toBeVisible();
  expect((await calls(page, "token_transfer")).map(recipientOf)).toEqual([A]);
  expect((await calls(page, "shielded_token_quote")).map(recipientOf)).toEqual([A]);
  expect(errors).toEqual([]);
});

test("a quote for an earlier Review that answers last is not the fee shown or the grant's cap", async ({ page }, info) => {
  const errors = await start(page, info);
  await fees(page, { [A]: "70000000", [B]: "30000000" });
  await hold(page, "shielded_token_quote", 2);
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await typeAmount(page, ["1", "0", "0"]);
  await review(page);
  await expect(page.getByTestId("token-send-fee")).toContainText(copy.checking);
  await back(page);
  await page.getByTestId("token-send-recipient").fill(B);
  await review(page);
  await expect.poll(async () => (await calls(page, "shielded_token_quote")).length).toBe(2);
  await release(page, 1);
  const fee = page.getByTestId("token-send-fee");
  await expect(fee).not.toContainText(copy.checking);
  const feeB = (await fee.textContent())!;
  await release(page, 0);
  await expect.poll(async () => (await calls(page, "shielded_token_quote")).every((x) => x.answered)).toBe(true);
  await page.waitForTimeout(300);
  await expect(fee).toHaveText(feeB);
  await expect(reviewStep(page)).toContainText(B);
  await authorize(page, page.getByTestId("token-send-confirm"));
  await expect(page.getByTestId("token-send-success")).toBeVisible();
  expect(await grantCaps(page)).toEqual(["30000000"]);
  expect((await calls(page, "token_transfer")).map(recipientOf)).toEqual([B]);
  expect(errors).toEqual([]);
});

test("the grant's cap is the quote taken for the transfer Review shows", async ({ page }, info) => {
  const errors = await start(page, info);
  await fees(page, { [A]: "70000000" });
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await typeAmount(page, ["1", "0", "0"]);
  await review(page);
  await expect(page.getByTestId("token-send-fee")).not.toContainText(copy.checking);
  await authorize(page, page.getByTestId("token-send-confirm"));
  await expect(page.getByTestId("token-send-success")).toBeVisible();
  expect(await grantCaps(page)).toEqual(["70000000"]);
  expect(errors).toEqual([]);
});

test("a balance lowered while Review is open: Confirm refuses, asks for no grant and sends nothing", async ({ page }, info) => {
  const errors = await start(page, info, { clock: true });
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await typeAmount(page, ["1", "0", "0"]);
  await review(page);
  await expect(page.getByTestId("token-send-fee")).not.toContainText(copy.checking);
  await page.evaluate((gem) => {
    const t = window.__dwFixture!.world.tokens!;
    for (const w of Object.keys(t.shielded)) t.shielded[w][gem] = "1";
  }, TOKEN.gem);
  await nextBalancesRead(page);
  const asked = await grantsAsked(page);
  await page.getByTestId("token-send-confirm").tap();
  await expect(page.getByTestId("token-send-error")).toHaveText(copy.insufficient);
  await page.waitForTimeout(300);
  expect(await grantsAsked(page)).toBe(asked);
  expect(await calls(page, "token_transfer")).toEqual([]);
  expect(errors).toEqual([]);
});

test("the token's decimals changed while Review is open: Confirm refuses, asks for no grant and sends nothing", async ({ page }, info) => {
  const errors = await start(page, info, { clock: true });
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await typeAmount(page, ["1", "point", "5"]);
  await review(page);
  await expect(page.getByTestId("token-send-fee")).not.toContainText(copy.checking);
  await page.evaluate((gem) => void (window.__dwFixture!.world.tokens!.known[gem].decimals = 6), TOKEN.gem);
  await nextBalancesRead(page);
  const asked = await grantsAsked(page);
  await page.getByTestId("token-send-confirm").tap();
  await expect(page.getByTestId("token-send-error")).toHaveText(copy.invalidAmount);
  await page.waitForTimeout(300);
  expect(await grantsAsked(page)).toBe(asked);
  expect(await calls(page, "token_transfer")).toEqual([]);
  expect(errors).toEqual([]);
});

async function setMain(page: Page, identity: string) {
  await page.evaluate(async (id) => {
    const walletId = window.__dwFixture!.world.wallets[0].summary.walletId;
    await (window as unknown as Probed).__TAURI_INTERNALS__.invoke("set_main_identity", { walletId, identity: id }, undefined);
  }, identity);
}

test("a new main identity closes a token send that was open, even with that identity's tokens already read", async ({ page }, info) => {
  const errors = await start(page, info);
  const other = IDENTITY.alice.slice(0, -2) + "ZZ";
  await page.evaluate((id) => {
    const dp = window.__dwFixture!.world.dashpay!;
    const main = dp.identities.find((i) => i.isMain)!;
    dp.identities.push({ ...main, identity: id, isMain: false, mainName: null, names: [] });
  }, other);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  const gem = page.locator(`[data-testid=tokens-row][data-token="${TOKEN.gem}"]`);
  await expect(gem).toBeVisible();
  await setMain(page, other);
  await expect.poll(async () => (await calls(page, "token_balances")).some((x) => (x.args as { identity?: string }).identity === other && x.answered)).toBe(true);
  await setMain(page, IDENTITY.alice);
  await gem.tap();
  await page.getByTestId("token-send").tap();
  await page.getByTestId("token-send-source").tap();
  await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Identity" }).tap();
  await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
  await typeAmount(page, ["1", "0", "0"]);
  await review(page);
  await setMain(page, other);
  await expect(page.getByTestId("token-send-sheet")).toHaveCount(0);
  expect(await calls(page, "token_transfer")).toEqual([]);
  expect(errors).toEqual([]);
});

test("two Paste presses answered out of order: the field takes the newer press's text", async ({ page }, info) => {
  const errors = await start(page, info);
  await openSend(page);
  const paste = page.getByTestId("token-send-paste");
  await paste.tap();
  await paste.tap();
  await expect.poll(() => reads(page)).toBe(2);
  await answerRead(page, 1, B);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(B);
  await answerRead(page, 0, A);
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(B);
  expect(errors).toEqual([]);
});

test("a Paste answered after Review opened leaves the form as it was when Back returns to it", async ({ page }, info) => {
  const errors = await start(page, info);
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await typeAmount(page, ["1", "0", "0"]);
  await page.getByTestId("token-send-paste").tap();
  await expect.poll(() => reads(page)).toBe(1);
  await review(page);
  await answerRead(page, 0, B);
  await page.waitForTimeout(300);
  await back(page);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

test("token Send: a Paste answered after the recipient was typed by hand leaves what was typed", async ({ page }, info) => {
  const errors = await start(page, info);
  await openSend(page);
  await page.getByTestId("token-send-paste").tap();
  await expect.poll(() => reads(page)).toBe(1);
  await page.getByTestId("token-send-recipient").fill(A);
  await answerRead(page, 0, B);
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

test("Add a token: a Paste answered after the id was typed by hand leaves what was typed", async ({ page }, info) => {
  const errors = await start(page, info);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.getByTestId("tokens-add").tap();
  await page.getByTestId("token-add-paste").tap();
  await expect.poll(() => reads(page)).toBe(1);
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await answerRead(page, 0, TOKEN.loyalty);
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-add-input")).toHaveValue(TOKEN.unnamed);
  expect(errors).toEqual([]);
});

test("a touch that slid off Paste does not drop a later Paste made by assistive technology", async ({ page }, info) => {
  const errors = await start(page, info);
  await openSend(page);
  const paste = page.getByTestId("token-send-paste");
  await paste.dispatchEvent("pointerdown", { pointerType: "touch", isPrimary: true });
  await paste.dispatchEvent("pointercancel", { pointerType: "touch", isPrimary: true });
  await page.getByTestId("token-send-recipient").fill("x");
  await paste.evaluate((el: HTMLButtonElement) => el.click());
  await expect.poll(() => reads(page)).toBe(1);
  await answerRead(page, 0, A);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

// iOS's system Paste button over Paste (`&pasteButton=1`): a tap is `pasteBegan`, its text `pasted` with the same id.
const shell = (page: Page, event: unknown) => page.evaluate((e) => window.__dwFixture!.shellEvent(e as never), event);

async function systemPasteOver(page: Page, testId: string) {
  await expect
    .poll(async () => {
      const box = (await page.getByTestId(testId).boundingBox())!;
      const p = await page.evaluate(() => (window as unknown as { __dwPastePlaces: ({ x: number; y: number } | null)[] }).__dwPastePlaces.at(-1));
      return !!p && Math.abs(p.x - box.x) < 1 && Math.abs(p.y - box.y) < 1;
    })
    .toBe(true);
}

test("a system Paste answered after the recipient was typed by hand leaves what was typed", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await openSend(page);
  await systemPasteOver(page, "token-send-paste");
  await shell(page, { kind: "pasteBegan", id: 1 });
  await page.getByTestId("token-send-recipient").fill(A);
  await shell(page, { kind: "pasted", text: B, id: 1 });
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

test("two system Pastes answered out of order: the field takes the newer tap's text", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await openSend(page);
  await systemPasteOver(page, "token-send-paste");
  await shell(page, { kind: "pasteBegan", id: 1 });
  await shell(page, { kind: "pasteBegan", id: 2 });
  await shell(page, { kind: "pasted", text: B, id: 2 });
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(B);
  await shell(page, { kind: "pasted", text: A, id: 1 });
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(B);
  expect(errors).toEqual([]);
});

test("Add a token: a system Paste answered after another ID was typed and submitted neither changes the field nor stops that check", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.getByTestId("tokens-add").tap();
  await systemPasteOver(page, "token-add-paste");
  await shell(page, { kind: "pasteBegan", id: 1 });
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await hold(page, "token_add");
  await page.getByTestId("token-add-submit").tap();
  await expect(page.getByTestId("token-add-submit")).toHaveText(tokens.addSheet.adding);
  await shell(page, { kind: "pasted", text: TOKEN.loyalty, id: 1 });
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-add-input")).toHaveValue(TOKEN.unnamed);
  expect(await calls(page, "token_add_cancel")).toEqual([]);
  await release(page, 0);
  await expect(page.getByTestId("token-add-sheet")).toHaveCount(0);
  await expect(page.getByTestId("toast")).toBeVisible();
  expect((await calls(page, "token_add")).map((x) => (x.args as { token: string }).token)).toEqual([TOKEN.unnamed]);
  expect(errors).toEqual([]);
});

test("a system Paste tap then a Paste press whose read answers first: the newer press's text stays", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await openSend(page);
  await systemPasteOver(page, "token-send-paste");
  await shell(page, { kind: "pasteBegan", id: 1 });
  await page.getByTestId("token-send-paste").evaluate((el: HTMLButtonElement) => el.click());
  await expect.poll(() => reads(page)).toBe(1);
  await answerRead(page, 0, A);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  await shell(page, { kind: "pasted", text: B, id: 1 });
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

test("a Paste press then a system Paste tap: the press's late read does not overwrite the tap's text", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await openSend(page);
  await systemPasteOver(page, "token-send-paste");
  await page.getByTestId("token-send-paste").evaluate((el: HTMLButtonElement) => el.click());
  await expect.poll(() => reads(page)).toBe(1);
  await shell(page, { kind: "pasteBegan", id: 1 });
  await shell(page, { kind: "pasted", text: B, id: 1 });
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(B);
  await answerRead(page, 0, A);
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(B);
  expect(errors).toEqual([]);
});

test("a system Paste answered after a sheet covered Paste changes nothing", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await systemPasteOver(page, "token-send-paste");
  await shell(page, { kind: "pasteBegan", id: 1 });
  await page.getByTestId("token-send-source").tap();
  await expect(page.getByTestId("token-send-source-sheet")).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __dwPastePlaces: unknown[] }).__dwPastePlaces.at(-1) ?? null)).toBeNull();
  await shell(page, { kind: "pasted", text: B, id: 1 });
  await page.waitForTimeout(300);
  await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Shielded" }).tap();
  await expect(page.getByTestId("token-send-source-sheet")).toHaveCount(0);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

test("a system Paste answered after Paste was turned off (the clipboard emptied) changes nothing", async ({ page }, info) => {
  const errors = await start(page, info, { extra: "&pasteButton=1" });
  await openSend(page);
  await page.getByTestId("token-send-recipient").fill(A);
  await systemPasteOver(page, "token-send-paste");
  await shell(page, { kind: "pasteBegan", id: 1 });
  await page.evaluate(() => {
    (window as unknown as { __dwPasteHint: boolean }).__dwPasteHint = false;
    window.dispatchEvent(new Event("focus"));
  });
  await expect(page.getByTestId("token-send-paste")).toBeDisabled();
  await shell(page, { kind: "pasted", text: B, id: 1 });
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(A);
  expect(errors).toEqual([]);
});

test("Add a token: a Paste answered after the typed ID was submitted neither changes the field nor stops that check", async ({ page }, info) => {
  const errors = await start(page, info);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.getByTestId("tokens-add").tap();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await page.getByTestId("token-add-paste").tap();
  await expect.poll(() => reads(page)).toBe(1);
  await hold(page, "token_add");
  await page.getByTestId("token-add-submit").tap();
  await expect(page.getByTestId("token-add-submit")).toHaveText(tokens.addSheet.adding);
  await answerRead(page, 0, TOKEN.loyalty);
  await page.waitForTimeout(300);
  await expect(page.getByTestId("token-add-input")).toHaveValue(TOKEN.unnamed);
  expect(await calls(page, "token_add_cancel")).toEqual([]);
  await release(page, 0);
  await expect(page.getByTestId("token-add-sheet")).toHaveCount(0);
  await expect(page.getByTestId("toast")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Send: a Paste answered after the address was typed and Paste went away changes nothing", async ({ page }, info) => {
  const errors = await start(page, info);
  const to = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-paste").tap();
  await expect.poll(() => reads(page)).toBe(1);
  await page.getByTestId("pay-address").fill(to);
  await expect(page.getByTestId("pay-paste")).toHaveCount(0);
  await answerRead(page, 0, `dash:${to}?amount=0.1`);
  await page.waitForTimeout(300);
  await expect(page.getByTestId("pay-amount")).not.toHaveValue(/^0\.10?$/);
  expect(errors).toEqual([]);
});
