import { expect, test, type Page } from "./base";
import { fromMore, openGiftOnPhone, openPhone, tab } from "./phone";

/** Stores with every merchant on a phone, CTX already on and the one seller chosen, as after its switch in Settings;
 * `signedIn`: with a CTX account too. */
async function ctxStores(page: Page, { signedIn = false, os = "ios" }: { signedIn?: boolean; os?: "ios" | "android" } = {}) {
  await page.addInitScript(() => localStorage.setItem("dw.giftCards.decided.mainnet", "1"));
  await openPhone(page, "funded", "light", "&network=mainnet&giftCards=on", os);
  if (signedIn)
    await page.evaluate(() => {
      const saved = (window.__dwFixture!.world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 });
      saved.account = { kind: "signedIn", email: "ctx@example.invalid" };
    });
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
}

/** Relaunches the app and opens My gift cards, Stores without the walk through More a second time. */
async function relaunchToMyCards(page: Page) {
  await Promise.all([page.waitForEvent("load"), page.evaluate(() => window.__dwFixture!.relaunch())]);
  await page.locator('[data-testid="compact-topbar"]').waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "explore" }));
  await page.getByTestId("explore-my-cards").tap();
}

// A phone opens Stores on Nearby, where a merchant only a seller lists is left out for want of a place.
test("a phone's Nearby finds the brand whose card pays at the store searched for", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("dw.giftCards.decided.mainnet", "1"));
  await openPhone(page, "funded", "light", "&network=mainnet&giftCards=on");
  await page.evaluate(() => void (window.__dwFixture!.world.ctxMerchantNames = { "ctx-2": "Albertsons" }));
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-nearby").tap();
  await page.getByTestId("explore-location").tap();
  await page.getByTestId("explore-place-input").fill("Hobo");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "Hoboken, New Jersey" }).tap();
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
  await page.getByTestId("explore-search").fill("shaw");
  await expect(page.getByTestId("explore-merchant-row")).toHaveCount(1);
  await expect(page.getByTestId("explore-merchant-row")).toContainText("Card works at Shaw's");
  // Its places are not known: none is counted.
  await expect(page.getByTestId("explore-location")).not.toContainText("location");
});

/** A phone's Activity with the payment that bought a CTX card, its details open. `logo`: the phone has the merchant's logo. */
async function boughtOnPhone(page: Page, { logo = true } = {}) {
  await page.addInitScript(() => localStorage.setItem("dw.giftCards.decided.mainnet", "1"));
  await openPhone(page, "funded", "light", "&network=mainnet&giftCards=on");
  await page.evaluate((logo) => {
    const { world } = window.__dwFixture!;
    if (!logo) world.giftCardLogosHere = [];
    const [{ rows, summary }] = world.wallets;
    const paid = rows.find((r) => r.label === "Alice")!;
    paid.label = null;
    const saved = (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 });
    saved.account = { kind: "signedIn", email: "ctx@example.invalid" };
    saved.orders.push({ id: "ctx-order-1", walletId: summary.walletId, merchantName: "Hudson Market", cents: 2500, status: "fulfilled", invoice: null, request: null, txid: paid.txid, paymentUnknown: false, createdAt: 1, expiresAt: 0, paid: true, redeemHost: null });
    window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" });
  }, logo);
  const row = page.locator("button.tx-row", { hasText: "Hudson Market" });
  await expect(row).toContainText("Gift card");
  await expect(row.locator("img.tx-gift-logo")).toHaveCount(logo ? 1 : 0);
  await row.tap();
  await expect(page.getByTestId("tx-detail-gift-card")).toContainText("$25.00 · CTX");
}

test("a gift card's payment on a phone names the store and opens the card with its code", async ({ page }) => {
  await boughtOnPhone(page);
  await page.getByTestId("tx-detail-view-gift-card").tap();
  await expect(page.getByTestId("gift-redeem-code")).toBeVisible();
  await expect(page.getByTestId("tx-detail-gift-card")).toHaveCount(0);
});

test("an older gift card's payment on a phone gets its store's logo once My gift cards has shown it", async ({ page }) => {
  await boughtOnPhone(page, { logo: false });
  await expect(page.locator("img.tx-gift-logo")).toHaveCount(0);
  await page.getByTestId("tx-detail-view-gift-card").tap();
  await expect(page.getByTestId("gift-redeem-code")).toBeVisible();
  await expect(page.locator(".gift-voucher-hero .gift-logo-tile img")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" }));
  const row = page.locator("button.tx-row", { hasText: "Hudson Market" });
  await expect(row.locator("img.tx-gift-logo")).toBeVisible();
  await row.tap();
  await expect(page.getByTestId("tx-detail-gift-card")).toBeVisible();
  await expect(page.getByTestId("tx-detail-summary").locator("img.tx-gift-logo")).toBeVisible();
});

test("a gift card whose seller is off says so on a phone, and is there on the way back once the seller is on", async ({ page }) => {
  await boughtOnPhone(page);
  await page.keyboard.press("Escape");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-ctx").uncheck();
  await page.getByTestId("compact-back").tap();
  await tab(page, "activity");
  await page.locator("button.tx-row", { hasText: "Hudson Market" }).tap();
  await page.getByTestId("tx-detail-view-gift-card").tap();
  const notice = page.getByTestId("gift-asked-notice");
  await expect(notice).toContainText("CTX is turned off.");
  await notice.getByRole("button", { name: "Open Settings" }).tap();
  await page.getByTestId("settings-gift-cards-ctx").check();
  // Back is to My gift cards, which Settings was opened from.
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("gift-redeem-code")).toBeVisible();
});

test("a phone's Activity finds a gift card's payment by its store, on a page not loaded yet too", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("dw.giftCards.decided.mainnet", "1"));
  await openPhone(page, "large", "light", "&network=mainnet&giftCards=on");
  const txids = await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const [{ rows, summary }] = world.wallets;
    // Two payments the page has not loaded, and one of another store; the user named one of them.
    const sent = rows.filter((r) => r.category === "sent").slice(300, 500);
    const paid = [sent[0], sent[50], sent[100]];
    paid.forEach((r, i) => (r.label = i === 1 ? "Birthday present" : "CTX"));
    const saved = (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [], nextOrderId: 1 });
    ["Hudson Market", "Hudson Market", "Corner Roast Coffee"].forEach((merchantName, i) =>
      saved.orders.push({ id: `ctx-order-${i}`, walletId: summary.walletId, merchantName, cents: 2500, status: "fulfilled", invoice: null, request: null, txid: paid[i].txid, paymentUnknown: false, createdAt: 1, expiresAt: 0, paid: true, redeemHost: null }),
    );
    return paid.map((r) => r.txid);
  });
  await tab(page, "activity");
  await expect(page.getByTestId("tx-list").locator("button.tx-row").first()).toBeVisible();
  await expect(page.locator(`button.tx-row[data-txid="${txids[0]}"]`)).toHaveCount(0);
  await page.getByTestId("tx-search").fill("hudson");
  await expect(page.getByTestId("tx-footer")).toHaveText("2 transactions");
  await expect(page.locator(`button.tx-row[data-txid="${txids[0]}"]`)).toContainText("Hudson Market");
  await expect(page.locator(`button.tx-row[data-txid="${txids[1]}"]`)).toContainText("Birthday present");
});

test("Stores names My gift cards on a phone, a row of a tap's size", async ({ page }) => {
  await ctxStores(page);
  const row = page.getByTestId("explore-my-cards");
  await expect(row).toHaveText("My gift cards");
  expect((await row.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  await row.tap();
  await expect(page.getByTestId("gift-cards")).toBeVisible();
});

/** A purchase asked for while signed out of CTX: signs in on the way and asks again. */
async function signInToCtx(page: Page) {
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).tap();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).tap();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").tap();
}

// An unpaid CTX order reached the pay step only while the app stayed open; a phone's OS ends a
// backgrounded app often, so the order must still offer Pay after a relaunch.
test("an unpaid CTX order still offers Continue to Pay after a relaunch on a phone", async ({ page }) => {
  await ctxStores(page, { signedIn: true });
  await openGiftOnPhone(page, "hudson market");
  await page.getByRole("button", { name: "$25" }).tap();
  await page.getByTestId("gift-quote-submit").tap();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();

  await relaunchToMyCards(page);
  await page.getByTestId("gift-order-ctx-order-1").tap();
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toHaveCount(0);
});

// The other tests of CTX here open with it on, most that buy with an account too; this one gets there as a user does.
test("CTX turned on in Settings and signed in to on the way takes an order on a phone", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "settings-advanced");
  await page.getByRole("switch", { name: "CTX", exact: true }).check({ timeout: 3000 });
  await page.getByRole("button", { name: "Back" }).tap();
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  await page.getByRole("button", { name: "$25" }).tap();
  await page.getByTestId("gift-quote-submit").tap();
  await signInToCtx(page);
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeVisible();
});

/** Orders $25 at Hudson Market from CTX on a phone, CTX asking to be paid through a payment request
 * and answering the payment with `ack`; through Send on the confirm sheet. */
async function payCtxRequestOnPhone(page: Page, ack: "acknowledged" | "notYetAcknowledged") {
  await ctxStores(page, { signedIn: true });
  await page.evaluate((a) => (window.__dwFixture!.world.ctxPaymentRequest = a), ack);
  await openGiftOnPhone(page, "hudson market");
  await page.getByRole("button", { name: "$25" }).tap();
  await page.getByTestId("gift-quote-submit").tap();
  const checkout = page.getByTestId("ctx-request-checkout");
  await expect(checkout).toContainText("0.12345678");
  await checkout.getByRole("button", { name: "Continue to Pay" }).tap();
  await page.getByTestId("pay-confirm").waitFor();
  await expect(page.getByTestId("pay-confirm-request-name")).toHaveText("CTX");
  await expect(page.getByTestId("pay-confirm-request-unverified")).toHaveCount(0);
  const pass = page.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  await page.getByTestId("pay-confirm-send").tap();
}

// Live CTX asks to be paid through a payment request (BIP70): the order pays exactly the request's
// outputs through the ordinary confirm sheet, once, and CTX is told.
test("a CTX order paid through its payment request on a phone", async ({ page }) => {
  await payCtxRequestOnPhone(page, "acknowledged");
  await expect(page.getByTestId("ctx-request-checkout")).toHaveCount(0);
  await expect(page.getByTestId("gift-fulfilling")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0].status)).toBe("paid");
});

// CTX has not acknowledged the payment yet: the order reads as sent, never as unpaid or payable.
test("a CTX request payment CTX has not acknowledged yet reads as sent on a phone", async ({ page }) => {
  await page.clock.install();
  await payCtxRequestOnPhone(page, "notYetAcknowledged");
  await page.clock.runFor(31_000);
  const pane = page.getByTestId("gift-order-pane");
  await expect(pane).toContainText("Your payment may have been sent and could still reach CTX.");
  await expect(pane).toContainText("ctx-order-1");
  await expect(pane).toContainText("Payment submitted");
  await expect(pane).not.toContainText("Awaiting payment");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
  await expect(page.getByTestId("ctx-invoice-unverifiable")).toHaveCount(0);
});

// The retry tells CTX of a sent order when My gift cards is read: it moves on, never reading as unpaid.
test("a sent CTX order CTX was not told of yet moves on from My gift cards on a phone", async ({ page }) => {
  await page.clock.install();
  await payCtxRequestOnPhone(page, "notYetAcknowledged");
  await page.clock.runFor(31_000);
  await expect(page.getByTestId("gift-order-pane")).toContainText("Payment submitted");
  await page.evaluate(() => (window.__dwFixture!.world.ctxRetryAcknowledges = true));
  await relaunchToMyCards(page);
  const row = page.getByTestId("gift-order-ctx-order-1");
  await expect(row).not.toContainText("Awaiting payment");
  await expect(async () => {
    await page.clock.runFor(500);
    await expect(row).toContainText("Processing", { timeout: 200 });
  }).toPass();
  expect(await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0].status)).toBe("paid");
});

// A star on a Stores row and on the merchant's purchase is one favorite: it leads the list, stays
// after a relaunch of the screen, and the row keeps its size whichever way the star is.
test("a favorite store leads Stores on a phone, starred from its row or its purchase", async ({ page }) => {
  await ctxStores(page);
  const row = page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]');
  await expect(row).toBeVisible();
  const before = (await row.boundingBox())!;
  const star = page.getByRole("button", { name: "Favorite Hudson Market" });
  const box = (await star.boundingBox())!;
  expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
  await star.tap();
  await expect(star).toHaveAttribute("aria-pressed", "true");
  const pinned = page.getByTestId("explore-pinned");
  await expect(pinned.locator('[data-gift-key="hudson market"]')).toBeVisible();
  const after = (await pinned.locator('[data-gift-key="hudson market"]').boundingBox())!;
  expect([Math.round(after.width), Math.round(after.height)]).toEqual([Math.round(before.width), Math.round(before.height)]);
  await expect(page.getByTestId("gift-purchase-pane")).toHaveCount(0);

  await openGiftOnPhone(page, "hudson market");
  const paneStar = page.getByTestId("gift-purchase-pane").getByRole("button", { name: "Favorite Hudson Market" });
  await expect(paneStar).toHaveAttribute("aria-pressed", "true");
  await paneStar.tap();
  await expect(paneStar).toHaveAttribute("aria-pressed", "false");
  await page.goBack();
  await expect(page.getByTestId("explore-pinned")).toHaveCount(0);
});

test("a purchase page dismisses with a downward swipe from the top", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await ctxStores(page, { os: "android" });
  await openGiftOnPhone(page, "hudson market");

  const pane = page.getByTestId("gift-purchase-pane");
  const box = (await pane.boundingBox())!;
  await page.evaluate(
    async ({ x, y }) => {
      const target = document.querySelector<HTMLElement>('[data-testid="gift-purchase-pane"]')!;
      const at = (py: number) => new Touch({ identifier: 1, target, clientX: x, clientY: py, pageX: x, pageY: py });
      const fire = (type: string, py: number, ended = false) =>
        target.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches: ended ? [] : [at(py)], targetTouches: ended ? [] : [at(py)], changedTouches: [at(py)] }));
      fire("touchstart", y + 100);
      for (let i = 1; i <= 10; i++) {
        await new Promise((resolve) => setTimeout(resolve, 16));
        fire("touchmove", y + 100 + 30 * i);
      }
      fire("touchend", y + 400, true);
    },
    { x: box.x + box.width / 2, y: box.y + 20 },
  );
  await expect(pane).toHaveCount(0);
});

test("a purchase page keeps its content scroll when swiped down below the top", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await ctxStores(page, { os: "android" });
  await openGiftOnPhone(page, "hudson market");

  const pane = page.getByTestId("gift-purchase-pane");
  const scroller = page.locator("main.page");
  await scroller.evaluate((el) => {
    el.scrollTop = Math.min(200, el.scrollHeight - el.clientHeight);
  });
  const before = await scroller.evaluate((el) => el.scrollTop);
  expect(before).toBeGreaterThan(0);
  const form = pane.locator("form");
  const box = (await form.boundingBox())!;
  const movePrevented = await page.evaluate(
    async ({ x, y }) => {
      const target = document.elementFromPoint(x, y)!;
      const touch = (py: number) => new Touch({ identifier: 1, target, clientX: x, clientY: py, pageX: x, pageY: py });
      let prevented = false;
      target.dispatchEvent(new TouchEvent("touchstart", { bubbles: true, cancelable: true, touches: [touch(y)], targetTouches: [touch(y)], changedTouches: [touch(y)] }));
      for (let i = 1; i <= 8; i++) {
        await new Promise((resolve) => setTimeout(resolve, 16));
        const current = touch(y + 30 * i);
        const move = new TouchEvent("touchmove", { bubbles: true, cancelable: true, touches: [current], targetTouches: [current], changedTouches: [current] });
        target.dispatchEvent(move);
        prevented = move.defaultPrevented;
      }
      const ended = touch(y + 240);
      target.dispatchEvent(new TouchEvent("touchend", { bubbles: true, cancelable: true, touches: [], targetTouches: [], changedTouches: [ended] }));
      return prevented;
    },
    { x: box.x + box.width / 2, y: Math.max(box.y, 160) + 24 },
  );
  await expect(pane).toHaveCount(1);
  expect(movePrevented).toBe(false);
  expect(await scroller.evaluate((el) => el.scrollTop)).toBe(before);
});

test("the purchase quote bar stays pinned while the pane follows a drag", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await ctxStores(page, { os: "android" });
  await openGiftOnPhone(page, "hudson market");
  await page.locator("main.page").evaluate((el) => { el.scrollTop = 0; });

  const pane = page.getByTestId("gift-purchase-pane");
  const form = pane.locator("form");
  const box = (await form.boundingBox())!;
  const quote = page.getByTestId("gift-quote-submit");
  const initialQuoteBox = (await quote.boundingBox())!;
  await page.locator("main.page").evaluate((el) => { el.scrollTop = el.scrollHeight; });
  const quoteHit = await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest<HTMLElement>('[data-testid="gift-quote-submit"]')?.dataset.testid, {
    x: initialQuoteBox.x + initialQuoteBox.width / 2,
    y: initialQuoteBox.y + initialQuoteBox.height / 2,
  });
  expect(quoteHit).toBe("gift-quote-submit");
  await page.locator("main.page").evaluate((el) => { el.scrollTop = 0; });
  const dragState = await page.evaluate(
    async ({ x, y }) => {
      const target = document.querySelector<HTMLElement>('[data-testid="gift-purchase-pane"]')!;
      const at = (py: number) => new Touch({ identifier: 1, target, clientX: x, clientY: py, pageX: x, pageY: py });
      const start = at(y);
      target.dispatchEvent(new TouchEvent("touchstart", { bubbles: true, cancelable: true, touches: [start], targetTouches: [start], changedTouches: [start] }));
      await new Promise((resolve) => setTimeout(resolve, 100));
      const moved = at(y + 40);
      const move = new TouchEvent("touchmove", { bubbles: true, cancelable: true, touches: [moved], targetTouches: [moved], changedTouches: [moved] });
      target.dispatchEvent(move);
      const quoteY = document.querySelector<HTMLElement>('[data-testid="gift-quote-submit"]')?.getBoundingClientRect().y ?? 0;
      const contentTransform = getComputedStyle(document.querySelector<HTMLElement>(".gift-detail-head")!).transform;
      const cardTransform = getComputedStyle(target, "::before").transform;
      target.dispatchEvent(new TouchEvent("touchend", { bubbles: true, cancelable: true, touches: [], targetTouches: [], changedTouches: [moved] }));
      return { cardTransform, contentTransform, quoteY, prevented: move.defaultPrevented };
    },
    { x: box.x + box.width / 2, y: box.y + 24 },
  );
  expect(Math.abs(dragState.quoteY - initialQuoteBox.y)).toBeLessThan(2);
  expect(dragState.cardTransform).not.toBe("none");
  expect(dragState.contentTransform).not.toBe("none");
  expect(dragState.prevented).toBe(true);
  await page.waitForTimeout(300);
  await expect(pane).not.toHaveAttribute("data-sheet-dragging");
  await expect(pane).toHaveCount(1);
});

test("purchase controls keep their own downward touch gestures", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await ctxStores(page, { os: "android" });
  await openGiftOnPhone(page, "hudson market");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(page.getByTestId("gift-custom-input")).toBeVisible();

  const moveFrom = async (testId: string) => {
    const control = page.getByTestId(testId);
    const box = (await control.boundingBox())!;
    return page.evaluate(
      async ({ testId, x, y }) => {
        const target = document.querySelector<HTMLElement>(`[data-testid="${testId}"]`)!;
        const at = (py: number) => new Touch({ identifier: 1, target, clientX: x, clientY: py, pageX: x, pageY: py });
        const start = at(y + 4);
        target.dispatchEvent(new TouchEvent("touchstart", { bubbles: true, cancelable: true, touches: [start], targetTouches: [start], changedTouches: [start] }));
        let prevented = false;
        for (let i = 1; i <= 8; i++) {
          await new Promise((resolve) => setTimeout(resolve, 16));
          const moved = at(y + 4 + 30 * i);
          const event = new TouchEvent("touchmove", { bubbles: true, cancelable: true, touches: [moved], targetTouches: [moved], changedTouches: [moved] });
          target.dispatchEvent(event);
          prevented = prevented || event.defaultPrevented;
        }
        const ended = at(y + 244);
        target.dispatchEvent(new TouchEvent("touchend", { bubbles: true, cancelable: true, touches: [], targetTouches: [], changedTouches: [ended] }));
        return prevented;
      },
      { testId, x: box.x + box.width / 2, y: box.y + box.height / 2 },
    );
  };

  expect(await moveFrom("gift-custom-input")).toBe(false);
  await expect(pane).toHaveCount(1);
  expect(await moveFrom("gift-quote-submit")).toBe(false);
  await expect(pane).toHaveCount(1);
});

/** Asks for a $25 card at Hudson Market with all Dash in Shielded; the purchase finds no shortfall. */
async function quoteFromShielded(page: Page, signedIn: boolean) {
  await ctxStores(page, { signedIn });
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c) => ({ ...c, spendable: false }));
    f.world.ctxPaymentRequest = "acknowledged";
    f.world.rates.settings = { enabled: true, currency: "USD", disclosed: true };
    f.world.rates.cached = [{ code: "USD", price: "190", rateAt: Math.floor(Date.now() / 1000), source: "ctx" }];
    f.emit({ kind: "rates" });
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
  await openGiftOnPhone(page, "hudson market");
  await page.getByRole("button", { name: "$25" }).tap();
  await expect(page.getByTestId("gift-summary")).toBeVisible();
  await expect(page.getByTestId("gift-insufficient")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").tap();
}

test("a Shielded-only wallet signed out of CTX is shown no shortfall, and signs in on the way to its order on a phone", async ({ page }) => {
  await quoteFromShielded(page, false);
  await signInToCtx(page);
  const checkout = page.getByTestId("ctx-request-checkout");
  await expect(checkout).toContainText("0.12345678");
  await expect(checkout.locator(".form-problem")).toHaveCount(0);
});

// A wallet with only a Shielded balance buys a card as any other (e2e/gift-shielded.spec.ts has the
// cases): on a phone the purchase says no shortfall, the review is the ordinary one and one Send pays.
// While the Dash moves underneath, the review stays as any send in progress (nothing in it moves), and
// its status says the send takes longer. No sheet of a move shows.
test("a Shielded-only wallet buys a CTX card on a phone through the ordinary review, with one Send", async ({ page }) => {
  await quoteFromShielded(page, true);
  const checkout = page.getByTestId("ctx-request-checkout");
  await expect(checkout).toContainText("0.12345678");
  await expect(checkout.locator(".form-problem")).toHaveCount(0);
  await checkout.getByRole("button", { name: "Continue to Pay" }).tap();
  await page.getByTestId("pay-confirm").waitFor();
  await expect(page.getByTestId("pay-confirm-request-name")).toHaveText("CTX");
  const pass = page.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  const send = page.getByTestId("pay-confirm-send");
  // Where Send rests once the sheet is up and it is in view: it stays there while the payment waits.
  await send.scrollIntoViewIfNeeded();
  let before = await send.boundingBox();
  await expect(async () => {
    const was = before;
    await page.waitForTimeout(150);
    before = await send.boundingBox();
    expect(before).toEqual(was);
  }).toPass();
  await send.tap();

  await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Getting your DASH ready" })).toHaveCount(1);
  await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
  await expect(page.getByTestId("pay-sending-steps")).toBeInViewport({ ratio: 1 });
  await expect(send).toHaveText("Sending…");
  expect(await send.boundingBox()).toEqual(before);
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);
  await expect(page.getByTestId("shielded-body")).toHaveCount(0);
  const calls = () => page.evaluate(() => window.__dwFixture!.calls);
  expect((await calls()).filter((c) => c === "unshield_to_core")).toHaveLength(1);
  expect(await calls()).not.toContain("ctx_gift_card_request_broadcast");

  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const txid = "5d".repeat(32);
    const unconfirmed = w.rows.find((r) => r.status.kind === "unconfirmed")!;
    w.coins = [...w.coins, { ...w.coins[0], outpoint: { txid, vout: 0 }, amount: 13_000_000, confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, isChange: false, spendable: false, reserved: false, userLocked: false }];
    w.rows.unshift({ ...unconfirmed, txid, txType: "platformTransfer", category: "platform", amount: 13_000_000, label: null });
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
  await expect(page.getByTestId("gift-fulfilling")).toBeVisible({ timeout: 15_000 });
  expect((await calls()).filter((c) => c === "ctx_gift_card_request_broadcast")).toHaveLength(1);
  expect(await page.evaluate(() => window.__dwFixture!.world.ctxGiftCards!.orders[0].status)).toBe("paid");
});

test("a CardsRelay card Shielded can pay whole is paid on a phone by one Shielded send, through the ordinary review", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=testnet");
  await fromMore(page, "settings-advanced");
  await page.getByRole("switch", { name: "CardsRelay", exact: true }).check({ timeout: 3000 });
  await page.getByRole("button", { name: "Back" }).tap();
  await fromMore(page, "explore-spend");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c) => ({ ...c, spendable: false }));
    f.world.rates.settings = { enabled: true, currency: "USD", disclosed: true };
    f.world.rates.cached = [{ code: "USD", price: "200", rateAt: Math.floor(Date.now() / 1000), source: "ctx" }];
    f.emit({ kind: "rates" });
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "fixture barcode");
  await page.getByRole("button", { name: "$25" }).tap();
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByTestId("cardsrelay-account-panel").getByLabel("Email", { exact: true }).fill("buyer@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).tap();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).tap();
  await expect(page.getByTestId("cardsrelay-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByRole("button", { name: "Continue to Pay" }).tap();
  await expect(page.getByTestId("pay-confirm-address")).toContainText("tdash1z");
  // Details holds the fee target and the coins, and this payment has neither.
  await expect(page.getByTestId("pay-confirm-details")).toHaveCount(0);
  const pass = page.getByTestId("pay-confirm-passphrase");
  if (await pass.isVisible()) await pass.fill("demo");
  await page.getByTestId("pay-confirm-send").tap();
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  const calls = await page.evaluate(() => window.__dwFixture!.calls);
  expect(calls.filter((c) => c === "cardsrelay_gift_card_pay_shielded")).toHaveLength(1);
  expect(calls).not.toContain("unshield_to_core");
  expect(calls).not.toContain("cardsrelay_gift_card_broadcast");
});
